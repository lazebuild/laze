use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::tree::{self, Value};
use crate::wasmhost::Instance;
use laze::link::{Arg, Refused, Sink, Source, Values};
use laze::view::{List, View};
use laze::wasm::guest;
use laze::wasm::info::FuncInfo;
use laze::{Interface, Linked, Package, Type};

#[test]
fn guest() {
    let want = [
        (
            "publishers/lazebuild/books/good-omens",
            r#"{"ok":{"path":"publishers/lazebuild/books/good-omens","isbn":["978-0060853983"],"price":1099,"published":true,"edition":1,"author":[{"givenName":"Terry","familyName":"Pratchett"},{"givenName":"Neil","familyName":"Gaiman"}]}}"#,
        ),
        ("publishers/lazebuild/books/missing", r#"{"error":{"code":"notFound","message":"publishers/lazebuild/books/missing not found"}}"#),
        (
            "publishers/restricted/books/secret",
            r#"{"error":{"code":"permissionDenied","message":"no access to publishers/restricted/books/secret"}}"#,
        ),
    ];
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let build = ["build", "--release", "-p", "bookstore-rust-guest", "--target", "wasm32-wasip1", "--target-dir", "target/guest"];
    assert!(std::process::Command::new(env!("CARGO")).args(build).current_dir(dir).status().unwrap().success());
    let path = format!("{dir}/target/guest/wasm32-wasip1/release/bookstore_rust.wasm");
    let guest = instantiate(&wasmtime::Engine::default(), &path, shelf()).unwrap();
    let export = guest.export(INTERFACE_BOOKSTORE).unwrap();
    let client = BookstoreClient::new(&export).unwrap();
    let mut out = Arena::new();
    for garbage in [0, 13] {
        for (path, w) in want {
            let mut a = Arena::new();
            a.alloc_raw(garbage, 1).unwrap();
            let req: GetBookRequestRef = a.alloc().unwrap();
            let (old, new) = (a.alloc_str("a path that the request no longer has").unwrap(), a.alloc_str(path).unwrap());
            a.at(req).set_path(old);
            a.at(req).set_path(new);
            let mut call = Call::new(&mut out);
            let res = client.get_book(a.get(req), &mut call).unwrap();
            let mut text = Vec::new();
            json::encode(&mut Arena::new(), TYPE_GET_BOOK_RESULT, View { mem: res.0.mem, off: res.0.off }, &mut text).unwrap();
            assert_eq!(String::from_utf8(text).unwrap(), w, "{path}, after {garbage} bytes");
        }
    }
}

/// Runs exports of `laze::wasm::guest` without wasm. Their results are scalars, since the address of
/// a result in memory has 32 bits.
#[test]
fn a_guest_goes_on_after_a_refusal() {
    use std::fs::File;
    use std::os::fd::AsRawFd;
    /// Uses its sink or its source, and then gives the result whether that failed or not.
    struct GoesOn(Interface<'static>, Result<u64, CallError>);
    impl Implementation for GoesOn {
        fn interface(&self) -> Interface<'_> {
            self.0
        }
        fn call(&self, _: u32, args: &mut [Arg<'_>], _: &mut Call<'_>) -> Result<u64, CallError> {
            let _ = match &mut args[0] {
                Arg::Source(from) => from.read(&mut [0]).map(drop),
                to => to.sink()?.write(b"x"),
            };
            self.1.clone()
        }
    }
    let l = link(concat!(
        r#"{"$schema":"laze:schema","$package":"example:files","files":{"$type":"interface","#,
        r#""write":{"$type":"func","params":{"to":{"$type":"sink","of":"u8"}},"result":"u32"},"#,
        r#""read":{"$type":"func","params":{"from":{"$type":"source","of":"u8"}},"result":"u32"}}}"#
    ));
    let x = l.interface("files").unwrap();
    // A file that is open only for reads refuses a write, and one open only for writes a read.
    let reads = File::open("/dev/null").unwrap();
    let writes = File::options().write(true).open("/dev/null").unwrap();
    for (member, takes, refuses) in [("write", &writes, &reads), ("read", &reads, &writes)] {
        let export = |file: &File, result| guest::export(&GoesOn(x, result), x.member(member).unwrap(), &[file.as_raw_fd() as u64]);
        for result in [Ok(7), Err(CallError::Refused), Err(CallError::Failed("gave up".into()))] {
            assert_eq!(export(refuses, result), 0, "{member}");
            assert_eq!(export(takes, Ok(7)), 7, "{member}");
        }
    }
}

#[test]
fn replaced_text_stays_behind() {
    let mut a = Arena::new();
    let req: GetBookRequestRef = a.alloc().unwrap();
    let secret = a.alloc_str("publishers/secret/books/first").unwrap();
    let path = a.alloc_str("publishers/lazebuild/books/good-omens").unwrap();
    a.at(req).set_path(secret);
    a.at(req).set_path(path);
    let (mut work, mut copy) = (Arena::new(), Arena::new());
    let arg = Arg::Value(a.get(req).0);
    let bytes = laze::wasm::lower(TYPE_GET_BOOK_REQUEST, &arg, &mut work, &mut copy).unwrap();
    assert!(!bytes.windows(6).any(|w| w == b"secret"));
    assert!(bytes.windows(9).any(|w| w == b"lazebuild"));
}

fn link(text: &str) -> Package<'static> {
    let mut a = Arena::new();
    let doc = laze::json::decode(TYPE_SCHEMA, text.as_bytes(), &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let c = laze::schemas::compile(a.get(doc), &[], &[], &mut |e| panic!("{e}")).unwrap();
    let (file, hash) = (c.file.into_owned().leak(), c.hash.into_owned().leak());
    let schemas: &'static laze::Schemas<'static> = Box::leak(Box::new(laze::Schemas::new(vec![Linked::embed(file, hash, &[])])));
    schemas.at(0).unwrap()
}

/// The host code that the guests of the suites import. `echo` returns its text, and `say` writes it
/// to a sink.
struct Echo(Interface<'static>);

impl Implementation for Echo {
    fn interface(&self) -> Interface<'_> {
        self.0
    }

    fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        if self.0.members().get(member).name().as_str() == "say" {
            let [text, to] = laze::link::args(args)?;
            to.sink()?.write(text.text()?.as_bytes())?;
            return Ok(0);
        }
        let [text] = laze::link::args(args)?;
        let r = call.out.alloc::<laze::view::Str>()?;
        let s = call.out.alloc_str(text.text()?)?;
        call.out.at(r).set(s);
        Ok(0)
    }
}

/// A sink that takes every write, or refuses every one.
struct Taken {
    bytes: Vec<u8>,
    take: bool,
}

impl Sink for Taken {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        if !self.take {
            return Err(Refused);
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}

/// A source that returns its pieces in order.
struct Pieces {
    pieces: Vec<String>,
    next: usize,
    at: usize,
}

impl Source for Pieces {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
        let Some(piece) = self.pieces.get(self.next) else { return Ok(0) };
        let n = buf.len().min(piece.len() - self.at);
        buf[..n].copy_from_slice(&piece.as_bytes()[self.at..][..n]);
        self.at += n;
        if self.at == piece.len() {
            (self.next, self.at) = (self.next + 1, 0);
        }
        Ok(n)
    }
}

/// A sink of values that keeps the JSON of each.
struct Kept {
    ty: Type<'static>,
    json: Vec<Value>,
}

impl Values for Kept {
    fn put(&mut self, v: View<'_>) -> Result<(), Refused> {
        let mut text = Vec::new();
        json::encode(&mut Arena::new(), self.ty, View { mem: v.mem, off: v.off }, &mut text).map_err(|_| Refused)?;
        self.json.push(Value::String(String::from_utf8(text).unwrap()));
        Ok(())
    }
}

/// An argument of a case.
enum Given {
    Text(String),
    Sink(Taken),
    Source(Pieces),
    Values(Kept),
}

fn with_info(wat: &str, x: Interface<'_>, info: &[Value]) -> String {
    let mut a = Arena::new();
    let r = a.alloc::<List<FuncInfo>>().unwrap();
    let list = a.alloc_list::<FuncInfo>(info.len() as u32).unwrap();
    a.at(r).set(list);
    for (i, f) in (0..).zip(info) {
        let name = a.alloc_str(f.get("name").and_then(Value::as_str).unwrap()).unwrap();
        let mut m = a.at(list.at(i));
        m.set_name(name);
        m.set_import(f.get("import") == Some(&Value::Bool(true)));
        let hash = match f.get("hash").and_then(Value::as_str).unwrap() {
            "zero" => [0; 32],
            member => x.members().get(x.member(member).unwrap()).hash().bytes().try_into().unwrap(),
        };
        m.hash().set(&hash);
    }
    let bytes = a.into_vec();
    let mut data = String::new();
    for b in 4096u32.to_le_bytes().iter().chain(&(bytes.len() as u32).to_le_bytes()).chain(&bytes) {
        write!(data, "\\{b:02x}").unwrap();
    }
    let end = wat.rfind(')').unwrap();
    format!(
        r#"{}  (func (export "laze:guest/info#funcs") (result i32) (i32.const 4088))
  (data (i32.const 4088) "{data}")
)"#,
        &wat[..end]
    )
}

