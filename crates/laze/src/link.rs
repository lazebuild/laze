//! Calling the members of an interface (`spec/interface.md`).
//!
//! An [`Implementation`] runs the members of one [`Interface`]. It is host code, an export of a
//! template set, or a wasm module. A caller calls a member by its index ([`Implementation::call`]).
//! [`bind`] finds the implementation of an import, and [`Bound::member`] the index of a member in it.
//!
//! ```
//! use laze::link::{bind, Arg, Call, CallError, Implementation};
//! use laze::schemas::build;
//! use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
//! use laze::view::{Arena, Str};
//! use laze::Interface;
//!
//! let json = br#"{"$schema": "laze:schema", "$package": "example:hello",
//!     "greeter": {"$type": "interface", "greet": {"$type": "func", "params": {"name": "string"}, "result": "string"}}}"#;
//! let mut a = Arena::new();
//! let mut errors = |e: &laze::schemas::Error| {
//!     eprintln!("{e}");
//!     Ok(())
//! };
//! let off = laze::json::decode(TYPE_SCHEMA, json, &mut a)?;
//! let doc: SchemaRef = a.ref_at(off);
//! let built = build(&[a.get(doc)], &[], &mut errors)?;
//! let schemas = built.schemas();
//! let hello = schemas.package("example:hello").unwrap();
//!
//! /// Host code that implements `greeter`.
//! struct Greeter<'a>(Interface<'a>);
//!
//! impl Implementation for Greeter<'_> {
//!     fn interface(&self) -> Interface<'_> {
//!         self.0
//!     }
//!
//!     fn call(&self, _member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
//!         let [name] = laze::link::args(args)?;
//!         let r = call.out.alloc::<Str>()?;
//!         let s = call.out.alloc_str(&format!("Hello, {}", name.text()?))?;
//!         call.out.at(r).set(s);
//!         Ok(r.off().into())
//!     }
//! }
//!
//! let greeter = hello.interface("greeter").unwrap();
//! let host = Greeter(greeter);
//! let greet = greeter.member("greet").unwrap();
//! let bound = bind(greeter, &[&host], laze::GLOBAL)?;
//!
//! let mut out = Arena::new();
//! let mut call = Call::new(&mut out);
//! let result = call.run(bound.implementation, bound.member(greet)?, &mut [Arg::Text("Ada")])?;
//! let greeting = call.result::<Str>(result);
//! assert_eq!(out.get(greeting).as_str(), "Hello, Ada");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use alloc::vec::Vec;
use core::alloc::Allocator;
use core::fmt;

use crate::formats::layout::NodeKind;
use crate::linked::line_of;
use crate::view::{Arena, Ref, ValidateError, View};
use crate::{Budget, Heap, Interface, Spent, Text, Type};

/// The greatest height of an instance. The height is 1 more than that of the instance's highest
/// implementation, so calls between instances nest at most 16 deep.
pub const MAX_HEIGHT: u32 = 16;

/// Code that runs the members of one interface. Threads share it.
pub trait Implementation: Sync {
    /// The interface that this implements.
    fn interface(&self) -> Interface<'_>;

    /// The most instances that a call passes through: 0 for host code, and the height of the
    /// instance for one of its exports.
    fn height(&self) -> u32 {
        0
    }

    /// Runs the member at index `member` of the interface. `args` holds one argument for each
    /// param, and is empty for a value member. The implementation validates each value in `args`
    /// before it reads it.
    ///
    /// Returns the bits of a scalar result, as [`Arg::Scalar`] holds them, or 0 if the func has no
    /// result. It adds a result in memory to [`Call::out`], and returns its offset there.
    ///
    /// Callers use [`Call::run`], which calls this.
    fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError>;
}

