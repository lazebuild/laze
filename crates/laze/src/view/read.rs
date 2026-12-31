use core::marker::PhantomData;

use super::{Family, KeyKind, KeyRef};

/// Bytes of an arena to read values in, from an offset on.
///
/// A file, and a value that was sent, are the bytes from offset 0. A func that runs in the arena of
/// its caller has those from where its own values start. The offsets of both count from the start of
/// the arena, so a pointer means the same in each.
#[derive(Clone, Copy)]
pub struct Mem<'a> {
    bytes: &'a [u8],
    base: u32,
}

impl<'a> Mem<'a> {
    /// The bytes of an arena from offset 0, at most `u32::MAX` of them.
    #[inline]
    pub const fn new(bytes: &'a [u8]) -> Self {
        Mem { bytes, base: 0 }
    }

    /// The offset of the first byte.
    #[inline]
    pub fn base(self) -> u32 {
        self.base
    }

    /// The bytes, from [`Mem::base`] on.
    #[inline]
    pub const fn bytes(self) -> &'a [u8] {
        self.bytes
    }

    /// The position at the offset `off`.
    #[inline(always)]
    pub fn at(self, off: u32) -> View<'a> {
        View { bytes: self.bytes, base: self.base, at: off.wrapping_sub(self.base) }
    }

    /// The bytes from the offset `off` on. Panics if there are none.
    #[inline(always)]
    pub(crate) fn from(self, off: u32) -> &'a [u8] {
        &self.bytes[off.wrapping_sub(self.base) as usize..]
    }

    /// The `len` bytes at the offset `ptr`. Panics if they are not all here.
    #[inline(always)]
    pub fn region(self, ptr: u32, len: u32) -> &'a [u8] {
        // An empty region is at an offset that may be before the base.
        if len == 0 {
            return &[];
        }
        &self.bytes[ptr.wrapping_sub(self.base) as usize..][..len as usize]
    }
}

/// A position in an arena to read from.
#[derive(Clone, Copy)]
pub struct View<'a> {
    bytes: &'a [u8],
    base: u32,
    /// The index in `bytes`. That of an offset before the base wraps, so it is past the end.
    at: u32,
}

impl<'a> View<'a> {
    /// The position at the offset `off` in the bytes of an arena from offset 0.
    #[inline]
    pub const fn new(bytes: &'a [u8], off: u32) -> Self {
        View { bytes, base: 0, at: off }
    }

    /// The bytes that this is a position in.
    #[inline(always)]
    pub const fn mem(self) -> Mem<'a> {
        Mem { bytes: self.bytes, base: self.base }
    }

    /// The offset in the arena.
    #[inline]
    pub fn off(self) -> u32 {
        self.at.wrapping_add(self.base)
    }

    /// The position `n` bytes on, or one past the end of any arena. A read there panics.
    #[inline]
    pub fn at(self, n: u32) -> Self {
        View { at: self.at.saturating_add(n), ..self }
    }

    #[inline(always)]
    fn index(self, n: u32) -> usize {
        (self.at as usize).saturating_add(n as usize)
    }

    #[inline(always)]
    fn array<const N: usize>(self, n: u32) -> [u8; N] {
        self.bytes[self.index(n)..][..N].try_into().unwrap()
    }

    /// The bytes of the string or the list of `u8` here.
    #[inline(always)]
    fn text(self) -> &'a [u8] {
        self.mem().region(self.u32(0), self.u32(4))
    }

    /// The `u8` at byte `n`. Every read panics past the end of the arena.
    #[inline]
    pub fn u8(self, n: u32) -> u8 {
        self.bytes[self.index(n)]
    }

    /// The little-endian `u16` at byte `n`.
    #[inline]
    pub fn u16(self, n: u32) -> u16 {
        u16::from_le_bytes(self.array(n))
    }

    /// The little-endian `u32` at byte `n`.
    #[inline]
    pub fn u32(self, n: u32) -> u32 {
        u32::from_le_bytes(self.array(n))
    }

    /// The little-endian `u64` at byte `n`.
    #[inline]
    pub fn u64(self, n: u32) -> u64 {
        u64::from_le_bytes(self.array(n))
    }

    /// The little-endian unsigned integer of `size` bytes at byte `n`, where `size` is 1, 2, 4 or
    /// 8.
    #[inline(always)]
    pub fn uint(self, n: u32, size: u32) -> u64 {
        match size {
            1 => self.u8(n) as u64,
            2 => self.u16(n) as u64,
            4 => self.u32(n) as u64,
            _ => self.u64(n),
        }
    }

    /// The `i8` at byte `n`.
    #[inline]
    pub fn s8(self, n: u32) -> i8 {
        self.u8(n) as i8
    }

    /// The little-endian `i16` at byte `n`.
    #[inline]
    pub fn s16(self, n: u32) -> i16 {
        self.u16(n) as i16
    }

    /// The little-endian `i32` at byte `n`.
    #[inline]
    pub fn s32(self, n: u32) -> i32 {
        self.u32(n) as i32
    }

    /// The little-endian `i64` at byte `n`.
    #[inline]
    pub fn s64(self, n: u32) -> i64 {
        self.u64(n) as i64
    }

    /// The little-endian `f32` at byte `n`.
    #[inline]
    pub fn f32(self, n: u32) -> f32 {
        f32::from_bits(self.u32(n))
    }

    /// The little-endian `f64` at byte `n`.
    #[inline]
    pub fn f64(self, n: u32) -> f64 {
        f64::from_bits(self.u64(n))
    }

    /// Whether flag `i` of the flags here is on.
    #[inline]
    pub fn flag(self, i: u32) -> bool {
        self.u8(i / 8) & 1 << (i % 8) != 0
    }

    /// The `bool` at byte `n`. Any byte but 0 is true, as in the Canonical ABI.
    #[inline]
    pub fn bool(self, n: u32) -> bool {
        self.u8(n) != 0
    }

    /// The `char` at byte `n`. Panics if the bytes aren't a Unicode scalar value.
    #[inline]
    pub fn char(self, n: u32) -> char {
        char::from_u32(self.u32(n)).expect("bad char")
    }
}

