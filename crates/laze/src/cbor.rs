//! Decodes and encodes values as CBOR (`spec/cbor.md`), for any [`Type`].
//!
//! - [`decode`] reads a message in memory, and [`decode_from`] reads it from a [`Source`].
//! - [`encode`] appends a message to a `Vec<u8>`, and [`encode_to`] writes it to a [`Sink`].
//!
//! A record is a map with the name of each field, for a reader that may not have the schema. With
//! [`EncodeOptions`] it can be an array of the fields in order, which is smaller and faster, for a
//! reader that has the schema. A decode takes both.
//!
//! ```
//! use laze::cbor::{self, EncodeOptions, Form};
//! use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
//! use laze::json;
//! use laze::view::{Arena, View};
//!
//! # let doc = br#"{"$schema": "laze:schema", "$package": "example:shop",
//! #     "item": {"$type": "record", "id": "u32", "name": "string", "active": "bool"}}"#;
//! # let mut a = Arena::new();
//! # let off = json::decode(TYPE_SCHEMA, doc, &mut a)?;
//! # let doc: SchemaRef = a.ref_at(off);
//! # let built = laze::schemas::build(&[a.get(doc)], &[], &mut |_| Ok(()))?;
//! # let schemas = built.schemas();
//! # let item = schemas.get("example:shop#item").unwrap();
//! let (mut work, mut values) = (Arena::new(), Arena::new());
//! let off = json::decode(item, br#"{"id": 7, "name": "pen", "active": true}"#, &mut values)?;
//! let pen = View { mem: values.as_bytes(), off };
//!
//! let mut map = Vec::new();
//! cbor::encode(&mut work, item, pen, &mut map)?;
//! assert_eq!(map, b"\xa3\x62id\x07\x64name\x63pen\x66active\xf5");
//!
//! const COMPACT: EncodeOptions = EncodeOptions::new().form(Form::Array);
//! let mut array = Vec::new();
//! COMPACT.encode(&mut work, item, pen, &mut array)?;
//! assert_eq!(array, b"\x83\x07\x63pen\xf5");
//!
//! let mut again = Arena::new();
//! cbor::decode(item, &array, &mut again)?;
//! assert_eq!(again.as_bytes(), values.as_bytes());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! An [`Error`] has the byte offset of the item at fault. [`decode_pointer`] and [`encode_pointer`]
//! turn it into an RFC 6901 pointer.
//!
//! The codec keeps no state. Reuse the arenas, and neither a decode nor an encode allocates once
//! they have grown. `docs/cbor-codec.md` describes the design.

use alloc::vec::Vec;
use core::alloc::{AllocError, Allocator};
use core::fmt::{self, Write as _};

use crate::codec::build::{decode_with, Build, Op, Slot};
use crate::codec::input::{region, Input, Reader, Streamed, Text, Whole};
use crate::codec::node::Schemas;
use crate::codec::output::{append, write_pieces, written_before, Output};
use crate::codec::walk::{self, Frame, Frames, Value};
use crate::codec::{int_bits, is_leaf, is_utf8, only_char, write_token_bytes, NAN32, NAN64, NONE};
use crate::formats::layout::NodeKind as Kind;
use crate::link::{Sink, Source};
use crate::linked::Ty;
use crate::node::{LayoutNode, Shape};
use crate::view::{Arena, KeyRef, Staged, View, MAX_BYTES, MAX_DEPTH};
use crate::Type;

mod read;

pub use crate::codec::{Code, Error};
use read::*;

// Some of the funcs here and in `read` are large and called from many places, so they are inlined
// for speed only outside Wasm, whose modules are built to be small.

/// How a message holds a value (`spec/cbor.md` Forms). A message says which it is in, so a decode
/// takes both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Form {
    /// Records are maps, and cases and flags are names. A reader needs no schema.
    #[default]
    Map,
    /// Records are arrays, and cases and flags are numbers. It is smaller and faster than
    /// [`Form::Map`], and a reader must have the schema.
    Array,
}

/// The options of an encode. [`encode`], [`encode_to`] and [`encode_pointer`] use the default ones.
///
/// ```
/// use laze::cbor::{EncodeOptions, Form};
///
/// const COMPACT: EncodeOptions = EncodeOptions::new().form(Form::Array);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EncodeOptions {
    form: Form,
}

impl EncodeOptions {
    /// The default options, whose form is [`Form::Map`].
    pub const fn new() -> EncodeOptions {
        EncodeOptions { form: Form::Map }
    }

    /// Sets the form of the message.
    pub const fn form(mut self, form: Form) -> EncodeOptions {
        self.form = form;
        self
    }

    /// Encodes as [`encode`] does, with these options.
    pub fn encode<A: Allocator>(self, work: &mut Arena, ty: Type<'_>, v: View<'_>, data: &mut Vec<u8, A>) -> Result<(), Error> {
        append(work, data, |out| self.emit(ty, v, out))
    }

    /// Encodes as [`encode_to`] does, with these options.
    pub fn encode_to(self, work: &mut Arena, ty: Type<'_>, v: View<'_>, data: &mut dyn Sink) -> Result<(), Error> {
        write_pieces(work, data, |out| self.emit(ty, v, out))
    }

    /// The pointer that [`encode_pointer`] gives, for an error of an encode with these options.
    pub fn encode_pointer(self, work: &Arena, ty: Type<'_>, v: View<'_>, e: Error) -> Result<impl fmt::Display + use<>, AllocError> {
        let data = written_before(e.offset, work.heap(), |out| self.emit(ty, v, out))?;
        Ok(fmt::from_fn(move |f| write!(f, "{}", decode_pointer(&data, e))))
    }

    fn emit(self, ty: Type<'_>, v: View<'_>, out: &mut impl Output) -> Result<(), Error> {
        let (value, root) = Value::new(ty, v.mem);
        Emit { v: value, form: self.form, out, frames: &mut Frames::new() }.run(root, v.off)
    }
}

/// Decodes the CBOR `data` as a value of `ty` in `arena`, and returns the offset of the value. On
/// failure the values in the arena stay as they were.
///
/// A short message can decode to a much larger value, such as an empty map to a record of many
/// options. For a message that you do not trust, set a max with [`Arena::with_max`]. A larger value
/// fails with [`Code::TooLarge`]. A max does not bound the time, because a message can repeat a
/// member. The time grows at most with the length of the message times the number of fields of the
/// widest record.
///
/// You can call this while a [`Builder`](crate::view::Builder) of the arena is open, as if it were
/// a nested builder.
pub fn decode(ty: Type<'_>, data: &[u8], arena: &mut Arena) -> Result<u32, Error> {
    if u32::try_from(data.len()).is_err() {
        return Err(Error::new(Code::TooLarge, 0));
    }
    decode_input(ty, Whole(data), arena)
}

/// Decodes the CBOR that `data` reads, with the result that [`decode`] has for the same message.
///
/// The message passes through a window in `work`, which is 16 KiB at first. The window grows only for
/// a longer name or text of a `char`, or for the map of a tagged variant whose tag is not the first
/// member. The maxes of `arena` and `work` bound the memory of a decode, whatever the length of the
/// message.
///
/// Fails with [`Code::TooLarge`] if `work` has no room for the window, and with [`Code::Refused`]
/// if `data` refuses a read.
pub fn decode_from(work: &mut Arena, ty: Type<'_>, data: &mut dyn Source, arena: &mut Arena) -> Result<u32, Error> {
    decode_input(ty, Streamed::new(data, work), arena)
}

fn decode_input<I: Input>(ty: Type<'_>, input: I, arena: &mut Arena) -> Result<u32, Error> {
    decode_with(arena, |arena| {
        let schemas = Schemas(ty.schemas);
        let mut run = Run { src: Reader::new(input), to: Build::new(schemas, 0, arena), past: None };
        let r = run.run(schemas.at(ty.schema, ty.index));
        run.src.input.failed().map_or(r, Err)
    })
}

/// Appends the valid value of `ty` at `v` to `data` as CBOR, in [`Form::Map`]. On failure `data`
/// stays as it was. [`EncodeOptions::encode`] takes another form.
///
/// A value that no message decodes to, such as one of a trusted type, fails with
/// [`Code::Unrepresentable`].
///
/// It uses `work` only for a list of entries whose keys are not in ascending order, to look for a
/// repeated key. That takes 4 bytes for each entry, and fails with [`Code::TooLarge`] if `work` has
/// no room. An encode also fails with [`Code::Refused`] if the allocator of `data` refuses.
pub fn encode<A: Allocator>(work: &mut Arena, ty: Type<'_>, v: View<'_>, data: &mut Vec<u8, A>) -> Result<(), Error> {
    EncodeOptions::new().encode(work, ty, v, data)
}

