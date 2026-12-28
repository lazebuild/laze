use alloc::vec::Vec;
use core::alloc::AllocError;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::marker::PhantomData;
use core::sync::atomic::{AtomicU32, Ordering};

#[cfg(feature = "cbor")]
use crate::codec::SHORT;
use crate::formats::layout::NodeKind as Kind;
use crate::view::*;
use crate::linked::u32_at;
use crate::node::LayoutNode;
use crate::heap::{self, Heap, GLOBAL};
use crate::{Type, RESERVED};

/// Links the read view of a type to its write view. The read view with the lifetime `'static`
/// implements it, and names the type: `Ref<Book<'static>>`, `List<'static, Str<'static>>`.
pub trait Family: 'static {
    /// The read view.
    type View<'a>: FamilyElem<'a, Family = Self>;
    /// The write view.
    type Mut<'a>: ElemMut<'a>;

    /// Whether the type has no pointers, padding or unused bytes, so that a copy of its bytes is a
    /// copy of the value.
    const FLAT: bool = false;

    /// Copies `src` and what it points to into `dst`, whose bytes are zero. Fails `too_large` if
    /// the arena has no room.
    fn copy(src: Self::View<'_>, dst: Place<'_>) -> Result<(), Error>;
}

/// A write view. [`Elem`] is its counterpart for read views.
pub trait ElemMut<'a> {
    /// The write view at `p`.
    fn of(p: Place<'a>) -> Self;
}

/// The read view of `T`.
pub type ViewOf<'a, T> = <T as Family>::View<'a>;

/// The write view of `T`.
pub type MutOf<'a, T> = <T as Family>::Mut<'a>;

/// The next arena id. An arena takes one when it is made or cleared, and its handles hold it. The
/// ids wrap after 2^32 arenas, which only weakens the check.
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

fn next_id() -> u32 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

#[track_caller]
pub(crate) fn same_arena(handle: u32, arena: u32) {
    assert!(handle == arena, "laze: a handle of another arena, or of this one before it was cleared");
}

/// A handle to a value in an arena, which [`Arena::alloc`] returns. [`Arena::get`] reads the value
/// and [`Arena::at`] writes it. A box field is set to one.
pub struct Ref<T> {
    off: u32,
    arena: u32,
    of: PhantomData<fn() -> T>,
}

impl<T> Ref<T> {
    #[inline]
    pub(crate) const fn new(off: u32, arena: u32) -> Self {
        Ref { off, arena, of: PhantomData }
    }

    /// The offset of the value.
    #[inline]
    pub const fn off(self) -> u32 {
        self.off
    }

    #[inline]
    pub(crate) fn arena(self) -> u32 {
        self.arena
    }
}

impl<T> Clone for Ref<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Ref<T> {}

impl<T> PartialEq for Ref<T> {
    fn eq(&self, other: &Self) -> bool {
        (self.off, self.arena) == (other.off, other.arena)
    }
}

impl<T> Eq for Ref<T> {}

impl<T> Hash for Ref<T> {
    fn hash<H: Hasher>(&self, h: &mut H) {
        (self.off, self.arena).hash(h)
    }
}

impl<T> fmt::Debug for Ref<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Ref({})", self.off)
    }
}

/// A handle to a string in an arena, which [`Arena::alloc_str`] returns. A string field is set to
/// one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StrRef {
    ptr: u32,
    len: u32,
    arena: u32,
}

impl StrRef {
    /// The string's length in bytes.
    #[inline]
    pub fn len(self) -> u32 {
        self.len
    }

    /// Whether the string has no bytes.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.len == 0
    }
}

/// A handle to the elements of a list in an arena, which [`Arena::alloc_list`],
/// [`Arena::alloc_slice`] and [`Builder::finish`] return. A list field is set to one.
pub struct ListRef<T> {
    ptr: u32,
    len: u32,
    arena: u32,
    of: PhantomData<fn() -> T>,
}

impl<T> ListRef<T> {
    #[inline]
    pub(crate) const fn new(ptr: u32, len: u32, arena: u32) -> Self {
        ListRef { ptr, len, arena, of: PhantomData }
    }

    /// The number of elements.
    #[inline]
    pub fn len(self) -> u32 {
        self.len
    }

    /// Whether the list has no elements.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.len == 0
    }
}

impl<T: Family> ListRef<T> {
    /// Element `i`. Panics if there is none.
    #[inline]
    pub fn at(self, i: u32) -> Ref<T> {
        assert!(i < self.len, "list index out of range");
        Ref::new(self.ptr.strict_add(i.strict_mul(ViewOf::<T>::SIZE)), self.arena)
    }
}

impl<T> Clone for ListRef<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for ListRef<T> {}

impl<T> PartialEq for ListRef<T> {
    fn eq(&self, other: &Self) -> bool {
        (self.ptr, self.len, self.arena) == (other.ptr, other.len, other.arena)
    }
}

impl<T> Eq for ListRef<T> {}

impl<T> fmt::Debug for ListRef<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ListRef({}, {})", self.ptr, self.len)
    }
}

/// A type whose fields are set to a handle: a [`StrRef`] for a [`Str`], a [`ListRef`] for a
/// [`List`], a [`MapRef`] for a [`Map`] and a [`Ref`] for a [`Boxed`].
pub trait Pointer: Family {
    /// The handle.
    type Handle;
    #[doc(hidden)]
    fn view(v: ViewOf<'_, Self>) -> View<'_>;
    #[doc(hidden)]
    fn handle(v: View<'_>, arena: u32) -> Self::Handle;
}

/// The handle that a field of type `T` is set to.
pub type HandleOf<T> = <T as Pointer>::Handle;

impl Pointer for Str<'static> {
    type Handle = StrRef;
    fn view(v: ViewOf<'_, Self>) -> View<'_> {
        v.0
    }
    fn handle(v: View<'_>, arena: u32) -> StrRef {
        StrRef { ptr: v.u32(0), len: v.u32(4), arena }
    }
}

impl<T: Family> Pointer for List<'static, T> {
    type Handle = ListRef<T>;
    fn view(v: ViewOf<'_, Self>) -> View<'_> {
        v.0
    }
    fn handle(v: View<'_>, arena: u32) -> ListRef<T> {
        ListRef::new(v.u32(0), v.u32(4), arena)
    }
}

impl<K: Family, V: Family> Pointer for Map<'static, K, V> {
    type Handle = MapRef<K, V>;
    fn view(v: ViewOf<'_, Self>) -> View<'_> {
        v.0
    }
    fn handle(v: View<'_>, arena: u32) -> MapRef<K, V> {
        MapRef(ListRef::new(v.u32(0), v.u32(4), arena))
    }
}

impl<T: Family> Pointer for Boxed<'static, T> {
    type Handle = Ref<T>;
    fn view(v: ViewOf<'_, Self>) -> View<'_> {
        v.0
    }
    fn handle(v: View<'_>, arena: u32) -> Ref<T> {
        Ref::new(v.u32(0), arena)
    }
}

/// A handle to the entries of a map in an arena, which [`MapBuilder::finish`] returns. A map field
/// is set to one.
pub struct MapRef<K, V>(ListRef<Pair<'static, K, V>>);

impl<K, V> MapRef<K, V> {
    /// The number of entries.
    #[inline]
    pub fn len(self) -> u32 {
        self.0.len
    }

    /// Whether the map has no entries.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.0.len == 0
    }
}

impl<K, V> Clone for MapRef<K, V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K, V> Copy for MapRef<K, V> {}

impl<K, V> PartialEq for MapRef<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<K, V> Eq for MapRef<K, V> {}

impl<K, V> fmt::Debug for MapRef<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MapRef({}, {})", self.0.ptr, self.0.len)
    }
}

/// A growable buffer of values, which refer to each other by their offsets in it.
///
/// The first [`RESERVED`] bytes never hold a value, so an offset of 0 means none. The arena grows
/// on its [`Heap`]. It holds at most `u32::MAX` bytes, or the limit that [`Arena::with_max`] sets.
///
/// Only an allocation can fail. It fails `too_large` if the arena would pass its limit or if the
/// heap refuses, and leaves the arena as it was.
///
/// Fields may share what they point to, and a write through one is then seen through the other.
/// Validation fails `overlap` on such a value. Copy it with [`Arena::copy`] or [`Type::copy`] to
/// make it valid.
///
/// A handle belongs to the arena that made it. A setter, [`Arena::get`] and [`Arena::at`] panic on a
/// handle of another arena, or on one from before [`Arena::clear`].
///
/// ```
/// use laze::view::{Arena, List, Str};
///
/// let mut a = Arena::new();
/// let tags = a.alloc::<List<Str>>()?;
/// let list = a.alloc_strs(&["fiction", "classic"])?;
/// a.at(tags).set(list);
/// let names: Vec<&str> = a.get(tags).iter().map(|s| s.as_str()).collect();
/// assert_eq!(names, ["fiction", "classic"]);
/// # Ok::<(), laze::view::Error>(())
/// ```
pub struct Arena {
    buf: Vec<u8, Heap>,
    lo: u32,
    hi: u32,
    max: u32,
    id: u32,
    /// The length of the values that a call in progress protects, or 0.
    held: u32,
    /// The four arenas of the calls that a render makes, or none before the first render.
    #[cfg(feature = "runtime")]
    calls: Vec<Arena, Heap>,
}

impl Default for Arena {
    fn default() -> Self {
        Arena::new()
    }
}

impl Clone for Arena {
    /// Copies the values to the same heap. The handles of this arena are not handles of the copy.
    fn clone(&self) -> Self {
        let mut buf = Vec::with_capacity_in(self.lo as usize, self.heap());
        buf.extend_from_slice(self.as_bytes());
        Arena { max: self.max, ..Arena::from_vec(buf) }
    }
}

impl From<&[u8]> for Arena {
    /// Copies the values in `bytes` to an arena on [`GLOBAL`]. Panics as [`Arena::from_vec`] does.
    fn from(bytes: &[u8]) -> Self {
        let mut buf = Vec::with_capacity_in(bytes.len(), GLOBAL);
        buf.extend_from_slice(bytes);
        Arena::from_vec(buf)
    }
}

impl fmt::Debug for Arena {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Arena").field("len", &self.lo).field("top", &self.top_len()).finish()
    }
}

