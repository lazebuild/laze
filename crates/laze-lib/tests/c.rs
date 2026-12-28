//! Calls the C API as a C host does.
#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::c_void;
use std::mem::offset_of;
use std::{ptr, slice};

use laze_lib::c::*;

const BOOK: &[u8] = br#"{"path":"p","isbn":["1","2"],"price":-3,"published":true,"edition":4,"author":[{"givenName":"G","familyName":"F"}]}"#;

fn b(x: &[u8]) -> LazeBytes {
    LazeBytes { ptr: x.as_ptr(), len: x.len() }
}

unsafe fn get<'a>(x: LazeBytes) -> &'a [u8] {
    if x.len == 0 { &[] } else { slice::from_raw_parts(x.ptr, x.len) }
}

unsafe fn text(x: LazeBytes) -> String {
    String::from_utf8(get(x).to_vec()).unwrap()
}

fn no_error() -> LazeError {
    let none = LazeBytes { ptr: ptr::null(), len: 0 };
    LazeError { code: none, package: none, label: none, line: 0, col: 0, offset: 0, pointer: none, message: none, text: none }
}

/// Takes the code, offset, pointer and message of an error, and frees it.
unsafe fn failed(e: &mut LazeError) -> (String, u32, String, String) {
    let r = (text(e.code), e.offset, text(e.pointer), text(e.message));
    laze_error_free(e);
    r
}

unsafe extern "C" fn append(ctx: *mut c_void, p: *const u8, len: usize) -> bool {
    (*ctx.cast::<Vec<u8>>()).extend_from_slice(slice::from_raw_parts(p, len));
    true
}

unsafe extern "C" fn refuse(_: *mut c_void, _: *const u8, _: usize) -> bool {
    false
}

unsafe extern "C" fn bytewise(ctx: *mut c_void, buf: *mut u8, len: usize) -> isize {
    let rest = &mut *ctx.cast::<&[u8]>();
    let n = rest.len().min(len).min(1);
    ptr::copy_nonoverlapping(rest.as_ptr(), buf, n);
    *rest = &rest[n..];
    n as isize
}

unsafe extern "C" fn keep(ctx: *mut c_void, rule: LazeBytes, message: LazeBytes, path: LazeBytes) -> bool {
    (*ctx.cast::<Vec<String>>()).push(format!("{}: {}: {}", text(path), text(rule), text(message)));
    true
}

/// Keeps each diagnostic as `warning? code package label:line:col pointer: message`.
unsafe extern "C" fn diagnose(ctx: *mut c_void, warning: bool, d: *const LazeError) -> bool {
    let d = &*d;
    let (code, package, label, pointer, message) = (text(d.code), text(d.package), text(d.label), text(d.pointer), text(d.message));
    (*ctx.cast::<Vec<String>>()).push(format!("{warning} {code} {package} {label}:{}:{} {pointer}: {message}", d.line, d.col));
    true
}

const UNSET: LazeBytes = LazeBytes { ptr: ptr::null(), len: 0 };

/// The bytes of an arena with the schema document `json`.
unsafe fn document(json: &[u8]) -> Vec<u8> {
    let (built_in, a) = (laze_built_in(), laze_arena_new(u32::MAX));
    assert_eq!(laze_schemas_len(built_in), 5);
    let t = LazeTypeRef { schema: 0, index: laze_find(built_in, 0, b(b"schema")) };
    let (mut at, mut e) = (0, no_error());
    assert!(laze_decode(built_in, t, b(json), a, &mut at, &mut e));
    assert_eq!(at, 8);
    let doc = get(laze_arena_bytes(a)).to_vec();
    laze_arena_free(a);
    laze_schemas_free(built_in);
    doc
}

unsafe fn build(json: &[u8]) -> *const LazeSchemas {
    let (doc, mut e, mut seen) = (document(json), no_error(), Vec::<String>::new());
    let s = laze_build(&b(&doc), 1, ptr::null(), 0, diagnose, ptr::addr_of_mut!(seen).cast(), &mut e);
    assert!(!s.is_null() && seen.is_empty(), "{seen:?}");
    s
}

