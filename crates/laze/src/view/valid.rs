use core::cmp::Ordering;
#[cfg(feature = "runtime")]
use core::convert::Infallible;

use crate::formats::layout::NodeKind as Kind;
use crate::view::*;
use crate::node::LayoutNode;
use crate::{Type, RESERVED};

/// What is wrong with bytes that are not a valid value (`spec/layout.md` Validation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    /// A region ends past the arena, or the arena is too short or too long to hold a value.
    OutOfBounds,
    /// A region starts at an offset that is not a multiple of its alignment.
    Misaligned,
    /// A region shares a byte with another, or with the reserved bytes.
    Overlap,
    /// A string, list or map has too many bytes, or an arena had no room for an allocation.
    TooLarge,
    /// A string is not UTF-8.
    BadUtf8,
    /// A bool is neither 0 nor 1.
    BadBool,
    /// A char is not a Unicode scalar value.
    BadChar,
    /// A discriminant is not the index of a case.
    BadDiscriminant,
    /// A bit past the last flag is set.
    BadFlags,
    /// A box points at nothing.
    NullBox,
    /// The keys of a map do not ascend.
    UnsortedMap,
    /// A value nests more than [`MAX_DEPTH`] levels.
    DepthLimit,
    /// A `.laze` file does not start with the header of its kind,
    /// [`COMPILED_HEADER`](crate::COMPILED_HEADER) or [`PROGRAM_HEADER`](crate::PROGRAM_HEADER).
    BadHeader,
}

impl Code {
    /// The name of the code in the specification, such as `"out_of_bounds"`.
    pub fn name(self) -> &'static str {
        match self {
            Code::OutOfBounds => "out_of_bounds",
            Code::Misaligned => "misaligned",
            Code::Overlap => "overlap",
            Code::TooLarge => "too_large",
            Code::BadUtf8 => "bad_utf8",
            Code::BadBool => "bad_bool",
            Code::BadChar => "bad_char",
            Code::BadDiscriminant => "bad_discriminant",
            Code::BadFlags => "bad_flags",
            Code::NullBox => "null_box",
            Code::UnsortedMap => "unsorted_map",
            Code::DepthLimit => "depth_limit",
            Code::BadHeader => "bad_header",
        }
    }
}

impl core::fmt::Display for Code {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.name())
    }
}

/// Why bytes are not a valid value. `spec/layout.md` Validation fixes which fault is reported, so
/// every implementation gives the same code and offset for the same bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    /// What is wrong.
    pub code: Code,
    /// The offset of the fault in the arena.
    pub offset: u32,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{} at offset {}", self.code, self.offset)
    }
}

impl core::error::Error for Error {}

/// Why a validation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidateError {
    /// The bytes are not a valid value.
    Invalid(Error),
    /// The work arena has no room for the validation. This says nothing about the value: validate
    /// it again with an arena that has a larger max.
    Arena,
}

impl ValidateError {
    /// The name of the error in the specification: a validation code such as `out_of_bounds`, or
    /// `too_large` for [`ValidateError::Arena`].
    pub fn code(self) -> &'static str {
        match self {
            ValidateError::Invalid(e) => e.code.name(),
            ValidateError::Arena => Code::TooLarge.name(),
        }
    }
}

impl From<Error> for ValidateError {
    fn from(e: Error) -> Self {
        ValidateError::Invalid(e)
    }
}

impl core::fmt::Display for ValidateError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ValidateError::Invalid(e) => write!(f, "{e}"),
            ValidateError::Arena => f.write_str("too_large: the work arena is full"),
        }
    }
}

impl core::error::Error for ValidateError {}

fn err<T>(code: Code, offset: u32) -> Result<T, ValidateError> {
    Err(ValidateError::Invalid(Error { code, offset }))
}

/// A read view of a type of a schema.
pub trait Typed {
    /// The type that the view reads.
    const TYPE: Type<'static>;
}

/// Validates the `T` at `v` as [`Type::validate`] does, and returns its view.
pub fn validate<'a, T: Elem<'a> + Typed>(work: &mut Arena, v: View<'a>) -> Result<T, ValidateError> {
    T::TYPE.validate(work, v)?;
    Ok(T::of(v))
}

