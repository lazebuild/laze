//! Decodes and encodes values as JSON (`spec/json.md`), for any [`Type`].
//!
//! - [`decode`] reads text in memory, and [`decode_from`] reads it from a [`Source`].
//! - [`encode`] appends compact JSON to a `Vec<u8>`, and [`encode_to`] writes it to a [`Sink`].
//!
//! An [`Error`] has the byte offset of the value at fault. [`decode_pointer`] and
//! [`encode_pointer`] turn it into an RFC 6901 pointer.
//!
//! The codec keeps no state. Reuse the arenas, and neither a decode nor an encode allocates once
//! they have grown. `docs/json-codec.md` describes the design.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write as _};
use core::num::ParseFloatError;
use core::str::FromStr;

use crate::formats::layout::NodeKind as Kind;
use crate::link::{Sink, Source};
use crate::view::Lease;
use crate::view::{Arena, KeyRef, Keys, Staged, Str, View, MAX_BYTES, MAX_DEPTH};

mod base64;
mod node;

use node::Schemas;
use crate::linked::{u32_at, Ty};
use crate::node::LayoutNode;
use crate::Type;

const SAFE_MAX: u64 = (1 << 53) - 1;

const NAN64: u64 = 0x7ff8_0000_0000_0000;
const NAN32: u32 = 0x7fc0_0000;

const NONE: u32 = u32::MAX;

/// The size at which the window of [`decode_from`] starts. It grows only to hold text that the
/// decoder reads again.
const WINDOW: usize = 1 << 14;

/// The most bytes that [`encode_to`] writes at once.
const PIECE: usize = 1 << 12;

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

/// What is wrong with JSON text or with a value (`spec/json.md` Errors).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Code {
    /// The input is not JSON, or has text after the value.
    Syntax = 1,
    /// A string is not UTF-8, or has an escape for half of a surrogate pair.
    BadUtf8,
    /// The input, a string, a list or the arena is larger than it may be.
    TooLarge,
    /// The value has a JSON type that the schema type does not take.
    WrongType,
    /// A tuple, a list of fixed length or the object of a variant has the wrong number of items, or
    /// a `char` is not one character.
    WrongLength,
    /// A number does not fit its type.
    OutOfRange,
    /// An object has a key twice.
    DuplicateKey,
    /// A list of flags has a flag twice.
    DuplicateFlag,
    /// A record has no field of this name.
    UnknownKey,
    /// A variant or enum has no case of this name, or flags no flag.
    UnknownCase,
    /// An object lacks its tag, or a field that is not an option.
    MissingField,
    /// A key of a map is not the text of a value of the key type.
    BadKey,
    /// No JSON text decodes to the value.
    Unrepresentable,
    /// A string is not base64 text in the alphabet of the list.
    BadBase64,
    /// The value nests more than [`MAX_DEPTH`] levels.
    DepthLimit,
    /// The source refused a read, or the sink a write.
    Refused,
}

impl Code {
    /// The name of the code in the specification, such as `"wrong_type"`.
    pub fn name(self) -> &'static str {
        match self {
            Code::Syntax => "syntax",
            Code::BadUtf8 => "bad_utf8",
            Code::TooLarge => "too_large",
            Code::WrongType => "wrong_type",
            Code::WrongLength => "wrong_length",
            Code::OutOfRange => "out_of_range",
            Code::DuplicateKey => "duplicate_key",
            Code::DuplicateFlag => "duplicate_flag",
            Code::UnknownKey => "unknown_key",
            Code::UnknownCase => "unknown_case",
            Code::MissingField => "missing_field",
            Code::BadKey => "bad_key",
            Code::Unrepresentable => "unrepresentable",
            Code::BadBase64 => "bad_base64",
            Code::DepthLimit => "depth_limit",
            Code::Refused => "refused",
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Why a value does not decode or encode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Error {
    /// What is wrong.
    pub code: Code,
    /// The byte offset of the value at fault, in the text that a decode read or an encode wrote.
    pub offset: u32,
}

impl Error {
    fn new(code: Code, offset: u32) -> Self {
        Error { code, offset }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.code, self.offset)
    }
}

impl core::error::Error for Error {}

/// Decodes the JSON `text` as a value of `ty` in `arena`, and returns the offset of the value. On
/// failure the values in the arena stay as they were.
///
/// A short text can decode to a much larger value, such as `{}` to a record of many options. For
/// text that you do not trust, set a max with [`Arena::with_max`]. A larger value fails with
/// [`Code::TooLarge`].
///
/// You can call this while a [`Builder`](crate::view::Builder) of the arena is open, as if it were
/// a nested builder.
pub fn decode(ty: Type<'_>, text: &[u8], arena: &mut Arena) -> Result<u32, Error> {
    if u32::try_from(text.len()).is_err() {
        return Err(Error::new(Code::TooLarge, 0));
    }
    decode_inside(ty, 0, Whole(text), arena)
}

/// Decodes the JSON that `text` reads, with the result that [`decode`] has for the same text.
///
/// The text passes through a window in `work`, which is 16 KiB at first. The window grows only for
/// a longer token, or for the object of a tagged variant whose tag is not the first member. The
/// maxes of `arena` and `work` bound the memory of a decode, whatever the length of the text.
///
/// Fails with [`Code::TooLarge`] if `work` has no room for the window, and with [`Code::Refused`]
/// if `text` refuses a read.
pub fn decode_from(work: &mut Arena, ty: Type<'_>, text: &mut dyn Source, arena: &mut Arena) -> Result<u32, Error> {
    decode_inside(ty, 0, Streamed::new(text, work), arena)
}

pub(crate) fn decode_inside<I: Input>(ty: Type<'_>, level: u32, input: I, arena: &mut Arena) -> Result<u32, Error> {
    let (len, top) = (arena.len(), arena.top_len());
    let schemas = Schemas(ty.schemas);
    let root = schemas.at(ty.schema, ty.index);
    let mut run = Run { schemas, input, look: NONE, key: NONE, pos: 0, arena: &mut *arena, fr: Frame::default(), depth: 0, level };
    run.input.fill(0);
    let r = run.run(root);
    let r = match run.input.failed() {
        Some(e) => Err(e),
        None => r,
    };
    drop(run);
    if r.is_err() {
        arena.truncate(len);
    }
    arena.truncate_top(top);
    r
}

/// Appends the valid value of `ty` at `v` to `text` as compact JSON. On failure `text` stays as it
/// was.
///
/// A value that no JSON text decodes to, such as one of a trusted type, fails with
/// [`Code::Unrepresentable`].
///
/// It uses `work` only for a list of entries whose keys are not in ascending order, to look for a
/// repeated key. That takes 4 bytes for each entry, and fails with [`Code::TooLarge`] if `work` has
/// no room.
pub fn encode(work: &mut Arena, ty: Type<'_>, v: View<'_>, text: &mut Vec<u8>) -> Result<(), Error> {
    let len = text.len();
    let r = emit(ty, v.mem, v.off, &mut Appended { out: text, start: len, work });
    if r.is_err() {
        text.truncate(len);
    }
    r
}

/// Writes the valid value of `ty` at `v` to `text`, with the result that [`encode`] has. It writes
/// at most 4 KiB at once. If it fails, discard what it wrote.
///
/// Fails with [`Code::Refused`] if `text` refuses a write, and with [`Code::TooLarge`] if `work`
/// has no room for 4 KiB and for what [`encode`] needs.
pub fn encode_to(work: &mut Arena, ty: Type<'_>, v: View<'_>, text: &mut dyn Sink) -> Result<(), Error> {
    let mut work = work.lease();
    if !work.grow(PIECE) {
        return Err(Error::new(Code::TooLarge, 0));
    }
    let mut out = Pieces { at: work.lo, flushed: 0, last: None, text, refused: None, work };
    let r = emit(ty, v.mem, v.off, &mut out);
    out.flush();
    match out.refused {
        Some(at) => Err(Error::new(Code::Refused, at as u32)),
        None => r,
    }
}

fn scratch_in<R>(work: &mut Arena, n: usize, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
    work.grow_free(n).then(|| f(&mut work.free_mut()[..n]))
}

/// The output of [`encode`], which starts at `start` of `out`.
struct Appended<'o, 'w> {
    out: &'o mut Vec<u8>,
    start: usize,
    work: &'w mut Arena,
}

impl Output for Appended<'_, '_> {
    #[inline(always)]
    fn put(&mut self, b: &[u8]) {
        self.out.extend_from_slice(b);
    }

    fn written(&self) -> u64 {
        (self.out.len() - self.start) as u64
    }

    fn last_byte(&self) -> Option<u8> {
        self.out[self.start..].last().copied()
    }

    fn scratch<R>(&mut self, n: usize, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        scratch_in(self.work, n, f)
    }
}

/// The output of [`encode_to`]. After the sink refuses a piece it writes no more, and `refused`
/// holds where that piece started.
struct Pieces<'s, 'w> {
    /// Where the next byte goes in the buffer of the work arena. The piece starts at the start of
    /// the free space.
    at: usize,
    flushed: u64,
    last: Option<u8>,
    text: &'s mut dyn Sink,
    refused: Option<u64>,
    work: Lease<'w>,
}

impl Pieces<'_, '_> {
    /// Writes bytes that do not fit in the current piece.
    #[cold]
    fn put_cut(&mut self, mut b: &[u8]) {
        let end = self.work.lo + PIECE;
        while !b.is_empty() {
            if self.at == end {
                self.flush();
            }
            let n = b.len().min(end - self.at);
            self.work.buf[self.at..self.at + n].copy_from_slice(&b[..n]);
            (self.at, b) = (self.at + n, &b[n..]);
        }
    }

    fn flush(&mut self) {
        let lo = self.work.lo;
        if self.at > lo {
            self.last = Some(self.work.buf[self.at - 1]);
        }
        if self.at > lo && self.refused.is_none() && self.text.write(&self.work.buf[lo..self.at]).is_err() {
            self.refused = Some(self.flushed);
        }
        self.flushed += (self.at - lo) as u64;
        self.at = lo;
    }
}

impl Output for Pieces<'_, '_> {
    #[inline(always)]
    fn put(&mut self, b: &[u8]) {
        let at = self.at + b.len();
        if at > self.work.lo + PIECE {
            return self.put_cut(b);
        }
        self.work.buf[self.at..at].copy_from_slice(b);
        self.at = at;
    }

    fn written(&self) -> u64 {
        self.flushed + (self.at - self.work.lo) as u64
    }

    fn last_byte(&self) -> Option<u8> {
        match self.at > self.work.lo {
            true => Some(self.work.buf[self.at - 1]),
            false => self.last,
        }
    }

    fn scratch<R>(&mut self, n: usize, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        let at = self.work.lo + PIECE;
        self.work.grow(PIECE + n).then(|| f(&mut self.work.buf[at..at + n]))
    }
}

/// Appends the RFC 6901 pointer of `e` to `out`, where [`encode`] or [`encode_to`] returned `e` for
/// this value with a work arena of the same max. `e` is not [`Code::Refused`].
///
/// This encodes the value again up to the error, into a new buffer.
pub fn encode_pointer(work: &mut Arena, ty: Type<'_>, v: View<'_>, e: Error, out: &mut Vec<u8>) {
    let mut text = Vec::new();
    let r = emit(ty, v.mem, v.off, &mut Appended { out: &mut text, start: 0, work });
    assert_eq!(r, Err(e), "encode is deterministic");
    decode_pointer(&text, e, out);
}

pub(crate) fn emit(ty: Type<'_>, mem: &[u8], off: u32, out: &mut impl Output) -> Result<(), Error> {
    let mut frames = Frames { near: [EncFrame::default(); NEAR], far: None };
    let schemas = Schemas(ty.schemas);
    let root = schemas.at(ty.schema, ty.index);
    Emit { schemas, mem, start: out.written(), out, frames: &mut frames, depth: 0 }.run(root, off)
}

pub(crate) trait Output {
    fn put(&mut self, b: &[u8]);
    fn written(&self) -> u64;
    fn last_byte(&self) -> Option<u8>;
    fn scratch<R>(&mut self, n: usize, f: impl FnOnce(&mut [u8]) -> R) -> Option<R>;
}

#[derive(Clone, Copy)]
enum Seg {
    None,
    Key(u32),
    Index(u32),
}

/// Appends the RFC 6901 pointer of `e` to `out`, where [`decode`] returned `e` for `text`.
///
/// # Panics
///
/// If `text` is not the text of the decode, up to the offset of the error.
pub fn decode_pointer(text: &[u8], e: Error, out: &mut Vec<u8>) {
    let text = &text[..(e.offset as usize).min(text.len())];
    let mut stack = [(Seg::None, 0u32, false); MAX_DEPTH as usize];
    let (mut depth, mut pending, mut key, mut want_key) = (0, Seg::None, Seg::None, false);
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        i += 1;
        match c {
            b'[' | b'{' => {
                assert!(depth < stack.len(), "json::decode_pointer: text decoding did not read");
                stack[depth] = (pending, 0, c == b'{');
                depth += 1;
                pending = if c == b'[' { Seg::Index(0) } else { Seg::None };
                want_key = c == b'{';
            }
            b']' | b'}' => {
                assert!(depth > 0, "json::decode_pointer: text decoding did not read");
                depth -= 1;
                pending = Seg::None;
            }
            b',' => {
                assert!(depth > 0, "json::decode_pointer: text decoding did not read");
                let top = &mut stack[depth - 1];
                top.1 += 1;
                pending = if top.2 { Seg::None } else { Seg::Index(top.1) };
                want_key = top.2;
            }
            b':' => pending = key,
            b'"' => {
                let end = string_end(text, i);
                if want_key {
                    (key, want_key) = (Seg::Key(i as u32), false);
                } else if end < text.len() {
                    pending = Seg::None;
                }
                i = end + 1;
            }
            b' ' | b'\t' | b'\n' | b'\r' => {}
            _ => {
                while i < text.len() && !b",]} \t\n\r".contains(&text[i]) {
                    i += 1;
                }
                let cut = c != b't' && c != b'f' && c != b'n' && b"-+.eE".contains(&text[i - 1]);
                if i < text.len() || !cut {
                    pending = Seg::None;
                }
            }
        }
    }
    for &(s, _, _) in &stack[..depth] {
        segment(text, s, out);
    }
    segment(text, pending, out);
}

