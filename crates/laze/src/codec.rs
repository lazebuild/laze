//! What the JSON and the CBOR codec share. A codec reads its own syntax from a [`input::Reader`], and
//! [`build::Build`] puts the value in an arena. To encode, it walks a [`walk::Value`] and writes its
//! own syntax to an [`output::Output`].

use core::fmt;

use crate::formats::layout::NodeKind as Kind;

pub(crate) mod build;
pub(crate) mod input;
pub(crate) mod node;
pub(crate) mod output;
pub(crate) mod walk;

/// Stands for no index, no position or no count.
pub(crate) const NONE: u32 = u32::MAX;

pub(crate) const NAN64: u64 = 0x7ff8_0000_0000_0000;
pub(crate) const NAN32: u32 = 0x7fc0_0000;

/// What is wrong with a message or with a value (`spec/json.md` Errors, `spec/cbor.md` Errors).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Code {
    /// The input is not well formed, or has more after the value.
    Syntax = 1,
    /// A string is not UTF-8. In JSON it can also have an escape for half of a surrogate pair.
    BadUtf8,
    /// The input, a string, a list or the arena is larger than it may be.
    TooLarge,
    /// The input has a value of a type that the schema type does not take.
    WrongType,
    /// A tuple, a list of fixed length, or the object, map or array of a variant has the wrong number
    /// of items. Or a `char` is not one character.
    WrongLength,
    /// A number does not fit its type.
    OutOfRange,
    /// An object or map has a key twice.
    DuplicateKey,
    /// A list of flags has a flag twice.
    DuplicateFlag,
    /// A record has no field of this name.
    UnknownKey,
    /// A variant or enum has no such case, or flags no such flag.
    UnknownCase,
    /// An object, map or array lacks a field that is not an option, or its tag.
    MissingField,
    /// A key is not a value of the key type.
    BadKey,
    /// Nothing decodes to the value.
    Unrepresentable,
    /// A string of JSON is not base64 text in the alphabet of the list.
    BadBase64,
    /// The value nests more than [`MAX_DEPTH`](crate::view::MAX_DEPTH) levels.
    DepthLimit,
    /// The source refused a read, the sink a write, or the allocator of the output more memory.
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
    /// The byte offset of the fault, in the message that a decode read or an encode wrote.
    pub offset: u32,
}

impl Error {
    #[inline(always)]
    pub(crate) fn new(code: Code, offset: u32) -> Self {
        Error { code, offset }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.code, self.offset)
    }
}

impl core::error::Error for Error {}

/// Whether a value of the kind `k` holds no other value.
#[inline(always)]
pub(crate) fn is_leaf(k: Kind) -> bool {
    k.is_primitive() || k == Kind::Enum
}

/// The bits of an integer of the kind `k`, which is `n`, or `-1 - n` if `neg`. None if it is out of
/// range.
#[inline(always)]
pub(crate) fn int_bits(k: Kind, neg: bool, n: u64) -> Option<u64> {
    let (bits, signed) = match k {
        Kind::S8 => (7, true),
        Kind::U8 => (8, false),
        Kind::S16 => (15, true),
        Kind::U16 => (16, false),
        Kind::S32 => (31, true),
        Kind::U32 => (32, false),
        Kind::S64 => (63, true),
        _ => (64, false),
    };
    let fits = (signed || !neg) && (bits == 64 || n >> bits == 0);
    fits.then_some(if neg { !n } else { n })
}

/// Writes `s` as a reference token of an RFC 6901 pointer.
pub(crate) fn write_token(out: &mut impl fmt::Write, s: &str) -> fmt::Result {
    for c in s.chars() {
        match c {
            '~' => out.write_str("~0")?,
            '/' => out.write_str("~1")?,
            c => out.write_char(c)?,
        }
    }
    Ok(())
}

/// Writes a part of a key as [`write_token`] does. A key of an encoded value may hold bytes that are
/// not UTF-8, and each such sequence is written as U+FFFD.
pub(crate) fn write_token_bytes(out: &mut impl fmt::Write, s: &[u8]) -> fmt::Result {
    s.utf8_chunks().try_for_each(|c| {
        write_token(out, c.valid())?;
        out.write_str(if c.invalid().is_empty() { "" } else { "\u{fffd}" })
    })
}