/// A read view.
pub trait Elem<'a>: Copy {
    /// The size of the value in bytes.
    const SIZE: u32;
    /// The alignment of the value in bytes, a power of two.
    const ALIGN: u32;
    /// The view at `v`.
    fn of(v: View<'a>) -> Self;
}

/// A read view with its [`Family`]. Every [`Elem`] implements it.
pub trait FamilyElem<'a>: Elem<'a> {
    /// The view with the lifetime `'static`, which names the type: `Book<'static>` for a
    /// `Book<'a>`.
    type Family: Family<View<'a> = Self>;
}

pub(crate) const fn align_to(n: u32, align: u32) -> u32 {
    (n + align - 1) & !(align - 1)
}

pub(crate) const fn max(a: u32, b: u32) -> u32 {
    if a > b {
        a
    } else {
        b
    }
}

macro_rules! primitive {
    ($($t:ty, $read:ident, $size:expr;)*) => {$(
        impl<'a> Elem<'a> for $t {
            const SIZE: u32 = $size;
            const ALIGN: u32 = $size;
            #[inline]
            fn of(v: View<'a>) -> Self {
                v.$read(0)
            }
        }

        impl<'a> FamilyElem<'a> for $t {
            type Family = $t;
        }
    )*};
}

primitive! {
    u8, u8, 1; u16, u16, 2; u32, u32, 4; u64, u64, 8;
    i8, s8, 1; i16, s16, 2; i32, s32, 4; i64, s64, 8;
    f32, f32, 4; f64, f64, 8; bool, bool, 1; char, char, 4;
}

/// A read view of a string.
#[derive(Clone, Copy)]
pub struct Str<'a>(pub View<'a>);

impl<'a> Elem<'a> for Str<'a> {
    const SIZE: u32 = 8;
    const ALIGN: u32 = 4;
    fn of(v: View<'a>) -> Self {
        Str(v)
    }
}

impl<'a> FamilyElem<'a> for Str<'a> {
    type Family = Str<'static>;
}

impl<'a> Str<'a> {
    /// The string's bytes, borrowed from the arena.
    #[inline]
    pub fn bytes(self) -> &'a [u8] {
        self.0.text()
    }
}

/// A read view of a list.
#[derive(Clone, Copy)]
pub struct List<'a, T>(pub View<'a>, PhantomData<T>);

impl<'a> List<'a, u8> {
    /// The list's bytes, borrowed from the arena.
    #[inline]
    pub fn bytes(self) -> &'a [u8] {
        self.0.text()
    }
}