/// Writes the valid value of `ty` at `v` to `data`, with the result that [`encode`] has. It writes
/// at most 4 KiB at once. If it fails, discard what it wrote.
///
/// Fails with [`Code::Refused`] if `data` refuses a write, and with [`Code::TooLarge`] if `work`
/// has no room for 4 KiB and for what [`encode`] needs.
pub fn encode_to(work: &mut Arena, ty: Type<'_>, v: View<'_>, data: &mut dyn Sink) -> Result<(), Error> {
    EncodeOptions::new().encode_to(work, ty, v, data)
}

/// The RFC 6901 pointer of `e`, where [`encode`] or [`encode_to`] returned `e` for this value. `e` is
/// not [`Code::Refused`].
///
/// This encodes the value again up to the error, into a new buffer on the heap of `work`. Fails if
/// the heap refuses.
pub fn encode_pointer(work: &Arena, ty: Type<'_>, v: View<'_>, e: Error) -> Result<impl fmt::Display + use<>, AllocError> {
    EncodeOptions::new().encode_pointer(work, ty, v, e)
}

/// The RFC 6901 pointer of `e`, where [`decode`] or [`decode_from`] returned `e` for `data`.
///
/// ```
/// use laze::cbor;
/// use laze::formats::meta::TYPE_SCHEMA;
/// use laze::view::Arena;
///
/// let data = b"\xa1\x68$package\x07"; // {"$package": 7}
/// let e = cbor::decode(TYPE_SCHEMA, data, &mut Arena::new()).unwrap_err();
/// assert_eq!(cbor::decode_pointer(data, e).to_string(), "/$package");
/// ```
///
/// # Panics
///
/// If `data` ends before the offset of the error.
pub fn decode_pointer(data: &[u8], e: Error) -> impl fmt::Display {
    let data = &data[..e.offset as usize];
    fmt::from_fn(move |f| {
        let mut src = Reader::new(Whole(data));
        let mut past = Past::new();
        // The step that fails is the one to the item at fault, which `data` ends before or in.
        while past.step(&mut src, false).is_ok() {}
        for o in &past.open[..past.depth] {
            if !o.map {
                write!(f, "/{}", o.count)?;
            } else if o.at_value() && o.key != NONE {
                f.write_char('/')?;
                src.pos = o.key;
                write_key(&mut src, f)?;
            }
        }
        Ok(())
    })
}

/// Writes the key at the position, which was read before, as a reference token of a pointer.
fn write_key(src: &mut Reader<Whole<'_>>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let at = src.pos;
    let h = src.head().expect("a key that was read");
    match h.major() {
        UINT => write!(f, "{}", h.n),
        NINT => write!(f, "{}", -1 - h.n as i128),
        TEXT => {
            let mut r = Ok(());
            let runs = src.runs(h, at, |src, n| {
                r = r.and_then(|()| write_token_bytes(f, src.run(n, false, at)?).map_err(|_| Error::new(Code::Refused, at)));
                src.pos += n;
                Ok(())
            });
            runs.map_err(|_| fmt::Error)
        }
        _ => write!(f, "{}", h.b == TRUE),
    }
}

/// The case of the untagged variant `t` that a byte string is of.
fn bytes_case(schemas: Schemas<'_>, t: Ty) -> Option<u32> {
    let n = schemas.node(t);
    let is_list = |&i: &u32| schemas.case(t, i).is_some_and(|p| schemas.node(schemas.unboxed(p)).kind() == Kind::List);
    n.class(3).filter(is_list).or(n.class(4))
}

/// The bits of the float of the kind `k` that is nearest to the number of the head `h`. A float of
/// that kind keeps its bits.
fn float_bits(k: Kind, h: Head) -> Result<u64, Code> {
    let single = k == Kind::F32;
    let x = match h.b {
        F32 if single => return Ok(h.n),
        F64 if !single => return Ok(h.n),
        F16 => half(h.n as u16),
        F32 => f32::from_bits(h.n as u32) as f64,
        F64 => f64::from_bits(h.n),
        _ if matches!(h.major(), UINT | NINT) => {
            let neg = h.major() == NINT;
            let mag = h.n as u128 + neg as u128;
            return Ok(match (single, neg) {
                (true, false) => (mag as f32).to_bits() as u64,
                (true, true) => (-(mag as f32)).to_bits() as u64,
                (false, false) => (mag as f64).to_bits(),
                (false, true) => (-(mag as f64)).to_bits(),
            });
        }
        _ => return Err(Code::WrongType),
    };
    match single {
        _ if x.is_nan() => Ok(if single { NAN32 as u64 } else { NAN64 }),
        false => Ok(x.to_bits()),
        true if x.is_finite() && (x as f32).is_infinite() => Err(Code::OutOfRange),
        true => Ok((x as f32).to_bits() as u64),
    }
}

/// The value of a float of 16 bits.
fn half(bits: u16) -> f64 {
    let (exp, frac) = (bits >> 10 & 31, (bits & 1023) as f64);
    let power = |e: i64| f64::from_bits(((1023 + e) as u64) << 52);
    let x = match exp {
        0 => frac * power(-24),
        31 if frac == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        _ => (1024.0 + frac) * power(exp as i64 - 25),
    };
    if bits >> 15 == 1 { -x } else { x }
}

/// The bits of the integer of the kind `k` that the head `h` gives, which may be of a float.
#[inline(always)]
fn integer_bits(k: Kind, h: Head) -> Result<u64, Code> {
    let (neg, n) = match h.major() {
        UINT => (false, h.n),
        NINT => (true, h.n),
        _ => whole(h)?,
    };
    int_bits(k, neg, n).ok_or(Code::OutOfRange)
}

/// The integer that a float is, `n` or `-1 - n`.
#[cold]
fn whole(h: Head) -> Result<(bool, u64), Code> {
    let x = f64::from_bits(match h.b {
        F16..=F64 => float_bits(Kind::F64, h)?,
        _ => return Err(Code::WrongType),
    });
    if x % 1.0 != 0.0 {
        return Err(Code::WrongType);
    }
    if x.abs() >= 18_446_744_073_709_551_616.0 {
        return Err(Code::OutOfRange);
    }
    let neg = x < 0.0;
    Ok((neg, x.abs() as u64 - neg as u64))
}

/// The most bytes that a list of scalars takes at once.
const BLOCK: u32 = 1 << 12;

struct Run<'d, 'm, I: Input> {
    src: Reader<I>,
    to: Build<'d, 'm>,
    /// Made when an item is first read past, because zeroing it for each decode would slow the small
    /// ones.
    past: Option<Past>,
}

