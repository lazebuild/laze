//! The C API. `laze.h` declares and documents it: a type here such as `LazeBytes` is `laze_bytes`
//! there. Each func is safe to call as `laze.h` says.
//!
//! A handle that the host holds is an `Arc`. It also holds what it was made from, so the host may
//! free handles in any order, except that an instance outlives each instance that is linked to its
//! exports.
#![allow(clippy::missing_safety_doc)]

use core::ffi::c_void;
use core::{ptr, slice};
use alloc::sync::Arc;

use laze::cbor::{self, EncodeOptions, Form};
use laze::formats::meta;
use laze::link::{CallError, Refused, Sink, Source, Values};
use laze::templates::{CompileError, Diagnostic, Error, Mode, Severity};
use laze::values::{CheckError, Rules};
use laze::view::{self, Arena, View};
use laze::{Budget, Limits, RESERVED, Schemas, Spent, Type, json};

use crate::{CodecFailure, Failure, Format, codec_failure, cut, decode_json, package_at, placed, source_failure, type_of};

mod run;
pub use run::*;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LazeBytes {
    pub ptr: *const u8,
    pub len: usize,
}

impl LazeBytes {
    const EMPTY: LazeBytes = LazeBytes { ptr: ptr::null(), len: 0 };

    /// # Safety
    /// The bytes are readable for `'a`.
    unsafe fn get<'a>(self) -> &'a [u8] {
        if self.len == 0 { &[] } else { unsafe { slice::from_raw_parts(self.ptr, self.len) } }
    }

    fn of(b: &[u8]) -> LazeBytes {
        if b.is_empty() { LazeBytes::EMPTY } else { LazeBytes { ptr: b.as_ptr(), len: b.len() } }
    }

    /// Bytes for the caller, which [`laze_free`] frees.
    fn give(v: Vec<u8>) -> LazeBytes {
        let b = v.into_boxed_slice();
        let len = b.len();
        LazeBytes { ptr: Box::into_raw(b).cast::<u8>(), len }
    }
}

#[repr(C)]
pub struct LazeLinked {
    pub file: LazeBytes,
    pub imports: *const u32,
    pub n: usize,
}

pub struct LazeSchemas {
    // Borrows `_files`, or files that the host keeps until it frees this.
    schemas: Schemas<'static>,
    _files: Vec<(Vec<u8>, Vec<u32>)>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LazeTypeRef {
    pub schema: u32,
    pub index: u32,
}

pub type LazeArena = Arena;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LazeLimits {
    pub steps: u64,
    pub bytes: u64,
    pub output: u32,
    pub depth: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LazeSpent {
    pub steps: u64,
    pub bytes: u64,
}

#[repr(C)]
pub struct LazeSource {
    pub label: LazeBytes,
    pub text: LazeBytes,
}

#[repr(C)]
pub struct LazePair {
    pub name: LazeBytes,
    pub value: LazeBytes,
}

#[repr(C)]
pub struct LazeError {
    pub code: LazeBytes,
    pub package: LazeBytes,
    pub label: LazeBytes,
    pub line: u32,
    pub col: u32,
    pub offset: u32,
    pub pointer: LazeBytes,
    pub message: LazeBytes,
    pub text: LazeBytes,
}

pub type LazeWrite = unsafe extern "C" fn(ctx: *mut c_void, ptr: *const u8, len: usize) -> bool;

pub type LazeRead = unsafe extern "C" fn(ctx: *mut c_void, buf: *mut u8, len: usize) -> isize;

pub type LazePut = unsafe extern "C" fn(ctx: *mut c_void, memory: LazeBytes, offset: u32) -> bool;

pub type LazeOnViolation = unsafe extern "C" fn(ctx: *mut c_void, rule: LazeBytes, message: LazeBytes, path: LazeBytes) -> bool;

pub const LAZE_TEXT: u32 = 0;
pub const LAZE_HTML: u32 = 1;

pub type LazeOnDiagnostic = unsafe extern "C" fn(ctx: *mut c_void, warning: bool, d: *const LazeError) -> bool;

/// Calls `f` with an error whose text borrows the arguments.
fn give_diagnostic(
    (f, ctx): (LazeOnDiagnostic, *mut c_void),
    warning: bool,
    (code, package, label, line, col, pointer): (&str, &str, &str, u32, u32, &[u8]),
    message: &str,
) -> Result<(), Refused> {
    let b = LazeBytes::of;
    let (code, package, label, pointer, message) =
        (b(code.as_bytes()), b(package.as_bytes()), b(label.as_bytes()), b(pointer), b(message.as_bytes()));
    let d = LazeError { code, package, label, line, col, offset: 0, pointer, message, text: LazeBytes::EMPTY };
    // SAFETY: the caller gave a callback that takes ctx and an error valid for the call.
    if unsafe { f(ctx, warning, &d) } { Ok(()) } else { Err(Refused) }
}

struct Write(LazeWrite, *mut c_void);

impl Sink for Write {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        // SAFETY: the caller gave a callback that takes ctx and bytes valid for the call.
        if unsafe { (self.0)(self.1, bytes.as_ptr(), bytes.len()) } { Ok(()) } else { Err(Refused) }
    }
}

struct Read(LazeRead, *mut c_void);

impl Source for Read {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
        // SAFETY: the caller gave a callback that takes ctx and writes at most len bytes to buf.
        let n = unsafe { (self.0)(self.1, buf.as_mut_ptr(), buf.len()) };
        match usize::try_from(n) {
            Ok(n) => {
                assert!(n <= buf.len(), "laze_read: {n} bytes read into {}", buf.len());
                Ok(n)
            }
            Err(_) => Err(Refused),
        }
    }
}