/// An argument of a call. The methods that read it fail with [`CallError::Failed`] if it is of
/// another case.
pub enum Arg<'a> {
    /// A number, `bool`, `char`, enum or flags type, as 64 bits.
    ///
    /// - An integer is in the low bits, and the bits above it are ignored.
    /// - A float is its bits.
    /// - A `bool` is 1 or 0.
    /// - A `char` is its scalar value.
    /// - An enum is the index of its case.
    /// - Flags are their bits.
    Scalar(u64),
    /// A `string` or a trusted type. A caller that passes text for a trusted type vouches for the
    /// text, as the type's `known_to_satisfy_contract` does.
    Text(&'a str),
    /// A `list` of `u8` that has no fixed `len`.
    Bytes(&'a [u8]),
    /// A value of any other type, at `off` of `mem`.
    Value(View<'a>),
    /// A sink of `u8` or of a trusted type, to which the func writes bytes or text.
    Sink(&'a mut dyn Sink),
    /// A sink of a data type, to which the func writes values.
    Values(&'a mut dyn Values),
    /// A source of `u8` or of a trusted type, from which the func reads bytes or text.
    Source(&'a mut dyn Source),
}

impl<'a> Arg<'a> {
    /// The scalar. Also fails if the bits are not a value of `T`.
    pub fn scalar<T: Bits>(&self) -> Result<T, CallError> {
        match *self {
            Arg::Scalar(bits) => scalar(bits),
            _ => Err(mismatch()),
        }
    }

    /// The text of a `string` or a trusted type.
    pub fn text(&self) -> Result<&'a str, CallError> {
        match *self {
            Arg::Text(s) => Ok(s),
            _ => Err(mismatch()),
        }
    }

    /// The bytes of a `list` of `u8`.
    pub fn bytes(&self) -> Result<&'a [u8], CallError> {
        match *self {
            Arg::Bytes(b) => Ok(b),
            _ => Err(mismatch()),
        }
    }

    /// Validates the value as one of type `ty`, and returns it. `work` is the work arena of
    /// [`Type::validate`].
    pub fn value(&self, ty: Type<'_>, work: &mut Arena) -> Result<View<'a>, CallError> {
        let Arg::Value(v) = *self else { return Err(mismatch()) };
        match ty.validate(work, v) {
            Ok(_) => Ok(v),
            Err(ValidateError::Arena) => Err(CallError::Arena),
            Err(ValidateError::Invalid(e)) => Err(CallError::Failed(Text::new_in(format_args!("an argument is not valid: {e}"), work.heap()))),
        }
    }

    /// The sink of bytes or text.
    pub fn sink(&mut self) -> Result<&mut dyn Sink, CallError> {
        match self {
            Arg::Sink(s) => Ok(&mut **s),
            _ => Err(mismatch()),
        }
    }

    /// The sink of values.
    pub fn values(&mut self) -> Result<&mut dyn Values, CallError> {
        match self {
            Arg::Values(s) => Ok(&mut **s),
            _ => Err(mismatch()),
        }
    }

    /// The source.
    pub fn source(&mut self) -> Result<&mut dyn Source, CallError> {
        match self {
            Arg::Source(s) => Ok(&mut **s),
            _ => Err(mismatch()),
        }
    }
}

/// `args` as an array, or [`CallError::Failed`] if it does not hold `N` arguments.
pub fn args<'a, 'b, const N: usize>(args: &'b mut [Arg<'a>]) -> Result<&'b mut [Arg<'a>; N], CallError> {
    args.try_into().map_err(|_| mismatch())
}

pub(crate) fn mismatch() -> CallError {
    CallError::Failed("the arguments are not those of the member".into())
}

/// The error of a sink that does not take a write, or of a source that does not allow a read. The
/// caller that refused knows why. The func then fails with [`CallError::Refused`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

impl From<crate::view::Error> for CallError {
    /// An allocation in [`Call::out`] fails only when the arena has no room.
    fn from(_: crate::view::Error) -> CallError {
        CallError::Arena
    }
}

impl From<Refused> for CallError {
    fn from(_: Refused) -> CallError {
        CallError::Refused
    }
}

/// Where a func writes its output of bytes or text, in order (`spec/interface.md` Sinks and
/// sources). A write of text may end inside a character.
///
/// A closure with the signature of [`Sink::write`] is a sink. So is a `Vec<u8>`, which refuses a
/// write only if its allocator has no memory.
pub trait Sink {
    /// Takes all of `bytes`, or refuses them. The func then fails, so a caller refuses a write to
    /// stop a func or to limit its output.
    fn write(&mut self, bytes: &[u8]) -> Result<(), Refused>;
}

impl<F: FnMut(&[u8]) -> Result<(), Refused>> Sink for F {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        self(bytes)
    }
}

impl<A: Allocator> Sink for Vec<u8, A> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        self.try_reserve(bytes.len()).map_err(|_| Refused)?;
        self.extend_from_slice(bytes);
        Ok(())
    }
}

