use super::memory::{Cell, Memory, Record, FRAMES, OUT, REGIONS};
use super::read::{item, key, text, value};
use super::strings::Short;
use super::{kind, Counters, Frame, Limits, Machine, Run, Sizes, Slot, Stop, MAX_COMPARE_DEPTH};
use crate::codec::output::Output as _;
use crate::json::itoa;
use crate::formats::program::{Escaper, Program};
use crate::templates::escape::{self, Escaped, Fill};
use crate::link::{Sink, Values};
use crate::templates::CHUNK;
use crate::view::{self, ValidateError};
use crate::Text;

/// The sinks of a render, and what it has written.
pub(crate) struct Out<'r> {
    pub(crate) sink: &'r mut dyn Sink,
    pub(crate) reports: Option<&'r mut dyn Values>,
    /// The offset in `reported` of the report of each hole that can report, by the func and pc of
    /// its `emit`.
    pub(crate) holes: &'r [(u64, u32)],
    pub(crate) reported: &'r [u8],
    pub(crate) output: u64,
    pub(crate) depth: u32,
    pub(crate) written: u64,
    /// The open define calls whose output is held as a value.
    pub(crate) held: u32,
}

/// Marks a define call that writes to the output of the render.
pub(crate) const STREAMED: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Call {
    pub(crate) func: u32,
    pub(crate) pc: u32,
    pub(crate) base: u32,
    pub(crate) sp: u32,
    pub(crate) mark: u32,
}

impl Record for Call {
    const CELLS: usize = 2;

    #[inline]
    fn load(c: &[Cell]) -> Call {
        let u32_at = |c: &Cell, at: usize| u32::from_le_bytes(c[at..at + 4].try_into().unwrap());
        Call { func: u32_at(&c[0], 0), pc: u32_at(&c[0], 4), base: u32_at(&c[0], 8), sp: u32_at(&c[0], 12), mark: u32_at(&c[1], 0) }
    }

    #[inline]
    fn store(self, c: &mut [Cell]) {
        for (at, v) in [self.func, self.pc, self.base, self.sp].into_iter().enumerate() {
            c[0][4 * at..][..4].copy_from_slice(&v.to_le_bytes());
        }
        c[1][..4].copy_from_slice(&self.mark.to_le_bytes());
    }
}

