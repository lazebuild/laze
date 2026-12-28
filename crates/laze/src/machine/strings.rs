use super::read::{checked_int, checked_uint, elem, item, peek, text};
use super::{kind, space, Machine, Run, Slot, Stop};
use crate::formats::program::{Builtin, Error};
use crate::codec::output::Output;
use crate::json::{nearest, shortest, Decimal};
use crate::templates::escape::{Fill, Sink};
use core::fmt::Write;

fn str_of<'x>(run: &'x Run, text: &'x [u8], s: &Slot, buf: &'x mut [u8; 4]) -> &'x str {
    core::str::from_utf8(self::text(run, text, s, buf)).expect("a string is UTF-8")
}

fn slice(s: Slot, start: usize, end: usize) -> Slot {
    let len = (end - start) as u32;
    if s.b >> 32 == space::INLINE {
        let b = (s.b as u32).to_le_bytes();
        let mut out = [0; 4];
        out[..end - start].copy_from_slice(&b[start..end]);
        return Slot { b: space::INLINE << 32 | u32::from_le_bytes(out) as u64, ..Slot::str(0, 0, len) };
    }
    Slot { a: len, b: s.b + start as u64, ..s }
}

fn byte(s: &str, i: i64) -> usize {
    let mut rest = s.chars();
    // `Chars` skips many code points at a time, which `CharIndices` does not.
    if i > 0 {
        rest.nth(i as usize - 1);
    }
    s.len() - rest.as_str().len()
}

fn out_of_range(i: i64) -> Slot {
    Slot::error_at(Error::IndexOutOfRange, 0, 0, i as u64)
}