/// The index of the quote that ends a string whose bytes start at `i`. Without one it is where a
/// scan of more text continues: `text.len()`, or one past it if the last byte is a backslash.
fn string_end(text: &[u8], mut i: usize) -> usize {
    while i < text.len() {
        match text[i] {
            b'\\' => i += 2,
            b'"' => return i,
            _ => i += 1,
        }
    }
    i
}

fn segment(text: &[u8], s: Seg, out: &mut Vec<u8>) {
    match s {
        Seg::None => {}
        Seg::Index(n) => {
            out.push(b'/');
            out.extend_from_slice(itoa(&mut [0; 21], false, n as u64));
        }
        Seg::Key(a) => {
            out.push(b'/');
            let _ = unquote(text, 0, a - 1, &mut PointerSink(out));
        }
    }
}

/// Where [`unquote`] writes the bytes of a string.
trait Append {
    fn append(&mut self, b: &[u8]) -> Result<(), Code>;
}

struct ArenaSink<'a> {
    arena: &'a mut Arena,
    len: u32,
}

impl Append for ArenaSink<'_> {
    fn append(&mut self, b: &[u8]) -> Result<(), Code> {
        let n = self.len as u64 + b.len() as u64;
        if n > MAX_BYTES {
            return Err(Code::TooLarge);
        }
        self.arena.push_raw(b, 1).map_err(|_| Code::TooLarge)?;
        self.len = n as u32;
        Ok(())
    }
}

struct TopSink<'a> {
    item: &'a mut [u8],
    len: u32,
}

impl Append for TopSink<'_> {
    fn append(&mut self, b: &[u8]) -> Result<(), Code> {
        self.item[self.len as usize..][..b.len()].copy_from_slice(b);
        self.len += b.len() as u32;
        Ok(())
    }
}

struct Discard;

impl Append for Discard {
    fn append(&mut self, _: &[u8]) -> Result<(), Code> {
        Ok(())
    }
}

struct PointerSink<'a>(&'a mut Vec<u8>);

impl Append for PointerSink<'_> {
    fn append(&mut self, b: &[u8]) -> Result<(), Code> {
        for &c in b {
            match c {
                b'~' => self.0.extend_from_slice(b"~0"),
                b'/' => self.0.extend_from_slice(b"~1"),
                c => self.0.push(c),
            }
        }
        Ok(())
    }
}

fn plain_run(s: &[u8]) -> usize {
    const ONES: u64 = 0x0101_0101_0101_0101;
    let mut i = 0;
    while let Some(w) = s.get(i..i + 8) {
        let w = u64::from_le_bytes(w.try_into().unwrap());
        let (q, b) = (w ^ (ONES * b'"' as u64), w ^ (ONES * b'\\' as u64));
        let hit = (q.wrapping_sub(ONES) & !q) | (b.wrapping_sub(ONES) & !b) | (w.wrapping_sub(ONES * 0x20) & !w);
        if hit & (ONES << 7) != 0 {
            break;
        }
        i += 8;
    }
    while i < s.len() && s[i] >= 0x20 && s[i] != b'"' && s[i] != b'\\' {
        i += 1;
    }
    i
}

/// Unquotes the string whose opening quote is at the position `at` into `dst`, and returns the
/// position after its closing quote. `text` starts at the position `base`.
fn unquote(text: &[u8], base: u32, at: u32, dst: &mut impl Append) -> Result<u32, Error> {
    let (mut i, mut bad) = ((at - base) as usize + 1, false);
    loop {
        let run = plain_run(&text[i..]);
        let s = &text[i..i + run];
        bad |= !s.is_ascii() && core::str::from_utf8(s).is_err();
        dst.append(s).map_err(|c| Error::new(c, at))?;
        i += run;
        match text.get(i) {
            Some(b'"') if bad => return Err(Error::new(Code::BadUtf8, at)),
            Some(b'"') => return Ok(base + i as u32 + 1),
            Some(b'\\') => i = escape(text, base, i, dst, &mut bad, at)?,
            _ => return Err(Error::new(Code::Syntax, base + i as u32)),
        }
    }
}

fn escape(text: &[u8], base: u32, i: usize, dst: &mut impl Append, bad: &mut bool, at: u32) -> Result<usize, Error> {
    let c = match text.get(i + 1) {
        Some(b'"') => '"',
        Some(b'\\') => '\\',
        Some(b'/') => '/',
        Some(b'b') => '\u{8}',
        Some(b'f') => '\u{c}',
        Some(b'n') => '\n',
        Some(b'r') => '\r',
        Some(b't') => '\t',
        Some(b'u') => {
            let u = hex4(text, i + 2).ok_or(Error::new(Code::Syntax, base + i as u32 + 2))?;
            let low = (text.get(i + 6..i + 8) == Some(b"\\u")).then(|| hex4(text, i + 8)).flatten();
            let (u, next) = match (u, low) {
                (0xd800..=0xdbff, Some(l @ 0xdc00..=0xdfff)) => (0x10000 + ((u - 0xd800) << 10) + (l - 0xdc00), i + 12),
                (0xd800..=0xdfff, _) => {
                    *bad = true;
                    return Ok(i + 6);
                }
                (u, _) => (u, i + 6),
            };
            let c = char::from_u32(u).unwrap();
            dst.append(c.encode_utf8(&mut [0; 4]).as_bytes()).map_err(|c| Error::new(c, at))?;
            return Ok(next);
        }
        _ => return Err(Error::new(Code::Syntax, base + i as u32 + 1)),
    };
    dst.append(&[c as u8]).map_err(|c| Error::new(c, at))?;
    Ok(i + 2)
}

fn hex4(text: &[u8], i: usize) -> Option<u32> {
    let h = text.get(i..i + 4)?;
    h.iter().try_fold(0, |n, &c| Some(n * 16 + (c as char).to_digit(16)?))
}

/// The length of the JSON number at the start of `b`, and whether it is an integer. The error is
/// the index where `b` stops being a number.
#[inline(always)]
fn number_end(b: &[u8]) -> Result<(usize, bool), usize> {
    let digits = |i: usize| b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut i = (b.first() == Some(&b'-')) as usize;
    match b.get(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => i += digits(i),
        _ => return Err(i),
    }
    let mut int = true;
    if b.get(i) == Some(&b'.') {
        int = false;
        i += 1;
        match digits(i) {
            0 => return Err(i),
            n => i += n,
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        int = false;
        i += 1 + matches!(b.get(i + 1), Some(b'+' | b'-')) as usize;
        match digits(i) {
            0 => return Err(i),
            n => i += n,
        }
    }
    Ok((i, int))
}

fn decimal(b: &[u8], minus_zero: bool) -> Result<(bool, u64), Code> {
    let (neg, d) = match b {
        [b'-', d @ ..] => (true, d),
        d => (false, d),
    };
    let ok = match d {
        [b'0'] => !neg || minus_zero,
        [b'1'..=b'9', r @ ..] => r.iter().all(u8::is_ascii_digit),
        _ => false,
    };
    if !ok {
        return Err(Code::Syntax);
    }
    let m = d.iter().try_fold(0u64, |m, &c| m.checked_mul(10)?.checked_add((c - b'0') as u64));
    m.map(|m| (neg, m)).ok_or(Code::OutOfRange)
}

fn int_bits(k: Kind, neg: bool, mag: u64) -> Option<u64> {
    let (bits, signed) = match k {
        Kind::S8 => (8, true),
        Kind::U8 => (8, false),
        Kind::S16 => (16, true),
        Kind::U16 => (16, false),
        Kind::S32 => (32, true),
        Kind::U32 => (32, false),
        Kind::S64 => (64, true),
        _ => (64, false),
    };
    if signed {
        let lim = 1u64 << (bits - 1);
        if neg {
            (mag <= lim).then(|| mag.wrapping_neg())
        } else {
            (mag < lim).then_some(mag)
        }
    } else {
        (mag == 0 || !neg).then_some(mag).filter(|&m| bits == 64 || m >> bits == 0)
    }
}

fn is_int(k: Kind) -> bool {
    matches!(k, Kind::S8 | Kind::U8 | Kind::S16 | Kind::U16 | Kind::S32 | Kind::U32 | Kind::S64 | Kind::U64)
}

pub(crate) fn key_text<'a>(k: KeyRef<'a>, buf: &'a mut [u8; 21]) -> &'a [u8] {
    match k {
        KeyRef::Str(s) => s,
        KeyRef::Bool(true) => b"true",
        KeyRef::Bool(false) => b"false",
        KeyRef::Int(x) => itoa(buf, x < 0, x.unsigned_abs()),
        KeyRef::Uint(x) => itoa(buf, false, x),
        KeyRef::Char(c) => char::from_u32(c).unwrap().encode_utf8(buf).as_bytes(),
    }
}

pub(crate) fn itoa(buf: &mut [u8; 21], neg: bool, mut m: u64) -> &[u8] {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (m % 10) as u8;
        m /= 10;
        if m == 0 {
            break;
        }
    }
    if neg {
        i -= 1;
        buf[i] = b'-';
    }
    &buf[i..]
}