/// Where a func writes values of a data type, one whole value for each write.
///
/// A closure with the signature of [`Values::put`] is a sink of values.
pub trait Values {
    /// Takes the value `v`, or refuses it, and the func then fails. `v` is in the memory of the
    /// func, and is valid until this returns.
    fn put(&mut self, v: View<'_>) -> Result<(), Refused>;
}

impl<F: FnMut(View<'_>) -> Result<(), Refused>> Values for F {
    fn put(&mut self, v: View<'_>) -> Result<(), Refused> {
        self(v)
    }
}

/// Where a func reads its input of bytes or text, in order. A read of text may end inside a
/// character.
///
/// A `&[u8]` is a source. Each read takes bytes from its front.
pub trait Source {
    /// Reads the next bytes into `buf`, which is not empty, and returns how many it read. That is
    /// at least 1, or 0 at the end. If this refuses the read, the func fails.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused>;
}

impl Source for &[u8] {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
        let n = buf.len().min(self.len());
        let (piece, rest) = self.split_at(n);
        buf[..n].copy_from_slice(piece);
        *self = rest;
        Ok(n)
    }
}

/// How a value of a type passes in a call, as the case of [`Arg`] of the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum ArgKind {
    Scalar,
    Text,
    Bytes,
    Value,
    Sink,
    Values,
    Source,
}

impl ArgKind {
    /// The kind's name, such as `scalar`.
    pub fn name(self) -> &'static str {
        match self {
            ArgKind::Scalar => "scalar",
            ArgKind::Text => "text",
            ArgKind::Bytes => "bytes",
            ArgKind::Value => "value",
            ArgKind::Sink => "sink",
            ArgKind::Values => "values",
            ArgKind::Source => "source",
        }
    }
}

impl Type<'_> {
    /// How a value of this type passes in a call, with its references followed.
    pub fn arg_kind(self) -> ArgKind {
        let t = self.deref();
        let n = t.node();
        let elem = || t.at(n.elem_ty()).deref().node().kind();
        match n.kind() {
            k if k.is_scalar() => ArgKind::Scalar,
            k if k.is_text() => ArgKind::Text,
            NodeKind::List if n.len() == 0 && elem() == NodeKind::U8 => ArgKind::Bytes,
            NodeKind::Sink if matches!(elem(), NodeKind::U8 | NodeKind::Trusted) => ArgKind::Sink,
            NodeKind::Sink => ArgKind::Values,
            NodeKind::Source => ArgKind::Source,
            _ => ArgKind::Value,
        }
    }
}

/// A type whose values pass as [`Arg::Scalar`].
pub trait Bits: Sized {
    /// The value as 64 bits.
    fn into_bits(self) -> u64;

    /// The value of `bits`, or `None` if they are not a value of the type: a `bool` other than 0
    /// and 1, a `char` that is not a scalar value, or an enum index without a case. An integer
    /// takes the low bits.
    fn try_from_bits(bits: u64) -> Option<Self>;
}

macro_rules! int_bits {
    ($($t:ty),*) => {$(
        impl Bits for $t {
            fn into_bits(self) -> u64 {
                self as u64
            }

            fn try_from_bits(bits: u64) -> Option<Self> {
                Some(bits as $t)
            }
        }
    )*};
}

int_bits!(u8, u16, u32, u64, i8, i16, i32, i64);

impl Bits for f32 {
    fn into_bits(self) -> u64 {
        self.to_bits() as u64
    }

    fn try_from_bits(bits: u64) -> Option<Self> {
        Some(f32::from_bits(bits as u32))
    }
}

impl Bits for f64 {
    fn into_bits(self) -> u64 {
        self.to_bits()
    }

    fn try_from_bits(bits: u64) -> Option<Self> {
        Some(f64::from_bits(bits))
    }
}

impl Bits for bool {
    fn into_bits(self) -> u64 {
        self as u64
    }