/// Writes an error to `*e`, and returns false.
fn fail(e: *mut LazeError, code: &str, at: (&str, &str, u32, u32, u32, &[u8]), message: &str) -> bool {
    let (package, label, line, col, offset, pointer) = at;
    let parts: [&[u8]; 5] = [code.as_bytes(), package.as_bytes(), label.as_bytes(), pointer, cut(message).as_bytes()];
    let text = LazeBytes::give(parts.concat());
    let mut start = 0;
    let mut part = |i: usize| {
        let len = parts[i].len();
        // SAFETY: the parts lie end to end in text.
        let b = LazeBytes { ptr: unsafe { text.ptr.add(start) }, len };
        start += len;
        if len == 0 { LazeBytes::EMPTY } else { b }
    };
    let (code, package, label, pointer, message) = (part(0), part(1), part(2), part(3), part(4));
    // SAFETY: the caller gave e, which points at a laze_error.
    unsafe { e.write(LazeError { code, package, label, line, col, offset, pointer, message, text }) };
    false
}

fn call_failed(e: *mut LazeError, c: CallError) -> bool {
    let message = match &c {
        CallError::Failed(m) => m.as_str(),
        _ => "",
    };
    fail(e, c.code(), ("", "", 0, 0, 0, b""), message)
}

fn template_failed(e: *mut LazeError, x: &Error) -> bool {
    let (label, line, col, message) = placed(&x.at, &x.message);
    fail(e, "template", ("", label, line, col, 0, b""), &message)
}

fn layout_failed(e: *mut LazeError, x: view::Error) -> bool {
    fail(e, x.code.name(), ("", "", 0, 0, x.offset, b""), "")
}

fn codec_failed(e: *mut LazeError, (code, offset, pointer): CodecFailure) -> bool {
    fail(e, code, ("", "", 0, 0, offset, pointer.as_bytes()), "")
}

/// The return value of a func: true, or false with the failure in `*e`.
fn end<T, E>(r: Result<T, Failure<E>>, e: *mut LazeError, ok: impl FnOnce(T), error: impl FnOnce(*mut LazeError, E) -> bool) -> bool {
    match r {
        Ok(x) => {
            ok(x);
            true
        }
        Err(Failure::Error(x)) => error(e, x),
        Err(Failure::Call(c)) => call_failed(e, c),
    }
}

/// # Safety
/// `items` points at `n` items, or `n` is 0.
unsafe fn items<'a, T>(items: *const T, n: usize) -> &'a [T] {
    if n == 0 { &[] } else { unsafe { slice::from_raw_parts(items, n) } }
}

struct Put(LazePut, *mut c_void);