fn is_leaf(k: Kind) -> bool {
    k.is_primitive() || k == Kind::Enum
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Op {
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
enum Space {
    #[default]
    Arena,
    Top,
}

#[derive(Clone, Copy)]
struct Slot {
    space: Space,
    off: u32,
}

impl Slot {
    fn arena(off: u32) -> Slot {
        Slot { space: Space::Arena, off }
    }

    fn top(d: u32) -> Slot {
        Slot { space: Space::Top, off: d }
    }

    fn plus(self, n: u32) -> Slot {
        match self.space {
            Space::Arena => Slot::arena(self.off + n),
            Space::Top => Slot::top(self.off - n),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Frame {
    op: Op,
    space: Space,
    level: u16,
    ty: Ty,
    off: u32,
    at: u32,
    base: u32,
    count: u32,
    next: u32,
    aux: Ty,
    dup: u32,
}

const FRAME_SIZE: u32 = 44;

const OPS: [Op; 8] = [Op::List, Op::Tuple, Op::Record, Op::Tagged, Op::Cased, Op::Map, Op::Entries, Op::Flags];
const _: () = {
    let mut i = 0;
    while i < OPS.len() {
        assert!(OPS[i] as usize == i);
        i += 1;
    }
};

impl Frame {
    fn spill(&self, b: &mut [u8; FRAME_SIZE as usize]) {
        let w = [
            self.op as u32 | (self.space as u32) << 3 | (self.level as u32) << 4,
            self.ty.place,
            self.ty.index,
            self.off,
            self.at,
            self.base,
            self.count,
            self.next,
            self.aux.place,
            self.aux.index,
            self.dup,
        ];
        for (c, x) in b.as_chunks_mut::<4>().0.iter_mut().zip(w) {
            *c = x.to_le_bytes();
        }
    }

    fn reload(b: &[u8; FRAME_SIZE as usize]) -> Frame {
        let c = b.as_chunks::<4>().0;
        let [w, place, index, off, at, base, count, next, aux_place, aux_index, dup] =
            core::array::from_fn(|i| u32::from_le_bytes(c[i]));
        Frame {
            op: OPS[(w & 7) as usize],
            space: if (w >> 3) & 1 == Space::Top as u32 { Space::Top } else { Space::Arena },
            level: (w >> 4) as u16,
            ty: Ty { place, index },
            off,
            at,
            base,
            count,
            next,
            aux: Ty { place: aux_place, index: aux_index },
            dup,
        }
    }

    fn slot(&self) -> Slot {
        Slot { space: self.space, off: self.off }
    }

    fn bitset_len(&self, fields: u32) -> u32 {
        (fields + (self.op == Op::Tagged) as u32).div_ceil(8)
    }
}

#[derive(Clone, Copy)]
struct Text {
    top: bool,
    start: u32,
    len: u32,
    pop: u32,
}

const _: () = assert!(core::mem::size_of::<Frame>() == 44 && core::mem::size_of::<EncFrame>() == 40);
const _: () = assert!(MAX_DEPTH <= u16::MAX as u32, "a frame holds a level");

/// The text of a decode. A position is a byte offset in the whole text.
pub(crate) trait Input {
    /// The text from `at` on that has been read.
    fn from(&self, at: u32) -> &[u8];
    /// The position where the text that has been read ends.
    fn read_to(&self) -> u32;
    /// Whether all of the text has been read, or reading failed.
    fn ended(&self) -> bool;
    /// Reads more of the text, and keeps what it has from `keep` on. Returns false once the text
    /// has ended.
    fn fill(&mut self, keep: u32) -> bool;
    /// Why reading failed. It takes the place of any other error of the decode.
    fn failed(&self) -> Option<Error>;
}

pub(crate) struct Whole<'t>(pub(crate) &'t [u8]);

impl Input for Whole<'_> {
    #[inline(always)]
    fn from(&self, at: u32) -> &[u8] {
        &self.0[at as usize..]
    }

    #[inline(always)]
    fn read_to(&self) -> u32 {
        self.0.len() as u32
    }

    #[inline(always)]
    fn ended(&self) -> bool {
        true
    }

    #[inline(always)]
    fn fill(&mut self, _: u32) -> bool {
        false
    }

    #[inline(always)]
    fn failed(&self) -> Option<Error> {
        None
    }
}

/// Text from a source. The window holds the text from `base` to `base + len`, at the start of the
/// free space of the work arena.
pub(crate) struct Streamed<'d> {
    text: &'d mut dyn Source,
    work: Lease<'d>,
    base: u32,
    len: u32,
    /// Added to a position, wrapping, this is an index in the buffer of the work arena.
    shift: usize,
    /// The index in the buffer of the work arena where the window ends.
    stop: usize,
    end: bool,
    fail: Option<Error>,
}

impl<'d> Streamed<'d> {
    pub(crate) fn new(text: &'d mut dyn Source, work: &'d mut Arena) -> Streamed<'d> {
        let mut work = work.lease();
        work.grow(WINDOW);
        let lo = work.lo;
        Streamed { text, work, base: 0, len: 0, shift: lo, stop: lo, end: false, fail: None }
    }

    #[cold]
    fn fail(&mut self, e: Error) -> bool {
        (self.fail, self.end) = (Some(e), true);
        false
    }
}

impl Input for Streamed<'_> {
    #[inline(always)]
    fn from(&self, at: u32) -> &[u8] {
        &self.work.buf[(at as usize).wrapping_add(self.shift)..self.stop]
    }

    #[inline(always)]
    fn read_to(&self) -> u32 {
        self.base + self.len
    }

    #[inline(always)]
    fn ended(&self) -> bool {
        self.end
    }

    /// Moves what the window keeps to its start only when the window is full, and doubles the
    /// window when that fills more than half of it. So each byte moves a bounded number of times,
    /// even if each read is short.
    fn fill(&mut self, keep: u32) -> bool {
        if self.end {
            return false;
        }
        let (lo, cap) = (self.work.lo, self.work.hi - self.work.lo);
        if self.len as usize == cap {
            let drop = keep - self.base;
            self.work.buf.copy_within(lo + drop as usize..lo + self.len as usize, lo);
            (self.base, self.len) = (keep, self.len - drop);
            (self.shift, self.stop) = (lo.wrapping_sub(keep as usize), lo + self.len as usize);
            if self.len as usize > cap / 2 {
                self.work.grow(cap + 1);
            }
        }
        let at = self.base + self.len;
        let room = (u32::MAX - at) as usize;
        let buf = &mut self.work.buf[lo + self.len as usize..self.work.hi];
        let n = buf.len().min(room);
        if n == 0 {
            return self.fail(Error::new(Code::TooLarge, at));
        }
        match self.text.read(&mut buf[..n]) {
            Ok(0) => {
                self.end = true;
                false
            }
            Ok(k) => {
                assert!(k <= n, "a source reads at most what fits");
                self.len += k as u32;
                self.stop = lo + self.len as usize;
                true
            }
            Err(_) => self.fail(Error::new(Code::Refused, at)),
        }
    }

    #[inline(always)]
    fn failed(&self) -> Option<Error> {
        self.fail
    }
}

struct Run<'d, 'm, I: Input> {
    schemas: Schemas<'m>,
    input: I,
    /// The start of the object of a tagged variant, which the decoder reads again once it finds the
    /// tag, or `NONE`.
    look: u32,
    /// The start of a key that the window must keep, or `NONE`.
    key: u32,
    pos: u32,
    arena: &'d mut Arena,
    fr: Frame,
    depth: u32,
    level: u32,
}

