use super::host::{global, Refused};
use super::memory::STACK;
use super::out::{Fail, Out};
use super::read::{item, key_order, key, peek, value};
use super::views::{At, ListRef};
use super::{kind, Bundles, Counters, Limit, Machine, Run, Slot, Stop, MAX_COMPARE_DEPTH};
use crate::formats::layout::NodeKind as Kind;
use crate::value::{HostError, Value};
use crate::Text;
use alloc::{format, string::String, vec::Vec};
use core::ops::Range;

/// A type that host values are checked against: its class, or its parts as indexes into the same
/// table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Shape {
    Bool,
    Int,
    Uint,
    Double,
    String,
    List(u32),
    Map(u32, u32),
    Optional(u32),
    Object(u32),
}

/// The type of a value that is imported without a check.
pub(crate) const ANY: u32 = u32::MAX;

fn scalar(k: Kind) -> Option<Shape> {
    Some(match k {
        Kind::Bool => Shape::Bool,
        Kind::S8 | Kind::S16 | Kind::S32 | Kind::S64 => Shape::Int,
        Kind::U8 | Kind::U16 | Kind::U32 | Kind::U64 => Shape::Uint,
        Kind::F32 | Kind::F64 => Shape::Double,
        Kind::Char | Kind::String | Kind::Enum => Shape::String,
        _ => return None,
    })
}

/// Whether the type of node `g` is `t`.
fn schema_is(b: &Bundles, shapes: &[Shape], g: u32, t: u32) -> bool {
    let (mut u, mut t) = (g, t);
    loop {
        u = b.deref(u);
        while b.node(u).kind() == Kind::Box {
            u = b.elem(u);
        }
        (u, t) = match (b.node(u).kind(), shapes[t as usize]) {
            (Kind::List, Shape::List(e)) | (Kind::Option, Shape::Optional(e)) => (b.elem(u), e),
            (Kind::Map, Shape::Map(kt, vt)) => {
                let e = b.elem(u);
                if scalar(b.node(b.field(e, 0).0).kind()) != Some(shapes[kt as usize]) {
                    return false;
                }
                (b.field(e, 1).0, vt)
            }
            (Kind::List | Kind::Option | Kind::Map, _) => return false,
            (k, c) => return scalar(k).map_or(c == Shape::Object(u), |s| s == c),
        };
    }
}

/// Whether `s` is of type `t`, as far as its slot shows.
fn is(b: &Bundles, shapes: &[Shape], s: Slot, t: u32) -> bool {
    match (s.tag(), shapes[t as usize]) {
        (kind::OPTIONAL, Shape::Optional(_)) => true,
        (kind::BOOL, Shape::Bool) | (kind::INT, Shape::Int) | (kind::UINT, Shape::Uint) => true,
        (kind::DOUBLE, Shape::Double) => true,
        (kind::STR, Shape::String) => true,
        (kind::OBJECT, Shape::Object(o)) => s.a == o,
        (kind::LIST_BUILT, Shape::List(_)) | (kind::MAP_BUILT, Shape::Map(..)) => true,
        (kind::LIST_MEM, Shape::List(e)) => schema_is(b, shapes, (s.b >> 32) as u32, e),
        (kind::MAP_MEM, Shape::Map(k, v)) => {
            let e = (s.b >> 32) as u32;
            schema_is(b, shapes, b.field(e, 0).0, k) && schema_is(b, shapes, b.field(e, 1).0, v)
        }
        _ => false,
    }
}

impl Refused {
    pub(crate) fn message(&self, ty: &str, held: &str) -> String {
        match self {
            Refused::Type => format!("is not of type {ty}"),
            Refused::Depth => format!("nests more than {MAX_COMPARE_DEPTH} lists and maps"),
            Refused::Unlinked => format!("holds a value of a schema that is not {held}"),
            Refused::Twice => "holds a map with a key given twice".into(),
            Refused::Invalid(..) => unreachable!("refused only of a host function's result"),
        }
    }
}

pub(crate) struct Nest<T> {
    few: [T; 8],
    more: Vec<T>,
    len: usize,
}