#[cfg(feature = "runtime")]
pub(crate) fn text_at(v: View<'_>) -> Result<&[u8], Error> {
    let View { mem, off } = v;
    let fail = |code, offset| Err(Error { code, offset });
    if mem.len() < RESERVED as usize || mem.len() as u64 > u32::MAX as u64 {
        return fail(Code::OutOfBounds, 0);
    }
    if off % 4 != 0 {
        return fail(Code::Misaligned, off);
    }
    let end = off as u64 + 8;
    if end > mem.len() as u64 {
        return fail(Code::OutOfBounds, off);
    }
    if off < RESERVED {
        return fail(Code::Overlap, off);
    }
    let (ptr, n) = (v.u32(0), v.u32(4));
    if n as u64 > MAX_BYTES {
        return fail(Code::TooLarge, off);
    }
    if ptr as u64 + n as u64 > mem.len() as u64 {
        return fail(Code::OutOfBounds, ptr);
    }
    if n > 0 && ((ptr as u64) < end && ptr as u64 + n as u64 > off as u64 || ptr < RESERVED) {
        return fail(Code::Overlap, ptr);
    }
    let b = &mem[ptr as usize..][..n as usize];
    if !b.is_ascii() && core::str::from_utf8(b).is_err() {
        return fail(Code::BadUtf8, ptr);
    }
    Ok(b)
}

impl<'m> Type<'m> {
    /// Checks that `v.mem` holds a valid value of this type at `v.off` (`spec/layout.md`
    /// Validation), and returns the size of the value, which is the bytes of its regions.
    ///
    /// It uses at most 2 bits of the free space of `work` for each byte that the value spans, and
    /// leaves the values in `work` as they were. Keep one work arena for each thread, and validate
    /// many values with it.
    ///
    /// # Panics
    ///
    /// If a link of the schema does not resolve, which [`crate::Package::check`] rules out. No
    /// bytes in `v.mem` cause a panic.
    ///
    /// ```
    /// use laze::formats::bundle::TYPE_COMPILED;
    /// use laze::view::{Arena, View};
    ///
    /// let mut work = Arena::new();
    /// for file in [laze::formats::meta::BUNDLE, laze::formats::layout::BUNDLE] {
    ///     TYPE_COMPILED.validate(&mut work, View { mem: file, off: laze::RESERVED })?;
    /// }
    /// # Ok::<(), laze::view::ValidateError>(())
    /// ```
    pub fn validate(self, work: &mut Arena, v: View<'_>) -> Result<u64, ValidateError> {
        let mut c = Validator::new(v.mem, work.claims());
        let result = c.value(self, v.off);
        *work = c.claims.mem;
        result.map(|()| c.used.size)
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn validate_in<S: Claimed>(self, mem: &[u8], off: u32, claims: Claims<S>) -> Result<(u64, u64), ValidateError> {
        let mut v = Validator::new(mem, claims);
        v.value(self, off)?;
        Ok(v.used.measured())
    }

    /// The size of a valid value and the span of its regions, as [`Type::validate_in`] returns
    /// them.
    #[cfg(feature = "runtime")]
    pub(crate) fn measure(self, mem: &[u8], off: u32) -> (u64, u64) {
        let mut m = Measure { mem, used: Used::NONE };
        m.used.add(off, self.layout_node().size());
        let Ok(()) = walk(&mut m, self, off, off);
        m.used.measured()
    }

    /// The size of valid elements and the span of their regions, as [`Type::validate_elems_in`]
    /// returns them.
    #[cfg(feature = "runtime")]
    pub(crate) fn measure_elems(self, mem: &[u8], ptr: u32, n: u32, map: bool) -> (u64, u64) {
        let mut m = Measure { mem, used: Used::NONE };
        let e = self.deref().layout_node();
        if m.elems(e.kind(), e.size(), ptr, n) {
            let Ok(()) = walk_elems(&mut m, self, ptr, n, map);
        }
        m.used.measured()
    }

    #[cfg(feature = "runtime")]
    pub(crate) fn validate_elems_in<S: Claimed>(
        self,
        mem: &[u8],
        ptr: u32,
        n: u32,
        map: bool,
        claims: Claims<S>,
    ) -> Result<(u64, u64), ValidateError> {
        let mut v = Validator::new(mem, claims);
        v.values(self, ptr, n, map)?;
        Ok(v.used.measured())
    }
}

/// The regions of a value: their total bytes, and the start and end of the span that they are in.
struct Used {
    size: u64,
    span: (u32, u32),
}

impl Used {
    const NONE: Used = Used { size: 0, span: (u32::MAX, 0) };

    #[inline(always)]
    fn add(&mut self, off: u32, n: u32) {
        self.size += n as u64;
        if n > 0 {
            self.span = (self.span.0.min(off), self.span.1.max(off + n));
        }
    }