impl<'m, I: Input> Run<'_, 'm, I> {
    fn run(&mut self, ty: Ty) -> Result<u32, Error> {
        let top = self.arena.top_len();
        let n = self.node(ty);
        let off = self.alloc(n.size(), n.align(), 0)?;
        self.begin(ty, Slot::arena(off))?;
        let mut steps = 0u32;
        while self.depth > 0 {
            steps += 1;
            debug_assert!(steps <= self.pos, "every step consumes a token");
            match self.fr.op {
                Op::List => self.list_step()?,
                Op::Tuple => self.tuple_step()?,
                Op::Record | Op::Tagged => self.record_step()?,
                Op::Map | Op::Entries => self.map_step()?,
                Op::Cased => self.cased_step()?,
                Op::Flags => self.flags_step()?,
            }
        }
        if self.peek().is_some() {
            return Err(Error::new(Code::Syntax, self.pos));
        }
        debug_assert_eq!(self.arena.top_len(), top);
        Ok(off)
    }

    #[inline(always)]
    fn node(&self, t: Ty) -> LayoutNode<'m> {
        self.schemas.node(t)
    }

    #[inline(always)]
    fn from(&self, at: u32) -> &[u8] {
        self.input.from(at)
    }

    /// Reads more of the text, and keeps it from the least of `from`, `look` and `key` on. Returns
    /// false at the end of the text, or if reading failed.
    #[inline(always)]
    fn fill(&mut self, from: u32) -> bool {
        self.input.fill(from.min(self.look).min(self.key))
    }

    #[inline(always)]
    fn peek(&mut self) -> Option<u8> {
        match self.from(self.pos).first() {
            Some(&c) if !matches!(c, b' ' | b'\t' | b'\n' | b'\r') => Some(c),
            _ => self.peek_on(),
        }
    }

    /// Skips white space, and reads more of the text to do so.
    fn peek_on(&mut self) -> Option<u8> {
        loop {
            let w = self.from(self.pos);
            if let Some(i) = w.iter().position(|c| !matches!(c, b' ' | b'\t' | b'\n' | b'\r')) {
                let c = w[i];
                self.pos += i as u32;
                return Some(c);
            }
            self.pos = self.input.read_to();
            if !self.fill(self.pos) {
                return None;
            }
        }
    }

    fn lit(&mut self, word: &[u8]) -> Result<(), Error> {
        while self.from(self.pos).len() < word.len() && self.fill(self.pos) {}
        if !self.from(self.pos).starts_with(word) {
            return Err(Error::new(Code::Syntax, self.pos));
        }
        self.pos += word.len() as u32;
        Ok(())
    }

    /// Reads until the string whose quote is at `at` ends in the window, and scans each byte once.
    /// Returns false if the text ends first.
    fn string_in(&mut self, at: u32) -> bool {
        let mut i = at + 1;
        loop {
            let w = self.from(i);
            let end = string_end(w, 0);
            if end < w.len() {
                return true;
            }
            i += end as u32;
            if !self.fill(at) {
                return false;
            }
        }
    }

    /// Unquotes the string whose quote is at `at` onto the end of the values, and returns its
    /// length.
    #[inline]
    fn unquote_value(&mut self, at: u32) -> Result<u32, Error> {
        let start = self.arena.len();
        let mut sink = ArenaSink { arena: &mut *self.arena, len: 0 };
        match unquote(self.input.from(at), at, at, &mut sink) {
            Ok(p) => {
                self.pos = p;
                Ok(sink.len)
            }
            Err(e) => self.unquote_cut(at, start, e),
        }
    }

    /// Handles the error `e` of a string that the window may have cut. If it did, reads the rest of
    /// the string and unquotes it again at `start`.
    #[cold]
    fn unquote_cut(&mut self, at: u32, start: u32, mut e: Error) -> Result<u32, Error> {
        loop {
            let w = self.from(at);
            if self.input.ended() || string_end(w, 1) < w.len() {
                return Err(e);
            }
            self.arena.truncate(start);
            self.string_in(at);
            let mut sink = ArenaSink { arena: &mut *self.arena, len: 0 };
            match unquote(self.input.from(at), at, at, &mut sink) {
                Ok(p) => {
                    self.pos = p;
                    return Ok(sink.len);
                }
                Err(x) => e = x,
            }
        }
    }

    fn skip_string(&mut self) -> Result<(), Error> {
        let at = self.pos;
        self.string_in(at);
        self.pos = unquote(self.from(at), at, at, &mut Discard)?;
        Ok(())
    }

    fn syntax<T>(&self) -> Result<T, Error> {
        Err(Error::new(Code::Syntax, self.pos))
    }

    fn alloc(&mut self, size: u32, align: u32, at: u32) -> Result<u32, Error> {
        self.arena.alloc_raw(size, align).map_err(|_| Error::new(Code::TooLarge, at))
    }

    fn unstage(&mut self, s: Staged, perm: Option<u32>, at: u32) -> Result<u64, Error> {
        let p = self.arena.unstage(s, perm).ok_or(Error::new(Code::TooLarge, at))?;
        Ok(p as u64 | (s.n as u64) << 32)
    }

    /// The items of a list or the entries of a map that were staged since `fr` opened. The position
    /// of its value follows each entry, for errors.
    fn staged(&self, fr: Frame) -> Staged {
        let align = self.node(fr.aux).align();
        let stride = fr.next + 4 * (fr.op != Op::List) as u32;
        debug_assert_eq!(self.arena.top_len(), fr.base + fr.count * stride);
        Staged { base: fr.base, n: fr.count, size: fr.next, stride, align }
    }

    fn push(&mut self, n: u32, at: u32) -> Result<u32, Error> {
        self.arena.push_top(n).ok_or(Error::new(Code::TooLarge, at))
    }

    fn mem(&mut self, s: Slot) -> &mut [u8] {
        match s.space {
            Space::Arena => &mut self.arena.as_bytes_mut()[s.off as usize..],
            Space::Top => {
                let top = self.arena.top_mut();
                let i = top.len() - s.off as usize;
                &mut top[i..]
            }
        }
    }

    fn put(&mut self, s: Slot, x: u64, n: u32) {
        self.mem(s)[..n as usize].copy_from_slice(&x.to_le_bytes()[..n as usize]);
    }

    fn word_at(&mut self, s: Slot) -> u32 {
        u32_at(self.mem(s), 0)
    }

    fn test_and_set(&mut self, s: Slot, i: u32) -> bool {
        let b = &mut self.mem(s)[(i / 8) as usize];
        let m = 1 << (i % 8);
        let was = *b & m != 0;
        *b |= m;
        was
    }

    fn seen(&mut self, i: u32) -> bool {
        self.test_and_set(Slot::top(self.fr.base), i)
    }

    fn unbox(&mut self, mut t: Ty, mut slot: Slot, at: u32) -> Result<(Ty, Slot), Error> {
        for _ in 0..=MAX_DEPTH {
            if self.node(t).kind() != Kind::Box {
                return Ok((t, slot));
            }
            let e = self.schemas.elem(t);
            let en = self.node(e);
            let cell = self.alloc(en.size(), en.align(), at)?;
            self.put(slot, cell as u64, 4);
            (t, slot) = (e, Slot::arena(cell));
        }
        unreachable!("a type without a value")
    }

    /// Reads the string at the position, which is a key or a name. The window keeps its bytes until
    /// [`Run::drop_text`]. A string with an escape is unquoted onto the top region instead.
    fn text(&mut self) -> Result<Text, Error> {
        let at = self.pos;
        let mut body = &self.from(at)[1..];
        let mut run = plain_run(body);
        if run == body.len() {
            self.string_in(at);
            body = &self.from(at)[1..];
            run = plain_run(body);
        }
        let plain = &body[..run];
        if body.get(run) == Some(&b'"') && (plain.is_ascii() || core::str::from_utf8(plain).is_ok()) {
            self.pos = at + run as u32 + 2;
            self.key = at + 1;
            return Ok(Text { top: false, start: at + 1, len: run as u32, pop: 0 });
        }
        if !self.string_in(at) {
            return Err(unquote(self.from(at), at, at, &mut Discard).expect_err("an unterminated string"));
        }
        let end = at + string_end(self.from(at), 1) as u32;
        let pop = self.arena.top_len();
        let d = self.push(end - at - 1, at)?;
        let top = self.arena.top_mut();
        let i = top.len() - d as usize;
        let mut sink = TopSink { item: &mut top[i..], len: 0 };
        self.pos = unquote(self.input.from(at), at, at, &mut sink)?;
        Ok(Text { top: true, start: d, len: sink.len, pop })
    }

    #[inline(always)]
    fn bytes(&self, t: Text) -> &[u8] {
        match t.top {
            true => {
                let top = self.arena.top();
                &top[top.len() - t.start as usize..][..t.len as usize]
            }
            false => &self.from(t.start)[..t.len as usize],
        }
    }

    fn drop_text(&mut self, t: Text) {
        match t.top {
            true => self.arena.truncate_top(t.pop),
            false => self.key = NONE,
        }
    }

    fn arena_str(&mut self, t: Text, at: u32) -> Result<u64, Error> {
        let len = t.len;
        if len == 0 {
            return Ok(1);
        }
        let p = self.alloc(len, 1, at)?;
        let (vals, top) = self.arena.split_mut();
        let src = match t.top {
            true => &top[top.len() - t.start as usize..],
            false => self.input.from(t.start),
        };
        vals[p as usize..][..len as usize].copy_from_slice(&src[..len as usize]);
        Ok(p as u64 | (len as u64) << 32)
    }

    fn mismatch(&mut self) -> Error {
        self.mismatch_in(self.level)
    }

    fn mismatch_in(&mut self, open: u32) -> Error {
        let c = self.peek();
        let at = self.pos;
        match c {
            Some(b'{' | b'[' | b'"' | b't' | b'f' | b'n' | b'-' | b'0'..=b'9') => match self.skip(open) {
                Ok(()) => Error::new(Code::WrongType, at),
                Err(e) => e,
            },
            _ => Error::new(Code::Syntax, at),
        }
    }

    fn skip(&mut self, open: u32) -> Result<(), Error> {
        let (mut d, mut objects) = (0u32, 0u64);
        loop {
            let c = self.peek();
            match c {
                Some(b'{' | b'[') => {
                    if open + d >= MAX_DEPTH {
                        return Err(Error::new(Code::DepthLimit, self.pos));
                    }
                    let obj = c == Some(b'{');
                    self.pos += 1;
                    (d, objects) = (d + 1, objects << 1 | obj as u64);
                    if self.peek() != Some(if obj { b'}' } else { b']' }) {
                        if obj {
                            self.skip_key()?;
                        }
                        continue;
                    }
                    self.pos += 1;
                    (d, objects) = (d - 1, objects >> 1);
                }
                Some(b'"') => self.skip_string()?,
                Some(b't') => self.lit(b"true")?,
                Some(b'f') => self.lit(b"false")?,
                Some(b'n') => self.lit(b"null")?,
                _ => _ = self.number()?,
            }
            loop {
                if d == 0 {
                    return Ok(());
                }
                let obj = objects & 1 == 1;
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                        if obj {
                            self.skip_key()?;
                        }
                        break;
                    }
                    Some(b'}') if obj => {}
                    Some(b']') if !obj => {}
                    _ => return self.syntax(),
                }
                self.pos += 1;
                (d, objects) = (d - 1, objects >> 1);
            }
        }
    }

    fn skip_key(&mut self) -> Result<(), Error> {
        if self.peek() != Some(b'"') {
            return self.syntax();
        }
        self.skip_string()?;
        if self.peek() != Some(b':') {
            return self.syntax();
        }
        self.pos += 1;
        Ok(())
    }

    /// Reads the number at the position, and returns its start, its end and whether it is an
    /// integer.
    #[inline(always)]
    fn number(&mut self) -> Result<(u32, u32, bool), Error> {
        let start = self.pos;
        let w = self.from(start);
        let r = number_end(w);
        let (Ok((stop, _)) | Err(stop)) = r;
        if stop == w.len() && !self.input.ended() {
            return self.number_cut(start);
        }
        self.number_at(start, r)
    }

    /// Reads the rest of a number that the window cut, and then the number again.
    #[cold]
    fn number_cut(&mut self, start: u32) -> Result<(u32, u32, bool), Error> {
        let mut i = start + self.from(start).len() as u32;
        loop {
            let w = self.from(i);
            let n = w.iter().take_while(|c| matches!(c, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')).count();
            i += n as u32;
            if n < w.len() || !self.fill(start) {
                break;
            }
        }
        let r = number_end(self.from(start));
        self.number_at(start, r)
    }

    #[inline(always)]
    fn number_at(&mut self, start: u32, r: Result<(usize, bool), usize>) -> Result<(u32, u32, bool), Error> {
        match r {
            Ok((end, int)) => {
                self.pos = start + end as u32;
                Ok((start, self.pos, int))
            }
            Err(at) => Err(Error::new(Code::Syntax, start + at as u32)),
        }
    }

    fn begin(&mut self, mut t: Ty, mut slot: Slot) -> Result<(), Error> {
        let c = self.peek();
        let at = self.pos;
        let count = |t: Ty| self.schemas.0[t.place as usize].count();
        let (mut place, mut left) = (t.place, count(t));
        loop {
            if t.place != place {
                (place, left) = (t.place, count(t));
            }
            if left == 0 {
                return Err(self.mismatch());
            }
            left -= 1;
            let n = self.node(t);
            if self.level + n.height() > MAX_DEPTH {
                return Err(Error::new(Code::DepthLimit, at));
            }
            match n.kind() {
                Kind::Box => (t, slot) = self.unbox(t, slot, at)?,
                Kind::Option if c == Some(b'n') => return self.lit(b"null"),
                Kind::Option => {
                    self.put(slot, 1, 1);
                    (t, slot) = (self.schemas.elem(t), slot.plus(n.payload_offset()));
                }
                Kind::Variant if n.untagged() => {
                    let i = self.untagged_case(n, c)?;
                    self.put(slot, i as u64, n.disc_size());
                    self.level += 1;
                    match self.schemas.case(t, i) {
                        Some(p) => (t, slot) = (p, slot.plus(n.payload_offset())),
                        None => return self.lit(b"null"),
                    }
                }
                _ => return self.value(t, slot, c, at),
            }
        }
    }

    fn untagged_case(&mut self, n: LayoutNode<'m>, c: Option<u8>) -> Result<u32, Error> {
        let class = match c {
            Some(b'n') => 0,
            Some(b't' | b'f') => 1,
            Some(b'-' | b'0'..=b'9') => 2,
            Some(b'"') => 3,
            Some(b'[') => 4,
            Some(b'{') => 5,
            _ => return self.syntax(),
        };
        n.class(class).ok_or_else(|| self.mismatch())
    }

    fn value(&mut self, t: Ty, slot: Slot, c: Option<u8>, at: u32) -> Result<(), Error> {
        let n = self.node(t);
        let elem = |d: &Self| {
            let e = d.schemas.elem(t);
            (e, d.node(e).size())
        };
        match (n.kind(), c) {
            (Kind::Bool, Some(b't')) => {
                self.lit(b"true")?;
                self.put(slot, 1, 1);
                Ok(())
            }
            (Kind::Bool, Some(b'f')) => self.lit(b"false"),
            (Kind::F32 | Kind::F64, _) => self.float(n, slot, c, at),
            (k, _) if is_int(k) => self.int(n, slot, c, at),
            (Kind::Char, Some(b'"')) => self.char(slot, at),
            (Kind::String, Some(b'"')) => self.string(slot, at),
            (Kind::Enum, Some(b'"')) => self.enumeration(n, slot, at),
            (Kind::Variant, Some(b'"')) if n.shorthand() => self.shorthand(t, slot, at),
            (Kind::Variant, Some(b'{')) if n.tag().is_some() => self.tagged(t, slot),
            (Kind::Variant | Kind::Result, Some(b'{')) => self.open(Op::Cased, t, slot, Ty::NONE, 0),
            (Kind::Record, Some(b'{')) => {
                self.open(Op::Record, t, slot, Ty::NONE, 0)?;
                let d = self.push(n.fields().div_ceil(8), at)?;
                self.fr.base = d;
                Ok(())
            }
            (Kind::Map, Some(b'{')) => {
                let (e, size) = elem(self);
                self.open(Op::Map, t, slot, e, size)
            }
            (Kind::List, Some(b'"')) if n.base64().is_some() => self.base64(n, slot, at),
            (Kind::List, Some(b'{')) if n.entries() => {
                let (e, size) = elem(self);
                self.open(Op::Entries, t, slot, e, size)
            }
            (Kind::List, Some(b'[')) if !n.entries() && n.base64().is_none() => {
                let (e, size) = elem(self);
                self.open(if n.len() == 0 { Op::List } else { Op::Tuple }, t, slot, e, size)
            }
            (Kind::Tuple, Some(b'[')) => self.open(Op::Tuple, t, slot, Ty::NONE, 0),
            (Kind::Flags, Some(b'[')) => self.open(Op::Flags, t, slot, Ty::NONE, 0),
            _ => Err(self.mismatch()),
        }
    }

    fn open(&mut self, op: Op, ty: Ty, slot: Slot, aux: Ty, next: u32) -> Result<(), Error> {
        if self.depth > 0 {
            let d = self.push(FRAME_SIZE, self.pos)?;
            let top = self.arena.top_mut();
            let i = top.len() - d as usize;
            self.fr.spill((&mut top[i..][..FRAME_SIZE as usize]).try_into().unwrap());
        }
        let base = self.arena.top_len();
        self.fr = Frame {
            op,
            space: slot.space,
            level: self.level as u16 + 1,
            ty,
            off: slot.off,
            at: self.pos,
            base,
            count: 0,
            next,
            aux,
            dup: 0,
        };
        self.depth += 1;
        self.pos += 1;
        Ok(())
    }

    fn close(&mut self, base: u32) {
        assert!(self.depth > 0 && self.depth <= MAX_DEPTH);
        self.arena.truncate_top(base);
        self.depth -= 1;
        if self.depth == 0 {
            return;
        }
        assert!(base >= FRAME_SIZE);
        let b = self.arena.top();
        self.fr = Frame::reload(b[b.len() - base as usize..][..FRAME_SIZE as usize].try_into().unwrap());
        self.arena.truncate_top(base - FRAME_SIZE);
    }

    fn int(&mut self, n: LayoutNode<'m>, slot: Slot, c: Option<u8>, at: u32) -> Result<(), Error> {
        let k = n.kind();
        let r = match c {
            Some(b'"') if matches!(k, Kind::S64 | Kind::U64) => {
                let t = self.text()?;
                let r = decimal(self.bytes(t), false);
                self.drop_text(t);
                r.map_err(|c| if c == Code::Syntax { Code::WrongType } else { c })
            }
            Some(b'-' | b'0'..=b'9') => match self.number()? {
                (s, e, true) => decimal(&self.from(s)[..(e - s) as usize], true),
                _ => Err(Code::WrongType),
            },
            _ => return Err(self.mismatch()),
        };
        let (neg, mag) = r.map_err(|c| Error::new(c, at))?;
        let x = int_bits(k, neg, mag).ok_or(Error::new(Code::OutOfRange, at))?;
        self.put(slot, x, n.size());
        Ok(())
    }

    fn float(&mut self, n: LayoutNode<'m>, slot: Slot, c: Option<u8>, at: u32) -> Result<(), Error> {
        let single = n.kind() == Kind::F32;
        let bits = match c {
            Some(b'"') => {
                let t = self.text()?;
                let x = match self.bytes(t) {
                    b"NaN" => Some(f64::from_bits(NAN64)),
                    b"Infinity" => Some(f64::INFINITY),
                    b"-Infinity" => Some(f64::NEG_INFINITY),
                    _ => None,
                };
                self.drop_text(t);
                let x = x.ok_or(Error::new(Code::WrongType, at))?;
                if single && x.is_nan() {
                    NAN32 as u64
                } else if single {
                    (x as f32).to_bits() as u64
                } else {
                    x.to_bits()
                }
            }
            Some(b'-' | b'0'..=b'9') => {
                let (s, e, _) = self.number()?;
                let text = core::str::from_utf8(&self.from(s)[..(e - s) as usize]).unwrap();
                let (bits, finite) = if single {
                    let x: f32 = nearest(text);
                    (x.to_bits() as u64, x.is_finite())
                } else {
                    let x: f64 = nearest(text);
                    (x.to_bits(), x.is_finite())
                };
                if !finite {
                    return Err(Error::new(Code::OutOfRange, at));
                }
                bits
            }
            _ => return Err(self.mismatch()),
        };
        self.put(slot, bits, n.size());
        Ok(())
    }

    fn char(&mut self, slot: Slot, at: u32) -> Result<(), Error> {
        let t = self.text()?;
        let mut cs = core::str::from_utf8(self.bytes(t)).unwrap().chars();
        let c = match (cs.next(), cs.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        };
        self.drop_text(t);
        self.put(slot, c.ok_or(Error::new(Code::WrongLength, at))? as u64, 4);
        Ok(())
    }

    fn string(&mut self, slot: Slot, at: u32) -> Result<(), Error> {
        let start = self.arena.len();
        let len = self.unquote_value(at)?;
        let p = if len == 0 { 1 } else { start };
        self.put(slot, p as u64 | (len as u64) << 32, 8);
        Ok(())
    }

    fn base64(&mut self, n: LayoutNode<'m>, slot: Slot, at: u32) -> Result<(), Error> {
        let start = self.arena.len();
        let text = self.unquote_value(at)?;
        let buf = &mut self.arena.as_bytes_mut()[start as usize..][..text as usize];
        let len = base64::decode(buf, n.base64().expect("a base64 list")).ok_or(Error::new(Code::BadBase64, at))?;
        if n.len() == 0 {
            self.arena.truncate(start + len);
            let p = if len == 0 { 1 } else { start };
            self.put(slot, p as u64 | (len as u64) << 32, 8);
            return Ok(());
        }
        if len != n.len() {
            return Err(Error::new(Code::WrongLength, at));
        }
        let (vals, top) = self.arena.split_mut();
        let (vals, src) = vals.split_at_mut(start as usize);
        let dst = match slot.space {
            Space::Arena => {
                assert!(slot.off + n.len() <= start, "a slot before the text");
                &mut vals[slot.off as usize..]
            }
            Space::Top => {
                let i = top.len() - slot.off as usize;
                &mut top[i..]
            }
        };
        dst[..len as usize].copy_from_slice(&src[..len as usize]);
        self.arena.truncate(start);
        Ok(())
    }

    fn enumeration(&mut self, n: LayoutNode<'m>, slot: Slot, at: u32) -> Result<(), Error> {
        let t = self.text()?;
        let i = n.find(self.bytes(t));
        self.drop_text(t);
        self.put(slot, i.ok_or(Error::new(Code::UnknownCase, at))? as u64, n.disc_size());
        Ok(())
    }

    #[inline(always)]
    fn more(&mut self, close: u8) -> Result<bool, Error> {
        let c = self.peek();
        if c == Some(close) {
            self.pos += 1;
            return Ok(false);
        }
        if self.fr.count > 0 {
            if c != Some(b',') {
                return self.syntax();
            }
            self.pos += 1;
        }
        self.fr.count += 1;
        self.peek();
        Ok(true)
    }

    fn member(&mut self) -> Result<Option<(Text, u32)>, Error> {
        if !self.more(b'}')? {
            return Ok(None);
        }
        if self.peek() != Some(b'"') {
            return self.syntax();
        }
        let k = self.text()?;
        if self.peek() != Some(b':') {
            return self.syntax();
        }
        self.pos += 1;
        self.peek();
        Ok(Some((k, self.pos)))
    }

    fn list_step(&mut self) -> Result<(), Error> {
        if !self.more(b']')? {
            return self.close_list();
        }
        let fr = self.fr;
        let at = self.pos;
        if fr.count as u64 * fr.next as u64 > MAX_BYTES {
            return Err(Error::new(Code::TooLarge, at));
        }
        let d = self.push(fr.next, at)?;
        debug_assert_eq!(d, fr.base + fr.count * fr.next);
        self.level = fr.level as u32;
        self.begin(fr.aux, Slot::top(d))
    }

    fn close_list(&mut self) -> Result<(), Error> {
        let fr = self.fr;
        let pair = self.unstage(self.staged(fr), None, fr.at)?;
        self.put(fr.slot(), pair, 8);
        self.close(fr.base);
        Ok(())
    }

    fn tuple_step(&mut self) -> Result<(), Error> {
        let fr = self.fr;
        let n = self.node(fr.ty);
        let fixed = n.kind() == Kind::List;
        let len = if fixed { n.len() } else { n.fields() };
        if !self.more(b']')? {
            if fr.count != len {
                return Err(Error::new(Code::WrongLength, fr.at));
            }
            self.close(fr.base);
            return Ok(());
        }
        let i = fr.count;
        if i == len {
            return Err(Error::new(Code::WrongLength, self.pos));
        }
        let (t, off) = match fixed {
            true => (fr.aux, i * fr.next),
            false => {
                let f = self.schemas.field(fr.ty, i);
                (f.ty, f.offset)
            }
        };
        self.level = fr.level as u32;
        self.begin(t, fr.slot().plus(off))
    }

    fn flags_step(&mut self) -> Result<(), Error> {
        if !self.more(b']')? {
            self.close(self.fr.base);
            return Ok(());
        }
        let fr = self.fr;
        if self.peek() != Some(b'"') {
            return Err(self.mismatch_in(fr.level as u32));
        }
        let at = self.pos;
        let t = self.text()?;
        let bit = self.node(fr.ty).find(self.bytes(t));
        self.drop_text(t);
        let bit = bit.ok_or(Error::new(Code::UnknownCase, at))?;
        if self.test_and_set(fr.slot(), bit) {
            return Err(Error::new(Code::DuplicateFlag, at));
        }
        Ok(())
    }

    fn cased_step(&mut self) -> Result<(), Error> {
        let fr = self.fr;
        let Some((k, at)) = self.member()? else {
            if fr.next == 0 {
                return Err(Error::new(Code::WrongLength, fr.at));
            }
            self.close(fr.base);
            return Ok(());
        };
        let n = self.node(fr.ty);
        if fr.next == 1 {
            let same = self.bytes(k) == n.name(fr.aux.index);
            return Err(Error::new(if same { Code::DuplicateKey } else { Code::WrongLength }, at));
        }
        let i = n.find(self.bytes(k));
        self.drop_text(k);
        let i = i.ok_or(Error::new(Code::UnknownCase, at))?;
        (self.fr.next, self.fr.aux.index) = (1, i);
        self.put(fr.slot(), i as u64, n.disc_size());
        self.level = fr.level as u32;
        match self.schemas.case(fr.ty, i) {
            Some(p) => self.begin(p, fr.slot().plus(n.payload_offset())),
            None if self.peek() == Some(b'n') => self.lit(b"null"),
            None => Err(self.mismatch()),
        }
    }

    fn tagged(&mut self, t: Ty, slot: Slot) -> Result<(), Error> {
        let at = self.pos;
        let n = self.node(t);
        let tag = n.tag().expect("a tagged variant");
        self.look = at;
        let (v, first) = self.find_tag(tag)?;
        self.pos = v;
        if self.peek() != Some(b'"') {
            return Err(self.mismatch_in(self.level + 2));
        }
        let k = self.text()?;
        let after = self.pos;
        let (i, fallback) = match n.find(self.bytes(k)) {
            Some(i) => (i, false),
            None => (n.fallback().ok_or(Error::new(Code::UnknownCase, v))?, true),
        };
        let tag_text = if fallback && first { self.arena_str(k, v)? } else { 0 };
        self.drop_text(k);
        self.put(slot, i as u64, n.disc_size());
        let (r, rs) = match self.schemas.case(t, i) {
            Some(p) => self.unbox(p, slot.plus(n.payload_offset()), at)?,
            None => (Ty::NONE, slot),
        };
        if r != Ty::NONE && self.level + 1 + self.node(r).height() > MAX_DEPTH {
            return Err(Error::new(Code::DepthLimit, at));
        }
        self.pos = at;
        self.open(if fallback { Op::Record } else { Op::Tagged }, r, rs, t, 0)?;
        self.fr.level = self.level as u16 + 2;
        let fields = if r == Ty::NONE { 0 } else { self.node(r).fields() };
        self.fr.base = self.push(self.fr.bitset_len(fields), at)?;
        if !first {
            self.look = NONE;
            return Ok(());
        }
        let bit = if fallback { self.node(r).find(tag).unwrap() } else { fields };
        self.seen(bit);
        if fallback {
            let field = self.schemas.field(r, bit);
            let (_, s) = self.unbox(field.ty, rs.plus(field.offset), at)?;
            self.put(s, tag_text, 8);
        }
        (self.fr.count, self.fr.next, self.pos) = (1, bit + 1, after);
        self.look = NONE;
        Ok(())
    }

    fn find_tag(&mut self, tag: &[u8]) -> Result<(u32, bool), Error> {
        let at = self.pos;
        self.pos += 1;
        for i in 0.. {
            let c = self.peek();
            if c == Some(b'}') {
                return Err(Error::new(Code::MissingField, at));
            }
            if i > 0 {
                if c != Some(b',') {
                    return self.syntax();
                }
                self.pos += 1;
            }
            if self.peek() != Some(b'"') {
                return self.syntax();
            }
            let k = self.text()?;
            let hit = self.bytes(k) == tag;
            self.drop_text(k);
            if self.peek() != Some(b':') {
                return self.syntax();
            }
            self.pos += 1;
            self.peek();
            if hit {
                let v = self.pos;
                self.pos = at;
                return Ok((v, i == 0));
            }
            self.skip(self.level + 2)?;
        }
        unreachable!()
    }

    fn shorthand(&mut self, t: Ty, slot: Slot, at: u32) -> Result<(), Error> {
        let n = self.node(t);
        let k = self.text()?;
        let named = n.find(self.bytes(k));
        let (i, tag) = match (named, n.fallback()) {
            (Some(i), _) => (i, None),
            (None, Some(fb)) => (fb, Some(self.arena_str(k, at)?)),
            (None, None) => return Err(Error::new(Code::UnknownCase, at)),
        };
        self.drop_text(k);
        self.put(slot, i as u64, n.disc_size());
        let Some(p) = self.schemas.case(t, i) else {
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
            let x = match (rest == Some(f), tag) {
                (true, _) => self.node(self.schemas.elem(u)).align() as u64,
                (false, Some(x)) if Some(rn.name(f)) == n.tag() => x,
                (false, _) if self.node(u).kind() == Kind::Option => 0,
                _ => return Err(Error::new(Code::MissingField, at)),
            };
            let (_, s) = self.unbox(field.ty, rs.plus(field.offset), at)?;
            if x != 0 {
                self.put(s, x, 8);
            }
        }
        Ok(())
    }

    fn record_step(&mut self) -> Result<(), Error> {
        let Some((k, at)) = self.member()? else {
            return self.close_record();
        };
        let fr = self.fr;
        let fields = if fr.ty == Ty::NONE { 0 } else { self.node(fr.ty).fields() };
        if fr.op == Op::Tagged && Some(self.bytes(k)) == self.node(fr.aux).tag() {
            self.drop_text(k);
            if self.seen(fields) && fr.dup == 0 {
                self.fr.dup = at;
            }
            return self.skip(fr.level as u32);
        }
        if fr.ty == Ty::NONE {
            return Err(Error::new(Code::UnknownKey, at));
        }
        let Some(i) = self.node(fr.ty).field_named(fr.next, self.bytes(k)) else {
            return self.rest_member(k, at);
        };
        self.drop_text(k);
        let field = self.schemas.field(fr.ty, i);
        let slot = fr.slot().plus(field.offset);
        if self.seen(i) {
            if fr.dup == 0 {
                self.fr.dup = at;
            }
            let size = self.node(field.ty).size();
            self.mem(slot)[..size as usize].fill(0);
        }
        self.fr.next = i + 1;
        self.level = fr.level as u32;
        self.begin(field.ty, slot)
    }

    fn rest_member(&mut self, k: Text, at: u32) -> Result<(), Error> {
        let r = self.fr.ty;
        let Some(ri) = self.node(r).rest() else {
            return Err(Error::new(Code::UnknownKey, at));
        };
        let rest = self.schemas.field(r, ri).ty;
        let e = self.schemas.elem(self.schemas.unboxed(rest));
        let key = self.key_value(e, k, at)?;
        self.level = self.fr.level as u32 + 1;
        self.drop_text(k);
        let size = self.node(e).size();
        let d = self.push(size + 4, at)?;
        self.put(Slot::top(d).plus(size), at as u64, 4);
        self.entry(e, Slot::top(d), key, at)
    }

    fn map_step(&mut self) -> Result<(), Error> {
        let Some((k, at)) = self.member()? else {
            return self.close_map();
        };
        let fr = self.fr;
        if fr.count as u64 * fr.next as u64 > MAX_BYTES {
            return Err(Error::new(Code::TooLarge, at));
        }
        let key = self.key_value(fr.aux, k, at)?;
        self.drop_text(k);
        let d = self.push(fr.next + 4, at)?;
        debug_assert_eq!(d, fr.base + fr.count * (fr.next + 4));
        self.put(Slot::top(d).plus(fr.next), at as u64, 4);
        self.level = fr.level as u32;
        self.entry(fr.aux, Slot::top(d), key, at)
    }

    fn key_value(&mut self, e: Ty, k: Text, at: u32) -> Result<u64, Error> {
        let r = self.schemas.unboxed(e);
        let n = self.node(self.schemas.unboxed(self.schemas.field(r, 0).ty));
        let b = self.bytes(k);
        let r = match n.kind() {
            Kind::String => return self.arena_str(k, at),
            Kind::Char => {
                let mut cs = core::str::from_utf8(b).unwrap().chars();
                match (cs.next(), cs.next()) {
                    (Some(c), None) => Ok(c as u64),
                    _ => Err(Code::BadKey),
                }
            }
            Kind::Bool => match b {
                b"true" => Ok(1),
                b"false" => Ok(0),
                _ => Err(Code::BadKey),
            },
            k => decimal(b, false)
                .map_err(|c| if c == Code::Syntax { Code::BadKey } else { c })
                .and_then(|(neg, mag)| int_bits(k, neg, mag).ok_or(Code::OutOfRange)),
        };
        r.map_err(|c| Error::new(c, at))
    }

    fn entry(&mut self, e: Ty, slot: Slot, key: u64, at: u32) -> Result<(), Error> {
        let (r, rs) = self.unbox(e, slot, at)?;
        self.level += (self.node(r).kind() == Kind::Record) as u32;
        let kf = self.schemas.field(r, 0);
        let (kt, ks) = self.unbox(kf.ty, rs.plus(kf.offset), at)?;
        self.put(ks, key, self.node(kt).size());
        let vf = self.schemas.field(r, 1);
        self.begin(vf.ty, rs.plus(vf.offset))
    }

    fn close_map(&mut self) -> Result<(), Error> {
        let fr = self.fr;
        let s = self.staged(fr);
        let perm = self.arrange(s, fr.aux, fr.op == Op::Entries)?;
        let pair = self.unstage(s, perm, fr.at)?;
        self.put(fr.slot(), pair, 8);
        self.close(fr.base);
        Ok(())
    }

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
            return Err(Error::new(Code::DuplicateKey, self.member_value(s, i)));
        }
        if keep {
            self.arena.truncate_top(top);
            return Ok(None);
        }
        Ok(Some(perm))
    }

    fn member_value(&mut self, s: Staged, i: u32) -> u32 {
        self.word_at(Slot::top(s.base + (i + 1) * s.stride).plus(s.size))
    }

    fn close_record(&mut self) -> Result<(), Error> {
        let fr = self.fr;
        let bits = Slot::top(fr.base);
        let n = if fr.ty == Ty::NONE { 0 } else { self.node(fr.ty).fields() };
        let rest = if fr.ty == Ty::NONE { None } else { self.node(fr.ty).rest() };
        match rest {
            Some(r) => self.finish_rest(r)?,
            None if fr.dup != 0 => return Err(Error::new(Code::DuplicateKey, fr.dup)),
            None => {}
        }
        if fr.ty != Ty::NONE {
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
        }
        self.close(fr.base - fr.bitset_len(n));
        Ok(())
    }

    fn absent(&mut self, i: u32) -> Result<(), Error> {
        let fr = self.fr;
        let field = self.schemas.field(fr.ty, i);
        if self.node(self.schemas.unboxed(field.ty)).kind() != Kind::Option {
            return Err(Error::new(Code::MissingField, fr.at));
        }
        self.unbox(field.ty, fr.slot().plus(field.offset), fr.at).map(|_| ())
    }

    fn finish_rest(&mut self, i: u32) -> Result<(), Error> {
        let fr = self.fr;
        self.seen(i);
        let field = self.schemas.field(fr.ty, i);
        let u = self.schemas.unboxed(field.ty);
        let e = self.schemas.elem(u);
        let (size, align, top) = (self.node(e).size(), self.node(e).align(), self.arena.top_len());
        let stride = size + 4;
        debug_assert_eq!((top - fr.base) % stride, 0);
        let s = Staged { base: fr.base, n: (top - fr.base) / stride, size, stride, align };
        let r = self.arrange(s, e, self.node(u).kind() == Kind::List);
        if fr.dup != 0 {
            let at = match r {
                Err(x) if x.code == Code::DuplicateKey => x.offset.min(fr.dup),
                _ => fr.dup,
            };
            return Err(Error::new(Code::DuplicateKey, at));
        }
        let pair = self.unstage(s, r?, fr.at)?;
        let (_, slot) = self.unbox(field.ty, fr.slot().plus(field.offset), fr.at)?;
        self.put(slot, pair, 8);
        self.arena.truncate_top(top);
        Ok(())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum EncOp {
    #[default]
    List,
    Tuple,
    Record,
    Cased,
    Map,
}

#[derive(Clone, Copy, Default)]
struct EncFrame {
    op: EncOp,
    ty: Ty,
    off: u32,
    i: u32,
    n: u32,
    j: u32,
    aux: Ty,
    skip: u32,
}

/// The number of [`Frames`] that are zeroed on each call.
const NEAR: usize = 8;

/// The frames of the encoder. Those past the first [`NEAR`] are zeroed only when a value nests
/// deeper, because zeroing them all took a tenth of the encode of a small value.
struct Frames {
    near: [EncFrame; NEAR],
    far: Option<[EncFrame; MAX_DEPTH as usize - NEAR]>,
}

impl core::ops::Index<usize> for Frames {
    type Output = EncFrame;

    #[inline(always)]
    fn index(&self, i: usize) -> &EncFrame {
        match i.checked_sub(NEAR) {
            None => &self.near[i],
            Some(j) => &self.far.as_ref().expect("a frame that was pushed")[j],
        }
    }
}

impl core::ops::IndexMut<usize> for Frames {
    #[inline(always)]
    fn index_mut(&mut self, i: usize) -> &mut EncFrame {
        match i.checked_sub(NEAR) {
            None => &mut self.near[i],
            Some(j) => &mut self.far.get_or_insert_with(|| [EncFrame::default(); MAX_DEPTH as usize - NEAR])[j],
        }
    }
}

struct Emit<'e, 'm, 'v, O: Output> {
    schemas: Schemas<'m>,
    mem: &'v [u8],
    out: &'e mut O,
    start: u64,
    frames: &'e mut Frames,
    depth: u32,
}