impl<T: Copy> Nest<T> {
    pub(crate) fn new(fill: T) -> Nest<T> {
        Nest { few: [fill; 8], more: Vec::new(), len: 0 }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn push(&mut self, x: T) {
        match self.few.get_mut(self.len) {
            Some(to) => *to = x,
            None => self.more.push(x),
        }
        self.len += 1;
    }

    pub(crate) fn pop(&mut self) {
        self.len -= 1;
        self.more.pop();
    }

    pub(crate) fn top(&mut self) -> Option<&mut T> {
        match self.more.last_mut() {
            None => self.few[..self.len].last_mut(),
            top => top,
        }
    }
}

impl Machine<'_> {
    /// Imports `v` as a value of type `t`, or of any type if `t` is [`ANY`].
    pub(crate) fn import(&mut self, run: &Run, m: u8, v: &Value, shapes: &[Shape], t: u32) -> Result<Result<Slot, Refused>, Stop> {
        let base = self.len();
        let r = self.import_at(run, m, v, shapes, t).map(|r| r.map(|()| self.get(base)));
        self.memory.set_used(STACK, 16 * base);
        r
    }

    fn import_at(&mut self, run: &Run, m: u8, v: &Value, shapes: &[Shape], t: u32) -> Result<Result<(), Refused>, Stop> {
        #[derive(Clone, Copy)]
        struct Open<'v, 'm> {
            v: &'v Value<'m>,
            i: usize,
            t: u32,
            somes: u16,
        }
        let b = run.bundles;
        let shape = |t: u32| shapes.get(t as usize).copied();
        let mut open = Nest::new(Open { v, i: 0, t, somes: 0 });
        let mut next = Some((v, t, 0u16));
        loop {
            if let Some((v, t, mut somes)) = next.take() {
                self.counters.steps(1)?;
                self.counters.alloc(8)?;
                let c = shape(t);
                let any = c.is_none();
                let s = match v {
                    Value::Optional(None) if any || matches!(c, Some(Shape::Optional(_))) => Slot::NONE,
                    Value::Bool(x) if any || c == Some(Shape::Bool) => Slot::bool(*x),
                    Value::Int(i) if any || c == Some(Shape::Int) => Slot::int(*i),
                    Value::String(text) if any || c == Some(Shape::String) => {
                        let n = text.len() as u64;
                        self.counters.read_bytes(n)?;
                        self.counters.alloc(n)?;
                        self.string(text.len(), |_, to| to.copy_from_slice(text.as_bytes()))?
                    }
                    Value::Optional(Some(x)) if any || matches!(c, Some(Shape::Optional(_))) => {
                        let somes = somes.checked_add(1).ok_or(Stop::Limit(Limit::Cost))?;
                        let e = if let Some(Shape::Optional(e)) = c { e } else { ANY };
                        next = Some((x, e, somes));
                        continue;
                    }
                    Value::List(_) if any || matches!(c, Some(Shape::List(_))) => {
                        if open.len() == MAX_COMPARE_DEPTH {
                            return Ok(Err(Refused::Depth));
                        }
                        open.push(Open { v, i: 0, t, somes });
                        Slot::EMPTY
                    }
                    Value::Map(_) if any || matches!(c, Some(Shape::Map(..))) => {
                        if open.len() == MAX_COMPARE_DEPTH {
                            return Ok(Err(Refused::Depth));
                        }
                        open.push(Open { v, i: 0, t, somes });
                        Slot::EMPTY
                    }
                    &Value::Memory(ty, off) => {
                        if b.schemas.find(ty.linked().hash).is_none() {
                            return Ok(Err(Refused::Unlinked));
                        }
                        let (s, wraps, _) = peek(run, m, global(b, ty), off);
                        let mut t = t;
                        for _ in 0..wraps {
                            t = match shape(t) {
                                None => ANY,
                                Some(Shape::Optional(e)) => e,
                                _ => return Ok(Err(Refused::Type)),
                            };
                            somes = somes.checked_add(1).ok_or(Stop::Limit(Limit::Cost))?;
                            self.counters.steps(1)?;
                            self.counters.alloc(8)?;
                        }
                        if t != ANY && !is(b, shapes, s, t) {
                            return Ok(Err(Refused::Type));
                        }
                        if s.kind == kind::STR {
                            self.counters.read_bytes(s.a as u64)?;
                            self.counters.alloc(s.a as u64)?;
                        }
                        s
                    }
                    _ => return Ok(Err(Refused::Type)),
                };
                match v {
                    Value::List(_) | Value::Map(_) => {}
                    _ => self.push_arg(Slot { somes: s.somes + somes, ..s })?,
                }
            }
            let Some(top) = open.top() else { return Ok(Ok(())) };
            let Open { v, i, t, somes } = *top;
            let c = shape(t);
            match v {
                Value::List(l) if i < l.len() => {
                    top.i += 1;
                    next = Some((&l[i], if let Some(Shape::List(e)) = c { e } else { ANY }, 0));
                }
                Value::Map(m) if i < 2 * m.len() => {
                    top.i += 1;
                    let (kt, vt) = if let Some(Shape::Map(k, v)) = c { (k, v) } else { (ANY, ANY) };
                    let (k, x) = &m[i / 2];
                    next = Some(if i % 2 == 0 { (k, kt, 0) } else { (x, vt, 0) });
                }
                _ => {
                    open.pop();
                    let (kind, width) = if matches!(v, Value::Map(_)) { (kind::MAP_BUILT, 2) } else { (kind::LIST_BUILT, 1) };
                    let len = i / width;
                    let cap = u32::try_from(len).expect("the bytes cap bounds a built length");
                    let s = self.block(kind, cap, cap, width)?;
                    let (h, start) = (s.b as usize, self.len() - i);
                    let from = self.memory.at(STACK).0 + start;
                    self.memory.cells_mut().copy_within(from..from + i, h + 1);
                    self.memory.set_used(STACK, 16 * start);
                    if kind == kind::MAP_BUILT {
                        self.sort_entries(run, h + 1, len)?;
                        if !self.distinct(run, s) {
                            return Ok(Err(Refused::Twice));
                        }
                    }
                    self.push_arg(Slot { somes, ..s })?;
                }
            }
        }
    }

