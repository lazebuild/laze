use crate::formats::layout::NodeKind as Kind;
use crate::linked::{data, Layouts, Ty};
use crate::node::{Check, Field, Held, LayoutNode, Record, Shape, Variant};
use crate::view::MAX_DEPTH;
use crate::Type;

/// What a walk does with each part of a value. `src` is the offset of the part, and `dst` that of
/// its copy.
pub trait Visit<'m> {
    type Error;

    /// Whether the walk visits the `checks` of a record, and nothing of a `plain` value. If not, it
    /// visits every field.
    const CHECKS: bool;

    fn leaf(&mut self, kind: Kind, n: LayoutNode<'m>, src: u32, dst: u32) -> Result<(), Self::Error>;

    fn string(&mut self, src: u32, dst: u32) -> Result<(), Self::Error>;

    /// Visits a discriminant of `size` bytes, which `cases` cases have, and returns it.
    fn disc(&mut self, size: u32, cases: u32, src: u32, dst: u32) -> Result<u32, Self::Error>;

    fn pointer(&mut self, n: LayoutNode<'m>, elem: LayoutNode<'m>, src: u32, dst: u32) -> Result<Region, Self::Error>;

    fn order(&mut self, _key: LayoutNode<'m>, _prev: u32, _src: u32) -> Result<(), Self::Error> {
        Ok(())
    }

    fn depth_limit(&mut self, _src: u32) -> Self::Error {
        unreachable!("a valid value nests at most MAX_DEPTH deep")
    }
}

/// The `src` and `dst` of what a pointer leads to and the number of elements there, or `None` if
/// there is nothing to visit.
pub type Region = Option<(u32, u32, u32)>;

/// Visits the value of `ty` at `src`, in the order of `spec/layout.md` Validation.
pub fn walk<'m, V: Visit<'m>>(v: &mut V, ty: Type<'m>, src: u32, dst: u32) -> Result<(), V::Error> {
    if V::CHECKS && ty.layout_node().height() > MAX_DEPTH {
        return Err(v.depth_limit(src));
    }
    let root = Part { ty: ty.ty(), src, dst, level: 0 };
    match open(v, &ty.schemas, root)? {
        Some(f) => run(v, &ty.schemas, f),
        None => Ok(()),
    }
}

/// Visits the `n` elements of type `ty` at `src`, or the entries of a map.
#[cfg(feature = "runtime")]
pub(crate) fn walk_elems<'m, V: Visit<'m>>(v: &mut V, ty: Type<'m>, src: u32, n: u32, map: bool) -> Result<(), V::Error> {
    let list = &ty.schemas;
    let t = data(list, ty.ty());
    let e = list.node(t);
    if V::CHECKS && n > 0 && 1 + e.height() - map as u32 > MAX_DEPTH {
        return Err(v.depth_limit(first(e, map, src)));
    }
    match elems(v, e, Part { ty: t, src, dst: src, level: 1 }, n, map)? {
        Some(f) => run(v, list, f),
        None => Ok(()),
    }
}

/// A part of a value that is still to visit.
#[derive(Clone, Copy)]
struct Part {
    ty: Ty,
    src: u32,
    dst: u32,
    level: u32,
}

/// The records, elements or entries of one type that a walk is in, from the current one on.
#[derive(Clone, Copy)]
struct Frame {
    ty: Ty,
    step: Step,
    level: u8,
    src: u32,
    dst: u32,
    /// How many are left, with the current one.
    left: u32,
    /// The offset of the next check or field of the record, or 1 after the first entry.
    at: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Fields,
    Elems,
    Entries,
}

const EMPTY: Frame = Frame { ty: Ty { place: 0, index: 0 }, step: Step::Fields, level: 0, src: 0, dst: 0, left: 0, at: 0 };

/// How many frames of a [`Stack`] are ready from the start. Few values nest deeper.
const NEAR: usize = 8;

/// The frames that a walk returns to. A frame has a greater level than the one below it, so there
/// are fewer than [`MAX_DEPTH`]. Most are in `far`, which a walk fills only if it gets there.
/// Filled at the start, they made a small value 12% slower to validate.
struct Stack {
    near: [Frame; NEAR],
    far: Option<[Frame; MAX_DEPTH as usize - NEAR]>,
    len: usize,
}