impl<'m, 'v, O: Output> Emit<'_, 'm, 'v, O> {
    fn run(&mut self, ty: Ty, off: u32) -> Result<(), Error> {
        self.begin(ty, off)?;
        while self.depth > 0 {
            let f = self.depth as usize - 1;
            match self.frames[f].op {
                EncOp::List => self.list_step(f)?,
                EncOp::Tuple => self.tuple_step(f)?,
                EncOp::Record => self.record_step(f)?,
                EncOp::Cased => self.cased_step(f)?,
                EncOp::Map => self.map_step(f)?,
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn node(&self, t: Ty) -> LayoutNode<'m> {
        self.schemas.node(t)
    }

    fn view(&self, off: u32) -> View<'v> {
        View { mem: self.mem, off }
    }

    fn fail<T>(&self, code: Code) -> Result<T, Error> {
        Err(Error::new(code, (self.out.written() - self.start) as u32))
    }

    fn deref(&self, mut t: Ty, mut off: u32) -> (Ty, u32) {
        for _ in 0..=MAX_DEPTH {
            if self.node(t).kind() != Kind::Box {
                return (t, off);
            }
            (t, off) = (self.schemas.elem(t), self.view(off).u32(0));
        }
        unreachable!("a type without a value")
    }

    fn disc(&self, n: LayoutNode<'m>, off: u32) -> u32 {
        self.view(off).uint(0, n.disc_size()) as u32
    }

    fn some(&self, n: LayoutNode<'m>, off: u32) -> Option<u32> {
        (self.view(off).u8(0) != 0).then(|| off + n.payload_offset())
    }

    fn begin(&mut self, mut t: Ty, mut off: u32) -> Result<(), Error> {
        let mut some = false;
        loop {
            let n = self.node(t);
            let next = match n.kind() {
                Kind::Box => Some((self.schemas.elem(t), self.view(off).u32(0))),
                Kind::Option => self.some(n, off).map(|p| (self.schemas.elem(t), p)),
                Kind::Variant if n.untagged() => self.untagged(t, off)?,
                _ => return self.value(t, off),
            };
            match next {
                Some(x) => (t, off) = x,
                None if some => return self.fail(Code::Unrepresentable),
                None => {
                    self.out.put(b"null");
                    return Ok(());
                }
            }
            some |= n.kind() == Kind::Option;
        }
    }

    fn leaf(&mut self, n: LayoutNode<'m>, off: u32) {
        let v = self.view(off);
        match n.kind() {
            Kind::Bool => self.out.put(if v.u8(0) != 0 { b"true" } else { b"false" }),
            Kind::S8 => self.int(v.s8(0) < 0, v.s8(0).unsigned_abs() as u64),
            Kind::S16 => self.int(v.s16(0) < 0, v.s16(0).unsigned_abs() as u64),
            Kind::S32 => self.int(v.s32(0) < 0, v.s32(0).unsigned_abs() as u64),
            Kind::S64 => self.int(v.s64(0) < 0, v.s64(0).unsigned_abs()),
            Kind::U8 | Kind::U16 | Kind::U32 | Kind::U64 => self.int(false, v.uint(0, n.size())),
            Kind::F32 => self.float(v.f32(0).to_bits() as u64, true),
            Kind::F64 => self.float(v.f64(0).to_bits(), false),
            Kind::Char => self.string(v.char(0).encode_utf8(&mut [0; 4]).as_bytes()),
            Kind::String => self.string(Str(v).bytes()),
            Kind::Enum => self.string(n.name(v.uint(0, n.size()) as u32)),
            _ => unreachable!("not a leaf"),
        }
    }

    fn value(&mut self, t: Ty, off: u32) -> Result<(), Error> {
        let n = self.node(t);
        if is_leaf(n.kind()) {
            self.leaf(n, off);
            return Ok(());
        }
        match n.kind() {
            Kind::Flags => self.flags(n, off)?,
            Kind::List if n.base64().is_some() => {
                let v = self.view(off);
                let (ptr, len) = if n.len() == 0 { (v.u32(0), v.u32(4)) } else { (off, n.len()) };
                self.out.put(b"\"");
                base64::encode(&self.mem[ptr as usize..][..len as usize], n.base64().unwrap(), self.out);
                self.out.put(b"\"");
            }
            Kind::List if !n.entries() => {
                let e = self.schemas.elem(t);
                let v = self.view(off);
                let (ptr, len) = if n.len() == 0 { (v.u32(0), v.u32(4)) } else { (off, n.len()) };
                let size = self.node(e).size();
                let f = EncFrame { op: EncOp::List, off: ptr, n: len, skip: size, ..Default::default() };
                self.open(b'[', f, t, e)?;
            }
            Kind::List | Kind::Map => self.open_map(t, off)?,
            Kind::Record => {
                let f = EncFrame { op: EncOp::Record, off, n: n.fields(), skip: NONE, ..Default::default() };
                self.open(b'{', f, t, Ty::NONE)?;
            }
            Kind::Tuple => {
                let f = EncFrame { op: EncOp::Tuple, off, n: n.fields(), ..Default::default() };
                self.open(b'[', f, t, Ty::NONE)?;
            }
            Kind::Variant if n.tag().is_some() => self.tagged(t, off)?,
            Kind::Variant | Kind::Result => {
                self.open(b'{', EncFrame { op: EncOp::Cased, off, ..Default::default() }, t, Ty::NONE)?;
                self.write_key(n.name(self.disc(n, off)));
            }
            Kind::Trusted => return self.fail(Code::Unrepresentable),
            _ => unreachable!("an option, box or untagged variant, followed by begin"),
        }
        Ok(())
    }

    fn open(&mut self, c: u8, f: EncFrame, ty: Ty, aux: Ty) -> Result<(), Error> {
        self.out.put(&[c]);
        self.frames[self.depth as usize] = EncFrame { ty, aux, ..f };
        self.depth += 1;
        Ok(())
    }

    fn close(&mut self, c: u8) -> Result<(), Error> {
        self.out.put(&[c]);
        self.depth -= 1;
        Ok(())
    }

    fn comma(&mut self) {
        if !matches!(self.out.last_byte(), Some(b'[' | b'{')) {
            self.out.put(b",");
        }
    }

    fn write_key(&mut self, k: &[u8]) {
        self.comma();
        self.string(k);
        self.out.put(b":");
    }

    fn list_step(&mut self, f: usize) -> Result<(), Error> {
        let fr = self.frames[f];
        if fr.i == fr.n {
            return self.close(b']');
        }
        let e = fr.aux;
        let el = self.node(e);
        if is_leaf(el.kind()) {
            debug_assert_eq!(fr.i, 0);
            for i in 0..fr.n {
                if i > 0 {
                    self.out.put(b",");
                }
                self.leaf(el, fr.off + i * fr.skip);
            }
            self.frames[f].i = fr.n;
            return self.close(b']');
        }
        self.frames[f].i += 1;
        self.comma();
        self.begin(e, fr.off + fr.i * fr.skip)
    }

    fn tuple_step(&mut self, f: usize) -> Result<(), Error> {
        let fr = self.frames[f];
        if fr.i == fr.n {
            return self.close(b']');
        }
        self.frames[f].i += 1;
        self.comma();
        let field = self.schemas.field(fr.ty, fr.i);
        self.begin(field.ty, fr.off + field.offset)
    }

    fn cased_step(&mut self, f: usize) -> Result<(), Error> {
        let fr = self.frames[f];
        if fr.i == 1 {
            return self.close(b'}');
        }
        self.frames[f].i = 1;
        let t = fr.ty;
        let n = self.node(t);
        match self.schemas.chosen(t, self.view(fr.off)).1 {
            Some(p) => self.begin(p, fr.off + n.payload_offset()),
            None => {
                self.out.put(b"null");
                Ok(())
            }
        }
    }

    fn open_map(&mut self, t: Ty, off: u32) -> Result<(), Error> {
        let e = self.schemas.elem(t);
        let size = self.node(e).size();
        let (ptr, len) = (self.view(off).u32(0), self.view(off).u32(4));
        let f = EncFrame { op: EncOp::Map, off: ptr, n: len, skip: size, ..Default::default() };
        self.open(b'{', f, t, e)?;
        if self.node(t).kind() == Kind::List {
            self.entries_unique(e, ptr, len, size)?;
        }
        Ok(())
    }

    fn map_step(&mut self, f: usize) -> Result<(), Error> {
        let fr = self.frames[f];
        if fr.i == fr.n {
            return self.close(b'}');
        }
        self.frames[f].i += 1;
        self.entry(fr.aux, fr.off + fr.i * fr.skip, None)
    }

    fn entries_unique(&mut self, e: Ty, ptr: u32, n: u32, size: u32) -> Result<(), Error> {
        let keys =
            Keys { mem: self.mem, bytes: self.mem, first: ptr as usize, stride: size as usize, path: self.schemas.key(e) };
        if keys.ascend(n) {
            return Ok(());
        }
        let repeat = self.out.scratch(4 * n as usize, |words| {
            let words = words.as_chunks_mut().0;
            keys.sort(words);
            keys.repeat(words)
        });
        let Some(repeat) = repeat else { return self.fail(Code::TooLarge) };
        let Some(i) = repeat else { return Ok(()) };
        self.write_key(key_text(keys.get(i), &mut [0; 21]));
        self.fail(Code::DuplicateKey)
    }

    fn entry(&mut self, e: Ty, off: u32, rest: Option<(Ty, Ty)>) -> Result<(), Error> {
        let mem = self.mem;
        let mut buf = [0; 21];
        let k = key_text(self.schemas.key(e).read(mem, &mem[off as usize..]), &mut buf);
        self.write_key(k);
        if let Some((rec, variant)) = rest {
            let tag = variant != Ty::NONE && Some(k) == self.node(variant).tag();
            if tag || self.node(rec).find(k).is_some() {
                return self.fail(Code::DuplicateKey);
            }
        }
        let (r, roff) = self.deref(e, off);
        let vf = self.schemas.field(r, 1);
        self.begin(vf.ty, roff + vf.offset)
    }

    fn record_step(&mut self, f: usize) -> Result<(), Error> {
        let fr = self.frames[f];
        let (ty, variant, mut i, mut j) = (fr.ty, fr.aux, fr.i, fr.j);
        while i < fr.n {
            let (r, field) = (self.node(ty), self.schemas.field(ty, i));
            let (t, at) = self.deref(field.ty, fr.off + field.offset);
            let u = self.node(t);
            match r.field_name(i) {
                _ if i == fr.skip => {}
                Some(_) if u.kind() == Kind::Option && self.some(u, at).is_none() => {}
                Some(name) => {
                    self.write_key(name);
                    if !is_leaf(u.kind()) {
                        self.frames[f].i = i + 1;
                        return self.begin(t, at);
                    }
                    self.leaf(u, at);
                }
                None => {
                    let e = self.schemas.elem(t);
                    let (ptr, len, size) = (self.view(at).u32(0), self.view(at).u32(4), self.node(e).size());
                    if j < len {
                        if j == 0 && u.kind() == Kind::List {
                            self.entries_unique(e, ptr, len, size)?;
                        }
                        (self.frames[f].i, self.frames[f].j) = (i, j + 1);
                        return self.entry(e, ptr + j * size, Some((ty, variant)));
                    }
                }
            }
            (i, j) = (i + 1, 0);
        }
        self.frames[f].i = i;
        self.close(b'}')
    }

    fn tagged(&mut self, t: Ty, off: u32) -> Result<(), Error> {
        let n = self.node(t);
        let tag = n.tag().expect("a tagged variant");
        let (i, payload) = self.schemas.chosen(t, self.view(off));
        let payload = payload.map(|p| self.deref(p, off + n.payload_offset()));
        let (name, skip) = match payload {
            Some((r, roff)) if n.fallback() == Some(i) => {
                let fi = self.node(r).find(tag).unwrap();
                let field = self.schemas.field(r, fi);
                let (_, so) = self.deref(field.ty, roff + field.offset);
                let s = Str(self.view(so)).bytes();
                if n.find(s).is_some() {
                    return self.fail(Code::Unrepresentable);
                }
                (s, fi)
            }
            _ => (n.name(i), NONE),
        };
        if n.shorthand() && payload.is_none_or(|(r, roff)| self.bare(r, roff, skip)) {
            self.string(name);
            return Ok(());
        }
        let (ty, roff, fields) = match payload {
            Some((r, roff)) => (r, roff, self.node(r).fields()),
            None => (Ty::NONE, 0, 0),
        };
        let f = EncFrame { op: EncOp::Record, off: roff, n: fields, skip, ..Default::default() };
        self.open(b'{', f, ty, t)?;
        self.write_key(tag);
        self.string(name);
        Ok(())
    }

    fn bare(&self, r: Ty, off: u32, skip: u32) -> bool {
        let n = self.node(r);
        (0..n.fields()).all(|i| {
            let f = self.schemas.field(r, i);
            let (t, at) = self.deref(f.ty, off + f.offset);
            let ft = self.node(t);
            match n.rest() == Some(i) {
                _ if i == skip => true,
                false => ft.kind() == Kind::Option && self.some(ft, at).is_none(),
                _ => self.view(at).u32(4) == 0,
            }
        })
    }

    fn untagged(&mut self, t: Ty, off: u32) -> Result<Option<(Ty, u32)>, Error> {
        let n = self.node(t);
        let (i, Some(p)) = self.schemas.chosen(t, self.view(off)) else { return Ok(None) };
        let po = off + n.payload_offset();
        let (u, uo) = self.deref(p, po);
        let v = self.view(uo);
        let other = n.class(3).is_some_and(|c| c != i);
        let quoted = match self.node(u).kind() {
            Kind::S64 => v.s64(0).unsigned_abs() > SAFE_MAX && other,
            Kind::U64 => v.u64(0) > SAFE_MAX && other,
            Kind::F32 => !v.f32(0).is_finite(),
            Kind::F64 => !v.f64(0).is_finite(),
            _ => false,
        };
        if quoted {
            return self.fail(Code::Unrepresentable);
        }
        Ok(Some((p, po)))
    }

    fn flags(&mut self, n: LayoutNode<'m>, off: u32) -> Result<(), Error> {
        let bits = self.view(off).uint(0, n.size());
        self.out.put(b"[");
        for (i, name) in n.names().enumerate() {
            if bits >> i & 1 == 1 {
                self.comma();
                self.string(name);
            }
        }
        self.out.put(b"]");
        Ok(())
    }

    fn string(&mut self, s: &[u8]) {
        write_string(self.out, s)
    }

    fn int(&mut self, neg: bool, m: u64) {
        write_int(self.out, neg, m)
    }

    fn float(&mut self, bits: u64, single: bool) {
        write_float(self.out, bits, single)
    }
}