/// The length of a string that is short. Its check and its copy take a block of this size, because a
/// loop over a short length costs more.
pub(crate) const SHORT: usize = 64;

/// Whether the first `n` bytes of `b` are UTF-8.
#[inline(always)]
pub(crate) fn is_utf8(b: &[u8], n: usize) -> bool {
    const HIGH_BITS: [u8; 2 * SHORT] = {
        let mut bits = [0; 2 * SHORT];
        bits.first_chunk_mut::<SHORT>().unwrap().copy_from_slice(&[0x80; SHORT]);
        bits
    };
    if n > SHORT {
        return b[..n].is_ascii() || core::str::from_utf8(&b[..n]).is_ok();
    }
    let Some(block) = b.first_chunk::<SHORT>() else {
        return b[..n].is_ascii() || is_short_utf8(&b[..n]);
    };
    let bits: &[u8; SHORT] = HIGH_BITS[SHORT - n..].first_chunk().expect("the bits of n bytes");
    // In words, because a Wasm module is built without vectors.
    let words = block.as_chunks().0.iter().zip(bits.as_chunks().0);
    let high = words.fold(0, |high, (b, bits)| high | (u128::from_le_bytes(*b) & u128::from_le_bytes(*bits)));
    high == 0 || is_short_utf8(&b[..n])
}

/// Runs the states of [`UTF8`] over `s`. It has no branch for each character.
fn is_short_utf8(s: &[u8]) -> bool {
    s.iter().fold(0, |state, &b| UTF8[b as usize] >> (state & 63)) & 63 == 0
}

/// For each byte, the next state after each state, 6 bits at 6 times the state. State 0 is between two
/// characters, and state 1 is an error. The others are in a character. States 2 to 4 are due 1 to 3
/// more bytes, and states 5 to 8 follow a byte that limits the next one.
static UTF8: [u64; 256] = {
    let mut rows = [0; 256];
    let mut b = 0;
    while b < 256 {
        let mut state = 0;
        while state < 9 {
            let next: u64 = match (state, b) {
                (0, 0..=0x7f) => 0,
                (0, 0xc2..=0xdf) => 2,
                (0, 0xe0) => 5,
                (0, 0xed) => 6,
                (0, 0xe1..=0xef) => 3,
                (0, 0xf0) => 7,
                (0, 0xf1..=0xf3) => 4,
                (0, 0xf4) => 8,
                (2, 0x80..=0xbf) => 0,
                (3, 0x80..=0xbf) | (5, 0xa0..=0xbf) | (6, 0x80..=0x9f) => 2,
                (4, 0x80..=0xbf) | (7, 0x90..=0xbf) | (8, 0x80..=0x8f) => 3,
                _ => 1,
            };
            rows[b] |= (6 * next) << (6 * state);
            state += 1;
        }
        b += 1;
    }
    rows
};

/// The code point of the UTF-8 text `s`, if it is one character.
pub(crate) fn only_char(s: &[u8]) -> Option<u32> {
    let mut cs = core::str::from_utf8(s).expect("text that was checked").chars();
    cs.next().filter(|_| cs.next().is_none()).map(u32::from)
}

#[cfg(test)]
mod tests {
    use super::{is_utf8, SHORT};

    /// Each byte that the rules of UTF-8 name, and the one next to it.
    const EDGES: [u8; 24] = [
        0x00, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0, 0xc1, 0xc2, 0xdf, 0xe0, 0xe1, 0xec, 0xed, 0xee, 0xef, 0xf0,
        0xf1, 0xf3, 0xf4, 0xf5, 0xff,
    ];

    #[test]
    fn utf8() {
        // At the start of a block, at its end, and across it.
        for at in [0, SHORT - 4, SHORT - 2] {
            let mut b = [0; SHORT + 8];
            for (n, i) in (1..=4).flat_map(|n| (0..EDGES.len().pow(n)).map(move |i| (n as usize, i))) {
                let s = [i, i / 24, i / 576, i / 13824].map(|i| EDGES[i % 24]);
                b[at..at + n].copy_from_slice(&s[..n]);
                let want = core::str::from_utf8(&s[..n]).is_ok();
                assert_eq!(is_utf8(&b, at + n), want, "{:x?} at {at}", &s[..n]);
                assert_eq!(is_utf8(&b[at..at + n], n), want, "{:x?} with nothing after it", &s[..n]);
            }
        }
    }
}