/// Runs a suite of guests (laze `conformance/abi/README.md`).
fn guests(file: &str) {
    let path = format!("{}/../../../conformance/abi/{file}", env!("CARGO_MANIFEST_DIR"));
    let suite = tree::parse(&std::fs::read(path).unwrap()).unwrap();
    let l = link(suite.get("schema").and_then(Value::as_str).unwrap());
    let x = l.interface(suite.get("interface").and_then(Value::as_str).unwrap()).unwrap();
    let echo: &'static dyn Implementation = Box::leak(Box::new(Echo(x)));
    let engine = wasmtime::Engine::default();
    for c in suite.get("cases").and_then(Value::as_array).unwrap() {
        let name = c.get("name").and_then(Value::as_str).unwrap();
        let mut wat = c.get("wat").and_then(Value::as_str).unwrap().to_string();
        if let Some(info) = c.get("info") {
            wat = with_info(&wat, x, info.as_array().unwrap());
        }
        let imports: &[&'static dyn Implementation] = if c.get("host") == Some(&Value::Bool(true)) { &[echo] } else { &[] };
        let guest = Instance::instantiate(&engine, wat.as_bytes(), imports).and_then(|g| {
            g.export(x)?;
            Ok(g)
        });
        let guest = match (guest, c.get("error").and_then(Value::as_str)) {
            (Err(e), Some(want)) => {
                assert_eq!(e.to_string(), want, "{name}");
                continue;
            }
            (Ok(g), None) => g,
            (g, want) => panic!("{name}: {:?}, want {want:?}", g.err()),
        };
        let export = guest.export(x).unwrap();
        let mut out = Arena::new();
        for call in c.get("calls").and_then(Value::as_array).unwrap() {
            let member = x.member(call.get("member").and_then(Value::as_str).unwrap()).unwrap();
            let params = x.members().get(member).params();
            let given = call.get("args").and_then(Value::as_array).unwrap_or_default();
            let mut given: Vec<Given> = given
                .iter()
                .zip(params.iter())
                .map(|(a, p)| match (a, a.get("sink"), a.get("source"), a.get("values")) {
                    (Value::String(s), ..) => Given::Text(s.clone()),
                    (_, Some(take), ..) => Given::Sink(Taken { bytes: Vec::new(), take: take == &Value::Bool(true) }),
                    (_, _, Some(pieces), _) => {
                        let pieces = pieces.as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_string()).collect();
                        Given::Source(Pieces { pieces, next: 0, at: 0 })
                    }
                    (_, _, _, Some(_)) => {
                        let ty = l.at(p.type_());
                        Given::Values(Kept { ty: ty.at(ty.node().elem_ty()), json: Vec::new() })
                    }
                    _ => panic!("{name}: an argument {a:?}"),
                })
                .collect();
            let mut args: Vec<Arg<'_>> = given
                .iter_mut()
                .map(|g| match g {
                    Given::Text(s) => Arg::Text(s),
                    Given::Sink(s) => Arg::Sink(s),
                    Given::Source(s) => Arg::Source(s),
                    Given::Values(v) => Arg::Values(v),
                })
                .collect();
            let got = export.call(member, &mut args, &mut Call::new(&mut out));
            drop(args);
            match (got, call.get("error").and_then(Value::as_str)) {
                (Err(e), Some(want)) => assert_eq!(e.to_string(), want, "{name}"),
                (Ok(bits), None) => {
                    if let Some(want) = call.get("result").and_then(Value::as_str) {
                        let ty = l.at(x.members().get(member).type_().get().unwrap());
                        if ty.arg_kind() == laze::link::ArgKind::Scalar {
                            out.clear();
                            let n = ty.node().size();
                            let at = out.alloc_raw(n, n).unwrap() as usize;
                            out.as_bytes_mut()[at..][..n as usize].copy_from_slice(&bits.to_le_bytes()[..n as usize]);
                        }
                        let mut text = Vec::new();
                        json::encode(&mut Arena::new(), ty, View { mem: out.as_bytes(), off: laze::RESERVED }, &mut text).unwrap();
                        assert_eq!(String::from_utf8(text).unwrap(), want, "{name}");
                    }
                }
                (got, want) => panic!("{name}: {got:?}, want {want:?}"),
            }
            let written: Vec<Value> = given
                .into_iter()
                .filter_map(|g| match g {
                    Given::Sink(s) => Some(Value::String(String::from_utf8(s.bytes).unwrap())),
                    Given::Values(v) => Some(Value::Array(v.json)),
                    Given::Text(_) | Given::Source(_) => None,
                })
                .collect();
            if let Some(want) = call.get("written") {
                assert_eq!(&Value::Array(written), want, "{name}");
            }
        }
    }
}

