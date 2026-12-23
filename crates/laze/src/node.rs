//! How Rust reads the nodes of a layout.
//!
//! The views of `formats::layout` read nodes too, for callers of this crate. They can't be used
//! here, because the compiler takes their offsets from the nodes of a file, which it reads with the
//! functions below. The offsets here are thus written by hand, and the end of this file checks each
//! against `spec/layout.json`.

use crate::formats::layout::NodeKind;
#[cfg(feature = "json")]
use crate::formats::layout::Node;
use crate::linked::u32_at;
#[cfg(feature = "json")]
use crate::view::View;

/// The offset of `types` in a `layout`.
const TYPES: usize = 8;

/// The size of a `node`, and the offsets of its parts.
pub(crate) const NODE: usize = 40;
const KIND: usize = 0;
const PLAIN: usize = 1;
const HEIGHT: usize = 2;
const ALIGN: usize = 3;
const SIZE: usize = 4;
const SHAPE: usize = 12;
/// The offset of what the case of the `shape` has.
const PART: usize = 16;

/// A node of a layout, and the bytes of the file that it is in.
#[derive(Clone, Copy)]
pub(crate) struct LayoutNode<'m> {
    pub(crate) mem: &'m [u8],
    fixed: &'m [u8; NODE],
}

/// The `shape` of a node, which its kind decides.
#[derive(Clone, Copy)]
pub(crate) enum Shape {
    Leaf,
    /// How many cases or flags an enum or a flags type has.
    Labels(u32),
    Elem(Held),
    Record(Record),
    Variant(Variant),
    Base(Base),
}

/// What a list, map, option, box, sink or source holds, and the length of a fixed list, which is 0
/// for any other.
#[derive(Clone, Copy)]
pub(crate) struct Held {
    pub ty: u32,
    pub len: u32,
}

/// The fields of a record or tuple, each a [`Field`], and what validation visits, each a [`Check`].
#[derive(Clone, Copy)]
pub(crate) struct Record {
    pub fields: Items,
    pub checks: Items,
}

/// The cases of a variant or result, each the type of its payload if it has one, and the size of the
/// discriminant.
#[derive(Clone, Copy)]
pub(crate) struct Variant {
    pub cases: Items,
    pub disc_size: u32,
}

/// What a reference names.
#[derive(Clone, Copy)]
pub(crate) enum Base {
    /// A type of the same layout: an alias or a refinement of it.
    Local(u32),
    /// Type `decl` of import `from`.
    Import { from: u32, decl: u32 },
}