impl Machine<'_> {
    #[inline(never)]
    pub(super) fn call(&mut self, run: &Run, b: Builtin, args: &[Slot]) -> Result<Slot, Stop> {
        use kind::{BOOL, DOUBLE, INT, STR, UINT};
        use Builtin::*;
        let x = args[0];
        let in_bytes: u64 = args.iter().filter(|s| s.tag() == STR).map(|s| s.a as u64).sum();
        let (mut b0, mut b1, mut b2) = ([0; 4], [0; 4], [0; 4]);
        Ok(match b {
            Size if x.tag() == STR => {
                self.counters.read_bytes(in_bytes)?;
                Slot::int(str_of(run, self.memory.bytes(), &x, &mut b0).chars().count() as i64)
            }
            Size => Slot::int(x.a as i64),
            Contains | StartsWith | EndsWith => {
                self.counters.read_bytes(in_bytes)?;
                let s = str_of(run, self.memory.bytes(), &x, &mut b0);
                let t = str_of(run, self.memory.bytes(), &args[1], &mut b1);
                Slot::bool(match b {
                    Contains => s.contains(t),
                    StartsWith => s.starts_with(t),
                    _ => s.ends_with(t),
                })
            }
            ToInt | ToUint | ToDouble | ToBool | ToString => return self.convert(run, b, x),
            OptOf => x.some()?,
            OptOfNonZero => {
                let zero = match x.tag() {
                    BOOL | INT | UINT => x.b == 0,
                    DOUBLE => x.as_double() == 0.0,
                    STR | kind::LIST_MEM | kind::LIST_BUILT | kind::MAP_MEM | kind::MAP_BUILT => x.a == 0,
                    _ => false,
                };
                if zero { Slot::NONE } else { x.some()? }
            }
            HasValue => Slot::bool(x.somes > 0),
            Value if x.somes > 0 => Slot { somes: x.somes - 1, ..x },
            Value => Slot::error(Error::NoneDereference),
            CharAt => {
                self.counters.read_bytes(in_bytes)?;
                let (s, i) = (str_of(run, self.memory.bytes(), &x, &mut b0), args[1].b as i64);
                if i < 0 || i > s.chars().count() as i64 {
                    return Ok(out_of_range(i));
                }
                let start = byte(s, i);
                let end = start + byte(&s[start..], 1);
                self.counters.out((end - start) as u64)?;
                slice(x, start, end)
            }
            IndexOf | IndexOfFrom | LastIndexOf | LastIndexOfFrom => {
                self.counters.read_bytes(in_bytes)?;
                let s = str_of(run, self.memory.bytes(), &x, &mut b0);
                let sub = str_of(run, self.memory.bytes(), &args[1], &mut b1);
                let n = s.chars().count() as i64;
                match b {
                    IndexOf => index_of(s, sub, 0),
                    IndexOfFrom => index_of(s, sub, args[2].b as i64),
                    LastIndexOf if sub.is_empty() => Slot::int(n),
                    // cel-go compares lengths in bytes here.
                    LastIndexOf if s.len() < sub.len() => Slot::int(-1),
                    LastIndexOf => last_index_of(s, sub, n - 1),
                    _ => last_index_of(s, sub, args[2].b as i64),
                }
            }
            LowerAscii | UpperAscii => {
                self.counters.read_bytes(in_bytes)?;
                self.counters.out(x.a as u64)?;
                let upper = b == UpperAscii;
                self.string(x.a as usize, |built, to| {
                    let s = self::text(run, built, &x, &mut b0);
                    for (t, &c) in to.iter_mut().zip(s) {
                        *t = if upper { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() };
                    }
                })?
            }
            Trim => {
                self.counters.read_bytes(in_bytes)?;
                let s = str_of(run, self.memory.bytes(), &x, &mut b0);
                let t = s.trim();
                let start = t.as_ptr() as usize - s.as_ptr() as usize;
                self.counters.out(t.len() as u64)?;
                slice(x, start, start + t.len())
            }
            Replace | ReplaceN => {
                self.counters.read_bytes(in_bytes)?;
                // A negative count replaces every match, as in Go's strings.Replace.
                let limit = match b {
                    ReplaceN => usize::try_from(args[3].b as i64).unwrap_or(usize::MAX),
                    _ => usize::MAX,
                };
                let len = {
                    let s = str_of(run, self.memory.bytes(), &x, &mut b0);
                    let (old, new) = (args[1].a as u64, args[2].a as u64);
                    let k = s.matches(str_of(run, self.memory.bytes(), &args[1], &mut b1)).take(limit).count() as u64;
                    s.len() as u64 - k * old + k * new
                };
                self.counters.out(len)?;
                self.string(len as usize, |built, to| {
                    let s = str_of(run, built, &x, &mut b0);
                    let old = str_of(run, built, &args[1], &mut b1);
                    let new = str_of(run, built, &args[2], &mut b2);
                    let (mut put, mut last) = (Fill { to, n: 0 }, 0);
                    for (at, _) in s.match_indices(old).take(limit) {
                        put.put(&s.as_bytes()[last..at]);
                        put.put(new.as_bytes());
                        last = at + old.len();
                    }
                    put.put(&s.as_bytes()[last..]);
                })?
            }
            Split | SplitN => {
                self.counters.read_bytes(in_bytes)?;
                let n = if b == SplitN { args[2].b as i64 } else { -1 };
                return self.split(run, x, args[1], n);
            }
            Substring | SubstringRange => {
                self.counters.read_bytes(in_bytes)?;
                let s = str_of(run, self.memory.bytes(), &x, &mut b0);
                let n = s.chars().count() as i64;
                let start = args[1].b as i64;
                let end = if b == SubstringRange { args[2].b as i64 } else { n };
                if b == SubstringRange && start > end {
                    let e = end.clamp(-(1 << 47), (1 << 47) - 1) as u64 & 0xffff_ffff_ffff;
                    return Ok(Slot::error_at(Error::SubstringRange, (e >> 32) as u16, e as u32, start as u64));
                }
                if let Some(i) = [start, end].into_iter().find(|i| *i < 0 || *i > n) {
                    return Ok(out_of_range(i));
                }
                let (from, to) = (byte(s, start), byte(s, end));
                self.counters.out((to - from) as u64)?;
                slice(x, from, to)
            }
            Join | JoinSep => {
                return self.join(run, x, args.get(1).copied());
            }
            Quote => {
                self.counters.read_bytes(in_bytes)?;
                let s = str_of(run, self.memory.bytes(), &x, &mut b0);
                let len = 2 + s.chars().map(|c| if escape(c).is_some() { 2 } else { c.len_utf8() }).sum::<usize>();
                self.counters.out(len as u64)?;
                self.string(len, |built, to| {
                    let mut put = Fill { to, n: 0 };
                    put.put(b"\"");
                    for c in str_of(run, built, &x, &mut b0).chars() {
                        match escape(c) {
                            Some(e) => put.put(&[b'\\', e]),
                            None => put.put(c.encode_utf8(&mut [0; 4]).as_bytes()),
                        }
                    }
                    put.put(b"\"");
                })?
            }
        })
    }

    pub(super) fn string(&mut self, n: usize, write: impl FnOnce(&[u8], &mut [u8])) -> Result<Slot, Stop> {
        self.memory.free(n)?;
        let start = self.memory.top();
        let (built, to) = self.memory.split_free(n);
        write(built, to);
        self.memory.commit(n);
        Ok(Slot::str(space::TEXT, start as u32, n as u32))
    }

    fn convert(&mut self, run: &Run, b: Builtin, x: Slot) -> Result<Slot, Stop> {
        use kind::*;
        use Builtin::*;
        let fail = Slot::error_at(Error::Conversion, 0, b as u32, 0);
        if x.tag() == STR && b != ToString {
            self.counters.read_bytes(x.a as u64)?;
        }
        let mut buf = [0; 4];
        let t = if x.tag() == STR { str_of(run, self.memory.bytes(), &x, &mut buf) } else { "" };
        Ok(match (b, x.tag()) {
            (ToInt, INT) | (ToUint, UINT) | (ToDouble, DOUBLE) | (ToBool, BOOL) | (ToString, STR) => x,
            (ToInt, UINT) => i64::try_from(x.b).map_or(Slot::error(Error::IntOverflow), Slot::int),
            (ToInt, DOUBLE) => checked_int(x.as_double()).map_or(Slot::error(Error::IntOverflow), Slot::int),
            (ToInt, STR) => t.parse().map_or(fail, Slot::int),
            (ToUint, INT) => u64::try_from(x.b as i64).map_or(Slot::error(Error::UintOverflow), Slot::uint),
            (ToUint, DOUBLE) => checked_uint(x.as_double()).map_or(Slot::error(Error::UintOverflow), Slot::uint),
            // Go's ParseUint takes no sign.
            (ToUint, STR) if t.starts_with('+') => fail,
            (ToUint, STR) => t.parse().map_or(fail, Slot::uint),
            (ToDouble, INT) => Slot::double(x.b as i64 as f64),
            (ToDouble, UINT) => Slot::double(x.b as f64),
            (ToDouble, STR) => parse_float(t).map_or(fail, Slot::double),
            (ToBool, STR) => match t {
                "1" | "t" | "T" | "TRUE" | "true" | "True" => Slot::bool(true),
                "0" | "f" | "F" | "FALSE" | "false" | "False" => Slot::bool(false),
                _ => fail,
            },
            (ToString, INT | UINT | DOUBLE | BOOL) => {
                let mut out = Short::default();
                let _ = match x.kind {
                    INT => write!(out, "{}", x.b as i64),
                    UINT => write!(out, "{}", x.b),
                    BOOL => write!(out, "{}", x.b != 0),
                    _ => {
                        format_double(x.as_double(), &mut out);
                        Ok(())
                    }
                };
                let text = out.as_bytes();
                self.counters.out(text.len() as u64)?;
                self.string(text.len(), |_, to| to.copy_from_slice(text))?
            }
            (b, t) => unreachable!("{b:?} of a value of kind {t}"),
        })
    }

    fn split(&mut self, run: &Run, x: Slot, sep: Slot, n: i64) -> Result<Slot, Stop> {
        let parts = |pass: &mut dyn FnMut(usize, usize), text: &[u8]| {
            let (mut b0, mut b1) = ([0; 4], [0; 4]);
            let s = str_of(run, text, &x, &mut b0);
            let sep = str_of(run, text, &sep, &mut b1);
            let base = s.as_ptr() as usize;
            let mut range = |p: &str| pass(p.as_ptr() as usize - base, p.as_ptr() as usize - base + p.len());
            match usize::try_from(n) {
                Ok(0) => {}
                _ if sep.is_empty() => {
                    let k = usize::try_from(n).unwrap_or(usize::MAX);
                    let mut rest = s;
                    let mut i = 0;
                    while !rest.is_empty() {
                        i += 1;
                        let len = if i == k { rest.len() } else { rest.chars().next().map_or(0, char::len_utf8) };
                        range(&rest[..len]);
                        rest = &rest[len..];
                    }
                }
                Ok(n) => s.splitn(n, sep).for_each(range),
                Err(_) => s.split(sep).for_each(range),
            }
        };
        let (mut k, mut sum) = (0u64, 0);
        parts(&mut |start, end| (k, sum) = (k + 1, sum + (end - start) as u64), self.memory.bytes());
        self.counters.steps(k)?;
        self.counters.read_bytes(sum)?;
        self.counters.alloc(8 + 16 * k + sum)?;
        let l = self.block(kind::LIST_BUILT, k as u32, k as u32, 1)?;
        let (built, items) = self.memory.cells_mut().split_at_mut(l.b as usize + 1);
        let mut i = 0;
        parts(&mut |start, end| {
            items[i] = slice(x, start, end).cell();
            i += 1;
        }, built.as_flattened());
        Ok(l)
    }

    fn join(&mut self, run: &Run, list: Slot, sep: Option<Slot>) -> Result<Slot, Stop> {
        let n = list.a;
        self.counters.steps(n as u64)?;
        let mut len = 0;
        for i in 0..n {
            len += item(run, &mut self.counters, self.memory.cells(), list, i)?.a as u64;
        }
        let sep_len = sep.map_or(0, |s| s.a as u64);
        len += sep_len * (n as u64).saturating_sub(1);
        self.counters.read_bytes(len)?;
        self.counters.out(len)?;
        self.string(len as usize, |built, to| {
            let cells = built.as_chunks().0;
            let mut put = Fill { to, n: 0 };
            for i in 0..n {
                let mut b = [0; 4];
                if let (true, Some(s)) = (i > 0, sep) {
                    put.put(text(run, built, &s, &mut b));
                }
                let e = match list.kind {
                    kind::LIST_MEM => {
                        let (t, off) = elem(run, list, i);
                        peek(run, list.mem(), t, off).0
                    }
                    _ => Slot::load(&cells[list.b as usize + 1 + i as usize]),
                };
                put.put(text(run, built, &e, &mut b));
            }
        })
    }
}