impl Stack {
    #[inline(always)]
    fn push(&mut self, f: Frame) {
        if self.len < NEAR {
            self.near[self.len] = f;
        } else {
            if self.far.is_none() {
                self.far = Some([EMPTY; MAX_DEPTH as usize - NEAR]);
            }
            let Some(far) = &mut self.far else { unreachable!("just filled") };
            far[self.len - NEAR] = f;
        }
        self.len += 1;
    }

    #[inline(always)]
    fn pop(&mut self) -> Option<Frame> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        if self.len < NEAR {
            return Some(self.near[self.len]);
        }
        let Some(far) = &self.far else { unreachable!("a pushed frame") };
        Some(far[self.len - NEAR])
    }
}

fn run<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, mut f: Frame) -> Result<(), V::Error> {
    let mut stack = Stack { near: [EMPTY; NEAR], far: None, len: 0 };
    loop {
        let part = match f.step {
            Step::Fields => fields(v, list, &mut f)?,
            Step::Elems => elem(list, &mut f),
            Step::Entries => entries(v, list, &mut f)?,
        };
        let opened = match part {
            Some(p) => open(v, list, p)?,
            None => None,
        };
        if let Some(g) = opened {
            if f.left > 0 {
                stack.push(f);
            }
            f = g;
        } else if f.left == 0 {
            match stack.pop() {
                Some(g) => f = g,
                None => return Ok(()),
            }
        }
    }
}

/// The offsets of the first check or field of a record, and of the end of the last.
#[inline(always)]
fn span<'m, V: Visit<'m>>(r: Record) -> (u32, u32) {
    let (list, size) = if V::CHECKS { (r.checks, Check::SIZE) } else { (r.fields, Field::SIZE) };
    (list.first, list.first + list.len * size)
}

/// Visits the fields of the records of `f` up to one that has parts of its own.
#[inline(always)]
fn fields<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, f: &mut Frame) -> Result<Option<Part>, V::Error> {
    let n = list.node(f.ty);
    let Shape::Record(parts) = n.shape() else { unreachable!("a record") };
    let (size, (first, end)) = (n.size(), span::<V>(parts));
    while f.left > 0 {
        let (at, src, dst) = (f.at, f.src, f.dst);
        f.at += if V::CHECKS { Check::SIZE } else { Field::SIZE };
        if f.at == end {
            (f.at, f.src, f.dst, f.left) = (first, src + size, dst + size, f.left - 1);
        }
        let part = if V::CHECKS {
            check(v, list, Check::read(n.mem, at), f.ty.place, Part { ty: f.ty, src, dst, level: f.level as u32 })?
        } else {
            let c = Field::read(n.mem, at);
            Some(Part { ty: Ty { index: c.ty, ..f.ty }, src: src + c.offset, dst: dst + c.offset, level: f.level as u32 })
        };
        if part.is_some() {
            return Ok(part);
        }
    }
    Ok(None)
}

/// Visits the field of record `r` that `c` names. Returns it, or its payload, if it has parts.
#[inline(always)]
fn check<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, c: Check, place: u32, r: Part) -> Result<Option<Part>, V::Error> {
    let ty = Ty { place, index: c.ty };
    let p = Part { ty, src: r.src + c.offset, dst: r.dst + c.offset, level: r.level + c.levels };
    match c.kind {
        Kind::String => v.string(p.src, p.dst)?,
        kind @ (Kind::Bool | Kind::Char) => v.leaf(kind, list.node(ty), p.src, p.dst)?,
        Kind::Enum => v.leaf(Kind::Enum, list.node(data(list, ty)), p.src, p.dst)?,
        Kind::Option => return option(v, list, p),
        _ => return Ok(Some(p)),
    }
    Ok(None)
}

#[inline(always)]
fn elem<'m, L: Layouts<'m>>(list: &L, f: &mut Frame) -> Option<Part> {
    let p = Part { ty: f.ty, src: f.src, dst: f.dst, level: f.level as u32 };
    let size = list.node(f.ty).size();
    (f.src, f.dst, f.left) = (f.src + size, f.dst + size, f.left - 1);
    Some(p)
}