impl Arena {
    /// An empty arena on [`GLOBAL`].
    pub fn new() -> Self {
        Arena::new_in(GLOBAL).expect("memory for an arena")
    }

    /// An empty arena on `heap`. Fails if `heap` refuses its first bytes.
    ///
    /// ```
    /// use std::alloc::System;
    ///
    /// use laze::view::Arena;
    /// use laze::Heap;
    ///
    /// const HEAP: Heap = &System;
    /// let mut arena = Arena::new_in(HEAP)?;
    /// arena.alloc_str("Dune")?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn new_in(heap: Heap) -> Result<Self, AllocError> {
        let mut buf = heap::list(RESERVED as usize, heap)?;
        buf.resize(RESERVED as usize, 0);
        Ok(Arena::from_vec(buf))
    }

    /// The free part of the arena, for a validator to work in.
    #[inline]
    pub(crate) fn claims(&mut self) -> Claims<&mut Arena> {
        let room = self.free_len();
        Claims { mem: self, at: 0, room }
    }

    /// An empty arena on [`GLOBAL`] that holds at most `max` bytes.
    pub fn with_max(max: u32) -> Self {
        Arena { max, ..Arena::new() }
    }

    /// An arena of the values in `buf`, on the heap of `buf`. To copy the values of a slice, use
    /// `Arena::from`.
    ///
    /// # Panics
    ///
    /// If `buf` is shorter than [`RESERVED`] or longer than `u32::MAX`.
    pub fn from_vec(buf: Vec<u8, Heap>) -> Self {
        assert!(buf.len() >= RESERVED as usize && buf.len() <= u32::MAX as usize, "bad arena length");
        let n = buf.len() as u32;
        #[cfg(feature = "runtime")]
        let heap = *buf.allocator();
        Arena {
            buf,
            lo: n,
            hi: n,
            max: u32::MAX,
            id: next_id(),
            held: 0,
            #[cfg(feature = "runtime")]
            calls: Vec::new_in(heap),
        }
    }

    /// The heap that the arena grows on.
    #[inline]
    pub fn heap(&self) -> Heap {
        *self.buf.allocator()
    }

    /// The bytes of the values, from offset 0.
    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.lo as usize]
    }

    /// The bytes of the values, from offset 0, to write to.
    #[inline]
    pub fn as_bytes_mut(&mut self) -> &mut [u8] {
        &mut self.buf[..self.lo as usize]
    }

    /// The bytes of the values, from offset 0, as a `Vec`.
    pub fn into_vec(mut self) -> Vec<u8, Heap> {
        self.buf.truncate(self.lo as usize);
        self.buf
    }

    /// The length of [`Arena::as_bytes`], which includes the [`RESERVED`] bytes.
    #[inline]
    pub fn len(&self) -> u32 {
        self.lo
    }

    /// Whether the arena holds no value.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.lo == RESERVED
    }

    /// Drops every value and keeps the allocation. The handles from before then panic if they are
    /// used. Panics if the arena is the [`Call::out`](crate::link::Call::out) of a call in progress.
    pub fn clear(&mut self) {
        assert!(self.held == 0, "laze: an arena cleared during a call that adds to it");
        self.buf[..RESERVED as usize].fill(0);
        self.lo = RESERVED;
        self.hi = self.buf.len() as u32;
        self.id = next_id();
    }

    /// The most bytes that the arena may hold.
    #[inline]
    pub fn max(&self) -> u32 {
        self.max
    }

    /// Sets [`Arena::max`] to `max`, or to [`Arena::len`] if that is more.
    pub fn set_max(&mut self, max: u32) {
        debug_assert!(self.top_len() == 0, "no top region");
        self.max = max.max(self.lo);
        self.buf.truncate(self.max as usize);
        self.hi = self.buf.len() as u32;
    }

    /// The bytes that the arena may still take.
    #[inline]
    pub(crate) fn room(&self) -> u32 {
        self.max.saturating_sub(self.lo + self.top_len())
    }

    /// Drops the bytes from `len` on. Panics if `len` is below [`RESERVED`], or if the arena is the
    /// [`Call::out`](crate::link::Call::out) of a call in progress and `len` is below its length at
    /// the start of the call.
    pub fn truncate(&mut self, len: u32) {
        assert!(len >= RESERVED, "bad arena length");
        assert!(len >= self.held, "laze: an arena truncated below its length before the call that adds to it");
        self.lo = self.lo.min(len);
    }

    /// Protects the values below `len` from [`Arena::clear`] and [`Arena::truncate`], or none if it
    /// is 0. Returns the length that it replaces.
    pub(crate) fn hold(&mut self, len: u32) -> u32 {
        core::mem::replace(&mut self.held, len)
    }

    #[inline]
    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    /// A handle to the `len` bytes at `ptr`, which are UTF-8.
    #[cfg(feature = "runtime")]
    pub(crate) fn str_at(&self, ptr: u32, len: u32) -> StrRef {
        debug_assert!(core::str::from_utf8(&self.buf[ptr as usize..][..len as usize]).is_ok());
        StrRef { ptr, len, arena: self.id }
    }

    pub(crate) fn too_large(&self) -> Error {
        Error { code: Code::TooLarge, offset: self.lo }
    }

    /// Allocates a zero `T`.
    pub fn alloc<T: Family>(&mut self) -> Result<Ref<T>, Error> {
        let off = self.alloc_raw(ViewOf::<T>::SIZE, ViewOf::<T>::ALIGN)?;
        Ok(Ref::new(off, self.id))
    }

    /// Allocates a copy of `s`.
    pub fn alloc_str(&mut self, s: &str) -> Result<StrRef, Error> {
        let len = u32::try_from(s.len()).map_err(|_| self.too_large())?;
        let ptr = self.alloc_region(s.as_bytes(), 1)?;
        Ok(StrRef { ptr, len, arena: self.id })
    }

    /// Allocates `n` zero elements of `T`.
    pub fn alloc_list<T: Family>(&mut self, n: u32) -> Result<ListRef<T>, Error> {
        let ptr = self.alloc_elems(n, ViewOf::<T>::SIZE, ViewOf::<T>::ALIGN)?;
        Ok(ListRef::new(ptr, n, self.id))
    }

    /// Allocates `n` zero elements of `size` bytes. The pointer is `align` if `n` is 0.
    pub(crate) fn alloc_elems(&mut self, n: u32, size: u32, align: u32) -> Result<u32, Error> {
        match n {
            0 => Ok(align),
            _ => self.alloc_raw(n.checked_mul(size).ok_or(self.too_large())?, align),
        }
    }

    /// Allocates a copy of the scalars `xs`, such as the bytes of a `list<u8>`.
    pub fn alloc_slice<T: Scalar>(&mut self, xs: &[T]) -> Result<ListRef<T>, Error> {
        let n = u32::try_from(xs.len()).map_err(|_| self.too_large())?;
        let l = self.alloc_list::<T>(n)?;
        T::store_all(xs, &mut self.buf[l.ptr as usize..][..(n * <T as Elem>::SIZE) as usize]);
        Ok(l)
    }

    /// Allocates a list of copies of the strings `xs`.
    pub fn alloc_strs<S: AsRef<str>>(&mut self, xs: &[S]) -> Result<ListRef<Str<'static>>, Error> {
        let len = self.lo;
        let n = u32::try_from(xs.len()).map_err(|_| self.too_large())?;
        let l = self.alloc_list::<Str>(n)?;
        for (i, x) in xs.iter().enumerate() {
            let s = self.alloc_str(x.as_ref()).inspect_err(|_| self.lo = len)?;
            self.at(l.at(i as u32)).set(s);
        }
        Ok(l)
    }

    /// Allocates a copy of a value and of what it points to. The value may be in another arena.
    pub fn copy<'v, V: FamilyElem<'v>>(&mut self, src: V) -> Result<Ref<V::Family>, Error> {
        let len = self.lo;
        let r = self.alloc::<V::Family>()?;
        V::Family::copy(src, Place { arena: self, off: r.off }).inspect_err(|_| self.lo = len)?;
        Ok(r)
    }

    /// Starts a [`Builder`] of a list of `T`.
    pub fn build<T: Family>(&mut self) -> Builder<'_, T> {
        let base = self.top_len();
        Builder { arena: self, base, n: 0, elem: PhantomData }
    }

    /// Starts a [`MapBuilder`] of a map from `K` to `V`.
    pub fn build_map<K: MapKey, V: Family>(&mut self) -> MapBuilder<'_, K, V> {
        MapBuilder(self.build())
    }

    /// The read view of the value at `r`.
    #[inline]
    #[track_caller]
    pub fn get<T: Family>(&self, r: Ref<T>) -> ViewOf<'_, T> {
        same_arena(r.arena, self.id);
        Elem::of(View { mem: self.as_bytes(), off: r.off })
    }

    /// The write view of the value at `r`.
    #[inline]
    #[track_caller]
    pub fn at<T: Family>(&mut self, r: Ref<T>) -> MutOf<'_, T> {
        same_arena(r.arena, self.id);
        ElemMut::of(Place { arena: self, off: r.off })
    }

    /// A handle to the `T` at offset `off`, such as an offset that
    /// [`json::decode`](crate::json::decode) returned.
    #[inline]
    pub fn ref_at<T>(&self, off: u32) -> Ref<T> {
        Ref::new(off, self.id)
    }

    /// A handle to the `n` elements at offset `off`, such as bytes that [`Arena::push_raw`] copied
    /// there.
    #[inline]
    pub fn list_at<T>(&self, off: u32, n: u32) -> ListRef<T> {
        ListRef::new(off, n, self.id)
    }

    /// A handle to what `v` points to, where `v` is a read view of a string, list, map or box of
    /// this arena. Set another field to the handle to share the memory, or write the elements of a
    /// list through it.
    #[track_caller]
    pub fn handle<'v, V: FamilyElem<'v, Family: Pointer>>(&self, v: V) -> HandleOf<V::Family> {
        let v = V::Family::view(v);
        assert!(core::ptr::eq(v.mem.as_ptr(), self.buf.as_ptr()), "laze: a view of another arena");
        V::Family::handle(v, self.id)
    }

    /// Validates the `T` at `off` as [`Type::validate`](crate::Type::validate) does.
    pub fn validate<T: Family + Typed>(&self, off: u32, work: &mut Arena) -> Result<Ref<T>, ValidateError> {
        T::TYPE.validate(work, View { mem: self.as_bytes(), off })?;
        Ok(self.ref_at(off))
    }

    /// Allocates `size` zero bytes aligned to `align`, a power of two, and returns their offset.
    pub fn alloc_raw(&mut self, size: u32, align: u32) -> Result<u32, Error> {
        let start = self.reserve(size as u64, align).ok_or(self.too_large())?;
        let end = start + size;
        self.buf[self.lo as usize..end as usize].fill(0);
        self.lo = end;
        Ok(start)
    }

    /// Allocates a copy of `bytes` aligned to `align`, a power of two, and returns their offset.
    pub fn push_raw(&mut self, bytes: &[u8], align: u32) -> Result<u32, Error> {
        let start = self.reserve(bytes.len() as u64, align).ok_or(self.too_large())?;
        self.buf[self.lo as usize..start as usize].fill(0);
        self.buf[start as usize..][..bytes.len()].copy_from_slice(bytes);
        self.lo = start + bytes.len() as u32;
        Ok(start)
    }

    /// Allocates a copy of the first `n` bytes of `b`. None if the arena has no room.
    #[inline(always)]
    #[cfg(feature = "cbor")]
    pub(crate) fn push_first(&mut self, b: &[u8], n: u32) -> Option<u32> {
        let start = self.lo;
        if n as usize <= SHORT
            && let Some(from) = b.first_chunk::<SHORT>()
            && let Some(to) = self.free_mut().first_chunk_mut()
        {
            *to = *from;
            self.lo += n;
            return Some(start);
        }
        self.push_raw(&b[..n as usize], 1).ok()
    }

    /// Allocates a copy of `bytes`. The pointer is `align` if there are none.
    fn alloc_region(&mut self, bytes: &[u8], align: u32) -> Result<u32, Error> {
        if bytes.is_empty() {
            return Ok(align);
        }
        self.push_raw(bytes, align)
    }

    #[inline]
    fn reserve(&mut self, size: u64, align: u32) -> Option<u32> {
        debug_assert!(align.is_power_of_two());
        if size > MAX_BYTES {
            return None;
        }
        let start = (self.lo as u64 + align as u64 - 1) & !(align as u64 - 1);
        if start + size > self.hi as u64 && !self.grow(start + size - self.lo as u64) {
            return None;
        }
        Some(start as u32)
    }

    #[cold]
    fn grow(&mut self, n: u64) -> bool {
        if n > self.room().into() {
            return false;
        }
        let (len, top) = (self.buf.len() as u64, self.top_len() as u64);
        let need = self.lo as u64 + top + n;
        debug_assert!(need > len);
        // A Vec holds at most isize::MAX bytes. On a 32-bit target that can be less than `max`.
        let new = need.max((2 * len).min(self.max as u64).min(isize::MAX as u64));
        if self.buf.try_reserve_exact((new - len) as usize).is_err() {
            return false;
        }
        self.buf.resize(new as usize, 0);
        self.buf.copy_within(self.hi as usize..len as usize, (new - top) as usize);
        self.hi = (new - top) as u32;
        true
    }

    #[inline]
    pub(crate) fn free_mut(&mut self) -> &mut [u8] {
        &mut self.buf[self.lo as usize..self.hi as usize]
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn take_calls(&mut self) -> Result<Vec<Arena, Heap>, AllocError> {
        let heap = self.heap();
        let mut calls = core::mem::replace(&mut self.calls, Vec::new_in(heap));
        if calls.is_empty() {
            calls = heap::list(4, heap)?;
            for _ in 0..4 {
                calls.push(Arena::new_in(heap)?);
            }
        }
        calls.iter_mut().for_each(Arena::clear);
        Ok(calls)
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn put_calls(&mut self, calls: Vec<Arena, Heap>) {
        let (mut held, mut next) = (0, &calls);
        while let Some(first) = next.first() {
            held += next.iter().map(|a| a.buf.capacity() as u64).sum::<u64>();
            next = &first.calls;
        }
        if held <= self.max as u64 {
            self.calls = calls;
        }
    }

    #[inline]
    #[cfg(feature = "runtime")]
    pub(crate) fn capacity(&self) -> usize {
        self.buf.capacity()
    }

    #[cold]
    #[cfg(feature = "runtime")]
    pub(crate) fn shrink(&mut self, end: usize) {
        let (hi, len) = (self.hi as usize, self.buf.len());
        debug_assert!(self.lo as usize <= end && end <= hi, "an end in the free space");
        self.buf.copy_within(hi..len, end);
        self.buf.truncate(end + len - hi);
        self.buf.shrink_to_fit();
        self.hi = end as u32;
    }

    #[inline]
    pub(crate) fn free_len(&self) -> usize {
        (self.hi - self.lo) as usize
    }

    #[inline]
    pub(crate) fn grow_free(&mut self, n: usize) -> bool {
        n <= self.free_len() || self.grow(n as u64)
    }

    /// Lends the free space to a codec, which then indexes the buffer directly.
    #[cfg(feature = "json")]
    pub(crate) fn lease(&mut self) -> Lease<'_> {
        let buf = self.take();
        Lease { lo: self.lo as usize, hi: self.hi as usize, buf, arena: self }
    }

    #[inline]
    #[cfg(feature = "runtime")]
    pub(crate) fn hi(&self) -> usize {
        self.hi as usize
    }

    #[inline]
    #[cfg(feature = "runtime")]
    pub(crate) fn buffer(&self) -> &[u8] {
        &self.buf
    }

    #[inline]
    #[cfg(feature = "runtime")]
    pub(crate) fn buffer_mut(&mut self) -> &mut [u8] {
        &mut self.buf
    }

    #[inline]
    #[cfg(feature = "json")]
    pub(crate) fn take(&mut self) -> Vec<u8, Heap> {
        let none = Vec::new_in(self.heap());
        core::mem::replace(&mut self.buf, none)
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn give_back(&mut self, buf: Vec<u8, Heap>, hi: usize) {
        debug_assert!(self.lo as usize <= hi && hi <= buf.len(), "free space between the values and the top region");
        (self.buf, self.hi) = (buf, hi as u32);
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn rebuilt(&self, kept: &[&[u8]], free: usize, top: &[u8]) -> Option<Arena> {
        let hi = kept.iter().map(|k| k.len()).sum::<usize>().max(self.lo as usize + free);
        let mut buf = heap::list(hi + top.len(), self.heap()).ok()?;
        kept.iter().for_each(|k| buf.extend_from_slice(k));
        buf.resize(hi, 0);
        buf.extend_from_slice(top);
        Some(Arena { buf, lo: self.lo, hi: hi as u32, max: self.max, id: self.id, held: self.held, calls: Vec::new_in(self.heap()) })
    }

    /// The bytes in the top region.
    #[inline]
    pub(crate) fn top_len(&self) -> u32 {
        self.buf.len() as u32 - self.hi
    }

    pub(crate) fn push_top(&mut self, n: u32) -> Option<u32> {
        if n > self.hi - self.lo && !self.grow(n as u64) {
            return None;
        }
        self.hi -= n;
        self.buf[self.hi as usize..][..n as usize].fill(0);
        Some(self.top_len())
    }

    /// Puts `bytes` on the top region, and returns its length. None if the arena has no room.
    #[inline(always)]
    #[cfg(feature = "json")]
    pub(crate) fn push_top_bytes<const N: usize>(&mut self, bytes: [u8; N]) -> Option<u32> {
        if N as u32 > self.hi - self.lo && !self.grow(N as u64) {
            return None;
        }
        self.hi -= N as u32;
        *self.buf[self.hi as usize..].first_chunk_mut().expect("the room") = bytes;
        Some(self.top_len())
    }

    /// Shortens the top region to `len` bytes. Panics if it holds fewer.
    pub(crate) fn truncate_top(&mut self, len: u32) {
        assert!(len <= self.top_len(), "bad top length");
        self.hi = self.buf.len() as u32 - len;
    }

    #[inline]
    #[cfg(feature = "json")]
    pub(crate) fn top(&self) -> &[u8] {
        &self.buf[self.hi as usize..]
    }

    #[inline]
    #[cfg(feature = "json")]
    pub(crate) fn top_mut(&mut self) -> &mut [u8] {
        &mut self.buf[self.hi as usize..]
    }

    #[inline]
    #[cfg(feature = "json")]
    pub(crate) fn split_mut(&mut self) -> (&mut [u8], &mut [u8]) {
        let (vals, top) = self.buf.split_at_mut(self.hi as usize);
        (&mut vals[..self.lo as usize], top)
    }

    /// The bytes of the staged element at `off`, which is the complement of its distance from the
    /// end of the buffer.
    #[cold]
    #[inline(never)]
    fn staged_mut(&mut self, off: u32, len: usize) -> &mut [u8] {
        let (n, d) = (self.buf.len(), !off as usize);
        assert!(d <= n - self.hi as usize, "laze: write out of bounds");
        &mut self.buf[n - d..][..len]
    }

    #[cold]
    #[inline(never)]
    fn staged_view(&self, off: u32) -> View<'_> {
        match (self.buf.len() as u32).checked_sub(!off) {
            Some(at) if at >= self.hi => View { mem: &self.buf, off: at },
            _ => View { mem: self.as_bytes(), off },
        }
    }

    pub(crate) fn unstage(&mut self, s: Staged, perm: Option<u32>) -> Option<u32> {
        if s.n == 0 {
            return Some(s.align);
        }
        let bytes = s.n as u64 * s.size as u64;
        let at = self.reserve(bytes, s.align)?;
        self.buf[self.lo as usize..at as usize].fill(0);
        self.lo = at + bytes as u32;
        let (vals, top) = self.buf.split_at_mut(self.hi as usize);
        let (first, words) = (top.len() - (s.base + s.stride) as usize, perm.map(|d| top.len() - d as usize));
        let vals = &mut vals[at as usize..self.lo as usize];
        let from = |j: usize| &top[first - words.map_or(j, |w| u32_at(top, w + 4 * j) as usize) * s.stride as usize..];
        // Strings and lists have 8 bytes, and a copy of a constant size is faster.
        if s.size == 8 {
            for (j, dst) in vals.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                *dst = *from(j).first_chunk().expect("a staged item");
            }
            return Some(at);
        }
        for (j, dst) in vals.chunks_exact_mut(s.size as usize).enumerate() {
            dst.copy_from_slice(&from(j)[..s.size as usize]);
        }
        Some(at)
    }

    pub(crate) fn staged_keys(&mut self, s: Staged, path: KeyPath, words: u32) -> (Keys<'_>, &mut [[u8; 4]]) {
        let (vals, top) = self.buf.split_at_mut(self.hi as usize);
        let (words, staged) = top.split_at_mut(4 * words as usize);
        let stride = (s.stride as usize).wrapping_neg();
        let first = (staged.len() - s.base as usize).wrapping_add(stride);
        (Keys { mem: &vals[..self.lo as usize], bytes: staged, first, stride, path }, words.as_chunks_mut().0)
    }

    /// Stages a zero element of `size` bytes, and returns its place. The builder started when the
    /// top region was `base` bytes long, and has staged `n` elements. Fails `too_large` if the
    /// arena has no room, or if the staged elements would pass [`MAX_BYTES`].
    ///
    /// # Panics
    ///
    /// If the top region does not end with what the builder staged, because a nested builder did
    /// not end.
    pub(crate) fn stage(&mut self, base: u32, n: u32, size: u32) -> Result<u32, Error> {
        self.check_staged(base, n, size);
        let fits = (n as u64 + 1) * size as u64 <= MAX_BYTES;
        let d = if fits { self.push_top(size) } else { None };
        d.map(|d| !d).ok_or(self.too_large())
    }

    /// Ends a builder that started at `base` and staged `n` elements of `size` bytes. Copies the
    /// elements into the values in the order that they were staged, shortens the top region to
    /// `base`, and returns their pointer and count.
    ///
    /// With a `key`, the elements are the entries of a map, and each starts with a key of that
    /// kind. They are sorted by key, and the last of equal keys is kept. Entries that are already
    /// in order are copied as they are. Others are sorted in O(n log n), with 4 more bytes of the
    /// top region for each.
    pub(crate) fn finish(&mut self, base: u32, n: u32, size: u32, align: u32, key: Option<KeyKind>) -> Result<(u32, u32), Error> {
        let s = Staged { base, n, size, stride: size, align };
        self.check_staged(base, n, size);
        let done = match key {
            None => self.unstage(s, None).map(|at| (at, n)),
            Some(k) => self.unstage_map(s, k),
        };
        self.truncate_top(base);
        done.ok_or(self.too_large())
    }

    fn unstage_map(&mut self, s: Staged, k: KeyKind) -> Option<(u32, u32)> {
        if self.staged_keys(s, k.into(), 0).0.ascend(s.n) {
            return Some((self.unstage(s, None)?, s.n));
        }
        let d = self.push_top(s.n.checked_mul(4)?)?;
        let (keys, words) = self.staged_keys(s, k.into(), s.n);
        keys.sort(words);
        let key = |w: [u8; 4]| keys.get(u32::from_le_bytes(w));
        let mut n = 0;
        for j in 0..words.len() {
            if words.get(j + 1).is_none_or(|&w| key(w).order(key(words[j])).is_ne()) {
                words[n] = words[j];
                n += 1;
            }
        }
        Some((self.unstage(Staged { n: n as u32, ..s }, Some(d))?, n as u32))
    }

    fn check_staged(&self, base: u32, n: u32, size: u32) {
        let staged = base as u64 + n as u64 * size as u64;
        assert!(self.top_len() as u64 == staged, "laze: builders out of order");
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Staged {
    pub base: u32,
    pub n: u32,
    pub size: u32,
    pub stride: u32,
    pub align: u32,
}

/// A position in an arena to write to.
pub struct Place<'a> {
    /// The arena written to.
    pub arena: &'a mut Arena,
    /// The offset in the arena. For a staged element it is the complement of the distance from the
    /// end of the buffer.
    pub off: u32,
}

impl<'a> Place<'a> {
    /// The position `n` bytes on.
    #[inline]
    pub fn at(&mut self, n: u32) -> Place<'_> {
        Place { arena: self.arena, off: self.off.strict_add(n) }
    }

    /// This position, to read from.
    #[inline]
    pub fn view(&self) -> View<'_> {
        if self.off < self.arena.lo {
            return View { mem: self.arena.as_bytes(), off: self.off };
        }
        self.arena.staged_view(self.off)
    }

    #[inline]
    fn slice(&mut self, n: u32, len: usize) -> &mut [u8] {
        let at = self.off.strict_add(n);
        if at as u64 + len as u64 <= self.arena.lo as u64 {
            return &mut self.arena.buf[at as usize..at as usize + len];
        }
        self.arena.staged_mut(at, len)
    }

    #[inline]
    fn put_le<const N: usize>(&mut self, n: u32, x: [u8; N]) {
        self.slice(n, N).copy_from_slice(&x);
    }

    /// Writes `x` at byte `n`.
    #[inline]
    pub fn put_u8(&mut self, n: u32, x: u8) {
        self.put_le(n, [x]);
    }

    /// Writes `x` at byte `n`, little-endian.
    #[inline]
    pub fn put_u16(&mut self, n: u32, x: u16) {
        self.put_le(n, x.to_le_bytes());
    }

    /// Writes `x` at byte `n`, little-endian.
    #[inline]
    pub fn put_u32(&mut self, n: u32, x: u32) {
        self.put_le(n, x.to_le_bytes());
    }

    /// Writes `x` at byte `n`, little-endian.
    #[inline]
    pub fn put_u64(&mut self, n: u32, x: u64) {
        self.put_le(n, x.to_le_bytes());
    }

    /// Writes the scalar `x` at byte `n`.
    #[inline]
    pub fn put<T: Scalar>(&mut self, n: u32, x: T) {
        x.store(&mut self.at(n));
    }

    /// Points the string at byte `n` at `s`.
    #[inline]
    #[track_caller]
    pub fn put_str(&mut self, n: u32, s: StrRef) {
        same_arena(s.arena, self.arena.id);
        self.put_pair(n, s.ptr, s.len);
    }

    /// Points the list at byte `n` at `l`.
    #[inline]
    #[track_caller]
    pub fn put_list<T>(&mut self, n: u32, l: ListRef<T>) {
        same_arena(l.arena, self.arena.id);
        self.put_pair(n, l.ptr, l.len);
    }

    /// Points the map at byte `n` at `m`.
    #[inline]
    #[track_caller]
    pub fn put_map<K, V>(&mut self, n: u32, m: MapRef<K, V>) {
        self.put_list(n, m.0);
    }

    /// Points the box at byte `n` at `r`.
    #[inline]
    #[track_caller]
    pub fn put_box<T>(&mut self, n: u32, r: Ref<T>) {
        same_arena(r.arena, self.arena.id);
        self.put_u32(n, r.off);
    }

    #[inline]
    fn put_pair(&mut self, n: u32, ptr: u32, len: u32) {
        let b = self.slice(n, 8);
        b[..4].copy_from_slice(&ptr.to_le_bytes());
        b[4..].copy_from_slice(&len.to_le_bytes());
    }

    /// Sets the variant or result here to case `case` with a zero payload. The value is `size`
    /// bytes long, and its discriminant is the first `disc_size` of them.
    #[inline]
    pub fn put_case(&mut self, size: u32, disc_size: u32, case: u32) {
        self.clear(0, size);
        self.put_disc(disc_size, case)
    }

    /// Writes `case` as the discriminant here, whose size is `size` bytes.
    #[doc(hidden)]
    #[inline]
    pub fn put_disc(&mut self, size: u32, case: u32) {
        match size {
            1 => self.put_u8(0, case as u8),
            2 => self.put_u16(0, case as u16),
            _ => self.put_u32(0, case),
        }
    }

    /// Sets flag `i` of the flags here to `on`.
    #[inline]
    pub fn put_flag(&mut self, i: u32, on: bool) {
        let (byte, bit) = (self.view().u8(i / 8), 1 << (i % 8));
        self.put_u8(i / 8, if on { byte | bit } else { byte & !bit })
    }

    /// Zeroes `len` bytes from `n`.
    #[inline]
    pub fn clear(&mut self, n: u32, len: u32) {
        self.slice(n, len as usize).fill(0);
    }

    /// Copies the `size` bytes of `src` here.
    #[inline]
    pub fn put_raw(&mut self, src: View<'_>, size: u32) {
        let (from, n) = (src.off as usize, size as usize);
        self.slice(0, n).copy_from_slice(&src.mem[from..][..n]);
    }

    /// Copies the valid value of `ty` at `src`, and what it points to, here, where the bytes are
    /// zero. Fails `too_large` if the arena has no room.
    pub fn copy(self, ty: Type<'_>, src: View<'_>) -> Result<(), Error> {
        let c = &mut Copier { arena: self.arena, src: src.mem };
        walk(c, ty, src.off, self.off)
    }
}