impl Values for Put {
    fn put(&mut self, v: View<'_>) -> Result<(), Refused> {
        // SAFETY: the caller gave a callback that takes ctx and bytes valid for the call.
        if unsafe { (self.0)(self.1, LazeBytes::of(v.mem), v.off) } { Ok(()) } else { Err(Refused) }
    }
}

/// The limits at `l`, or those for untrusted values if it is null.
///
/// # Safety
/// `l` is null or points at limits.
unsafe fn budget(l: *const LazeLimits) -> Budget {
    match unsafe { l.as_ref() } {
        Some(&LazeLimits { steps, bytes, output, depth }) => Budget::Fixed(Limits { steps, bytes, output, depth }),
        None => Budget::Untrusted,
    }
}

/// Writes what a run spent to `to`, unless it is null.
///
/// # Safety
/// `to` is null or points at a `laze_spent`.
unsafe fn spend(to: *mut LazeSpent, Spent { steps, bytes }: Spent) {
    if !to.is_null() {
        unsafe { to.write(LazeSpent { steps, bytes }) };
    }
}

fn load_failed(e: *mut LazeError, message: &str) -> bool {
    fail(e, "load", ("", "", 0, 0, 0, b""), message)
}

/// A handle to `x`, or null if it failed, which already wrote the host's `laze_error`.
fn handle<T>(x: Result<T, bool>) -> *const T {
    x.map_or(ptr::null(), |x| Arc::into_raw(Arc::new(x)))
}

/// Another reference to what the handle `x` holds.
///
/// # Safety
/// `x` is a handle that is not freed.
unsafe fn hold<T>(x: *const T) -> Arc<T> {
    unsafe {
        Arc::increment_strong_count(x);
        Arc::from_raw(x)
    }
}

