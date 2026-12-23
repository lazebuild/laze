use core::cmp::Ordering;

use crate::formats::layout::NodeKind as Kind;
use crate::linked::u32_at;

/// The kind of the key of a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum KeyKind {
    Bool,
    S8,
    S16,
    S32,
    S64,
    U8,
    U16,
    U32,
    U64,
    Char,
    String,
}

/// A map key. Keys of one kind have the order of the entries of a map: `false` before `true`,
/// integers by value, chars by code point and strings by their bytes.
#[derive(Clone, Copy, Debug)]
pub enum KeyRef<'a> {
    /// A `bool`.
    Bool(bool),
    /// A signed integer of any size.
    Int(i64),
    /// An unsigned integer of any size.
    Uint(u64),
    /// A `char`, as its code point.
    Char(u32),
    /// The bytes of a `string`.
    Str(&'a [u8]),
}

impl KeyRef<'_> {
    /// The order of two keys of one kind. Panics if their kinds differ.
    #[inline]
    pub fn order(self, other: KeyRef<'_>) -> Ordering {
        match (self, other) {
            (KeyRef::Bool(a), KeyRef::Bool(b)) => (a as u8).cmp(&(b as u8)),
            (KeyRef::Int(a), KeyRef::Int(b)) => a.cmp(&b),
            (KeyRef::Uint(a), KeyRef::Uint(b)) => a.cmp(&b),
            (KeyRef::Char(a), KeyRef::Char(b)) => a.cmp(&b),
            (KeyRef::Str(a), KeyRef::Str(b)) => a.cmp(b),
            _ => panic!("keys of two kinds"),
        }
    }
}

macro_rules! key_ref {
    ($($t:ty => $v:ident;)*) => {$(
        impl From<$t> for KeyRef<'_> {
            #[inline]
            fn from(k: $t) -> Self {
                KeyRef::$v(k.into())
            }
        }
    )*};
}

key_ref! {
    bool => Bool; i8 => Int; i16 => Int; i32 => Int; i64 => Int;
    u8 => Uint; u16 => Uint; u32 => Uint; u64 => Uint; char => Char;
}

impl<'a> From<&'a str> for KeyRef<'a> {
    #[inline]
    fn from(k: &'a str) -> Self {
        KeyRef::Str(k.as_bytes())
    }
}

impl KeyKind {
    pub(crate) fn of(k: Kind) -> KeyKind {
        match k {
            Kind::Bool => KeyKind::Bool,
            Kind::S8 => KeyKind::S8,
            Kind::S16 => KeyKind::S16,
            Kind::S32 => KeyKind::S32,
            Kind::S64 => KeyKind::S64,
            Kind::U8 => KeyKind::U8,
            Kind::U16 => KeyKind::U16,
            Kind::U32 => KeyKind::U32,
            Kind::U64 => KeyKind::U64,
            Kind::Char => KeyKind::Char,
            Kind::String => KeyKind::String,
            _ => unreachable!("a key is a bool, integer, char or string"),
        }
    }

    #[inline(always)]
    pub(crate) fn read<'a>(self, mem: &'a [u8], b: &[u8]) -> KeyRef<'a> {
        let u16_at = || u16::from_le_bytes([b[0], b[1]]);
        let u64_at = || u64::from_le_bytes(*b.first_chunk().expect("a key's 8 bytes"));
        match self {
            KeyKind::Bool => KeyRef::Bool(b[0] != 0),
            KeyKind::S8 => KeyRef::Int(b[0] as i8 as i64),
            KeyKind::S16 => KeyRef::Int(u16_at() as i16 as i64),
            KeyKind::S32 => KeyRef::Int(u32_at(b, 0) as i32 as i64),
            KeyKind::S64 => KeyRef::Int(u64_at() as i64),
            KeyKind::U8 => KeyRef::Uint(b[0] as u64),
            KeyKind::U16 => KeyRef::Uint(u16_at() as u64),
            KeyKind::U32 => KeyRef::Uint(u32_at(b, 0) as u64),
            KeyKind::U64 => KeyRef::Uint(u64_at()),
            KeyKind::Char => KeyRef::Char(u32_at(b, 0)),
            KeyKind::String => KeyRef::Str(&mem[u32_at(b, 0) as usize..][..u32_at(b, 4) as usize]),
        }
    }

    #[inline]
    pub(crate) fn search(self, mem: &[u8], first: u32, stride: u32, n: u32, key: KeyRef<'_>) -> Result<u32, u32> {
        let (mut lo, mut hi) = (0, n);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.read(mem, &mem[first.saturating_add(mid.saturating_mul(stride)) as usize..]).order(key) {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => return Ok(mid),
            }
        }
        Err(lo)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct KeyPath {
    pub kind: KeyKind,
    pub outer: u32,
    pub offset: u32,
    pub inner: u32,
}

impl From<KeyKind> for KeyPath {
    fn from(kind: KeyKind) -> Self {
        KeyPath { kind, outer: 0, offset: 0, inner: 0 }
    }
}

impl KeyPath {
    #[inline(always)]
    pub fn read<'a>(&self, mem: &'a [u8], mut b: &'a [u8]) -> KeyRef<'a> {
        let unbox = |b: &[u8]| &mem[u32_at(b, 0) as usize..];
        for _ in 0..self.outer {
            b = unbox(b);
        }
        b = &b[self.offset as usize..];
        for _ in 0..self.inner {
            b = unbox(b);
        }
        self.kind.read(mem, b)
    }
}

pub(crate) struct Keys<'a> {
    pub mem: &'a [u8],
    pub bytes: &'a [u8],
    pub first: usize,
    pub stride: usize,
    pub path: KeyPath,
}

impl<'a> Keys<'a> {
    #[inline(always)]
    pub fn get(&self, i: u32) -> KeyRef<'a> {
        let at = self.first.wrapping_add((i as usize).wrapping_mul(self.stride));
        self.path.read(self.mem, &self.bytes[at..])
    }

    pub fn ascend(&self, n: u32) -> bool {
        (1..n).all(|i| self.get(i - 1).order(self.get(i)).is_lt())
    }

    pub fn sort(&self, words: &mut [[u8; 4]]) {
        for (i, w) in words.iter_mut().enumerate() {
            *w = (i as u32).to_le_bytes();
        }
        words.sort_unstable_by(|x, y| {
            let (i, j) = (u32::from_le_bytes(*x), u32::from_le_bytes(*y));
            self.get(i).order(self.get(j)).then(i.cmp(&j))
        });
    }

    #[cfg(feature = "json")]
    pub fn repeat(&self, words: &[[u8; 4]]) -> Option<u32> {
        let repeats = words.array_windows().filter_map(|[x, y]| {
            let (i, j) = (u32::from_le_bytes(*x), u32::from_le_bytes(*y));
            self.get(i).order(self.get(j)).is_eq().then_some(j)
        });
        repeats.min()
    }
}