/// A list in the bytes of a layout.
#[derive(Clone, Copy)]
pub(crate) struct Items {
    /// The offset of the first item.
    pub first: u32,
    pub len: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct Field {
    pub offset: u32,
    pub ty: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct Check {
    pub offset: u32,
    pub ty: u32,
    pub levels: u32,
    pub kind: NodeKind,
}

impl Items {
    /// The offset of item `i`, where each has `size` bytes.
    #[inline(always)]
    const fn at(self, i: u32, size: u32) -> u32 {
        assert!(i < self.len, "list index out of range");
        self.first + i * size
    }
}

impl Field {
    pub const SIZE: u32 = 8;

    #[inline(always)]
    pub const fn read(mem: &[u8], off: u32) -> Field {
        let b = array::<{ Field::SIZE as usize }>(mem, off);
        Field { offset: u32_at(b, 0), ty: u32_at(b, 4) }
    }
}

impl Check {
    pub const SIZE: u32 = 12;

    #[inline(always)]
    pub const fn read(mem: &[u8], off: u32) -> Check {
        let b = array::<{ Check::SIZE as usize }>(mem, off);
        Check { offset: u32_at(b, 0), ty: u32_at(b, 4), levels: b[8] as u32, kind: kind_of(b[9]) }
    }
}

impl Record {
    #[inline(always)]
    pub const fn field(self, mem: &[u8], i: u32) -> Field {
        Field::read(mem, self.fields.at(i, Field::SIZE))
    }
}

impl Variant {
    /// The type of the payload of case `i`, if it has one.
    #[inline(always)]
    pub const fn case(self, mem: &[u8], i: u32) -> Option<u32> {
        let b = array::<8>(mem, self.cases.at(i, 8));
        if b[0] == 0 {
            return None;
        }
        Some(u32_at(b, 4))
    }
}

#[allow(clippy::len_without_is_empty)]
impl<'m> LayoutNode<'m> {
    #[inline(always)]
    pub const fn new(mem: &'m [u8], fixed: &'m [u8; NODE]) -> LayoutNode<'m> {
        LayoutNode { mem, fixed }
    }

    #[inline(always)]
    pub const fn kind(self) -> NodeKind {
        kind_of(self.fixed[KIND])
    }

    #[inline(always)]
    pub const fn plain(self) -> bool {
        self.fixed[PLAIN] != 0
    }

    #[inline(always)]
    pub const fn height(self) -> u32 {
        self.fixed[HEIGHT] as u32
    }

    #[inline(always)]
    pub const fn align(self) -> u32 {
        self.fixed[ALIGN] as u32
    }

    /// Where the payload of a variant, option or result starts in the value.
    #[inline(always)]
    pub const fn payload_offset(self) -> u32 {
        self.align()
    }

    #[inline(always)]
    pub const fn size(self) -> u32 {
        u32_at(self.fixed, SIZE)
    }

    #[inline(always)]
    pub const fn shape(self) -> Shape {
        match self.fixed[SHAPE] {
            0 => Shape::Leaf,
            1 => Shape::Labels(u32_at(self.fixed, PART)),
            2 => Shape::Elem(self.held()),
            3 => Shape::Record(self.parts()),
            4 => Shape::Variant(Variant { cases: self.items(PART), disc_size: self.fixed[PART + 8] as u32 }),
            5 => Shape::Base(match self.fixed[PART] {
                0 | 1 => Base::Local(u32_at(self.fixed, PART + 4)),
                2 => Base::Import { from: u32_at(self.fixed, PART + 4), decl: u32_at(self.fixed, PART + 8) },
                _ => panic!("bad discriminant"),
            }),
            _ => panic!("bad discriminant"),
        }
    }

    #[inline(always)]
    const fn held(self) -> Held {
        Held { ty: u32_at(self.fixed, PART), len: u32_at(self.fixed, PART + 4) }
    }

    #[inline(always)]
    const fn parts(self) -> Record {
        Record { fields: self.items(PART), checks: self.items(PART + 8) }
    }

    #[inline(always)]
    const fn items(self, at: usize) -> Items {
        Items { first: u32_at(self.fixed, at), len: u32_at(self.fixed, at + 4) }
    }

    /// The length of a fixed list, or how many cases or flags an enum or a flags type has. It is 0
    /// for any other.
    #[inline(always)]
    pub fn len(self) -> u32 {
        match self.shape() {
            Shape::Elem(e) => e.len,
            Shape::Labels(n) => n,
            _ => 0,
        }
    }

    /// What a reference names. None for a data node.
    #[inline(always)]
    pub const fn base(self) -> Option<Base> {
        match self.shape() {
            Shape::Base(b) => Some(b),
            _ => None,
        }
    }

    /// The parts of a record, for a caller that knows it is one from its `kind`. With a check of the
    /// shape in each read, a rule on a field is 6% slower and JSON decoding 3%.
    #[inline(always)]
    fn record(self) -> Record {
        debug_assert!(matches!(self.shape(), Shape::Record(_)), "node has no fields");
        self.parts()
    }

    #[inline(always)]
    pub fn field(self, i: u32) -> Field {
        self.record().field(self.mem, i)
    }
}

#[cfg(feature = "json")]
impl<'m> LayoutNode<'m> {
    /// The view of the node.
    #[inline(always)]
    pub fn view(self) -> Node<'m> {
        Node(View { mem: self.fixed, off: 0 })
    }

    /// The number of fields of a record.
    #[inline(always)]
    pub fn fields(self) -> u32 {
        self.record().fields.len
    }

    /// The type that a list, map, option or box holds.
    #[inline(always)]
    pub fn elem(self) -> u32 {
        debug_assert!(matches!(self.shape(), Shape::Elem(_)), "node has no elem");
        self.held().ty
    }

