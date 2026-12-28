//! The interfaces of `laze:lib` (`lib.json`), which [`Lib`] implements.
//!
//! - `liblaze.wasm` is a wasm guest of the world `runtime` (`spec/abi.md` liblaze).
//! - `liblazec.wasm`, built with the feature `compiler`, is a guest of the world `compiler`.
//! - `liblaze.a` has the same funcs in C, and also renders template sets (`c` and `laze.h`).
//!
//! A func that names a type takes a list of schemas, each a `.laze` file and the places in the list
//! of the schemas it imports. A call checks the header of each file and trusts the rest.
// The wasm build has no C API. Its only unsafe code is the `export_name` attributes that the
// generated macro writes.
#![cfg_attr(not(target_arch = "wasm32"), deny(unsafe_code))]
#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

use alloc::{format, string::String, string::ToString, vec::Vec};
use core::alloc::AllocError;
use core::fmt::{Display, Write};
use laze::cbor::{self, EncodeOptions, Form};
use laze::link::{CallError, Refused, Sink, Source, Values};
use laze::templates::{At, CompileError, Diagnostic, Error, Mode, Severity};
use laze::values::{CheckError, Rules, Violation};
use laze::view::{self, Arena, List, View};
use laze::formats::{bundle, meta, program};
use laze::{Budget, COMPILED_HEADER, Linked, Package, RESERVED, Schemas, Type, json, schemas};
use laze_cli::{Generated, Generator};

/// Views of `lib.json`, the package `laze:lib`.
#[macro_use]
pub mod api {
    include!(concat!(env!("OUT_DIR"), "/lib.rs"));
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(unsafe_code)]
pub mod c;
#[cfg(target_arch = "wasm32")]
mod wasm;
#[cfg(target_arch = "wasm32")]
pub use api::{INTERFACE_CBOR, INTERFACE_JSON, INTERFACE_SCHEMAS, INTERFACE_TEMPLATES, INTERFACE_VALUES};
#[cfg(target_arch = "wasm32")]
pub use api::{implement_cbor, implement_json, implement_schemas, implement_templates, implement_values};

/// The most bytes of an error's message, which can quote a longer argument.
pub const MAX_MESSAGE: usize = 1 << 16;

/// The most bytes of a value, text, pointer or violation in a result or a sink. Its record takes at
/// most 64 more, which keeps what a guest passes under 2^28 bytes (`spec/abi.md` Host checks).
const MAX_GIVEN: u32 = (1 << 28) - 64;

/// The bytes of its input that `decodeFrom` may hold at once, even if the caller's arena has a
/// lower max.
const MIN_WINDOW: u32 = 1 << 16;

fn cut(message: &str) -> &str {
    &message[..message.floor_char_boundary(MAX_MESSAGE)]
}

/// The implementation of each interface of `laze:lib`.
pub struct Lib;

/// The built-in packages, which a build adds to its list when a package uses them.
pub const BUILT_IN: [Package<'static>; 5] = [meta::PACKAGE, laze::formats::layout::PACKAGE, program::PACKAGE, bundle::PACKAGE, laze::html::PACKAGE];

/// How a func of `laze:lib` fails: with an error that its result type declares, or as a call.
enum Failure<E> {
    Error(E),
    Call(CallError),
}

impl<E> From<CallError> for Failure<E> {
    fn from(e: CallError) -> Self {
        Failure::Call(e)
    }
}

/// The schema at place `k` of a list. Fails if the header of `file` is not that of a compiled
/// schema of this laze.
fn schema<'a>(k: usize, file: &'a [u8], imports: &'a [u32]) -> Result<Linked<'a>, CallError> {
    if !file.starts_with(&COMPILED_HEADER) {
        return Err(CallError::Failed(
            format!("schema {k} is not a compiled schema's .laze file of this laze: run laze gen on its schema again, with the laze this library was built from").into(),
        ));
    }
    let hash = bundle::Compiled(View { mem: file, off: RESERVED }).hash().as_str();
    Ok(Linked::embed(file, hash, imports))
}

/// The imports of every schema of `list`, end to end, for [`linked`] to borrow.
fn places(list: List<'_, api::Linked<'_>>) -> Vec<u32> {
    list.iter().flat_map(|l| l.imports().iter()).collect()
}

fn linked<'a>(list: List<'a, api::Linked<'a>>, places: &'a [u32]) -> Result<Schemas<'a>, CallError> {
    let mut at = 0;
    let mut out = Vec::with_capacity(list.len() as usize);
    for (k, l) in list.iter().enumerate() {
        let n = l.imports().len() as usize;
        out.push(schema(k, l.file().bytes(), &places[at..at + n])?);
        at += n;
    }
    Ok(Schemas::new(&out))
}