    fn try_from_bits(bits: u64) -> Option<Self> {
        match bits {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

impl Bits for char {
    fn into_bits(self) -> u64 {
        self as u64
    }

    fn try_from_bits(bits: u64) -> Option<Self> {
        char::from_u32(u32::try_from(bits).ok()?)
    }
}

/// The value of type `T` of `bits`, an argument or a result, or [`CallError::Failed`] if they are
/// not a value of `T`.
pub fn scalar<T: Bits>(bits: u64) -> Result<T, CallError> {
    T::try_from_bits(bits).ok_or_else(|| CallError::Failed(Text::new(format_args!("{bits:#x} is not a value of its type"))))
}

/// The result arena, the limits and the cost of a call.
///
/// Clear [`Call::out`] before each call. A call adds its result to the arena, so earlier results stay
/// until you clear it.
pub struct Call<'a> {
    /// The arena that takes the result. The implementation may use its free space as work memory.
    pub out: &'a mut Arena,
    /// The limits of each call. Only a template set counts what it spends.
    pub limits: Budget,
    /// What the last call spent, also if it failed. It is zero unless a template set ran.
    pub spent: Spent,
}

impl<'a> Call<'a> {
    /// A call that adds its result to `out`, with the limits of [`Budget::Untrusted`].
    pub fn new(out: &'a mut Arena) -> Call<'a> {
        Call { out, limits: Budget::Untrusted, spent: Spent::default() }
    }

    /// Runs the member at index `member` of `implementation` with `args`, and returns what
    /// [`Implementation::call`] does. A call that fails adds nothing to [`Call::out`].
    ///
    /// # Panics
    ///
    /// If the implementation clears [`Call::out`], or truncates it below its length at the start of
    /// the call.
    pub fn run(&mut self, implementation: &dyn Implementation, member: u32, args: &mut [Arg<'_>]) -> Result<u64, CallError> {
        self.spent = Spent::default();
        let start = self.out.len();
        let mut held = Held { start, outer: self.out.hold(start), done: false, call: self };
        let r = implementation.call(member, args, held.call);
        held.done = r.is_ok();
        r
    }

    /// A handle to the result in memory at `result`, the offset that [`Call::run`] returned.
    pub fn result<T>(&self, result: u64) -> Ref<T> {
        self.out.ref_at(result as u32)
    }
}

/// A call in progress. It protects the values of [`Call::out`] below `start`. If the call fails or
/// panics, it drops what the call added.
struct Held<'c, 'a> {
    call: &'c mut Call<'a>,
    start: u32,
    outer: u32,
    done: bool,
}

impl Drop for Held<'_, '_> {
    fn drop(&mut self) {
        self.call.out.hold(self.outer);
        if !self.done {
            self.call.out.truncate(self.start);
        }
    }
}

/// A limit that stops a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// The steps of its [`Limits`](crate::Limits).
    Cost,
    /// The bytes of its [`Limits`](crate::Limits).
    Memory,
}

impl Limit {
    /// The name of the limit in the specification, such as `cost_limit`.
    pub fn name(self) -> &'static str {
        match self {
            Limit::Cost => "cost_limit",
            Limit::Memory => "memory_limit",
        }
    }
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Why a call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The implementation failed, with a message for a person.
    Failed(Text),
    /// [`Call::out`] has no room for the result.
    Arena,
    /// The call went past a limit of [`Call::limits`].
    Limit(Limit),
    /// The implementation is in another call. A wasm instance runs one call at a time.
    Busy,
    /// A sink refused a write, or a source refused a read.
    Refused,
}

impl CallError {
    /// The name of the error in the specification: `call_failed`, `too_large`, `busy`, `refused`,
    /// or the name of the limit.
    pub fn code(&self) -> &'static str {
        match self {
            CallError::Failed(_) => "call_failed",
            CallError::Arena => "too_large",
            CallError::Busy => "busy",
            CallError::Refused => "refused",
            CallError::Limit(l) => l.name(),
        }
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallError::Failed(message) => write!(f, "call_failed: {message}"),
            _ => f.write_str(self.code()),
        }
    }
}

impl core::error::Error for CallError {}

/// The implementation that [`bind`] found for an import of a unit.
#[derive(Clone, Copy)]
pub struct Bound<'a> {
    /// The implementation.
    pub implementation: &'a dyn Implementation,
    import: Interface<'a>,
    heap: Heap,
}

/// Why an implementation does not link to an import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindError {
    /// What is wrong.
    pub code: BindCode,
    /// The package, the interface and the member, such as `example:shop#stock.count`.
    name: Text,
}

/// What is wrong with a [`BindError`] (`spec/interface.md` Instantiate).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindCode {
    /// No implementation is of an interface that the unit imports.
    MissingInterface,
    /// Two implementations are of the same imported interface.
    DuplicateInterface,
    /// An implementation is of an interface that the unit does not import.
    UnusedInterface,
    /// The implementation lacks a member that the unit uses.
    MissingFunc,
    /// A member that the unit uses has another func hash in the implementation.
    IncompatibleFunc,
    /// The instance would be higher than [`MAX_HEIGHT`].
    InstanceHeight,
}

