//! The wasm call ABI (`spec/abi.md`): how a host and a wasm guest call the members of an
//! interface across a module's linear memory.
//!
//! A scalar passes as one core value. A `string`, a trusted type and a `list` of `u8` pass as a
//! pointer and a length over their bytes. Any other value passes as a pointer and a length over a
//! contained value (`spec/layout.md` Contained values), which is a whole arena that holds the value
//! at [`RESERVED`]. One `memcpy` moves it into the other side's memory, and no pointer changes.
//!
//! This module holds what both sides share: the names and core signatures of funcs, and the
//! conversion of arguments and results to and from bytes. A host reads and writes the guest's
//! memory through its own wasm runtime.
//!
//! The feature `guest` adds the module `guest`, the runtime of a guest written in Rust.

use core::fmt::{self, Write};
use core::str;

use crate::formats::layout::NodeKind;
use crate::link::{mismatch, Arg, ArgKind, CallError};
use crate::view::{Arena, Code, Elem, Error, List, Str, ValidateError, Validator, View};
use crate::{Interface, Text, Type, RESERVED};

#[cfg(feature = "guest")]
pub mod guest;
/// The interface `laze:guest/info`, which every guest exports. Its value `funcs` holds the name and
/// the func hash of each func of the guest, which a host checks when it instantiates the guest.
#[allow(missing_docs)]
pub mod info;

/// Each argument, result and write to a sink is fewer bytes than this.
pub const MAX_LEN: u32 = 1 << 28;

/// A core wasm value type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
}

impl ValType {
    /// The name of the type in the wasm text format, such as `i32`.
    pub fn name(self) -> &'static str {
        match self {
            ValType::I32 => "i32",
            ValType::I64 => "i64",
            ValType::F32 => "f32",
            ValType::F64 => "f64",
        }
    }
}

/// The core params of a param of type `ty`: one for a scalar, an fd for a sink or a source, and a
/// pointer and a length for any other type.
pub fn params(ty: Type<'_>) -> &'static [ValType] {
    match ty.arg_kind() {
        ArgKind::Scalar => match ty.deref().node().kind() {
            NodeKind::S64 | NodeKind::U64 => &[ValType::I64],
            NodeKind::F32 => &[ValType::F32],
            NodeKind::F64 => &[ValType::F64],
            _ => &[ValType::I32],
        },
        ArgKind::Sink | ArgKind::Values | ArgKind::Source => &[ValType::I32],
        ArgKind::Text | ArgKind::Bytes | ArgKind::Value => &[ValType::I32, ValType::I32],
    }
}

/// The core result of a result of type `ty`: a scalar, or for a result in memory the address of a
/// pointer and a length.
pub fn result(ty: Type<'_>) -> ValType {
    match ty.arg_kind() {
        ArgKind::Scalar => params(ty)[0],
        _ => ValType::I32,
    }
}

/// The wasm module name of the imports of `interface`, such as `example:shop/catalog@1.4.0`: the
/// package name, `/`, the name of the interface in kebab-case, and for a versioned package `@` and
/// the version.
pub fn module_name(interface: Interface<'_>) -> impl fmt::Display {
    fmt::from_fn(move |f| {
        let (package, version) = match interface.package().split_once('@') {
            Some((p, v)) => (p, Some(v)),
            None => (interface.package(), None),
        };
        write!(f, "{package}/{}", field_name(interface.name()))?;
        match version {
            Some(v) => write!(f, "@{v}"),
            None => Ok(()),
        }
    })
}

/// The field name of a member: its `name` in kebab-case, such as `get-order`.
pub fn field_name(name: &str) -> impl fmt::Display {
    fmt::from_fn(move |f| {
        for c in name.chars() {
            if c.is_ascii_uppercase() {
                f.write_char('-')?;
            }
            f.write_char(c.to_ascii_lowercase())?;
        }
        Ok(())
    })
}

/// The export name of a member, such as `example:shop/catalog@1.4.0#get-order`: the module name of
/// `interface`, `#`, and the field name of the member.
pub fn export_name(interface: Interface<'_>, member: u32) -> impl fmt::Display {
    fmt::from_fn(move |f| {
        let member = interface.members().get(member);
        write!(f, "{}#{}", module_name(interface), field_name(member.name().as_str()))
    })
}

fn at(mem: &[u8], ptr: u32, len: u32) -> Option<&[u8]> {
    mem.get(ptr as usize..)?.get(..len as usize)
}

/// The `len` bytes at `ptr` of the memory `mem`. Fails with [`CallError::Failed`] if they are not
/// all in `mem`, or if `len` is [`MAX_LEN`] or more.
pub fn region(mem: &[u8], ptr: u32, len: u32) -> Result<&[u8], CallError> {
    if len >= MAX_LEN {
        return Err(CallError::Failed(Text::new(format_args!("a region of {len} bytes, 2^28 or more"))));
    }
    at(mem, ptr, len).ok_or_else(|| CallError::Failed(Text::new(format_args!("a region at {ptr} past the end of memory"))))
}

/// The bytes of a result in memory, whose pointer and length are at `addr` of the memory `mem`.
/// Fails as [`region`] does, for the pair and for the bytes.
pub fn pair(mem: &[u8], addr: u32) -> Result<&[u8], CallError> {
    let p = at(mem, addr, 8).ok_or_else(|| CallError::Failed(Text::new(format_args!("a pair at {addr} past the end of memory"))))?;
    let word = |i: usize| u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]);
    region(mem, word(0), word(4))
}