impl Machine<'_> {
    pub(crate) fn start(&mut self, sizes: &Sizes, args: usize) -> Result<(), Stop> {
        let mut want = [0; REGIONS];
        want[OUT] = 2 * CHUNK;
        self.ready(&Machine::plan(sizes, args, [0; REGIONS], want), Limits { steps: 0, bytes: 0, output: 0, depth: 0 })
    }

    pub(crate) fn validate(&mut self, t: crate::Type<'_>, mem: &[u8], off: u32) -> Result<Result<(u64, u64), view::Error>, Stop> {
        validated(t.validate_in(mem, off, self.memory.claims()))
    }

    pub(crate) fn stopped_at(&self, p: Program<'_>) -> u32 {
        let (func, pc) = self.at;
        let spans = p.funcs().get(func).spans();
        let k = crate::templates::last(spans.len() / 2, |k| spans.get(2 * k) <= pc);
        spans.get(2 * k + 1)
    }

    #[inline]
    pub(super) fn cut(&mut self, o: &mut Out, all: bool) -> Result<(), Stop> {
        if !all && self.memory.used(OUT) < CHUNK {
            return Ok(());
        }
        self.flush(o, all)
    }

    #[inline(never)]
    pub(crate) fn flush(&mut self, o: &mut Out, all: bool) -> Result<(), Stop> {
        if o.held > 0 {
            return Ok(());
        }
        let len = self.memory.used(OUT);
        let mut at = 0;
        while len - at >= CHUNK || (all && at < len) {
            let end = (at + CHUNK).min(len);
            o.sink.write(&self.memory.region(OUT)[at..end]).map_err(|_| Stop::Refused)?;
            at = end;
        }
        if at > 0 {
            self.memory.region_mut(OUT).copy_within(at..len, 0);
            self.memory.set_used(OUT, len - at);
        }
        Ok(())
    }

    fn put(&mut self, run: &Run, o: &mut Out, h: Hole) -> Result<bool, Stop> {
        let (buffered, left) = (o.held > 0, self.left(o));
        let mut buf = [0; 4];
        let (most, used) = (h.most(), self.memory.used(OUT));
        if most > left || most > (16 * self.memory.at(OUT).1 - used) as u64 {
            let mut n = 0u64;
            h.escaped(run, self.memory.bytes(), &mut buf).write(&mut n);
            if most > left {
                pay(&mut self.counters, buffered, o, n)?;
            }
            self.memory.room(OUT, n as usize, 0)?;
        }
        let (built, out) = self.memory.split(OUT);
        let mut fill = Fill { to: &mut out[used..], n: 0 };
        let filtered = h.escaped(run, built, &mut buf).write(&mut fill);
        let n = fill.n;
        self.memory.set_used(OUT, used + n);
        if most <= left {
            pay(&mut self.counters, buffered, o, n as u64).expect("bytes that fit");
        }
        Ok(filtered)
    }

    #[inline(never)]
    pub(super) fn text_op(&mut self, run: &Run, o: &mut Out, a: u32) -> Result<(), Stop> {
        let s = run.bound.consts[a as usize];
        self.counters.read_bytes(s.a as u64)?;
        self.put(run, o, Hole::Value(Escaper::Verbatim, s))?;
        self.cut(o, false)
    }

    #[inline]
    pub(super) fn emit(&mut self, run: &Run, o: &mut Out, esc: Escaper, v: Slot) -> Result<(), Stop> {
        if v.tag() == kind::STR && matches!(esc, Escaper::Verbatim | Escaper::Text) {
            self.counters.read_bytes(v.a as u64)?;
            self.put(run, o, Hole::Value(esc, v))?;
            return self.cut(o, false);
        }
        self.emit_any(run, o, esc, v)
    }

    #[inline(never)]
    fn emit_any(&mut self, run: &Run, o: &mut Out, esc: Escaper, v: Slot) -> Result<(), Stop> {
        if v.is_error() {
            return Err(Stop::Render(self.error_text(run, v)));
        }
        if esc == Escaper::Json {
            return self.json(run, o, v);
        }
        let mut digits = [0; 21];
        let h = match v.tag() {
            kind::STR => {
                self.counters.read_bytes(v.a as u64)?;
                Hole::Value(esc, v)
            }
            kind::INT => Hole::Bytes(Escaped::Value(esc, itoa(&mut digits, (v.b as i64) < 0, (v.b as i64).unsigned_abs()))),
            kind::UINT => Hole::Bytes(Escaped::Value(esc, itoa(&mut digits, false, v.b))),
            k => unreachable!("a hole of a value of kind {k}"),
        };
        if self.put(run, o, h)? {
            let key = (self.at.0 as u64) << 32 | self.at.1 as u64;
            let k = o.holes.binary_search_by_key(&key, |h| h.0).expect("a report for each hole that reports");
            let report = view::View { mem: o.reported, off: o.holes[k].1 };
            if let Some(reports) = o.reports.as_deref_mut() {
                reports.put(report).map_err(|_| Stop::Refused)?;
            }
        }
        self.cut(o, false)
    }

    fn put_json(&mut self, run: &Run, o: &mut Out, b: &[u8]) -> Result<(), Stop> {
        self.put(run, o, Hole::Bytes(Escaped::Script(b)))?;
        self.cut(o, false)
    }

    fn put_json_string(&mut self, run: &Run, o: &mut Out, s: Slot) -> Result<(), Stop> {
        self.counters.read_bytes(s.a as u64)?;
        self.put(run, o, Hole::JsonString(s))?;
        self.cut(o, false)
    }

    fn json(&mut self, run: &Run, o: &mut Out, v: Slot) -> Result<(), Stop> {
        self.memory.truncate_records::<Frame>(FRAMES, 0);
        self.counters.steps(1)?;
        let mut next = Some(v);
        loop {
            if let Some(s) = next.take() {
                self.json_value(run, o, s)?;
            }
            let Some(last) = self.memory.records::<Frame>(FRAMES).checked_sub(1) else { return Ok(()) };
            let Frame::Json { s, i } = self.memory.record(FRAMES, last) else { unreachable!("a JSON walk's frame") };
            let map = matches!(s.kind, kind::MAP_MEM | kind::MAP_BUILT);
            if i == s.a {
                self.memory.truncate_records::<Frame>(FRAMES, last);
                self.put_json(run, o, if map { b"}" } else { b"]" })?;
                continue;
            }
            self.memory.set_record(FRAMES, last, Frame::Json { s, i: i + 1 });
            if i > 0 {
                self.put_json(run, o, b",")?;
            }
            if !map {
                self.counters.steps(1)?;
                next = Some(item(run, &mut self.counters, self.memory.cells(), s, i)?);
                continue;
            }
            let k = key(run, self.memory.cells(), s, i);
            match k.kind {
                kind::STR => self.put_json_string(run, o, k)?,
                _ => {
                    let mut d = [0; 22];
                    let n = match k.kind {
                        kind::BOOL if k.b != 0 => quoted(b"true", &mut d),
                        kind::BOOL => quoted(b"false", &mut d),
                        kind::INT => quoted(itoa(&mut [0; 21], (k.b as i64) < 0, (k.b as i64).unsigned_abs()), &mut d),
                        _ => quoted(itoa(&mut [0; 21], false, k.b), &mut d),
                    };
                    self.put_json(run, o, &d[..n])?;
                }
            }
            self.put_json(run, o, b":")?;
            self.counters.steps(1)?;
            next = Some(value(run, &mut self.counters, self.memory.cells(), s, i)?);
        }
    }

    fn json_value(&mut self, run: &Run, o: &mut Out, s: Slot) -> Result<(), Stop> {
        let fail = |m: &'static str| Stop::Render(m.into());
        let s = if s.is_error() { s } else { Slot { somes: 0, ..s } };
        let mut text = Short::default();
        match s.tag() {
            kind::OPTIONAL => text.put(b"null"),
            kind::BOOL => text.put(if s.b != 0 { b"true" } else { b"false" }),
            kind::INT => crate::json::write_int(&mut text, (s.b as i64) < 0, (s.b as i64).unsigned_abs()),
            kind::UINT => crate::json::write_int(&mut text, false, s.b),
            kind::DOUBLE if !s.as_double().is_finite() => return Err(fail("JSON has no NaN or infinity")),
            kind::DOUBLE => crate::json::write_float(&mut text, s.b, false),
            kind::STR => return self.put_json_string(run, o, s),
            kind::LIST_MEM | kind::LIST_BUILT | kind::MAP_MEM | kind::MAP_BUILT => {
                let map = matches!(s.kind, kind::MAP_MEM | kind::MAP_BUILT);
                debug_assert!(self.memory.records::<Frame>(FRAMES) < MAX_COMPARE_DEPTH, "a JSON hole's value nests at most 498 deep");
                self.memory.push_record(FRAMES, Frame::Json { s, i: 0 })?;
                text.put(if map { b"{" } else { b"[" });
            }
            kind::OBJECT => return self.json_object(run, o, s),
            _ => return Err(Stop::Render(self.error_text(run, s))),
        }
        self.put_json(run, o, text.as_bytes())
    }

    fn json_object(&mut self, run: &Run, o: &mut Out, s: Slot) -> Result<(), Stop> {
        let (ty, off) = (run.bundles.schemas.type_of(s.a), s.b as u32);
        let left = self.left(o);
        let text = &mut Script { memory: &mut self.memory, left, n: 0, len: 0, last: None, full: false, short: false };
        let r = crate::json::emit(ty, run.mem(s.mem()), off, text);
        let (n, full, short) = (text.n, text.full, text.short);
        if short {
            return Err(Stop::Arena);
        }
        if let Err(e) = r {
            return Err(Stop::Render(Text::new_in(format_args!("can't write JSON: {}", e.code), self.memory.heap())));
        }
        self.counters.read_bytes(ty.measure(run.mem(s.mem()), off).0)?;
        pay(&mut self.counters, o.held > 0, o, n)?;
        if full {
            return Err(Stop::Arena);
        }
        self.cut(o, false)
    }

    fn left(&self, o: &Out) -> u64 {
        match o.held {
            0 => o.output - o.written,
            _ => self.counters.limits.bytes - self.counters.bytes,
        }
    }
}