fn escape(c: char) -> Option<u8> {
    Some(match c {
        '\x07' => b'a',
        '\x08' => b'b',
        '\x0c' => b'f',
        '\n' => b'n',
        '\r' => b'r',
        '\t' => b't',
        '\x0b' => b'v',
        '\\' => b'\\',
        '"' => b'"',
        _ => return None,
    })
}

fn index_of(s: &str, sub: &str, off: i64) -> Slot {
    if off < 0 {
        return out_of_range(off);
    }
    let n = s.chars().count() as i64;
    if sub.is_empty() {
        return Slot::int(off.min(n));
    }
    if off >= n {
        return Slot::int(-1);
    }
    let start = byte(s, off);
    match s[start..].find(sub) {
        Some(b) => Slot::int(off + s[start..start + b].chars().count() as i64),
        None => Slot::int(-1),
    }
}

fn last_index_of(s: &str, sub: &str, off: i64) -> Slot {
    if off < 0 {
        return out_of_range(off);
    }
    let n = s.chars().count() as i64;
    if sub.is_empty() {
        return Slot::int(off.min(n));
    }
    if off >= n {
        return Slot::int(-1);
    }
    let last = off.min(n - sub.chars().count() as i64);
    if last < 0 {
        return Slot::int(-1);
    }
    let mut end = (byte(s, last) + sub.len()).min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    match s[..end].rfind(sub) {
        Some(b) => Slot::int(s[..b].chars().count() as i64),
        None => Slot::int(-1),
    }
}