pub(crate) fn write_string(out: &mut impl Output, s: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.put(b"\"");
    let mut i = 0;
    while i < s.len() {
        let run = plain_run(&s[i..]);
        out.put(&s[i..i + run]);
        i += run;
        let Some(&c) = s.get(i) else { break };
        match c {
            b'"' => out.put(b"\\\""),
            b'\\' => out.put(b"\\\\"),
            b'\n' => out.put(b"\\n"),
            b'\r' => out.put(b"\\r"),
            b'\t' => out.put(b"\\t"),
            0x08 => out.put(b"\\b"),
            0x0c => out.put(b"\\f"),
            c => out.put(&[b'\\', b'u', b'0', b'0', HEX[c as usize >> 4], HEX[c as usize & 15]]),
        }
        i += 1;
    }
    out.put(b"\"");
}

pub(crate) fn write_int(out: &mut impl Output, neg: bool, m: u64) {
    let mut buf = [0; 21];
    let s = itoa(&mut buf, neg, m);
    if m > SAFE_MAX {
        write_string(out, s);
    } else {
        out.put(s);
    }
}

/// Writes the float `bits`, an `f32` if `single`, as the `Number::toString` of ECMAScript does. NaN
/// and the infinities are strings.
pub(crate) fn write_float(out: &mut impl Output, bits: u64, single: bool) {
    let x = if single { f32::from_bits(bits as u32) as f64 } else { f64::from_bits(bits) };
    if !x.is_finite() {
        return out.put(match x {
            f64::INFINITY => b"\"Infinity\"",
            f64::NEG_INFINITY => b"\"-Infinity\"",
            _ => b"\"NaN\"",
        });
    }
    let (digits, x10) = shortest(bits, single);
    let (digits, n) = (digits.as_bytes(), x10 + 1);
    let k = digits.len();
    let zeros = |m: i32| &[b'0'; 21][..m as usize];
    if x.is_sign_negative() {
        out.put(b"-");
    }
    if k as i32 <= n && n <= 21 {
        out.put(digits);
        out.put(zeros(n - k as i32));
    } else if 0 < n && n <= 21 {
        out.put(&digits[..n as usize]);
        out.put(b".");
        out.put(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.put(b"0.");
        out.put(zeros(-n));
        out.put(digits);
    } else {
        out.put(&digits[..1]);
        if k > 1 {
            out.put(b".");
            out.put(&digits[1..]);
        }
        out.put(b"e");
        out.put(if n > 0 { b"+" } else { b"-" });
        out.put(itoa(&mut [0; 21], false, x10.unsigned_abs() as u64));
    }
}

/// The float nearest to `text`, which is digits with an optional sign, point and exponent. A tie
/// goes to the even float, and a number past the largest float is an infinity.
pub(crate) fn nearest<F: FromStr<Err = ParseFloatError>>(text: &str) -> F {
    // `parse` misreads an exponent of 655,360 or more. In a shorter text such a number is still 0
    // or an infinity.
    if text.len() < 655_360 {
        return text.parse().expect("a number");
    }
    let (mantissa, e) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let past = if e.starts_with('-') { i64::MIN / 2 } else { i64::MAX / 2 };
    let point = mantissa.find('.').unwrap_or(mantissa.len());
    let first = mantissa.find(|c| matches!(c, '1'..='9')).unwrap_or(mantissa.len());
    let x10 = e.parse().unwrap_or(past) + point as i64 - first as i64 + (first > point) as i64;
    // A tie between two floats has at most 768 digits. Past those, any digit but 0 breaks the tie.
    let mut digits = mantissa[first..].bytes().filter(|&b| b != b'.');
    let mut near = String::from(if text.starts_with('-') { "-0." } else { "0." });
    near.extend(digits.by_ref().take(768).map(char::from));
    near.push(if digits.any(|b| b != b'0') { '1' } else { '0' });
    write!(near, "e{}", x10.clamp(-9999, 9999)).unwrap();
    near.parse().expect("a number")
}

/// The shortest digits that read back as the finite float `bits`, an `f32` if `single`, without its
/// sign, and the decimal exponent of the first digit. A tie goes to the even digits, as in
/// ECMAScript and Go.
pub(crate) fn shortest(bits: u64, single: bool) -> (Short, i32) {
    let bits = bits & !(1 << if single { 31 } else { 63 });
    let mut e = Short::default();
    if single {
        write!(e, "{:e}", f32::from_bits(bits as u32)).unwrap();
    } else {
        write!(e, "{:e}", f64::from_bits(bits)).unwrap();
    }
    e.even(bits, single);
    let (mantissa, x10) = e.as_str().split_once('e').expect("{:e} writes an exponent");
    let mut digits = Short::default();
    mantissa.split('.').for_each(|d| digits.put(d.as_bytes()));
    (digits, x10.parse().expect("{:e} writes an integer exponent"))
}

/// A text of at most 32 bytes, such as a number.
#[derive(Default)]
pub(crate) struct Short {
    b: [u8; 32],
    n: usize,
}

impl Short {
    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.b[..self.n]
    }

    pub(crate) fn as_str(&self) -> &str {
        core::str::from_utf8(self.as_bytes()).expect("a number is ASCII")
    }

    /// Breaks a tie as ECMAScript does. Of two shortest digit strings that are equally close to the
    /// value, ECMAScript takes the even one and `{:e}` the upper one. So this moves an odd last
    /// digit to its even neighbour, if the value is their midpoint and the neighbour reads back.
    /// Just below a power of two the neighbour may not read back, because the gap between floats
    /// halves there.
    fn even(&mut self, bits: u64, single: bool) {
        let e = self.b[..self.n].iter().position(|&c| c == b'e').unwrap();
        let last = self.b[e - 1];
        if last.is_multiple_of(2) {
            return;
        }
        let Some(m) = midpoint(bits, single) else {
            return;
        };
        let digits = self.b[..e].iter().filter(|c| c.is_ascii_digit());
        let k = digits.clone().count();
        let mut buf = [0; 21];
        let exact = itoa(&mut buf, false, m);
        if exact.len() != k + 1 {
            return;
        }
        assert!(digits.zip(exact).take(k - 1).all(|(a, b)| a == b));
        let next = match exact[k - 1] {
            d if d == last => last + 1,
            d => {
                assert_eq!(d + 1, last);
                last - 1
            }
        };
        if next > b'9' {
            return;
        }
        self.b[e - 1] = next;
        let text = self.as_str();
        let back =
            if single { text.parse::<f32>().unwrap().to_bits() as u64 } else { text.parse::<f64>().unwrap().to_bits() };
        if back != bits {
            self.b[e - 1] = last;
        }
    }
}

