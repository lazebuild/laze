//! Decodes and encodes values as JSON (`spec/json.md`), for any [`Type`].
//!
//! - [`decode`] reads text in memory, and [`decode_from`] reads it from a [`Source`].
//! - [`encode`] appends compact JSON to a `Vec<u8>`, and [`encode_to`] writes it to a [`Sink`].
//!
//! An [`Error`] has the byte offset of the value at fault. [`decode_pointer`] and
//! [`encode_pointer`] turn it into an RFC 6901 pointer.
//!
//! The codec keeps no state. Reuse the arenas, and neither a decode nor an encode allocates once
//! they have grown. `docs/json-codec.md` describes the design.

use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::{AllocError, Allocator};
use core::fmt::{self, Write as _};
use core::num::ParseFloatError;
use core::str::FromStr;

use crate::codec::build::{decode_with, Build, Op, Slot};
use crate::codec::input::{region, Input, Reader, Streamed, Text, Whole};
use crate::codec::output::{append, write_pieces, written_before, Output};
use crate::codec::walk::{self, Frame, Frames, Value};
use crate::codec::node::Schemas;
use crate::codec::{int_bits, is_leaf, is_utf8, only_char, write_token_bytes, NAN32, NAN64, NONE};
use crate::formats::layout::NodeKind as Kind;
use crate::link::{Sink, Source};
use crate::linked::Ty;
use crate::node::LayoutNode;
use crate::view::{Arena, KeyRef, Str, View, MAX_BYTES, MAX_DEPTH};
use crate::Type;

mod base64;
mod float;

pub use crate::codec::{Code, Error};
pub(crate) use float::{shortest, Decimal};

const SAFE_MAX: u64 = (1 << 53) - 1;

/// Decodes the JSON `text` as a value of `ty` in `arena`, and returns the offset of the value. On
/// failure the values in the arena stay as they were.
///
/// A short text can decode to a much larger value, such as `{}` to a record of many options. For
/// text that you do not trust, set a max with [`Arena::with_max`]. A larger value fails with
/// [`Code::TooLarge`]. A max does not bound the time, because a text can repeat a member. The time
/// grows at most with the length of the text times the number of fields of the widest record.
///
/// You can call this while a [`Builder`](crate::view::Builder) of the arena is open, as if it were
/// a nested builder.
pub fn decode(ty: Type<'_>, text: &[u8], arena: &mut Arena) -> Result<u32, Error> {
    if u32::try_from(text.len()).is_err() {
        return Err(Error::new(Code::TooLarge, 0));
    }
    decode_inside(ty, 0, Whole(text), arena)
}

/// Decodes the JSON that `text` reads, with the result that [`decode`] has for the same text.
///
/// The text passes through a window in `work`, which is 16 KiB at first. The window grows only for
/// a longer token, or for the object of a tagged variant whose tag is not the first member. The
/// maxes of `arena` and `work` bound the memory of a decode, whatever the length of the text.
///
/// Fails with [`Code::TooLarge`] if `work` has no room for the window, and with [`Code::Refused`]
/// if `text` refuses a read.
pub fn decode_from(work: &mut Arena, ty: Type<'_>, text: &mut dyn Source, arena: &mut Arena) -> Result<u32, Error> {
    decode_inside(ty, 0, Streamed::new(text, work), arena)
}

pub(crate) fn decode_inside<I: Input>(ty: Type<'_>, level: u32, input: I, arena: &mut Arena) -> Result<u32, Error> {
    decode_with(arena, |arena| {
        let schemas = Schemas(ty.schemas);
        let mut run = Run { src: Reader::new(input), to: Build::new(schemas, level, arena) };
        let r = run.run(schemas.at(ty.schema, ty.index));
        run.src.input.failed().map_or(r, Err)
    })
}

/// Appends the valid value of `ty` at `v` to `text` as compact JSON. On failure `text` stays as it
/// was.
///
/// A value that no JSON text decodes to, such as one of a trusted type, fails with
/// [`Code::Unrepresentable`].
///
/// It uses `work` only for a list of entries whose keys are not in ascending order, to look for a
/// repeated key. That takes 4 bytes for each entry, and fails with [`Code::TooLarge`] if `work` has
/// no room. An encode also fails with [`Code::Refused`] if the allocator of `text` refuses.
pub fn encode<A: Allocator>(work: &mut Arena, ty: Type<'_>, v: View<'_>, text: &mut Vec<u8, A>) -> Result<(), Error> {
    append(work, text, |out| emit(ty, v.mem, v.off, out))
}

/// Writes the valid value of `ty` at `v` to `text`, with the result that [`encode`] has. It writes
/// at most 4 KiB at once. If it fails, discard what it wrote.
///
/// Fails with [`Code::Refused`] if `text` refuses a write, and with [`Code::TooLarge`] if `work`
/// has no room for 4 KiB and for what [`encode`] needs.
pub fn encode_to(work: &mut Arena, ty: Type<'_>, v: View<'_>, text: &mut dyn Sink) -> Result<(), Error> {
    write_pieces(work, text, |out| emit(ty, v.mem, v.off, out))
}

/// The RFC 6901 pointer of `e`, where [`encode`] or [`encode_to`] returned `e` for this value. `e`
/// is not [`Code::Refused`].
///
/// This encodes the value again up to the error, into a new buffer on the heap of `work`. Fails if
/// the heap refuses.
pub fn encode_pointer(work: &Arena, ty: Type<'_>, v: View<'_>, e: Error) -> Result<impl fmt::Display + use<>, AllocError> {
    let text = written_before(e.offset, work.heap(), |out| emit(ty, v.mem, v.off, out))?;
    Ok(fmt::from_fn(move |f| write!(f, "{}", decode_pointer(&text, e))))
}

pub(crate) fn emit(ty: Type<'_>, mem: &[u8], off: u32, out: &mut impl Output) -> Result<(), Error> {
    let (v, root) = Value::new(ty, mem);
    Emit { v, start: out.written(), out, frames: &mut Frames::new() }.run(root, off)
}

#[derive(Clone, Copy)]
enum Seg {
    None,
    Key(u32),
    Index(u32),
}

/// The RFC 6901 pointer of `e`, where [`decode`] returned `e` for `text`.
///
/// ```
/// use laze::formats::meta::TYPE_SCHEMA;
/// use laze::json;
/// use laze::view::Arena;
///
/// let text = br#"{"$schema":"laze:schema","$package":7}"#;
/// let e = json::decode(TYPE_SCHEMA, text, &mut Arena::new()).unwrap_err();
/// assert_eq!(json::decode_pointer(text, e).to_string(), "/$package");
/// ```
///
/// # Panics
///
/// If `text` is not the text of the decode, up to the offset of the error.
pub fn decode_pointer(text: &[u8], e: Error) -> impl fmt::Display {
    let text = &text[..(e.offset as usize).min(text.len())];
    let mut stack = [(Seg::None, 0u32, false); MAX_DEPTH as usize];
    let (mut depth, mut pending, mut key, mut want_key) = (0, Seg::None, Seg::None, false);
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        i += 1;
        match c {
            b'[' | b'{' => {
                assert!(depth < stack.len(), "json::decode_pointer: text decoding did not read");
                stack[depth] = (pending, 0, c == b'{');
                depth += 1;
                pending = if c == b'[' { Seg::Index(0) } else { Seg::None };
                want_key = c == b'{';
            }
            b']' | b'}' => {
                assert!(depth > 0, "json::decode_pointer: text decoding did not read");
                depth -= 1;
                pending = Seg::None;
            }
            b',' => {
                assert!(depth > 0, "json::decode_pointer: text decoding did not read");
                let top = &mut stack[depth - 1];
                top.1 += 1;
                pending = if top.2 { Seg::None } else { Seg::Index(top.1) };
                want_key = top.2;
            }
            b':' => pending = key,
            b'"' => {
                let end = string_end(text, i);
                if want_key {
                    (key, want_key) = (Seg::Key(i as u32), false);
                } else if end < text.len() {
                    pending = Seg::None;
                }
                i = end + 1;
            }
            b' ' | b'\t' | b'\n' | b'\r' => {}
            _ => {
                while i < text.len() && !b",]} \t\n\r".contains(&text[i]) {
                    i += 1;
                }
                let cut = c != b't' && c != b'f' && c != b'n' && b"-+.eE".contains(&text[i - 1]);
                if i < text.len() || !cut {
                    pending = Seg::None;
                }
            }
        }
    }
    fmt::from_fn(move |f| {
        for s in stack[..depth].iter().map(|s| s.0).chain([pending]) {
            match s {
                Seg::None => {}
                Seg::Index(n) => write!(f, "/{n}")?,
                Seg::Key(a) => {
                    f.write_char('/')?;
                    if let Err(Error { code: Code::Refused, .. }) = unquote(text, 0, a - 1, &mut TokenSink(f)) {
                        return Err(fmt::Error);
                    }
                }
            }
        }
        Ok(())
    })
}