/// The type at node `i` of the schema at place `k`.
fn type_of<'a>(schemas: &'a Schemas<'a>, k: u32, i: u32) -> Result<Type<'a>, CallError> {
    let fail = || CallError::Failed(format!("schema {k} of {} has no type {i}", schemas.list().len()).into());
    let p = schemas.at(k).ok_or_else(fail)?;
    if i >= p.linked().layout.types().len() || !p.at(i).node().kind().is_type() {
        return Err(fail());
    }
    Ok(p.at(i))
}

fn package_at<'a>(schemas: &'a Schemas<'a>, k: u32) -> Result<Package<'a>, CallError> {
    schemas.at(k).ok_or_else(|| CallError::Failed(format!("schema {k} of {}", schemas.list().len()).into()))
}

/// A sink that records whether it refused a write, to tell that failure from any other.
struct Watched<'a> {
    to: &'a mut dyn Sink,
    refused: bool,
}

impl Sink for Watched<'_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        let r = self.to.write(bytes);
        self.refused |= r.is_err();
        r
    }
}

/// Runs the generator of the `.laze` file `generator` for `target`, and writes the code to `code`.
fn generate(
    generator: &[u8],
    schemas: &Schemas<'_>,
    target: u32,
    links: &[(String, String)],
    params: &[(String, String)],
    code: &mut dyn Sink,
) -> Result<Generated, Failure<Error>> {
    let target = package_at(schemas, target)?;
    let all: Vec<Package<'_>> = (0..schemas.list().len() as u32).filter_map(|k| schemas.at(k)).collect();
    let g = Generator::new(generator, &all).map_err(|e| CallError::Failed(format!("the generator does not load: {}", e.message).into()))?;
    let mut code = Watched { to: code, refused: false };
    match g.run(target, links, params, &mut code) {
        Ok(g) => Ok(g),
        Err(_) if code.refused => Err(Failure::Call(CallError::Refused)),
        Err(e) => Err(Failure::Error(e)),
    }
}

/// Validates the value of `ty` at `off` of `mem`, and returns the bytes of its regions.
fn validate(work: &mut Arena, ty: Type<'_>, mem: &[u8], off: u32) -> Result<u32, Failure<view::Error>> {
    match ty.validate(work, View { mem, off }) {
        Ok(n) => Ok(n as u32),
        Err(view::ValidateError::Invalid(e)) => Err(Failure::Error(e)),
        Err(view::ValidateError::Arena) => Err(Failure::Call(CallError::Arena)),
    }
}

/// A sink of violations that passes the rule, message and path of each to `put`.
fn violations<'s>(mut put: impl FnMut(&str, &str, &str) -> Result<(), Refused>) -> impl FnMut(Violation<'_, 's>) -> Result<(), Refused> {
    let mut path = String::new();
    move |v| {
        path.clear();
        write!(path, "{}", v.path()).expect("a String takes any text");
        put(v.rule(), if v.eval_error { "eval_error" } else { v.message() }, &path)
    }
}

/// Validates the value of `ty` at `off` of `mem`, then passes the rule, message and path of each
/// violation to `put`, in order, until `put` refuses one.
fn check(ty: Type<'_>, mem: &[u8], off: u32, put: impl FnMut(&str, &str, &str) -> Result<(), Refused>) -> Result<(), Failure<view::Error>> {
    let rules = Rules::new(ty).map_err(|e| CallError::Failed(e.0))?;
    match rules.check(&mut Arena::new(), View { mem, off }, &mut violations(put), Budget::Untrusted) {
        Ok(_) => Ok(()),
        Err(CheckError::Refused) => Err(Failure::Call(CallError::Refused)),
        Err(CheckError::Invalid(e)) => Err(Failure::Error(e)),
        Err(CheckError::Limit { limit, .. }) => Err(Failure::Call(CallError::Limit(limit))),
        Err(CheckError::Arena) => Err(Failure::Call(CallError::Arena)),
    }
}