/// The significant digits of the exact value of the finite float `bits`, if there are at most 18
/// and the last is 5. Only such a value can be the midpoint of two digit strings of at most 17
/// digits.
///
/// For an odd `m`, the digits of `m × 2^e` are those of `m × 5^-e` if `e < 0`, which are more than
/// 18 if `e < -25`. Otherwise the value ends in 5 only if `5^(e+1)` divides `m < 2^53`, so `e ≤
/// 21`.
fn midpoint(bits: u64, single: bool) -> Option<u64> {
    let (frac, exp, bias) = if single { (23, 8, 150) } else { (52, 11, 1075) };
    let f = bits & ((1 << frac) - 1);
    let b = (bits >> frac) & ((1 << exp) - 1);
    let (m, e) = if b == 0 { (f, 1 - bias) } else { (f | 1 << frac, b as i32 - bias) };
    if m == 0 {
        return None;
    }
    let (m, e) = (m >> m.trailing_zeros(), e + m.trailing_zeros() as i32);
    if !(-25..=21).contains(&e) {
        return None;
    }
    if e < 0 {
        let n = m as u128 * 5u128.pow(e.unsigned_abs());
        (n < 10u128.pow(18)).then_some(n as u64)
    } else {
        let p = 5u64.pow(e as u32);
        (m % (p * 5) == 0).then_some(m / p)
    }
}