pub(crate) fn validated<T>(r: Result<T, ValidateError>) -> Result<Result<T, view::Error>, Stop> {
    match r {
        Ok(n) => Ok(Ok(n)),
        Err(ValidateError::Invalid(e)) => Ok(Err(e)),
        Err(ValidateError::Arena) => Err(Stop::Arena),
    }
}

#[derive(Clone, Copy)]
enum Hole<'a> {
    Bytes(Escaped<'a>),
    Value(Escaper, Slot),
    JsonString(Slot),
}

impl<'a> Hole<'a> {
    fn escaped<'x>(self, run: &'x Run, built: &'x [u8], buf: &'x mut [u8; 4]) -> Escaped<'x>
    where
        'a: 'x,
    {
        match self {
            Hole::Bytes(e) => e,
            Hole::Value(esc, s) => Escaped::Value(esc, text(run, built, &s, buf)),
            Hole::JsonString(s) => Escaped::JsonString(text(run, built, &s, buf)),
        }
    }

    fn most(self) -> u64 {
        match self {
            Hole::Bytes(e) => e.most(),
            Hole::Value(esc, s) => escape::most(esc == Escaper::Verbatim, s.a as usize),
            Hole::JsonString(s) => escape::most(false, s.a as usize),
        }
    }
}

struct Script<'a, 'w> {
    memory: &'a mut Memory<'w>,
    left: u64,
    n: u64,
    len: u64,
    last: Option<u8>,
    full: bool,
    short: bool,
}