impl Type<'_> {
    /// Copies the valid value of this type at `v` into `dst`, and returns its offset there.
    ///
    /// A copy into an empty arena is the canonical bytes of the value (`spec/layout.md` Canonical
    /// bytes). A region that two pointers share is copied for each.
    ///
    /// Fails `too_large` if `dst` has no room, and leaves `dst` as it was.
    pub fn copy(self, v: View<'_>, dst: &mut Arena) -> Result<u32, Error> {
        let len = dst.lo;
        let n = self.node();
        let at = dst.alloc_raw(n.size(), n.align() as u32)?;
        let copied = Place { arena: dst, off: at }.copy(self, v);
        if copied.is_err() {
            dst.lo = len;
            return Err(Error { code: Code::TooLarge, offset: len });
        }
        Ok(at)
    }
}

impl Type<'_> {
    /// Adds `delta` to each pointer of the valid value of this type at `off` in `mem`, so that the
    /// caller can move its bytes by `delta` (`spec/layout.md` Arena). The sum wraps, so the
    /// negative of a distance moves a value back. An empty string, list or map points at no region
    /// and keeps its pointer.
    pub fn relocate(self, mem: &mut [u8], off: u32, delta: u32) {
        let Ok(()) = walk(&mut Relocate { mem, delta }, self, off, off);
    }
}