impl<'a, T: Elem<'a>> Elem<'a> for List<'a, T> {
    const SIZE: u32 = 8;
    const ALIGN: u32 = 4;
    fn of(v: View<'a>) -> Self {
        List(v, PhantomData)
    }
}

impl<'a, T: FamilyElem<'a>> FamilyElem<'a> for List<'a, T> {
    type Family = List<'static, T::Family>;
}

impl<'a, T: Elem<'a>> List<'a, T> {
    /// The number of elements.
    #[inline]
    pub fn len(self) -> u32 {
        self.0.u32(4)
    }

    /// Whether the list has no elements.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// Element `i`. Panics if there is none.
    #[inline]
    pub fn get(self, i: u32) -> T {
        assert!(i < self.len(), "list index out of range");
        T::of(self.0.mem().at(self.0.u32(0)).at(i.saturating_mul(T::SIZE)))
    }

    /// The elements, in order.
    pub fn iter(self) -> Iter<'a, T> {
        self.into_iter()
    }
}

/// A read view of a list of fixed length `N`.
#[derive(Clone, Copy)]
pub struct FixedList<'a, T, const N: u32>(pub View<'a>, PhantomData<T>);

impl<'a, const N: u32> FixedList<'a, u8, N> {
    /// The list's `N` bytes, borrowed from the arena.
    #[inline]
    pub fn bytes(self) -> &'a [u8] {
        self.0.mem().region(self.0.off(), N)
    }
}

impl<'a, T: Elem<'a>, const N: u32> Elem<'a> for FixedList<'a, T, N> {
    const SIZE: u32 = N * T::SIZE;
    const ALIGN: u32 = T::ALIGN;
    fn of(v: View<'a>) -> Self {
        FixedList(v, PhantomData)
    }
}

impl<'a, T: FamilyElem<'a>, const N: u32> FamilyElem<'a> for FixedList<'a, T, N> {
    type Family = FixedList<'static, T::Family, N>;
}

impl<'a, T: Elem<'a>, const N: u32> FixedList<'a, T, N> {
    /// The number of elements, `N`.
    #[inline]
    pub fn len(self) -> u32 {
        N
    }

    /// Whether `N` is 0.
    #[inline]
    pub fn is_empty(self) -> bool {
        N == 0
    }

    /// Element `i`. Panics if there is none.
    #[inline]
    pub fn get(self, i: u32) -> T {
        assert!(i < N, "list index out of range");
        T::of(self.0.at(i * T::SIZE))
    }

    /// The elements, in order.
    pub fn iter(self) -> Iter<'a, T> {
        self.into_iter()
    }
}

/// A read view of a box.
#[derive(Clone, Copy)]
pub struct Boxed<'a, T>(pub View<'a>, PhantomData<T>);

impl<'a, T: Elem<'a>> Elem<'a> for Boxed<'a, T> {
    const SIZE: u32 = 4;
    const ALIGN: u32 = 4;
    fn of(v: View<'a>) -> Self {
        Boxed(v, PhantomData)
    }
}

impl<'a, T: FamilyElem<'a>> FamilyElem<'a> for Boxed<'a, T> {
    type Family = Boxed<'static, T::Family>;
}

impl<'a, T: Elem<'a>> Boxed<'a, T> {
    /// The value that the box points to.
    #[inline]
    pub fn get(self) -> T {
        T::of(self.0.mem().at(self.0.u32(0)))
    }
}

/// A read view of an option.
#[derive(Clone, Copy)]
pub struct Opt<'a, T>(pub View<'a>, PhantomData<T>);

impl<'a, T: Elem<'a>> Elem<'a> for Opt<'a, T> {
    const SIZE: u32 = align_to(Self::PAYLOAD + T::SIZE, Self::PAYLOAD);
    const ALIGN: u32 = Self::PAYLOAD;
    fn of(v: View<'a>) -> Self {
        Opt(v, PhantomData)
    }
}

impl<'a, T: FamilyElem<'a>> FamilyElem<'a> for Opt<'a, T> {
    type Family = Opt<'static, T::Family>;
}

impl<'a, T: Elem<'a>> Opt<'a, T> {
    /// The offset of the payload.
    pub const PAYLOAD: u32 = max(1, T::ALIGN);

    /// The payload, if there is one.
    #[inline]
    pub fn get(self) -> Option<T> {
        (self.0.u8(0) != 0).then(|| T::of(self.0.at(Self::PAYLOAD)))
    }
}