#[test]
fn guests_suite() {
    guests("guests.json");
}

#[test]
fn ports_suite() {
    guests("ports.json");
}

#[test]
fn busy() {
    struct Back(&'static std::sync::OnceLock<&'static dyn Implementation>, Interface<'static>);
    impl Implementation for Back {
        fn interface(&self) -> Interface<'_> {
            self.1
        }
        fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
            self.0.get().unwrap().call(member, args, call)
        }
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../conformance/abi/guests.json");
    let suite = tree::parse(&std::fs::read(path).unwrap()).unwrap();
    let l = link(suite.get("schema").and_then(Value::as_str).unwrap());
    let x = l.interface("probe").unwrap();
    let wat = r#"(module
  (import "example:abi/probe" "echo" (func $echo (param i32 i32 i32)))
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 1024))
  (func (export "example:abi/probe#echo") (param $p i32) (param $n i32) (result i32)
    (call $echo (local.get $p) (local.get $n) (i32.const 16))
    (i32.const 16))
  (func (export "example:abi/probe#point") (result i32) (unreachable))
)"#;
    let info = [
        r#"{"name":"example:abi/probe#echo","import":false,"hash":"echo"}"#,
        r#"{"name":"example:abi/probe#point","import":false,"hash":"point"}"#,
    ]
    .map(|s| tree::parse(s.as_bytes()).unwrap());
    let cell: &'static std::sync::OnceLock<&'static dyn Implementation> = Box::leak(Box::default());
    let back: &'static dyn Implementation = Box::leak(Box::new(Back(cell, x)));
    let guest: &'static Instance =
        Box::leak(Box::new(Instance::instantiate(&wasmtime::Engine::default(), with_info(wat, x, &info).as_bytes(), &[back]).unwrap()));
    let export: &'static dyn Implementation = Box::leak(Box::new(guest.export(x).unwrap()));
    cell.set(export).ok().unwrap();
    let mut out = Arena::new();
    let e = export.call(0, &mut [Arg::Text("hi")], &mut Call::new(&mut out)).unwrap_err();
    assert!(e.to_string().contains("busy"), "{e}");
}