unsafe fn release<T>(x: *const T) {
    if !x.is_null() {
        drop(unsafe { Arc::from_raw(x) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_free(b: LazeBytes) {
    if !b.ptr.is_null() {
        drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(b.ptr.cast_mut(), b.len)) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_error_free(e: *mut LazeError) {
    let e = unsafe { &mut *e };
    unsafe { laze_free(e.text) };
    e.text = LazeBytes::EMPTY;
}

#[unsafe(no_mangle)]
pub extern "C" fn laze_arena_new(max: u32) -> *mut LazeArena {
    Box::into_raw(Box::new(Arena::with_max(max)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_arena_free(a: *mut LazeArena) {
    if !a.is_null() {
        drop(unsafe { Box::from_raw(a) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_arena_clear(a: *mut LazeArena) {
    unsafe { &mut *a }.clear();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_arena_truncate(a: *mut LazeArena, len: u32) {
    unsafe { &mut *a }.truncate(len);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_arena_bytes(a: *const LazeArena) -> LazeBytes {
    LazeBytes::of(unsafe { &*a }.as_bytes())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_arena_data(a: *mut LazeArena) -> *mut u8 {
    unsafe { &mut *a }.as_bytes_mut().as_mut_ptr()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_arena_alloc(a: *mut LazeArena, size: u32, align: u32, at: *mut u32) -> bool {
    unsafe { &mut *a }.alloc_raw(size, align).map(|off| unsafe { at.write(off) }).is_ok()
}

impl LazeSchemas {
    /// A list that owns its files.
    fn own(files: Vec<(Vec<u8>, Vec<u32>)>) -> LazeSchemas {
        let each = files.iter().enumerate().map(|(k, (file, imports))| {
            // SAFETY: moving a Vec leaves its bytes in place, and the list holds these for as long
            // as it borrows them.
            let (file, imports) = unsafe { (LazeBytes::of(file).get(), slice::from_raw_parts(imports.as_ptr(), imports.len())) };
            crate::schema(k, file, imports).expect("a build gives compiled schemas")
        });
        LazeSchemas { schemas: Schemas::new(&each.collect::<Vec<_>>()), _files: files }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_load(list: *const LazeLinked, n: usize, e: *mut LazeError) -> *const LazeSchemas {
    let each = unsafe { items(list, n) }.iter().enumerate().map(|(k, l)| crate::schema(k, unsafe { l.file.get() }, unsafe { items(l.imports, l.n) }));
    handle(each.collect::<Result<Vec<_>, _>>().map(|l| LazeSchemas { schemas: Schemas::new(&l), _files: Vec::new() }).map_err(|c| call_failed(e, c)))
}

#[unsafe(no_mangle)]
pub extern "C" fn laze_built_in() -> *const LazeSchemas {
    let files = crate::BUILT_IN.iter().map(|p| (p.linked().schema.0.mem.to_vec(), p.linked().imports.to_vec()));
    handle(Ok(LazeSchemas::own(files.collect())))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_schemas_free(s: *const LazeSchemas) {
    unsafe { release(s) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_schemas_len(s: *const LazeSchemas) -> usize {
    unsafe { &*s }.schemas.list().len()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_schemas_at(s: *const LazeSchemas, place: u32) -> LazeLinked {
    let l = &unsafe { &*s }.schemas.list()[place as usize];
    LazeLinked { file: LazeBytes::of(l.schema.0.mem), imports: l.imports.as_ptr(), n: l.imports.len() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_find(s: *const LazeSchemas, place: u32, name: LazeBytes) -> u32 {
    let name = core::str::from_utf8(unsafe { name.get() }).unwrap_or("");
    unsafe { &*s }.schemas.at(place).and_then(|p| p.get(name)).map_or(u32::MAX, |t| t.index())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_find_interface(s: *const LazeSchemas, place: u32, name: LazeBytes) -> u32 {
    let name = core::str::from_utf8(unsafe { name.get() }).unwrap_or("");
    unsafe { &*s }.schemas.at(place).and_then(|p| p.interface(name)).map_or(u32::MAX, |x| x.index())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_build(
    roots: *const LazeBytes,
    n_roots: usize,
    uses: *const LazeBytes,
    n_uses: usize,
    f: LazeOnDiagnostic,
    ctx: *mut c_void,
    e: *mut LazeError,
) -> *const LazeSchemas {
    let mut work = Arena::new();
    let mut docs = |all: &[LazeBytes], what: &str| -> Result<Vec<meta::Schema<'_>>, CallError> {
        let each = all.iter().enumerate().map(|(k, d)| {
            let mem = unsafe { d.get() };
            meta::TYPE_SCHEMA
                .validate(&mut work, View { mem, off: RESERVED })
                .map_err(|x| CallError::Failed(format!("{what} {k} is not a document: {x}").into()))?;
            Ok(meta::Schema(view::View { mem, off: RESERVED }))
        });
        each.collect()
    };
    let docs = docs(unsafe { items(roots, n_roots) }, "root").and_then(|r| Ok((r, docs(unsafe { items(uses, n_uses) }, "use")?)));
    let (roots, uses) = match docs {
        Ok(d) => d,
        Err(c) => return handle(Err(call_failed(e, c))),
    };
    let diagnostics = &mut |x: &laze::schemas::Error| {
        give_diagnostic((f, ctx), false, (x.code.name(), &x.package, "", 0, 0, x.pointer.as_bytes()), cut(&x.message))
    };
    handle(match laze::schemas::build(&roots, &uses, diagnostics) {
        Ok(built) => Ok(LazeSchemas::own(built.into_compiled().into_iter().map(|c| (c.file.into_owned(), c.imports)).collect())),
        Err(laze::schemas::CompileError::Invalid) => Err(fail(e, "invalid", ("", "", 0, 0, 0, b""), "")),
        Err(laze::schemas::CompileError::Refused) => Err(call_failed(e, CallError::Refused)),
    })
}

/// # Safety
/// `s` is a list.
unsafe fn typed<'a>(s: *const LazeSchemas, t: LazeTypeRef, e: *mut LazeError) -> Option<laze::Type<'a>> {
    type_of(&unsafe { &*s }.schemas, t.schema, t.index).map_err(|c| call_failed(e, c)).ok()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_validate(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    memory: LazeBytes,
    offset: u32,
    work: *mut LazeArena,
    size: *mut u32,
    e: *mut LazeError,
) -> bool {
    let Some(ty) = (unsafe { typed(s, t, e) }) else {
        return false;
    };
    end(crate::validate(unsafe { &mut *work }, ty, unsafe { memory.get() }, offset), e, |x| unsafe { size.write(x) }, layout_failed)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_copy(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    memory: LazeBytes,
    offset: u32,
    a: *mut LazeArena,
    at: *mut u32,
    e: *mut LazeError,
) -> bool {
    let Some(ty) = (unsafe { typed(s, t, e) }) else {
        return false;
    };
    match ty.copy(View { mem: unsafe { memory.get() }, off: offset }, unsafe { &mut *a }) {
        Ok(off) => {
            unsafe { at.write(off) };
            true
        }
        Err(_) => call_failed(e, CallError::Arena),
    }
}

/// Decodes a value of `t` in `a` with `run`.
///
/// # Safety
/// The pointers are those of [`laze_decode`].
unsafe fn decode(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    a: *mut LazeArena,
    at: *mut u32,
    e: *mut LazeError,
    run: impl FnOnce(Type<'_>, &mut Arena) -> Result<u32, Failure<CodecFailure>>,
) -> bool {
    let Some(ty) = (unsafe { typed(s, t, e) }) else {
        return false;
    };
    end(run(ty, unsafe { &mut *a }), e, |off| unsafe { at.write(off) }, codec_failed)
}

/// Validates the value of `t` at `v`, then gives it in `format`.
///
/// # Safety
/// The pointers are those of [`laze_encode`].
unsafe fn encode(
    format: Format,
    s: *const LazeSchemas,
    t: LazeTypeRef,
    v: View<'_>,
    work: *mut LazeArena,
    to: *mut LazeBytes,
    e: *mut LazeError,
) -> bool {
    let Some(ty) = (unsafe { typed(s, t, e) }) else {
        return false;
    };
    let mut out = Vec::new();
    let r = format.encode(unsafe { &mut *work }, ty, v, |work| match format {
        Format::Json => json::encode(work, ty, v, &mut out),
        Format::Cbor(options) => options.encode(work, ty, v, &mut out),
    });
    end(r, e, |()| unsafe { to.write(LazeBytes::give(out)) }, codec_failed)
}

/// Validates the value of `t` at `v`, then writes it in `format`.
///
/// # Safety
/// The pointers are those of [`laze_encode_to`].
unsafe fn encode_to(
    format: Format,
    s: *const LazeSchemas,
    t: LazeTypeRef,
    v: View<'_>,
    work: *mut LazeArena,
    mut to: Write,
    e: *mut LazeError,
) -> bool {
    let Some(ty) = (unsafe { typed(s, t, e) }) else {
        return false;
    };
    end(format.encode(unsafe { &mut *work }, ty, v, |work| format.encode_to(work, ty, v, &mut to)), e, |()| {}, codec_failed)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_decode(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    text: LazeBytes,
    a: *mut LazeArena,
    at: *mut u32,
    e: *mut LazeError,
) -> bool {
    unsafe { decode(s, t, a, at, e, |ty, a| decode_json(ty, text.get(), a)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_decode_from(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    read: LazeRead,
    ctx: *mut c_void,
    work: *mut LazeArena,
    a: *mut LazeArena,
    at: *mut u32,
    e: *mut LazeError,
) -> bool {
    unsafe { decode(s, t, a, at, e, |ty, a| json::decode_from(&mut *work, ty, &mut Read(read, ctx), a).map_err(source_failure)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_encode(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    memory: LazeBytes,
    offset: u32,
    work: *mut LazeArena,
    text: *mut LazeBytes,
    e: *mut LazeError,
) -> bool {
    unsafe { encode(Format::Json, s, t, View { mem: memory.get(), off: offset }, work, text, e) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_encode_to(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    memory: LazeBytes,
    offset: u32,
    work: *mut LazeArena,
    write: LazeWrite,
    ctx: *mut c_void,
    e: *mut LazeError,
) -> bool {
    unsafe { encode_to(Format::Json, s, t, View { mem: memory.get(), off: offset }, work, Write(write, ctx), e) }
}

pub const LAZE_CBOR_MAP: u32 = 0;
pub const LAZE_CBOR_ARRAY: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LazeCborEncodeOptions {
    pub form: u32,
}

/// CBOR with the options at `options`, or the default ones if it is null. None if they are not
/// options, with the error in `*e`.
///
/// # Safety
/// `options` is null or points at options.
unsafe fn cbor_format(options: *const LazeCborEncodeOptions, e: *mut LazeError) -> Option<Format> {
    let form = match unsafe { options.as_ref() }.map_or(LAZE_CBOR_MAP, |o| o.form) {
        LAZE_CBOR_MAP => Form::Map,
        LAZE_CBOR_ARRAY => Form::Array,
        f => {
            call_failed(e, CallError::Failed(format!("a form of 0 or 1, not {f}").into()));
            return None;
        }
    };
    Some(Format::Cbor(EncodeOptions::new().form(form)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_cbor_decode(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    data: LazeBytes,
    a: *mut LazeArena,
    at: *mut u32,
    e: *mut LazeError,
) -> bool {
    let data = unsafe { data.get() };
    let run = |ty: Type<'_>, a: &mut Arena| cbor::decode(ty, data, a).map_err(|e| codec_failure(e, cbor::decode_pointer(data, e)));
    unsafe { decode(s, t, a, at, e, run) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_cbor_decode_from(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    read: LazeRead,
    ctx: *mut c_void,
    work: *mut LazeArena,
    a: *mut LazeArena,
    at: *mut u32,
    e: *mut LazeError,
) -> bool {
    unsafe { decode(s, t, a, at, e, |ty, a| cbor::decode_from(&mut *work, ty, &mut Read(read, ctx), a).map_err(source_failure)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_cbor_encode(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    memory: LazeBytes,
    offset: u32,
    options: *const LazeCborEncodeOptions,
    work: *mut LazeArena,
    data: *mut LazeBytes,
    e: *mut LazeError,
) -> bool {
    let Some(format) = (unsafe { cbor_format(options, e) }) else {
        return false;
    };
    unsafe { encode(format, s, t, View { mem: memory.get(), off: offset }, work, data, e) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_cbor_encode_to(
    s: *const LazeSchemas,
    t: LazeTypeRef,
    memory: LazeBytes,
    offset: u32,
    options: *const LazeCborEncodeOptions,
    work: *mut LazeArena,
    write: LazeWrite,
    ctx: *mut c_void,
    e: *mut LazeError,
) -> bool {
    let Some(format) = (unsafe { cbor_format(options, e) }) else {
        return false;
    };
    unsafe { encode_to(format, s, t, View { mem: memory.get(), off: offset }, work, Write(write, ctx), e) }
}

pub struct LazeRules {
    rules: Rules<'static>,
    _schemas: Arc<LazeSchemas>,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_rules_new(s: *const LazeSchemas, t: LazeTypeRef, e: *mut LazeError) -> *const LazeRules {
    let Some(ty) = (unsafe { typed(s, t, e) }) else {
        return ptr::null();
    };
    handle(Rules::new(ty).map(|rules| LazeRules { rules, _schemas: unsafe { hold(s) } }).map_err(|x| load_failed(e, &x.0)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_rules_free(r: *const LazeRules) {
    unsafe { release(r) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_check(
    r: *const LazeRules,
    work: *mut LazeArena,
    memory: LazeBytes,
    offset: u32,
    limits: *const LazeLimits,
    f: LazeOnViolation,
    ctx: *mut c_void,
    spent: *mut LazeSpent,
    e: *mut LazeError,
) -> bool {
    let v = View { mem: unsafe { memory.get() }, off: offset };
    let b = |s: &str| LazeBytes::of(s.as_bytes());
    let mut violations = crate::violations(|rule, message, path| {
        // SAFETY: the caller gave a callback that takes ctx and text valid for the call.
        if unsafe { f(ctx, b(rule), b(message), b(path)) } { Ok(()) } else { Err(Refused) }
    });
    let done = unsafe { &*r }.rules.check(unsafe { &mut *work }, v, &mut violations, unsafe { budget(limits) });
    let (cost, ok) = match done {
        Ok(cost) => (cost, true),
        Err(CheckError::Limit { limit, path, spent }) => (spent, fail(e, limit.name(), ("", "", 0, 0, 0, path.as_bytes()), "")),
        Err(CheckError::Invalid(x)) => (Spent::default(), layout_failed(e, x)),
        Err(CheckError::Arena) => (Spent::default(), call_failed(e, CallError::Arena)),
        Err(CheckError::Refused) => (Spent::default(), call_failed(e, CallError::Refused)),
    };
    unsafe { spend(spent, cost) };
    ok
}