impl Type<'_> {
    /// Adds the values of the arena `mem` to `dst`, and returns the offset there of the valid value
    /// of this type at `off` in `mem`. Fails `too_large` if `dst` has no room.
    pub(crate) fn append(self, mem: &[u8], off: u32, dst: &mut Arena) -> Result<u32, Error> {
        let delta = dst.push_raw(&mem[RESERVED as usize..], 8)? - RESERVED;
        if delta != 0 {
            self.relocate(&mut dst.as_bytes_mut()[delta as usize..], off, delta);
        }
        Ok(off + delta)
    }
}

struct Relocate<'a> {
    mem: &'a mut [u8],
    delta: u32,
}

impl Relocate<'_> {
    fn add(&mut self, at: u32, len: u32) -> u32 {
        let ptr = View { mem: self.mem, off: at }.u32(0);
        if len != 0 {
            self.mem[at as usize..][..4].copy_from_slice(&ptr.wrapping_add(self.delta).to_le_bytes());
        }
        ptr
    }
}

impl<'m> Visit<'m> for Relocate<'_> {
    type Error = core::convert::Infallible;
    const CHECKS: bool = true;

    fn leaf(&mut self, _: Kind, _: LayoutNode<'m>, _: u32, _: u32) -> Result<(), Self::Error> {
        Ok(())
    }

    fn string(&mut self, src: u32, _: u32) -> Result<(), Self::Error> {
        let len = View { mem: self.mem, off: src }.u32(4);
        self.add(src, len);
        Ok(())
    }

    fn disc(&mut self, size: u32, _: u32, src: u32, _: u32) -> Result<u32, Self::Error> {
        Ok(View { mem: self.mem, off: src }.uint(0, size) as u32)
    }

    fn pointer(&mut self, n: LayoutNode<'m>, elem: LayoutNode<'m>, src: u32, _: u32) -> Result<Region, Self::Error> {
        let len = if n.kind() == Kind::Box { 1 } else { View { mem: self.mem, off: src }.u32(4) };
        let ptr = self.add(src, len);
        let k = elem.kind();
        if len == 0 || (k.is_primitive() || k == Kind::Enum) && k != Kind::String {
            return Ok(None);
        }
        Ok(Some((ptr, ptr, len)))
    }
}

