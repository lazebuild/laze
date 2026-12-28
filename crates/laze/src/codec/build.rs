//! The value of a decode as it is built: the stack of open containers, and the arena.

use super::input::{region, Input, Reader, Text};
use super::node::Schemas;
use super::{Code, Error};
use crate::formats::layout::NodeKind as Kind;
use crate::linked::{u32_at, Ty};
use crate::node::LayoutNode;
use crate::view::{Arena, Staged, MAX_BYTES, MAX_DEPTH};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Op {
    #[default]
    List,
    Tuple,
    Record,
    Tagged,
    Cased,
    Map,
    Entries,
    Flags,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Space {
    #[default]
    Arena,
    Top,
}

/// Where a value goes: an offset in the arena, or a distance from the end of its buffer.
#[derive(Clone, Copy)]
pub(crate) struct Slot {
    space: Space,
    off: u32,
}

impl Slot {
    #[inline(always)]
    pub fn arena(off: u32) -> Slot {
        Slot { space: Space::Arena, off }
    }

    #[inline(always)]
    pub fn top(d: u32) -> Slot {
        Slot { space: Space::Top, off: d }
    }

    #[inline(always)]
    pub fn plus(self, n: u32) -> Slot {
        match self.space {
            Space::Arena => Slot::arena(self.off + n),
            Space::Top => Slot::top(self.off - n),
        }
    }
}

/// An open container.
#[derive(Clone, Copy, Default)]
pub(crate) struct Frame {
    pub op: Op,
    space: Space,
    /// The number of levels that what it holds is in.
    pub level: u8,
    /// Whether the case of a variant is in a map, and not in an array.
    pub map: bool,
    pub ty: Ty,
    off: u32,
    /// Where the container starts in the input.
    pub at: u32,
    pub base: u32,
    /// The items or members read.
    pub count: u32,
    /// The items or members to read, or `NONE` if the input does not give their count.
    pub left: u32,
    pub next: u32,
    pub aux: Ty,
    pub dup: u32,
}

const FRAME_SIZE: u32 = 48;

const OPS: [Op; 8] = [Op::List, Op::Tuple, Op::Record, Op::Tagged, Op::Cased, Op::Map, Op::Entries, Op::Flags];
const _: () = {
    let mut i = 0;
    while i < OPS.len() {
        assert!(OPS[i] as usize == i);
        i += 1;
    }
};
const _: () = assert!(core::mem::size_of::<Frame>() == FRAME_SIZE as usize);
const _: () = assert!(MAX_DEPTH < u8::MAX as u32, "a frame holds a level");

impl Frame {
    #[inline(always)]
    fn spill(&self) -> [u8; FRAME_SIZE as usize] {
        let w = [
            self.op as u32 | (self.space as u32) << 3 | (self.map as u32) << 4 | (self.level as u32) << 8,
            self.ty.place,
            self.ty.index,
            self.off,
            self.at,
            self.base,
            self.count,
            self.left,
            self.next,
            self.aux.place,
            self.aux.index,
            self.dup,
        ];
        let mut b = [0; FRAME_SIZE as usize];
        for (c, x) in b.as_chunks_mut::<4>().0.iter_mut().zip(w) {
            *c = x.to_le_bytes();
        }
        b
    }

    fn reload(b: &[u8; FRAME_SIZE as usize]) -> Frame {
        let c = b.as_chunks::<4>().0;
        let [w, place, index, off, at, base, count, left, next, aux_place, aux_index, dup] =
            core::array::from_fn(|i| u32::from_le_bytes(c[i]));
        Frame {
            op: OPS[(w & 7) as usize],
            space: if (w >> 3) & 1 == Space::Top as u32 { Space::Top } else { Space::Arena },
            map: (w >> 4) & 1 == 1,
            level: (w >> 8) as u8,
            ty: Ty { place, index },
            off,
            at,
            base,
            count,
            left,
            next,
            aux: Ty { place: aux_place, index: aux_index },
            dup,
        }
    }

    #[inline(always)]
    pub fn slot(&self) -> Slot {
        Slot { space: self.space, off: self.off }
    }

    fn bitset_len(&self, fields: u32) -> u32 {
        (fields + (self.op == Op::Tagged) as u32).div_ceil(8)
    }
}

/// The case that a tag gives.
#[derive(Clone, Copy)]
pub(crate) struct Tag {
    case: u32,
    fallback: bool,
    /// The string of the tag, if the case is a fallback that takes it now.
    text: u64,
}

pub(crate) struct Build<'d, 'm> {
    pub schemas: Schemas<'m>,
    pub arena: &'d mut Arena,
    /// The innermost open container. The others are on the arena's top.
    pub fr: Frame,
    pub depth: u32,
    /// The number of levels that the next value is in.
    pub level: u32,
}

/// Runs a decode into `arena`. If it fails, the values in the arena stay as they were.
pub(crate) fn decode_with(arena: &mut Arena, decode: impl FnOnce(&mut Arena) -> Result<u32, Error>) -> Result<u32, Error> {
    let (len, top) = (arena.len(), arena.top_len());
    let r = decode(&mut *arena);
    if r.is_err() {
        arena.truncate(len);
    }
    arena.truncate_top(top);
    r
}

impl<'d, 'm> Build<'d, 'm> {
    pub fn new(schemas: Schemas<'m>, level: u32, arena: &'d mut Arena) -> Build<'d, 'm> {
        Build { schemas, arena, fr: Frame::default(), depth: 0, level }
    }

    #[inline(always)]
    pub fn node(&self, t: Ty) -> LayoutNode<'m> {
        self.schemas.node(t)
    }

    pub fn alloc(&mut self, size: u32, align: u32, at: u32) -> Result<u32, Error> {
        self.arena.alloc_raw(size, align).map_err(|_| Error::new(Code::TooLarge, at))
    }

    pub fn push(&mut self, n: u32, at: u32) -> Result<u32, Error> {
        self.arena.push_top(n).ok_or(Error::new(Code::TooLarge, at))
    }

    #[inline(always)]
    pub fn mem(&mut self, s: Slot) -> &mut [u8] {
        match s.space {
            Space::Arena => &mut self.arena.as_bytes_mut()[s.off as usize..],
            Space::Top => {
                let top = self.arena.top_mut();
                let i = top.len() - s.off as usize;
                &mut top[i..]
            }
        }
    }

    #[inline(always)]
    pub fn set<const N: usize>(&mut self, s: Slot, x: [u8; N]) {
        *self.mem(s).first_chunk_mut().expect("a slot of the value") = x;
    }

    /// Writes the low `n` bytes of `x`, where `n` is 1, 2, 4 or 8.
    #[inline(always)]
    pub fn put(&mut self, s: Slot, x: u64, n: u32) {
        match n {
            1 => self.set(s, [x as u8]),
            2 => self.set(s, (x as u16).to_le_bytes()),
            4 => self.set(s, (x as u32).to_le_bytes()),
            _ => self.set(s, x.to_le_bytes()),
        }
    }

    fn word_at(&mut self, s: Slot) -> u32 {
        u32_at(self.mem(s), 0)
    }

    pub fn test_and_set(&mut self, s: Slot, i: u32) -> bool {
        let b = &mut self.mem(s)[(i / 8) as usize];
        let m = 1 << (i % 8);
        let was = *b & m != 0;
        *b |= m;
        was
    }

    /// Notes that the member whose value is at `at` gives field `i`. A record keeps the first member
    /// that repeats a field, and fails when it closes.
    #[inline(always)]
    pub fn mark(&mut self, i: u32, at: u32) {
        if self.test_and_set(Slot::top(self.fr.base), i) && self.fr.dup == 0 {
            self.fr.dup = at;
        }
    }

    /// Notes the member of a tagged variant's object that is its tag.
    pub fn mark_tag(&mut self, at: u32) {
        let fields = if self.fr.ty == Ty::NONE { 0 } else { self.node(self.fr.ty).fields() };
        self.mark(fields, at);
    }

    /// The type and the slot of field `i` of the open record, whose member has its value at `at`. A
    /// member that repeats a field is decoded over the first.
    #[inline(always)]
    pub fn member(&mut self, i: u32, at: u32) -> (Ty, Slot) {
        self.mark(i, at);
        self.fr.next = i + 1;
        let field = self.schemas.field(self.fr.ty, i);
        (field.ty, self.fr.slot().plus(field.offset))
    }

    pub fn unbox(&mut self, mut t: Ty, mut slot: Slot, at: u32) -> Result<(Ty, Slot), Error> {
        for _ in 0..=MAX_DEPTH {
            if self.node(t).kind() != Kind::Box {
                return Ok((t, slot));
            }
            let e = self.schemas.elem(t);
            let en = self.node(e);
            let cell = self.alloc(en.size(), en.align(), at)?;
            self.set(slot, cell.to_le_bytes());
            (t, slot) = (e, Slot::arena(cell));
        }
        unreachable!("a type without a value")
    }

    /// Follows the options, boxes and untagged variants from `t` to the type that reads the item at
    /// `at`, and its slot. None if the item is a null that one of them takes. `class` gives the case
    /// of an untagged variant that the item is of.
    #[inline(always)]
    pub fn follow(
        &mut self,
        mut t: Ty,
        mut slot: Slot,
        null: bool,
        at: u32,
        class: impl Fn(Ty) -> Option<u32>,
    ) -> Result<Option<(Ty, Slot)>, Error> {
        let schemas = self.schemas;
        let count = |t: Ty| schemas.0[t.place as usize].count();
        let (mut place, mut left) = (t.place, count(t));
        loop {
            if t.place != place {
                (place, left) = (t.place, count(t));
            }
            if left == 0 {
                return Err(Error::new(Code::WrongType, at));
            }
            left -= 1;
            let n = self.node(t);
            if self.level + n.height() > MAX_DEPTH {
                return Err(Error::new(Code::DepthLimit, at));
            }
            match n.kind() {
                Kind::Box => (t, slot) = self.unbox(t, slot, at)?,
                Kind::Option if null => return Ok(None),
                Kind::Option => {
                    self.set(slot, [1]);
                    (t, slot) = (schemas.elem(t), slot.plus(n.payload_offset()));
                }
                Kind::Variant if n.untagged() => {
                    let i = class(t).ok_or(Error::new(Code::WrongType, at))?;
                    self.put(slot, i as u64, n.disc_size());
                    self.level += 1;
                    match schemas.case(t, i) {
                        Some(p) => (t, slot) = (p, slot.plus(n.payload_offset())),
                        None => return Ok(None),
                    }
                }
                _ => return Ok(Some((t, slot))),
            }
        }
    }

    /// Makes the bytes at the end of the values, from `start` on, the list of `u8` that `n` is, at
    /// `slot`.
    pub fn bytes(&mut self, n: LayoutNode<'m>, slot: Slot, start: u32, at: u32) -> Result<(), Error> {
        let len = self.arena.len() - start;
        if n.len() == 0 {
            self.set(slot, region(start, len).to_le_bytes());
            return Ok(());
        }
        if len != n.len() {
            return Err(Error::new(Code::WrongLength, at));
        }
        let (vals, top) = self.arena.split_mut();
        let (vals, src) = vals.split_at_mut(start as usize);
        let dst = match slot.space {
            Space::Arena => &mut vals[slot.off as usize..],
            Space::Top => {
                let i = top.len() - slot.off as usize;
                &mut top[i..]
            }
        };
        dst[..len as usize].copy_from_slice(src);
        self.arena.truncate(start);
        Ok(())
    }

    /// Opens a container that starts at `at` of the input.
    pub fn open(&mut self, op: Op, ty: Ty, slot: Slot, aux: Ty, next: u32, at: u32) -> Result<(), Error> {
        if self.depth > 0 {
            self.arena.push_top_bytes(self.fr.spill()).ok_or(Error::new(Code::TooLarge, at))?;
        }
        self.fr = Frame {
            op,
            space: slot.space,
            level: self.level as u8 + 1,
            ty,
            off: slot.off,
            at,
            base: self.arena.top_len(),
            next,
            aux,
            ..Default::default()
        };
        self.depth += 1;
        Ok(())
    }

    /// Opens a record that starts at `at` of the input and names its fields.
    pub fn open_record(&mut self, ty: Ty, slot: Slot, at: u32) -> Result<(), Error> {
        self.open(Op::Record, ty, slot, Ty::NONE, 0, at)?;
        self.fr.base = self.push(self.node(ty).fields().div_ceil(8), at)?;
        Ok(())
    }

    /// Finds the case of the tagged variant `t` that the text `k` at `at` names. It keeps the text for
    /// the field of a fallback case, if it is the `last` time that it is read.
    pub fn tag<I: Input>(&mut self, src: &mut Reader<I>, t: Ty, k: Text, last: bool, at: u32) -> Result<Tag, Error> {
        let n = self.node(t);
        let named = n.find(src.bytes(self.arena, k));
        let case = named.or(n.fallback()).ok_or(Error::new(Code::UnknownCase, at))?;
        let fallback = named.is_none();
        let text = match fallback && last {
            true => src.keep(self.arena, k, at)?,
            false => {
                src.drop(self.arena, k);
                0
            }
        };
        Ok(Tag { case, fallback, text })
    }

    /// Opens the record of the case that `tag` gives of the tagged variant `t`. Its object starts at
    /// `at` of the input, and the next member to decode is the one after the tag if that is `first`,
    /// else the first.
    pub fn open_tagged(&mut self, t: Ty, slot: Slot, tag: Tag, first: bool, at: u32) -> Result<(), Error> {
        let n = self.node(t);
        self.put(slot, tag.case as u64, n.disc_size());
        let (r, rs, fields) = match self.schemas.case(t, tag.case) {
            Some(p) => {
                let (r, rs) = self.unbox(p, slot.plus(n.payload_offset()), at)?;
                (r, rs, self.node(r).fields())
            }
            None => (Ty::NONE, slot, 0),
        };
        if r != Ty::NONE && self.level + 1 + self.node(r).height() > MAX_DEPTH {
            return Err(Error::new(Code::DepthLimit, at));
        }
        self.level += 1;
        self.open(if tag.fallback { Op::Record } else { Op::Tagged }, r, rs, t, 0, at)?;
        self.fr.base = self.push(self.fr.bitset_len(fields), at)?;
        if !first {
            return Ok(());
        }
        self.fr.count = 1;
        if !tag.fallback {
            self.mark_tag(at);
            return Ok(());
        }
        let i = self.node(r).find(n.tag().expect("a tagged variant")).expect("the field of the tag");
        let (ty, s) = self.member(i, at);
        let (_, s) = self.unbox(ty, s, at)?;
        self.set(s, tag.text.to_le_bytes());
        Ok(())
    }

    /// Writes the case that `tag` gives of the tagged variant `t`, where the tag at `at` of the input is
    /// all that the input has.
    pub fn shorthand(&mut self, t: Ty, slot: Slot, tag: Tag, at: u32) -> Result<(), Error> {
        let n = self.node(t);
        self.put(slot, tag.case as u64, n.disc_size());
        let Some(p) = self.schemas.case(t, tag.case) else {
            return Ok(());
        };
        let (r, rs) = self.unbox(p, slot.plus(n.payload_offset()), at)?;
        let rn = self.node(r);
        if self.level + 1 + rn.height() > MAX_DEPTH {
            return Err(Error::new(Code::DepthLimit, at));
        }
        let rest = rn.rest();
        for f in 0..rn.fields() {
            let field = self.schemas.field(r, f);
            let u = self.schemas.unboxed(field.ty);
            let x = match rn.name(f) {
                _ if rest == Some(f) => self.node(self.schemas.elem(u)).align() as u64,
                name if tag.fallback && Some(name) == n.tag() => tag.text,
                _ if self.node(u).kind() == Kind::Option => 0,
                _ => return Err(Error::new(Code::MissingField, at)),
            };
            let (_, s) = self.unbox(field.ty, rs.plus(field.offset), at)?;
            if x != 0 {
                self.set(s, x.to_le_bytes());
            }
        }
        Ok(())
    }

    /// Makes room for the last of the `count` items of the open list, which starts at `at` of the
    /// input, or for the last entry of the open map, whose value does.
    #[inline(always)]
    pub fn stage(&mut self, at: u32) -> Result<Slot, Error> {
        let size = self.fr.next;
        if self.fr.count as u64 * size as u64 > MAX_BYTES {
            return Err(Error::new(Code::TooLarge, at));
        }
        match self.fr.op {
            Op::List => self.push(size, at).map(Slot::top),
            _ => self.push_entry(size, at),
        }
    }

    /// Makes room for an entry of `size` bytes. The position of its value follows it, for errors.
    fn push_entry(&mut self, size: u32, at: u32) -> Result<Slot, Error> {
        let s = Slot::top(self.push(size + 4, at)?);
        self.set(s.plus(size), at.to_le_bytes());
        Ok(s)
    }

    /// The type of an entry of the rest field of the open record. A member at `at` that has no field
    /// goes there.
    pub fn rest(&self, at: u32) -> Result<Ty, Error> {
        let r = self.fr.ty;
        let i = if r == Ty::NONE { None } else { self.node(r).rest() };
        let i = i.ok_or(Error::new(Code::UnknownKey, at))?;
        Ok(self.schemas.elem(self.schemas.unboxed(self.schemas.field(r, i).ty)))
    }

    /// Makes room for an entry of the rest field, of the type `e`.
    pub fn stage_rest(&mut self, e: Ty, at: u32) -> Result<Slot, Error> {
        self.level = self.fr.level as u32 + 1;
        // The record counts all its members, so what they staged tells how many are entries.
        let size = self.node(e).size();
        let n = (self.arena.top_len() - self.fr.base) / (size + 4) + 1;
        if n as u64 * size as u64 > MAX_BYTES {
            return Err(Error::new(Code::TooLarge, at));
        }
        self.push_entry(size, at)
    }

    /// The kind of the key of the entries of the type `e`.
    pub fn key_kind(&self, e: Ty) -> Kind {
        let r = self.schemas.unboxed(e);
        self.node(self.schemas.unboxed(self.schemas.field(r, 0).ty)).kind()
    }

    /// Writes the key of an entry of the type `e`, and returns the type and the slot of its value.
    pub fn entry(&mut self, e: Ty, slot: Slot, key: u64, at: u32) -> Result<(Ty, Slot), Error> {
        let (r, rs) = self.unbox(e, slot, at)?;
        self.level += (self.node(r).kind() == Kind::Record) as u32;
        let kf = self.schemas.field(r, 0);
        let (kt, ks) = self.unbox(kf.ty, rs.plus(kf.offset), at)?;
        self.put(ks, key, self.node(kt).size());
        let vf = self.schemas.field(r, 1);
        Ok((vf.ty, rs.plus(vf.offset)))
    }

    /// Ends the open container, and returns to the one that it is in. `base` is the length of the top
    /// when it opened.
    pub fn close(&mut self, base: u32) {
        assert!(self.depth > 0 && self.depth <= MAX_DEPTH);
        self.arena.truncate_top(base);
        self.depth -= 1;
        if self.depth == 0 {
            return;
        }
        self.fr = Frame::reload(self.arena.top().first_chunk().expect("the frame's bytes"));
        self.arena.truncate_top(base - FRAME_SIZE);
    }

    /// The items of a list or the entries of a map that were staged since it opened.
    fn staged(&self) -> Staged {
        let fr = &self.fr;
        let align = self.node(fr.aux).align();
        let stride = fr.next + 4 * (fr.op != Op::List) as u32;
        debug_assert_eq!(self.arena.top_len(), fr.base + fr.count * stride);
        Staged { base: fr.base, n: fr.count, size: fr.next, stride, align }
    }

    /// Moves what was staged to the values, and returns the list or map of it. The input has it at `at`.
    pub fn unstage(&mut self, s: Staged, perm: Option<u32>, at: u32) -> Result<u64, Error> {
        let p = self.arena.unstage(s, perm).ok_or(Error::new(Code::TooLarge, at))?;
        Ok(p as u64 | (s.n as u64) << 32)
    }

    pub fn close_list(&mut self) -> Result<(), Error> {
        let list = self.unstage(self.staged(), None, self.fr.at)?;
        self.set(self.fr.slot(), list.to_le_bytes());
        self.close(self.fr.base);
        Ok(())
    }

    pub fn close_map(&mut self) -> Result<(), Error> {
        let s = self.staged();
        let perm = self.arrange(s, self.fr.aux, self.fr.op == Op::Entries)?;
        let map = self.unstage(s, perm, self.fr.at)?;
        self.set(self.fr.slot(), map.to_le_bytes());
        self.close(self.fr.base);
        Ok(())
    }

    /// Checks that no key of the entries repeats. If the keys do not ascend, it returns the order
    /// that sorts them, unless the entries `keep` theirs.
    fn arrange(&mut self, s: Staged, e: Ty, keep: bool) -> Result<Option<u32>, Error> {
        let path = self.schemas.key(e);
        if self.arena.staged_keys(s, path, 0).0.ascend(s.n) {
            return Ok(None);
        }
        let top = self.arena.top_len();
        let perm = self.push(4 * s.n, self.fr.at)?;
        let (keys, words) = self.arena.staged_keys(s, path, s.n);
        keys.sort(words);
        if let Some(i) = keys.repeat(words) {
            let at = self.word_at(Slot::top(s.base + (i + 1) * s.stride).plus(s.size));
            return Err(Error::new(Code::DuplicateKey, at));
        }
        if keep {
            self.arena.truncate_top(top);
            return Ok(None);
        }
        Ok(Some(perm))
    }

    pub fn close_record(&mut self) -> Result<(), Error> {
        let fr = self.fr;
        let bits = Slot::top(fr.base);
        let (n, rest) = match fr.ty {
            Ty::NONE => (0, None),
            t => (self.node(t).fields(), self.node(t).rest()),
        };
        match rest {
            Some(r) => self.finish_rest(r)?,
            None if fr.dup != 0 => return Err(Error::new(Code::DuplicateKey, fr.dup)),
            None => {}
        }
        debug_assert!(fr.op != Op::Tagged || self.mem(bits)[(n / 8) as usize] >> (n % 8) & 1 == 1);
        let mut i = 0;
        while i < n {
            let b = self.mem(bits)[(i / 8) as usize];
            if i % 8 == 0 && b == 0xff {
                i += 8;
                continue;
            }
            if b >> (i % 8) & 1 == 0 {
                self.absent(i)?;
            }
            i += 1;
        }
        self.close(fr.base - fr.bitset_len(n));
        Ok(())
    }

    /// Makes field `i` of the open record none.
    #[inline(always)]
    pub fn absent(&mut self, i: u32) -> Result<(), Error> {
        let field = self.schemas.field(self.fr.ty, i);
        match self.node(field.ty).kind() {
            Kind::Option => Ok(()),
            _ => self.absent_box(field.ty, self.fr.slot().plus(field.offset)),
        }
    }

    /// Makes the value of the type `t` none, which may be a box of an option.
    fn absent_box(&mut self, t: Ty, slot: Slot) -> Result<(), Error> {
        if self.node(self.schemas.unboxed(t)).kind() != Kind::Option {
            return Err(Error::new(Code::MissingField, self.fr.at));
        }
        self.unbox(t, slot, self.fr.at).map(|_| ())
    }

    fn finish_rest(&mut self, i: u32) -> Result<(), Error> {
        let fr = self.fr;
        self.test_and_set(Slot::top(fr.base), i);
        let field = self.schemas.field(fr.ty, i);
        let u = self.schemas.unboxed(field.ty);
        let e = self.schemas.elem(u);
        let (size, align, top) = (self.node(e).size(), self.node(e).align(), self.arena.top_len());
        let stride = size + 4;
        debug_assert_eq!((top - fr.base) % stride, 0);
        let s = Staged { base: fr.base, n: (top - fr.base) / stride, size, stride, align };
        let perm = self.arrange(s, e, self.node(u).kind() == Kind::List).map_err(|x| match x.code {
            Code::DuplicateKey if fr.dup != 0 => Error::new(Code::DuplicateKey, x.offset.min(fr.dup)),
            _ => x,
        })?;
        if fr.dup != 0 {
            return Err(Error::new(Code::DuplicateKey, fr.dup));
        }
        let entries = self.unstage(s, perm, fr.at)?;
        let (_, slot) = self.unbox(field.ty, fr.slot().plus(field.offset), fr.at)?;
        self.set(slot, entries.to_le_bytes());
        self.arena.truncate_top(top);
        Ok(())
    }
}