/// A read view of a map entry.
#[derive(Clone, Copy)]
pub struct Pair<'a, K, V>(pub View<'a>, PhantomData<(K, V)>);

impl<'a, K: Elem<'a>, V: Elem<'a>> Pair<'a, K, V> {
    /// The offset of the value.
    pub const SECOND: u32 = align_to(K::SIZE, V::ALIGN);

    /// The key.
    #[inline]
    pub fn key(self) -> K {
        K::of(self.0)
    }

    /// The value.
    #[inline]
    pub fn value(self) -> V {
        V::of(self.0.at(Self::SECOND))
    }
}

impl<'a, K: Elem<'a>, V: Elem<'a>> Elem<'a> for Pair<'a, K, V> {
    const SIZE: u32 = align_to(Self::SECOND + V::SIZE, Self::ALIGN);
    const ALIGN: u32 = max(K::ALIGN, V::ALIGN);
    fn of(v: View<'a>) -> Self {
        Pair(v, PhantomData)
    }
}

impl<'a, K: FamilyElem<'a>, V: FamilyElem<'a>> FamilyElem<'a> for Pair<'a, K, V> {
    type Family = Pair<'static, K::Family, V::Family>;
}

/// The read view of a type that can be the key of a map. Keys have the order of [`KeyRef`].
pub trait Key<'a>: Elem<'a> {
    /// The argument of a lookup: the key, or a `&str` for a string.
    type Arg<'k>: Copy + Into<KeyRef<'k>>;

    /// The kind of the key.
    const KIND: KeyKind;
}

macro_rules! key {
    ($($t:ty => $k:ident;)*) => {$(
        impl<'a> Key<'a> for $t {
            type Arg<'k> = $t;
            const KIND: KeyKind = KeyKind::$k;
        }
    )*};
}

key! {
    bool => Bool; u8 => U8; u16 => U16; u32 => U32; u64 => U64;
    i8 => S8; i16 => S16; i32 => S32; i64 => S64; char => Char;
}

impl<'a> Key<'a> for Str<'a> {
    type Arg<'k> = &'k str;
    const KIND: KeyKind = KeyKind::String;
}

/// A read view of a map.
#[derive(Clone, Copy)]
pub struct Map<'a, K, V>(pub View<'a>, PhantomData<(K, V)>);

impl<'a, K: Elem<'a>, V: Elem<'a>> Elem<'a> for Map<'a, K, V> {
    const SIZE: u32 = 8;
    const ALIGN: u32 = 4;
    fn of(v: View<'a>) -> Self {
        Map(v, PhantomData)
    }
}

impl<'a, K: FamilyElem<'a>, V: FamilyElem<'a>> FamilyElem<'a> for Map<'a, K, V> {
    type Family = Map<'static, K::Family, V::Family>;
}

impl<'a, K: Elem<'a>, V: Elem<'a>> Map<'a, K, V> {
    /// The entries as a list.
    #[inline]
    pub fn entries(self) -> List<'a, Pair<'a, K, V>> {
        List::of(self.0)
    }

    /// The number of entries.
    #[inline]
    pub fn len(self) -> u32 {
        self.0.u32(4)
    }

    /// Whether the map has no entries.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// The entries, in ascending order of key.
    pub fn iter(self) -> Iter<'a, Pair<'a, K, V>> {
        self.entries().into_iter()
    }
}

impl<'a, K: Key<'a>, V: Elem<'a>> Map<'a, K, V> {
    /// The value of `key`, if the map has it. This is a binary search.
    pub fn get(self, key: K::Arg<'_>) -> Option<V> {
        self.find(key).ok().map(|i| self.entries().get(i).value())
    }

    /// The index of the entry of `key`, or as an error the index where it would go.
    pub fn find(self, key: K::Arg<'_>) -> Result<u32, u32> {
        K::KIND.search(self.0.mem(), self.0.u32(0), Pair::<K, V>::SIZE, self.len(), key.into())
    }
}