/// The code, offset and pointer of an error of a codec. The pointer is empty for a decode from a
/// source, and for an invalid value, whose code is that of a layout error.
type CodecFailure = (&'static str, u32, String);

/// The error of a value over [`MAX_GIVEN`].
fn too_large() -> CodecFailure {
    (json::Code::TooLarge.name(), 0, String::new())
}

/// The error `e` with the pointer `p`, or [`too_large`] if `p` is over [`MAX_GIVEN`].
fn codec_failure(e: json::Error, p: impl Display) -> Failure<CodecFailure> {
    let p = p.to_string();
    Failure::Error(if p.len() > MAX_GIVEN as usize { too_large() } else { (e.code.name(), e.offset, p) })
}

fn source_failure(e: json::Error) -> Failure<CodecFailure> {
    match e.code {
        json::Code::Refused => CallError::Refused.into(),
        code => Failure::Error((code.name(), e.offset, String::new())),
    }
}

fn decode_json(ty: Type<'_>, text: &[u8], a: &mut Arena) -> Result<u32, Failure<CodecFailure>> {
    json::decode(ty, text, a).map_err(|e| codec_failure(e, json::decode_pointer(text, e)))
}

/// What an encode writes.
#[derive(Clone, Copy)]
enum Format {
    Json,
    Cbor(EncodeOptions),
}

impl Format {
    fn encode_to(self, work: &mut Arena, ty: Type<'_>, v: View<'_>, to: &mut dyn Sink) -> Result<(), json::Error> {
        match self {
            Format::Json => json::encode_to(work, ty, v, to),
            Format::Cbor(options) => options.encode_to(work, ty, v, to),
        }
    }

    fn encode_pointer(self, work: &Arena, ty: Type<'_>, v: View<'_>, e: json::Error) -> Result<String, AllocError> {
        match self {
            Format::Json => json::encode_pointer(work, ty, v, e).map(|p| p.to_string()),
            Format::Cbor(options) => options.encode_pointer(work, ty, v, e).map(|p| p.to_string()),
        }
    }

    /// Validates the value of `ty` at `v`, then encodes it with `run`.
    fn encode(
        self,
        work: &mut Arena,
        ty: Type<'_>,
        v: View<'_>,
        run: impl FnOnce(&mut Arena) -> Result<(), json::Error>,
    ) -> Result<(), Failure<CodecFailure>> {
        match ty.validate(work, v) {
            Ok(_) => {}
            Err(view::ValidateError::Invalid(e)) => {
                return Err(Failure::Error((e.code.name(), e.offset, String::new())));
            }
            Err(view::ValidateError::Arena) => return Err(CallError::Arena.into()),
        }
        match run(work) {
            Ok(()) => Ok(()),
            Err(e) if e.code == json::Code::Refused => Err(CallError::Refused.into()),
            Err(e) => Err(codec_failure(e, self.encode_pointer(work, ty, v, e).map_err(|_| CallError::Arena)?)),
        }
    }
}

/// The label, line, column and message of a template error or diagnostic at `at`. The record has no
/// field for a place in a package, so that goes before the message.
fn placed<'a>(at: &'a At, message: &str) -> (&'a str, u32, u32, String) {
    let message = cut(message);
    match at {
        At::None => ("", 0, 0, message.into()),
        At::Package(p) => ("", 0, 0, cut(&format!("{p}: {message}")).into()),
        At::Source(label) => (label, 0, 0, message.into()),
        At::Place { label, line, col } => (label, *line, *col, message.into()),
    }
}

/// The fields of a template error, with its strings allocated in `a`.
fn template_error(a: &mut Arena, e: &Error) -> Result<(view::StrRef, u32, u32, view::StrRef), view::Error> {
    let (label, line, col, message) = placed(&e.at, &e.message);
    Ok((a.alloc_str(label)?, line, col, a.alloc_str(&message)?))
}

fn set_template_error(mut x: api::TemplateErrorMut<'_>, (label, line, col, message): (view::StrRef, u32, u32, view::StrRef)) {
    x.set_label(label);
    x.set_line(line);
    x.set_col(col);
    x.set_message(message);
}