    /// The type of the payload of case `i` of a variant, option or result, if it has one.
    #[inline(always)]
    pub fn case(self, i: u32) -> Option<u32> {
        match self.shape() {
            Shape::Variant(c) => c.case(self.mem, i),
            Shape::Elem(e) => (i == 1).then_some(e.ty),
            _ => panic!("node has no cases"),
        }
    }

    /// The size of the discriminant of a variant, option, result or enum.
    #[inline(always)]
    pub fn disc_size(self) -> u32 {
        match self.shape() {
            Shape::Variant(c) => c.disc_size,
            Shape::Elem(_) => 1,
            Shape::Labels(_) => self.size(),
            _ => panic!("node has no discriminant"),
        }
    }
}

/// The `types` of the layout at `layout` in `file`.
pub(crate) const fn nodes(file: &[u8], layout: u32) -> &[[u8; NODE]] {
    let types = layout as usize + TYPES;
    let (ptr, len) = (u32_at(file, types) as usize, u32_at(file, types + 4) as usize);
    file.split_at(ptr).1.split_at(len * NODE).0.as_chunks().0
}

#[inline(always)]
const fn kind_of(disc: u8) -> NodeKind {
    NodeKind::from_disc(disc as u32).expect("bad discriminant")
}

#[inline(always)]
const fn array<const N: usize>(mem: &[u8], off: u32) -> &[u8; N] {
    mem.split_at(off as usize).1.first_chunk().expect("a part of a layout")
}

/// What is above reads a node as `spec/layout.json` declares it.
const _: () = {
    use crate::formats::layout::{Layout, Node, NodeBase, NodeCheck, NodeElem, NodeField, NodeImport, NodeRecord, NodeShape, NodeVariant};
    use crate::view::{Case, Elem, Field as At, Opt, Part, Reads};

    const fn at<P: Part>() -> usize {
        P::OFFSET as usize
    }
    const fn size<T: Elem<'static>>() -> usize {
        T::SIZE as usize
    }
    /// Whether what case `I` of the shape has is a `T` at [`PART`].
    const fn case<const I: u32, T: Reads<'static, Case<NodeShape<'static>, I>>>() -> bool {
        T::READS && SHAPE + at::<Case<NodeShape, I>>() == PART
    }

    assert!(at::<At<Layout, 1>>() == TYPES && size::<Node>() == NODE);
    assert!(at::<At<Node, 0>>() == KIND && at::<At<Node, 1>>() == PLAIN && at::<At<Node, 2>>() == HEIGHT);
    assert!(at::<At<Node, 3>>() == ALIGN && at::<At<Node, 4>>() == SIZE && at::<At<Node, 6>>() == SHAPE);
    assert!(case::<1, u32>() && case::<2, NodeElem>() && case::<3, NodeRecord>());
    assert!(case::<4, NodeVariant>() && case::<5, NodeBase>());
    assert!(at::<At<NodeElem, 0>>() == 0 && at::<At<NodeElem, 1>>() == 4);
    assert!(at::<At<NodeRecord, 0>>() == 0 && at::<At<NodeRecord, 1>>() == 8);
    assert!(at::<At<NodeVariant, 0>>() == 0 && at::<At<NodeVariant, 1>>() == 8);
    assert!(at::<Case<NodeBase, 0>>() == 4 && at::<Case<NodeBase, 1>>() == 4 && at::<Case<NodeBase, 2>>() == 4);
    assert!(at::<At<NodeImport, 0>>() == 0 && at::<At<NodeImport, 1>>() == 4);
    assert!(at::<At<NodeField, 0>>() == 0 && at::<At<NodeField, 1>>() == 4 && size::<NodeField>() == Field::SIZE as usize);
    assert!(at::<At<NodeCheck, 0>>() == 0 && at::<At<NodeCheck, 1>>() == 4 && at::<At<NodeCheck, 2>>() == 8);
    assert!(at::<At<NodeCheck, 3>>() == 9 && size::<NodeCheck>() == Check::SIZE as usize);
    assert!(size::<Opt<'static, u32>>() == 8 && Opt::<'static, u32>::PAYLOAD == 4);
};