#[test]
fn refused_arguments_leave_no_buffer() {
    let l = link(concat!(
        r#"{"$schema":"laze:schema","$package":"example:two","flag":{"$type":"record","on":"bool"},"#,
        r#""two":{"$type":"interface","f":{"$type":"func","params":{"text":"string","flag":"flag"}}}}"#
    ));
    let x = l.interface("two").unwrap();
    let wat = r#"(module
  (memory (export "memory") 1)
  (global $held (mut i32) (i32.const 0))
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
    (if (i32.eqz (local.get 0)) (then
      (global.set $held (i32.add (global.get $held) (i32.const 1)))
      (if (i32.gt_u (global.get $held) (i32.const 2)) (then unreachable))))
    (i32.const 1024))
  (func (export "example:two/two#f") (param i32 i32 i32 i32))
)"#;
    let info = [tree::parse(br#"{"name":"example:two/two#f","import":false,"hash":"f"}"#).unwrap()];
    let guest = Instance::instantiate(&wasmtime::Engine::default(), with_info(wat, x, &info).as_bytes(), &[]).unwrap();
    let export = guest.export(x).unwrap();
    let mut out = Arena::new();
    let mut call = |on: u8| {
        let mem = [0, 0, 0, 0, 0, 0, 0, 0, on];
        let mut args = [Arg::Text("hi"), Arg::Value(laze::view::View { mem: &mem, off: laze::RESERVED })];
        export.call(0, &mut args, &mut Call::new(&mut out)).map_err(|e| e.to_string())
    };
    for _ in 0..3 {
        assert_eq!(call(2), Err("call_failed: an argument is not valid: bad_bool at offset 8".into()));
    }
    assert_eq!(call(1), Ok(0));
}

#[test]
fn busy_in_realloc() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../conformance/abi/guests.json");
    let suite = tree::parse(&std::fs::read(path).unwrap()).unwrap();
    let x = link(suite.get("schema").and_then(Value::as_str).unwrap()).interface("probe").unwrap();
    let wat = r#"(module
  (import "example:abi/probe" "echo" (func $echo (param i32 i32 i32)))
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
    (if (i32.eqz (local.get 0)) (then (call $echo (i32.const 0) (i32.const 0) (i32.const 16))))
    (i32.const 1024))
  (func (export "example:abi/probe#echo") (param i32 i32) (result i32) (unreachable))
  (func (export "example:abi/probe#point") (result i32) (call $echo (i32.const 0) (i32.const 0) (i32.const 16)) (i32.const 16))
)"#;
    let info = [
        r#"{"name":"example:abi/probe#echo","import":false,"hash":"echo"}"#,
        r#"{"name":"example:abi/probe#point","import":false,"hash":"point"}"#,
    ]
    .map(|s| tree::parse(s.as_bytes()).unwrap());
    let echo: &'static dyn Implementation = Box::leak(Box::new(Echo(x)));
    let guest = Instance::instantiate(&wasmtime::Engine::default(), with_info(wat, x, &info).as_bytes(), &[echo]).unwrap();
    let export = guest.export(x).unwrap();
    let mut out = Arena::new();
    let e = export.call(1, &mut [], &mut Call::new(&mut out)).unwrap_err();
    assert!(e.to_string().contains("busy"), "{e}");
}