/// Makes the argument of type `ty` in memory from the `bytes` that a call passed.
///
/// Text must be UTF-8. It carries the trust of the side that sent it if `ty` is a trusted type
/// (`spec/interface.md` Trusted types). A value is at [`RESERVED`] of `bytes`, and is not validated
/// here: the implementation validates what it reads.
pub fn arg<'a>(ty: Type<'_>, bytes: &'a [u8]) -> Result<Arg<'a>, CallError> {
    match ty.arg_kind() {
        ArgKind::Text => Ok(Arg::Text(str::from_utf8(bytes).map_err(|_| CallError::Failed("text that is not UTF-8".into()))?)),
        ArgKind::Bytes => Ok(Arg::Bytes(bytes)),
        ArgKind::Value => Ok(Arg::Value(View { mem: bytes, off: RESERVED })),
        _ => Err(mismatch()),
    }
}

/// Validates `v` as [`Type::validate`] does, and returns whether it is a contained value
/// (`spec/layout.md` Contained values): it is at [`RESERVED`], and every byte of its memory that it
/// does not use is 0.
///
/// A host calls this for each value that a guest writes to a sink of values.
pub fn validate_contained(ty: Type<'_>, work: &mut Arena, v: View<'_>) -> Result<bool, ValidateError> {
    let mut c = Validator::new(v.mem, work.claims());
    c.value(ty, v.off)?;
    Ok(v.off == RESERVED && c.zero_elsewhere())
}

/// The bytes that the argument `arg` of type `ty` passes as: the text, the bytes of a `list` of
/// `u8`, or the arena of a contained value.
///
/// A value is validated first, with `work` as the work arena. A value that is not contained is
/// copied into `copy`, which is emptied first. So is a value whose pointers share memory, which
/// write views can build. The copy holds each shared place once per pointer.
///
/// Fails with [`CallError::Arena`] if the bytes are [`MAX_LEN`] or more, or if `work` or `copy` has
/// no room.
pub fn lower<'a>(ty: Type<'_>, arg: &'a Arg<'_>, work: &mut Arena, copy: &'a mut Arena) -> Result<&'a [u8], CallError> {
    let bytes = match *arg {
        Arg::Text(t) if ty.arg_kind() == ArgKind::Text => t.as_bytes(),
        Arg::Bytes(b) if ty.arg_kind() == ArgKind::Bytes => b,
        Arg::Value(v) if ty.arg_kind() == ArgKind::Value => match validate_contained(ty, work, v) {
            Ok(true) => v.mem,
            Ok(false) | Err(ValidateError::Invalid(Error { code: Code::Overlap, .. })) => {
                copy.clear();
                ty.copy(v, copy).map_err(|_| CallError::Arena)?;
                copy.as_bytes()
            }
            Err(ValidateError::Arena) => return Err(CallError::Arena),
            Err(ValidateError::Invalid(e)) => return Err(CallError::Failed(Text::new_in(format_args!("an argument is not valid: {e}"), work.heap()))),
        },
        _ => return Err(mismatch()),
    };
    if bytes.len() >= MAX_LEN as usize {
        return Err(CallError::Arena);
    }
    Ok(bytes)
}

/// The result in memory of type `ty` that a call added to `out`, as an argument to pass to
/// [`lower`]. `result` is what [`Call::run`](crate::link::Call::run) returned.
pub fn read_result<'a>(ty: Type<'_>, out: &'a Arena, result: u64) -> Result<Arg<'a>, CallError> {
    let v = View { mem: out.as_bytes(), off: result as u32 };
    match ty.arg_kind() {
        ArgKind::Text => arg(ty, Str(v).bytes()),
        ArgKind::Bytes => Ok(Arg::Bytes(List::<u8>::of(v).bytes())),
        ArgKind::Value => Ok(Arg::Value(v)),
        _ => Err(mismatch()),
    }
}

/// Adds the result in memory of type `ty` to `out`, from the `bytes` that a call returned, and
/// returns its offset, as [`Implementation::call`](crate::link::Implementation::call) does.
///
/// Text must be UTF-8. A value must be valid, so a caller that does not trust the other side
/// validates it in `bytes` first, at [`RESERVED`].
///
/// Fails with [`CallError::Arena`] if `out` has no room.
pub fn lift(ty: Type<'_>, bytes: &[u8], out: &mut Arena) -> Result<u64, CallError> {
    let off = match arg(ty, bytes)? {
        Arg::Text(t) => {
            let r = out.alloc::<Str>()?;
            let s = out.alloc_str(t)?;
            out.at(r).set(s);
            r.off()
        }
        Arg::Bytes(b) => {
            let r = out.alloc::<List<u8>>()?;
            let l = out.alloc_slice(b)?;
            out.at(r).set(l);
            r.off()
        }
        _ => ty.append(bytes, RESERVED, out)?,
    };
    Ok(off.into())
}