/// A text of at most 32 bytes, such as a number.
#[derive(Default)]
pub(super) struct Short {
    b: [u8; 32],
    n: usize,
}

impl Short {
    pub(super) fn as_bytes(&self) -> &[u8] {
        &self.b[..self.n]
    }
}

impl Write for Short {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.put(s.as_bytes());
        Ok(())
    }
}

impl Output for Short {
    fn put(&mut self, b: &[u8]) {
        self.b[self.n..self.n + b.len()].copy_from_slice(b);
        self.n += b.len();
    }

    fn written(&self) -> u64 {
        self.n as u64
    }

    fn last_byte(&self) -> Option<u8> {
        self.as_bytes().last().copied()
    }

    fn scratch<R>(&mut self, _: usize, _: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        unreachable!("a short text has no keys to sort")
    }
}

/// Formats a double as Go's `%g` does: the shortest digits that round-trip, in exponent form if
/// the exponent is below -4 or at least 6.
pub(crate) fn format_double(d: f64, out: &mut impl Write) {
    if d.is_nan() {
        let _ = out.write_str("NaN");
        return;
    }
    if d.is_infinite() {
        let _ = out.write_str(if d > 0.0 { "+Inf" } else { "-Inf" });
        return;
    }
    let Decimal { digits, len, point } = shortest(d.to_bits(), false);
    let digits = core::str::from_utf8(&digits[..len]).expect("a digit is ASCII");
    let exp = point - 1;
    if d.is_sign_negative() {
        let _ = out.write_char('-');
    }
    if !(-4..6).contains(&exp) {
        let (first, rest) = digits.split_at(1);
        let _ = out.write_str(first);
        if !rest.is_empty() {
            let _ = out.write_char('.');
            let _ = out.write_str(rest);
        }
        let _ = write!(out, "e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
        return;
    }
    let nd = len as i32;
    if point <= 0 {
        let _ = out.write_str("0.");
        for _ in 0..-point {
            let _ = out.write_char('0');
        }
        let _ = out.write_str(digits);
    } else if point >= nd {
        let _ = out.write_str(digits);
        for _ in 0..point - nd {
            let _ = out.write_char('0');
        }
    } else {
        let (int, frac) = digits.split_at(point as usize);
        let _ = write!(out, "{int}.{frac}");
    }
}

pub(crate) fn parse_float(s: &str) -> Option<f64> {
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    if body.eq_ignore_ascii_case("inf") || body.eq_ignore_ascii_case("infinity") {
        return Some(if s.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if s.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    let b = body.as_bytes();
    let digits = |i: usize| b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let int = digits(0);
    let mut i = int;
    let mut frac = 0;
    if b.get(i) == Some(&b'.') {
        frac = digits(i + 1);
        i += 1 + frac;
    }
    if int + frac == 0 {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let e = digits(i);
        if e == 0 {
            return None;
        }
        i += e;
    }
    if i != b.len() {
        return None;
    }
    let d: f64 = nearest(s);
    d.is_finite().then_some(d)
}