impl<'m, I: Input> Run<'_, 'm, I> {
    fn run(&mut self, ty: Ty) -> Result<u32, Error> {
        let top = self.to.arena.top_len();
        let n = self.to.node(ty);
        let off = self.to.alloc(n.size(), n.align(), 0)?;
        self.item(ty, Slot::arena(off))?;
        while self.to.depth > 0 {
            match self.to.fr.op {
                Op::List => self.list_step()?,
                Op::Tuple => self.tuple_step()?,
                Op::Record | Op::Tagged => self.record_step()?,
                Op::Map | Op::Entries => self.map_step()?,
                Op::Cased => self.cased_step()?,
                Op::Flags => unreachable!("flags are read whole"),
            }
        }
        if !self.src.from(self.src.pos).is_empty() || self.src.fill(self.src.pos) {
            return Err(Error::new(Code::Syntax, self.src.pos));
        }
        debug_assert_eq!(self.to.arena.top_len(), top);
        Ok(off)
    }

    /// Reads past the item at the position, which is in `level` levels.
    fn skip(&mut self, level: u32) -> Result<(), Error> {
        self.past.get_or_insert_with(Past::new).skip(&mut self.src, level)
    }

    /// Reads the item at the position as the type `t`, or opens it if it holds others.
    fn item(&mut self, t: Ty, slot: Slot) -> Result<(), Error> {
        let at = self.src.pos;
        let h = self.src.head()?;
        let schemas = self.to.schemas;
        let class = |t: Ty| {
            let class = match h.major() {
                UINT | NINT => 2,
                BYTES => return bytes_case(schemas, t),
                TEXT => 3,
                ARRAY => 4,
                MAP => 5,
                _ => match h.b {
                    NULL | UNDEFINED => 0,
                    FALSE | TRUE => 1,
                    F16..=F64 => 2,
                    _ => return None,
                },
            };
            schemas.node(t).class(class)
        };
        match self.to.follow(t, slot, h.is_null(), at, class)? {
            Some((t, slot)) => self.value(h, t, slot, at),
            None => Ok(()),
        }
    }

    /// Reads the item of the head `h`, which is at `at`, as [`Run::item`] does. The type `t` is no
    /// option, box or untagged variant.
    fn value(&mut self, h: Head, t: Ty, slot: Slot, at: u32) -> Result<(), Error> {
        let n = self.to.node(t);
        match (n.kind(), h.major()) {
            (k, _) if is_leaf(k) => self.leaf(h, n, slot, at),
            (Kind::Record, MAP) => {
                self.to.open_record(t, slot, at)?;
                self.to.fr.left = h.left();
                Ok(())
            }
            (Kind::Record | Kind::Tuple, ARRAY) => self.open(Op::Tuple, h, t, slot, Ty::NONE, at),
            (Kind::Map, MAP) => self.open(Op::Map, h, t, slot, self.to.schemas.elem(t), at),
            (Kind::List, MAP) if n.entries() => self.open(Op::Entries, h, t, slot, self.to.schemas.elem(t), at),
            (Kind::List, ARRAY) => {
                let e = self.to.schemas.elem(t);
                match self.to.node(e).kind() {
                    Kind::String if n.len() == 0 => self.strings(h, slot, at),
                    k if is_leaf(k) => self.scalars(h, n, self.to.node(e), slot, at),
                    _ => self.open(if n.len() == 0 { Op::List } else { Op::Tuple }, h, t, slot, e, at),
                }
            }
            (Kind::List, BYTES) if self.to.node(self.to.schemas.elem(t)).kind() == Kind::U8 => {
                let start = self.to.arena.len();
                self.copy(h, at)?;
                self.to.bytes(n, slot, start, at)
            }
            (Kind::Flags, ARRAY) => self.flags(h, n, slot),
            (Kind::Flags, UINT) => {
                if h.n >> n.len() != 0 {
                    return Err(Error::new(Code::UnknownCase, at));
                }
                self.to.put(slot, h.n, n.size());
                Ok(())
            }
            (Kind::Variant | Kind::Result, UINT) => {
                let i = case_at(n, h, at)?;
                if self.to.schemas.case(t, i).is_some() {
                    return Err(Error::new(Code::WrongType, at));
                }
                self.to.put(slot, i as u64, n.disc_size());
                Ok(())
            }
            (Kind::Variant, TEXT) if n.shorthand() => {
                let k = self.text(h, at)?;
                let tag = self.to.tag(&mut self.src, t, k, true, at)?;
                self.to.shorthand(t, slot, tag, at)
            }
            (Kind::Variant, MAP) if n.tag().is_some() => self.tagged(h, t, slot, at),
            (Kind::Variant | Kind::Result, ARRAY | MAP) => self.cased(h, t, slot, at),
            _ => Err(Error::new(Code::WrongType, at)),
        }
    }

    fn open(&mut self, op: Op, h: Head, t: Ty, slot: Slot, elem: Ty, at: u32) -> Result<(), Error> {
        let size = if elem == Ty::NONE { 0 } else { self.to.node(elem).size() };
        self.to.open(op, t, slot, elem, size, at)?;
        self.to.fr.left = h.left();
        Ok(())
    }

    /// Reads what the item of the head `h` has as the scalar or string `n`.
    #[cfg_attr(not(target_family = "wasm"), inline(always))]
    fn leaf(&mut self, h: Head, n: LayoutNode<'m>, slot: Slot, at: u32) -> Result<(), Error> {
        // One arm for each kind, so that the range and the size of each are constants.
        match (n.kind(), h.b) {
            (Kind::S8, _) => self.int(Kind::S8, 1, h, slot, at),
            (Kind::U8, _) => self.int(Kind::U8, 1, h, slot, at),
            (Kind::S16, _) => self.int(Kind::S16, 2, h, slot, at),
            (Kind::U16, _) => self.int(Kind::U16, 2, h, slot, at),
            (Kind::S32, _) => self.int(Kind::S32, 4, h, slot, at),
            (Kind::U32, _) => self.int(Kind::U32, 4, h, slot, at),
            (Kind::S64, _) => self.int(Kind::S64, 8, h, slot, at),
            (Kind::U64, _) => self.int(Kind::U64, 8, h, slot, at),
            (Kind::F64, F64) => {
                self.to.set(slot, h.n.to_le_bytes());
                Ok(())
            }
            (Kind::Bool, FALSE | TRUE) => {
                self.to.set(slot, [(h.b == TRUE) as u8]);
                Ok(())
            }
            (Kind::String, _) if h.major() == TEXT => {
                let s = self.string(h, at)?;
                self.to.set(slot, s.to_le_bytes());
                Ok(())
            }
            (Kind::Bool | Kind::String, _) => Err(Error::new(Code::WrongType, at)),
            _ => self.other_leaf(h, n, slot, at),
        }
    }

    #[inline(always)]
    fn int(&mut self, k: Kind, size: u32, h: Head, slot: Slot, at: u32) -> Result<(), Error> {
        let bits = integer_bits(k, h).map_err(|c| Error::new(c, at))?;
        self.to.put(slot, bits, size);
        Ok(())
    }

    /// Reads a char, a case of an enum, or a float from an item of another type or width.
    fn other_leaf(&mut self, h: Head, n: LayoutNode<'m>, slot: Slot, at: u32) -> Result<(), Error> {
        let of_item = |c| Error::new(c, at);
        let bits = match n.kind() {
            Kind::F32 | Kind::F64 => float_bits(n.kind(), h).map_err(of_item)?,
            Kind::Char if h.major() == TEXT => self.char(h, at)?.ok_or(of_item(Code::WrongLength))? as u64,
            Kind::Enum if h.major() == TEXT => self.name(h, n, at)? as u64,
            Kind::Enum if h.major() == UINT => case_at(n, h, at)? as u64,
            _ => return Err(of_item(Code::WrongType)),
        };
        self.to.put(slot, bits, n.size());
        Ok(())
    }

    /// Copies the string of the head `h` to the end of the arena's values.
    #[inline(always)]
    fn copy(&mut self, h: Head, at: u32) -> Result<(), Error> {
        let arena = &mut *self.to.arena;
        self.src.runs(h, at, |src, n| {
            let too_large = Error::new(Code::TooLarge, at);
            if n > arena.room() {
                return Err(too_large);
            }
            let w = src.from(src.pos);
            if n as usize <= w.len() {
                if h.major() == TEXT && !is_utf8(w, n as usize) {
                    return Err(Error::new(Code::BadUtf8, at));
                }
                arena.push_first(w, n).ok_or(too_large)?;
                src.pos += n;
                return Ok(());
            }
            let (start, mut left) = (arena.len(), n);
            loop {
                let w = src.from(src.pos);
                let k = w.len().min(left as usize);
                arena.push_raw(&w[..k], 1).map_err(|_| too_large)?;
                src.pos += k as u32;
                left -= k as u32;
                if left == 0 {
                    break;
                }
                if !src.fill(src.pos) {
                    return Err(Error::new(Code::Syntax, at));
                }
            }
            match h.major() == TEXT && !is_utf8(&arena.as_bytes()[start as usize..], n as usize) {
                true => Err(Error::new(Code::BadUtf8, at)),
                false => Ok(()),
            }
        })
    }

    /// Reads the text string of the head `h`, and returns the bits of the string.
    #[inline(always)]
    fn string(&mut self, h: Head, at: u32) -> Result<u64, Error> {
        let start = self.to.arena.len();
        self.copy(h, at)?;
        Ok(region(start, self.to.arena.len() - start))
    }

    /// Reads the text string of the head `h`, which is a key or a name. One in chunks is joined at the
    /// end of the arena's values.
    #[inline(always)]
    fn text(&mut self, h: Head, at: u32) -> Result<Text, Error> {
        if h.indefinite() {
            let start = self.to.arena.len();
            self.copy(h, at)?;
            return Ok(Text::joined(start, self.to.arena.len() - start));
        }
        let n = length(h.n, at)?;
        self.src.run(n, true, at)?;
        let t = self.src.text(self.src.pos, n);
        self.src.pos += n;
        Ok(t)
    }

    /// Reads the key at the position, which is a text string.
    #[inline(always)]
    fn key(&mut self) -> Result<Text, Error> {
        let at = self.src.pos;
        let h = self.src.head()?;
        if h.major() != TEXT {
            return Err(Error::new(Code::BadKey, at));
        }
        self.text(h, at)
    }

    #[inline(always)]
    fn bytes(&self, t: Text) -> &[u8] {
        self.src.bytes(self.to.arena, t)
    }

    #[inline(always)]
    fn drop_text(&mut self, t: Text) {
        self.src.drop(self.to.arena, t);
    }

    /// The code point that the text string of the head `h` has, if it is one character.
    fn char(&mut self, h: Head, at: u32) -> Result<Option<u32>, Error> {
        let t = self.text(h, at)?;
        let c = only_char(self.bytes(t));
        self.drop_text(t);
        Ok(c)
    }

    /// The case or the flag of `n` that the text string of the head `h` names.
    fn name(&mut self, h: Head, n: LayoutNode<'m>, at: u32) -> Result<u32, Error> {
        let t = self.text(h, at)?;
        let i = n.find(self.bytes(t));
        self.drop_text(t);
        i.ok_or(Error::new(Code::UnknownCase, at))
    }

    /// Reads the names of flags.
    fn flags(&mut self, h: Head, n: LayoutNode<'m>, slot: Slot) -> Result<(), Error> {
        self.to.put(slot, 0, n.size());
        let mut left = h.left();
        while self.src.more(&mut left)? {
            let at = self.src.pos;
            let h = self.src.head()?;
            if h.major() != TEXT {
                return Err(Error::new(Code::WrongType, at));
            }
            let bit = self.name(h, n, at)?;
            if self.to.test_and_set(slot, bit) {
                return Err(Error::new(Code::DuplicateFlag, at));
            }
        }
        Ok(())
    }

    /// Reads a list `n` whose items are of the scalar type `e`. One without a fixed length is read in
    /// blocks to the end of the arena's values, where nothing else goes until it ends.
    fn scalars(&mut self, h: Head, n: LayoutNode<'m>, e: LayoutNode<'m>, slot: Slot, at: u32) -> Result<(), Error> {
        let (size, align, fixed) = (e.size(), e.align(), n.len() > 0);
        let (mut left, mut count, mut room) = (h.left(), 0, n.len());
        let mut items = slot;
        while self.src.more(&mut left)? {
            let at = self.src.pos;
            if count == room {
                if fixed {
                    return Err(Error::new(Code::WrongLength, at));
                }
                let end = self.to.arena.len();
                let start = if count == 0 { end.next_multiple_of(align) } else { end };
                let bytes = self.to.arena.room().saturating_sub(start - end).min(MAX_BYTES as u32 - count * size);
                let block = (bytes / size).min(BLOCK / size).min(left.saturating_add(1));
                if block == 0 {
                    return Err(Error::new(Code::TooLarge, at));
                }
                self.to.alloc(block * size, align, at)?;
                if count == 0 {
                    items = Slot::arena(start);
                }
                room += block;
            }
            let h = self.src.head()?;
            self.leaf(h, e, items.plus(count * size), at)?;
            count += 1;
            let n = self.numbers(e.kind(), items.plus(count * size), (room - count).min(left) * size);
            count += n;
            left -= if left == NONE { 0 } else { n };
        }
        if fixed {
            return if count == room { Ok(()) } else { Err(Error::new(Code::WrongLength, at)) };
        }
        let start = if count == 0 { align } else { self.to.arena.len() - room * size };
        if count > 0 {
            self.to.arena.truncate(start + count * size);
        }
        self.to.set(slot, (start as u64 | (count as u64) << 32).to_le_bytes());
        Ok(())
    }

    /// Reads the numbers of the kind `k` at the position, up to one that needs [`Run::leaf`], and returns
    /// how many. They go to the `bytes` at `slot`. A loop over one kind is faster than one over any.
    fn numbers(&mut self, k: Kind, slot: Slot, bytes: u32) -> u32 {
        let (dst, src) = (&mut self.to.mem(slot)[..bytes as usize], self.src.from(self.src.pos));
        let (n, read) = match k {
            Kind::F32 => floats::<4, 5>(F32, dst, src),
            Kind::F64 => floats::<8, 9>(F64, dst, src),
            Kind::S8 | Kind::U8 => integers::<1>(k, dst, src),
            Kind::S16 | Kind::U16 => integers::<2>(k, dst, src),
            Kind::S32 | Kind::U32 => integers::<4>(k, dst, src),
            Kind::S64 | Kind::U64 => integers::<8>(k, dst, src),
            _ => (0, 0),
        };
        self.src.pos += read as u32;
        n
    }

    /// Reads a list of strings. The pointer and the length of each are staged on the arena's top.
    fn strings(&mut self, h: Head, slot: Slot, at: u32) -> Result<(), Error> {
        let (base, mut left) = (self.to.arena.top_len(), h.left());
        let mut n = 0;
        while self.src.more(&mut left)? {
            let at = self.src.pos;
            let h = self.src.head()?;
            if h.major() != TEXT {
                return Err(Error::new(Code::WrongType, at));
            }
            let s = self.string(h, at)?;
            n += 1;
            let staged = if n * 8 > MAX_BYTES { None } else { self.to.arena.push_top_bytes(s.to_le_bytes()) };
            staged.ok_or(Error::new(Code::TooLarge, at))?;
        }
        let list = self.to.unstage(Staged { base, n: n as u32, size: 8, stride: 8, align: 4 }, None, at)?;
        self.to.set(slot, list.to_le_bytes());
        self.to.arena.truncate_top(base);
        Ok(())
    }

    /// Reads the items of a list that hold others.
    fn list_step(&mut self) -> Result<(), Error> {
        let (t, depth) = (self.to.fr.aux, self.to.depth);
        while self.src.more(&mut self.to.fr.left)? {
            let at = self.src.pos;
            self.to.fr.count += 1;
            let slot = self.to.stage(at)?;
            self.to.level = self.to.fr.level as u32;
            self.item(t, slot)?;
            if self.to.depth > depth {
                return Ok(());
            }
        }
        self.to.close_list()
    }

    /// Reads the items of a tuple, of a list with a fixed length, or of a record in the array form.
    fn tuple_step(&mut self) -> Result<(), Error> {
        let (fr, depth, schemas) = (self.to.fr, self.to.depth, self.to.schemas);
        let n = schemas.node(fr.ty);
        let list = n.kind() == Kind::List;
        let len = if list { n.len() } else { n.fields() };
        let (mut count, mut left) = (fr.count, fr.left);
        while self.src.more(&mut left)? {
            let (at, i) = (self.src.pos, count);
            if i == len {
                return Err(Error::new(Code::WrongLength, at));
            }
            count += 1;
            let (t, off) = match list {
                true => (fr.aux, i * fr.next),
                false => {
                    let f = n.field(i);
                    (schemas.at(fr.ty.place, f.ty), f.offset)
                }
            };
            let (n, slot) = (schemas.node(t), fr.slot().plus(off));
            if is_leaf(n.kind()) {
                let h = self.src.head()?;
                self.leaf(h, n, slot, at)?;
                continue;
            }
            (self.to.fr.count, self.to.fr.left) = (count, left);
            self.to.level = fr.level as u32;
            self.item(t, slot)?;
            if self.to.depth > depth {
                return Ok(());
            }
        }
        if n.kind() == Kind::Record {
            (count..len).try_for_each(|i| self.to.absent(i))?;
        } else if count < len {
            return Err(Error::new(Code::WrongLength, fr.at));
        }
        self.to.close(fr.base);
        Ok(())
    }

    /// Reads the members of a record, or of the map of a tagged variant.
    fn record_step(&mut self) -> Result<(), Error> {
        let (fr, depth) = (self.to.fr, self.to.depth);
        let record = (fr.ty != Ty::NONE).then(|| self.to.node(fr.ty));
        let names = record.map(LayoutNode::field_names);
        while self.src.more(&mut self.to.fr.left)? {
            self.to.level = fr.level as u32;
            // Most members come in the order of the fields.
            let next = self.to.fr.next;
            let (t, slot) = match names.and_then(|names| names.get(next)) {
                Some((name, n)) if self.src.take_name(name, n) => self.to.member(next, self.src.pos),
                _ => match self.member_key(record)? {
                    Some(member) => member,
                    None => continue,
                },
            };
            self.member_value(t, slot)?;
            if self.to.depth > depth {
                return Ok(());
            }
        }
        self.to.close_record()
    }

    /// Reads the key of any member of the open record, and returns the type and the slot of its value.
    /// Reads past all of the member if it is the tag, and returns None.
    fn member_key(&mut self, record: Option<LayoutNode<'m>>) -> Result<Option<(Ty, Slot)>, Error> {
        let key_at = self.src.pos;
        let k = self.key()?;
        let at = self.src.pos;
        let key = self.src.bytes(self.to.arena, k);
        if self.to.fr.op == Op::Tagged && self.to.node(self.to.fr.aux).tag() == Some(key) {
            self.drop_text(k);
            self.to.mark_tag(at);
            self.skip(self.to.fr.level as u32)?;
            return Ok(None);
        }
        if let Some(i) = record.and_then(|r| r.find(key)) {
            self.drop_text(k);
            return Ok(Some(self.to.member(i, at)));
        }
        let e = self.to.rest(at)?;
        let slot = self.to.stage_rest(e, at)?;
        let key = self.src.keep(self.to.arena, k, key_at)?;
        self.to.entry(e, slot, key, at).map(Some)
    }

    /// Reads the value of a member.
    #[inline(always)]
    fn member_value(&mut self, t: Ty, slot: Slot) -> Result<(), Error> {
        let n = self.to.node(t);
        if !is_leaf(n.kind()) || self.to.level > MAX_DEPTH {
            return self.item(t, slot);
        }
        let at = self.src.pos;
        let h = self.src.head()?;
        self.leaf(h, n, slot, at)
    }

    /// Reads the entries of a map or of a list of entries.
    fn map_step(&mut self) -> Result<(), Error> {
        let (fr, depth) = (self.to.fr, self.to.depth);
        let kind = self.to.key_kind(fr.aux);
        while self.src.more(&mut self.to.fr.left)? {
            let key = self.entry_key(kind)?;
            let at = self.src.pos;
            self.to.fr.count += 1;
            let slot = self.to.stage(at)?;
            self.to.level = fr.level as u32;
            let (t, slot) = self.to.entry(fr.aux, slot, key, at)?;
            self.member_value(t, slot)?;
            if self.to.depth > depth {
                return Ok(());
            }
        }
        self.to.close_map()
    }

    /// Reads the key at the position, and returns the bits of a value of the kind `k`.
    #[inline(always)]
    fn entry_key(&mut self, k: Kind) -> Result<u64, Error> {
        let at = self.src.pos;
        let h = self.src.head()?;
        let bad = Error::new(Code::BadKey, at);
        match (k, h.major()) {
            (Kind::String, TEXT) => self.string(h, at),
            (Kind::Char, TEXT) => Ok(self.char(h, at)?.ok_or(bad)? as u64),
            (Kind::Bool, _) if matches!(h.b, FALSE | TRUE) => Ok((h.b == TRUE) as u64),
            (Kind::String | Kind::Char | Kind::Bool, _) => Err(bad),
            (_, major @ (UINT | NINT)) => int_bits(k, major == NINT, h.n).ok_or(Error::new(Code::OutOfRange, at)),
            _ => Err(bad),
        }
    }

    /// Reads the case of the variant or result `t` from its map or array, and the payload.
    fn cased(&mut self, h: Head, t: Ty, slot: Slot, at: u32) -> Result<(), Error> {
        let n = self.to.node(t);
        let (map, mut left) = (h.major() == MAP, h.left());
        if !self.src.more(&mut left)? {
            return Err(Error::new(Code::WrongLength, at));
        }
        let i = if map {
            let k = self.key()?;
            let i = n.find(self.bytes(k));
            self.drop_text(k);
            i.ok_or(Error::new(Code::UnknownCase, self.src.pos))?
        } else {
            let at = self.src.pos;
            let h = self.src.head()?;
            if h.major() != UINT {
                return Err(Error::new(Code::WrongType, at));
            }
            case_at(n, h, at)?
        };
        let p = self.to.schemas.case(t, i);
        if !map && p.is_none() {
            return Err(Error::new(Code::WrongType, at));
        }
        if !map && !self.src.more(&mut left)? {
            return Err(Error::new(Code::WrongLength, at));
        }
        self.to.put(slot, i as u64, n.disc_size());
        let at_payload = self.src.pos;
        let Some(p) = p else {
            if !self.src.head()?.is_null() {
                return Err(Error::new(Code::WrongType, at_payload));
            }
            return self.end_case(t, i, map, left);
        };
        let slot = slot.plus(n.payload_offset());
        let pn = self.to.node(p);
        if is_leaf(pn.kind()) {
            let h = self.src.head()?;
            self.leaf(h, pn, slot, at_payload)?;
            return self.end_case(t, i, map, left);
        }
        self.to.open(Op::Cased, t, slot, p, i, at)?;
        (self.to.fr.left, self.to.fr.map) = (left, map);
        Ok(())
    }

    /// Reads the payload of a variant or result that holds others, and then the end of its map or
    /// array.
    fn cased_step(&mut self) -> Result<(), Error> {
        let (fr, depth) = (self.to.fr, self.to.depth);
        if fr.count == 0 {
            self.to.fr.count = 1;
            self.to.level = fr.level as u32;
            self.item(fr.aux, fr.slot())?;
            if self.to.depth > depth {
                return Ok(());
            }
        }
        self.end_case(fr.ty, fr.next, fr.map, fr.left)?;
        self.to.close(fr.base);
        Ok(())
    }

    /// Reads the end of the map or array that gave the case `i` of the variant or result `t`.
    #[inline(always)]
    fn end_case(&mut self, t: Ty, i: u32, map: bool, mut left: u32) -> Result<(), Error> {
        if !self.src.more(&mut left)? {
            return Ok(());
        }
        let repeats = map && {
            let k = self.key()?;
            self.bytes(k) == self.to.node(t).name(i)
        };
        Err(Error::new(if repeats { Code::DuplicateKey } else { Code::WrongLength }, self.src.pos))
    }

    /// Opens the map of the tagged variant `t`, once its tag is found.
    fn tagged(&mut self, h: Head, t: Ty, slot: Slot, at: u32) -> Result<(), Error> {
        let start = self.src.pos;
        self.src.look = start;
        let tag = self.to.node(t).tag().expect("a tagged variant");
        let (mut left, mut first) = (h.left(), true);
        let (k, tag_at) = loop {
            if !self.src.more(&mut left)? {
                return Err(Error::new(Code::MissingField, at));
            }
            if self.is_key(tag)? {
                let at = self.src.pos;
                let h = self.src.head()?;
                if h.major() != TEXT {
                    return Err(Error::new(Code::WrongType, at));
                }
                break (self.text(h, at)?, at);
            }
            self.skip(self.to.level + 2)?;
            first = false;
        };
        let tag = self.to.tag(&mut self.src, t, k, first, tag_at)?;
        self.src.look = NONE;
        if !first {
            (self.src.pos, left) = (start, h.left());
        }
        self.to.open_tagged(t, slot, tag, first, at)?;
        self.to.fr.left = left;
        Ok(())
    }

    /// Reads past the key at the position, and returns whether it is the text `tag`.
    fn is_key(&mut self, tag: &[u8]) -> Result<bool, Error> {
        let at = self.src.pos;
        let h = self.src.head()?;
        if h.major() != TEXT {
            self.src.pos = at;
            self.skip(self.to.level + 2)?;
            return Ok(false);
        }
        let k = self.text(h, at)?;
        let is = self.bytes(k) == tag;
        self.drop_text(k);
        Ok(is)
    }
}