/// Builds `d` in `one` and writes it to `sink`.
fn put_diagnostic(sink: &mut dyn Values, one: &mut Arena, d: &Diagnostic) -> Result<(), Refused> {
    let (label, line, col, message) = placed(&d.at, &d.message);
    one.clear();
    let v = one.alloc::<api::Diagnostic>().expect("a diagnostic fits");
    let label = one.alloc_str(label).expect("a diagnostic fits");
    let message = one.alloc_str(&message).expect("a diagnostic fits");
    let mut x = one.at(v);
    x.set_severity(match d.severity {
        Severity::Error => api::Severity::Error,
        Severity::Warning => api::Severity::Warning,
    });
    x.set_label(label);
    x.set_line(line);
    x.set_col(col);
    x.set_message(message);
    sink.put(View { mem: one.as_bytes(), off: v.off() })
}

/// Builds `e` in `one` and writes it to `sink`.
fn put_resolve_error(sink: &mut dyn Values, one: &mut Arena, e: &schemas::Error) -> Result<(), Refused> {
    one.clear();
    let v = one.alloc::<api::ResolveError>().expect("an error fits");
    let strs = [cut(&e.package), e.code.name(), cut(&e.pointer), cut(&e.message)].map(|s| one.alloc_str(s).expect("an error fits"));
    let mut x = one.at(v);
    x.set_package(strs[0]);
    x.set_code(strs[1]);
    x.set_pointer(strs[2]);
    x.set_message(strs[3]);
    sink.put(View { mem: one.as_bytes(), off: v.off() })
}

fn set_layout_error(mut x: api::LayoutErrorMut<'_>, (code, offset): (view::StrRef, u32)) {
    x.set_code(code);
    x.set_offset(offset);
}

/// The fields of an error of a codec, with its strings allocated in `a`.
fn codec_error(a: &mut Arena, (code, offset, pointer): CodecFailure) -> Result<(view::StrRef, u32, view::StrRef), view::Error> {
    Ok((a.alloc_str(code)?, offset, a.alloc_str(&pointer)?))
}

fn set_codec_error(mut x: api::CodecErrorMut<'_>, (code, offset, pointer): (view::StrRef, u32, view::StrRef)) {
    x.set_code(code);
    x.set_offset(offset);
    x.set_pointer(pointer);
}

fn sources<'a>(list: List<'a, api::SourceFile<'a>>) -> Vec<(&'a str, &'a str)> {
    list.iter().map(|s| (s.label().as_str(), s.text().as_str())).collect()
}

impl api::Schemas for Lib {
    fn build(
        &self,
        roots: List<'_, meta::Schema<'_>>,
        uses: List<'_, meta::Schema<'_>>,
        diagnostics: &mut dyn Values,
        out: &mut Arena,
        result: view::Ref<api::SchemasBuildResult<'static>>,
    ) -> Result<(), CallError> {
        let roots: Vec<_> = roots.iter().collect();
        let uses: Vec<_> = uses.iter().collect();
        let mut one = Arena::new();
        match schemas::build(&roots, &uses, &mut |e| put_resolve_error(diagnostics, &mut one, e)) {
            Ok(built) => {
                let list = out.alloc_list::<api::Linked>(built.compiled().len() as u32)?;
                for (i, c) in (0..).zip(built.compiled()) {
                    let (file, imports) = (out.alloc_slice(&c.file)?, out.alloc_slice(&c.imports)?);
                    let mut l = out.at(list.at(i));
                    l.set_file(file);
                    l.set_imports(imports);
                }
                out.at(result).set_ok(list);
            }
            Err(schemas::CompileError::Invalid) => out.at(result).set_error(),
            Err(schemas::CompileError::Refused) => return Err(CallError::Refused),
        }
        Ok(())
    }
}

impl api::Templates for Lib {
    fn compile(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        package: u32,
        mode: api::Mode,
        sources: List<'_, api::SourceFile<'_>>,
        diagnostics: &mut dyn Values,
        out: &mut Arena,
        result: view::Ref<api::TemplatesCompileResult<'static>>,
    ) -> Result<(), CallError> {
        let places = places(schemas);
        let list = linked(schemas, &places)?;
        let mode = match mode {
            api::Mode::Text => Mode::Text,
            api::Mode::Html => Mode::Html,
        };
        let mut one = Arena::new();
        let put = &mut |d: &Diagnostic| put_diagnostic(diagnostics, &mut one, d);
        match laze::templates::compile(mode, package_at(&list, package)?, &self::sources(sources), put) {
            Ok(file) => {
                let mut r = out.at(result);
                let ok = r.set_ok();
                <program::Program<'static> as view::Family>::copy(program::Program(View { mem: &file, off: RESERVED }), ok.0)?;
            }
            Err(CompileError::Invalid) => out.at(result).set_error(),
            Err(CompileError::Refused) => return Err(CallError::Refused),
        }
        Ok(())
    }