/// Visits the entries of `f` up to one whose value has parts of its own.
#[inline(always)]
fn entries<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, f: &mut Frame) -> Result<Option<Part>, V::Error> {
    let e = list.node(f.ty);
    let (size, kf, vf) = (e.size(), e.field(0), e.field(1));
    let (k, ty) = (list.node(Ty { index: kf.ty, ..f.ty }), Ty { index: vf.ty, ..f.ty });
    let plain = V::CHECKS && list.node(ty).plain();
    while f.left > 0 {
        let (src, dst) = (f.src, f.dst);
        key(v, k, src + kf.offset, dst + kf.offset)?;
        if f.at > 0 {
            v.order(k, src - size, src)?;
        }
        (f.at, f.src, f.dst, f.left) = (1, src + size, dst + size, f.left - 1);
        if !plain {
            return Ok(Some(Part { ty, src: src + vf.offset, dst: dst + vf.offset, level: f.level as u32 }));
        }
    }
    Ok(None)
}

#[inline(always)]
fn key<'m, V: Visit<'m>>(v: &mut V, k: LayoutNode<'m>, src: u32, dst: u32) -> Result<(), V::Error> {
    match k.kind() {
        Kind::String => v.string(src, dst),
        _ if V::CHECKS && k.plain() => Ok(()),
        kind => v.leaf(kind, k, src, dst),
    }
}

enum Opened {
    /// The part has one part, such as the payload of an option.
    Part(Part),
    Frame(Frame),
    None,
}

/// Visits a part, and returns the frame of what it holds.
#[inline(always)]
fn open<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, mut p: Part) -> Result<Option<Frame>, V::Error> {
    loop {
        match follow(v, list, p)? {
            Opened::Part(q) => p = q,
            Opened::Frame(f) => return Ok(Some(f)),
            Opened::None => return Ok(None),
        }
    }
}

#[inline(always)]
fn follow<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, p: Part) -> Result<Opened, V::Error> {
    let n = list.node(p.ty);
    let part = match n.shape() {
        Shape::Base(_) => Some(Part { ty: data(list, p.ty), ..p }),
        Shape::Record(f) => return Ok(framed(record::<V>(f, p, 1))),
        Shape::Variant(c) => variant(v, list, n, c, p)?,
        Shape::Labels(_) => {
            v.leaf(n.kind(), n, p.src, p.dst)?;
            None
        }
        Shape::Leaf => {
            match n.kind() {
                Kind::String | Kind::Trusted => v.string(p.src, p.dst)?,
                kind => v.leaf(kind, n, p.src, p.dst)?,
            }
            None
        }
        Shape::Elem(e) => match n.kind() {
            Kind::Option => option(v, list, p)?,
            Kind::Box => boxed(v, list, n, e, p)?,
            _ => return Ok(framed(many(v, list, n, e, p)?)),
        },
    };
    Ok(match part {
        Some(q) => Opened::Part(q),
        None => Opened::None,
    })
}

#[inline(always)]
fn framed(f: Option<Frame>) -> Opened {
    match f {
        Some(f) => Opened::Frame(f),
        None => Opened::None,
    }
}

/// Visits an option. The discriminant comes first, because most need nothing of their node.
#[inline(always)]
fn option<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, p: Part) -> Result<Option<Part>, V::Error> {
    if v.disc(1, 2, p.src, p.dst)? == 0 {
        return Ok(None);
    }
    let ty = data(list, p.ty);
    let n = list.node(ty);
    let Shape::Elem(e) = n.shape() else { unreachable!("an option") };
    payload(v, list, n, Part { ty: Ty { index: e.ty, ..ty }, ..p })
}

#[inline(always)]
fn variant<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, n: LayoutNode<'m>, c: Variant, p: Part) -> Result<Option<Part>, V::Error> {
    let disc = v.disc(c.disc_size, c.cases.len, p.src, p.dst)?;
    match c.case(n.mem, disc) {
        Some(index) => payload(v, list, n, Part { ty: Ty { index, ..p.ty }, level: p.level + 1, ..p }),
        None => Ok(None),
    }
}