/// The case of `n` whose index the head `h` gives.
#[inline(always)]
fn case_at(n: LayoutNode<'_>, h: Head, at: u32) -> Result<u32, Error> {
    let cases = match n.shape() {
        Shape::Variant(c) => c.cases.len,
        _ => n.len(),
    };
    if h.n < cases as u64 { Ok(h.n as u32) } else { Err(Error::new(Code::UnknownCase, at)) }
}

/// Reads the floats of `N` bytes that `src` starts with to `dst`, and returns how many and their length.
/// Each has `head` before it.
fn floats<const N: usize, const M: usize>(head: u8, dst: &mut [u8], src: &[u8]) -> (u32, usize) {
    let mut n = 0;
    for (x, item) in dst.as_chunks_mut::<N>().0.iter_mut().zip(src.as_chunks::<M>().0) {
        if item[0] != head {
            break;
        }
        x.copy_from_slice(&item[1..]);
        x.reverse();
        n += 1;
    }
    (n, n as usize * M)
}

/// Reads the integers of `N` bytes that `src` starts with to `dst`, and returns how many and their length.
fn integers<const N: usize>(k: Kind, dst: &mut [u8], src: &[u8]) -> (u32, usize) {
    let (mut n, mut at) = (0, 0);
    for x in dst.as_chunks_mut::<N>().0 {
        let Some((h, len)) = head_of(&src[at..]) else { break };
        let Ok(bits) = integer_bits(k, h) else { break };
        x.copy_from_slice(&bits.to_le_bytes()[..N]);
        at += len as usize;
        n += 1;
    }
    (n, at)
}