/// The index of the quote that ends a string whose bytes start at `i`. Without one it is where a
/// scan of more text continues: `text.len()`, or one past it if the last byte is a backslash.
fn string_end(text: &[u8], mut i: usize) -> usize {
    while i < text.len() {
        match text[i] {
            b'\\' => i += 2,
            b'"' => return i,
            _ => i += 1,
        }
    }
    i
}

/// Where [`unquote`] writes the bytes of a string.
trait Append {
    fn append(&mut self, b: &[u8]) -> Result<(), Code>;
}

struct ArenaSink<'a> {
    arena: &'a mut Arena,
    len: u32,
}

impl Append for ArenaSink<'_> {
    fn append(&mut self, b: &[u8]) -> Result<(), Code> {
        let n = self.len as u64 + b.len() as u64;
        if n > MAX_BYTES {
            return Err(Code::TooLarge);
        }
        self.arena.push_raw(b, 1).map_err(|_| Code::TooLarge)?;
        self.len = n as u32;
        Ok(())
    }
}


struct Discard;

impl Append for Discard {
    fn append(&mut self, _: &[u8]) -> Result<(), Code> {
        Ok(())
    }
}

/// Writes a key as a token of a pointer. A key of an encoded value may hold bytes that are not
/// UTF-8, and each such sequence is written as U+FFFD.
struct TokenSink<'a, 'f>(&'a mut fmt::Formatter<'f>);

impl Append for TokenSink<'_, '_> {
    fn append(&mut self, b: &[u8]) -> Result<(), Code> {
        write_token_bytes(self.0, b).map_err(|_| Code::Refused)
    }
}

fn plain_run(s: &[u8]) -> usize {
    const ONES: u64 = 0x0101_0101_0101_0101;
    let mut i = 0;
    while let Some(w) = s.get(i..i + 8) {
        let w = u64::from_le_bytes(w.try_into().unwrap());
        let (q, b) = (w ^ (ONES * b'"' as u64), w ^ (ONES * b'\\' as u64));
        let hit = (q.wrapping_sub(ONES) & !q) | (b.wrapping_sub(ONES) & !b) | (w.wrapping_sub(ONES * 0x20) & !w);
        if hit & (ONES << 7) != 0 {
            break;
        }
        i += 8;
    }
    while i < s.len() && s[i] >= 0x20 && s[i] != b'"' && s[i] != b'\\' {
        i += 1;
    }
    i
}

/// Unquotes the string whose opening quote is at the position `at` into `dst`, and returns the
/// position after its closing quote. `text` starts at the position `base`.
fn unquote(text: &[u8], base: u32, at: u32, dst: &mut impl Append) -> Result<u32, Error> {
    let (mut i, mut bad) = ((at - base) as usize + 1, false);
    loop {
        let run = plain_run(&text[i..]);
        let s = &text[i..i + run];
        bad |= !is_utf8(&text[i..], run);
        dst.append(s).map_err(|c| Error::new(c, at))?;
        i += run;
        match text.get(i) {
            Some(b'"') if bad => return Err(Error::new(Code::BadUtf8, at)),
            Some(b'"') => return Ok(base + i as u32 + 1),
            Some(b'\\') => i = escape(text, base, i, dst, &mut bad, at)?,
            _ => return Err(Error::new(Code::Syntax, base + i as u32)),
        }
    }
}

fn escape(text: &[u8], base: u32, i: usize, dst: &mut impl Append, bad: &mut bool, at: u32) -> Result<usize, Error> {
    let c = match text.get(i + 1) {
        Some(b'"') => '"',
        Some(b'\\') => '\\',
        Some(b'/') => '/',
        Some(b'b') => '\u{8}',
        Some(b'f') => '\u{c}',
        Some(b'n') => '\n',
        Some(b'r') => '\r',
        Some(b't') => '\t',
        Some(b'u') => {
            let u = hex4(text, i + 2).ok_or(Error::new(Code::Syntax, base + i as u32 + 2))?;
            let low = (text.get(i + 6..i + 8) == Some(b"\\u")).then(|| hex4(text, i + 8)).flatten();
            let (u, next) = match (u, low) {
                (0xd800..=0xdbff, Some(l @ 0xdc00..=0xdfff)) => (0x10000 + ((u - 0xd800) << 10) + (l - 0xdc00), i + 12),
                (0xd800..=0xdfff, _) => {
                    *bad = true;
                    return Ok(i + 6);
                }
                (u, _) => (u, i + 6),
            };
            let c = char::from_u32(u).unwrap();
            dst.append(c.encode_utf8(&mut [0; 4]).as_bytes()).map_err(|c| Error::new(c, at))?;
            return Ok(next);
        }
        _ => return Err(Error::new(Code::Syntax, base + i as u32 + 1)),
    };
    dst.append(&[c as u8]).map_err(|c| Error::new(c, at))?;
    Ok(i + 2)
}

fn hex4(text: &[u8], i: usize) -> Option<u32> {
    let h = text.get(i..i + 4)?;
    h.iter().try_fold(0, |n, &c| Some(n * 16 + (c as char).to_digit(16)?))
}

/// The length of the JSON number at the start of `b`, and whether it is an integer. The error is
/// the index where `b` stops being a number.
#[inline(always)]
fn number_end(b: &[u8]) -> Result<(usize, bool), usize> {
    let digits = |i: usize| b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut i = (b.first() == Some(&b'-')) as usize;
    match b.get(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => i += digits(i),
        _ => return Err(i),
    }
    let mut int = true;
    if b.get(i) == Some(&b'.') {
        int = false;
        i += 1;
        match digits(i) {
            0 => return Err(i),
            n => i += n,
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        int = false;
        i += 1 + matches!(b.get(i + 1), Some(b'+' | b'-')) as usize;
        match digits(i) {
            0 => return Err(i),
            n => i += n,
        }
    }
    Ok((i, int))
}

fn decimal(b: &[u8], minus_zero: bool) -> Result<(bool, u64), Code> {
    let (neg, d) = match b {
        [b'-', d @ ..] => (true, d),
        d => (false, d),
    };
    let ok = match d {
        [b'0'] => !neg || minus_zero,
        [b'1'..=b'9', r @ ..] => r.iter().all(u8::is_ascii_digit),
        _ => false,
    };
    if !ok {
        return Err(Code::Syntax);
    }
    let m = d.iter().try_fold(0u64, |m, &c| m.checked_mul(10)?.checked_add((c - b'0') as u64));
    m.map(|m| (neg, m)).ok_or(Code::OutOfRange)
}


/// The bits of an integer of the kind `k` with this sign and magnitude. None if it is out of range.
#[inline(always)]
fn int_of(k: Kind, neg: bool, mag: u64) -> Option<u64> {
    match neg {
        true if mag > 0 => int_bits(k, true, mag - 1),
        _ => int_bits(k, false, mag),
    }
}

/// The bits of a key of the kind `k` that is not a string.
fn key_bits(k: Kind, b: &[u8]) -> Result<u64, Code> {
    match (k, b) {
        (Kind::Char, _) => only_char(b).map(u64::from).ok_or(Code::BadKey),
        (Kind::Bool, b"true") => Ok(1),
        (Kind::Bool, b"false") => Ok(0),
        (Kind::Bool, _) => Err(Code::BadKey),
        _ => {
            let (neg, mag) = decimal(b, false).map_err(|c| if c == Code::Syntax { Code::BadKey } else { c })?;
            int_of(k, neg, mag).ok_or(Code::OutOfRange)
        }
    }
}

pub(crate) fn key_text<'a>(k: KeyRef<'a>, buf: &'a mut [u8; 21]) -> &'a [u8] {
    match k {
        KeyRef::Str(s) => s,
        KeyRef::Bool(true) => b"true",
        KeyRef::Bool(false) => b"false",
        KeyRef::Int(x) => itoa(buf, x < 0, x.unsigned_abs()),
        KeyRef::Uint(x) => itoa(buf, false, x),
        KeyRef::Char(c) => char::from_u32(c).unwrap().encode_utf8(buf).as_bytes(),
    }
}

pub(crate) fn itoa(buf: &mut [u8; 21], neg: bool, mut m: u64) -> &[u8] {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (m % 10) as u8;
        m /= 10;
        if m == 0 {
            break;
        }
    }
    if neg {
        i -= 1;
        buf[i] = b'-';
    }
    &buf[i..]
}

