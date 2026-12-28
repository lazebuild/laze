//! The walk of an encode: the value, and the stack of open containers.

use super::node::Schemas;
use super::output::Output;
use super::{Code, NONE};
use crate::formats::layout::NodeKind as Kind;
use crate::linked::Ty;
use crate::node::LayoutNode;
use crate::view::{KeyKind, KeyRef, Keys, Str, View, MAX_DEPTH};
use crate::Type;

/// The bytes that hold a value, and the schemas that its type reaches.
#[derive(Clone, Copy)]
pub(crate) struct Value<'a> {
    pub schemas: Schemas<'a>,
    pub mem: &'a [u8],
}

/// The record of a tagged variant.
pub(crate) struct Tagged<'a> {
    /// The tag.
    pub name: &'a [u8],
    /// The type of the record, or `NONE` for a case without a payload.
    pub ty: Ty,
    pub off: u32,
    pub fields: u32,
    /// The field of a fallback case that holds the tag, or `NONE`.
    pub skip: u32,
}

impl<'a> Value<'a> {
    /// The value of the type `ty`, and the type without its references.
    #[inline(always)]
    pub fn new(ty: Type<'a>, mem: &'a [u8]) -> (Value<'a>, Ty) {
        let schemas = Schemas(ty.schemas);
        (Value { schemas, mem }, schemas.at(ty.schema, ty.index))
    }

