//! Reads what a codec needs of a layout's nodes, and the names and options in their `json`.

use crate::formats::layout::{NodeJson, NodeKind as Kind};
use crate::formats::meta::Base64;
use crate::linked::{data, u32_at, Layouts, Ty};
use crate::node::{LayoutNode, Shape};
use crate::view::{Elem, KeyKind, KeyPath, List, Str, View, MAX_DEPTH};
use crate::Linked;

impl Ty {
    /// Stands for no type, where a frame has none.
    pub const NONE: Ty = Ty { place: u32::MAX, index: u32::MAX };
}

/// The list of schemas that the types of a call are in.
#[derive(Clone, Copy)]
pub(crate) struct Schemas<'m>(pub &'m [Linked<'m>]);

/// The hash of a name in the index of a node (`spec/layout.md` Lookup).
#[inline]
pub(crate) fn name_hash(key: &[u8], seed: u32) -> u32 {
    const M: u32 = 0x9e37_79b1;
    let n = key.len();
    let mut h = seed ^ n as u32;
    let (words, tail) = key.as_chunks::<4>();
    for w in words {
        h = (h.rotate_left(5) ^ u32::from_le_bytes(*w)).wrapping_mul(M);
    }
    if !tail.is_empty() {
        let w = match n {
            0..4 => key[0] as u32 | (key[n >> 1] as u32) << 8 | (key[n - 1] as u32) << 16,
            _ => u32::from_le_bytes(key[n - 4..].try_into().unwrap()),
        };
        h = (h.rotate_left(5) ^ w).wrapping_mul(M);
    }
    h
}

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
pub(crate) struct F {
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

/// The names of the fields of a record.
#[derive(Clone, Copy)]
pub(crate) struct FieldNames<'m> {
    mem: &'m [u8],
    first: u32,
    len: u32,
    /// The rest field, or `u32::MAX` for none.
    pub rest: u32,
}

impl<'m> FieldNames<'m> {
    /// The bytes of the layout from the name of field `i` on, and the length of the name. None for the
    /// rest field, and after the last field.
    #[inline(always)]
    pub fn get(self, i: u32) -> Option<(&'m [u8], u32)> {
        if i >= self.len || i == self.rest {
            return None;
        }
        let s = &self.mem[(self.first + 8 * i) as usize..];
        Some((&self.mem[u32_at(s, 0) as usize..], u32_at(s, 4)))
    }
}

impl<'m> LayoutNode<'m> {
    #[inline(always)]
    fn json(self) -> Option<NodeJson<'m>> {
        Some(fixed(self.mem, self.view().json().get()?.0.u32(0)))
    }

    #[inline]
    pub(crate) fn name(self, i: u32) -> &'m [u8] {
        self.name_in(self.json().expect("a node with names"), i)
    }

    /// The names of the fields of a record.
    #[inline(always)]
    pub(crate) fn field_names(self) -> FieldNames<'m> {
        let j = self.json().expect("a record has names");
        FieldNames { mem: self.mem, first: j.names().0.u32(0), len: j.names().len(), rest: j.rest().get().unwrap_or(u32::MAX) }
    }

    #[inline(always)]
    fn name_in(self, j: NodeJson<'m>, i: u32) -> &'m [u8] {
        text(self.mem, item(self.mem, j.names(), i))
    }

    pub(crate) fn names(self) -> impl Iterator<Item = &'m [u8]> {
        (0..self.json().map_or(0, |j| j.names().len())).map(move |i| self.name(i))
    }

    #[inline(always)]
    pub(crate) fn rest(self) -> Option<u32> {
        self.json()?.rest().get()
    }

    pub(crate) fn fallback(self) -> Option<u32> {
        self.json()?.fallback().get()
    }

    pub(crate) fn tag(self) -> Option<&'m [u8]> {
        Some(text(self.mem, self.json()?.tag().get()?))
    }

    pub(crate) fn class(self, c: usize) -> Option<u32> {
        item(self.mem, self.json().expect("an untagged variant's record").classes(), c as u32).get()
    }

    #[inline(always)]
    pub(crate) fn shorthand(self) -> bool {
        self.json().is_some_and(|j| j.shorthand())
    }

    #[inline(always)]
    pub(crate) fn untagged(self) -> bool {
        self.json().is_some_and(|j| j.untagged())
    }

    #[inline(always)]
    pub(crate) fn entries(self) -> bool {
        self.json().is_some_and(|j| j.entries())
    }

    #[inline(always)]
    pub(crate) fn base64(self) -> Option<Base64> {
        let a = self.json()?.base64().get()?;
        Some(Base64::from_disc(a as u32).expect("an alphabet"))
    }

    pub(crate) fn find(self, k: &[u8]) -> Option<u32> {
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
    pub(crate) fn field_named(self, next: u32, k: &[u8]) -> Option<u32> {
        let j = self.json()?;
        if next < self.fields() && self.name_in(j, next) == k && j.rest().get() != Some(next) {
            return Some(next);
        }
        self.find_in(j, k)
    }
}

#[cfg(all(test, feature = "compile"))]
mod tests {
    use crate::common::tree;

    #[test]
    fn name_hash_vectors() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../conformance/names/hash.json");
        let doc = tree::parse(&std::fs::read(path).unwrap()).unwrap();
        let cases = doc.get("cases").and_then(|c| c.as_array()).unwrap();
        assert!(!cases.is_empty());
        for c in cases {
            let key = c.get("key").and_then(|v| v.as_str()).unwrap();
            let seed = c.get("seed").and_then(|v| v.as_u64()).unwrap() as u32;
            let want = c.get("hash").and_then(|v| v.as_u64()).unwrap() as u32;
            assert_eq!(super::name_hash(key.as_bytes(), seed), want, "{key:?} {seed}");
        }
    }
}