struct Run<'d, 'm, I: Input> {
    src: Reader<I>,
    to: Build<'d, 'm>,
}

impl<'m, I: Input> Run<'_, 'm, I> {
    fn run(&mut self, ty: Ty) -> Result<u32, Error> {
        let top = self.to.arena.top_len();
        let n = self.to.node(ty);
        let off = self.to.alloc(n.size(), n.align(), 0)?;
        self.begin(ty, Slot::arena(off))?;
        let mut steps = 0u32;
        while self.to.depth > 0 {
            steps += 1;
            debug_assert!(steps <= self.src.pos, "every step consumes a token");
            match self.to.fr.op {
                Op::List => self.list_step()?,
                Op::Tuple => self.tuple_step()?,
                Op::Record | Op::Tagged => self.record_step()?,
                Op::Map | Op::Entries => self.map_step()?,
                Op::Cased => self.cased_step()?,
                Op::Flags => self.flags_step()?,
            }
        }
        if self.peek().is_some() {
            return Err(Error::new(Code::Syntax, self.src.pos));
        }
        debug_assert_eq!(self.to.arena.top_len(), top);
        Ok(off)
    }

    #[inline(always)]
    fn peek(&mut self) -> Option<u8> {
        match self.src.from(self.src.pos).first() {
            Some(&c) if !matches!(c, b' ' | b'\t' | b'\n' | b'\r') => Some(c),
            _ => self.peek_on(),
        }
    }

    /// Skips white space, and reads more of the text to do so.
    fn peek_on(&mut self) -> Option<u8> {
        loop {
            let w = self.src.from(self.src.pos);
            if let Some(i) = w.iter().position(|c| !matches!(c, b' ' | b'\t' | b'\n' | b'\r')) {
                let c = w[i];
                self.src.pos += i as u32;
                return Some(c);
            }
            self.src.pos = self.src.input.read_to();
            if !self.src.fill(self.src.pos) {
                return None;
            }
        }
    }

    fn lit(&mut self, word: &[u8]) -> Result<(), Error> {
        while self.src.from(self.src.pos).len() < word.len() && self.src.fill(self.src.pos) {}
        if !self.src.from(self.src.pos).starts_with(word) {
            return Err(Error::new(Code::Syntax, self.src.pos));
        }
        self.src.pos += word.len() as u32;
        Ok(())
    }

    /// Reads until the string whose quote is at `at` ends in the window, and scans each byte once.
    /// Returns false if the text ends first.
    fn string_in(&mut self, at: u32) -> bool {
        let mut i = at + 1;
        loop {
            let w = self.src.from(i);
            let end = string_end(w, 0);
            if end < w.len() {
                return true;
            }
            i += end as u32;
            if !self.src.fill(at) {
                return false;
            }
        }
    }

    /// Unquotes the string whose quote is at `at` onto the end of the values, and returns its
    /// length.
    #[inline]
    fn unquote_value(&mut self, at: u32) -> Result<u32, Error> {
        let start = self.to.arena.len();
        let mut sink = ArenaSink { arena: &mut *self.to.arena, len: 0 };
        match unquote(self.src.from(at), at, at, &mut sink) {
            Ok(p) => {
                self.src.pos = p;
                Ok(sink.len)
            }
            Err(e) => self.unquote_cut(at, start, e),
        }
    }

    /// Handles the error `e` of a string that the window may have cut. If it did, reads the rest of
    /// the string and unquotes it again at `start`.
    #[cold]
    fn unquote_cut(&mut self, at: u32, start: u32, mut e: Error) -> Result<u32, Error> {
        loop {
            let w = self.src.from(at);
            if self.src.input.ended() || string_end(w, 1) < w.len() {
                return Err(e);
            }
            self.to.arena.truncate(start);
            self.string_in(at);
            let mut sink = ArenaSink { arena: &mut *self.to.arena, len: 0 };
            match unquote(self.src.from(at), at, at, &mut sink) {
                Ok(p) => {
                    self.src.pos = p;
                    return Ok(sink.len);
                }
                Err(x) => e = x,
            }
        }
    }

    fn skip_string(&mut self) -> Result<(), Error> {
        let at = self.src.pos;
        self.string_in(at);
        self.src.pos = unquote(self.src.from(at), at, at, &mut Discard)?;
        Ok(())
    }

    fn syntax<T>(&self) -> Result<T, Error> {
        Err(Error::new(Code::Syntax, self.src.pos))
    }

    /// Reads the string at the position, which is a key or a name. One with an escape is unquoted onto
    /// the end of the values.
    fn text(&mut self) -> Result<Text, Error> {
        let at = self.src.pos;
        let mut body = &self.src.from(at)[1..];
        let mut run = plain_run(body);
        if run == body.len() {
            self.string_in(at);
            body = &self.src.from(at)[1..];
            run = plain_run(body);
        }
        if body.get(run) == Some(&b'"') && is_utf8(body, run) {
            self.src.pos = at + run as u32 + 2;
            return Ok(self.src.text(at + 1, run as u32));
        }
        let start = self.to.arena.len();
        let len = self.unquote_value(at)?;
        Ok(Text::joined(start, len))
    }

    fn drop_text(&mut self, t: Text) {
        self.src.drop(self.to.arena, t);
    }

    /// The place of the text among the names of `n`.
    fn find(&mut self, n: LayoutNode<'m>) -> Result<Option<u32>, Error> {
        let t = self.text()?;
        let i = n.find(self.src.bytes(self.to.arena, t));
        self.drop_text(t);
        Ok(i)
    }

    fn mismatch(&mut self) -> Error {
        self.mismatch_in(self.to.level)
    }

    fn mismatch_in(&mut self, open: u32) -> Error {
        let c = self.peek();
        let at = self.src.pos;
        match c {
            Some(b'{' | b'[' | b'"' | b't' | b'f' | b'n' | b'-' | b'0'..=b'9') => match self.skip(open) {
                Ok(()) => Error::new(Code::WrongType, at),
                Err(e) => e,
            },
            _ => Error::new(Code::Syntax, at),
        }
    }

    fn skip(&mut self, open: u32) -> Result<(), Error> {
        let (mut d, mut objects) = (0u32, 0u64);
        loop {
            let c = self.peek();
            match c {
                Some(b'{' | b'[') => {
                    if open + d >= MAX_DEPTH {
                        return Err(Error::new(Code::DepthLimit, self.src.pos));
                    }
                    let obj = c == Some(b'{');
                    self.src.pos += 1;
                    (d, objects) = (d + 1, objects << 1 | obj as u64);
                    if self.peek() != Some(if obj { b'}' } else { b']' }) {
                        if obj {
                            self.skip_key()?;
                        }
                        continue;
                    }
                    self.src.pos += 1;
                    (d, objects) = (d - 1, objects >> 1);
                }
                Some(b'"') => self.skip_string()?,
                Some(b't') => self.lit(b"true")?,
                Some(b'f') => self.lit(b"false")?,
                Some(b'n') => self.lit(b"null")?,
                _ => _ = self.number()?,
            }
            loop {
                if d == 0 {
                    return Ok(());
                }
                let obj = objects & 1 == 1;
                match self.peek() {
                    Some(b',') => {
                        self.src.pos += 1;
                        if obj {
                            self.skip_key()?;
                        }
                        break;
                    }
                    Some(b'}') if obj => {}
                    Some(b']') if !obj => {}
                    _ => return self.syntax(),
                }
                self.src.pos += 1;
                (d, objects) = (d - 1, objects >> 1);
            }
        }
    }

    fn skip_key(&mut self) -> Result<(), Error> {
        if self.peek() != Some(b'"') {
            return self.syntax();
        }
        self.skip_string()?;
        if self.peek() != Some(b':') {
            return self.syntax();
        }
        self.src.pos += 1;
        Ok(())
    }

    /// Reads the number at the position, and returns its start, its end and whether it is an
    /// integer.
    #[inline(always)]
    fn number(&mut self) -> Result<(u32, u32, bool), Error> {
        let start = self.src.pos;
        let w = self.src.from(start);
        let r = number_end(w);
        let (Ok((stop, _)) | Err(stop)) = r;
        if stop == w.len() && !self.src.input.ended() {
            return self.number_cut(start);
        }
        self.number_at(start, r)
    }

    /// Reads the rest of a number that the window cut, and then the number again.
    #[cold]
    fn number_cut(&mut self, start: u32) -> Result<(u32, u32, bool), Error> {
        let mut i = start + self.src.from(start).len() as u32;
        loop {
            let w = self.src.from(i);
            let n = w.iter().take_while(|c| matches!(c, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')).count();
            i += n as u32;
            if n < w.len() || !self.src.fill(start) {
                break;
            }
        }
        let r = number_end(self.src.from(start));
        self.number_at(start, r)
    }

    #[inline(always)]
    fn number_at(&mut self, start: u32, r: Result<(usize, bool), usize>) -> Result<(u32, u32, bool), Error> {
        match r {
            Ok((end, int)) => {
                self.src.pos = start + end as u32;
                Ok((start, self.src.pos, int))
            }
            Err(at) => Err(Error::new(Code::Syntax, start + at as u32)),
        }
    }

    fn begin(&mut self, t: Ty, slot: Slot) -> Result<(), Error> {
        let c = self.peek();
        let at = self.src.pos;
        let schemas = self.to.schemas;
        let class = |t: Ty| {
            let class = match c? {
                b'n' => 0,
                b't' | b'f' => 1,
                b'-' | b'0'..=b'9' => 2,
                b'"' => 3,
                b'[' => 4,
                b'{' => 5,
                _ => return None,
            };
            schemas.node(t).class(class)
        };
        match self.to.follow(t, slot, c == Some(b'n'), at, class) {
            Ok(Some((t, slot))) => self.value(t, slot, c, at),
            Ok(None) => self.lit(b"null"),
            Err(Error { code: Code::WrongType, .. }) => Err(self.mismatch()),
            Err(e) => Err(e),
        }
    }

    fn value(&mut self, t: Ty, slot: Slot, c: Option<u8>, at: u32) -> Result<(), Error> {
        let n = self.to.node(t);
        match (n.kind(), c) {
            (Kind::Bool, Some(b't')) => {
                self.lit(b"true")?;
                self.to.set(slot, [1]);
                Ok(())
            }
            (Kind::Bool, Some(b'f')) => self.lit(b"false"),
            (Kind::F32 | Kind::F64, _) => self.float(n, slot, c, at),
            (Kind::S8 | Kind::U8 | Kind::S16 | Kind::U16 | Kind::S32 | Kind::U32 | Kind::S64 | Kind::U64, _) => self.int(n, slot, c, at),
            (Kind::Char, Some(b'"')) => self.char(slot, at),
            (Kind::String, Some(b'"')) => self.string(slot, at),
            (Kind::Enum, Some(b'"')) => {
                let i = self.find(n)?.ok_or(Error::new(Code::UnknownCase, at))?;
                self.to.put(slot, i as u64, n.disc_size());
                Ok(())
            }
            (Kind::Variant, Some(b'"')) if n.shorthand() => {
                let k = self.text()?;
                let tag = self.to.tag(&mut self.src, t, k, true, at)?;
                self.to.shorthand(t, slot, tag, at)
            }
            (Kind::Variant, Some(b'{')) if n.tag().is_some() => self.tagged(t, slot),
            (Kind::Variant | Kind::Result, Some(b'{')) => self.open(Op::Cased, t, slot, Ty::NONE),
            (Kind::Record, Some(b'{')) => {
                self.src.pos += 1;
                self.to.open_record(t, slot, at)
            }
            (Kind::Map, Some(b'{')) => self.open(Op::Map, t, slot, self.to.schemas.elem(t)),
            (Kind::List, Some(b'"')) if n.base64().is_some() => self.base64(n, slot, at),
            (Kind::List, Some(b'{')) if n.entries() => self.open(Op::Entries, t, slot, self.to.schemas.elem(t)),
            (Kind::List, Some(b'[')) if !n.entries() && n.base64().is_none() => {
                let op = if n.len() == 0 { Op::List } else { Op::Tuple };
                self.open(op, t, slot, self.to.schemas.elem(t))
            }
            (Kind::Tuple, Some(b'[')) => self.open(Op::Tuple, t, slot, Ty::NONE),
            (Kind::Flags, Some(b'[')) => {
                self.to.put(slot, 0, n.size());
                self.open(Op::Flags, t, slot, Ty::NONE)
            }
            _ => Err(self.mismatch()),
        }
    }

    /// Reads the `[` or `{` at the position, and opens a container of items or entries of the type
    /// `elem`.
    fn open(&mut self, op: Op, ty: Ty, slot: Slot, elem: Ty) -> Result<(), Error> {
        let size = if elem == Ty::NONE { 0 } else { self.to.node(elem).size() };
        self.src.pos += 1;
        self.to.open(op, ty, slot, elem, size, self.src.pos - 1)
    }

    fn int(&mut self, n: LayoutNode<'m>, slot: Slot, c: Option<u8>, at: u32) -> Result<(), Error> {
        let k = n.kind();
        let r = match c {
            Some(b'"') if matches!(k, Kind::S64 | Kind::U64) => {
                let t = self.text()?;
                let r = decimal(self.src.bytes(self.to.arena, t), false);
                self.drop_text(t);
                r.map_err(|c| if c == Code::Syntax { Code::WrongType } else { c })
            }
            Some(b'-' | b'0'..=b'9') => match self.number()? {
                (s, e, true) => decimal(&self.src.from(s)[..(e - s) as usize], true),
                _ => Err(Code::WrongType),
            },
            _ => return Err(self.mismatch()),
        };
        let (neg, mag) = r.map_err(|c| Error::new(c, at))?;
        let x = int_of(k, neg, mag).ok_or(Error::new(Code::OutOfRange, at))?;
        self.to.put(slot, x, n.size());
        Ok(())
    }

    fn float(&mut self, n: LayoutNode<'m>, slot: Slot, c: Option<u8>, at: u32) -> Result<(), Error> {
        let single = n.kind() == Kind::F32;
        let bits = match c {
            Some(b'"') => {
                let t = self.text()?;
                let x = match self.src.bytes(self.to.arena, t) {
                    b"NaN" => Some(f64::from_bits(NAN64)),
                    b"Infinity" => Some(f64::INFINITY),
                    b"-Infinity" => Some(f64::NEG_INFINITY),
                    _ => None,
                };
                self.drop_text(t);
                let x = x.ok_or(Error::new(Code::WrongType, at))?;
                if single && x.is_nan() {
                    NAN32 as u64
                } else if single {
                    (x as f32).to_bits() as u64
                } else {
                    x.to_bits()
                }
            }
            Some(b'-' | b'0'..=b'9') => {
                let (s, e, _) = self.number()?;
                let text = core::str::from_utf8(&self.src.from(s)[..(e - s) as usize]).unwrap();
                let (bits, finite) = if single {
                    let x: f32 = nearest(text);
                    (x.to_bits() as u64, x.is_finite())
                } else {
                    let x: f64 = nearest(text);
                    (x.to_bits(), x.is_finite())
                };
                if !finite {
                    return Err(Error::new(Code::OutOfRange, at));
                }
                bits
            }
            _ => return Err(self.mismatch()),
        };
        self.to.put(slot, bits, n.size());
        Ok(())
    }

    fn char(&mut self, slot: Slot, at: u32) -> Result<(), Error> {
        let t = self.text()?;
        let c = only_char(self.src.bytes(self.to.arena, t));
        self.drop_text(t);
        self.to.set(slot, c.ok_or(Error::new(Code::WrongLength, at))?.to_le_bytes());
        Ok(())
    }

    fn string(&mut self, slot: Slot, at: u32) -> Result<(), Error> {
        let start = self.to.arena.len();
        let len = self.unquote_value(at)?;
        self.to.set(slot, region(start, len).to_le_bytes());
        Ok(())
    }

    fn base64(&mut self, n: LayoutNode<'m>, slot: Slot, at: u32) -> Result<(), Error> {
        let start = self.to.arena.len();
        let text = self.unquote_value(at)?;
        let buf = &mut self.to.arena.as_bytes_mut()[start as usize..][..text as usize];
        let len = base64::decode(buf, n.base64().expect("a base64 list")).ok_or(Error::new(Code::BadBase64, at))?;
        self.to.arena.truncate(start + len);
        self.to.bytes(n, slot, start, at)
    }

    #[inline(always)]
    fn more(&mut self, close: u8) -> Result<bool, Error> {
        let c = self.peek();
        if c == Some(close) {
            self.src.pos += 1;
            return Ok(false);
        }
        if self.to.fr.count > 0 {
            if c != Some(b',') {
                return self.syntax();
            }
            self.src.pos += 1;
        }
        self.to.fr.count += 1;
        self.peek();
        Ok(true)
    }

    fn member(&mut self) -> Result<Option<(Text, u32)>, Error> {
        if !self.more(b'}')? {
            return Ok(None);
        }
        if self.peek() != Some(b'"') {
            return self.syntax();
        }
        let k = self.text()?;
        if self.peek() != Some(b':') {
            return self.syntax();
        }
        self.src.pos += 1;
        self.peek();
        Ok(Some((k, self.src.pos)))
    }

    fn list_step(&mut self) -> Result<(), Error> {
        if !self.more(b']')? {
            return self.to.close_list();
        }
        let slot = self.to.stage(self.src.pos)?;
        self.to.level = self.to.fr.level as u32;
        self.begin(self.to.fr.aux, slot)
    }

    fn tuple_step(&mut self) -> Result<(), Error> {
        let fr = self.to.fr;
        let n = self.to.node(fr.ty);
        let fixed = n.kind() == Kind::List;
        let len = if fixed { n.len() } else { n.fields() };
        if !self.more(b']')? {
            if fr.count != len {
                return Err(Error::new(Code::WrongLength, fr.at));
            }
            self.to.close(fr.base);
            return Ok(());
        }
        let i = fr.count;
        if i == len {
            return Err(Error::new(Code::WrongLength, self.src.pos));
        }
        let (t, off) = match fixed {
            true => (fr.aux, i * fr.next),
            false => {
                let f = self.to.schemas.field(fr.ty, i);
                (f.ty, f.offset)
            }
        };
        self.to.level = fr.level as u32;
        self.begin(t, fr.slot().plus(off))
    }

    fn flags_step(&mut self) -> Result<(), Error> {
        if !self.more(b']')? {
            self.to.close(self.to.fr.base);
            return Ok(());
        }
        let fr = self.to.fr;
        if self.peek() != Some(b'"') {
            return Err(self.mismatch_in(fr.level as u32));
        }
        let at = self.src.pos;
        let bit = self.find(self.to.node(fr.ty))?.ok_or(Error::new(Code::UnknownCase, at))?;
        if self.to.test_and_set(fr.slot(), bit) {
            return Err(Error::new(Code::DuplicateFlag, at));
        }
        Ok(())
    }

    fn cased_step(&mut self) -> Result<(), Error> {
        let fr = self.to.fr;
        let Some((k, at)) = self.member()? else {
            if fr.next == 0 {
                return Err(Error::new(Code::WrongLength, fr.at));
            }
            self.to.close(fr.base);
            return Ok(());
        };
        let n = self.to.node(fr.ty);
        if fr.next == 1 {
            let same = self.src.bytes(self.to.arena, k) == n.name(fr.aux.index);
            return Err(Error::new(if same { Code::DuplicateKey } else { Code::WrongLength }, at));
        }
        let i = n.find(self.src.bytes(self.to.arena, k));
        self.drop_text(k);
        let i = i.ok_or(Error::new(Code::UnknownCase, at))?;
        (self.to.fr.next, self.to.fr.aux.index) = (1, i);
        self.to.put(fr.slot(), i as u64, n.disc_size());
        self.to.level = fr.level as u32;
        match self.to.schemas.case(fr.ty, i) {
            Some(p) => self.begin(p, fr.slot().plus(n.payload_offset())),
            None if self.peek() == Some(b'n') => self.lit(b"null"),
            None => Err(self.mismatch()),
        }
    }

    fn tagged(&mut self, t: Ty, slot: Slot) -> Result<(), Error> {
        let at = self.src.pos;
        let n = self.to.node(t);
        self.src.look = at;
        let (v, first) = self.find_tag(n.tag().expect("a tagged variant"))?;
        self.src.pos = v;
        if self.peek() != Some(b'"') {
            return Err(self.mismatch_in(self.to.level + 2));
        }
        let k = self.text()?;
        let tag = self.to.tag(&mut self.src, t, k, first, v)?;
        self.src.look = NONE;
        if !first {
            self.src.pos = at + 1;
        }
        self.to.open_tagged(t, slot, tag, first, at)
    }

    fn find_tag(&mut self, tag: &[u8]) -> Result<(u32, bool), Error> {
        let at = self.src.pos;
        self.src.pos += 1;
        for i in 0.. {
            let c = self.peek();
            if c == Some(b'}') {
                return Err(Error::new(Code::MissingField, at));
            }
            if i > 0 {
                if c != Some(b',') {
                    return self.syntax();
                }
                self.src.pos += 1;
            }
            if self.peek() != Some(b'"') {
                return self.syntax();
            }
            let k = self.text()?;
            let hit = self.src.bytes(self.to.arena, k) == tag;
            self.drop_text(k);
            if self.peek() != Some(b':') {
                return self.syntax();
            }
            self.src.pos += 1;
            self.peek();
            if hit {
                let v = self.src.pos;
                self.src.pos = at;
                return Ok((v, i == 0));
            }
            self.skip(self.to.level + 2)?;
        }
        unreachable!()
    }

    fn record_step(&mut self) -> Result<(), Error> {
        let Some((k, at)) = self.member()? else {
            return self.to.close_record();
        };
        let fr = self.to.fr;
        let key = self.src.bytes(self.to.arena, k);
        if fr.op == Op::Tagged && Some(key) == self.to.node(fr.aux).tag() {
            self.drop_text(k);
            self.to.mark_tag(at);
            return self.skip(fr.level as u32);
        }
        let i = if fr.ty == Ty::NONE { None } else { self.to.node(fr.ty).field_named(fr.next, key) };
        let Some(i) = i else {
            let e = self.to.rest(at)?;
            let slot = self.to.stage_rest(e, at)?;
            return self.entry(e, slot, k, at);
        };
        self.drop_text(k);
        let (t, slot) = self.to.member(i, at);
        self.to.level = fr.level as u32;
        self.begin(t, slot)
    }

    fn map_step(&mut self) -> Result<(), Error> {
        let Some((k, at)) = self.member()? else {
            return self.to.close_map();
        };
        let slot = self.to.stage(at)?;
        self.to.level = self.to.fr.level as u32;
        self.entry(self.to.fr.aux, slot, k, at)
    }

    /// Writes the key `k` of an entry of the type `e`, and begins its value.
    fn entry(&mut self, e: Ty, slot: Slot, k: Text, at: u32) -> Result<(), Error> {
        let key = match self.to.key_kind(e) {
            Kind::String => self.src.keep(self.to.arena, k, at)?,
            kind => {
                let key = key_bits(kind, self.src.bytes(self.to.arena, k)).map_err(|c| Error::new(c, at))?;
                self.drop_text(k);
                key
            }
        };
        let (t, slot) = self.to.entry(e, slot, key, at)?;
        self.begin(t, slot)
    }
}

struct Emit<'e, 'a, O: Output> {
    v: Value<'a>,
    out: &'e mut O,
    start: u64,
    frames: &'e mut Frames,
}

impl<'a, O: Output> Emit<'_, 'a, O> {
    fn run(&mut self, ty: Ty, off: u32) -> Result<(), Error> {
        self.begin(ty, off)?;
        while self.frames.depth > 0 {
            match self.frames.top().op {
                walk::Op::List => self.list_step()?,
                walk::Op::Tuple => self.tuple_step()?,
                walk::Op::Record => self.record_step()?,
                walk::Op::Cased => self.cased_step()?,
                walk::Op::Map => self.map_step()?,
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn node(&self, t: Ty) -> LayoutNode<'a> {
        self.v.node(t)
    }

    fn fail<T>(&self, code: Code) -> Result<T, Error> {
        Err(Error::new(code, (self.out.written() - self.start) as u32))
    }

    fn begin(&mut self, t: Ty, off: u32) -> Result<(), Error> {
        let v = self.v;
        match v.follow(t, off, |t, i, p, at| quoted(v, t, i, p, at)) {
            Ok(Some((t, off))) => self.value(t, off),
            Ok(None) => {
                self.out.put(b"null");
                Ok(())
            }
            Err(c) => self.fail(c),
        }
    }

    fn leaf(&mut self, n: LayoutNode<'a>, off: u32) {
        let v = self.v.view(off);
        match n.kind() {
            Kind::Bool => self.out.put(if v.u8(0) != 0 { b"true" } else { b"false" }),
            Kind::S8 => self.int(v.s8(0) < 0, v.s8(0).unsigned_abs() as u64),
            Kind::S16 => self.int(v.s16(0) < 0, v.s16(0).unsigned_abs() as u64),
            Kind::S32 => self.int(v.s32(0) < 0, v.s32(0).unsigned_abs() as u64),
            Kind::S64 => self.int(v.s64(0) < 0, v.s64(0).unsigned_abs()),
            Kind::U8 | Kind::U16 | Kind::U32 | Kind::U64 => self.int(false, v.uint(0, n.size())),
            Kind::F32 => self.float(v.f32(0).to_bits() as u64, true),
            Kind::F64 => self.float(v.f64(0).to_bits(), false),
            Kind::Char => self.string(v.char(0).encode_utf8(&mut [0; 4]).as_bytes()),
            Kind::String => self.string(Str(v).bytes()),
            Kind::Enum => self.string(n.name(v.uint(0, n.size()) as u32)),
            _ => unreachable!("not a leaf"),
        }
    }

    fn value(&mut self, t: Ty, off: u32) -> Result<(), Error> {
        let n = self.node(t);
        if is_leaf(n.kind()) {
            self.leaf(n, off);
            return Ok(());
        }
        let v = self.v;
        match n.kind() {
            Kind::Flags => self.flags(n, off),
            Kind::List if n.base64().is_some() => {
                let (ptr, len) = v.items(n, off);
                self.out.put(b"\"");
                base64::encode(&v.mem[ptr as usize..][..len as usize], n.base64().unwrap(), self.out);
                self.out.put(b"\"");
            }
            Kind::List if !n.entries() => {
                let e = v.schemas.elem(t);
                let (ptr, len) = v.items(n, off);
                self.open(b'[', Frame { op: walk::Op::List, off: ptr, n: len, aux: e, skip: v.node(e).size(), ..Default::default() });
            }
            Kind::List | Kind::Map => {
                let e = v.schemas.elem(t);
                let ((ptr, len), size) = (v.items(n, off), v.node(e).size());
                self.open(b'{', Frame { op: walk::Op::Map, off: ptr, n: len, aux: e, skip: size, ..Default::default() });
                if n.kind() == Kind::List {
                    self.entries_unique(e, ptr, len, size)?;
                }
            }
            Kind::Record => {
                self.open(b'{', Frame { op: walk::Op::Record, ty: t, off, n: n.fields(), aux: Ty::NONE, skip: NONE, ..Default::default() });
            }
            Kind::Tuple => self.open(b'[', Frame { op: walk::Op::Tuple, ty: t, off, n: n.fields(), ..Default::default() }),
            Kind::Variant if n.tag().is_some() => return self.tagged(t, off),
            Kind::Variant | Kind::Result => {
                self.open(b'{', Frame { op: walk::Op::Cased, ty: t, off, ..Default::default() });
                self.write_key(n.name(v.view(off).uint(0, n.disc_size()) as u32));
            }
            Kind::Trusted => return self.fail(Code::Unrepresentable),
            _ => unreachable!("an option, box or untagged variant, followed by begin"),
        }
        Ok(())
    }

    fn open(&mut self, c: u8, f: Frame) {
        self.out.put(&[c]);
        self.frames.push(f);
    }

    fn close(&mut self, c: u8) -> Result<(), Error> {
        self.out.put(&[c]);
        self.frames.depth -= 1;
        Ok(())
    }

    fn comma(&mut self) {
        if !matches!(self.out.last_byte(), Some(b'[' | b'{')) {
            self.out.put(b",");
        }
    }

    fn write_key(&mut self, k: &[u8]) {
        self.comma();
        self.string(k);
        self.out.put(b":");
    }

    fn list_step(&mut self) -> Result<(), Error> {
        let fr = *self.frames.top();
        if fr.i == fr.n {
            return self.close(b']');
        }
        let el = self.node(fr.aux);
        if is_leaf(el.kind()) {
            for i in 0..fr.n {
                if i > 0 {
                    self.out.put(b",");
                }
                self.leaf(el, fr.off + i * fr.skip);
            }
            return self.close(b']');
        }
        self.frames.top().i += 1;
        self.comma();
        self.begin(fr.aux, fr.off + fr.i * fr.skip)
    }

    fn tuple_step(&mut self) -> Result<(), Error> {
        let fr = *self.frames.top();
        if fr.i == fr.n {
            return self.close(b']');
        }
        self.frames.top().i += 1;
        self.comma();
        let field = self.v.schemas.field(fr.ty, fr.i);
        self.begin(field.ty, fr.off + field.offset)
    }

    fn cased_step(&mut self) -> Result<(), Error> {
        let fr = *self.frames.top();
        if fr.i == 1 {
            return self.close(b'}');
        }
        self.frames.top().i = 1;
        match self.v.schemas.chosen(fr.ty, self.v.view(fr.off)).1 {
            Some(p) => self.begin(p, fr.off + self.node(fr.ty).payload_offset()),
            None => {
                self.out.put(b"null");
                Ok(())
            }
        }
    }

    fn map_step(&mut self) -> Result<(), Error> {
        let fr = *self.frames.top();
        if fr.i == fr.n {
            return self.close(b'}');
        }
        self.frames.top().i += 1;
        self.entry(fr.aux, fr.off + fr.i * fr.skip, None)
    }

    fn entries_unique(&mut self, e: Ty, ptr: u32, n: u32, size: u32) -> Result<(), Error> {
        match self.v.repeat(self.out, e, ptr, n, size) {
            Ok(None) => Ok(()),
            Ok(Some(k)) => {
                self.write_key(key_text(k, &mut [0; 21]));
                self.fail(Code::DuplicateKey)
            }
            Err(c) => self.fail(c),
        }
    }

    /// Writes an entry. One of a rest field has the record that it is in, and the variant of that.
    fn entry(&mut self, e: Ty, off: u32, rest: Option<(Ty, Ty)>) -> Result<(), Error> {
        let mut buf = [0; 21];
        let (k, t, off) = self.v.entry(e, off);
        let k = key_text(k, &mut buf);
        self.write_key(k);
        if rest.is_some_and(|(rec, variant)| self.v.collides(k, rec, variant)) {
            return self.fail(Code::DuplicateKey);
        }
        self.begin(t, off)
    }

    fn record_step(&mut self) -> Result<(), Error> {
        let fr = *self.frames.top();
        let (ty, mut i, mut j) = (fr.ty, fr.i, fr.j);
        while i < fr.n {
            let field = self.v.schemas.field(ty, i);
            let (t, at) = self.v.deref(field.ty, fr.off + field.offset);
            let u = self.node(t);
            match self.node(ty).field_names().get(i) {
                _ if i == fr.skip => {}
                Some(_) if u.kind() == Kind::Option && self.v.is_none(at) => {}
                Some((name, len)) => {
                    self.write_key(&name[..len as usize]);
                    if !is_leaf(u.kind()) {
                        self.frames.top().i = i + 1;
                        return self.begin(t, at);
                    }
                    self.leaf(u, at);
                }
                None => {
                    let e = self.v.schemas.elem(t);
                    let ((ptr, len), size) = (self.v.items(u, at), self.node(e).size());
                    if j < len {
                        if j == 0 && u.kind() == Kind::List {
                            self.entries_unique(e, ptr, len, size)?;
                        }
                        let top = self.frames.top();
                        (top.i, top.j) = (i, j + 1);
                        return self.entry(e, ptr + j * size, Some((ty, fr.aux)));
                    }
                }
            }
            (i, j) = (i + 1, 0);
        }
        self.close(b'}')
    }

    fn tagged(&mut self, t: Ty, off: u32) -> Result<(), Error> {
        let n = self.node(t);
        let r = self.v.tagged(t, off).or_else(|c| self.fail(c))?;
        if n.shorthand() && (0..r.fields).all(|i| i == r.skip || !self.v.has_member(r.ty, r.off, i)) {
            self.string(r.name);
            return Ok(());
        }
        self.open(b'{', Frame { op: walk::Op::Record, ty: r.ty, off: r.off, n: r.fields, aux: t, skip: r.skip, ..Default::default() });
        self.write_key(n.tag().expect("a tagged variant"));
        self.string(r.name);
        Ok(())
    }

    fn flags(&mut self, n: LayoutNode<'a>, off: u32) {
        let bits = self.v.view(off).uint(0, n.size());
        self.out.put(b"[");
        for (i, name) in n.names().enumerate() {
            if bits >> i & 1 == 1 {
                self.comma();
                self.string(name);
            }
        }
        self.out.put(b"]");
    }

    fn string(&mut self, s: &[u8]) {
        write_string(self.out, s)
    }

    fn int(&mut self, neg: bool, m: u64) {
        write_int(self.out, neg, m)
    }

    fn float(&mut self, bits: u64, single: bool) {
        write_float(self.out, bits, single)
    }
}

/// Fails if the payload of the case `i` of the untagged variant `t`, which is of the type `p`, is a
/// number that JSON writes as a string which decodes as another case, or as none.
fn quoted(v: Value<'_>, t: Ty, i: u32, p: Ty, off: u32) -> Result<(), Code> {
    let (p, off) = v.deref(p, off);
    let x = v.view(off);
    let other = v.node(t).class(3).is_some_and(|c| c != i);
    let quoted = match v.node(p).kind() {
        Kind::S64 => x.s64(0).unsigned_abs() > SAFE_MAX && other,
        Kind::U64 => x.u64(0) > SAFE_MAX && other,
        Kind::F32 => !x.f32(0).is_finite(),
        Kind::F64 => !x.f64(0).is_finite(),
        _ => false,
    };
    if quoted { Err(Code::Unrepresentable) } else { Ok(()) }
}

pub(crate) fn write_string(out: &mut impl Output, s: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.put(b"\"");
    let mut i = 0;
    while i < s.len() {
        let run = plain_run(&s[i..]);
        out.put(&s[i..i + run]);
        i += run;
        let Some(&c) = s.get(i) else { break };
        match c {
            b'"' => out.put(b"\\\""),
            b'\\' => out.put(b"\\\\"),
            b'\n' => out.put(b"\\n"),
            b'\r' => out.put(b"\\r"),
            b'\t' => out.put(b"\\t"),
            0x08 => out.put(b"\\b"),
            0x0c => out.put(b"\\f"),
            c => out.put(&[b'\\', b'u', b'0', b'0', HEX[c as usize >> 4], HEX[c as usize & 15]]),
        }
        i += 1;
    }
    out.put(b"\"");
}

pub(crate) fn write_int(out: &mut impl Output, neg: bool, m: u64) {
    let mut buf = [0; 21];
    let s = itoa(&mut buf, neg, m);
    if m > SAFE_MAX {
        write_string(out, s);
    } else {
        out.put(s);
    }
}

/// Writes the float `bits`, an `f32` if `single`, as the `Number::toString` of ECMAScript does. NaN
/// and the infinities are strings.
pub(crate) fn write_float(out: &mut impl Output, bits: u64, single: bool) {
    let x = if single { f32::from_bits(bits as u32) as f64 } else { f64::from_bits(bits) };
    if !x.is_finite() {
        return out.put(match x {
            f64::INFINITY => b"\"Infinity\"",
            f64::NEG_INFINITY => b"\"-Infinity\"",
            _ => b"\"NaN\"",
        });
    }
    let Decimal { digits, len, point } = shortest(bits, single);
    // The number starts after the sign. A copy of 16 or 17 digits is faster than one of `len`, and
    // the bytes past the end are not written.
    let mut text = [b'0'; 40];
    text[0] = b'-';
    let end = if len as i32 <= point && point <= 21 {
        text[1..18].copy_from_slice(&digits[..17]);
        1 + point as usize
    } else if 0 < point && point <= 21 {
        let n = point as usize;
        text[1..17].copy_from_slice(&digits[..16]);
        text[1 + n] = b'.';
        text[2 + n..18 + n].copy_from_slice(&digits[n..n + 16]);
        2 + len
    } else if -6 < point && point <= 0 {
        let at = 3 + -point as usize;
        text[2] = b'.';
        text[at..at + 17].copy_from_slice(&digits[..17]);
        at + len
    } else {
        text[1] = digits[0];
        text[2] = b'.';
        text[3..19].copy_from_slice(&digits[1..17]);
        let at = if len == 1 { 2 } else { 2 + len };
        text[at] = b'e';
        text[at + 1] = if point > 0 { b'+' } else { b'-' };
        let mut exp = (point - 1).unsigned_abs();
        let end = at + 3 + (exp >= 10) as usize + (exp >= 100) as usize;
        for c in text[at + 2..end].iter_mut().rev() {
            *c = b'0' + (exp % 10) as u8;
            exp /= 10;
        }
        end
    };
    out.put(&text[x.is_sign_positive() as usize..end]);
}

/// The float nearest to `text`, which is digits with an optional sign, point and exponent. A tie
/// goes to the even float, and a number past the largest float is an infinity.
pub(crate) fn nearest<F: FromStr<Err = ParseFloatError>>(text: &str) -> F {
    // `parse` misreads an exponent of 655,360 or more. In a shorter text such a number is still 0
    // or an infinity.
    if text.len() < 655_360 {
        return text.parse().expect("a number");
    }
    let (mantissa, e) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let past = if e.starts_with('-') { i64::MIN / 2 } else { i64::MAX / 2 };
    let point = mantissa.find('.').unwrap_or(mantissa.len());
    let first = mantissa.find(|c| matches!(c, '1'..='9')).unwrap_or(mantissa.len());
    let x10 = e.parse().unwrap_or(past) + point as i64 - first as i64 + (first > point) as i64;
    // A tie between two floats has at most 768 digits. Past those, any digit but 0 breaks the tie.
    let mut digits = mantissa[first..].bytes().filter(|&b| b != b'.');
    let mut near = String::from(if text.starts_with('-') { "-0." } else { "0." });
    near.extend(digits.by_ref().take(768).map(char::from));
    near.push(if digits.any(|b| b != b'0') { '1' } else { '0' });
    write!(near, "e{}", x10.clamp(-9999, 9999)).unwrap();
    near.parse().expect("a number")
}

#[cfg(all(test, feature = "compile"))]
mod tests {
    use crate::codec::input::WINDOW;
    use crate::view::View;

    #[test]
    fn decode_in_a_builder() {
        use crate::schemas::leak_link;
        use crate::view::{Arena, Place};
        let doc = br#"{"$schema":"laze:schema","$package":"example:case","names":{"$type":"list","of":"string"}}"#;
        let t = leak_link(doc).get("names").unwrap();
        let mut a = Arena::new();
        let list = a.alloc_raw(8, 4).unwrap();
        let e = a.stage(0, 0, 4).unwrap();
        Place { arena: &mut a, off: e }.put_u32(0, 7);
        let mut work = Arena::new();
        assert_eq!(super::decode(t, br#"["a",1]"#, &mut a).map_err(|e| e.code), Err(super::Code::WrongType));
        let off = super::decode(t, br#"["a","b"]"#, &mut a).unwrap();
        let (ptr, n) = a.finish(0, 1, 4, 4, None).unwrap();
        let mut p = Place { arena: &mut a, off: list };
        p.put_u32(0, ptr);
        p.put_u32(4, n);
        let mem = a.as_bytes();
        let u32_at = |at: u32| crate::linked::u32_at(mem, at as usize);
        assert_eq!((u32_at(list + 4), u32_at(u32_at(list))), (1, 7));
        let mut out = Vec::new();
        super::encode(&mut work, t, View { mem, off }, &mut out).unwrap();
        assert_eq!(out, br#"["a","b"]"#);
    }

    #[test]
    fn pointer_of_text_decoding_did_not_read() {
        let deep = [b'['; 65];
        for text in [&b"]"[..], b"1,", b"{}}", &deep] {
            let r = std::panic::catch_unwind(|| super::decode_pointer(text, super::Error::new(super::Code::Syntax, text.len() as u32)).to_string());
            let msg = *r.expect_err("a panic").downcast::<&str>().expect("a message");
            assert!(msg.contains("text decoding did not read"), "{msg}");
        }
    }

    #[test]
    fn text_in_pieces() {
        use crate::link::{Refused, Source};
        use crate::schemas::leak_link;
        use crate::view::Arena;
        use crate::RESERVED;
        struct Pieces<'a> {
            text: &'a [u8],
            sizes: core::iter::Cycle<core::slice::Iter<'a, usize>>,
        }
        impl Source for Pieces<'_> {
            fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
                let n = (*self.sizes.next().unwrap()).min(buf.len()).min(self.text.len());
                buf[..n].copy_from_slice(&self.text[..n]);
                self.text = &self.text[n..];
                Ok(n)
            }
        }
        let doc = br#"{"$schema":"laze:schema","$package":"example:case",
            "shape":{"$type":"variant","$json":{"tag":"kind"},"circle":"circle","named":"named"},
            "circle":{"$type":"record","r":"f64","note":"string"},
            "named":{"$type":"record","name":"string","tags":{"$type":"map","key":"string","value":"u32"}},
            "shapes":{"$type":"list","of":"shape"}}"#;
        let shapes = leak_link(doc).get("shapes").unwrap();
        let shape = |i: usize| match i % 2 {
            0 => format!(r#"{{"note":"{}\u00e9\n","r":{i}.5e1,"kind":"circle"}}"#, "x".repeat(i % 97)),
            _ => format!(r#"{{"kind":"named","name":"n{i}","tags":{{"a":{i},"b\"c":2}}}}"#),
        };
        let text = format!("[{}]", (0..4000).map(shape).collect::<Vec<_>>().join(", "));
        assert!(text.len() > 4 * WINDOW);
        let mut whole = Arena::new();
        let want = super::decode(shapes, text.as_bytes(), &mut whole);
        assert!(want.is_ok(), "{want:?}");
        for sizes in [&[1][..], &[3, 7], &[WINDOW - 1, 5]] {
            let mut a = Arena::new();
            let text = &mut Pieces { text: text.as_bytes(), sizes: sizes.iter().cycle() };
            let got = super::decode_from(&mut Arena::new(), shapes, text, &mut a);
            assert_eq!((got, a.as_bytes()), (want, whole.as_bytes()), "{sizes:?}");
        }
        let window = || Arena::with_max(RESERVED + WINDOW as u32);
        assert_eq!(super::decode_from(&mut window(), shapes, &mut text.as_bytes(), &mut Arena::new()), want);
        let tags: Vec<String> = (0..3000).map(|i| format!(r#""k{i}":{i}"#)).collect();
        let (tags, too_large) = (tags.join(","), Err(super::Code::TooLarge));
        let first = format!(r#"[{{"kind":"named","name":"n","tags":{{{tags}}}}}]"#);
        let last = format!(r#"[{{"name":"n","tags":{{{tags}}},"kind":"named"}}]"#);
        assert!(first.len() > WINDOW);
        let decode = |text: &str| super::decode_from(&mut window(), shapes, &mut text.as_bytes(), &mut Arena::new()).map_err(|e| e.code);
        assert!(decode(&first).is_ok());
        assert_eq!(decode(&last), too_large, "the window keeps the object while it finds the tag");
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn a_text_past_the_limit() {
        use crate::view::Arena;
        let text = vec![0; 1 << 32];
        let e = super::decode(crate::formats::meta::TYPE_SCHEMA, &text, &mut Arena::new()).unwrap_err();
        assert_eq!(e, super::Error::new(super::Code::TooLarge, 0));
    }

    #[test]
    fn the_nearest_to_a_long_number() {
        for n in [655_300, 700_000] {
            let zeros = "0".repeat(n);
            let e = n + 1;
            for (text, want) in [
                (format!("1{zeros}e-{n}"), 1.0),
                (format!("-15{zeros}E-{e}"), -1.5),
                (format!("0.{zeros}25e+{e}"), 2.5),
                (format!("0.{zeros}e99999999999999999999"), 0.0),
                (format!("1.{zeros}e-99999999999999999999"), 0.0),
                (format!("1.{zeros}e99999999999999999999"), f64::INFINITY),
                (format!("9007199254740993.{zeros}"), 9007199254740992.0),
                (format!("9007199254740993.{zeros}1"), 9007199254740994.0),
            ] {
                assert_eq!(super::nearest::<f64>(&text), want, "{}, {n} zeros", text.replace(&zeros, ""));
            }
        }
    }

    #[test]
    fn text_ends_with_the_window() {
        use crate::schemas::leak_link;
        use crate::view::Arena;
        let doc = br#"{"$schema":"laze:schema","$package":"example:case",
            "strs":{"$type":"list","of":"string"},"nums":{"$type":"list","of":"f64"},
            "tags":{"$type":"map","key":"string","value":"u32"}}"#;
        let l = leak_link(doc);
        for (name, open, item) in [("strs", "[", r#""a]","#), ("nums", "[", "1.5e1,"), ("tags", "{", r#""a":1,"#)] {
            let t = l.get(name).unwrap();
            for pad in 0..item.len() {
                let text = format!("{}{open}{}", " ".repeat(pad), item.repeat(WINDOW));
                let text = &text.as_bytes()[..WINDOW];
                let want = super::decode(t, text, &mut Arena::new());
                assert!(want.is_err());
                let got = super::decode_from(&mut Arena::new(), t, &mut &*text, &mut Arena::new());
                assert_eq!(got, want, "{name} {pad}");
            }
        }
    }

    #[test]
    fn a_long_option_chain() {
        use crate::schemas::leak_link;
        use crate::view::Arena;
        use core::fmt::Write as _;
        let n = 66_000;
        let mut doc = String::from(r#"{"$schema":"laze:schema","$package":"example:case""#);
        for i in 0..n {
            write!(doc, r#","o{i}":{{"$type":"option","of":"o{}"}}"#, i + 1).unwrap();
        }
        write!(doc, r#","o{n}":"u8"}}"#).unwrap();
        let t = leak_link(doc.as_bytes()).get("o0").unwrap();
        let mut a = Arena::new();
        let mut work = Arena::new();
        let off = super::decode(t, b"7", &mut a).unwrap();
        let mut out = Vec::new();
        super::encode(&mut work, t, View { mem: a.as_bytes(), off }, &mut out).unwrap();
        assert_eq!(out, b"7");
    }
}