impl fmt::Write for Short {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.put(s.as_bytes());
        Ok(())
    }
}

impl Output for Short {
    fn put(&mut self, b: &[u8]) {
        self.b[self.n..self.n + b.len()].copy_from_slice(b);
        self.n += b.len();
    }

    fn written(&self) -> u64 {
        self.n as u64
    }

    fn last_byte(&self) -> Option<u8> {
        self.as_bytes().last().copied()
    }

    fn scratch<R>(&mut self, _: usize, _: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        unreachable!("a short text has no keys to sort")
    }
}

#[cfg(all(test, feature = "compile"))]
mod tests {
    use crate::common::tree;
    use crate::view::View;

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

    #[test]
    fn decode_in_a_builder() {
        use crate::schemas::leak_link;
        use crate::view::{Arena, Place};
        let doc = br#"{"$schema":"laze:schema","$package":"example:case","names":{"$type":"list","of":"string"}}"#;
        let t = leak_link(doc).get("names").unwrap();
        let mut a = Arena::new();
        let list = a.alloc_raw(8, 4).unwrap();
        let e = a.stage(0, 0, 4).unwrap();
        Place { arena: &mut a, off: e }.put_u32(0, 7);
        let mut work = Arena::new();
        assert_eq!(super::decode(t, br#"["a",1]"#, &mut a).map_err(|e| e.code), Err(super::Code::WrongType));
        let off = super::decode(t, br#"["a","b"]"#, &mut a).unwrap();
        let (ptr, n) = a.finish(0, 1, 4, 4, None).unwrap();
        let mut p = Place { arena: &mut a, off: list };
        p.put_u32(0, ptr);
        p.put_u32(4, n);
        let mem = a.as_bytes();
        let u32_at = |at: u32| crate::linked::u32_at(mem, at as usize);
        assert_eq!((u32_at(list + 4), u32_at(u32_at(list))), (1, 7));
        let mut out = Vec::new();
        super::encode(&mut work, t, View { mem, off }, &mut out).unwrap();
        assert_eq!(out, br#"["a","b"]"#);
    }

    #[test]
    fn pointer_of_text_decoding_did_not_read() {
        let deep = [b'['; 65];
        for text in [&b"]"[..], b"1,", b"{}}", &deep] {
            let r = std::panic::catch_unwind(|| super::decode_pointer(text, super::Error::new(super::Code::Syntax, text.len() as u32), &mut Vec::new()));
            let msg = *r.expect_err("a panic").downcast::<&str>().expect("a message");
            assert!(msg.contains("text decoding did not read"), "{msg}");
        }
    }

    #[test]
    fn text_in_pieces() {
        use crate::link::{Refused, Source};
        use crate::schemas::leak_link;
        use crate::view::Arena;
        use crate::RESERVED;
        struct Pieces<'a> {
            text: &'a [u8],
            sizes: core::iter::Cycle<core::slice::Iter<'a, usize>>,
        }
        impl Source for Pieces<'_> {
            fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
                let n = (*self.sizes.next().unwrap()).min(buf.len()).min(self.text.len());
                buf[..n].copy_from_slice(&self.text[..n]);
                self.text = &self.text[n..];
                Ok(n)
            }
        }
        let doc = br#"{"$schema":"laze:schema","$package":"example:case",
            "shape":{"$type":"variant","$json":{"tag":"kind"},"circle":"circle","named":"named"},
            "circle":{"$type":"record","r":"f64","note":"string"},
            "named":{"$type":"record","name":"string","tags":{"$type":"map","key":"string","value":"u32"}},
            "shapes":{"$type":"list","of":"shape"}}"#;
        let shapes = leak_link(doc).get("shapes").unwrap();
        let shape = |i: usize| match i % 2 {
            0 => format!(r#"{{"note":"{}\u00e9\n","r":{i}.5e1,"kind":"circle"}}"#, "x".repeat(i % 97)),
            _ => format!(r#"{{"kind":"named","name":"n{i}","tags":{{"a":{i},"b\"c":2}}}}"#),
        };
        let text = format!("[{}]", (0..4000).map(shape).collect::<Vec<_>>().join(", "));
        assert!(text.len() > 4 * super::WINDOW);
        let mut whole = Arena::new();
        let want = super::decode(shapes, text.as_bytes(), &mut whole);
        assert!(want.is_ok(), "{want:?}");
        for sizes in [&[1][..], &[3, 7], &[super::WINDOW - 1, 5]] {
            let mut a = Arena::new();
            let text = &mut Pieces { text: text.as_bytes(), sizes: sizes.iter().cycle() };
            let got = super::decode_from(&mut Arena::new(), shapes, text, &mut a);
            assert_eq!((got, a.as_bytes()), (want, whole.as_bytes()), "{sizes:?}");
        }
        let window = || Arena::with_max(RESERVED + super::WINDOW as u32);
        assert_eq!(super::decode_from(&mut window(), shapes, &mut text.as_bytes(), &mut Arena::new()), want);
        let tags: Vec<String> = (0..3000).map(|i| format!(r#""k{i}":{i}"#)).collect();
        let (tags, too_large) = (tags.join(","), Err(super::Code::TooLarge));
        let first = format!(r#"[{{"kind":"named","name":"n","tags":{{{tags}}}}}]"#);
        let last = format!(r#"[{{"name":"n","tags":{{{tags}}},"kind":"named"}}]"#);
        assert!(first.len() > super::WINDOW);
        let decode = |text: &str| super::decode_from(&mut window(), shapes, &mut text.as_bytes(), &mut Arena::new()).map_err(|e| e.code);
        assert!(decode(&first).is_ok());
        assert_eq!(decode(&last), too_large, "the window keeps the object while it finds the tag");
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn a_text_past_the_limit() {
        use crate::view::Arena;
        let text = vec![0; 1 << 32];
        let e = super::decode(crate::formats::meta::TYPE_SCHEMA, &text, &mut Arena::new()).unwrap_err();
        assert_eq!(e, super::Error::new(super::Code::TooLarge, 0));
    }

    #[test]
    fn the_nearest_to_a_long_number() {
        for n in [655_300, 700_000] {
            let zeros = "0".repeat(n);
            let e = n + 1;
            for (text, want) in [
                (format!("1{zeros}e-{n}"), 1.0),
                (format!("-15{zeros}E-{e}"), -1.5),
                (format!("0.{zeros}25e+{e}"), 2.5),
                (format!("0.{zeros}e99999999999999999999"), 0.0),
                (format!("1.{zeros}e-99999999999999999999"), 0.0),
                (format!("1.{zeros}e99999999999999999999"), f64::INFINITY),
                (format!("9007199254740993.{zeros}"), 9007199254740992.0),
                (format!("9007199254740993.{zeros}1"), 9007199254740994.0),
            ] {
                assert_eq!(super::nearest::<f64>(&text), want, "{}, {n} zeros", text.replace(&zeros, ""));
            }
        }
    }

    #[test]
    fn text_ends_with_the_window() {
        use crate::schemas::leak_link;
        use crate::view::Arena;
        let doc = br#"{"$schema":"laze:schema","$package":"example:case",
            "strs":{"$type":"list","of":"string"},"nums":{"$type":"list","of":"f64"},
            "tags":{"$type":"map","key":"string","value":"u32"}}"#;
        let l = leak_link(doc);
        for (name, open, item) in [("strs", "[", r#""a]","#), ("nums", "[", "1.5e1,"), ("tags", "{", r#""a":1,"#)] {
            let t = l.get(name).unwrap();
            for pad in 0..item.len() {
                let text = format!("{}{open}{}", " ".repeat(pad), item.repeat(super::WINDOW));
                let text = &text.as_bytes()[..super::WINDOW];
                let want = super::decode(t, text, &mut Arena::new());
                assert!(want.is_err());
                let got = super::decode_from(&mut Arena::new(), t, &mut &*text, &mut Arena::new());
                assert_eq!(got, want, "{name} {pad}");
            }
        }
    }

    #[test]
    fn a_long_option_chain() {
        use crate::schemas::leak_link;
        use crate::view::Arena;
        use core::fmt::Write as _;
        let n = 66_000;
        let mut doc = String::from(r#"{"$schema":"laze:schema","$package":"example:case""#);
        for i in 0..n {
            write!(doc, r#","o{i}":{{"$type":"option","of":"o{}"}}"#, i + 1).unwrap();
        }
        write!(doc, r#","o{n}":"u8"}}"#).unwrap();
        let t = leak_link(doc.as_bytes()).get("o0").unwrap();
        let mut a = Arena::new();
        let mut work = Arena::new();
        let off = super::decode(t, b"7", &mut a).unwrap();
        let mut out = Vec::new();
        super::encode(&mut work, t, View { mem: a.as_bytes(), off }, &mut out).unwrap();
        assert_eq!(out, b"7");
    }
}
