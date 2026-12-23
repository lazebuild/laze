use super::name_hash;
use crate::formats::layout::{NodeJson, NodeKind as Kind};
use crate::formats::meta::Base64;
use crate::linked::{data, Layouts, Ty};
use crate::node::{LayoutNode, Shape};
use crate::view::{Elem, KeyKind, KeyPath, List, Str, View, MAX_DEPTH};
use crate::Linked;

impl Ty {
    /// Stands for no type, where a frame has none.
    pub const NONE: Ty = Ty { place: u32::MAX, index: u32::MAX };
}

/// The list of schemas that the types of a call are in.
#[derive(Clone, Copy)]
pub(super) struct Schemas<'m>(pub &'m [Linked<'m>]);

#[inline(always)]
fn text<'m>(mem: &'m [u8], s: Str<'m>) -> &'m [u8] {
    &mem[s.0.u32(0) as usize..][..s.0.u32(4) as usize]
}

#[inline(always)]
fn fixed<'m, T: Elem<'m>>(mem: &'m [u8], off: u32) -> T {
    T::of(View { mem: &mem[off as usize..][..T::SIZE as usize], off: 0 })
}

#[inline(always)]
fn item<'m, T: Elem<'m>>(mem: &'m [u8], list: List<'m, T>, i: u32) -> T {
    assert!(i < list.len(), "list index out of range");
    fixed(mem, list.0.u32(0) + i * T::SIZE)
}

#[derive(Clone, Copy)]
pub(super) struct F {
    pub ty: Ty,
    pub offset: u32,
}

impl<'m> Schemas<'m> {
    /// The type that the references of node `index` of the schema at `place` end at.
    #[inline]
    pub fn at(self, place: u32, index: u32) -> Ty {
        data(&self.0, Ty { place, index })
    }

    #[inline(always)]
    pub fn node(self, t: Ty) -> LayoutNode<'m> {
        self.0.node(t)
    }

    #[inline(always)]
    pub fn elem(self, t: Ty) -> Ty {
        self.at(t.place, self.node(t).elem())
    }

    #[inline(always)]
    pub fn field(self, t: Ty, i: u32) -> F {
        let f = self.node(t).field(i);
        F { ty: self.at(t.place, f.ty), offset: f.offset }
    }

    #[inline]
    pub fn case(self, t: Ty, i: u32) -> Option<Ty> {
        self.node(t).case(i).map(|p| self.at(t.place, p))
    }

    /// The case that the value of the variant or result `t` at `v` has, and its payload.
    #[inline(always)]
    pub fn chosen(self, t: Ty, v: View<'_>) -> (u32, Option<Ty>) {
        let n = self.node(t);
        let Shape::Variant(c) = n.shape() else { unreachable!("a variant or a result") };
        let i = v.uint(0, c.disc_size) as u32;
        (i, c.case(n.mem, i).map(|p| self.at(t.place, p)))
    }

    pub fn unboxed(self, t: Ty) -> Ty {
        self.boxes(t).0
    }

    fn boxes(self, mut t: Ty) -> (Ty, u32) {
        for n in 0..=MAX_DEPTH {
            if self.node(t).kind() != Kind::Box {
                return (t, n);
            }
            t = self.elem(t);
        }
        unreachable!("a type without a value")
    }

    pub fn key(self, e: Ty) -> KeyPath {
        let (r, outer) = self.boxes(e);
        let f = self.field(r, 0);
        let (k, inner) = self.boxes(f.ty);
        KeyPath { kind: KeyKind::of(self.node(k).kind()), outer, offset: f.offset, inner }
    }
}

impl<'m> LayoutNode<'m> {
    #[inline(always)]
    fn json(self) -> Option<NodeJson<'m>> {
        Some(fixed(self.mem, self.view().json().get()?.0.u32(0)))
    }

    #[inline]
    pub(super) fn name(self, i: u32) -> &'m [u8] {
        self.name_in(self.json().expect("a node with names"), i)
    }

    #[inline]
    pub(super) fn field_name(self, i: u32) -> Option<&'m [u8]> {
        let j = self.json().expect("a record has names");
        (j.rest().get() != Some(i)).then(|| self.name_in(j, i))
    }

    #[inline(always)]
    fn name_in(self, j: NodeJson<'m>, i: u32) -> &'m [u8] {
        text(self.mem, item(self.mem, j.names(), i))
    }

    pub(super) fn names(self) -> impl Iterator<Item = &'m [u8]> {
        (0..self.json().map_or(0, |j| j.names().len())).map(move |i| self.name(i))
    }

    #[inline(always)]
    pub(super) fn rest(self) -> Option<u32> {
        self.json()?.rest().get()
    }

    pub(super) fn fallback(self) -> Option<u32> {
        self.json()?.fallback().get()
    }

    pub(super) fn tag(self) -> Option<&'m [u8]> {
        Some(text(self.mem, self.json()?.tag().get()?))
    }

    pub(super) fn class(self, c: usize) -> Option<u32> {
        item(self.mem, self.json().expect("an untagged variant's record").classes(), c as u32).get()
    }

    #[inline(always)]
    pub(super) fn shorthand(self) -> bool {
        self.json().is_some_and(|j| j.shorthand())
    }

    #[inline(always)]
    pub(super) fn untagged(self) -> bool {
        self.json().is_some_and(|j| j.untagged())
    }

    #[inline(always)]
    pub(super) fn entries(self) -> bool {
        self.json().is_some_and(|j| j.entries())
    }

    #[inline(always)]
    pub(super) fn base64(self) -> Option<Base64> {
        let a = self.json()?.base64().get()?;
        Some(Base64::from_disc(a as u32).expect("an alphabet"))
    }

    pub(super) fn find(self, k: &[u8]) -> Option<u32> {
        self.find_in(self.json()?, k)
    }

    #[inline]
    fn find_in(self, j: NodeJson<'m>, k: &[u8]) -> Option<u32> {
        let slots = j.slots();
        let n = slots.len();
        if n == 0 {
            return None;
        }
        let mut i = name_hash(k, j.seed()) >> j.shift();
        for _ in 0..j.probes() {
            let s = item(self.mem, slots, i).checked_sub(1)?;
            if self.name_in(j, s) == k {
                return Some(s);
            }
            i = (i + 1) & (n - 1);
        }
        unreachable!("a lookup probe without an empty slot")
    }

    #[inline]
    pub(super) fn field_named(self, next: u32, k: &[u8]) -> Option<u32> {
        let j = self.json()?;
        if next < self.fields() && self.name_in(j, next) == k && j.rest().get() != Some(next) {
            return Some(next);
        }
        self.find_in(j, k)
    }
}