    fn generate(
        &self,
        generator: program::Program<'_>,
        schemas: List<'_, api::Linked<'_>>,
        target: u32,
        links: List<'_, api::Link<'_>>,
        params: List<'_, api::Param<'_>>,
        code: &mut dyn Sink,
        out: &mut Arena,
        result: view::Ref<api::TemplatesGenerateResult<'static>>,
    ) -> Result<(), CallError> {
        let places = places(schemas);
        let list = linked(schemas, &places)?;
        let pairs = |a: &str, b: &str| (a.to_string(), b.to_string());
        let links: Vec<_> = links.iter().map(|l| pairs(l.package().as_str(), l.location().as_str())).collect();
        let params: Vec<_> = params.iter().map(|p| pairs(p.name().as_str(), p.value().as_str())).collect();
        let mut file = Arena::from(&laze::PROGRAM_HEADER[..]);
        file.copy(generator)?;
        match generate(file.as_bytes(), &list, target, &links, &params, code) {
            Ok(g) => {
                let path = out.alloc_str(&g.path)?;
                let embed = g.embed.as_deref().map(|e| out.alloc_str(e)).transpose()?;
                let mut r = out.at(result);
                let mut x = r.set_ok();
                x.set_path(path);
                if let Some(embed) = embed {
                    x.embed().insert().set(embed);
                }
            }
            Err(Failure::Error(e)) => {
                let e = template_error(out, &e)?;
                set_template_error(out.at(result).set_error(), e);
            }
            Err(Failure::Call(e)) => return Err(e),
        }
        Ok(())
    }
}

impl api::Values for Lib {
    fn validate(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        type_: api::TypeRef<'_>,
        memory: &[u8],
        offset: u32,
        out: &mut Arena,
        result: view::Ref<api::ValuesValidateResult<'static>>,
    ) -> Result<(), CallError> {
        let places = places(schemas);
        let list = linked(schemas, &places)?;
        let ty = type_of(&list, type_.schema(), type_.index())?;
        let r = validate(&mut Arena::new(), ty, memory, offset);
        match r {
            Ok(n) => out.at(result).set_ok(n),
            Err(Failure::Error(e)) => {
                let code = out.alloc_str(e.code.name())?;
                set_layout_error(out.at(result).set_error(), (code, e.offset));
            }
            Err(Failure::Call(e)) => return Err(e),
        }
        Ok(())
    }

    fn check(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        type_: api::TypeRef<'_>,
        memory: &[u8],
        offset: u32,
        violations: &mut dyn Values,
        out: &mut Arena,
        result: view::Ref<api::ValuesCheckResult<'static>>,
    ) -> Result<(), CallError> {
        let places = places(schemas);
        let list = linked(schemas, &places)?;
        let ty = type_of(&list, type_.schema(), type_.index())?;
        let mut one = Arena::new();
        let mut large = false;
        let r = check(ty, memory, offset, |rule, message, path| {
            large = rule.len() + message.len() + path.len() > MAX_GIVEN as usize;
            if large {
                return Err(Refused);
            }
            one.clear();
            let v = one.alloc::<api::Violation>().expect("a violation fits");
            let strs = [rule, message, path].map(|s| one.alloc_str(s).expect("a violation fits"));
            let mut x = one.at(v);
            x.set_rule(strs[0]);
            x.set_message(strs[1]);
            x.set_path(strs[2]);
            violations.put(View { mem: one.as_bytes(), off: v.off() })
        });
        match r {
            Ok(()) => out.at(result).set_ok(),
            Err(_) if large => {
                let code = out.alloc_str(view::Code::TooLarge.name())?;
                set_layout_error(out.at(result).set_error(), (code, 0));
            }
            Err(Failure::Error(e)) => {
                let code = out.alloc_str(e.code.name())?;
                set_layout_error(out.at(result).set_error(), (code, e.offset));
            }
            Err(Failure::Call(e)) => return Err(e),
        }
        Ok(())
    }
}

/// The caller's arena, to which a decode adds a value: its length and its max.
#[derive(Clone, Copy)]
struct Dest {
    base: u32,
    max: u32,
}

/// Decodes a value of a type into an arena, and returns its offset.
type Decode<'r> = dyn FnMut(Type<'_>, &mut Arena) -> Result<u32, Failure<CodecFailure>> + 'r;