/// While the host allocates or frees a region of the guest, no export runs. The fds of the call are
/// closed when it frees one, and an import that the guest calls is busy.
#[test]
fn calls_of_cabi_realloc() {
    let l = link(concat!(
        r#"{"$schema":"laze:schema","$package":"example:late","late":{"$type":"interface","#,
        r#""echo":{"$type":"func","params":{"s":"string"},"result":"string"},"#,
        r#""f":{"$type":"func","params":{"s":"string","to":{"$type":"sink","of":"u8"}},"result":"string"}}}"#
    ));
    let x = l.interface("late").unwrap();
    let call = |realloc: &str| {
        let guest = exports(
            &format!(
                r#"(module
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "example:late/late" "echo" (func $echo (param i32 i32 i32)))
  (memory (export "memory") 1)
  (data (i32.const 0) "\08\00\00\00\04\00\00\00late")
  (data (i32.const 16) "\20\00\00\00\01\00\00\00")
  (func (export "cabi_realloc") (param $old i32) (param $size i32) (param i32) (param $new i32) (result i32) {realloc} (i32.const 1024))
  (func (export "example:late/late#echo") (param i32 i32) (result i32) (unreachable))
  (func (export "example:late/late#f") (param i32 i32 i32) (result i32) (i32.const 16))
)"#
            ),
            x,
            &[Box::leak(Box::new(Echo(x)))],
        );
        let (mut to, mut out) = (Taken { bytes: Vec::new(), take: true }, Arena::new());
        let r = guest.export(x).unwrap().call(1, &mut [Arg::Text("hi"), Arg::Sink(&mut to)], &mut Call::new(&mut out));
        (r, to.bytes)
    };
    // The iovec at 0 is of the 4 bytes at 8. A write that does not give EBADF traps.
    let write = "(if (i32.ne (call $fd_write (i32.const 0x40000000) (i32.const 0) (i32.const 1) (i32.const 12)) (i32.const 8)) (then (unreachable)))";
    for size in [1, 2] {
        assert_eq!(call(&format!("(if (i32.eq (local.get $size) (i32.const {size})) (then {write}))")), (Ok(0), Vec::new()));
    }
    for size in ["$size", "$new"] {
        let import = "(call $echo (i32.const 0) (i32.const 0) (i32.const 24))";
        let (r, _) = call(&format!("(if (i32.eq (local.get {size}) (i32.const 2)) (then {import}))"));
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("busy")), "{size}: {r:?}");
    }
}