struct Copier<'a, 's> {
    arena: &'a mut Arena,
    src: &'s [u8],
}

impl Copier<'_, '_> {
    fn place(&mut self, off: u32) -> Place<'_> {
        Place { arena: self.arena, off }
    }
}

impl<'m> Visit<'m> for Copier<'_, '_> {
    type Error = Error;
    const CHECKS: bool = false;

    fn leaf(&mut self, _: Kind, n: LayoutNode<'m>, src: u32, dst: u32) -> Result<(), Error> {
        let size = n.size();
        let src = View { mem: self.src, off: src };
        self.place(dst).put_raw(src, size);
        Ok(())
    }

    fn string(&mut self, src: u32, dst: u32) -> Result<(), Error> {
        let v = View { mem: self.src, off: src };
        let len = v.u32(4);
        let ptr = self.arena.alloc_region(&self.src[v.u32(0) as usize..][..len as usize], 1)?;
        self.place(dst).put_pair(0, ptr, len);
        Ok(())
    }

    fn disc(&mut self, size: u32, _: u32, src: u32, dst: u32) -> Result<u32, Error> {
        let v = View { mem: self.src, off: src };
        self.place(dst).put_raw(v, size);
        Ok(v.uint(0, size) as u32)
    }

    fn pointer(&mut self, n: LayoutNode<'m>, elem: LayoutNode<'m>, src: u32, dst: u32) -> Result<Region, Error> {
        let v = View { mem: self.src, off: src };
        let (ptr, size, align) = (v.u32(0), elem.size(), elem.align());
        if n.kind() == Kind::Box {
            let at = self.arena.alloc_raw(size, align)?;
            self.place(dst).put_u32(0, at);
            return Ok(Some((ptr, at, 1)));
        }
        let len = v.u32(4);
        if elem.kind() < Kind::String {
            let at = self.arena.alloc_region(&self.src[ptr as usize..][..(len * size) as usize], align)?;
            self.place(dst).put_pair(0, at, len);
            return Ok(None);
        }
        let at = if len == 0 { align } else { self.arena.alloc_raw(len.strict_mul(size), align)? };
        self.place(dst).put_pair(0, at, len);
        Ok((len != 0).then_some((ptr, at, len)))
    }
}

/// A type whose values are plain Rust values: a number, a `bool`, a `char` or a generated enum.
pub trait Scalar: Copy + Family + for<'a> Elem<'a> {
    /// The kind of the type.
    const KIND: Kind;

    /// Writes the value at `p`.
    fn store(self, p: &mut Place<'_>);

    /// Writes `xs` into `to`, which has room for them, little-endian.
    fn store_all(xs: &[Self], to: &mut [u8]);
}

macro_rules! scalar {
    ($($t:ty, $kind:ident, $put:ident, $as:ty;)*) => {$(
        impl Scalar for $t {
            const KIND: Kind = Kind::$kind;

            #[inline]
            fn store(self, p: &mut Place<'_>) {
                p.$put(0, self as $as)
            }

            fn store_all(xs: &[Self], to: &mut [u8]) {
                for (x, b) in xs.iter().zip(to.chunks_exact_mut(size_of::<$as>())) {
                    b.copy_from_slice(&(*x as $as).to_le_bytes());
                }
            }
        }
    )*};
}

scalar! {
    u16, U16, put_u16, u16; u32, U32, put_u32, u32; u64, U64, put_u64, u64;
    i8, S8, put_u8, u8; i16, S16, put_u16, u16; i32, S32, put_u32, u32; i64, S64, put_u64, u64;
    bool, Bool, put_u8, u8; char, Char, put_u32, u32;
}

impl Scalar for u8 {
    const KIND: Kind = Kind::U8;

    #[inline]
    fn store(self, p: &mut Place<'_>) {
        p.put_u8(0, self)
    }

    fn store_all(xs: &[u8], to: &mut [u8]) {
        to.copy_from_slice(xs);
    }
}

impl Scalar for f32 {
    const KIND: Kind = Kind::F32;

    #[inline]
    fn store(self, p: &mut Place<'_>) {
        p.put_u32(0, self.to_bits())
    }

    fn store_all(xs: &[f32], to: &mut [u8]) {
        for (x, b) in xs.iter().zip(to.as_chunks_mut::<4>().0) {
            b.copy_from_slice(&x.to_bits().to_le_bytes());
        }
    }
}

impl Scalar for f64 {
    const KIND: Kind = Kind::F64;

    #[inline]
    fn store(self, p: &mut Place<'_>) {
        p.put_u64(0, self.to_bits())
    }

    fn store_all(xs: &[f64], to: &mut [u8]) {
        for (x, b) in xs.iter().zip(to.as_chunks_mut::<8>().0) {
            b.copy_from_slice(&x.to_bits().to_le_bytes());
        }
    }
}

macro_rules! family {
    ($($t:ty)*) => {$(
        impl Family for $t {
            type View<'a> = $t;
            type Mut<'a> = Slot<'a, $t>;
            const FLAT: bool = true;

            #[inline]
            fn copy(src: $t, mut dst: Place<'_>) -> Result<(), Error> {
                src.store(&mut dst);
                Ok(())
            }
        }
    )*};
}

family!(u8 u16 u32 u64 i8 i16 i32 i64 bool char f32 f64);

/// The write view of a [`Scalar`].
pub struct Slot<'a, T>(pub Place<'a>, PhantomData<T>);

impl<'a, T> ElemMut<'a> for Slot<'a, T> {
    #[inline]
    fn of(p: Place<'a>) -> Self {
        Slot(p, PhantomData)
    }
}

impl<T: Scalar> Slot<'_, T> {
    /// Writes `x`.
    #[inline]
    pub fn set(&mut self, x: T) {
        x.store(&mut self.0)
    }
}

impl Family for Str<'static> {
    type View<'a> = Str<'a>;
    type Mut<'a> = StrMut<'a>;

    fn copy(src: Str<'_>, mut dst: Place<'_>) -> Result<(), Error> {
        let ptr = dst.arena.alloc_region(src.bytes(), 1)?;
        dst.put_pair(0, ptr, src.len());
        Ok(())
    }
}

/// The write view of a string.
pub struct StrMut<'a>(pub Place<'a>);

impl<'a> ElemMut<'a> for StrMut<'a> {
    #[inline]
    fn of(p: Place<'a>) -> Self {
        StrMut(p)
    }
}

impl StrMut<'_> {
    /// Points the string at `s`. The bytes that it pointed to stay in the arena.
    #[inline]
    #[track_caller]
    pub fn set(&mut self, s: StrRef) {
        self.0.put_str(0, s)
    }
}

impl<T: Family> Family for List<'static, T> {
    type View<'a> = List<'a, ViewOf<'a, T>>;
    type Mut<'a> = ListMut<'a, T>;

    fn copy<'s>(src: List<'s, ViewOf<'s, T>>, mut dst: Place<'_>) -> Result<(), Error> {
        let (size, align, n) = (ViewOf::<T>::SIZE, ViewOf::<T>::ALIGN, src.len());
        if T::FLAT {
            let from = src.0.u32(0) as usize;
            let ptr = dst.arena.alloc_region(&src.0.mem[from..][..n.strict_mul(size) as usize], align)?;
            dst.put_pair(0, ptr, n);
            return Ok(());
        }
        let l = dst.arena.alloc_list::<T>(n)?;
        dst.put_pair(0, l.ptr, n);
        for (i, e) in src.iter().enumerate() {
            T::copy(e, Place { arena: dst.arena, off: l.ptr + i as u32 * size })?;
        }
        Ok(())
    }
}

/// The write view of a list.
pub struct ListMut<'a, T>(pub Place<'a>, PhantomData<T>);

impl<'a, T> ElemMut<'a> for ListMut<'a, T> {
    #[inline]
    fn of(p: Place<'a>) -> Self {
        ListMut(p, PhantomData)
    }
}

impl<T> ListMut<'_, T> {
    /// Points the list at `l`. The elements that it pointed to stay in the arena.
    #[inline]
    #[track_caller]
    pub fn set(&mut self, l: ListRef<T>) {
        self.0.put_list(0, l)
    }
}

impl<T: Family, const N: u32> Family for FixedList<'static, T, N> {
    type View<'a> = FixedList<'a, ViewOf<'a, T>, N>;
    type Mut<'a> = FixedListMut<'a, T, N>;
    const FLAT: bool = T::FLAT;

    fn copy<'s>(src: FixedList<'s, ViewOf<'s, T>, N>, mut dst: Place<'_>) -> Result<(), Error> {
        let size = ViewOf::<T>::SIZE;
        if T::FLAT {
            dst.put_raw(src.0, N * size);
            return Ok(());
        }
        for (i, e) in src.iter().enumerate() {
            T::copy(e, dst.at(i as u32 * size))?;
        }
        Ok(())
    }
}