    pub(crate) fn call_host(
        &mut self,
        run: &Run,
        func: u32,
        offset: u32,
        args: Range<usize>,
        (shapes, result, name): (&[Shape], u32, &str),
        f: impl FnOnce(ListRef<'_>, &mut Out<'_>) -> Result<(), HostError>,
    ) -> Result<Slot, Stop> {
        for i in args.clone() {
            self.walk(run, self.get(i))?;
        }
        let failed = |message| Err(Stop::Host { func, offset, message });
        let (before, heap) = (self.counters, self.memory.heap());
        let (built, regions, above) = self.memory.lend();
        let args = ListRef::args(At { run: *run, cells: built }, &regions[args]);
        let mut out = Out::new(run, above, &mut self.counters);
        if let Err(HostError(m)) = f(args, &mut out) {
            self.counters = before;
            return failed(Text::from(m));
        }
        let (above, r) = out.finish();
        let slot = match r {
            Ok(s) => s,
            Err(Fail::Stop(s)) => return Err(s),
            Err(Fail::Refused(r)) => return failed(r.of_result(name, heap)),
        };
        let (grown, layout) = above.finish();
        self.memory.adopt(grown, layout);
        if !self.fits(run, shapes, slot, result) {
            return failed(format!("its result is not of type {name}").into());
        }
        Ok(slot)
    }

    /// Whether the result `s` of a host function is of type `t`.
    fn fits(&self, run: &Run, shapes: &[Shape], s: Slot, t: u32) -> bool {
        let mut counters = Counters::unlimited();
        let cells = self.memory.cells();
        let mut open = [(Slot::EMPTY, 0u32, 0u32); MAX_COMPARE_DEPTH];
        let mut n = 0;
        let mut next = Some((s, t));
        loop {
            if let Some((s, t)) = next.take() {
                if !is(run.bundles, shapes, s, t) {
                    return false;
                }
                let enter = match s.tag() {
                    kind::OPTIONAL => !s.is_none(),
                    kind::LIST_BUILT | kind::MAP_BUILT => s.a > 0,
                    _ => false,
                };
                if enter {
                    open[n] = (s, t, 0);
                    n += 1;
                }
            }
            let Some(top) = n.checked_sub(1) else { return true };
            let (s, t, i) = open[top];
            let width = match s.tag() {
                kind::OPTIONAL => 1,
                kind::MAP_BUILT => 2 * s.a,
                _ => s.a,
            };
            if i == width {
                n = top;
                continue;
            }
            open[top].2 = i + 1;
            next = Some(match shapes[t as usize] {
                Shape::Optional(e) => (Slot { somes: s.somes - 1, ..s }, e),
                Shape::List(e) => (item(run, &mut counters, cells, s, i).expect("no limit"), e),
                Shape::Map(k, _) if i % 2 == 0 => (key(run, cells, s, i / 2), k),
                Shape::Map(_, v) => (value(run, &mut counters, cells, s, i / 2).expect("no limit"), v),
                _ => unreachable!("a value with parts is of a type with parts"),
            });
        }
    }

    fn distinct(&self, run: &Run, m: Slot) -> bool {
        (1..m.a).all(|i| {
            let (a, b) = (key(run, self.memory.cells(), m, i - 1), key(run, self.memory.cells(), m, i));
            key_order(run, self.memory.bytes(), a, b).is_ne()
        })
    }
}