/// Calls `liblazec.wasm`, which `tools/wasm.sh` builds, through the clients of `laze:lib`.
#[test]
fn liblazec() {
    use laze::link::{Call, CallError};
    use laze::view::{Arena, Family};
    use laze_lib::api::*;

    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../target/wasm/liblazec.wasm");
    if !std::path::Path::new(path).exists() {
        eprintln!("skipped liblazec.wasm: run tools/wasm.sh");
        return;
    }
    let lib = wasmhost::Instance::instantiate(&wasmtime::Engine::default(), &std::fs::read(path).unwrap(), &[]).unwrap();
    let (schemas, values, json) = (lib.export(INTERFACE_SCHEMAS).unwrap(), lib.export(INTERFACE_VALUES).unwrap(), lib.export(INTERFACE_JSON).unwrap());
    fn called(f: impl FnOnce(&mut Call<'_>) -> Result<(), CallError>) -> Arena {
        let mut out = Arena::new();
        f(&mut Call::new(&mut out)).unwrap();
        out
    }

    let mut docs = Arena::new();
    let r = docs.alloc::<List<laze::formats::meta::Schema>>().unwrap();
    let l = docs.alloc_list::<laze::formats::meta::Schema>(1).unwrap();
    docs.at(r).set(l);
    let mut d = Arena::new();
    let text = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../schema.json")).unwrap();
    let off = laze::json::decode(TYPE_SCHEMA, &text, &mut d).unwrap();
    let doc: SchemaRef = d.ref_at(off);
    <laze::formats::meta::Schema<'static> as Family>::copy(d.get(doc), docs.at(l.at(0)).0).unwrap();
    let mut none = Arena::new();
    let n = none.alloc::<List<laze::formats::meta::Schema>>().unwrap();
    let mut refuse = |_: View<'_>| Err(Refused);
    let built = called(|c| SchemasClient::new(&schemas).unwrap().build(docs.get(r), none.get(n), &mut refuse, c).map(drop));
    let list = built.get(built.ref_at::<SchemasBuildResult>(laze::RESERVED)).get().unwrap();
    let k = list.len() - 1;

    let file = list.get(k).file().bytes();
    let compiled = laze::formats::bundle::Compiled::open(file, &mut Arena::new()).unwrap();
    let one = laze::Schemas::new(vec![laze::Linked::embed(file, compiled.hash().as_str(), &[])]);
    let mut t = Arena::new();
    let tr = t.alloc::<TypeRef>().unwrap();
    t.at(tr).set_schema(k);
    t.at(tr).set_index(one.get("example:bookstore#book").unwrap().index());

    let text = br#"{"path":"p","isbn":["1"],"price":-3,"published":true,"edition":4,"author":[]}"#;
    let mut source: &[u8] = text;
    struct Bytes<'a>(&'a mut &'a [u8]);
    impl Source for Bytes<'_> {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
            let n = self.0.len().min(buf.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            *self.0 = &self.0[n..];
            Ok(n)
        }
    }
    let c = JsonClient::new(&json).unwrap();
    let out = called(|call| c.decode_from(list, t.get(tr), &mut Bytes(&mut source), 64, u32::MAX, call).map(drop));
    let decoded = out.get(out.ref_at::<DecodeResult>(laze::RESERVED)).get().unwrap();
    let mem = [&[0; 64][..], decoded.tail().bytes()].concat();
    let off = decoded.off();

    let mut seen = Vec::new();
    let mut put = |v: View<'_>| {
        let x = <Violation<'_> as laze::view::Elem<'_>>::of(v);
        seen.push(format!("{}: {}", x.path(), x.rule()));
        Ok(())
    };
    let out = called(|call| ValuesClient::new(&values).unwrap().check(list, t.get(tr), &mem, off, &mut put, call).map(drop));
    out.get(out.ref_at::<ValuesCheckResult>(laze::RESERVED)).get().unwrap();
    assert_eq!(seen, ["/price: price.non_negative"]);

    let mut back = Vec::new();
    let out = called(|call| c.encode_to(list, t.get(tr), &mem, off, &mut back, call).map(drop));
    out.get(out.ref_at::<JsonEncodeToResult>(laze::RESERVED)).get().unwrap();
    assert_eq!(back, text);
}