/// Decodes a value at the end of `out` with `run`, for the caller to append to its arena `to`.
/// Returns the value's offset in `to` and the bytes to append.
///
/// The value is built at an offset that equals `to.base` mod 8, and then its pointers are made to
/// count from the start of `to`. The decode fails `too_large` past [`MAX_GIVEN`] bytes, staged ones
/// included, or past the max of `to`.
fn decode_tail(
    ty: Type<'_>,
    to: Dest,
    out: &mut Arena,
    run: &mut Decode<'_>,
) -> Result<(u32, view::ListRef<u8>), Failure<CodecFailure>> {
    if to.base < RESERVED {
        return Err(CallError::Failed(format!("an arena of {} bytes, shorter than its reserved bytes", to.base).into()).into());
    }
    out.alloc_raw(to.base.wrapping_sub(out.len()) % 8, 1).map_err(|_| CallError::Arena)?;
    let (at, max) = (out.len(), out.max());
    out.set_max(max.min(at + to.max.saturating_sub(to.base).min(MAX_GIVEN)));
    let r = run(ty, out);
    out.set_max(max);
    let (off, delta) = (r?, to.base.wrapping_sub(at));
    ty.relocate(out.as_bytes_mut(), off, delta);
    Ok((off.wrapping_add(delta), out.list_at(at, out.len() - at)))
}

/// Runs `decode` or `decodeFrom` of a codec, which decodes with `run`.
fn decode(
    schemas: List<'_, api::Linked<'_>>,
    type_: api::TypeRef<'_>,
    to: Dest,
    out: &mut Arena,
    result: view::Ref<api::DecodeResult<'static>>,
    run: &mut Decode<'_>,
) -> Result<(), CallError> {
    let places = places(schemas);
    let list = linked(schemas, &places)?;
    let ty = type_of(&list, type_.schema(), type_.index())?;
    match decode_tail(ty, to, out, run) {
        Ok((off, tail)) => {
            let mut r = out.at(result);
            let mut x = r.set_ok();
            x.set_off(off);
            x.set_tail(tail);
        }
        Err(Failure::Error(e)) => {
            let e = codec_error(out, e)?;
            set_codec_error(out.at(result).set_error(), e);
        }
        Err(Failure::Call(e)) => return Err(e),
    }
    Ok(())
}

/// Validates the value of `type_` at `v`, then encodes it to `to`.
fn encode(
    format: Format,
    schemas: List<'_, api::Linked<'_>>,
    type_: api::TypeRef<'_>,
    v: View<'_>,
    to: &mut dyn Sink,
) -> Result<(), Failure<CodecFailure>> {
    let places = places(schemas);
    let list = linked(schemas, &places)?;
    let ty = type_of(&list, type_.schema(), type_.index())?;
    format.encode(&mut Arena::new(), ty, v, |work| format.encode_to(work, ty, v, to))
}

/// Runs `encode` of a codec.
fn encode_to_result(
    format: Format,
    schemas: List<'_, api::Linked<'_>>,
    type_: api::TypeRef<'_>,
    v: View<'_>,
    out: &mut Arena,
    result: view::Ref<api::EncodeResult<'static>>,
) -> Result<(), CallError> {
    let mut bytes = Vec::new();
    let mut put = |b: &[u8]| {
        if bytes.len() + b.len() > MAX_GIVEN as usize {
            return Err(Refused);
        }
        bytes.extend_from_slice(b);
        Ok(())
    };
    let e = match encode(format, schemas, type_, v, &mut put) {
        Ok(()) => {
            let bytes = out.alloc_slice(&bytes)?;
            out.at(result).set_ok(bytes);
            return Ok(());
        }
        Err(Failure::Call(CallError::Refused)) => too_large(),
        Err(Failure::Error(e)) => e,
        Err(Failure::Call(e)) => return Err(e),
    };
    let e = codec_error(out, e)?;
    set_codec_error(out.at(result).set_error(), e);
    Ok(())
}

/// Runs `encodeTo` of a codec.
fn encode_to_sink(
    format: Format,
    schemas: List<'_, api::Linked<'_>>,
    type_: api::TypeRef<'_>,
    v: View<'_>,
    to: &mut dyn Sink,
    out: &mut Arena,
    result: view::Ref<api::EncodeToResult<'static>>,
) -> Result<(), CallError> {
    match encode(format, schemas, type_, v, to) {
        Ok(()) => out.at(result).set_ok(),
        Err(Failure::Error(e)) => {
            let e = codec_error(out, e)?;
            set_codec_error(out.at(result).set_error(), e);
        }
        Err(Failure::Call(e)) => return Err(e),
    }
    Ok(())
}