impl Script<'_, '_> {
    fn room(&mut self, text: Escaped) -> bool {
        if self.full || self.n > self.left {
            return false;
        }
        let spare = (16 * self.memory.at(OUT).1 - self.memory.used(OUT)) as u64;
        if text.most() <= spare.min(self.left - self.n) {
            return true;
        }
        let mut n = 0u64;
        text.write(&mut n);
        if self.n + n > self.left {
            return false;
        }
        self.full = self.memory.room(OUT, n as usize, 0).is_err();
        !self.full
    }
}

impl crate::codec::output::Output for Script<'_, '_> {
    fn put(&mut self, b: &[u8]) {
        let text = Escaped::Script(b);
        if self.room(text) {
            let used = self.memory.used(OUT);
            let mut fill = Fill { to: &mut self.memory.region_mut(OUT)[used..], n: 0 };
            text.write(&mut fill);
            let n = fill.n;
            self.memory.set_used(OUT, used + n);
            self.n += n as u64;
        } else {
            text.write(&mut self.n);
        }
        self.len += b.len() as u64;
        self.last = b.last().copied().or(self.last);
    }

    fn written(&self) -> u64 {
        self.len
    }

    fn last_byte(&self) -> Option<u8> {
        self.last
    }

    fn scratch<R>(&mut self, n: usize, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        if self.memory.free(n).is_err() {
            self.short = true;
            return None;
        }
        Some(f(self.memory.split_free(n).1))
    }
}

fn pay(counters: &mut Counters, buffered: bool, o: &mut Out, n: u64) -> Result<(), Stop> {
    if buffered {
        return counters.alloc(n);
    }
    if o.written + n > o.output {
        return Err(Stop::Render(Text::new(format_args!("the output is larger than {} bytes", o.output))));
    }
    o.written += n;
    Ok(())
}