/// Builds the bookstore, and finds its type `book`.
unsafe fn bookstore() -> (*const LazeSchemas, LazeTypeRef) {
    let s = build(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/bookstore/schema.json")).unwrap());
    let schema = laze_schemas_len(s) as u32 - 1;
    assert_eq!(laze_find(s, schema, b(b"nope")), u32::MAX);
    (s, LazeTypeRef { schema, index: laze_find(s, schema, b(b"book")) })
}

#[test]
fn values_and_json() {
    unsafe {
        let (s, t) = bookstore();
        let (a, work) = (laze_arena_new(u32::MAX), laze_arena_new(u32::MAX));
        let (mut at, mut e) = (0, no_error());
        assert!(laze_arena_alloc(a, 5, 1, &mut at));
        laze_arena_data(a).add(at as usize).write(7);
        let mut rest = BOOK;
        assert!(laze_decode_from(s, t, bytewise, ptr::addr_of_mut!(rest).cast(), work, a, &mut at, &mut e));
        assert_eq!(at, 16);
        let mem = laze_arena_bytes(a);
        assert_eq!(get(mem)[8], 7);

        let mut size = 0;
        assert!(laze_validate(s, t, mem, at, work, &mut size, &mut e));
        assert!(size > 0 && size as usize <= mem.len - at as usize);
        assert!(!laze_validate(s, t, LazeBytes { len: at as usize + 4, ..mem }, at, work, &mut size, &mut e));
        assert_eq!(failed(&mut e).0, "out_of_bounds");

        let copied = laze_arena_new(u32::MAX);
        let mut to = 0;
        assert!(laze_copy(s, t, mem, at, copied, &mut to, &mut e));
        let mut json = UNSET;
        assert!(laze_encode(s, t, laze_arena_bytes(copied), to, work, &mut json, &mut e));
        assert_eq!(get(json), BOOK);
        laze_free(json);
        laze_arena_free(copied);
        let mut out = Vec::<u8>::new();
        assert!(laze_encode_to(s, t, mem, at, work, append, ptr::addr_of_mut!(out).cast(), &mut e));
        assert_eq!(out, BOOK);
        assert!(!laze_encode_to(s, t, mem, at, work, refuse, ptr::null_mut(), &mut e));
        assert_eq!(failed(&mut e).0, "refused");

        let len = laze_arena_bytes(a).len;
        assert!(!laze_decode(s, t, b(br#"{"path":"","x":1}"#), a, &mut at, &mut e));
        assert_eq!(failed(&mut e), ("unknown_key".into(), 15, "/x".into(), String::new()));
        assert_eq!(laze_arena_bytes(a).len, len);
        let small = laze_arena_new(64);
        assert!(!laze_decode(s, t, b(BOOK), small, &mut at, &mut e));
        assert_eq!(failed(&mut e).0, "too_large");
        laze_arena_free(small);
        let n = laze_schemas_len(s);
        assert!(!laze_encode(s, LazeTypeRef { schema: n as u32, index: 0 }, mem, at, work, &mut json, &mut e));
        assert_eq!(failed(&mut e), ("call_failed".into(), 0, String::new(), format!("schema {n} of {n} has no type 0")));
        laze_arena_truncate(a, at);
        assert_eq!(laze_arena_bytes(a).len, at as usize);
        laze_arena_clear(a);
        assert_eq!(laze_arena_bytes(a).len, 8);
        laze_arena_free(a);
        laze_arena_free(work);
        laze_schemas_free(s);
    }
}

#[test]
fn cbor() {
    unsafe {
        let (s, t) = bookstore();
        let (a, work) = (laze_arena_new(u32::MAX), laze_arena_new(u32::MAX));
        let (mut at, mut e, mut data) = (0, no_error(), UNSET);
        assert!(laze_decode(s, t, b(BOOK), a, &mut at, &mut e));
        let mut messages = Vec::new();
        for options in [ptr::null(), &LazeCborEncodeOptions { form: LAZE_CBOR_MAP }, &LazeCborEncodeOptions { form: LAZE_CBOR_ARRAY }] {
            assert!(laze_cbor_encode(s, t, laze_arena_bytes(a), at, options, work, &mut data, &mut e));
            let mut out = Vec::<u8>::new();
            assert!(laze_cbor_encode_to(s, t, laze_arena_bytes(a), at, options, work, append, ptr::addr_of_mut!(out).cast(), &mut e));
            assert_eq!(out, get(data));
            laze_free(data);

            let copy = laze_arena_new(u32::MAX);
            let mut to = 0;
            assert!(laze_cbor_decode(s, t, b(&out), copy, &mut to, &mut e));
            assert_eq!((to, get(laze_arena_bytes(copy))), (at, get(laze_arena_bytes(a))));
            laze_arena_clear(copy);
            let mut rest = &out[..];
            assert!(laze_cbor_decode_from(s, t, bytewise, ptr::addr_of_mut!(rest).cast(), work, copy, &mut to, &mut e));
            assert_eq!((to, get(laze_arena_bytes(copy))), (at, get(laze_arena_bytes(a))));
            laze_arena_free(copy);
            messages.push(out);
        }
        assert_eq!(messages[0], messages[1]);
        assert!(messages[2].len() < messages[1].len());
        assert!(!laze_cbor_encode(s, t, laze_arena_bytes(a), at, &LazeCborEncodeOptions { form: 2 }, work, &mut data, &mut e));
        assert_eq!(failed(&mut e), ("call_failed".into(), 0, String::new(), "a form of 0 or 1, not 2".into()));
        assert!(!laze_cbor_encode_to(s, t, laze_arena_bytes(a), at, ptr::null(), work, refuse, ptr::null_mut(), &mut e));
        assert_eq!(failed(&mut e).0, "refused");
        assert!(!laze_cbor_decode(s, t, b(b"\xa2\x64path\x60\x61x\x01"), a, &mut at, &mut e));
        assert_eq!(failed(&mut e), ("unknown_key".into(), 9, "/x".into(), String::new()));
        laze_arena_free(a);
        laze_arena_free(work);
        laze_schemas_free(s);
    }
}

#[test]
fn rules() {
    unsafe {
        let (built, t) = bookstore();
        // A host can keep the files of a build and load them again.
        let files: Vec<_> = (0..laze_schemas_len(built) as u32).map(|k| laze_schemas_at(built, k)).collect();
        let mut e = no_error();
        let s = laze_load(files.as_ptr(), files.len(), &mut e);
        let rules = laze_rules_new(s, t, &mut e);
        assert!(!rules.is_null());
        laze_schemas_free(s);

        let (a, work) = (laze_arena_new(u32::MAX), laze_arena_new(u32::MAX));
        let mut at = 0;
        assert!(laze_decode(built, t, b(BOOK), a, &mut at, &mut e));
        let mem = laze_arena_bytes(a);
        let (mut seen, mut spent) = (Vec::<String>::new(), LazeSpent::default());
        assert!(laze_check(rules, work, mem, at, ptr::null(), keep, ptr::addr_of_mut!(seen).cast(), &mut spent, &mut e));
        assert_eq!(seen, ["/price: price.non_negative: price must not be negative"]);
        let limits = LazeLimits { steps: spent.steps - 1, bytes: 1 << 20, output: 0, depth: 0 };
        seen.clear();
        assert!(!laze_check(rules, work, mem, at, &limits, keep, ptr::addr_of_mut!(seen).cast(), &mut spent, &mut e));
        assert_eq!(failed(&mut e).0, "cost_limit");
        assert!(spent.steps > 0 && spent.steps <= limits.steps);
        assert!(!laze_check(rules, work, LazeBytes { len: 20, ..mem }, at, ptr::null(), keep, ptr::null_mut(), ptr::null_mut(), &mut e));
        assert_eq!(failed(&mut e).0, "out_of_bounds");
        laze_rules_free(rules);
        laze_schemas_free(built);
        laze_arena_free(a);
        laze_arena_free(work);

        let bad = LazeLinked { file: b(b"LAZE"), imports: ptr::null(), n: 0 };
        assert!(laze_load(&bad, 1, &mut e).is_null());
        assert_eq!(failed(&mut e).0, "call_failed");
    }
}

#[test]
fn build_errors() {
    unsafe {
        let doc = document(br#"{"$schema":"laze:schema","$package":"example:a","$use":{"x":"example:none"}}"#);
        let (mut e, mut seen) = (no_error(), Vec::<String>::new());
        let ctx = ptr::addr_of_mut!(seen).cast();
        assert!(laze_build(&b(&doc), 1, ptr::null(), 0, diagnose, ctx, &mut e).is_null());
        assert_eq!(failed(&mut e).0, "invalid");
        assert_eq!(seen, ["false load example:a :0:0 /$use/x: example:none"]);
        assert!(laze_build(&b(b"short"), 1, ptr::null(), 0, diagnose, ctx, &mut e).is_null());
        assert_eq!(failed(&mut e).0, "call_failed");
    }
}

#[test]
fn compile_and_generate_errors() {
    unsafe {
        let (s, t) = bookstore();
        let source = LazeSource { label: b(b"t"), text: b(b"{% define x %}{{ nope }}{% end %}") };
        let (mut file, mut e, mut seen) = (UNSET, no_error(), Vec::<String>::new());
        let ctx = ptr::addr_of_mut!(seen).cast();
        assert!(!laze_compile(s, t.schema, LAZE_TEXT, &source, 1, diagnose, ctx, &mut file, &mut e));
        assert_eq!(failed(&mut e).0, "invalid");
        let why = "bookstore.getBook: a func that a template set exports ends with a sink of u8, and has no result";
        assert_eq!(seen, [format!("false template  :0:0 : {why}")]);
        assert!(!laze_compile(s, t.schema, 2, &source, 1, diagnose, ctx, &mut file, &mut e));
        assert_eq!(failed(&mut e).3, "a mode of 0 or 1, not 2");
        let mut out = Vec::<u8>::new();
        let (mut path, mut embed) = (UNSET, UNSET);
        let code = ptr::addr_of_mut!(out).cast();
        assert!(!laze_generate(b(b"LAZE"), s, t.schema, ptr::null(), 0, ptr::null(), 0, append, code, &mut path, &mut embed, &mut e));
        assert_eq!(failed(&mut e).0, "call_failed");
        laze_schemas_free(s);
    }
}

const CLOCK: &[u8] = br#"{"$schema":"laze:schema","$package":"example:shop",
    "days":{"$type":"flags","flags":["sat","sun"]},
    "item":{"$type":"record","name":"string","price":"u32"},
    "stock":{"$type":"interface","city":"string",
        "find":{"$type":"func","params":{"key":"string","n":"u32"},"result":"item"},
        "open":{"$type":"func","result":"days"},
        "log":{"$type":"func","params":{"out":{"$type":"sink","of":"u8"}}}},
    "page":{"$type":"interface","main":{"$type":"func","params":{"keys":{"$type":"list","of":"string"},"out":{"$type":"sink","of":"u8"}}}},
    "web":{"$type":"world","imports":["stock"],"exports":["page"]}}"#;

/// Host code of `stock`. `find` returns an item named after its arguments, and fails for the key
/// `none`.
unsafe extern "C" fn stock(ctx: *mut c_void, member: u32, args: *mut LazeArg, n: usize, call: *mut LazeCall) -> u32 {
    let (args, c) = (if n == 0 { &[][..] } else { slice::from_raw_parts(args, n) }, &mut *call);
    let mut at = 0;
    let put = |out: *mut LazeArena, at: u32, text: &[u8]| {
        let mut to = 0;
        assert!(laze_arena_alloc(out, text.len() as u32, 1, &mut to));
        let p = laze_arena_data(out);
        ptr::copy_nonoverlapping(text.as_ptr(), p.add(to as usize), text.len());
        ptr::copy_nonoverlapping([to.to_le_bytes(), (text.len() as u32).to_le_bytes()].concat().as_ptr(), p.add(at as usize), 8);
    };
    (*ctx.cast::<Vec<u32>>()).push(member);
    match member {
        0 => {
            assert!(laze_arena_alloc(c.out, 8, 4, &mut at));
            put(c.out, at, b"Oslo");
            c.bits = at.into();
        }
        1 => {
            assert_eq!((args.len(), args[0].kind, args[1].kind), (2, LAZE_STRING, LAZE_SCALAR));
            if get(args[0].bytes) == b"none" {
                c.message = b(b"no such item");
                return LAZE_FAILED;
            }
            if !laze_arena_alloc(c.out, 12, 4, &mut at) {
                return LAZE_TOO_LARGE;
            }
            put(c.out, at, &[get(args[0].bytes), b"!"].concat());
            laze_arena_data(c.out).add(at as usize + 8).write(args[1].bits as u8);
            c.bits = at.into();
        }
        2 => c.bits = 0b10,
        3 => {
            let sink = &args[0];
            assert_eq!(sink.kind, LAZE_SINK);
            if !(sink.write.unwrap())(sink.ctx, b"<log>".as_ptr(), 5) {
                return LAZE_REFUSED;
            }
        }
        _ => unreachable!(),
    }
    LAZE_OK
}

#[test]
fn renders() {
    unsafe {
        let s = build(CLOCK);
        let schema = laze_schemas_len(s) as u32 - 1;
        let page = b"{% define main %}{{ stock.city }}{{ stock.log() }}{% for k in keys %} {% let i = stock.find(k, 7u) %}{{ i.name }}{{ i.price }}{% end %}{{ stock.open().sun ? ' open' : '' }}{% end %}";
        let source = LazeSource { label: b(b"page.tmpl"), text: b(page) };
        let (mut file, mut e, mut seen) = (UNSET, no_error(), Vec::<String>::new());
        assert!(laze_compile(s, schema, LAZE_TEXT, &source, 1, diagnose, ptr::addr_of_mut!(seen).cast(), &mut file, &mut e), "{:?}", failed(&mut e));
        let set = laze_set_new(file, s, &mut e);
        assert!(!set.is_null());
        let mut n = 0;
        let imports = laze_set_imports(set, &mut n);
        assert_eq!(slice::from_raw_parts(imports, n), [LazeInterfaceRef { schema, index: laze_find_interface(s, schema, b(b"stock")) }]);
        let exports = laze_set_exports(set, &mut n);
        assert_eq!(slice::from_raw_parts(exports, n), [LazeInterfaceRef { schema, index: laze_find_interface(s, schema, b(b"page")) }]);

        assert!(laze_instance_new(set, ptr::null(), 0, &mut e).is_null());
        assert_eq!((text(e.package), failed(&mut e)), ("example:shop".into(), ("missing_interface".into(), 0, "/stock".into(), String::new())));
        let mut called = Vec::<u32>::new();
        let interface = laze_find_interface(s, schema, b(b"stock"));
        let host = LazeImplementation { schemas: s, schema, interface, height: 0, call: stock, ctx: ptr::addr_of_mut!(called).cast() };
        let instance = laze_instance_new(set, &host, 1, &mut e);
        assert!(!instance.is_null());
        assert_eq!(called, [0]);
        // The instance keeps what it was made from.
        laze_set_free(set);
        laze_schemas_free(s);

        assert!(laze_instance_export(instance, b(b"stock")).is_null());
        let page = laze_instance_export(instance, b(b"page"));
        let (a, work) = (laze_arena_new(u32::MAX), laze_arena_new(u32::MAX));
        let keys = |keys: &[&[u8]]| {
            laze_arena_clear(a);
            let mut at = 0;
            assert!(laze_arena_alloc(a, 8 + 8 * keys.len() as u32, 4, &mut at));
            let head = [at + 8, keys.len() as u32].map(u32::to_le_bytes).concat();
            ptr::copy_nonoverlapping(head.as_ptr(), laze_arena_data(a).add(at as usize), 8);
            for (i, k) in keys.iter().enumerate() {
                let mut to = 0;
                assert!(laze_arena_alloc(a, k.len() as u32, 1, &mut to));
                let p = laze_arena_data(a);
                ptr::copy_nonoverlapping(k.as_ptr(), p.add(to as usize), k.len());
                let pair = [to, k.len() as u32].map(u32::to_le_bytes).concat();
                ptr::copy_nonoverlapping(pair.as_ptr(), p.add(at as usize + 8 + 8 * i), 8);
            }
            LazeArg { kind: LAZE_VALUE, offset: at, bytes: laze_arena_bytes(a), ..LazeArg::ZERO }
        };
        let render = |keys: LazeArg, write: LazeWrite, limits: *const LazeLimits, spent: &mut LazeSpent, e: &mut LazeError| {
            let mut out = Vec::<u8>::new();
            let sink = LazeArg { kind: LAZE_SINK, write: Some(write), ctx: ptr::addr_of_mut!(out).cast(), ..LazeArg::ZERO };
            let ok = laze_render(page, 0, [keys, sink].as_mut_ptr(), 2, work, limits, spent, e);
            (ok, String::from_utf8(out).unwrap())
        };
        let mut spent = LazeSpent::default();
        let want = "Oslo<log> a!7 b!7 open";
        assert_eq!(render(keys(&[b"a", b"b"]), append, ptr::null(), &mut spent, &mut e), (true, want.into()));
        let whole = spent;
        let limits = LazeLimits { steps: whole.steps, bytes: whole.bytes, output: 100, depth: 8 };
        assert_eq!(render(keys(&[b"a", b"b"]), append, &limits, &mut spent, &mut e), (true, want.into()));
        assert_eq!(spent, whole);
        let limits = LazeLimits { steps: whole.steps - 1, ..limits };
        assert!(!render(keys(&[b"a", b"b"]), append, &limits, &mut spent, &mut e).0);
        assert_eq!((text(e.label), e.line, failed(&mut e).0), ("page.tmpl".into(), 1, "cost_limit".into()));
        assert!(!render(keys(&[b"none"]), append, ptr::null(), &mut spent, &mut e).0);
        assert_eq!((text(e.label), e.line, e.col), ("page.tmpl".into(), 1, 82));
        assert_eq!(failed(&mut e).3, "call_failed: stock.find: no such item");
        assert!(!render(keys(&[]), refuse, ptr::null(), &mut spent, &mut e).0);
        assert_eq!(failed(&mut e).0, "refused");
        // A scalar does not read `bytes`.
        let scalar = LazeArg { bits: 1, bytes: LazeBytes { ptr: ptr::null(), len: 1 }, ..LazeArg::ZERO };
        assert!(!render(scalar, append, ptr::null(), &mut spent, &mut e).0);
        assert!(!failed(&mut e).3.is_empty());

        let x = laze_export_implementation(page);
        assert_eq!((x.height, x.schema), (1, schema));
        let mut out = Vec::<u8>::new();
        let sink = LazeArg { kind: LAZE_SINK, write: Some(append), ctx: ptr::addr_of_mut!(out).cast(), ..LazeArg::ZERO };
        let mut call = LazeCall { out: work, limits: ptr::null(), bits: 0, spent: LazeSpent::default(), message: UNSET };
        laze_arena_clear(work);
        assert!(laze_arena_alloc(work, 4, 1, &mut 0));
        laze_arena_data(work).add(8).cast::<[u8; 4]>().write(*b"kept");
        assert_eq!((x.call)(x.ctx, 0, [keys(&[b"a", b"b"]), sink].as_mut_ptr(), 2, &mut call), LAZE_OK);
        assert_eq!((String::from_utf8(out.clone()).unwrap(), call.spent), (want.into(), whole));
        assert_eq!((x.call)(x.ctx, 0, [keys(&[b"none"]), sink].as_mut_ptr(), 2, &mut call), LAZE_FAILED);
        assert_eq!(text(call.message), "page.tmpl:1:82: call_failed: stock.find: no such item");
        assert_eq!(&get(laze_arena_bytes(work))[8..12], b"kept");
        laze_arena_free(a);
        laze_arena_free(work);
        laze_instance_free(instance);
        laze_free(file);
    }
}

/// The structs of `laze.h` have the layout of the Rust structs. This needs a C compiler.
#[test]
fn header() {
    let mut c = String::from("#include \"laze.h\"\n");
    macro_rules! same {
        ($($t:ty = $n:literal { $($f:ident),* })*) => {$(
            c += &format!("_Static_assert(sizeof({}) == {}, \"size\");\n", $n, size_of::<$t>());
            $(
                let name = stringify!($f);
                c += &format!("_Static_assert(offsetof({}, {name}) == {}, \"{name}\");\n", $n, offset_of!($t, $f));
            )*
        )*};
    }
    same! {
        LazeBytes = "laze_bytes" { ptr, len }
        LazeError = "laze_error" { code, package, label, line, col, offset, pointer, message, text }
        LazeLinked = "laze_linked" { file, imports, n }
        LazeTypeRef = "laze_type_ref" { schema, index }
        LazeInterfaceRef = "laze_interface_ref" { schema, index }
        LazeLimits = "laze_limits" { steps, bytes, output, depth }
        LazeSpent = "laze_spent" { steps, bytes }
        LazeCborEncodeOptions = "laze_cbor_encode_options" { form }
        LazeArg = "laze_arg" { kind, offset, bits, bytes, write, put, read, ctx }
        LazeCall = "laze_call" { out, limits, bits, spent, message }
        LazeImplementation = "laze_implementation" { schemas, schema, interface, height, call, ctx }
        LazeSource = "laze_source" { label, text }
        LazePair = "laze_pair" { name, value }
    }
    let kinds = [
        ("SCALAR", LAZE_SCALAR),
        ("STRING", LAZE_STRING),
        ("LIST_U8", LAZE_LIST_U8),
        ("VALUE", LAZE_VALUE),
        ("SINK", LAZE_SINK),
        ("VALUES", LAZE_VALUES),
        ("SOURCE", LAZE_SOURCE),
    ];
    let ends = [
        ("OK", LAZE_OK),
        ("FAILED", LAZE_FAILED),
        ("TOO_LARGE", LAZE_TOO_LARGE),
        ("COST_LIMIT", LAZE_COST_LIMIT),
        ("MEMORY_LIMIT", LAZE_MEMORY_LIMIT),
        ("BUSY", LAZE_BUSY),
        ("REFUSED", LAZE_REFUSED),
    ];
    let modes = [("TEXT", LAZE_TEXT), ("HTML", LAZE_HTML), ("CBOR_MAP", LAZE_CBOR_MAP), ("CBOR_ARRAY", LAZE_CBOR_ARRAY)];
    for (n, x) in kinds.into_iter().chain(ends).chain(modes) {
        c += &format!("_Static_assert(LAZE_{n} == {x}, \"{n}\");\n");
    }
    let file = std::env::temp_dir().join(format!("laze-header-{}.c", std::process::id()));
    std::fs::write(&file, c).unwrap();
    let cc = std::process::Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-fsyntax-only", "-I", env!("CARGO_MANIFEST_DIR")])
        .arg(&file)
        .output();
    std::fs::remove_file(&file).unwrap();
    let cc = cc.unwrap();
    assert!(cc.status.success(), "{}", String::from_utf8_lossy(&cc.stderr));
}
