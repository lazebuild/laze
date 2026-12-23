use super::host::{global, Refused};
use super::memory::Above;
use super::read::{bytes, peek, start};
use super::render::validated;
use super::views::{At, ValueRef};
use super::{kind, space, Counters, Limit, Run, Slot, Stop};
use crate::formats::program::Escaper;
use crate::templates::escape::Escaped;

/// Where a host function writes its result, which is one value of the function's result type
/// (`spec/program.md` Host calls): a `bool`, a number, a string, or a value of a schema type in the
/// memory that the call reads. Any of them may be in an optional.
///
/// A value that is not of the result type, or that goes past a limit, makes the call fail once the
/// host function returns.
///
/// # Panics
///
/// If a host function does not write exactly one value.
pub struct Out<'c> {
    run: &'c Run<'c>,
    above: Above<'c>,
    counters: &'c mut Counters,
    somes: u16,
    result: Option<Slot>,
    fail: Option<Fail>,
}

fn verbatim(b: &[u8]) -> Escaped<'_> {
    Escaped::Value(Escaper::Verbatim, b)
}

pub(crate) enum Fail {
    Stop(Stop),
    Refused(Refused),
}

impl<'c> Out<'c> {
    pub(crate) fn new(run: &'c Run<'c>, above: Above<'c>, counters: &'c mut Counters) -> Out<'c> {
        Out { run, above, counters, somes: 0, result: None, fail: None }
    }

    pub(crate) fn finish(self) -> (Above<'c>, Result<Slot, Fail>) {
        let r = match self.fail {
            Some(f) => Err(f),
            None => Ok(self.result.expect("a host function gives a value")),
        };
        (self.above, r)
    }

    /// Writes `v`: a value such as a `&str` or an `i64`, or a view of a value in the memory that
    /// the call reads, such as an argument. A view is validated.
    ///
    /// # Panics
    ///
    /// If `v` is a list or map that an expression built, or a view of other memory.
    pub fn value<'x>(&mut self, v: impl Into<ValueRef<'x>>) {
        match v.into() {
            ValueRef::Bool(b) => self.scalar(Slot::bool(b)),
            ValueRef::Int(i) => self.scalar(Slot::int(i)),
            ValueRef::Uint(u) => self.scalar(Slot::uint(u)),
            ValueRef::Double(d) => self.scalar(Slot::double(d)),
            ValueRef::String(s) => self.string(verbatim(s.as_str().as_bytes())),
            ValueRef::List(l) => self.give(l.at, l.s, 0, None),
            ValueRef::Map(m) => self.give(m.at, m.s, 0, None),
            ValueRef::Optional(o) => self.give(o.at, o.s, o.somes, None),
            ValueRef::Object(o) => self.give(o.at, o.s, 0, None),
            ValueRef::Error => {
                if self.begin() {
                    self.refuse(Refused::Type);
                }
            }
        }
    }

    /// Writes `optional.none()`.
    pub fn none(&mut self) {
        if self.begin() {
            self.place(Slot::NONE);
        }
    }

    /// Starts an optional that holds the next value.
    pub fn some(&mut self) {
        if !self.begin() {
            return;
        }
        let Some(somes) = self.somes.checked_add(1) else { return self.stop(Stop::Limit(Limit::Cost)) };
        self.somes = somes;
    }

    /// Validates and writes the value of schema type `ty` at `off` in `mem`, a memory that the call
    /// reads. It costs a step for each 64 bytes of the span of the value.
    ///
    /// If the value is not valid, the call fails even if the host function returns no error.
    ///
    /// # Panics
    ///
    /// If the call does not read `mem`.
    #[cfg(all(test, feature = "compile"))]
    pub fn laze(&mut self, ty: crate::Type<'_>, mem: &[u8], off: u32) -> Result<(), crate::view::Error> {
        if self.fail.is_some() {
            return Ok(());
        }
        if self.run.bundles.schemas.find(ty.linked().hash).is_none() {
            if self.begin() {
                self.refuse(Refused::Type);
            }
            return Ok(());
        }
        match validated(ty.validate_in(mem, off, self.above.claims())) {
            Err(s) => self.stop(s),
            Ok(Err(e)) => {
                self.refuse(Refused::Invalid(off, e));
                return Err(e);
            }
            Ok(Ok(valid)) => {
                let m = (0..=self.run.args.len() as u8).find(|&i| core::ptr::eq(self.run.mem(i), mem));
                self.give_valid(m.expect("a memory the call reads"), ty, off, valid);
            }
        }
        Ok(())
    }

    /// Writes the value of schema type `ty` at `off` in memory `m`, which validated as `n` bytes in
    /// a span of `span`.
    pub(crate) fn give_valid(&mut self, m: u8, ty: crate::Type<'_>, off: u32, (n, span): (u64, u64)) {
        let (s, somes, around) = peek(self.run, m, global(self.run.bundles, ty), off);
        self.give(At { run: *self.run, cells: &[] }, s, somes, Some((n - around as u64, span)));
    }

    /// Charges for the next value. Returns whether it may be written.
    fn begin(&mut self) -> bool {
        if self.fail.is_some() {
            return false;
        }
        assert!(self.result.is_none(), "a host function gives one value");
        if let Err(s) = self.counters.steps(1).and_then(|()| self.counters.alloc(8)) {
            self.stop(s);
            return false;
        }
        true
    }

    fn stop(&mut self, s: Stop) {
        self.fail = Some(Fail::Stop(s));
    }

    fn refuse(&mut self, r: Refused) {
        self.fail = Some(Fail::Refused(r));
    }

    fn place(&mut self, s: Slot) {
        self.result = Some(Slot { somes: s.somes + self.somes, ..s });
        self.somes = 0;
    }

    pub(crate) fn scalar(&mut self, s: Slot) {
        if self.begin() {
            self.place(s);
        }
    }

    pub(crate) fn give_text(&mut self, s: &[u8]) {
        self.string(verbatim(s));
    }

    fn string(&mut self, text: Escaped<'_>) {
        if !self.begin() {
            return;
        }
        let n = text.count();
        let r = self.counters.read_bytes(n).and_then(|()| self.counters.alloc(n));
        match r.and_then(|()| self.above.string(text, n as usize)) {
            Ok(off) => self.place(Slot::str(space::TEXT, off as u32, n as u32)),
            Err(s) => self.stop(s),
        }
    }

    fn memory(&mut self, ty: crate::Type<'_>, s: Slot, valid: Option<(u64, u64)>) {
        if !self.begin() {
            return;
        }
        let g = global(self.run.bundles, ty);
        let (mem, at) = (self.run.mem(s.mem()), match s.kind {
            kind::OBJECT => s.b as u32,
            _ => start(self.run, s),
        });
        let r = match (valid, s.kind) {
            (Some(v), _) => Ok(v),
            (None, kind::OBJECT) => ty.validate_in(mem, at, self.above.claims()),
            (None, k) => ty.validate_elems_in(mem, at, s.a, k == kind::MAP_MEM, self.above.claims()),
        };
        let (n, span) = match validated(r) {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => return self.refuse(Refused::Invalid(at, e)),
            Err(e) => return self.stop(e),
        };
        if let Err(e) = self.counters.read_bytes(span).and_then(|()| self.counters.alloc(n)) {
            return self.stop(e);
        }
        let s = match s.kind {
            kind::OBJECT => Slot { a: g, ..s },
            _ => Slot { b: (g as u64) << 32 | s.b as u32 as u64, ..s },
        };
        self.place(s);
    }

    fn give(&mut self, at: At<'_>, s: Slot, somes: u32, valid: Option<(u64, u64)>) {
        let own = if s.is_error() { 0 } else { s.somes };
        for _ in 0..somes + own as u32 {
            self.some();
        }
        let s = Slot { somes: s.somes - own, ..s };
        let here = core::ptr::eq(at.run.mem, self.run.mem) && core::ptr::eq(at.run.args, self.run.args);
        match s.kind {
            kind::LIST_MEM | kind::MAP_MEM | kind::OBJECT => {
                assert!(here, "a host function gives a value in the memory its call reads");
                let t = if s.kind == kind::OBJECT { s.a } else { (s.b >> 32) as u32 };
                self.memory(self.run.bundles.schemas.type_of(t), s, valid);
            }
            kind::LIST_BUILT | kind::MAP_BUILT => panic!("a host function gives a list or map in memory"),
            kind::NONE => self.none(),
            kind::STR if s.b >> 32 == space::INLINE => self.string(verbatim(&(s.b as u32).to_le_bytes()[..s.a as usize])),
            kind::STR => self.string(verbatim(bytes(&at.run, at.cells.as_flattened(), s))),
            _ => self.value(ValueRef::of(at, s)),
        }
    }
}