/// Instantiates the guest `wat`, which exports every member of `x`.
fn exports(wat: &str, x: Interface<'_>, imports: &[&'static dyn Implementation]) -> Instance {
    let info = |(j, m): (u32, laze::formats::layout::Member<'_>)| {
        let name = laze::wasm::export_name(x, j);
        tree::parse(format!(r#"{{"name":"{name}","import":false,"hash":"{}"}}"#, m.name()).as_bytes()).unwrap()
    };
    let info: Vec<Value> = (0..).zip(x.members().iter()).map(info).collect();
    Instance::instantiate(&wasmtime::Engine::default(), with_info(wat, x, &info).as_bytes(), imports).unwrap()
}

#[test]
fn a_refused_import_gives_a_zero_of_its_type() {
    struct Count(Interface<'static>);
    impl Implementation for Count {
        fn interface(&self) -> Interface<'_> {
            self.0
        }
        fn call(&self, _: u32, args: &mut [Arg<'_>], _: &mut Call<'_>) -> Result<u64, CallError> {
            let [to] = laze::link::args(args)?;
            to.sink()?.write(b"x")?;
            Ok(1)
        }
    }
    let l = link(concat!(
        r#"{"$schema":"laze:schema","$package":"example:wide","wide":{"$type":"interface","#,
        r#""count":{"$type":"func","params":{"to":{"$type":"sink","of":"u8"}},"result":"s64"}}}"#
    ));
    let x = l.interface("wide").unwrap();
    let wat = r#"(module
  (import "example:wide/wide" "count" (func $count (param i32) (result i64)))
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 1024))
  (func (export "example:wide/wide#count") (param $to i32) (result i64)
    (i64.add (call $count (local.get $to)) (call $count (local.get $to))))
)"#;
    let guest = exports(wat, x, &[Box::leak(Box::new(Count(x)))]);
    let export = guest.export(x).unwrap();
    let mut out = Arena::new();
    let mut call = |take| export.call(0, &mut [Arg::Sink(&mut Taken { bytes: Vec::new(), take })], &mut Call::new(&mut out));
    assert_eq!(call(false), Err(CallError::Refused));
    assert_eq!(call(true), Ok(2));
}

/// `bytes` writes 2^25 bytes 8 times in one `fd_write`, and `points` writes 2^18 values.
#[test]
fn large_writes() {
    let l = link(concat!(
        r#"{"$schema":"laze:schema","$package":"example:large","point":{"$type":"record","x":"s32"},"large":{"$type":"interface","#,
        r#""bytes":{"$type":"func","params":{"to":{"$type":"sink","of":"u8"}}},"#,
        r#""points":{"$type":"func","params":{"to":{"$type":"sink","of":"point"}}}}}"#
    ));
    let x = l.interface("large").unwrap();
    let wat = r#"(module
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 513)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 1024))
  (func (export "example:large/large#bytes") (param $to i32)
    (local $i i32)
    (loop $more
      (i32.store offset=20 (i32.shl (local.get $i) (i32.const 3)) (i32.const 0x2000000))
      (br_if $more (i32.lt_u (local.tee $i (i32.add (local.get $i) (i32.const 1))) (i32.const 8))))
    (drop (call $fd_write (local.get $to) (i32.const 16) (i32.const 8) (i32.const 8))))
  (func (export "example:large/large#points") (param $to i32)
    (local $i i32)
    (loop $more
      (i32.store offset=65536 (local.get $i) (i32.const 12))
      (br_if $more (i32.lt_u (local.tee $i (i32.add (local.get $i) (i32.const 12))) (i32.const 0x300000))))
    (i64.store (i32.const 16) (i64.const 0x30000000010000))
    (drop (call $fd_write (local.get $to) (i32.const 16) (i32.const 1) (i32.const 8))))
)"#;
    let guest = exports(wat, x, &[]);
    let export = guest.export(x).unwrap();
    let mut out = Arena::new();
    let mut n = 0;
    let mut count = |_: View<'_>| -> Result<(), Refused> {
        n += 1;
        Ok(())
    };
    export.call(1, &mut [Arg::Values(&mut count)], &mut Call::new(&mut out)).unwrap();
    assert_eq!(n, 1 << 18);
    let e = export.call(0, &mut [Arg::Sink(&mut Vec::new())], &mut Call::new(&mut out)).unwrap_err();
    assert!(e.to_string().ends_with("a write of 2^28 bytes or more"), "{e}");
}

