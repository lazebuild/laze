use super::memory::FRAMES;
use super::out::{Fail, Out};
use super::read::{item, key, key_order, scalar, start, store, text, value};
use super::views::{At, ListRef};
use super::render::validated;
use super::{kind, Bundles, Frame, Machine, Run, Slot, Stop, MAX_COMPARE_DEPTH};
use crate::formats::layout::NodeKind as Kind;
use crate::formats::program::{Builtin, Error};
use crate::{Heap, Spent, Text};
use core::cmp::Ordering;
use core::fmt::{self, Write};
use core::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    Type,
    #[cfg(all(test, feature = "compile"))]
    Depth,
    #[cfg(all(test, feature = "compile"))]
    Unlinked,
    Invalid(u32, crate::view::Error),
    #[cfg(all(test, feature = "compile"))]
    Twice,
}

impl Refused {
    /// The error message for the result of a host function whose type is named `ty`.
    pub(super) fn of_result(&self, ty: &str, heap: Heap) -> Text {
        match self {
            Refused::Invalid(off, e) => Text::new_in(format_args!("its value at {off} is invalid: {e}"), heap),
            _ => Text::new_in(format_args!("its result is not of type {ty}"), heap),
        }
    }
}

impl Machine<'_> {
    /// Charges for the arguments `args` of a call whose params have the types `params`
    /// (`spec/program.md` Host calls). A list or map in memory whose elements are those of the
    /// param passes as it is, and costs a step and R2 over the span of the elements.
    pub(crate) fn charge_args(&mut self, run: &Run, args: Range<usize>, params: &[crate::Type<'_>]) -> Result<(), Stop> {
        for (i, t) in args.zip(params) {
            let s = self.get(i);
            if matches!(s.tag(), kind::LIST_MEM | kind::MAP_MEM) {
                let (d, elem) = (t.deref(), (s.b >> 32) as u32);
                if global(run.bundles, d.at(d.node().elem_ty())) == elem {
                    self.counters.steps(1)?;
                    let e = run.bundles.schemas.type_of(elem);
                    let (_, span) = e.measure_elems(run.mem(s.mem()), start(run, s), s.a, s.kind == kind::MAP_MEM);
                    self.counters.read_bytes(span)?;
                    continue;
                }
            }
            self.walk(run, s)?;
        }
        Ok(())
    }

    pub(crate) fn call_member(
        &mut self,
        run: &Run,
        (func, offset): (u32, u32),
        args: Range<usize>,
        gives: Gives<'_>,
        mut calls: [&mut crate::view::Arena; 3],
        f: impl FnOnce(ListRef<'_>, &mut [&mut crate::view::Arena; 3], (u64, u64), &mut Spent) -> Result<u64, Stop>,
    ) -> Result<Answer, Stop> {
        let (left, heap) = (self.counters.left(), self.memory.heap());
        let mut spent = Spent::default();
        let (built, regions, above) = self.memory.lend();
        let list = ListRef::args(At { run: *run, cells: built }, &regions[args]);
        let bits = f(list, &mut calls, left, &mut spent);
        self.counters.steps(spent.steps)?;
        self.counters.alloc(spent.bytes)?;
        let bits = bits?;
        let d = match gives {
            Gives::Result(t) => t,
            Gives::Nothing => return Ok(Answer::Slot(Slot::str(super::space::TEXT, 0, 0))),
            Gives::Output => {
                let text = &calls[2].as_bytes()[crate::RESERVED as usize..];
                let text = core::str::from_utf8(text).map_err(|_| {
                    let message = "it wrote text that is not UTF-8".into();
                    Stop::Call { func, offset, code: "call_failed", message }
                })?;
                let mut out = Out::new(run, above, &mut self.counters);
                out.give_text(text.as_bytes());
                let (slot, (grown, layout)) = answered((func, offset), out, heap, "string")?;
                self.memory.adopt(grown, layout);
                return Ok(Answer::Slot(slot));
            }
        };
        let k = d.node().kind();
        // Flags are an object, which is read in memory.
        let off = match k {
            Kind::Flags => store(d, bits, calls[0]).map_err(|_| Stop::Arena)?,
            _ => bits as u32,
        };
        let mem = calls[0].as_bytes();
        if k == Kind::Flags || !k.is_scalar() && !k.is_text() {
            let (grown, layout) = above.finish();
            self.memory.adopt(grown, layout);
            self.memory.share(run.args.last().expect("the render's results").len() + mem.len())?;
            return match validated(d.validate_in(mem, off, self.memory.claims()))? {
                Ok(valid) => Ok(Answer::Memory(off, valid)),
                Err(e) => Err(invalid((func, offset), e, heap)),
            };
        }
        let mut out = Out::new(run, above, &mut self.counters);
        if k.is_scalar() {
            let s = scalar(run.bundles, global(run.bundles, d), bits);
            out.scalar(s.ok_or_else(|| Stop::Call { func, offset, code: "call_failed", message: "its result is not a value of its type".into() })?);
        } else {
            let text = crate::view::text_at(crate::view::View { mem, off }).map_err(|e| invalid((func, offset), e, heap))?;
            if text.len() > calls[0].room() as usize {
                return Err(Stop::Arena);
            }
            out.give_text(text);
        }
        let (slot, (grown, layout)) = answered((func, offset), out, heap, d.name())?;
        self.memory.adopt(grown, layout);
        Ok(Answer::Slot(slot))
    }

    pub(crate) fn give_result(&mut self, run: &Run, (func, offset): (u32, u32), m: u8, result: crate::Type<'_>, off: u32, valid: (u64, u64)) -> Result<Slot, Stop> {
        let heap = self.memory.heap();
        let (_, _, above) = self.memory.lend();
        let mut out = Out::new(run, above, &mut self.counters);
        out.give_valid(m, result, off, valid);
        let (slot, (grown, layout)) = answered((func, offset), out, heap, result.name())?;
        self.memory.adopt(grown, layout);
        Ok(slot)
    }

    pub(super) fn sort_entries(&mut self, run: &Run, at: usize, n: usize) -> Result<(), Stop> {
        let (top, buf) = (self.memory.top(), self.memory.top().div_ceil(16));
        self.memory.free(16 * (buf + 2 * n) - top)?;
        let (mut src, mut dst) = (at, buf);
        let mut width = 1;
        while width < n {
            let mut lo = 0;
            while lo < n {
                let (mid, hi) = ((lo + width).min(n), (lo + 2 * width).min(n));
                let (mut i, mut j) = (lo, mid);
                for k in lo..hi {
                    let take_right = j < hi && {
                        let (x, y) = (self.memory.slot(src + 2 * j), self.memory.slot(src + 2 * i));
                        i >= mid || key_order(run, self.memory.bytes(), x, y) == Ordering::Less
                    };
                    let from = if take_right { j } else { i };
                    if take_right {
                        j += 1;
                    } else {
                        i += 1;
                    }
                    self.memory.cells_mut().copy_within(src + 2 * from..src + 2 * from + 2, dst + 2 * k);
                }
                lo = hi;
            }
            (src, dst) = (dst, src);
            width *= 2;
        }
        if src != at {
            self.memory.cells_mut().copy_within(src..src + 2 * n, at);
        }
        Ok(())
    }

    /// Charges for the argument `s` of a host call (`spec/program.md` Host calls): a step for each
    /// value in it, and R2 over each string and over the span of each object.
    pub(super) fn walk(&mut self, run: &Run, s: Slot) -> Result<(), Stop> {
        let width = |s: Slot| match s.tag() {
            kind::OPTIONAL => !s.is_none() as u64,
            kind::MAP_MEM | kind::MAP_BUILT => 2 * s.a as u64,
            kind::LIST_MEM | kind::LIST_BUILT => s.a as u64,
            _ => 0,
        };
        self.memory.truncate_records::<Frame>(FRAMES, 0);
        self.counters.steps(1)?;
        let mut next = Some(s);
        loop {
            if let Some(s) = next.take() {
                match s.tag() {
                    kind::STR => self.counters.read_bytes(s.a as u64)?,
                    kind::OBJECT => {
                        let (_, span) = run.bundles.schemas.type_of(s.a).measure(run.mem(s.mem()), s.b as u32);
                        self.counters.read_bytes(span)?;
                    }
                    _ if width(s) > 0 => {
                        debug_assert!(self.memory.records::<Frame>(FRAMES) < MAX_COMPARE_DEPTH, "a value of a checked type nests at most 256 deep");
                        self.memory.push_record(FRAMES, Frame::Walk { s, i: 0 })?;
                    }
                    _ => {}
                }
            }
            let Some(last) = self.memory.records::<Frame>(FRAMES).checked_sub(1) else { return Ok(()) };
            let Frame::Walk { s, i } = self.memory.record(FRAMES, last) else { unreachable!("a walk's frame") };
            if i == width(s) {
                self.memory.truncate_records::<Frame>(FRAMES, last);
                continue;
            }
            self.memory.set_record(FRAMES, last, Frame::Walk { s, i: i + 1 });
            self.counters.steps(1)?;
            let cells = self.memory.cells();
            next = Some(match s.tag() {
                kind::OPTIONAL => Slot { somes: s.somes - 1, ..s },
                kind::LIST_MEM | kind::LIST_BUILT => item(run, &mut self.counters, cells, s, i as u32)?,
                _ if i % 2 == 0 => key(run, cells, s, (i / 2) as u32),
                _ => value(run, &mut self.counters, cells, s, (i / 2) as u32)?,
            });
        }
    }

    pub(crate) fn error_text(&self, run: &Run, e: Slot) -> Text {
        Text::new_in(fmt::from_fn(|out| write_error(run, self.memory.bytes(), e, out)), self.memory.heap())
    }
}

pub(crate) fn write_error(run: &Run, mem: &[u8], e: Slot, out: &mut dyn Write) -> fmt::Result {
    let detail = Slot { kind: e.somes as u8, mark: 0, somes: 0, a: e.a, b: e.b };
    let str = |s: Slot, out: &mut dyn Write| {
        let mut buf = [0; 4];
        let b = text(run, mem, &s, &mut buf);
        out.write_str(core::str::from_utf8(b).expect("a string is UTF-8"))
    };
    let show = |s: Slot, out: &mut dyn Write| match s.kind {
        kind::BOOL => write!(out, "{}", s.b != 0),
        kind::INT => write!(out, "{}", s.b as i64),
        kind::UINT => write!(out, "{}", s.b),
        kind::DOUBLE => {
            super::strings::format_double(s.as_double(), &mut &mut *out);
            Ok(())
        }
        kind::STR => str(s, out),
        _ => out.write_str("value"),
    };
    match e.code() {
        Error::DivisionByZero => out.write_str("division by zero"),
        Error::ModulusByZero => out.write_str("modulus by zero"),
        Error::IntOverflow => out.write_str("integer overflow"),
        Error::UintOverflow => out.write_str("unsigned integer overflow"),
        Error::IndexOutOfBounds => write!(out, "index out of bounds: {}", e.b as i64),
        Error::NoSuchKey => {
            out.write_str("no such key: ")?;
            show(detail, out)
        }
        Error::CaseUnset => {
            let t = (e.b >> 32) as u32;
            let mut buf = ([0; 4], [0; 4]);
            let case = core::str::from_utf8(text(run, mem, &run.bundles.name(t, e.a), &mut buf.0)).expect("UTF-8");
            let value =
                core::str::from_utf8(text(run, mem, &run.bundles.name(t, e.b as u32), &mut buf.1)).expect("UTF-8");
            write!(out, "case {case:?} isn't set, the value is {value:?}")
        }
        Error::NoneDereference => out.write_str("optional.none() dereference"),
        Error::Conversion => {
            let to = match Builtin::from_disc(e.a) {
                Some(Builtin::ToInt) => "int",
                Some(Builtin::ToUint) => "uint",
                Some(Builtin::ToDouble) => "double",
                _ => "bool",
            };
            write!(out, "type conversion error from 'string' to '{to}'")
        }
        Error::CompareDepth => out.write_str("values nest too deeply to compare"),
        Error::IndexOutOfRange => write!(out, "index out of range: {}", e.b as i64),
        Error::SubstringRange => {
            let end = (((e.somes as u64) << 32 | e.a as u64) << 16) as i64 >> 16;
            write!(out, "invalid substring range. start: {}, end: {end}", e.b as i64)
        }
    }
}

pub(crate) fn global(b: &Bundles, t: crate::Type<'_>) -> u32 {
    b.deref(b.schemas.id(t))
}

fn invalid((func, offset): (u32, u32), e: crate::view::Error, heap: Heap) -> Stop {
    Stop::Call { func, offset, code: "call_failed", message: Text::new_in(format_args!("its result is not valid: {e}"), heap) }
}

fn answered((func, offset): (u32, u32), out: Out<'_>, heap: Heap, ty: &str) -> Result<(Slot, (Option<crate::view::Arena>, super::memory::Layout)), Stop> {
    let (above, r) = out.finish();
    match r {
        Ok(slot) => Ok((slot, above.finish())),
        Err(Fail::Stop(s)) => Err(s),
        Err(Fail::Refused(r)) => Err(Stop::Call { func, offset, code: "call_failed", message: r.of_result(ty, heap) }),
    }
}

/// What a call of a member returns to the render.
#[derive(Clone, Copy)]
pub(crate) enum Gives<'t> {
    /// A result of this data type.
    Result(crate::Type<'t>),
    /// The text that it wrote to the third arena of the call.
    Output,
    /// Nothing, since it wrote to the output of the render.
    Nothing,
}

pub(crate) enum Answer {
    Slot(Slot),
    /// The offset of a value in the arena of the call, and the size and span of the value.
    Memory(u32, (u64, u64)),
}