    #[cfg(feature = "runtime")]
    fn measured(&self) -> (u64, u64) {
        (self.size, self.span.1.saturating_sub(self.span.0) as u64)
    }
}

#[cfg(feature = "runtime")]
struct Measure<'a> {
    mem: &'a [u8],
    used: Used,
}

#[cfg(feature = "runtime")]
impl Measure<'_> {
    /// Adds the `n` elements at `ptr` of `size` bytes each. Returns whether they may hold pointers.
    fn elems(&mut self, kind: Kind, size: u32, ptr: u32, n: u32) -> bool {
        self.used.add(ptr, n * size);
        !kind.is_primitive() || kind == Kind::String
    }
}

#[cfg(feature = "runtime")]
impl<'m> Visit<'m> for Measure<'_> {
    type Error = Infallible;
    const CHECKS: bool = true;

    fn leaf(&mut self, _: Kind, _: LayoutNode<'m>, _: u32, _: u32) -> Result<(), Infallible> {
        Ok(())
    }

    fn string(&mut self, at: u32, _: u32) -> Result<(), Infallible> {
        let v = View { mem: self.mem, off: at };
        self.used.add(v.u32(0), v.u32(4));
        Ok(())
    }

    fn disc(&mut self, size: u32, _: u32, at: u32, _: u32) -> Result<u32, Infallible> {
        Ok(View { mem: self.mem, off: at }.uint(0, size) as u32)
    }

    fn pointer(&mut self, n: LayoutNode<'m>, elem: LayoutNode<'m>, at: u32, _: u32) -> Result<Region, Infallible> {
        let v = View { mem: self.mem, off: at };
        let (ptr, len) = (v.u32(0), if n.kind() == Kind::Box { 1 } else { v.u32(4) });
        Ok(self.elems(elem.kind(), elem.size(), ptr, len).then_some((ptr, ptr, len)))
    }
}

pub(crate) struct Claims<S> {
    pub(crate) mem: S,
    pub(crate) at: usize,
    pub(crate) room: usize,
}

pub(crate) trait Claimed {
    fn bytes(&mut self) -> &mut [u8];

    fn grow(&mut self, at: usize, n: usize) -> Option<usize>;
}

impl Claimed for Arena {
    #[inline]
    fn bytes(&mut self) -> &mut [u8] {
        self.free_mut()
    }

    fn grow(&mut self, at: usize, n: usize) -> Option<usize> {
        self.grow_free(at + n).then(|| self.free_len() - at)
    }
}

impl<S: Claimed> Claimed for &mut S {
    #[inline]
    fn bytes(&mut self) -> &mut [u8] {
        (**self).bytes()
    }

    fn grow(&mut self, at: usize, n: usize) -> Option<usize> {
        (**self).grow(at, n)
    }
}

pub(crate) struct Validator<'a, S> {
    mem: &'a [u8],
    pub(crate) claims: Claims<S>,
    lo: usize,
    words: usize,
    used: Used,
}

impl<'a, S: Claimed> Validator<'a, S> {
    pub(crate) fn new(mem: &'a [u8], claims: Claims<S>) -> Self {
        Validator { mem, claims, lo: 0, words: 0, used: Used::NONE }
    }

    fn check_len(&self) -> Result<(), ValidateError> {
        if self.mem.len() < RESERVED as usize || self.mem.len() as u64 > u32::MAX as u64 {
            return err(Code::OutOfBounds, 0);
        }
        Ok(())
    }

    pub(crate) fn value(&mut self, ty: Type<'_>, off: u32) -> Result<(), ValidateError> {
        self.check_len()?;
        let n = ty.layout_node();
        self.region(off, n.size(), n.align())?;
        walk(self, ty, off, off)
    }

    /// Validates `n` values of the type `ty` from `ptr`, at level 1, as the elements of a list or the
    /// entries of a map.
    #[cfg(feature = "runtime")]
    pub(crate) fn values(&mut self, ty: Type<'_>, ptr: u32, n: u32, map: bool) -> Result<(), ValidateError> {
        self.check_len()?;
        let node = ty.layout_node();
        let bytes = n as u64 * node.size() as u64;
        if bytes > MAX_BYTES {
            return err(Code::TooLarge, ptr);
        }
        self.region(ptr, bytes as u32, node.align())?;
        walk_elems(self, ty, ptr, n, map)
    }