/// The write view of a fixed-length list.
pub struct FixedListMut<'a, T, const N: u32>(pub Place<'a>, PhantomData<T>);

impl<'a, T, const N: u32> ElemMut<'a> for FixedListMut<'a, T, N> {
    #[inline]
    fn of(p: Place<'a>) -> Self {
        FixedListMut(p, PhantomData)
    }
}

impl<T: Family, const N: u32> FixedListMut<'_, T, N> {
    /// Element `i`. Panics if there is none.
    pub fn at(&mut self, i: u32) -> MutOf<'_, T> {
        assert!(i < N, "list index out of range");
        ElemMut::of(self.0.at(i * ViewOf::<T>::SIZE))
    }
}

impl<T: Scalar, const N: u32> FixedListMut<'_, T, N> {
    /// Writes the elements `xs`. Panics if there are not `N` of them.
    pub fn set(&mut self, xs: &[T]) {
        assert!(xs.len() == N as usize, "a fixed list of {N} elements set to {}", xs.len());
        T::store_all(xs, self.0.slice(0, (N * <T as Elem>::SIZE) as usize));
    }
}

impl<T: Family> Family for Boxed<'static, T> {
    type View<'a> = Boxed<'a, ViewOf<'a, T>>;
    type Mut<'a> = BoxedMut<'a, T>;

    fn copy<'s>(src: Boxed<'s, ViewOf<'s, T>>, mut dst: Place<'_>) -> Result<(), Error> {
        let ptr = dst.arena.alloc_raw(ViewOf::<T>::SIZE, ViewOf::<T>::ALIGN)?;
        dst.put_u32(0, ptr);
        T::copy(src.get(), Place { arena: dst.arena, off: ptr })
    }
}

/// The write view of a box.
pub struct BoxedMut<'a, T>(pub Place<'a>, PhantomData<T>);

impl<'a, T> ElemMut<'a> for BoxedMut<'a, T> {
    #[inline]
    fn of(p: Place<'a>) -> Self {
        BoxedMut(p, PhantomData)
    }
}

impl<T> BoxedMut<'_, T> {
    /// Points the box at `r`.
    #[inline]
    #[track_caller]
    pub fn set(&mut self, r: Ref<T>) {
        self.0.put_box(0, r)
    }
}

impl<T: Family> Family for Opt<'static, T> {
    type View<'a> = Opt<'a, ViewOf<'a, T>>;
    type Mut<'a> = OptMut<'a, T>;

    fn copy<'s>(src: Opt<'s, ViewOf<'s, T>>, mut dst: Place<'_>) -> Result<(), Error> {
        match src.get() {
            Some(v) => {
                dst.put_u8(0, 1);
                T::copy(v, dst.at(Opt::<ViewOf<'_, T>>::PAYLOAD))
            }
            None => Ok(()),
        }
    }
}

/// The write view of an option.
pub struct OptMut<'a, T>(pub Place<'a>, PhantomData<T>);

impl<'a, T> ElemMut<'a> for OptMut<'a, T> {
    #[inline]
    fn of(p: Place<'a>) -> Self {
        OptMut(p, PhantomData)
    }
}

impl<T: Family> OptMut<'_, T> {
    /// Sets the option to none, and its payload to zero.
    pub fn set_none(&mut self) {
        self.0.clear(0, Opt::<ViewOf<'_, T>>::SIZE);
    }

    /// Sets the option to some zero value, and returns the write view of the value.
    pub fn insert(&mut self) -> MutOf<'_, T> {
        self.set_none();
        self.0.put_u8(0, 1);
        ElemMut::of(self.0.at(Opt::<ViewOf<'_, T>>::PAYLOAD))
    }
}

impl<T: Scalar> OptMut<'_, T> {
    /// Writes `x`.
    pub fn set(&mut self, x: Option<T>) {
        match x {
            Some(x) => {
                self.set_none();
                self.0.put_u8(0, 1);
                x.store(&mut self.0.at(Opt::<T>::PAYLOAD))
            }
            None => self.set_none(),
        }
    }
}

impl<K: Family, V: Family> Family for Pair<'static, K, V> {
    type View<'a> = Pair<'a, ViewOf<'a, K>, ViewOf<'a, V>>;
    type Mut<'a> = PairMut<'a, K, V>;
    const FLAT: bool = K::FLAT && V::FLAT && ViewOf::<Self>::SIZE == ViewOf::<K>::SIZE + ViewOf::<V>::SIZE;

    fn copy<'s>(src: Pair<'s, ViewOf<'s, K>, ViewOf<'s, V>>, mut dst: Place<'_>) -> Result<(), Error> {
        K::copy(src.key(), dst.at(0))?;
        V::copy(src.value(), dst.at(Pair::<ViewOf<'_, K>, ViewOf<'_, V>>::SECOND))
    }
}

/// The write view of a map entry.
pub struct PairMut<'a, K, V>(pub Place<'a>, PhantomData<(K, V)>);

impl<'a, K, V> ElemMut<'a> for PairMut<'a, K, V> {
    #[inline]
    fn of(p: Place<'a>) -> Self {
        PairMut(p, PhantomData)
    }
}

impl<K: Family, V: Family> PairMut<'_, K, V> {
    /// The write view of the key.
    pub fn key(&mut self) -> MutOf<'_, K> {
        ElemMut::of(self.0.at(0))
    }

    /// The write view of the value.
    pub fn value(&mut self) -> MutOf<'_, V> {
        ElemMut::of(self.0.at(Pair::<ViewOf<'_, K>, ViewOf<'_, V>>::SECOND))
    }
}

/// A type that can be the key of a map.
pub trait MapKey: Family {
    /// The argument of an insert: the key, or a [`StrRef`] for a string.
    type Arg: Copy;

    /// The kind of the key, which [`MapBuilder`] sorts by.
    const KIND: KeyKind;

    /// Writes the key `k` at `p`.
    fn put(p: Place<'_>, k: Self::Arg);
}

macro_rules! map_key {
    ($($t:ty)*) => {$(
        impl MapKey for $t {
            type Arg = $t;
            const KIND: KeyKind = <$t as Key>::KIND;
            #[inline]
            fn put(mut p: Place<'_>, k: $t) {
                k.store(&mut p)
            }
        }
    )*};
}

map_key!(bool u8 u16 u32 u64 i8 i16 i32 i64 char);

impl MapKey for Str<'static> {
    type Arg = StrRef;
    const KIND: KeyKind = <Str as Key>::KIND;
    #[track_caller]
    fn put(mut p: Place<'_>, k: StrRef) {
        p.put_str(0, k)
    }
}

impl<K: Family, V: Family> Family for Map<'static, K, V> {
    type View<'a> = Map<'a, ViewOf<'a, K>, ViewOf<'a, V>>;
    type Mut<'a> = MapMut<'a, K, V>;

    fn copy<'s>(src: Map<'s, ViewOf<'s, K>, ViewOf<'s, V>>, dst: Place<'_>) -> Result<(), Error> {
        <List<'static, Pair<'static, K, V>> as Family>::copy(src.entries(), dst)
    }
}

/// The write view of a map.
pub struct MapMut<'a, K, V>(pub Place<'a>, PhantomData<(K, V)>);

impl<'a, K, V> ElemMut<'a> for MapMut<'a, K, V> {
    #[inline]
    fn of(p: Place<'a>) -> Self {
        MapMut(p, PhantomData)
    }
}

impl<K, V> MapMut<'_, K, V> {
    /// Points the map at `m`. The entries that it pointed to stay in the arena.
    #[inline]
    #[track_caller]
    pub fn set(&mut self, m: MapRef<K, V>) {
        self.0.put_map(0, m)
    }
}

/// Builds a list whose length is not known yet.
///
/// The builder stages each element at the end of the arena's buffer. [`Builder::finish`] copies them
/// into the values in one allocation. Staged elements count towards the arena's limit.
///
/// To allocate what an element points to, use [`Builder::arena`] before you push the element. A
/// nested builder must also finish before the push. A builder that is dropped discards what it
/// staged, but what was allocated for its elements stays in the arena.
///
/// ```
/// use laze::view::{Arena, List, Str};
///
/// let mut a = Arena::new();
/// let mut b = a.build::<Str>();
/// for word in ["fiction", "classic"] {
///     let s = b.arena().alloc_str(word)?;
///     b.push()?.set(s);
/// }
/// let tags = b.finish()?;
/// let r = a.alloc::<List<Str>>()?;
/// a.at(r).set(tags);
/// let names: Vec<&str> = a.get(r).iter().map(|s| s.as_str()).collect();
/// assert_eq!(names, ["fiction", "classic"]);
/// # Ok::<(), laze::view::Error>(())
/// ```
pub struct Builder<'a, T: Family> {
    arena: &'a mut Arena,
    base: u32,
    n: u32,
    elem: PhantomData<T>,
}

impl<T: Family> Builder<'_, T> {
    const SIZE: u32 = ViewOf::<T>::SIZE;
    const ALIGN: u32 = ViewOf::<T>::ALIGN;

    /// The arena, to allocate what the next element points to.
    pub fn arena(&mut self) -> &mut Arena {
        self.arena
    }

    /// Adds a zero element, and returns its write view.
    pub fn push(&mut self) -> Result<MutOf<'_, T>, Error> {
        let off = self.arena.stage(self.base, self.n, Self::SIZE)?;
        self.n += 1;
        Ok(ElemMut::of(Place { arena: self.arena, off }))
    }

    /// Copies the elements into the values of the arena, and returns the list.
    pub fn finish(self) -> Result<ListRef<T>, Error> {
        let (ptr, n) = self.arena.finish(self.base, self.n, Self::SIZE, Self::ALIGN, None)?;
        Ok(ListRef::new(ptr, n, self.arena.id))
    }
}

impl<T: Family> Drop for Builder<'_, T> {
    fn drop(&mut self) {
        self.arena.truncate_top(self.base);
    }
}