impl<'a, K: Elem<'a>, V: Elem<'a>> IntoIterator for Map<'a, K, V> {
    type Item = Pair<'a, K, V>;
    type IntoIter = Iter<'a, Pair<'a, K, V>>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> Str<'a> {
    /// The string. Panics if the bytes are not UTF-8.
    #[inline]
    pub fn as_str(self) -> &'a str {
        core::str::from_utf8(self.bytes()).expect("string is not UTF-8")
    }

    /// The string's length in bytes.
    #[inline]
    pub fn len(self) -> u32 {
        self.0.u32(4)
    }

    /// Whether the string has no bytes.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }
}

impl core::fmt::Display for Str<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl core::fmt::Debug for Str<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self.as_str(), f)
    }
}

impl PartialEq for Str<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.bytes() == other.bytes()
    }
}

impl Eq for Str<'_> {}

impl PartialEq<str> for Str<'_> {
    fn eq(&self, other: &str) -> bool {
        self.bytes() == other.as_bytes()
    }
}

impl PartialEq<&str> for Str<'_> {
    fn eq(&self, other: &&str) -> bool {
        self.bytes() == other.as_bytes()
    }
}

impl<'a, T: Elem<'a>> IntoIterator for List<'a, T> {
    type Item = T;
    type IntoIter = Iter<'a, T>;

    fn into_iter(self) -> Iter<'a, T> {
        Iter { next: self.0.mem().at(self.0.u32(0)), left: self.len(), elem: PhantomData }
    }
}

impl<'a, T: Elem<'a>, const N: u32> IntoIterator for FixedList<'a, T, N> {
    type Item = T;
    type IntoIter = Iter<'a, T>;

    fn into_iter(self) -> Iter<'a, T> {
        Iter { next: self.0, left: N, elem: PhantomData }
    }
}

/// The elements of a list, in order.
pub struct Iter<'a, T> {
    next: View<'a>,
    left: u32,
    elem: PhantomData<T>,
}

impl<'a, T: Elem<'a>> Iterator for Iter<'a, T> {
    type Item = T;

    #[inline]
    fn next(&mut self) -> Option<T> {
        if self.left == 0 {
            return None;
        }
        let v = T::of(self.next);
        self.next = self.next.at(T::SIZE);
        self.left -= 1;
        Some(v)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left as usize, Some(self.left as usize))
    }
}

impl<'a, T: Elem<'a>> ExactSizeIterator for Iter<'a, T> {}

impl<'a, T: Elem<'a> + core::fmt::Debug> core::fmt::Debug for List<'a, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_list().entries(*self).finish()
    }
}

impl<'a, T: Elem<'a> + core::fmt::Debug, const N: u32> core::fmt::Debug for FixedList<'a, T, N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_list().entries(*self).finish()
    }
}

impl<'a, T: Elem<'a> + core::fmt::Debug> core::fmt::Debug for Boxed<'a, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.get().fmt(f)
    }
}

impl<'a, T: Elem<'a> + core::fmt::Debug> core::fmt::Debug for Opt<'a, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.get().fmt(f)
    }
}

impl<'a, K: Elem<'a> + core::fmt::Debug, V: Elem<'a> + core::fmt::Debug> core::fmt::Debug for Pair<'a, K, V> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("").field(&self.key()).field(&self.value()).finish()
    }
}

impl<'a, K: Elem<'a> + core::fmt::Debug, V: Elem<'a> + core::fmt::Debug> core::fmt::Debug for Map<'a, K, V> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_map().entries(self.iter().map(|e| (e.key(), e.value()))).finish()
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use std::panic::catch_unwind;

    use super::*;

    #[test]
    fn offsets_never_wrap() {
        let mut mem = [0u8; 24];
        mem[..8].copy_from_slice(&[0xfc, 0xff, 0xff, 0xff, 2, 0, 0, 0]);
        mem[8..16].copy_from_slice(&[16, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        mem[16..].copy_from_slice(&7u64.to_le_bytes());
        let strs = List::<Str>::of(View::new(&mem, 0));
        let list = List::<u64>::of(View::new(&mem, 8));
        assert_eq!(list.get(0), 7);
        let end = View::new(&mem, u32::MAX - 3);
        assert!(catch_unwind(|| list.get(1 << 29)).is_err());
        assert!(catch_unwind(|| strs.iter().nth(1).map(Str::len)).is_err());
        assert!(catch_unwind(|| end.u32(8)).is_err());
        assert!(catch_unwind(|| end.u8(8)).is_err());
        assert_eq!(end.at(8).off(), u32::MAX);
    }
}