    #[inline(always)]
    pub fn node(self, t: Ty) -> LayoutNode<'a> {
        self.schemas.node(t)
    }

    #[inline(always)]
    pub fn view(self, off: u32) -> View<'a> {
        View { mem: self.mem, off }
    }

    #[inline(always)]
    pub fn deref(self, mut t: Ty, mut off: u32) -> (Ty, u32) {
        for _ in 0..=MAX_DEPTH {
            if self.node(t).kind() != Kind::Box {
                return (t, off);
            }
            (t, off) = (self.schemas.elem(t), self.view(off).u32(0));
        }
        unreachable!("a type without a value")
    }

    /// Whether the option at `off` is none.
    #[inline(always)]
    pub fn is_none(self, off: u32) -> bool {
        self.view(off).u8(0) == 0
    }

    /// The first item of a list or map, and how many it has.
    #[inline(always)]
    pub fn items(self, n: LayoutNode<'a>, off: u32) -> (u32, u32) {
        match n.len() {
            0 => (self.view(off).u32(0), self.view(off).u32(4)),
            len => (off, len),
        }
    }

    /// Follows the options, boxes and untagged variants from the value at `off` to one that writes an
    /// item. None if one of them is a null. `untagged` is called with the type of each untagged variant,
    /// its case, and the type and the offset of its payload. Fails if a some holds a null.
    #[inline(always)]
    pub fn follow(
        self,
        mut t: Ty,
        mut off: u32,
        mut untagged: impl FnMut(Ty, u32, Ty, u32) -> Result<(), Code>,
    ) -> Result<Option<(Ty, u32)>, Code> {
        let mut some = false;
        loop {
            let n = self.node(t);
            let next = match n.kind() {
                Kind::Box => Some((self.schemas.elem(t), self.view(off).u32(0))),
                Kind::Option if self.is_none(off) => None,
                Kind::Option => Some((self.schemas.elem(t), off + n.payload_offset())),
                Kind::Variant if n.untagged() => match self.schemas.chosen(t, self.view(off)) {
                    (_, None) => None,
                    (i, Some(p)) => {
                        let at = off + n.payload_offset();
                        untagged(t, i, p, at)?;
                        Some((p, at))
                    }
                },
                _ => return Ok(Some((t, off))),
            };
            match next {
                Some(x) => (t, off) = x,
                None if some => return Err(Code::Unrepresentable),
                None => return Ok(None),
            }
            some |= n.kind() == Kind::Option;
        }
    }

    /// Finds the first entry whose key repeats an earlier one, among `n` entries of the type `e`,
    /// each of `size` bytes from `first` on.
    pub fn repeat(self, out: &mut impl Output, e: Ty, first: u32, n: u32, size: u32) -> Result<Option<KeyRef<'a>>, Code> {
        let keys = Keys { mem: self.mem, bytes: self.mem, first: first as usize, stride: size as usize, path: self.schemas.key(e) };
        if keys.ascend(n) {
            return Ok(None);
        }
        let repeat = out.scratch(4 * n as usize, |words| {
            let words = words.as_chunks_mut().0;
            keys.sort(words);
            keys.repeat(words)
        });
        Ok(repeat.ok_or(Code::TooLarge)?.map(|i| keys.get(i)))
    }

    /// The key of the entry of the type `e` at `off`, and the type and the offset of its value.
    #[inline(always)]
    pub fn entry(self, e: Ty, off: u32) -> (KeyRef<'a>, Ty, u32) {
        let (r, off) = self.deref(e, off);
        let (key, value) = (self.schemas.field(r, 0), self.schemas.field(r, 1));
        let (k, at) = self.deref(key.ty, off + key.offset);
        let key = KeyKind::of(self.node(k).kind()).read(self.mem, &self.mem[at as usize..]);
        (key, value.ty, off + value.offset)
    }

    /// Whether `key` in the rest field of the record `rec` would repeat one of its names, or the tag
    /// of `variant`, which it is a payload of or `NONE`.
    pub fn collides(self, key: &[u8], rec: Ty, variant: Ty) -> bool {
        variant != Ty::NONE && Some(key) == self.node(variant).tag() || self.node(rec).find(key).is_some()
    }

    /// Fails for a fallback case whose tag is the name of another case.
    pub fn tagged(self, t: Ty, off: u32) -> Result<Tagged<'a>, Code> {
        let n = self.node(t);
        let (i, payload) = self.schemas.chosen(t, self.view(off));
        let Some(p) = payload else {
            return Ok(Tagged { name: n.name(i), ty: Ty::NONE, off: 0, fields: 0, skip: NONE });
        };
        let (r, off) = self.deref(p, off + n.payload_offset());
        let (mut name, mut skip) = (n.name(i), NONE);
        if n.fallback() == Some(i) {
            skip = self.node(r).find(n.tag().expect("a tagged variant")).expect("the field of the tag");
            let field = self.schemas.field(r, skip);
            name = Str(self.view(self.deref(field.ty, off + field.offset).1)).bytes();
            if n.find(name).is_some() {
                return Err(Code::Unrepresentable);
            }
        }
        Ok(Tagged { name, ty: r, off, fields: self.node(r).fields(), skip })
    }

    /// Whether field `i` of the record `r` at `off` is a none.
    #[inline(always)]
    pub fn is_absent(self, r: Ty, off: u32, i: u32) -> bool {
        let f = self.schemas.field(r, i);
        let (t, at) = self.deref(f.ty, off + f.offset);
        self.node(t).kind() == Kind::Option && self.is_none(at)
    }

    /// Whether field `i` of the record `r` at `off` has a member where names are written. A none has no
    /// member, and the rest field has one for each entry.
    #[inline(always)]
    pub fn has_member(self, r: Ty, off: u32, i: u32) -> bool {
        if self.node(r).rest() == Some(i) { self.rest_len(r, off, i) > 0 } else { !self.is_absent(r, off, i) }
    }

    /// The number of entries that field `i` of the record `r` at `off` has, which is its rest field.
    #[inline(always)]
    pub fn rest_len(self, r: Ty, off: u32, i: u32) -> u32 {
        let f = self.schemas.field(r, i);
        self.view(self.deref(f.ty, off + f.offset).1).u32(4)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Op {
    #[default]
    List,
    Tuple,
    Record,
    Cased,
    Map,
}

/// An open container.
#[derive(Clone, Copy, Default)]
pub(crate) struct Frame {
    pub op: Op,
    pub ty: Ty,
    pub off: u32,
    /// The items, entries or fields written, of `n`.
    pub i: u32,
    pub n: u32,
    /// The entries of the rest field written, where field `i` of a record is one.
    pub j: u32,
    /// The type of an item or entry, or the variant of a tagged record, or `NONE`.
    pub aux: Ty,
    /// The size of an item or entry, or the field of a tagged record that holds its tag, or `NONE`.
    pub skip: u32,
    /// The members of a record that are still to be written, of up to 64 fields. Bit `n` is field
    /// `i + n`.
    #[cfg(feature = "cbor")]
    pub present: u64,
}

const _: () = assert!(core::mem::size_of::<Frame>() <= 48);

/// The number of [`Frames`] that are zeroed on each call.
const NEAR: usize = 8;

/// The open containers. Those past the first [`NEAR`] are zeroed only when a value nests deeper,
/// because zeroing them all would take a tenth of the encode of a small value.
pub(crate) struct Frames {
    pub depth: usize,
    near: [Frame; NEAR],
    far: Option<[Frame; MAX_DEPTH as usize - NEAR]>,
}

impl Frames {
    pub fn new() -> Frames {
        Frames { depth: 0, near: [Frame::default(); NEAR], far: None }
    }

    #[inline(always)]
    pub fn push(&mut self, f: Frame) {
        let i = self.depth;
        self.depth += 1;
        match i.checked_sub(NEAR) {
            None => self.near[i] = f,
            Some(j) => self.far.get_or_insert_with(|| [Frame::default(); MAX_DEPTH as usize - NEAR])[j] = f,
        }
    }

    /// The innermost open container.
    #[inline(always)]
    pub fn top(&mut self) -> &mut Frame {
        let i = self.depth - 1;
        match i.checked_sub(NEAR) {
            None => &mut self.near[i],
            Some(j) => &mut self.far.as_mut().expect("a frame that was pushed")[j],
        }
    }
}