    #[inline(always)]
    fn claim(&mut self, off: u32, n: u32) -> Result<bool, ValidateError> {
        if off < RESERVED {
            return Ok(n == 0);
        }
        if n == 0 {
            return Ok(true);
        }
        let (start, end) = (off as usize, off as usize + n as usize);
        let (first, last) = (start / 64, end.div_ceil(64));
        if (first.wrapping_sub(self.lo) >= self.words) | (last.wrapping_sub(self.lo) > self.words) {
            self.cover(first, last)?;
        }
        let at = self.claims.at + 8 * (first - self.lo);
        let bits = &mut self.claims.mem.bytes()[at..at + 8 * (last - first)];
        Ok(mark(bits, start - 64 * first, end - 64 * first))
    }

    #[cold]
    fn cover(&mut self, first: usize, last: usize) -> Result<(), ValidateError> {
        if self.words == 0 {
            self.lo = first;
        }
        let old = (self.used.span.1 as usize).div_ceil(64).saturating_sub(self.lo);
        let (mut lo, hi) = (self.lo, (self.lo + old).max(last));
        if first < lo {
            lo = first.min(lo - lo.min(old));
        }
        let (shift, mut words) = (self.lo - lo, hi - lo);
        let c = &mut self.claims;
        if 8 * words > c.room {
            let Some(room) = c.mem.grow(c.at, 8 * words) else {
                return Err(ValidateError::Arena);
            };
            c.room = room;
        }
        if shift == 0 {
            words = words.max((2 * old).min(c.room / 8));
        }
        let bits = &mut c.mem.bytes()[c.at..c.at + 8 * words];
        if shift > 0 {
            bits.copy_within(..8 * old, 8 * shift);
            bits[..8 * shift].fill(0);
        }
        bits[8 * (shift + old)..].fill(0);
        (self.lo, self.words) = (lo, words);
        Ok(())
    }

    #[inline(always)]
    fn region(&mut self, off: u32, n: u32, align: u32) -> Result<(), ValidateError> {
        if off & align.wrapping_sub(1) != 0 {
            return err(Code::Misaligned, off);
        }
        if off as u64 + n as u64 > self.mem.len() as u64 {
            return err(Code::OutOfBounds, off);
        }
        if !self.claim(off, n)? {
            return err(Code::Overlap, off);
        }
        self.used.add(off, n);
        Ok(())
    }

    pub(crate) fn zero_elsewhere(&mut self) -> bool {
        let mem = self.mem;
        let lo = (64 * self.lo).min(mem.len());
        let hi = (64 * (self.lo + self.words)).min(mem.len());
        if !is_zero(&mem[..lo]) || !is_zero(&mem[hi..]) {
            return false;
        }
        let bits = &self.claims.mem.bytes()[self.claims.at..][..8 * self.words];
        let words = bits.as_chunks::<8>().0;
        mem[lo..hi].chunks(64).zip(words).all(|(chunk, w)| nonzero(chunk) & !u64::from_le_bytes(*w) == 0)
    }

}

/// Marks bits `start` to `end` of `bits`. Returns whether none of them was marked.
#[inline(always)]
fn mark(bits: &mut [u8], start: usize, end: usize) -> bool {
    // Most regions are in one word.
    if end <= 64 {
        return mark_word(bits, 0, !0 >> (64 - (end - start)) << start);
    }
    let (mut i, mut at) = (start, 0);
    while i < end {
        let n = (64 - i % 64).min(end - i);
        if !mark_word(bits, at, !0 >> (64 - n) << (i % 64)) {
            return false;
        }
        (i, at) = (i + n, at + 8);
    }
    true
}

/// Marks the bits of `mask` in the word at `at`. Returns whether none of them was marked.
#[inline(always)]
fn mark_word(bits: &mut [u8], at: usize, mask: u64) -> bool {
    let (word, mut b) = (&mut bits[at..at + 8], [0; 8]);
    b.copy_from_slice(word);
    let w = u64::from_le_bytes(b);
    word.copy_from_slice(&(w | mask).to_le_bytes());
    w & mask == 0
}

#[inline(always)]
fn case(mem: &[u8], at: u32, size: u32, cases: u32) -> Result<u32, ValidateError> {
    let d = View { mem, off: at }.uint(0, size) as u32;
    if d >= cases {
        return err(Code::BadDiscriminant, at);
    }
    Ok(d)
}

fn is_zero(b: &[u8]) -> bool {
    let (words, rest) = b.as_chunks::<8>();
    words.iter().all(|w| u64::from_ne_bytes(*w) == 0) && rest.iter().all(|&x| x == 0)
}