/// Builds a map as a [`Builder`] builds a list. Insert the entries in any order:
/// [`MapBuilder::finish`] sorts them by key. Of entries with equal keys it keeps the last.
///
/// ```
/// use laze::view::{Arena, Map, Str};
///
/// let mut a = Arena::new();
/// let (pen, ink) = (a.alloc_str("pen")?, a.alloc_str("ink")?);
/// let mut b = a.build_map::<Str, u32>();
/// b.insert(pen)?.set(3);
/// b.insert(ink)?.set(1);
/// b.insert(pen)?.set(5);
/// let entries = b.finish()?;
/// let stock = a.alloc::<Map<Str, u32>>()?;
/// a.at(stock).set(entries);
/// let m = a.get(stock);
/// assert_eq!((m.len(), m.get("ink"), m.get("pen")), (2, Some(1), Some(5)));
/// # Ok::<(), laze::view::Error>(())
/// ```
pub struct MapBuilder<'a, K: Family, V: Family>(Builder<'a, Pair<'static, K, V>>);

impl<K: MapKey, V: Family> MapBuilder<'_, K, V> {
    const SECOND: u32 = Pair::<ViewOf<K>, ViewOf<V>>::SECOND;

    /// The arena, to allocate what the next entry points to.
    pub fn arena(&mut self) -> &mut Arena {
        self.0.arena
    }

    /// Adds an entry of `key` and a zero value, and returns the write view of the value.
    #[track_caller]
    pub fn insert(&mut self, key: K::Arg) -> Result<MutOf<'_, V>, Error> {
        let mut e = self.0.push()?.0;
        K::put(e.at(0), key);
        Ok(ElemMut::of(Place { arena: e.arena, off: e.off + Self::SECOND }))
    }

    /// Sorts the entries, copies them into the values of the arena, and returns the map.
    pub fn finish(mut self) -> Result<MapRef<K, V>, Error> {
        let (size, align) = (Builder::<Pair<K, V>>::SIZE, Builder::<Pair<K, V>>::ALIGN);
        let b = &mut self.0;
        let (ptr, n) = b.arena.finish(b.base, b.n, size, align, Some(K::KIND))?;
        Ok(MapRef(ListRef::new(ptr, n, b.arena.id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "compile")]
    #[test]
    fn relocate_deep() {
        use crate::schemas::leak_link;
        let doc = br#"{"$schema":"laze:schema","$package":"example:case","node":{"$type":"record","v":"string","next":{"$type":"option","of":{"$type":"box","of":"node"}}}}"#;
        let node = leak_link(doc).get("node").unwrap();
        let (n, delta) = (crate::view::MAX_DEPTH, 16);
        let chain = |d: u32| -> Vec<u8> {
            let mut b = vec![0; 8];
            for i in 0..n {
                let next = if i + 1 < n { [1, 8 + (i + 1) * 16 + d] } else { [0, 0] };
                [1, 0, next[0], next[1]].iter().for_each(|w| b.extend(w.to_le_bytes()));
            }
            b
        };
        let mut b = chain(0);
        node.validate(&mut crate::view::Arena::new(), View { mem: &b, off: 8 }).unwrap();
        let b = std::thread::Builder::new()
            .stack_size(64 << 10)
            .spawn(move || {
                node.relocate(&mut b, 8, delta);
                b
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(b == chain(delta));
    }

    #[test]
    fn growth_moves_live_top() {
        let mut a = Arena::new();
        let d = a.push_top(4).unwrap();
        a.top_mut()[..4].copy_from_slice(b"abcd");
        let e = a.push_top(2).unwrap();
        assert_eq!((d, e), (4, 6));
        let cap = a.buf.len();
        let v = a.push_raw(&[7; 1000], 1).unwrap();
        assert!(a.buf.len() >= 2 * cap);
        assert_eq!(&a.top()[a.top_len() as usize - d as usize..][..4], b"abcd");
        assert_eq!(a.as_bytes()[v as usize..], [7; 1000]);
        a.truncate_top(0);
        assert_eq!((a.top_len(), a.hi as usize), (0, a.buf.len()));
    }

    #[test]
    fn values_over_stale_bytes_are_zero() {
        let mut a = Arena::new();
        let d = a.push_top(64).unwrap();
        a.top_mut()[..d as usize].fill(0xff);
        a.truncate_top(0);
        let p = a.push_raw(&[1; 8], 1).unwrap();
        a.truncate(p);
        let q = a.alloc_raw(3, 4).unwrap();
        assert!(a.as_bytes()[p as usize..].iter().all(|&b| b == 0));
        assert_eq!(q % 4, 0);
    }

    #[test]
    fn values_and_top_share_the_limit() {
        let mut a = Arena::with_max(64);
        assert_eq!(a.push_top(57), None);
        a.push_top(8).unwrap();
        assert_eq!(a.alloc_raw(48, 1), Ok(RESERVED));
        assert_eq!(a.alloc_raw(1, 1), Err(Error { code: Code::TooLarge, offset: 56 }));
        assert_eq!((a.len(), a.top_len()), (56, 8));
    }

    #[test]
    fn a_region_past_the_limit_is_refused() {
        let most = MAX_BYTES as u32;
        let mut a = Arena::new();
        let too_large = Err(Error { code: Code::TooLarge, offset: RESERVED });
        assert_eq!(a.alloc_list::<u8>(most + 1).map(drop), too_large);
        assert_eq!(a.alloc_list::<u64>(most / 8 + 1).map(drop), too_large);
        assert_eq!(a.alloc_slice(&vec![0u8; most as usize + 1]).map(drop), too_large);
        assert_eq!(a.alloc_raw(most + 1, 1).map(drop), too_large);
        let half = most.div_ceil(2);
        let at = a.stage(0, 0, half).unwrap();
        assert_eq!((a.stage(0, 1, half).map(drop), a.top_len()), (too_large, half));
        a.truncate_top(0);
        assert_ne!(at, 0);
        assert_eq!(a.len(), RESERVED);
        assert_eq!(a.alloc_list::<u8>(most).map(ListRef::len), Ok(most));
    }

    #[test]
    fn a_failed_copy_leaves_the_arena() {
        let mut src = Arena::new();
        let r = src.alloc::<List<Str>>().unwrap();
        let fits = src.alloc_str("fits").unwrap();
        let other = src.alloc_str("doesn't fit").unwrap();
        let l = src.alloc_list::<Str>(2).unwrap();
        src.at(l.at(0)).set(fits);
        src.at(l.at(1)).set(other);
        src.at(r).set(l);
        let mut a = Arena::with_max(40);
        let e = a.copy(src.get(r)).unwrap_err();
        assert_eq!((e.code, a.len()), (Code::TooLarge, RESERVED));
    }

    #[test]
    fn fields_share_what_they_point_to() {
        let mut a = Arena::new();
        let r = a.alloc::<Pair<Str, Str>>().unwrap();
        let s = a.alloc_str("both").unwrap();
        a.at(r).key().set(s);
        a.at(r).value().set(s);
        let len = a.len();
        let first = a.get(r).key();
        let again = a.handle(first);
        a.at(r).value().set(again);
        assert_eq!((a.get(r).key().as_str(), a.get(r).value().as_str(), a.len()), ("both", "both", len));
    }

    #[test]
    #[should_panic(expected = "a handle of another arena")]
    fn a_handle_of_another_arena_panics() {
        let (mut a, mut b) = (Arena::new(), Arena::new());
        let s = b.alloc_str("b's").unwrap();
        let r = a.alloc::<Str>().unwrap();
        a.at(r).set(s);
    }

    #[test]
    #[should_panic(expected = "a handle of another arena")]
    fn a_handle_from_before_clear_panics() {
        let mut a = Arena::new();
        let r = a.alloc::<u32>().unwrap();
        a.clear();
        a.at(r).set(1);
    }

    #[test]
    fn nested_builders() {
        let mut a = Arena::new();
        let mut shelf = a.build::<List<Str>>();
        for words in [&["a", "bb"][..], &[], &["ccc"]] {
            let mut b = shelf.arena().build::<Str>();
            for w in words {
                let s = b.arena().alloc_str(w).unwrap();
                b.push().unwrap().set(s);
            }
            let l = b.finish().unwrap();
            shelf.push().unwrap().set(l);
        }
        let shelf = shelf.finish().unwrap();
        let r = a.alloc::<List<List<Str>>>().unwrap();
        a.at(r).set(shelf);
        let got: Vec<Vec<&str>> = a.get(r).iter().map(|l| l.iter().map(|s| s.as_str()).collect()).collect();
        assert_eq!(got, [vec!["a", "bb"], vec![], vec!["ccc"]]);
        assert_eq!(a.top_len(), 0);
    }

    #[test]
    fn the_handle_of_a_box_that_ends_the_arena() {
        let mut a = Arena::new();
        let n = a.alloc::<u32>().unwrap();
        a.at(n).set(7);
        let r = a.alloc::<Boxed<u32>>().unwrap();
        a.at(r).set(n);
        let first = a.get(r);
        assert_eq!(a.get(a.handle(first)), 7);
    }

    #[test]
    fn a_builder_of_fixed_lists() {
        let mut a = Arena::new();
        let mut b = a.build::<FixedList<u16, 3>>();
        b.push().unwrap().set(&[1, 2, 3]);
        b.push().unwrap().set(&[4, 5, 6]);
        let l = b.finish().unwrap();
        let r = a.alloc::<List<FixedList<u16, 3>>>().unwrap();
        a.at(r).set(l);
        let got: Vec<Vec<u16>> = a.get(r).iter().map(|l| l.iter().collect()).collect();
        assert_eq!(got, [[1, 2, 3], [4, 5, 6]]);
    }

    #[test]
    fn a_builder_with_no_room() {
        let mut a = Arena::with_max(40);
        let mut b = a.build::<u64>();
        for x in 1..=3 {
            b.push().unwrap().set(x);
        }
        assert_eq!(b.finish().map(drop), Err(Error { code: Code::TooLarge, offset: RESERVED }));
        assert_eq!((a.len(), a.top_len()), (RESERVED, 0));
        let mut b = a.build::<u64>();
        for x in 1..=4 {
            b.push().unwrap().set(x);
        }
        assert!(b.push().is_err());
        drop(b);
        assert_eq!(a.top_len(), 0);
    }

    #[test]
    fn builders_allocate_nothing() {
        let mut a = Arena::from(&[0; 4096][..]);
        a.clear();
        let before = crate::counting::ALLOCS.get();
        let mut m = a.build_map::<Str, List<u32>>();
        for (k, n) in [("c", 3), ("a", 1), ("b", 2), ("a", 4)] {
            let mut b = m.arena().build::<u32>();
            for x in 0..n {
                b.push().unwrap().set(x);
            }
            let l = b.finish().unwrap();
            let k = m.arena().alloc_str(k).unwrap();
            m.insert(k).unwrap().set(l);
        }
        let entries = m.finish().unwrap();
        let r = a.alloc::<Map<Str, List<u32>>>().unwrap();
        a.at(r).set(entries);
        assert_eq!(crate::counting::ALLOCS.get(), before);
        let got: Vec<(&str, u32)> = a.get(r).iter().map(|e| (e.key().as_str(), e.value().len())).collect();
        assert_eq!(got, [("a", 4), ("b", 2), ("c", 3)]);
    }

    #[test]
    fn dynamic_builders_write_what_generic_ones_do() {
        let mut want = Arena::new();
        let l = want.alloc::<List<u32>>().unwrap();
        let mut b = want.build::<u32>();
        for x in [3, 1, 2] {
            b.push().unwrap().set(x);
        }
        let xs = b.finish().unwrap();
        want.at(l).set(xs);
        let (a, b_) = (want.alloc_str("b").unwrap(), want.alloc_str("a").unwrap());
        let mut b = want.build_map::<Str, u16>();
        for (k, v) in [(a, 1), (b_, 2), (a, 3)] {
            b.insert(k).unwrap().set(v);
        }
        let entries = b.finish().unwrap();
        let m = want.alloc::<Map<Str, u16>>().unwrap();
        want.at(m).set(entries);

        let mut got = Arena::new();
        let l = got.alloc_raw(8, 4).unwrap();
        let base = got.top_len();
        for (i, x) in [3, 1, 2].into_iter().enumerate() {
            let at = got.stage(base, i as u32, 4).unwrap();
            Place { arena: &mut got, off: at }.put_u32(0, x);
        }
        let (ptr, n) = got.finish(base, 3, 4, 4, None).unwrap();
        Place { arena: &mut got, off: l }.put_pair(0, ptr, n);
        let (a, b_) = (got.alloc_str("b").unwrap(), got.alloc_str("a").unwrap());
        let base = got.top_len();
        for (i, (k, v)) in [(a, 1), (b_, 2), (a, 3)].into_iter().enumerate() {
            let at = got.stage(base, i as u32, 12).unwrap();
            let mut p = Place { arena: &mut got, off: at };
            p.put_str(0, k);
            p.put_u16(8, v);
        }
        let (ptr, n) = got.finish(base, 3, 12, 4, Some(KeyKind::String)).unwrap();
        let m = got.alloc_raw(8, 4).unwrap();
        Place { arena: &mut got, off: m }.put_pair(0, ptr, n);
        assert_eq!((got.as_bytes(), got.top_len()), (want.as_bytes(), 0));
    }
}

#[cfg(all(test, feature = "compile"))]
mod copy_tests {
    use super::*;

    fn model(decls: &str) -> crate::Package<'static> {
        let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:case",{decls}}}"#);
        crate::schemas::leak_link(doc.as_bytes())
    }

    const RECORD: &str = r#""rec":{"$type":"record","a":"string","b":{"$type":"list","of":"string"}}"#;

    fn record_src() -> Vec<u8> {
        let mut b = vec![0u8; 45];
        let put = |b: &mut Vec<u8>, off: usize, v: u32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut b, 8, 24);
        put(&mut b, 12, 2);
        put(&mut b, 16, 28);
        put(&mut b, 20, 2);
        b[24..26].copy_from_slice(b"hi");
        put(&mut b, 28, 44);
        put(&mut b, 32, 1);
        b[44] = b'x';
        b
    }

    #[test]
    fn copy_record() {
        let m = model(RECORD);
        let src = record_src();
        let mut want = src.clone();
        want[36] = 1;

        let mut dst = Arena::new();
        assert_eq!(m.get("rec").unwrap().copy(View { mem: &src, off: 8 }, &mut dst).unwrap(), 8);
        assert_eq!(dst.as_bytes(), want);
    }

    #[test]
    fn copy_prefilled() {
        let m = model(RECORD);
        let rec = m.get("rec").unwrap();
        let str_t = rec.at(rec.node().fields().get(0).type_());
        let src = record_src();
        let mut dst = Arena::new();
        dst.alloc_raw(1, 1).unwrap();
        assert_eq!(str_t.copy(View { mem: &src, off: 8 }, &mut dst).unwrap(), 12);
        let b = dst.as_bytes();
        assert_eq!(b.len(), 22);
        assert_eq!(&b[12..16], &20u32.to_le_bytes());
        assert_eq!(&b[16..20], &2u32.to_le_bytes());
        assert_eq!(&b[20..22], b"hi");
    }

    #[test]
    fn list_offsets_never_wrap() {
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let mut b = [0u8; 24];
        b[8..16].copy_from_slice(&[16, 0, 0, 0, 1, 0, 0, 0x20]);
        let mut a = Arena::from(&b[..]);
        let r = a.ref_at::<List<u64>>(8);
        assert!(catch_unwind(AssertUnwindSafe(|| Arena::new().copy(a.get(r)))).is_err());
        let l = a.handle(a.get(r));
        assert!(catch_unwind(AssertUnwindSafe(|| a.at(l.at(1 << 29)).set(9))).is_err());
        assert_eq!(a.as_bytes()[16..], [0; 8]);
    }

    #[test]
    fn copy_empty_list() {
        let m = model(r#""l":{"$type":"list","of":"u64"}"#);
        let src = vec![0u8; 16];
        let mut dst = Arena::new();
        assert_eq!(m.get("l").unwrap().copy(View { mem: &src, off: 8 }, &mut dst).unwrap(), 8);
        assert_eq!(&dst.as_bytes()[8..12], &8u32.to_le_bytes());
    }

    #[test]
    fn copy_option() {
        let m = model(r#""opt":{"$type":"option","of":"string"}"#);
        let opt = m.get("opt").unwrap();
        assert_eq!((opt.node().size(), opt.node().disc_size(), opt.node().payload_offset()), (12, 1, 4));
        let mut src = vec![0u8; 22];
        src[8] = 1;
        src[12..16].copy_from_slice(&20u32.to_le_bytes());
        src[16..20].copy_from_slice(&2u32.to_le_bytes());
        src[20..22].copy_from_slice(b"hi");
        let mut dst = Arena::new();
        assert_eq!(opt.copy(View { mem: &src, off: 8 }, &mut dst).unwrap(), 8);
        assert_eq!(dst.as_bytes(), src);

        let none = vec![0u8; 20];
        let mut dst = Arena::new();
        assert_eq!(opt.copy(View { mem: &none, off: 8 }, &mut dst).unwrap(), 8);
        assert_eq!(dst.as_bytes(), none);
    }

    #[test]
    fn deep_linked_list() {
        let m =
            model(r#""node":{"$type":"record","v":"u32","next":{"$type":"option","of":{"$type":"box","of":"node"}}}"#);
        let node = m.get("node").unwrap();
        let n = crate::view::MAX_DEPTH;
        let mut src = vec![0u8; 8];
        for i in 0..n {
            let (some, next) = if i + 1 < n { (1u32, 8 + (i + 1) * 12) } else { (0, 0) };
            src.extend(i.to_le_bytes());
            src.extend(some.to_le_bytes());
            src.extend(next.to_le_bytes());
        }
        node.validate(&mut Arena::new(), View { mem: &src, off: 8 }).unwrap();
        let dst = std::thread::Builder::new()
            .stack_size(64 << 10)
            .spawn(move || {
                let mut dst = Arena::new();
                assert_eq!(node.copy(View { mem: &src, off: 8 }, &mut dst).unwrap(), 8);
                (dst, src)
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(dst.0.as_bytes() == dst.1);
    }

    #[test]
    fn copy_option_box() {
        let m = model(
            r#""node":{"$type":"record","v":"string","next":{"$type":"option","of":{"$type":"box","of":"node"}}}"#,
        );
        let node = m.get("node").unwrap();
        assert_eq!(node.node().size(), 16);
        let mut src = vec![0u8; 41];
        src[8..12].copy_from_slice(&40u32.to_le_bytes());
        src[12..16].copy_from_slice(&1u32.to_le_bytes());
        src[16] = 1;
        src[20..24].copy_from_slice(&24u32.to_le_bytes());
        src[24..28].copy_from_slice(&1u32.to_le_bytes());
        src[40] = b'a';
        let mut dst = Arena::new();
        assert_eq!(node.copy(View { mem: &src, off: 8 }, &mut dst).unwrap(), 8);
        let b = dst.as_bytes();
        assert_eq!(b.len(), 44);
        assert_eq!(&b[8..12], &24u32.to_le_bytes());
        assert_eq!(&b[12..16], &1u32.to_le_bytes());
        assert_eq!(&b[16..20], &[1, 0, 0, 0]);
        assert_eq!(&b[20..24], &28u32.to_le_bytes());
        assert_eq!(&b[24..28], &[b'a', 0, 0, 0]);
        assert_eq!(&b[28..32], &1u32.to_le_bytes());
        assert_eq!(&b[32..44], &[0; 12]);
    }
}

/// The buffer of an arena, lent for its free space, which is `lo..hi`. The arena takes the buffer
/// back when the lease drops.
#[cfg(feature = "json")]
pub(crate) struct Lease<'a> {
    arena: &'a mut Arena,
    pub(crate) buf: Vec<u8, Heap>,
    pub(crate) lo: usize,
    pub(crate) hi: usize,
}

#[cfg(feature = "json")]
impl Lease<'_> {
    /// Grows the free space to at least `n` bytes, and keeps its bytes. Returns false past the
    /// arena's max.
    pub(crate) fn grow(&mut self, n: usize) -> bool {
        if n <= self.hi - self.lo {
            return true;
        }
        core::mem::swap(&mut self.arena.buf, &mut self.buf);
        let grown = self.arena.grow_free(n);
        core::mem::swap(&mut self.arena.buf, &mut self.buf);
        self.hi = self.arena.hi as usize;
        grown
    }
}

#[cfg(feature = "json")]
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        core::mem::swap(&mut self.arena.buf, &mut self.buf);
    }
}