/// A scalar crosses to a guest as the ABI has it, as an argument and as the result of an import: a
/// narrow integer is extended to 32 bits, and a `bool`, a `char` or an enum that is not a value of
/// its type fails.
#[test]
fn scalars_of_a_guest() {
    struct Gives(Interface<'static>, AtomicU64);
    impl Implementation for Gives {
        fn interface(&self) -> Interface<'_> {
            self.0
        }
        fn call(&self, _: u32, _: &mut [Arg<'_>], _: &mut Call<'_>) -> Result<u64, CallError> {
            Ok(self.1.load(Ordering::Relaxed))
        }
    }
    let l = link(concat!(
        r#"{"$schema":"laze:schema","$package":"example:narrow","ab":{"$type":"enum","cases":["a","b"]},"narrow":{"$type":"interface","#,
        r#""s8":{"$type":"func","params":{"x":"s8"},"result":"s8"},"u8":{"$type":"func","params":{"x":"u8"},"result":"u8"},"#,
        r#""s16":{"$type":"func","params":{"x":"s16"},"result":"s16"},"u16":{"$type":"func","params":{"x":"u16"},"result":"u16"},"#,
        r#""s32":{"$type":"func","params":{"x":"s32"},"result":"s32"},"bool":{"$type":"func","params":{"x":"bool"},"result":"bool"},"#,
        r#""char":{"$type":"func","params":{"x":"char"},"result":"char"},"enum":{"$type":"func","params":{"x":"ab"},"result":"ab"}}}"#
    ));
    let x = l.interface("narrow").unwrap();
    // An export returns its argument, or the result of the import.
    let (mut imports, mut returns, mut calls) = (String::new(), String::new(), String::new());
    for m in x.members().iter() {
        let name = m.name();
        write!(imports, r#" (import "example:narrow/narrow" "{name}" (func ${name} (param i32) (result i32)))"#).unwrap();
        let export = format!(r#" (func (export "example:narrow/narrow#{name}") (param i32) (result i32)"#);
        write!(returns, "{export} (local.get 0))").unwrap();
        write!(calls, "{export} (call ${name} (i32.const 0)))").unwrap();
    }
    let rest = r#" (memory (export "memory") 1) (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 1024))"#;
    let gives: &'static Gives = Box::leak(Box::new(Gives(x, AtomicU64::new(0))));
    let argument = exports(&format!("(module{rest}{returns})"), x, &[]);
    let call = |guest: &Instance, member, bits| {
        let export = guest.export(x).unwrap();
        export.call(x.member(member).unwrap(), &mut [Arg::Scalar(bits)], &mut Call::new(&mut Arena::new()))
    };
    for (member, bits, want) in [
        ("s8", 0x1_f6f5_f4f3, Some(0xffff_fff3)),
        ("u8", 0x1_f6f5_f4f3, Some(0xf3)),
        ("s16", 0x1_f6f5_f4f3, Some(0xffff_f4f3)),
        ("u16", 0x1_f6f5_f4f3, Some(0xf4f3)),
        ("s32", 0x1_f6f5_f4f3, Some(0xf6f5_f4f3)),
        ("bool", 2, None),
        ("bool", 1, Some(1)),
        ("char", 0xd800, None),
        ("char", 0x10_ffff, Some(0x10_ffff)),
        ("enum", 2, None),
        ("enum", 1 << 32, None),
        ("enum", 1, Some(1)),
    ] {
        gives.1.store(bits, Ordering::Relaxed);
        // A bad result breaks the instance, and a bad argument does not.
        let result = exports(&format!("(module{imports}{rest}{calls})"), x, &[gives]);
        for (at, got) in [("argument", call(&argument, member, bits)), ("result", call(&result, member, 0))] {
            match want {
                Some(want) => assert_eq!(got, Ok(want), "{member} {bits:#x}, {at}"),
                None => {
                    let e = got.expect_err(&format!("{member} {bits:#x}, {at}")).to_string();
                    assert!(e.contains(&format!("{bits:#x} is not a value of its type")), "{member}, {at}: {e}");
                }
            }
        }
    }
}