struct Emit<'e, 'a, O: Output> {
    v: Value<'a>,
    form: Form,
    out: &'e mut O,
    frames: &'e mut Frames,
}

impl<'a, O: Output> Emit<'_, 'a, O> {
    fn run(&mut self, ty: Ty, off: u32) -> Result<(), Error> {
        self.item(ty, off)?;
        while self.frames.depth > 0 {
            match self.frames.top().op {
                walk::Op::List => self.list_step()?,
                walk::Op::Tuple if self.form == Form::Map => self.tuple_step::<true>()?,
                walk::Op::Tuple => self.tuple_step::<false>()?,
                walk::Op::Record => self.record_step()?,
                walk::Op::Map => self.map_step()?,
                walk::Op::Cased => unreachable!("a payload has no frame"),
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn node(&self, t: Ty) -> LayoutNode<'a> {
        self.v.node(t)
    }

    fn fail<T>(&self, code: Code) -> Result<T, Error> {
        Err(Error::new(code, self.out.written() as u32))
    }

    /// Writes the value at `off`, or opens it if it holds others.
    fn item(&mut self, mut t: Ty, mut off: u32) -> Result<(), Error> {
        let schemas = self.v.schemas;
        loop {
            let (mut named, mut numbers) = (self.form == Form::Map, false);
            let end = self.v.follow(t, off, |t, i, _, _| {
                named = true;
                numbers = bytes_case(schemas, t) != Some(i);
                Ok(())
            });
            let payload = match end {
                Ok(Some((t, off))) => self.value(t, off, named, numbers)?,
                Ok(None) => {
                    self.out.put(&[NULL]);
                    None
                }
                Err(c) => return self.fail(c),
            };
            match payload {
                Some(p) => (t, off) = p,
                None => return Ok(()),
            }
        }
    }

    /// Writes the value at `off`, with names if `named`, and a list of `u8` as an array if `numbers`.
    /// Returns the payload that is still to be written after the case of a variant.
    fn value(&mut self, t: Ty, off: u32, named: bool, numbers: bool) -> Result<Option<(Ty, u32)>, Error> {
        let n = self.node(t);
        if is_leaf(n.kind()) {
            self.leaf(n, off, named);
            return Ok(None);
        }
        let v = self.v;
        match n.kind() {
            Kind::Flags => {
                let bits = v.view(off).uint(0, n.size());
                if !named {
                    self.head(UINT, bits);
                    return Ok(None);
                }
                self.head(ARRAY, bits.count_ones() as u64);
                let mut left = bits;
                while left != 0 {
                    self.string(TEXT, n.name(left.trailing_zeros()));
                    left &= left - 1;
                }
            }
            Kind::List | Kind::Map => {
                let e = v.schemas.elem(t);
                let en = v.node(e);
                let ((ptr, len), size) = (v.items(n, off), en.size());
                let entries = n.kind() == Kind::List && named && n.entries();
                if en.kind() == Kind::U8 && !numbers {
                    self.string(BYTES, &v.mem[ptr as usize..][..len as usize]);
                } else if n.kind() == Kind::Map || entries {
                    self.head(MAP, len as u64);
                    if entries {
                        self.entries_unique(e, ptr, len, size)?;
                    }
                    self.frames.push(Frame { op: walk::Op::Map, off: ptr, n: len, aux: e, skip: size, ..Default::default() });
                } else {
                    self.head(ARRAY, len as u64);
                    if !is_leaf(en.kind()) {
                        self.frames.push(Frame { op: walk::Op::List, off: ptr, n: len, aux: e, skip: size, ..Default::default() });
                        return Ok(None);
                    }
                    self.leaves(en, ptr, len, size);
                }
            }
            Kind::Record if named => {
                let (fr, members) = self.record(t, off, n.fields(), NONE, Ty::NONE);
                self.head(MAP, members as u64);
                if members > 0 {
                    self.frames.push(fr);
                }
            }
            Kind::Record | Kind::Tuple => {
                let mut len = n.fields();
                if n.kind() == Kind::Record {
                    while len > 0 && v.is_absent(t, off, len - 1) {
                        len -= 1;
                    }
                }
                self.head(ARRAY, len as u64);
                self.frames.push(Frame { op: walk::Op::Tuple, ty: t, off, n: len, ..Default::default() });
            }
            Kind::Variant if named && n.tag().is_some() => {
                let r = v.tagged(t, off).or_else(|c| self.fail(c))?;
                let (fr, members) = self.record(r.ty, r.off, r.fields, r.skip, t);
                if n.shorthand() && members == 0 {
                    self.string(TEXT, r.name);
                    return Ok(None);
                }
                self.head(MAP, 1 + members as u64);
                self.string(TEXT, n.tag().expect("a tagged variant"));
                self.string(TEXT, r.name);
                if members > 0 {
                    self.frames.push(fr);
                }
            }
            Kind::Variant | Kind::Result => {
                let (i, payload) = v.schemas.chosen(t, v.view(off));
                if named {
                    self.head(MAP, 1);
                    self.string(TEXT, n.name(i));
                } else {
                    if payload.is_some() {
                        self.head(ARRAY, 2);
                    }
                    self.head(UINT, i as u64);
                }
                match payload {
                    Some(p) => return Ok(Some((p, off + n.payload_offset()))),
                    None if named => self.out.put(&[NULL]),
                    None => {}
                }
            }
            Kind::Trusted => return self.fail(Code::Unrepresentable),
            _ => unreachable!("an option, box or untagged variant, followed by item"),
        }
        Ok(None)
    }

    /// Bit `i` is set if field `first + i` of the record `r` at `off` has a member. It has `fields`
    /// fields, and field `skip` is not written.
    #[inline(always)]
    fn present(&self, r: Ty, off: u32, first: u32, fields: u32, skip: u32) -> u64 {
        let mut present = 0;
        if first < fields {
            let (v, n) = (self.v, self.node(r));
            let rest = n.field_names().rest;
            for i in first..fields.min(first + 64) {
                let f = n.field(i);
                let (t, at) = v.deref(v.schemas.at(r.place, f.ty), off + f.offset);
                let none = match v.node(t).kind() {
                    Kind::Option => v.is_none(at),
                    _ => i == rest && v.view(at).u32(4) == 0,
                };
                present |= ((!none && i != skip) as u64) << (i - first);
            }
        }
        present
    }

    /// The frame of the map of the record `r` at `off`, and how many members of its `fields` fields the
    /// map has. Field `skip` is not written. `aux` is the variant that the record is a payload of.
    fn record(&self, r: Ty, off: u32, fields: u32, skip: u32, aux: Ty) -> (Frame, u32) {
        let present = self.present(r, off, 0, fields, skip);
        let more = (64..fields).step_by(64).map(|first| self.present(r, off, first, fields, skip).count_ones());
        let mut members = present.count_ones() + more.sum::<u32>();
        if fields > 0
            && let Some(i) = self.node(r).rest()
        {
            members += self.v.rest_len(r, off, i).saturating_sub(1);
        }
        (Frame { op: walk::Op::Record, ty: r, off, n: fields, skip, aux, present, ..Default::default() }, members)
    }

    #[cfg_attr(not(target_family = "wasm"), inline(always))]
    fn leaf(&mut self, n: LayoutNode<'a>, off: u32, named: bool) {
        let v = self.v.view(off);
        match n.kind() {
            Kind::Bool => self.out.put(&[if v.u8(0) != 0 { TRUE } else { FALSE }]),
            Kind::S8 => self.int(v.s8(0) as i64),
            Kind::S16 => self.int(v.s16(0) as i64),
            Kind::S32 => self.int(v.s32(0) as i64),
            Kind::S64 => self.int(v.s64(0)),
            Kind::U8 | Kind::U16 | Kind::U32 | Kind::U64 => self.head(UINT, v.uint(0, n.size())),
            Kind::F32 => {
                let [a, b, c, d] = v.u32(0).to_be_bytes();
                self.out.put(&[F32, a, b, c, d]);
            }
            Kind::F64 => {
                let [a, b, c, d, e, f, g, h] = v.u64(0).to_be_bytes();
                self.out.put(&[F64, a, b, c, d, e, f, g, h]);
            }
            Kind::Char => self.string(TEXT, v.char(0).encode_utf8(&mut [0; 4]).as_bytes()),
            Kind::String => self.string_from(TEXT, &self.v.mem[v.u32(0) as usize..], v.u32(4)),
            Kind::Enum if named => self.string(TEXT, n.name(v.uint(0, n.size()) as u32)),
            Kind::Enum => self.head(UINT, v.uint(0, n.size())),
            _ => unreachable!("not a leaf"),
        }
    }

    /// Writes floats of `N` bytes, each after `head`, in blocks. That is faster than one at a time.
    fn floats<const N: usize, const M: usize>(&mut self, head: u8, items: &[u8]) {
        for items in items.as_chunks::<N>().0.chunks(64) {
            let mut block = [[head; M]; 64];
            for (to, x) in block.iter_mut().zip(items) {
                to[1..].copy_from_slice(x);
                to[1..].reverse();
            }
            self.out.put(block[..items.len()].as_flattened());
        }
    }

    /// Writes the items of a list of leaves. It is not inlined, because the loop is slower as a part of
    /// [`Emit::value`].
    #[inline(never)]
    fn leaves(&mut self, n: LayoutNode<'a>, ptr: u32, len: u32, size: u32) {
        let items = &self.v.mem[ptr as usize..][..(len * size) as usize];
        match n.kind() {
            Kind::F32 => return self.floats::<4, 5>(F32, items),
            Kind::F64 => return self.floats::<8, 9>(F64, items),
            _ => {}
        }
        let named = self.form == Form::Map;
        for i in 0..len {
            self.leaf(n, ptr + i * size, named);
        }
    }

    fn list_step(&mut self) -> Result<(), Error> {
        let fr = self.frames.top();
        if fr.i == fr.n {
            self.frames.depth -= 1;
            return Ok(());
        }
        let (t, off) = (fr.aux, fr.off + fr.i * fr.skip);
        fr.i += 1;
        self.item(t, off)
    }

    /// Writes the items of a tuple, or of a record in the array form, with names if `NAMED`. It is
    /// compiled for each, because a test of the form in the loop slows the array form by 5%.
    fn tuple_step<const NAMED: bool>(&mut self) -> Result<(), Error> {
        let (fr, depth) = (*self.frames.top(), self.frames.depth);
        for i in fr.i..fr.n {
            let field = self.v.schemas.field(fr.ty, i);
            let (n, off) = (self.node(field.ty), fr.off + field.offset);
            if is_leaf(n.kind()) {
                self.leaf(n, off, NAMED);
                continue;
            }
            self.frames.top().i = i + 1;
            self.item(field.ty, off)?;
            if self.frames.depth > depth {
                return Ok(());
            }
        }
        self.frames.depth -= 1;
        Ok(())
    }

    fn map_step(&mut self) -> Result<(), Error> {
        let fr = self.frames.top();
        if fr.i == fr.n {
            self.frames.depth -= 1;
            return Ok(());
        }
        let (e, off) = (fr.aux, fr.off + fr.i * fr.skip);
        fr.i += 1;
        self.entry(e, off, None)
    }

    /// Fails at the first entry whose key repeats an earlier one, after that key.
    fn entries_unique(&mut self, e: Ty, ptr: u32, n: u32, size: u32) -> Result<(), Error> {
        match self.v.repeat(self.out, e, ptr, n, size) {
            Ok(None) => Ok(()),
            Ok(Some(k)) => {
                self.key(k);
                self.fail(Code::DuplicateKey)
            }
            Err(c) => self.fail(c),
        }
    }

    /// Writes an entry. One of a rest field has the record that it is in, and the variant of that.
    fn entry(&mut self, e: Ty, off: u32, rest: Option<(Ty, Ty)>) -> Result<(), Error> {
        let (k, t, off) = self.v.entry(e, off);
        self.key(k);
        if let (Some((rec, variant)), KeyRef::Str(k)) = (rest, k)
            && self.v.collides(k, rec, variant)
        {
            return self.fail(Code::DuplicateKey);
        }
        self.item(t, off)
    }

    /// Writes the members of a record, or of the map of a tagged variant.
    fn record_step(&mut self) -> Result<(), Error> {
        let (fr, depth, v) = (*self.frames.top(), self.frames.depth, self.v);
        let (record, named) = (v.node(fr.ty), self.form == Form::Map);
        let names = record.field_names();
        let (mut first, mut present) = (fr.i, fr.present);
        loop {
            while present != 0 {
                let i = first + present.trailing_zeros();
                let f = record.field(i);
                let (t, at) = v.deref(v.schemas.at(fr.ty.place, f.ty), fr.off + f.offset);
                let n = v.node(t);
                let Some((name, len)) = names.get(i) else {
                    let e = v.schemas.elem(t);
                    let ((ptr, len), size) = (v.items(n, at), v.node(e).size());
                    if fr.j == 0 && n.kind() == Kind::List {
                        self.entries_unique(e, ptr, len, size)?;
                    }
                    let top = self.frames.top();
                    top.j += 1;
                    if top.j == len {
                        present &= present - 1;
                    }
                    (top.i, top.present) = (first, present);
                    return self.entry(e, ptr + fr.j * size, Some((fr.ty, fr.aux)));
                };
                present &= present - 1;
                self.string_from(TEXT, name, len);
                if is_leaf(n.kind()) {
                    self.leaf(n, at, named);
                    continue;
                }
                let top = self.frames.top();
                (top.i, top.present) = (first, present);
                self.item(t, at)?;
                if self.frames.depth > depth {
                    return Ok(());
                }
            }
            first += 64;
            if first >= fr.n {
                break;
            }
            present = self.present(fr.ty, fr.off, first, fr.n, fr.skip);
        }
        self.frames.depth -= 1;
        Ok(())
    }

    fn key(&mut self, k: KeyRef<'_>) {
        match k {
            KeyRef::Bool(b) => self.out.put(&[if b { TRUE } else { FALSE }]),
            KeyRef::Int(x) => self.int(x),
            KeyRef::Uint(x) => self.head(UINT, x),
            KeyRef::Char(c) => {
                let c = char::from_u32(c).expect("a valid char");
                self.string(TEXT, c.encode_utf8(&mut [0; 4]).as_bytes())
            }
            KeyRef::Str(s) => self.string(TEXT, s),
        }
    }

    #[inline(always)]
    fn string(&mut self, major: u8, s: &[u8]) {
        self.string_from(major, s, s.len() as u32);
    }

    /// Writes the string of the first `n` bytes of `b`.
    #[cfg_attr(not(target_family = "wasm"), inline(always))]
    fn string_from(&mut self, major: u8, b: &[u8], n: u32) {
        self.head(major, n as u64);
        self.out.put_first(b, n as usize);
    }

    #[inline(always)]
    fn int(&mut self, x: i64) {
        if x < 0 { self.head(NINT, !x as u64) } else { self.head(UINT, x as u64) }
    }

    /// Writes the shortest head that gives `n`.
    #[cfg_attr(not(target_family = "wasm"), inline(always))]
    fn head(&mut self, major: u8, n: u64) {
        let b = major << 5;
        let [n7, n6, n5, n4, n3, n2, n1, n0] = n.to_be_bytes();
        match n {
            0..24 => self.out.put(&[b | n0]),
            24..0x100 => self.out.put(&[b | 24, n0]),
            0x100..0x1_0000 => self.out.put(&[b | 25, n1, n0]),
            0x1_0000..0x1_0000_0000 => self.out.put(&[b | 26, n3, n2, n1, n0]),
            _ => self.out.put(&[b | 27, n7, n6, n5, n4, n3, n2, n1, n0]),
        }
    }
}

#[cfg(all(test, feature = "compile"))]
mod tests {
    use super::{decode, decode_from, decode_pointer, encode, encode_pointer, encode_to, Code, EncodeOptions, Error, Form};
    use crate::codec::input::WINDOW;
    use crate::link::{Refused, Source};
    use crate::schemas::leak_link;
    use crate::view::{Arena, View};
    use crate::{json, Type, RESERVED};

    const DOC: &[u8] = br#"{"$schema":"laze:schema","$package":"example:case",
        "shape":{"$type":"variant","$json":{"tag":"kind"},"circle":"circle","named":"named"},
        "circle":{"$type":"record","r":"f64","note":"string"},
        "named":{"$type":"record","name":"string","tags":{"$type":"map","key":"string","value":"u32"}},
        "shapes":{"$type":"list","of":"shape"},
        "bytes":{"$type":"list","of":"u8"},
        "nums":{"$type":"list","of":"f64"},
        "strs":{"$type":"list","of":"string"},
        "pair":{"$type":"record","k":"string","v":"u32"},
        "pairs":{"$type":"list","of":"pair","$json":{"entries":true}},
        "rest":{"$type":"record","n":"u8","all":{"$type":"map","key":"string","value":"u8","$json":{"name":"..."}}}}"#;

    /// Gives pieces of the sizes in turn, and refuses the read after the last of them.
    struct Pieces<'a, S> {
        data: &'a [u8],
        sizes: S,
    }

    impl<S: Iterator<Item = usize>> Source for Pieces<'_, S> {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
            let n = self.sizes.next().ok_or(Refused)?.min(buf.len());
            self.data.read(&mut buf[..n])
        }
    }

    /// The message of a value that is given as JSON.
    fn message(t: Type<'_>, text: &str, form: Form) -> Vec<u8> {
        let (mut a, mut out) = (Arena::new(), Vec::new());
        let off = json::decode(t, text.as_bytes(), &mut a).unwrap();
        EncodeOptions::new().form(form).encode(&mut Arena::new(), t, View { mem: a.as_bytes(), off }, &mut out).unwrap();
        out
    }

    #[test]
    fn every_max_of_the_arena() {
        let l = leak_link(DOC);
        let check = |name: &str, data: &[u8]| {
            let t = l.get(name).unwrap();
            let mut whole = Arena::new();
            let want = decode(t, data, &mut whole);
            let mut fits = false;
            for max in RESERVED..RESERVED + 1024 {
                let mut a = Arena::with_max(max);
                match decode(t, data, &mut a) {
                    Err(e) if e.code == Code::TooLarge => assert_eq!((a.len(), fits), (RESERVED, false), "{name} {max}: {e}"),
                    got => {
                        assert_eq!((got, a.as_bytes()), (want, whole.as_bytes()), "{name} {max}");
                        fits = true;
                    }
                }
            }
            assert!(fits, "{name}");
        };
        for (name, text) in [
            ("bytes", "[1,2,3]"),
            ("nums", "[1.5,2,-3]"),
            ("strs", r#"["one","two",""]"#),
            ("pairs", r#"{"b":1,"a":2}"#),
            ("shapes", r#"[{"kind":"circle","r":1.5,"note":"n"},{"kind":"named","name":"b","tags":{"y":1,"x":2}}]"#),
        ] {
            for form in [Form::Map, Form::Array] {
                check(name, &message(l.get(name).unwrap(), text, form));
            }
        }
        check("rest", b"\xa5\x61n\x01\x61b\x01\x61a\x01\x61a\x02\x61n\x02");
    }

    #[test]
    fn a_record_of_many_fields() {
        let fields: String = (0..130).map(|i| format!(r#","f{i}":{{"$type":"option","of":"u32"}}"#)).collect();
        let doc = format!(
            r#"{{"$schema":"laze:schema","$package":"example:case","opts":{{"$type":"record"{fields},
            "rest":{{"$type":"map","key":"string","value":"u32","$json":{{"name":"..."}}}}}}}}"#
        );
        let t = leak_link(doc.as_bytes()).get("opts").unwrap();
        for text in ["{}", r#"{"f64":1}"#, r#"{"f0":1,"f63":2,"f64":3,"f127":4,"f128":5,"f129":6,"x":7,"y":8}"#] {
            for form in [Form::Map, Form::Array] {
                let mut a = Arena::new();
                let off = decode(t, &message(t, text, form), &mut a).unwrap();
                let mut out = Vec::new();
                json::encode(&mut Arena::new(), t, View { mem: a.as_bytes(), off }, &mut out).unwrap();
                assert_eq!(core::str::from_utf8(&out), Ok(text), "{form:?}");
            }
        }
    }

    #[test]
    fn a_false_length_takes_no_memory() {
        let l = leak_link(DOC);
        for name in ["nums", "strs", "bytes", "shapes", "pairs"] {
            let head = if name == "pairs" { 0xbb } else { 0x9b };
            let data = [head, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
            let r = decode(l.get(name).unwrap(), &data, &mut Arena::with_max(RESERVED + 8192));
            assert_eq!(r, Err(Error::new(Code::Syntax, 9)), "{name}");
        }
    }

    #[test]
    fn a_message_in_pieces() {
        let shapes = leak_link(DOC).get("shapes").unwrap();
        let shape = |i: usize| match i % 2 {
            0 => format!(r#"{{"kind":"circle","r":{i}.5,"note":"{}\u00e9"}}"#, "x".repeat(i % 97)),
            _ => format!(r#"{{"kind":"named","name":"n{i}","tags":{{"a":{i},"b":2}}}}"#),
        };
        let text = format!("[{}]", (0..4000).map(shape).collect::<Vec<_>>().join(","));
        let window = || Arena::with_max(RESERVED + WINDOW as u32);
        for form in [Form::Map, Form::Array] {
            let data = message(shapes, &text, form);
            assert!(data.len() > 4 * WINDOW);
            let mut whole = Arena::new();
            let want = decode(shapes, &data, &mut whole);
            assert!(want.is_ok(), "{want:?}");
            for sizes in [&[1][..], &[3, 7], &[WINDOW - 1, 5]] {
                let mut a = Arena::new();
                let mut pieces = Pieces { data: &data, sizes: sizes.iter().copied().cycle() };
                let got = decode_from(&mut window(), shapes, &mut pieces, &mut a);
                assert_eq!((got, a.as_bytes()), (want, whole.as_bytes()), "{sizes:?}");
            }
            let got = decode_from(&mut window(), shapes, &mut Pieces { data: &data, sizes: [100, 23].into_iter() }, &mut Arena::new());
            assert_eq!(got, Err(Error::new(Code::Refused, 123)));
        }
    }

    #[test]
    fn a_tag_after_the_window() {
        let shapes = leak_link(DOC).get("shapes").unwrap();
        let note = "x".repeat(WINDOW);
        let head = [0x79, (WINDOW >> 8) as u8, WINDOW as u8];
        let kind = b"\x64kind\x66circle".as_slice();
        let rest = [b"\x61r\x01\x64note", &head[..], note.as_bytes()].concat();
        let first = [b"\x81\xa3", kind, &rest].concat();
        let last = [b"\x81\xa3", &rest[..], kind].concat();
        let decode = |data: &[u8]| decode_from(&mut Arena::with_max(RESERVED + WINDOW as u32), shapes, &mut &*data, &mut Arena::new());
        assert!(decode(&first).is_ok());
        let e = decode(&last).unwrap_err();
        assert_eq!(e.code, Code::TooLarge, "the window keeps the map while it finds the tag");
        assert_eq!(decode_pointer(&last, e).to_string(), "/0/note");
        assert_eq!(decode_from(&mut Arena::with_max(RESERVED), shapes, &mut &*first, &mut Arena::new()), Err(Error::new(Code::TooLarge, 0)));
    }

    #[test]
    fn a_pointer_of_bytes_that_are_not_utf8() {
        let pairs = leak_link(DOC).get("pairs").unwrap();
        let mut a = Arena::new();
        let off = json::decode(pairs, br#"{"b":1,"a":2}"#, &mut a).unwrap();
        let mem: Vec<u8> = a.as_bytes().iter().map(|&b| if matches!(b, b'a' | b'b') { 0xff } else { b }).collect();
        let v = View { mem: &mem, off };
        let e = encode(&mut Arena::new(), pairs, v, &mut Vec::new()).unwrap_err();
        assert_eq!(e.code, Code::DuplicateKey);
        assert_eq!(encode_pointer(&Arena::new(), pairs, v, e).unwrap().to_string(), "/\u{fffd}");
    }

    #[test]
    fn an_encode_that_has_no_room() {
        let pairs = leak_link(DOC).get("pairs").unwrap();
        let text = (0..1000).rev().map(|i| format!(r#""k{i:04}":{i}"#)).collect::<Vec<_>>().join(",");
        let mut a = Arena::new();
        let off = json::decode(pairs, format!("{{{text}}}").as_bytes(), &mut a).unwrap();
        let v = View { mem: a.as_bytes(), off };
        let encode_to = |max: u32, sink: &mut dyn crate::link::Sink| encode_to(&mut Arena::with_max(RESERVED + max), pairs, v, sink);
        let mut out = Vec::new();
        assert_eq!(encode_to(4095, &mut out), Err(Error::new(Code::TooLarge, 0)));
        assert_eq!(encode_to(4096 + 3999, &mut out), Err(Error::new(Code::TooLarge, 3)), "no room to look for a repeated key");
        assert_eq!(encode_to(4096 + 4000, &mut out), Ok(()));
        let mut writes = 0;
        let mut second = |_: &[u8]| {
            writes += 1;
            if writes == 2 { Err(Refused) } else { Ok(()) }
        };
        assert_eq!(encode_to(4096 + 4000, &mut second), Err(Error::new(Code::Refused, 4096)));
        assert_eq!(writes, 2);
    }
}