impl BindCode {
    /// The name of the code in the specification, such as `missing_interface`.
    pub fn name(self) -> &'static str {
        match self {
            BindCode::MissingInterface => "missing_interface",
            BindCode::DuplicateInterface => "duplicate_interface",
            BindCode::UnusedInterface => "unused_interface",
            BindCode::MissingFunc => "missing_func",
            BindCode::IncompatibleFunc => "incompatible_func",
            BindCode::InstanceHeight => "instance_height",
        }
    }
}

impl fmt::Display for BindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.name(), self.name)
    }
}

impl core::error::Error for BindError {}

impl BindError {
    fn new(code: BindCode, interface: Interface<'_>, member: Option<&str>, heap: Heap) -> BindError {
        let (package, name) = (interface.package(), interface.name());
        let name = match member {
            Some(m) => Text::new_in(format_args!("{package}#{name}.{m}"), heap),
            None => Text::new_in(format_args!("{package}#{name}"), heap),
        };
        BindError { code, name }
    }

    /// The package, and the interface with its member.
    fn parts(&self) -> (&str, &str) {
        self.name.split_once('#').unwrap_or((&self.name, ""))
    }

    /// The package of the interface, such as `example:shop@1.4.0`.
    pub fn package(&self) -> &str {
        self.parts().0
    }

    /// The name of the interface.
    pub fn interface(&self) -> &str {
        let (_, name) = self.parts();
        name.split_once('.').map_or(name, |(interface, _)| interface)
    }

    /// The name of the member, for [`BindCode::MissingFunc`] and [`BindCode::IncompatibleFunc`].
    pub fn member(&self) -> Option<&str> {
        Some(self.parts().1.split_once('.')?.1)
    }
}

/// Whether an implementation of `x` can link to an import of `import`: both have the same package
/// name, compatibility line and name.
fn matches(x: Interface<'_>, import: Interface<'_>) -> bool {
    x.name() == import.name() && line_of(x.package()) == line_of(import.package())
}

/// Finds the implementation in `given` of the interface `import`, by package name, compatibility
/// line and name (`spec/interface.md` Instantiate). `heap` holds the text of an error.
pub fn bind<'a>(import: Interface<'a>, given: &[&'a dyn Implementation], heap: Heap) -> Result<Bound<'a>, BindError> {
    let fail = |code| BindError::new(code, import, None, heap);
    let mut found = given.iter().filter(|g| matches(g.interface(), import));
    let implementation = *found.next().ok_or_else(|| fail(BindCode::MissingInterface))?;
    if found.next().is_some() {
        return Err(fail(BindCode::DuplicateInterface));
    }
    if implementation.height() >= MAX_HEIGHT {
        return Err(fail(BindCode::InstanceHeight));
    }
    Ok(Bound { implementation, import, heap })
}

impl Bound<'_> {
    /// The implementation's index of the member that has the index `member` in the import. Finds it
    /// by name, and fails if it is missing or has another func hash.
    pub fn member(&self, member: u32) -> Result<u32, BindError> {
        let mine = self.import.members().get(member);
        let fail = |code| BindError::new(code, self.import, Some(mine.name().as_str()), self.heap);
        let theirs = self.implementation.interface().members();
        // The member is most often at the same index, so the search starts there.
        let j = (member..theirs.len())
            .chain(0..member.min(theirs.len()))
            .find(|&j| theirs.get(j).name() == mine.name())
            .ok_or_else(|| fail(BindCode::MissingFunc))?;
        match theirs.get(j).hash().bytes() == mine.hash().bytes() {
            true => Ok(j),
            false => Err(fail(BindCode::IncompatibleFunc)),
        }
    }
}

/// Checks that each implementation in `given` is of an import of the unit, where `bound` holds what
/// [`bind`] found for each import. Fails with [`BindCode::UnusedInterface`] if one is not. `heap`
/// holds the text of the error.
pub fn check_used(bound: &[Bound<'_>], given: &[&dyn Implementation], heap: Heap) -> Result<(), BindError> {
    match given.iter().find(|g| !bound.iter().any(|b| matches(g.interface(), b.import))) {
        Some(g) => Err(BindError::new(BindCode::UnusedInterface, g.interface(), None, heap)),
        None => Ok(()),
    }
}