/// The payload of the variant or option `n`, where `p` is the value with the type of its payload.
#[inline(always)]
fn payload<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, n: LayoutNode<'m>, p: Part) -> Result<Option<Part>, V::Error> {
    let off = n.payload_offset();
    target(v, list, Part { src: p.src + off, dst: p.dst + off, ..p })
}

#[inline(always)]
fn boxed<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, n: LayoutNode<'m>, e: Held, p: Part) -> Result<Option<Part>, V::Error> {
    let ty = Ty { index: e.ty, ..p.ty };
    match v.pointer(n, list.node(ty), p.src, p.dst)? {
        Some((src, dst, _)) => target(v, list, Part { ty, src, dst, ..p }),
        None => Ok(None),
    }
}

/// The region root `p`, unless it is `plain`.
#[inline(always)]
fn target<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, p: Part) -> Result<Option<Part>, V::Error> {
    if V::CHECKS {
        let n = list.node(p.ty);
        if p.level + n.height() > MAX_DEPTH {
            return Err(v.depth_limit(p.src));
        }
        if n.plain() {
            return Ok(None);
        }
    }
    Ok(Some(p))
}

/// Visits a list or map, and returns the frame of its elements.
#[inline(always)]
fn many<'m, L: Layouts<'m>, V: Visit<'m>>(v: &mut V, list: &L, n: LayoutNode<'m>, of: Held, p: Part) -> Result<Option<Frame>, V::Error> {
    let (map, len) = (n.kind() == Kind::Map, of.len);
    let ty = data(list, Ty { index: of.ty, ..p.ty });
    let (e, level) = (list.node(ty), p.level + 1);
    if !map && len > 0 {
        return elems(v, e, Part { ty, level, ..p }, len, false);
    }
    let Some((src, dst, len)) = v.pointer(n, e, p.src, p.dst)? else {
        return Ok(None);
    };
    if V::CHECKS && len > 0 && level + e.height() - map as u32 > MAX_DEPTH {
        return Err(v.depth_limit(first(e, map, src)));
    }
    elems(v, e, Part { ty, src, dst, level }, len, map)
}

/// The offset of the first region root of the elements at `src`.
fn first(elem: LayoutNode<'_>, map: bool, src: u32) -> u32 {
    if map {
        src + elem.field(1).offset
    } else {
        src
    }
}

/// Visits the `n` elements of node `e` at `p`. Returns their frame if they have parts of their own.
#[inline(always)]
fn elems<'m, V: Visit<'m>>(v: &mut V, e: LayoutNode<'m>, p: Part, n: u32, map: bool) -> Result<Option<Frame>, V::Error> {
    if n == 0 || !map && V::CHECKS && e.plain() {
        return Ok(None);
    }
    let (step, level) = match e.shape() {
        _ if map => (Step::Entries, p.level),
        Shape::Record(f) => return Ok(record::<V>(f, p, n)),
        Shape::Elem(_) | Shape::Variant(_) => (Step::Elems, p.level),
        Shape::Leaf | Shape::Labels(_) | Shape::Base(_) => return leaves(v, e.kind(), e, p, n).map(|()| None),
    };
    Ok(Some(Frame { ty: p.ty, step, level: level as u8, src: p.src, dst: p.dst, left: n, at: 0 }))
}

/// The frame of `n` records at `p`, or `None` if they have no parts to visit.
#[inline(always)]
fn record<'m, V: Visit<'m>>(r: Record, p: Part, n: u32) -> Option<Frame> {
    let (first, end) = span::<V>(r);
    (first != end).then(|| Frame { ty: p.ty, step: Step::Fields, level: p.level as u8 + 1, src: p.src, dst: p.dst, left: n, at: first })
}

/// Visits `n` leaves of one kind.
fn leaves<'m, V: Visit<'m>>(v: &mut V, kind: Kind, e: LayoutNode<'m>, p: Part, n: u32) -> Result<(), V::Error> {
    let (size, text) = (e.size(), kind.is_text());
    for i in 0..n {
        let (src, dst) = (p.src + i * size, p.dst + i * size);
        if text {
            v.string(src, dst)?;
        } else {
            v.leaf(kind, e, src, dst)?;
        }
    }
    Ok(())
}