fn nonzero(chunk: &[u8]) -> u64 {
    const LOW7: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let mut mask = 0;
    for (k, w) in chunk.chunks(8).enumerate() {
        let mut b = [0; 8];
        b[..w.len()].copy_from_slice(w);
        let x = u64::from_le_bytes(b);
        let high = (((x & LOW7) + LOW7) | x) & !LOW7;
        mask |= ((high >> 7).wrapping_mul(0x0102_0408_1020_4080) >> 56) << (8 * k);
    }
    mask
}

impl<'m, S: Claimed> Visit<'m> for Validator<'_, S> {
    type Error = ValidateError;
    const CHECKS: bool = true;

    #[inline]
    fn leaf(&mut self, kind: Kind, n: LayoutNode<'m>, at: u32, _: u32) -> Result<(), ValidateError> {
        let v = View { mem: self.mem, off: at };
        let (ok, code) = match kind {
            Kind::Bool => (v.u8(0) <= 1, Code::BadBool),
            Kind::Char => (char::from_u32(v.u32(0)).is_some(), Code::BadChar),
            Kind::Enum => return case(self.mem, at, n.size(), n.len()).map(|_| ()),
            Kind::Flags => (v.uint(0, n.size()) >> n.len() == 0, Code::BadFlags),
            _ => return Ok(()),
        };
        if !ok {
            return err(code, at);
        }
        Ok(())
    }

    #[inline]
    fn string(&mut self, at: u32, _: u32) -> Result<(), ValidateError> {
        let v = View { mem: self.mem, off: at };
        let (ptr, n) = (v.u32(0), v.u32(4));
        if n as u64 > MAX_BYTES {
            return err(Code::TooLarge, at);
        }
        self.region(ptr, n, 1)?;
        let b = &self.mem[ptr as usize..][..n as usize];
        if !b.is_ascii() && core::str::from_utf8(b).is_err() {
            return err(Code::BadUtf8, ptr);
        }
        Ok(())
    }

    #[inline]
    fn disc(&mut self, size: u32, cases: u32, at: u32, _: u32) -> Result<u32, ValidateError> {
        case(self.mem, at, size, cases)
    }

    #[inline]
    fn pointer(&mut self, n: LayoutNode<'m>, elem: LayoutNode<'m>, at: u32, _: u32) -> Result<Region, ValidateError> {
        let v = View { mem: self.mem, off: at };
        let ptr = v.u32(0);
        if matches!(n.kind(), Kind::Box) {
            if ptr == 0 {
                return err(Code::NullBox, at);
            }
            self.region(ptr, elem.size(), elem.align())?;
            return Ok(Some((ptr, ptr, 1)));
        }
        let len = v.u32(4);
        let bytes = len as u64 * elem.size() as u64;
        if bytes > MAX_BYTES {
            return err(Code::TooLarge, at);
        }
        self.region(ptr, bytes as u32, elem.align())?;
        Ok(Some((ptr, ptr, len)))
    }

    #[inline(never)]
    fn order(&mut self, key: LayoutNode<'m>, prev: u32, at: u32) -> Result<(), ValidateError> {
        let (kind, mem) = (KeyKind::of(key.kind()), self.mem);
        match kind.read(mem, &mem[prev as usize..]).order(kind.read(mem, &mem[at as usize..])) {
            Ordering::Less => Ok(()),
            _ => err(Code::UnsortedMap, at),
        }
    }

    fn depth_limit(&mut self, at: u32) -> ValidateError {
        ValidateError::Invalid(Error { code: Code::DepthLimit, offset: at })
    }
}

#[cfg(all(test, feature = "compile"))]
mod tests {
    use super::*;

    fn validate(t: Type<'_>, mem: &[u8], off: u32) -> Result<(), Error> {
        t.validate(&mut Arena::new(), View { mem, off }).map(drop).map_err(|e| match e {
            ValidateError::Invalid(e) => e,
            ValidateError::Arena => panic!("a work arena without a maximum"),
        })
    }