fn quoted(s: &[u8], buf: &mut [u8; 22]) -> usize {
    buf[0] = b'"';
    buf[1..=s.len()].copy_from_slice(s);
    buf[s.len() + 1] = b'"';
    s.len() + 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::given::Host;
    use crate::common::sets::{self, main_with, package};
    use crate::link::Arg;
    use crate::machine::Spent;
    use crate::templates::tests::define_main;
    use crate::templates::{Export, RenderError};
    use crate::{Budget, Limits};
    use crate::view::View;
    use alloc::vec;
    use view::Arena;

    const WIDE: Limits = Limits { steps: 1 << 30, bytes: 1 << 20, output: 1 << 24, depth: 64 };

    const CASE: &str = r#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#;

    const LISTS: &str = r#""strs":{"$type":"list","of":"string"},"ints":{"$type":"list","of":"s64"}"#;

    fn export(l: crate::Package<'static>, sources: &[(&str, &str)], hosts: &[&'static dyn crate::link::Implementation]) -> Export<'static> {
        sets::instance(sets::set(l, sources).unwrap(), hosts).export("page").unwrap()
    }

    fn value(l: crate::Package<'_>, name: &str, json: &str) -> (Arena, u32) {
        let mut a = Arena::new();
        let off = crate::json::decode(l.get(name).unwrap(), json.as_bytes(), &mut a).unwrap();
        (a, off)
    }

    fn render(work: &mut Arena, result: &str, src: &str, params: &[(&str, &str)], args: &[Arg], limits: Limits) -> Result<Spent, RenderError> {
        let l = package(CASE, LISTS, &[], &main_with(params, result));
        sets::render_to(&export(l, &[("main.tmpl", src)], &[]), 0, args, Budget::Fixed(limits), work, &mut Vec::new(), &mut Vec::new())
    }

    /// The writes of a render whose sink refuses every write after the first `n`.
    fn writes(export: &Export, work: &mut Arena, args: &[Arg], n: usize) -> (Vec<Vec<u8>>, Result<Spent, RenderError>) {
        let mut got = Vec::new();
        let mut sink = |b: &[u8]| -> Result<(), crate::link::Refused> {
            if got.len() == n {
                return Err(crate::link::Refused);
            }
            got.push(b.to_vec());
            Ok(())
        };
        let r = sets::render_to(export, 0, args, Budget::Fixed(WIDE), work, &mut sink, &mut Vec::new());
        (got, r)
    }

    #[test]
    fn reuse_after_break() {
        let l = package(CASE, LISTS, &[], &main_with(&[("xs", "strs")], "string"));
        let export = export(l, &[("main.tmpl", &define_main("{% for x in xs %}{{ x }}{% end %}"))], &[]);
        let (xs, off) = value(l, "strs", &alloc::format!("[{}]", vec!["\"abcdefghij\""; 8000].join(",")));
        let args = [Arg::Value(View { mem: xs.as_bytes(), off })];
        let full = writes(&export, &mut Arena::new(), &args, usize::MAX);
        assert!(full.0.len() > 4, "{} writes", full.0.len());
        let mut work = Arena::new();
        for n in 1..full.0.len() {
            let (got, r) = writes(&export, &mut work, &args, n);
            assert_eq!(got, full.0[..n]);
            assert_eq!(r, Err(RenderError::Refused));
            assert_eq!(writes(&export, &mut work, &args, usize::MAX), full, "after a refusal at write {n}");
        }
    }

    #[test]
    fn reuse_after_panic() {
        let t = r#""t":{"$type":"interface","f":{"$type":"func","params":{"x":"s64"},"result":"string"}}"#;
        let l = package(CASE, &alloc::format!("{LISTS},{t}"), &["t"], &main_with(&[("xs", "ints")], "string"));
        static PANICS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
        let host: &'static Host = Box::leak(Box::new(Host {
            interface: l.interface("t").unwrap(),
            answer: Box::new(|_, args, call| {
                let x = args[0].scalar::<i64>()?;
                assert!(!(x == 5000 && PANICS.load(core::sync::atomic::Ordering::Relaxed)), "the call panics");
                let r = call.out.alloc::<view::Str>()?;
                let s = call.out.alloc_str(&alloc::format!("{x}"))?;
                call.out.at(r).set(s);
                Ok(r.off().into())
            }),
        }));
        let src = "{% define d(x: s64) %}<{{ t.f(x) }}>{% end %}{% define main %}{% for x in xs %}{{ d(x) }}{% end %}{% end %}";
        let export = export(l, &[("main.tmpl", src)], &[host]);
        let ints: Vec<String> = (0..10_000).map(|i| alloc::format!("{i}")).collect();
        let (xs, off) = value(l, "ints", &alloc::format!("[{}]", ints.join(",")));
        let args = [Arg::Value(View { mem: xs.as_bytes(), off })];
        let full = writes(&export, &mut Arena::new(), &args, usize::MAX);
        assert!(full.0.len() > 2, "{} writes", full.0.len());
        let mut work = Arena::new();
        PANICS.store(true, core::sync::atomic::Ordering::Relaxed);
        let call = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| writes(&export, &mut work, &args, usize::MAX)));
        assert!(call.is_err());
        PANICS.store(false, core::sync::atomic::Ordering::Relaxed);
        assert_eq!(writes(&export, &mut work, &args, usize::MAX), full, "after a call panicked");
        let mut panics = |_: &[u8]| -> Result<(), crate::link::Refused> { panic!("the sink panics") };
        let sink = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| sets::render_to(&export, 0, &args, Budget::Fixed(WIDE), &mut work, &mut panics, &mut Vec::new())));
        assert!(sink.is_err());
        assert_eq!(writes(&export, &mut work, &args, usize::MAX), full, "after the sink panicked");
    }

    #[test]
    fn escapes_pay_before_writing() {
        let text = "<".repeat(10_000);
        let s = [Arg::Text(&text)];
        let e = render(&mut Arena::with_max(40_000), "html.html", &define_main("{{ s }}"), &[("s", "string")], &s, Limits { output: 1000, ..WIDE }).unwrap_err();
        assert!(e.to_string().ends_with(": the output is larger than 1000 bytes"), "{e}");
        let src = "{% define d(x: string) %}{{ x }}{% end %}{% define main %}{% let v = d(s) %}{{ v }}{% end %}";
        let e = render(&mut Arena::with_max(40_000), "html.html", src, &[("s", "string")], &s, Limits { bytes: 20_000, ..WIDE }).unwrap_err();
        assert!(e.to_string().ends_with(": memory_limit"), "{e}");
    }

    #[test]
    fn result_without_room_stops() {
        let t = r#""t":{"$type":"interface","f":{"$type":"func","result":"strs"}}"#;
        let l = package(CASE, &alloc::format!("{LISTS},{t}"), &["t"], &main_with(&[], "string"));
        let host: &'static Host = Box::leak(Box::new(Host {
            interface: l.interface("t").unwrap(),
            answer: Box::new(|_, _, call| {
                let r = call.out.alloc::<view::List<view::Str>>()?;
                let l = call.out.alloc_strs(&["a", &"b".repeat(100_000)])?;
                call.out.at(r).set(l);
                Ok(r.off().into())
            }),
        }));
        let export = export(l, &[("main.tmpl", &define_main("{{ size(t.f()[1]) }}"))], &[host]);
        assert_eq!(writes(&export, &mut Arena::new(), &[], usize::MAX).0, [b"100000".to_vec()]);
        let (got, r) = writes(&export, &mut Arena::with_max(60_000), &[], usize::MAX);
        assert!(got.is_empty() && matches!(r, Err(RenderError::Arena)), "{got:?} {r:?}");
    }

    #[test]
    fn failed_call_spends() {
        let ui = r#"{"$schema":"laze:schema","$package":"example:ui","ui":{"$type":"interface",
            "f":{"$type":"func","params":{"out":{"$type":"sink","of":"u8"}}}},"web":{"$type":"world","exports":["ui"]}}"#;
        let page = r#"{"$schema":"laze:schema","$package":"example:page","$use":{"u":"example:ui"},
            "page":{"$type":"interface","main":{"$type":"func","params":{"out":{"$type":"sink","of":"u8"}}}},
            "web":{"$type":"world","imports":["u.ui"],"exports":["page"]}}"#;
        let ls = sets::packages(&[page, ui]);
        let f = sets::instance(sets::set(ls[1], &[("ui.tmpl", "{% define f %}{% for x in [1, 2, 3] %}{{ x }}{% end %}{% end %}")]).unwrap(), &[]);
        let f: &'static dyn crate::link::Implementation = Box::leak(Box::new(f.export("ui").unwrap()));
        let export = export(ls[0], &[("main.tmpl", &define_main("{{ u.ui.f() }}"))], &[f]);
        let r = sets::render_to(&export, 0, &[], Budget::Fixed(Limits { steps: 20, ..WIDE }), &mut Arena::new(), &mut Vec::new(), &mut Vec::new());
        let Err(RenderError::Limit { limit: crate::link::Limit::Cost, spent, .. }) = r else { panic!("{r:?}") };
        assert_eq!(spent.steps, 20);
    }

    fn render_object(work: &mut Arena, src: &str, schema: &str, json: &str, patch: impl FnOnce(&mut [u8]), limits: Limits) -> Result<Spent, RenderError> {
        let case = crate::common::loader::link(schema.as_bytes());
        let (a, off) = value(case, "r", json);
        let mut mem = a.as_bytes().to_vec();
        patch(&mut mem);
        let l = package(schema, "", &[], &main_with(&[("r", "c.r")], "html.html"));
        let args = [Arg::Value(View { mem: &mem, off })];
        sets::render_to(&export(l, &[("main.tmpl", src)], &[]), 0, &args, Budget::Fixed(limits), work, &mut Vec::new(), &mut Vec::new())
    }

    #[test]
    fn json_object_pays_before_writing() {
        let schema = r#"{"$schema": "laze:schema", "$package": "example:case",
          "pair": {"$type": "record", "k": "string", "v": "string"},
          "pairs": {"$type": "list", "of": "pair", "$json": {"entries": true}},
          "r": {"$type": "record", "xs": {"$type": "list", "of": "string"}, "es": "pairs"}}"#;
        let xs: Vec<String> = (0..100).map(|_| alloc::format!("{:?}", "<".repeat(100))).collect();
        let es: Vec<String> = (0..100).rev().map(|i| alloc::format!(r#""k{i:03}":"<""#)).collect();
        let json = alloc::format!(r#"{{"xs":[{}],"es":{{{}}}}}"#, xs.join(","), es.join(","));
        let src = define_main(r#"<script type="application/json">{{ r }}</script>"#);
        let e = render_object(&mut Arena::with_max(1 << 13), &src, schema, &json, |_| {}, Limits { output: 1000, ..WIDE }).unwrap_err();
        assert!(e.to_string().ends_with(": the output is larger than 1000 bytes"), "{e}");
    }

    #[test]
    fn json_walk_writes_as_it_goes() {
        let mut src = String::from("{% let v0 = [s, s] %}");
        for i in 1..16 {
            src.push_str(&alloc::format!("{{% let v{i} = [v{0}, v{0}] %}}", i - 1));
        }
        src.push_str(r#"<script type="application/json">{{ v15 }}</script>"#);
        let l = package(CASE, "", &[], &main_with(&[("s", "string")], "html.html"));
        let export = export(l, &[("main.tmpl", &define_main(&src))], &[]);
        let s = [Arg::Text("x")];
        let (all, full) = writes(&export, &mut Arena::new(), &s, usize::MAX);
        let written: usize = all.iter().map(Vec::len).sum();
        assert!(written > 16 * CHUNK, "{written} bytes written");
        let steps = full.unwrap().steps / 8;
        let limits = Limits { steps, ..WIDE };
        let mut sink = |_: &[u8]| -> Result<(), crate::link::Refused> { Err(crate::link::Refused) };
        let first = sets::render_to(&export, 0, &s, Budget::Fixed(limits), &mut Arena::new(), &mut sink, &mut Vec::new());
        assert_eq!(first, Err(RenderError::Refused), "the first piece comes within {steps} steps");
    }

    #[test]
    fn json_object_error_comes_before_paying() {
        let schema = r#"{"$schema": "laze:schema", "$package": "example:case",
          "pair": {"$type": "record", "k": "string", "v": "string"},
          "pairs": {"$type": "list", "of": "pair", "$json": {"entries": true}},
          "r": {"$type": "record", "es": "pairs"}}"#;
        let json = alloc::format!(r#"{{"es":{{"kq":"{0}","kz":"{0}"}}}}"#, "x".repeat(1000));
        let repeat = |mem: &mut [u8]| {
            let at = mem.windows(2).position(|w| w == b"kz").unwrap();
            mem[at + 1] = b'q';
        };
        let src = r#"{% define d(r: c.r) %}<script type="application/json">{{ r }}</script>{% end %}{% define main %}{% let v = d(r) %}{{ v }}{% end %}"#;
        let mut work = Arena::new();
        let e = render_object(&mut work, src, schema, &json, repeat, WIDE).unwrap_err();
        assert!(e.to_string().ends_with(": can't write JSON: duplicate_key"), "{e}");
        let RenderError::Failed { spent: Spent { steps, bytes }, .. } = e else { panic!("{e:?}") };
        let ok = render_object(&mut work, src, schema, &json, |_| {}, WIDE).unwrap();
        assert!(ok.steps > steps + 1000 / 64 && ok.bytes > bytes + 2000, "{ok:?} after {steps} steps, {bytes} bytes");
        let e = render_object(&mut work, src, schema, &json, repeat, Limits { steps, ..WIDE }).unwrap_err();
        assert!(e.to_string().ends_with(": can't write JSON: duplicate_key"), "{e}");
        let e = render_object(&mut work, src, schema, &json, |_| {}, Limits { steps, ..WIDE }).unwrap_err();
        assert!(e.to_string().ends_with(": cost_limit"), "{e}");
        let bytes = ok.bytes - 1;
        let e = render_object(&mut work, src, schema, &json, repeat, Limits { bytes, ..WIDE }).unwrap_err();
        assert!(e.to_string().ends_with(": can't write JSON: duplicate_key"), "{e}");
        let e = render_object(&mut work, src, schema, &json, |_| {}, Limits { bytes, ..WIDE }).unwrap_err();
        assert!(e.to_string().ends_with(": memory_limit"), "{e}");
    }
}