impl api::Json for Lib {
    fn decode(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        type_: api::TypeRef<'_>,
        text: &[u8],
        base: u32,
        max: u32,
        out: &mut Arena,
        result: view::Ref<api::DecodeResult<'static>>,
    ) -> Result<(), CallError> {
        decode(schemas, type_, Dest { base, max }, out, result, &mut |ty, a| decode_json(ty, text, a))
    }

    fn decode_from(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        type_: api::TypeRef<'_>,
        text: &mut dyn Source,
        base: u32,
        max: u32,
        out: &mut Arena,
        result: view::Ref<api::DecodeResult<'static>>,
    ) -> Result<(), CallError> {
        let mut window = Arena::with_max(max.max(MIN_WINDOW));
        let run = &mut |ty: Type<'_>, a: &mut Arena| json::decode_from(&mut window, ty, text, a).map_err(source_failure);
        decode(schemas, type_, Dest { base, max }, out, result, run)
    }

    fn encode(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        type_: api::TypeRef<'_>,
        memory: &[u8],
        offset: u32,
        out: &mut Arena,
        result: view::Ref<api::EncodeResult<'static>>,
    ) -> Result<(), CallError> {
        encode_to_result(Format::Json, schemas, type_, View { mem: memory, off: offset }, out, result)
    }

    fn encode_to(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        type_: api::TypeRef<'_>,
        memory: &[u8],
        offset: u32,
        text: &mut dyn Sink,
        out: &mut Arena,
        result: view::Ref<api::EncodeToResult<'static>>,
    ) -> Result<(), CallError> {
        encode_to_sink(Format::Json, schemas, type_, View { mem: memory, off: offset }, text, out, result)
    }
}

impl From<api::CborEncodeOptions<'_>> for Format {
    fn from(options: api::CborEncodeOptions<'_>) -> Format {
        Format::Cbor(EncodeOptions::new().form(match options.form() {
            api::Form::Map => Form::Map,
            api::Form::Array => Form::Array,
        }))
    }
}

impl api::Cbor for Lib {
    fn decode(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        type_: api::TypeRef<'_>,
        data: &[u8],
        base: u32,
        max: u32,
        out: &mut Arena,
        result: view::Ref<api::DecodeResult<'static>>,
    ) -> Result<(), CallError> {
        // It reads `data` as a source, so that the module holds one CBOR decoder and not two.
        let mut window = Arena::new();
        let run = &mut |ty: Type<'_>, a: &mut Arena| {
            cbor::decode_from(&mut window, ty, &mut &*data, a).map_err(|e| codec_failure(e, cbor::decode_pointer(data, e)))
        };
        decode(schemas, type_, Dest { base, max }, out, result, run)
    }

    fn decode_from(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        type_: api::TypeRef<'_>,
        data: &mut dyn Source,
        base: u32,
        max: u32,
        out: &mut Arena,
        result: view::Ref<api::DecodeResult<'static>>,
    ) -> Result<(), CallError> {
        let mut window = Arena::with_max(max.max(MIN_WINDOW));
        let run = &mut |ty: Type<'_>, a: &mut Arena| cbor::decode_from(&mut window, ty, data, a).map_err(source_failure);
        decode(schemas, type_, Dest { base, max }, out, result, run)
    }

    fn encode(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        type_: api::TypeRef<'_>,
        memory: &[u8],
        offset: u32,
        options: api::CborEncodeOptions<'_>,
        out: &mut Arena,
        result: view::Ref<api::EncodeResult<'static>>,
    ) -> Result<(), CallError> {
        encode_to_result(options.into(), schemas, type_, View { mem: memory, off: offset }, out, result)
    }

    fn encode_to(
        &self,
        schemas: List<'_, api::Linked<'_>>,
        type_: api::TypeRef<'_>,
        memory: &[u8],
        offset: u32,
        options: api::CborEncodeOptions<'_>,
        data: &mut dyn Sink,
        out: &mut Arena,
        result: view::Ref<api::EncodeToResult<'static>>,
    ) -> Result<(), CallError> {
        encode_to_sink(options.into(), schemas, type_, View { mem: memory, off: offset }, data, out, result)
    }
}