    fn model(decls: &str) -> crate::Package<'static> {
        let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:case",{decls}}}"#);
        crate::schemas::leak_link(doc.as_bytes())
    }

    fn code(r: Result<(), Error>) -> Option<(&'static str, u32)> {
        r.err().map(|e| (e.code.name(), e.offset))
    }

    fn buf(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    #[cfg(feature = "runtime")]
    #[test]
    fn text_at_validates_as_a_string() {
        let t = model(r#""s": "string""#).get("s").unwrap();
        for off in [0, 4, 8, 10, 12, 16] {
            for len in [0, 4, 8, 12, 16, 20, 24, 28] {
                for ptr in 0..30 {
                    for n in [0, 1, 4, 8, 9, 30, 1 << 28] {
                        let mut mem = buf(&[0; 8]);
                        mem[off..][..8].copy_from_slice(&buf(&[ptr, n]));
                        mem[24..].copy_from_slice(&buf(&[0x6869, 0xff]));
                        mem.resize(len, b'a');
                        let v = View { mem: &mem, off: off as u32 };
                        let want = validate(t, &mem, v.off);
                        assert_eq!(text_at(v).map(drop), want, "off {off} len {len} ptr {ptr} n {n}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_valid_value_measures_as_it_validates() {
        let (t, mem) = (crate::formats::bundle::Compiled::TYPE, crate::formats::meta::BUNDLE);
        let mut work = Arena::new();
        assert_eq!(Ok(t.measure(mem, RESERVED)), t.validate_in(mem, RESERVED, work.claims()));
    }

    #[test]
    fn work_arena() {
        let (t, mem) = (crate::formats::bundle::Compiled::TYPE, crate::formats::meta::BUNDLE);
        let mut work = Arena::new();
        work.push_raw(b"kept", 1).unwrap();
        work.push_top(4).unwrap();
        let (values, top) = (work.as_bytes().to_vec(), work.top_len());
        assert_eq!(t.validate(&mut work, View { mem, off: RESERVED }), Ok(t.measure(mem, RESERVED).0));
        assert_eq!((work.as_bytes(), work.top_len()), (&values[..], top));

        let mut small = Arena::with_max(64);
        assert_eq!(t.validate(&mut small, View { mem, off: RESERVED }), Err(ValidateError::Arena));
        assert_eq!(small.len(), RESERVED);
    }

    #[test]
    fn primitives() {
        let m = model(r#""b":"bool","c":"char","st":"string""#);
        let (b, c, st) = (m.get("b").unwrap(), m.get("c").unwrap(), m.get("st").unwrap());
        assert_eq!(code(validate(b, &[0; 4], 0)), Some(("out_of_bounds", 0)));
        assert_eq!(code(validate(b, &[0; 9], 8)), None);
        assert_eq!(code(validate(b, &[0, 0, 0, 0, 0, 0, 0, 0, 2], 8)), Some(("bad_bool", 8)));
        assert_eq!(code(validate(b, &[0; 9], 0)), Some(("overlap", 0)));
        assert_eq!(code(validate(b, &[0; 9], 9)), Some(("out_of_bounds", 9)));
        assert_eq!(code(validate(b, &[0; 9], u32::MAX)), Some(("out_of_bounds", u32::MAX)));
        assert_eq!(code(validate(c, &buf(&[0, 0, 0xD800]), 8)), Some(("bad_char", 8)));
        assert_eq!(code(validate(c, &buf(&[0, 0, 0x10FFFF]), 9)), Some(("misaligned", 9)));
        assert_eq!(code(validate(c, &buf(&[0, 0, 0x10FFFF]), 8)), None);

        let mut b2 = buf(&[0, 0, 16, 2, 0]);
        b2[16] = b'h';
        b2[17] = b'i';
        assert_eq!(code(validate(st, &b2, 8)), None);
        b2[17] = 0xFF;
        assert_eq!(code(validate(st, &b2, 8)), Some(("bad_utf8", 16)));
        assert_eq!(code(validate(st, &buf(&[0, 0, 16, MAX_BYTES as u32 + 1, 0]), 8)), Some(("too_large", 8)));
        assert_eq!(code(validate(st, &buf(&[0, 0, u32::MAX, 2]), 8)), Some(("out_of_bounds", u32::MAX)));
        assert_eq!(code(validate(st, &buf(&[0, 0, 4, 2]), 8)), Some(("overlap", 4)));
    }

    #[test]
    fn lists() {
        let m = model(
            r#""lu":{"$type":"list","of":"u32"},"lb":{"$type":"list","of":"bool"},
                "fixed":{"$type":"list","of":"bool","len":3}"#,
        );
        let (lu, lb, fixed) = (m.get("lu").unwrap(), m.get("lb").unwrap(), m.get("fixed").unwrap());

        assert_eq!(code(validate(lu, &buf(&[0, 0, 16, 2, 7, 9]), 8)), None);
        assert_eq!(code(validate(lu, &buf(&[0, 0, 16, u32::MAX]), 8)), Some(("too_large", 8)));
        assert_eq!(code(validate(lu, &buf(&[0, 0, 18, 1, 0, 0]), 8)), Some(("misaligned", 18)));
        assert_eq!(code(validate(lb, &buf(&[0, 0, 16, 2, 0x0201]), 8)), Some(("bad_bool", 17)));
        assert_eq!(code(validate(fixed, &[0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 5], 8)), Some(("bad_bool", 10)));
    }

    #[test]
    fn records_variants_flags() {
        let flags = |n: usize| (0..n).map(|i| format!(r#""f{i}""#)).collect::<Vec<_>>().join(",");
        let m = model(&format!(
            r#""rec":{{"$type":"record","a":"bool","b":"char"}},"var":{{"$type":"variant","x":null,"y":"char"}},
                "fl":{{"$type":"flags","flags":[{}]}},"fl32":{{"$type":"flags","flags":[{}]}}"#,
            flags(9),
            flags(32)
        ));
        let rec = m.get("rec").unwrap();
        assert_eq!(code(validate(rec, &buf(&[0, 0, 1, 0xDFFF]), 8)), Some(("bad_char", 12)));
        assert_eq!(code(validate(rec, &buf(&[0, 0, 2, 0xDFFF]), 8)), Some(("bad_bool", 8)));

        let var = m.get("var").unwrap();
        assert_eq!((var.node().disc_size(), var.node().payload_offset()), (1, 4));
        assert_eq!(code(validate(var, &buf(&[0, 0, 0, 0xD800]), 8)), None);
        assert_eq!(code(validate(var, &buf(&[0, 0, 1, 0xD800]), 8)), Some(("bad_char", 12)));
        assert_eq!(code(validate(var, &buf(&[0, 0, 2, 0]), 8)), Some(("bad_discriminant", 8)));

        let fl = m.get("fl").unwrap();
        assert_eq!(code(validate(fl, &buf(&[0, 0, 0x1FF]), 8)), None);
        assert_eq!(code(validate(fl, &buf(&[0, 0, 0x200]), 8)), Some(("bad_flags", 8)));
        let fl32 = m.get("fl32").unwrap();
        assert_eq!(code(validate(fl32, &buf(&[0, 0, u32::MAX]), 8)), None);
    }

    #[test]
    fn window() {
        let m = model(r#""rec":{"$type":"record","a":"string","b":"string","c":"string"}"#);
        let rec = m.get("rec").unwrap();
        let mut words = vec![0u32; 2064 / 4];
        words[1024 / 4..1024 / 4 + 6].copy_from_slice(&[2048, 4, 16, 4, 2050, 2]);
        assert_eq!(code(validate(rec, &buf(&words), 1024)), Some(("overlap", 2050)));
        words[1024 / 4 + 4] = 2056;
        assert_eq!(code(validate(rec, &buf(&words), 1024)), None);
    }

    #[test]
    fn overlap_past_the_first_word() {
        let m = model(r#""rec":{"$type":"record","a":"string","b":"string"}"#);
        let rec = m.get("rec").unwrap();
        let mut words = vec![0u32; 192 / 4];
        words[2..6].copy_from_slice(&[128, 4, 100, 28]);
        assert_eq!(code(validate(rec, &buf(&words), 8)), None);
        words[5] = 29;
        assert_eq!(code(validate(rec, &buf(&words), 8)), Some(("overlap", 100)));
    }

    #[test]
    fn window_needs_two_bits_a_byte() {
        let m = model(r#""t":{"$type":"list","of":"string","len":5}"#);
        let mut words = vec![0u32; 13 * 16];
        for (i, block) in [9, 10, 11, 12, 7].into_iter().enumerate() {
            words[8 * 16 + 2 * i..][..2].copy_from_slice(&[64 * block, 64]);
        }
        let mut work = Arena::with_max(RESERVED + 6 * 64 / 4);
        work.alloc_raw(6 * 64 / 4, 1).unwrap();
        work.clear();
        assert_eq!(m.get("t").unwrap().validate(&mut work, View { mem: &buf(&words), off: 8 * 64 }), Ok(40 + 5 * 64));
    }

    #[test]
    fn wide_enum() {
        let labels: Vec<String> = (0..65536).map(|i| format!("\"e{i}\"")).collect();
        let m = model(&format!(r#""t":{{"$type":"enum","cases":[{}]}}"#, labels.join(",")));
        let t = m.get("t").unwrap();
        assert_eq!(t.node().disc_size(), 2);
        assert_eq!(code(validate(t, &buf(&[0, 0, 65535]), 8)), None);
    }

    #[test]
    fn boxes() {
        let m = model(r#""bx":{"$type":"box","of":"char"},"opt":{"$type":"option","of":{"$type":"box","of":"char"}}"#);
        let (bx, opt) = (m.get("bx").unwrap(), m.get("opt").unwrap());
        assert_eq!(opt.node().size(), 8);
        assert_eq!(code(validate(bx, &buf(&[0, 0, 0]), 8)), Some(("null_box", 8)));
        assert_eq!(code(validate(bx, &buf(&[0, 0, 12, 0x41]), 8)), None);
        assert_eq!(code(validate(bx, &buf(&[0, 0, 8]), 8)), Some(("overlap", 8)));
        assert_eq!(code(validate(opt, &buf(&[0, 0, 0, 0]), 8)), None);
        assert_eq!(code(validate(opt, &buf(&[0, 0, 2, 0]), 8)), Some(("bad_discriminant", 8)));
        assert_eq!(code(validate(opt, &buf(&[0, 0, 1, 16, 0xD800]), 8)), Some(("bad_char", 16)));
        assert_eq!(code(validate(opt, &buf(&[0, 0, 1, 17, 0, 0]), 8)), Some(("misaligned", 17)));
    }

    #[test]
    fn long_chain() {
        let m = model(r#""bx":{"$type":"box","of":{"$type":"option","of":"bx"}}"#);
        let bx = m.get("bx").unwrap();
        let mut words = vec![0, 0, 12];
        for i in 0..10_000 {
            words.extend([1, (20 + i * 8) as u32]);
        }
        words.extend([0, 0]);
        let b = buf(&words);
        let r = std::thread::Builder::new().stack_size(64 << 10).spawn(move || code(validate(bx, &b, 8))).unwrap();
        assert_eq!(r.join().unwrap(), None);
    }

    #[test]
    fn deep_linked_list() {
        let m =
            model(r#""node":{"$type":"record","v":"u32","next":{"$type":"option","of":{"$type":"box","of":"node"}}}"#);
        let node = m.get("node").unwrap();
        let chain = |n: usize| {
            let mut words = vec![0, 0];
            for i in 0..n {
                words.extend(if i + 1 < n { [0, 1, (8 + (i + 1) * 12) as u32] } else { [0, 0, 0] });
            }
            buf(&words)
        };
        assert_eq!(code(validate(node, &chain(MAX_DEPTH as usize), 8)), None);
        let e = (8 + MAX_DEPTH as usize * 12) as u32;
        assert_eq!(code(validate(node, &chain(MAX_DEPTH as usize + 4), 8)), Some(("depth_limit", e)));
    }

    #[test]
    fn deep_fixed_lists() {
        let decls = |n: usize| -> String {
            let decl = |i: usize| {
                let of = if i + 1 == n { "bool".to_string() } else { format!("a{}", i + 1) };
                format!(r#""a{i}":{{"$type":"list","of":"{of}","len":1}}"#)
            };
            (0..n).map(decl).collect::<Vec<_>>().join(",")
        };
        let t = model(&decls(MAX_DEPTH as usize)).get("a0").unwrap();
        assert_eq!(t.node().height() as u32, MAX_DEPTH);
        assert_eq!(code(validate(t, &[0, 0, 0, 0, 0, 0, 0, 0, 2], 8)), Some(("bad_bool", 8)));
        let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:case",{}}}"#, decls(MAX_DEPTH as usize + 1));
        let mut a = Arena::new();
        let doc = crate::json::decode(crate::formats::meta::TYPE_SCHEMA, doc.as_bytes(), &mut a).map(|off| -> crate::formats::meta::SchemaRef { a.ref_at(off) }).unwrap();
        let e = crate::common::loader::build(&[a.get(doc)], &[]).unwrap_err();
        assert!(e.to_string().contains("uninhabited"), "{e}");
    }

    #[test]
    fn deep_lists() {
        let m = model(r#""t":{"$type":"list","of":"t"}"#);
        let l = m.get("t").unwrap();
        let mut words = vec![0, 0];
        for i in 0..(MAX_DEPTH as usize) + 4 {
            words.extend([((i + 2) * 8) as u32, 1]);
        }
        let e = validate(l, &buf(&words), 8).unwrap_err();
        assert_eq!(e.code, Code::DepthLimit);
        assert_eq!(e.offset, (((MAX_DEPTH as usize) + 1) * 8) as u32);
    }
}
