
use crate::common::loader::{leak, package_of};
use super::{node, node_of, TNode, TRule};
use laze::cel::Lit;
use laze::formats::layout::{NodeBaseCase, NodeKind};
use laze::formats::meta::{SchemaRef, TypeCase, PACKAGE, TYPE_SCHEMA};
use laze::schemas::{check, Code, Error};
use laze::view::Arena;
use laze::Package;

const API: &str = r#"{
  "$schema": "laze:schema", "$package": "example:api",
  "stringMax32": { "$type": "string", "$rules": ["maxLength(32)"] },
  "resourcePath": {
    "$type": "string",
    "$rules": [{ "id": "resourcePath.segments", "expression": "this.matches('^[^/]+/[^/]+(/[^/]+/[^/]+)*$')" }]
  },
  "slug": { "$type": "rule", "of": ["string"], "expression": "this.matches('^[a-z]+$')" }
}"#;

const PB: &str = r#"{
  "$schema": "laze:schema", "$package": "example:pb",
  "field": {
    "$type": "record",
    "tag": "u32",
    "jsonName": { "$type": "option", "of": "string" }
  }
}"#;

const LIBRARY: &str = r#"{
  "$schema": "laze:schema", "$package": "example:library",
  "$use": { "api": "example:api", "pb": "example:pb" },
  "shelf": {
    "$type": "record",
    "name": "api.resourcePath",
    "title": "api.stringMax32",
    "parent": "api.resourcePath",
    "short": { "$type": "api.stringMax32", "$rules": ["api.slug", { "id": "short", "expression": "size(this) < 8" }] }
  }
}"#;

fn build(root: &str, docs: &[&str]) -> Result<Package<'static>, Error> {
    leak(root.as_bytes(), &texts(docs))
}

fn decl_names(l: Package<'_>) -> Vec<String> {
    let decls = l.linked().schema.declarations().entries();
    decls.iter().filter(|d| !matches!(d.value().case(), TypeCase::Rule(_))).map(|d| d.key().as_str().into()).collect()
}

#[test]
fn hash_leaves_out_docs() {
    const DOCUMENTED: &str = r#"{"$schema": "laze:schema", "$package": "example:case",
        "a": {"$type": "record", "$doc": "D", "x": {"$type": "u8", "$doc": "D"}, "y": {"$type": "e", "$doc": "D"}},
        "b": {"$type": "a", "$doc": "D"},
        "c": {"$type": "variant", "$doc": "D", "p": {"$type": "string", "$doc": "D"}, "q": null},
        "e": {"$type": "enum", "$doc": "D", "cases": ["one"]},
        "f": {"$type": "flags", "$doc": "D", "flags": ["one"]},
        "l": {"$type": "list", "$doc": "D", "of": {"$type": "option", "$doc": "D", "of": {"$type": "box", "$doc": "D", "of": {"$type": "u8", "$doc": "D"}}}},
        "m": {"$type": "map", "$doc": "D", "key": {"$type": "u8", "$doc": "D"}, "value": {"$type": "u8", "$doc": "D"}},
        "r": {"$type": "result", "$doc": "D", "ok": {"$type": "u8", "$doc": "D"}, "error": {"$type": "u8", "$doc": "D"}},
        "t": {"$type": "tuple", "$doc": "D", "items": [{"$type": "u8", "$doc": "D"}]}}"#;
    let plain = DOCUMENTED.replace(r#", "$doc": "D""#, "");
    assert!(!plain.contains("$doc"));
    let (with, without) = (model(DOCUMENTED), model(&plain));
    assert_eq!(with.linked().hash, without.linked().hash);
    assert_ne!(with.linked().schema.0.mem, without.linked().schema.0.mem);
    let ruled = model(&DOCUMENTED.replacen(r#""$doc": "D"}"#, r#""$doc": "D", "$rules": ["minimum(1)"]}"#, 1));
    assert_ne!(with.linked().hash, ruled.linked().hash);
}

#[test]
fn imports() {
    let lib = build(LIBRARY, &[API, PB]).unwrap();
    let (api, pb) = (lib.import(0), lib.import(1));
    lib.check().unwrap();
    let imports: Vec<_> = lib.linked().layout.imports().iter().map(|h| h.as_str()).collect();
    assert_eq!(imports, [api.linked().hash, pb.linked().hash]);
    assert_eq!((lib.linked().package(), api.linked().package(), pb.linked().package()), ("example:library", "example:api", "example:pb"));
    assert_eq!(decl_names(lib), ["shelf"]);
    let shelf = node(lib, "shelf");
    let field = |f: &str| shelf.field(f).ty;
    let link = |f: &str| node_of(field(f)).link;
    assert_eq!(link("name"), Some((0, "resourcePath".into())));
    assert_eq!(field("name"), field("parent"));
    assert_eq!(field("name").deref(), api.get("resourcePath").unwrap());
    assert_eq!(link("title"), Some((0, "stringMax32".into())));
    assert_eq!(node_of(field("title")).rules.len(), 0);
    let short = node_of(field("short"));
    assert_eq!((short.link, short.name.as_str()), (Some((0, "stringMax32".into())), ""));
    assert_eq!(short.rules.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["maxLength", "slug", "short"]);
    let stub = |n: laze::formats::layout::Node| matches!(n.base().map(|b| b.case()), Some(NodeBaseCase::Import(_)));
    assert_eq!(lib.linked().layout.types().iter().filter(|&n| stub(n)).count(), 2);
}

#[track_caller]
fn rejects(doc: &str, api: &str, pb: &str, package: &str, code: &str, pointer: &str) {
    let mut texts = vec![("example:api", api), ("example:pb", pb)];
    texts.retain(|(_, t)| !t.is_empty());
    let docs: Vec<_> = texts.iter().map(|(n, t)| (n.to_string(), t.as_bytes().to_vec())).collect();
    let e = leak(doc.as_bytes(), &docs).unwrap_err();
    assert_eq!((e.package.as_str(), e.code.name(), e.pointer.as_str()), (package, code, pointer), "{e}");
}

#[test]
fn errors() {
    let (lib, api) = ("example:library", "example:api");
    rejects(LIBRARY, &API.replace("maxLength(32)", "maxLength(-1)"), PB, api, "bad_arg", "/stringMax32/$rules/0");
    rejects(LIBRARY, API, "{", lib, "load", "/$use/pb");
    rejects(LIBRARY, "{}", PB, lib, "load", "/$use/api");
    rejects(&LIBRARY.replace("api.slug", "api.nope"), API, PB, lib, "unknown_rule", "/shelf/short/$rules/0");
    let slug = LIBRARY.replace(r#""title": "api.stringMax32""#, r#""title": "api.slug""#);
    rejects(&slug, API, PB, lib, "not_data", "/shelf/title");
    let cyclic = API.replace(r#""$package": "example:api","#, r#""$package": "example:api", "$use": { "lib": "example:library" },"#);
    rejects(LIBRARY, &cyclic, PB, api, "import_cycle", "/$use/lib");
    rejects(LIBRARY, "", PB, lib, "load", "/$use/api");
    rejects(LIBRARY, &API.replace("example:api", "example:pb"), PB, lib, "load", "/$use/api");
    let e = build(LIBRARY, &[]).unwrap_err();
    assert_eq!(e.to_string(), format!("load at \"{lib}#/$use/api\": example:api: no document"));
}

#[test]
fn expression_errors_say_why() {
    let why = |decls: &str| {
        let e = build(&doc(decls), &[]).unwrap_err();
        assert_eq!(e.code, Code::BadExpression);
        (e.pointer, e.message)
    };
    let rule = r#""r":{"$type":"rule","of":["string"],"params":{"s":"string"},"expression":"this + s"}"#;
    assert_eq!(why(rule), ("/r/expression".into(), "0: expression is string, not bool".into()));
    let (at, message) = why(r#""t":{"$type":"string","$rules":["pattern('(')"]}"#);
    assert_eq!(at, "/t/$rules/0");
    assert!(message.contains("error parsing regexp"), "{message}");
}

#[test]
fn packages() {
    let api = |name: &str| package("api", "").replace("example:api", name);
    let main = |name: &str| doc(&format!(r#""$use":{{"api":"{name}"}}"#));
    let at = |package: &str, code: &str, pointer: &str| Err((package.to_string(), code.to_string(), pointer.to_string()));
    for (main, imported, want) in [
        (main("example:api"), api("example:api"), Ok(())),
        (main("example:api"), api("example:api@1.2.0"), Ok(())),
        (main("example:api@1.2.0"), api("example:api@1.2.0"), Ok(())),
        (main("example:api@1.2.0"), api("example:api@1.3.0"), at("example:case", "load", "/$use/api")),
        (main("example:api@1.2.0"), api("example:api"), at("example:case", "load", "/$use/api")),
        (main("example:api"), api("example:other"), at("example:case", "load", "/$use/api")),
        (main("example:api"), api("laze:schema"), at("example:case", "load", "/$use/api")),
        (main("laze:schema"), String::new(), Ok(())),
        (main("Example:api"), String::new(), at("example:case", "package", "/$use/api")),
        (main("example:api@1.2"), String::new(), at("example:case", "package", "/$use/api")),
        (main("example:api@01.2.0"), String::new(), at("example:case", "package", "/$use/api")),
        (main("example:api@1.2.1234567890"), String::new(), at("example:case", "package", "/$use/api")),
        (main("example:api_v2"), String::new(), at("example:case", "package", "/$use/api")),
        (main("api"), String::new(), at("example:case", "package", "/$use/api")),
    ] {
        let name = main.split("\"api\":\"").nth(1).unwrap().split('"').next().unwrap();
        let texts = [(name.to_string(), imported.clone().into_bytes())];
        let got = leak(main.as_bytes(), &texts).map(|_| ()).map_err(|e| (e.package, e.code.name().into(), e.pointer));
        assert_eq!(got, want, "{main} using {imported}");
    }
    let e = build(&doc("").replace("example:case", "example:Case"), &[]).unwrap_err();
    assert_eq!((e.code.name(), e.pointer.as_str()), ("package", "/$package"));
    let meta = doc("").replace("example:case", "laze:schema");
    let mut a = Arena::new();
    let doc = laze::json::decode(TYPE_SCHEMA, meta.as_bytes(), &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let checked = check(a.get(doc));
    let e = checked.error().unwrap();
    assert_eq!((e.code, e.pointer.as_str()), (Code::MetaPackage, "/$package"));
}

#[test]
fn pointers() {
    for (decls, code, pointer) in [
        (r#""a":{"$type":"record","b":{"$type":"list","of":"nope"}}"#, "unknown_type", "/a/b/of"),
        (
            r#""a":{"$type":"record","b":{"$type":"string","$rules":["required","maxLength(1, 2)"]}}"#,
            "arg_count",
            "/a/b/$rules/1",
        ),
        (
            r#""a":{"$type":"variant","$json":{"tag":"t","fallback":"z"},"b":null}"#,
            "variant.fallback",
            "/a",
        ),
        (
            r#""a":{"$type":"tuple","items":["u8",{"$type":"u8","$json":{"name":"x"}}]}"#,
            "json_position",
            "/a/items/1/$json/name",
        ),
        (r#""a":{"$type":"enum","cases":["x","x"]}"#, "duplicate_name", "/a/cases/1"),
        (r#""a/b":"u8""#, "pattern", "/a~1b"),
        (r#""a":{"$type":"record","n":"a"}"#, "cycle", "/a"),
        (r#""a":{"$type":"record","n":{"$type":"box","of":"a"}}"#, "uninhabited", "/a"),
        (r#""a":{"$type":"record","b":{"$type":"string","$json":{"name":"..."}}}"#, "rest_type", "/a/b"),
        (r#""a":{"$type":"string","$rules":["minimum(1)"]}"#, "no_overload", "/a/$rules/0"),
        (r#""a":{"$type":"string","$rules":["pattern(1)"]}"#, "bad_arg", "/a/$rules/0"),
        (r#""a":{"$type":"string","$rules":["pattern 'x'"]}"#, "bad_call", "/a/$rules/0"),
        (r#""a":{"$type":"string","$rules":["b"]},"b":"u8""#, "not_rule", "/a/$rules/0"),
        (
            r#""r":{"$type":"rule","of":["u8"],"expression":"true","overloads":[{"of":["s8"],"expression":"true"}]}"#,
            "rule.form",
            "/r",
        ),
        (
            r#""r":{"$type":"rule","params":{"size":"u8"},"of":["u8"],"expression":"true"}"#,
            "paramName",
            "/r/params/size",
        ),
        (r#""required":"u8""#, "schema.coreRuleName", ""),
        (r#""a":{"$type":"func"}"#, "declType", "/a"),
        (r#""$use":{"x":"x.json"}"#, "package", "/$use/x"),
        (r#""$use":{"x":""}"#, "package", "/$use/x"),
    ] {
        let e = build(&doc(decls), &[]).unwrap_err();
        assert_eq!((e.package.as_str(), e.code.name(), e.pointer.as_str()), ("example:case", code, pointer), "{decls}");
    }
}

#[test]
fn meta_rule_messages() {
    for (decls, message) in [
        (r#""R":"u8""#, "does not match the pattern"),
        (r#""$use":{"x":"x.json"}"#, "not a package name"),
        (r#""a":"u8","b":{"$type":"list","of":"a","len":0}"#, "len is 0"),
    ] {
        let e = build(&doc(decls), &[]).unwrap_err();
        assert_eq!(e.message, message, "{decls}");
    }
}

fn doc(decls: &str) -> String {
    package("case", decls)
}

fn package(name: &str, decls: &str) -> String {
    let sep = if decls.is_empty() { "" } else { "," };
    format!(r#"{{"$schema":"laze:schema","$package":"example:{name}"{sep}{decls}}}"#)
}

fn model(d: &str) -> Package<'static> {
    build(d, &[]).unwrap_or_else(|e| panic!("{e}: {d}"))
}

#[track_caller]
fn reject(name: &str, d: &[u8], docs: &[&str]) {
    assert!(leak(d, &texts(docs)).is_err(), "{name}: accepted {}", String::from_utf8_lossy(d));
}

fn lookup(l: Package<'static>, name: &str) -> u32 {
    l.get(name).unwrap_or_else(|| panic!("no type {name}")).index
}

fn size_align(expr: &str) -> (u32, u32) {
    let t = node(model(&doc(&format!(r#""t":{expr}"#))), "t");
    (t.size, t.align)
}

#[test]
fn base_case() {
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../conformance/gen/basecase/schema.json")).unwrap();
    let m = model(std::str::from_utf8(&data).unwrap());
    for (name, size, align) in [("status", 12, 4), ("profile", 40, 8), ("employee", 48, 8)] {
        let t = node(m, name);
        assert_eq!((t.size, t.align), (size, align), "{name}");
    }
    let name = node_of(node(m, "profile").fields[1].ty);
    assert_eq!((name.kind, name.rules.len()), (NodeKind::String, 2));
    assert_eq!(node(m, "employee").rules[0].id, "manager.not_self");
}

#[test]
fn layouts() {
    let tree = r#"{"$type":"record","key":"u32",
        "left":{"$type":"option","of":{"$type":"box","of":"t"}},
        "right":{"$type":"option","of":{"$type":"box","of":"t"}}}"#;
    assert_eq!(size_align(tree), (20, 4));
    let json = r#"{"$type":"variant","null":null,"num":"f64","arr":{"$type":"list","of":"t"}}"#;
    assert_eq!(size_align(json), (16, 8));
    assert_eq!(size_align(r#"{"$type":"list","of":"u16","len":3}"#), (6, 2));
    assert_eq!(size_align(r#"{"$type":"map","key":"string","value":"u64"}"#), (8, 4));
    assert_eq!(size_align(r#"{"$type":"result","error":"u8"}"#), (2, 1));
    assert_eq!(size_align(r#"{"$type":"flags","flags":["a","b","c","d","e","f","g","h","i"]}"#), (2, 2));
    for (cases, size) in [(256, 1), (257, 2), (65536, 2)] {
        let labels: Vec<String> = (0..cases).map(|i| format!("\"e{i}\"")).collect();
        let e = format!(r#"{{"$type":"enum","cases":[{}]}}"#, labels.join(","));
        assert_eq!(size_align(&e).0, size, "{cases} cases");
    }
    let labels: Vec<String> = (0..65537).map(|i| format!("\"e{i}\"")).collect();
    let d = doc(&format!(r#""t":{{"$type":"enum","cases":[{}]}}"#, labels.join(",")));
    let e = build(&d, &[]).unwrap_err();
    assert_eq!((e.code, e.pointer.as_str()), (Code::TooLarge, "/t"), "2^16 + 1 names");
}

#[test]
fn shared_primitives() {
    let m = model(&doc(
        r#""a":"u8","b":{"$type":"u8"},"c":{"$type":"u8","$rules":[]},"d":"c","e":{"$type":"tuple","items":["u8","a","u8"]}"#,
    ));
    let [a, b, c, d, e] = ["a", "b", "c", "d", "e"].map(|n| lookup(m, n));
    assert_eq!([a, b, c, d, e], [0, 1, 2, 3, 4]);
    assert_eq!(m.get("d").unwrap().deref().index, c);
    assert_eq!((node(m, "c").name.as_str(), node(m, "a").kind), ("c", NodeKind::U8));
    let fields: Vec<u32> = node(m, "e").fields.iter().map(|f| f.ty.index).collect();
    assert_eq!(fields[1], a);
    assert_eq!(fields[0], fields[2]);
    assert!(fields[0] > e, "e's fields {fields:?}");
}

#[test]
fn alias_through_object() {
    let m = model(&doc(r#""a":"r","r":{"$type":"list","of":"a"}"#));
    assert_eq!(m.get("a").unwrap().deref(), m.get("r").unwrap().deref());
}

#[test]
fn deep_nesting() {
    let d = doc(&format!(
        r#""b":{{"$type":"u8","$rules":[{{"id":"\"[{{","expression":"'{}' != ''"}}]}}"#,
        "[{".repeat(100)
    ));
    model(&d);
    for (open, close, k) in [
        (r#"{"$type":"tuple","items":["#, "]}", 19),
        (r#"{"$type":"record","f":"#, "}", 14),
        (r#"{"$type":"variant","c":"#, "}", 14),
        (r#"{"$type":"map","key":"u8","value":"#, "}", 29),
        (r#"{"$type":"result","ok":"#, "}", 29),
        (r#"{"$type":"list","of":"#, "}", 29),
        (r#"{"$type":"box","of":"#, "}", 29),
    ] {
        let nest = |k: usize| doc(&format!(r#""a":{}"u8"{}"#, open.repeat(k), close.repeat(k)));
        let file = model(&nest(k)).linked().schema.0.mem;
        laze::formats::bundle::Compiled::open(file, &mut Arena::new()).unwrap_or_else(|e| panic!("{open}: {e:?}"));
        let e = build(&nest(k + 1), &[]).unwrap_err();
        assert_eq!(e.code, Code::Json(laze::json::Code::DepthLimit), "{open}");
        assert!(e.pointer.starts_with("/a/"), "{open}: {}", e.pointer);
        assert!(e.to_string().ends_with(": a schema is at most 63 levels deep, so declare an inner type by name"));
    }
    let tuples = r#"{"$type":"tuple","items":["#.repeat(19);
    model(&doc(&format!(r#""a":{tuples}{{"$type":"u8"}}{}"#, "]}".repeat(19))));
}

#[test]
fn long_chain() {
    let n = 50_000;
    let decls: Vec<String> = (0..n).map(|i| format!(r#""t{i}":{{"$type":"record","f":"t{}"}}"#, i + 1)).collect();
    let e = build(&doc(&format!(r#"{},"t{n}":"u8""#, decls.join(","))), &[]).unwrap_err();
    assert_eq!((e.code, e.pointer.as_str()), (Code::Uninhabited, "/t0"));
}

#[test]
fn refinement_depth() {
    let chain = |n: usize, end: &str| {
        let decls: String = (0..n).map(|i| format!(r#""a{i}":"r{i}","r{i}":{{"$type":"a{}","$rules":["minLength({i})"]}},"#, i + 1)).collect();
        format!(r#"{decls}"a{n}":"{end}""#)
    };
    let m = model(&doc(&chain(64, "string")));
    assert_eq!(m.get("a0").unwrap().deref(), m.get("a64").unwrap().deref());
    let pointer = |n, end| {
        let d = doc(&format!(r#""$use":{{"x":"example:x"}},"b":"a0",{}"#, chain(n, end)));
        build(&d, &[&package("x", &chain(24, "string"))]).map(|_| ()).map_err(|e| (e.code, e.pointer))
    };
    assert_eq!(pointer(40, "x.a0"), Ok(()));
    let fails = |at: &str| Err((Code::RefinementDepth, at.into()));
    assert_eq!(pointer(41, "x.a0"), fails("/a0"));
    assert_eq!(pointer(65, "string"), fails("/a0"));
}

#[test]
fn names() {
    for n in ["a", "aB", "httpServer", "a1B2", "stringMax32", "u8x", "funcs", "interfaceName"] {
        model(&doc(&format!(r#""{n}":"u8""#)));
    }
    for n in ["A", "aBC", "HTTPServer", "1a", "a-b", "a_b", "a b", "é", "名前", "get-book", "func", "interface", "world", "trusted", "sink"] {
        reject(n, doc(&format!(r#""{n}":"u8""#)).as_bytes(), &[]);
    }
    for d in [
        r#""a":{"$type":"record","given_name":"u8"}"#,
        r#""a":{"$type":"variant","Active":null}"#,
        r#""a":{"$type":"enum","cases":["not-found"]}"#,
        r#""a":{"$type":"flags","flags":["READ"]}"#,
        r#""$use":{"my-api":"example:api"}"#,
    ] {
        reject(d, doc(d).as_bytes(), &[&package("api", "")]);
    }
}

#[test]
fn type_errors() {
    let flags33: Vec<String> = (0..33).map(|i| format!("\"f{i}\"")).collect();
    let flags33 = doc(&format!(r#""a":{{"$type":"flags","flags":[{}]}}"#, flags33.join(",")));
    for (name, d) in [
        ("inline cycle", doc(r#""n":{"$type":"record","c":{"$type":"option","of":"n"}}"#)),
        ("uninhabited box", doc(r#""n":{"$type":"record","c":{"$type":"box","of":"n"}}"#)),
        ("unknown name", doc(r#""a":"b""#)),
        ("alias loop", doc(r#""a":"b","b":"a""#)),
        ("self alias", doc(r#""a":"a""#)),
        ("unknown reference", doc(r#""a":{"$type":"own"}"#)),
        ("kind name", doc(r#""list":"u8""#)),
        ("dotted name", doc(r#""a":{"$type":"record","b":"u8","c.d":"u8"}"#)),
        ("dotted reference", doc(r#""a":"x.b""#)),
        ("func kind", doc(r#""f":{"$type":"func"}"#)),
        ("interface member rule", doc(r#""i":{"$type":"interface","g":{"$type":"rule","of":["u8"],"expression":"true"}}"#)),
        ("refinement loop", doc(r#""a":{"$type":"b","$rules":[]},"b":{"$type":"a","$rules":[]}"#)),
        ("dotted key in inner position", doc(r#""a":{"$type":"list","of":{"$type":"u8","x.y":1}}"#)),
        ("root $type", doc(r#""$type":"laze:schema""#)),
        ("repeated $schema", doc(r#""$schema":"laze:schema","$package":"example:case""#)),
        ("dotted enum case", doc(r#""a":{"$type":"enum","cases":["x.y"]}"#)),
        ("dollar flag", doc(r#""a":{"$type":"flags","flags":["$x"]}"#)),
        ("unknown key", doc(r#""a":{"$type":"string","len":4}"#)),
        ("rules without $", doc(r#""a":{"$type":"u8","rules":[]}"#)),
        ("rule without id", doc(r#""a":{"$type":"u8","$rules":[{"expression":"true"}]}"#)),
        ("rule without expression", doc(r#""a":{"$type":"u8","$rules":[{"id":"x"}]}"#)),
        (
            "duplicate rule id",
            doc(r#""a":{"$type":"u8","$rules":[{"id":"x","expression":"true"},{"id":"x","expression":"true"}]}"#),
        ),
        ("unknown rule key", doc(r#""a":{"$type":"u8","$rules":[{"id":"x","expression":"true","level":1}]}"#)),
        ("rule key case", doc(r#""a":{"$type":"u8","$rules":[{"ID":"x","expression":"true"}]}"#)),
        ("empty record", doc(r#""a":{"$type":"record"}"#)),
        ("duplicate field", doc(r#""a":{"$type":"record","x":"u8","x":"u8"}"#)),
        ("duplicate type", doc(r#""a":"u8","a":"u16""#)),
        ("empty variant", doc(r#""a":{"$type":"variant"}"#)),
        ("duplicate case", doc(r#""a":{"$type":"variant","x":null,"x":"u8"}"#)),
        ("reserved field name", doc(r#""a":{"$type":"record","$x":"u8"}"#)),
        ("no kind", doc(r#""a":{"of":"u8"}"#)),
        ("old format", r#"{"types":{"a":"u8"}}"#.into()),
        ("wrong $schema", r#"{"$schema":"example:other","$package":"example:case","a":"u8"}"#.into()),
        ("no $schema", r#"{"a":"u8"}"#.into()),
        ("bad package", doc(r#""$package":1"#)),
        ("no package", r#"{"$schema":"laze:schema","a":"u8"}"#.into()),
        ("trailing data", doc(r#""a":"u8""#) + "{}"),
        ("too many flags", flags33),
        ("float map key", doc(r#""a":{"$type":"map","key":"f64","value":"u8"}"#)),
        ("too large", doc(r#""a":{"$type":"list","of":"u64","len":33554432}"#)),
        ("shadows primitive", doc(r#""u8":{"$type":"u16"}"#)),
        ("empty name", doc(r#""":"u8""#)),
        ("null alias", doc(r#""a":null"#)),
        ("null field", doc(r#""a":{"$type":"record","x":null}"#)),
        ("null item", doc(r#""a":{"$type":"tuple","items":["u8",null]}"#)),
        ("null cases", doc(r#""a":{"$type":"enum","cases":null}"#)),
        ("null case label", doc(r#""a":{"$type":"enum","cases":["x",null]}"#)),
        ("zero len", doc(r#""a":{"$type":"list","of":"u8","len":0}"#)),
        ("float len", doc(r#""a":{"$type":"list","of":"u8","len":1.0}"#)),
        ("exponent len", doc(r#""a":{"$type":"list","of":"u8","len":1e1}"#)),
        ("huge len", doc(r#""a":{"$type":"list","of":"u8","len":4294967296}"#)),
        ("missing items", doc(r#""a":{"$type":"tuple"}"#)),
    ] {
        reject(name, d.as_bytes(), &[]);
    }
    reject("utf-8", &[doc(r#""a":"#).as_bytes(), b"\"\xff\"}"].concat(), &[]);
}

const IS: &str = r#""is":{"$type":"rule","id":"is.it","params":{"b":"bool","n":"s8","u":"u64","x":"f32","s":"string"},
    "overloads":[{"of":["string"],"expression":"b"},{"of":["u8","list"],"expression":"!b"}]}"#;

fn rules(decls: &str, name: &str) -> Vec<TRule> {
    node(model(&doc(decls)), name).rules
}

fn rule(id: &str, message: &str, expression: &str, args: Vec<(&str, Lit)>) -> TRule {
    let args = args.into_iter().map(|(n, v)| (n.into(), v)).collect();
    TRule { id: id.into(), message: message.into(), expression: expression.into(), args }
}

#[test]
fn rule_calls() {
    use Lit::*;
    let s = |v: &str| String(v.into());
    assert_eq!(
        rules(r#""a":{"$type":"string","$rules":["required","required","maxLength(3)","pattern(r'^\\d')"]}"#, "a"),
        [
            rule("required", "value is required", "size(this) > 0", vec![]),
            rule("required", "value is required", "size(this) > 0", vec![]),
            rule("maxLength", "too long", "uint(size(this)) <= n", vec![("n", Uint(3))]),
            rule("pattern", "does not match the pattern", "this.matches(re)", vec![("re", s(r"^\d"))]),
        ]
    );
    assert_eq!(
        rules(r#""a":{"$type":"u8","$rules":["required","minimum(-1)","maximum(2.5)","minimum(0x3)"]}"#, "a"),
        [
            rule("required", "value is required", "this != 0u", vec![]),
            rule("minimum", "too small", "this >= n", vec![("n", Double(-1.0))]),
            rule("maximum", "too large", "this <= n", vec![("n", Double(2.5))]),
            rule("minimum", "too small", "this >= n", vec![("n", Double(3.0))]),
        ]
    );
    assert_eq!(
        rules(r#""a":{"$type":"option","of":"bool","$rules":["required"]}"#, "a"),
        [rule("required", "value is required", "this.hasValue()", vec![])]
    );

    let decls = format!(
        r#"{IS},"a":{{"$type":"string","$rules":["is(true, -128, 18446744073709551615u, 0.1, '''x''')"]}},
        "b":{{"$type":"list","of":"u8","$rules":["is(false,-1u,0x10,\n- 1 , \"\")", {{"id":"is.it","expression":"true"}}]}},
        "c":{{"$type":"a","$rules":["is(true, 127u, 0, 1, r'')"]}}"#
    );
    let args = |b, n, u, x, v: &str| vec![("b", Bool(b)), ("n", Int(n)), ("u", Uint(u)), ("x", Double(x)), ("s", s(v))];
    let m = model(&doc(&decls));
    assert_eq!(node(m, "a").rules, [rule("is.it", "", "b", args(true, -128, u64::MAX, 0.1f32 as f64, "x"))]);
    assert_eq!(node(m, "b").rules[0], rule("is.it", "", "!b", args(false, -1, 16, -1.0, "")));
    assert_eq!(node(m, "c").rules[1], rule("is.it", "", "b", args(true, 127, 0, 1.0, "")));

    let api = package("api", r#""slug":{"$type":"rule","message":"bad slug","of":["string"],"expression":"size(this) < 9"}"#);
    let main = doc(r#""$use":{"api":"example:api"},"a":{"$type":"string","$rules":["api.slug"]}"#);
    let m = build(&main, &[&api]).unwrap();
    assert_eq!(node(m, "a").rules, [rule("slug", "bad slug", "size(this) < 9", vec![])]);
}

#[test]
fn null_options() {
    let m = model(&doc(r#""a":{"$type":"u8","$rules":null},"b":{"$type":"list","of":"u8","len":null},
        "c":{"$type":"result","ok":null},"d":{"$type":"u8","$rules":[{"id":"x","message":null,"expression":"true"}]},
        "r":{"$type":"rule","message":null,"of":["u8"],"expression":"true"}"#));
    assert_eq!(node(m, "a").rules.len(), 0);
    assert_eq!(node(m, "b").len, 0);
    assert_eq!(node(m, "c").cases[0].ty, None);
    assert_eq!(node(m, "d").rules[0].message, "");
}

fn json(n: TNode) -> (String, bool, Option<u32>, bool, bool) {
    let j = n.json;
    (j.tag, j.shorthand, j.fallback, j.untagged, j.entries)
}

fn keys(n: TNode) -> Vec<String> {
    n.fields.into_iter().map(|f| f.key).collect()
}

#[test]
fn json_options() {
    let m = model(&doc(r#""tv":{"$type":"variant","$json":{"tag":"kind","shorthand":true,"fallback":"other"},
        "a":"pa","b":null,"other":"po"},
        "pa":{"$type":"record","x":"u8"},
        "po":{"$type":"record","k":{"$type":"string","$json":{"name":"kind"}},"r":{"$type":"m","$json":{"name":"..."}}},
        "m":{"$type":"map","key":"string","value":"u8"},
        "uv":{"$type":"variant","$json":{"untagged":true,"shorthand":false},"n":null,"s":"string","l":{"$type":"list","of":"u8"},"o":"es"},
        "es":{"$type":"list","of":"pair","$json":{"entries":true}},
        "pair":{"$type":"record","k":"string","v":{"$type":"box","of":"u8"}},
        "r":{"$type":"record","a":{"$type":"u8","$json":{}},"b":{"$type":"es","$json":{"name":"..."}},"c":{"$type":"option","of":"u8","$json":{"name":"$c"}}},
        "rv":{"$type":"tv","$rules":[]},
        "plain":{"$type":"variant","$json":{},"a":null},
        "alias":{"$type":"tv","$json":{}},
        "boxed":{"$type":"record","f":{"$type":"box","of":"m","$json":{"name":"..."}}}"#));
    let none = (String::new(), false, None, false, false);
    assert_eq!(json(node(m, "tv")), ("kind".into(), true, Some(2), false, false));
    assert_eq!(json(node(m, "rv")), json(node(m, "tv")));
    assert_eq!(m.get("alias").unwrap().deref(), m.get("tv").unwrap().deref());
    assert_eq!(json(node(m, "uv")), (String::new(), false, None, true, false));
    assert_eq!(json(node(m, "es")), (String::new(), false, None, false, true));
    assert_eq!(json(node(m, "plain")), none);
    assert_eq!(keys(node(m, "po")), ["kind", "..."]);
    assert_eq!(keys(node(m, "r")), ["a", "...", "$c"]);
    assert_eq!(keys(node(m, "boxed")), ["..."]);

    let m = model(&doc(r#""tv":{"$type":"variant","$json":{"tag":"t","untagged":false},"a":"pa","b":null},
        "pa":{"$type":"record","x":"u8"},
        "uv":{"$type":"variant","$json":{"untagged":true},"b":"bool","o":{"$type":"box","of":"m"}},
        "l":{"$type":"list","of":"u8","len":2,"$json":{"entries":false}},
        "m":{"$type":"map","key":"string","value":"u8"},
        "r":{"$type":"record","d":"u8","u":{"$type":"m","$json":{"name":"..."}}}"#));
    assert_eq!(json(node(m, "tv")), ("t".into(), false, None, false, false));
    assert!(node(m, "uv").json.untagged && !node(m, "l").json.entries);
    assert_eq!(keys(node(m, "r")), ["d", "..."]);
}

#[test]
fn json_errors() {
    let tagged = |cases: &str| {
        doc(&format!(r#""v":{{"$type":"variant","$json":{{"tag":"t","fallback":"f"}},{cases}}},"s":"string""#))
    };
    let untagged = |cases: &str| doc(&format!(r#""v":{{"$type":"variant","$json":{{"untagged":true}},{cases}}}"#));
    let entries = |of: &str| doc(&format!(r#""l":{{"$type":"list","of":{of},"$json":{{"entries":true}}}}"#));
    let rest = |ty: &str| doc(&format!(r#""r":{{"$type":"record","x":{{"$type":{ty},"$json":{{"name":"..."}}}}}}"#));
    let m = r#","m":{"$type":"map","key":"string","value":"u8"}"#;
    for (name, d) in [
        ("not an object", doc(r#""a":{"$type":"u8","$json":true}"#)),
        ("unknown option", doc(r#""a":{"$type":"u8","$json":{"x":1}}"#)),
        ("tag on record", doc(r#""a":{"$type":"record","f":"u8","$json":{"tag":"t"}}"#)),
        ("entries on variant", doc(r#""a":{"$type":"variant","x":null,"$json":{"entries":true}}"#)),
        ("tag on list", doc(r#""a":{"$type":"list","of":"u8","$json":{"tag":"t"}}"#)),
        ("tag on reference", doc(r#""a":{"$type":"variant","x":null},"b":{"$type":"a","$json":{"tag":"t"}}"#)),
        ("name on declaration", doc(r#""a":{"$type":"u8","$json":{"name":"x"}}"#)),
        ("rest on declaration", doc(r#""a":{"$type":"string","$json":{"name":"..."}}"#)),
        ("name on reference declaration", doc(r#""a":"u8","b":{"$type":"a","$json":{"name":"x"}}"#)),
        ("rest on case", doc(r#""a":{"$type":"variant","x":{"$type":"u8","$json":{"name":"..."}}}"#)),
        ("name on of", doc(r#""a":{"$type":"list","of":{"$type":"u8","$json":{"name":"y"}}}"#)),
        ("name on tuple item", doc(r#""a":{"$type":"tuple","items":[{"$type":"u8","$json":{"name":"y"}}]}"#)),
        ("tag on field", doc(r#""a":{"$type":"record","v":{"$type":"variant","x":null,"$json":{"tag":"t"}}}"#)),
        ("entries on field", doc(r#""a":{"$type":"record","v":{"$type":"list","of":"u8","$json":{"entries":true}}}"#)),
        (
            "untagged on case",
            doc(r#""a":{"$type":"variant","x":{"$type":"variant","y":null,"$json":{"untagged":true}}}"#),
        ),
        ("untagged on of", doc(r#""a":{"$type":"list","of":{"$type":"variant","y":null,"$json":{"untagged":true}}}"#)),
        ("name on map key", doc(r#""a":{"$type":"map","key":{"$type":"string","$json":{"name":"y"}},"value":"u8"}"#)),
        (
            "rest on map value",
            doc(r#""a":{"$type":"map","key":"string","value":{"$type":"u8","$json":{"name":"..."}}}"#),
        ),
        ("empty tag", doc(r#""a":{"$type":"variant","x":null,"$json":{"tag":""}}"#)),
        ("json on root", doc(r#""$json":{}"#)),
        ("unknown json option", doc(r#""a":{"$type":"record","x":{"$type":"u8","$json":{"rest":"all"}}}"#)),
        ("base64 on field", doc(r#""a":{"$type":"record","x":{"$type":"list","of":"u8","$json":{"base64":"std"}}}"#)),
        ("empty name", doc(r#""a":{"$type":"record","x":{"$type":"u8","$json":{"name":""}}}"#)),
        ("bool not bool", doc(r#""a":{"$type":"variant","x":null,"$json":{"untagged":1}}"#)),
        ("shorthand without tag", doc(r#""a":{"$type":"variant","x":null,"$json":{"shorthand":true}}"#)),
        ("fallback without tag", doc(r#""a":{"$type":"variant","x":null,"$json":{"fallback":"x"}}"#)),
        ("untagged with tag", doc(r#""a":{"$type":"variant","x":null,"$json":{"tag":"t","untagged":true}}"#)),
        ("entries with len", entries(r#""u8","len":2"#)),
        ("fallback not a case", doc(r#""a":{"$type":"variant","x":null,"$json":{"tag":"t","fallback":"y"}}"#)),
        ("same JSON name", doc(r#""a":{"$type":"record","x":"u8","y":{"$type":"u8","$json":{"name":"x"}}}"#)),
        (
            "same JSON name, renamed",
            doc(
                r#""a":{"$type":"record","x":{"$type":"u8","$json":{"name":"z"}},"y":{"$type":"u8","$json":{"name":"z"}}}"#,
            ),
        ),
        (
            "two rests",
            doc(
                r#""a":{"$type":"record","x":{"$type":"m","$json":{"name":"..."}},"y":{"$type":"m","$json":{"name":"..."}}}"#,
            ) + m,
        ),
        ("rest as a tag", doc(r#""a":{"$type":"variant","x":null,"$json":{"tag":"..."}}"#)),
        ("rest option", rest(r#""option","of":{"$type":"map","key":"string","value":"u8"}"#)),
        ("rest u8", rest(r#""u8""#)),
        ("rest char map", rest(r#""map","key":"char","value":"u8""#)),
        ("rest plain list", rest(r#""list","of":"u8""#)),
        ("tagged scalar case", tagged(r#""a":"u8","f":{"$type":"record","t":"s"}"#)),
        ("tagged case with tag", tagged(r#""a":{"$type":"record","t":"u8"},"f":{"$type":"record","t":"s"}"#)),
        (
            "tagged case with renamed tag",
            tagged(r#""a":{"$type":"record","x":{"$type":"u8","$json":{"name":"t"}}},"f":{"$type":"record","t":"s"}"#),
        ),
        ("fallback without tag field", tagged(r#""a":null,"f":{"$type":"record","x":"s"}"#)),
        ("fallback tag not string", tagged(r#""a":null,"f":{"$type":"record","t":"u8"}"#)),
        ("fallback without payload", tagged(r#""a":null,"f":null"#)),
        (
            "tagged referenced case",
            doc(r#""v":{"$type":"variant","$json":{"tag":"t"},"a":"p"},"p":{"$type":"record","t":"u8"}"#),
        ),
        ("untagged tuple", untagged(r#""a":{"$type":"tuple","items":["u8"]}"#)),
        ("untagged option", untagged(r#""a":{"$type":"option","of":"u8"}"#)),
        ("untagged flags", untagged(r#""a":{"$type":"flags","flags":["x"]}"#)),
        ("untagged variant", untagged(r#""a":{"$type":"variant","x":null}"#)),
        ("untagged result", untagged(r#""a":{"$type":"result","ok":"u8"}"#)),
        ("untagged two bools", untagged(r#""a":"bool","b":"bool""#)),
        (
            "untagged boxed object",
            untagged(
                r#""a":{"$type":"box","of":{"$type":"map","key":"u8","value":"u8"}},"b":{"$type":"record","x":"u8"}"#,
            ),
        ),
        ("untagged two numbers", untagged(r#""a":"u8","b":"f64""#)),
        ("untagged two strings", untagged(r#""a":"char","b":{"$type":"enum","cases":["x"]}"#)),
        ("untagged two nulls", untagged(r#""a":null,"b":null"#)),
        (
            "untagged two objects",
            untagged(r#""a":{"$type":"record","x":"u8"},"b":{"$type":"map","key":"u8","value":"u8"}"#),
        ),
        ("entries of u8", entries(r#""u8""#)),
        ("entries of three fields", entries(r#"{"$type":"record","a":"string","b":"u8","c":"u8"}"#)),
        ("entries key not string", entries(r#"{"$type":"record","a":"u8","b":"u8"}"#)),
        ("entries field json", entries(r#"{"$type":"record","a":"string","b":{"$type":"u8","$json":{"name":"c"}}}"#)),
        (
            "entries rest field",
            entries(
                r#"{"$type":"record","a":"string","b":{"$type":"map","key":"string","value":"u8","$json":{"name":"..."}}}"#,
            ),
        ),
    ] {
        reject(name, d.as_bytes(), &[]);
    }
}

#[test]
fn meta_model() {
    let te = node(PACKAGE, "type");
    let reference = te.cases.iter().position(|c| c.name == "reference").map(|i| i as u32);
    assert_eq!(json(te), ("$type".into(), true, reference, false, false));
    assert!(node(PACKAGE, "recordFields").json.entries);
    let decls = node(PACKAGE, "schema");
    let decls = decls.field("declarations");
    assert_eq!((decls.key.as_str(), decls.rest), (laze::expr::JSON_REST, true));
    assert_eq!(PACKAGE.get("required"), None);
    assert_eq!(node(PACKAGE, "name").rules[0].args[0].0, "re");
}

const BOOKSTORE: &str = r#"{
  "$schema": "laze:schema", "$package": "example:case",
  "author": {
    "$type": "record",
    "givenName": "string",
    "familyName": "string"
  },
  "book": {
    "$type": "record",
    "path": "string",
    "isbn": {
      "$type": "list",
      "of": "string",
      "$rules": [
        { "id": "isbn.required", "message": "a book needs an ISBN", "expression": "size(this) > 0" }
      ]
    },
    "price": {
      "$type": "s32",
      "$rules": [
        { "id": "price.non_negative", "message": "price must not be negative", "expression": "this >= 0" }
      ]
    },
    "published": "bool",
    "edition": "s32",
    "author": { "$type": "list", "of": "author" }
  },
  "getBookRequest": {
    "$type": "record",
    "path": {
      "$type": "string",
      "$rules": [
        {
          "id": "path.pattern",
          "message": "path must be publishers/{publisher_id}/books/{book_id}",
          "expression": "this.startsWith('publishers/') && this.contains('/books/')"
        }
      ]
    }
  },
  "code": { "$type": "enum", "cases": ["notFound", "permissionDenied", "internal"] },
  "error": {
    "$type": "record",
    "code": "code",
    "message": "string"
  }
}"#;

#[test]
fn bookstore() {
    let m = model(BOOKSTORE);
    assert_eq!(decl_names(m), ["author", "book", "code", "error", "getBookRequest"]);
    let book = node(m, "book");
    assert_eq!(node_of(book.field("author").ty).kind, NodeKind::List);
    assert_eq!(node_of(book.field("price").ty).rules[0].id, "price.non_negative");
}

fn chain_doc(i: usize, to: &[usize]) -> String {
    let uses: Vec<String> = to.iter().map(|j| format!(r#""s{j}":"example:s{j}""#)).collect();
    let t = to.first().map_or("\"u8\"".to_string(), |j| format!(r#"{{"$type":"list","of":"s{j}.t"}}"#));
    package(&format!("s{i}"), &format!(r#""$use":{{{}}},"t":{t}"#, uses.join(",")))
}

fn build_all(docs: &[String]) -> Result<Package<'static>, Error> {
    let rest: Vec<&str> = docs[1..].iter().map(String::as_str).collect();
    build(&docs[0], &rest)
}

#[test]
fn import_depth() {
    let chain = |n: usize| (0..n).map(|i| chain_doc(i, &[i + 1][..(i + 1 < n) as usize])).collect::<Vec<_>>();
    build_all(&chain(65)).unwrap().check().unwrap();
    let e = build_all(&chain(66)).unwrap_err();
    assert_eq!((e.package.as_str(), e.code, e.pointer.as_str()), ("example:s0", Code::ImportDepth, "/$use/s1"));

    let mut docs = vec![chain_doc(0, &[1, 2]), chain_doc(1, &[])];
    docs.extend((2..66).map(|i| chain_doc(i, &[if i < 65 { i + 1 } else { 1 }])));
    let e = build_all(&docs).unwrap_err();
    assert_eq!((e.package.as_str(), e.code, e.pointer.as_str()), ("example:s0", Code::ImportDepth, "/$use/s2"));
    docs.pop();
    docs[64] = chain_doc(64, &[1]);
    build_all(&docs).unwrap();
}

#[test]
fn compile_against_imports() {
    let a_doc = doc(r#""$use":{"b":"example:b"},"a":{"$type":"record","b":"b.t","$rules":[{"id":"r","expression":"this.b > 0"}]}"#);
    let root = build(&a_doc, &[&package("b", r#""t":"s32""#)]).unwrap();
    let mut a = Arena::new();
    let doc = laze::json::decode(TYPE_SCHEMA, a_doc.as_bytes(), &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let checked = check(a.get(doc));
    assert_eq!(checked.compile(root.schemas, root.linked().imports).unwrap().hash, root.linked().hash);
    let wrong = std::panic::catch_unwind(|| checked.compile(&[], &[]));
    assert!(wrong.is_err());
}

#[test]
fn aliases_of_one_package() {
    let main = doc(r#""$use":{"b":"example:p","a":"example:p"},
      "r":{"$type":"record","x":"a.t","y":"b.t"}"#);
    let root = build(&main, &[&package("p", r#""t":{"$type":"record","a":"u8"}"#)]).unwrap();
    assert_eq!(root.linked().imports.len(), 2);
    assert_eq!(root.linked().imports[0], root.linked().imports[1]);
    let r = node(root, "r");
    let (x, y) = (r.field("x").ty, r.field("y").ty);
    let t = root.import(0).get("t").unwrap();
    assert_ne!(x, y);
    assert_eq!((x.deref(), y.deref()), (t, t));
}

#[test]
fn imported_primitives() {
    let p = package("p", r#""plain":"u64","ruled":{"$type":"string","$rules":["maxLength(3)"]},"hop":"ruled","id":"plain""#);
    let main = doc(r#""$use":{"p":"example:p"},
      "r":{"$type":"record","a":"p.plain","c":"p.hop","d":"p.id",
        "e":{"$type":"p.plain","$rules":["maximum(9)"]}}"#);
    let root = build(&main, &[&p]).unwrap();
    root.check().unwrap();
    let r = node(root, "r");
    let f = |n: &str| r.field(n).ty;
    let links = ["a", "c", "d", "e"].map(|n| node_of(f(n)).link);
    let want = ["plain", "hop", "id", "plain"].map(|n| Some((0, n.to_string())));
    assert_eq!(links, want);
    let kinds = ["a", "e"].map(|n| node_of(f(n)).kind);
    assert_eq!(kinds, [NodeKind::U64, NodeKind::U64]);
    assert_eq!(node_of(f("e")).rules[0].id, "maximum");
    assert_eq!(node_of(f("c").deref()).rules[0].id, "maxLength");
}

fn texts(docs: &[&str]) -> Vec<(String, Vec<u8>)> {
    docs.iter().map(|d| (package_of(d.as_bytes()), d.as_bytes().to_vec())).collect()
}

#[test]
fn versions_select_one_schema_per_line() {
    let p = |v: &str| doc(r#""t":"u8""#).replace("example:case", &format!("example:p@{v}"));
    let q = |v: &str| package("q", &format!(r#""$use":{{"p":"example:p@{v}"}},"t":"p.t""#));
    let root = |v: &str| doc(&format!(r#""$use":{{"p":"example:p@{v}","q":"example:q"}},"r":{{"$type":"record","x":"p.t","y":"q.t"}}"#));
    let one = build(&root("2.1.0"), &[&p("2.1.0"), &p("2.3.0"), &q("2.3.0")]).unwrap();
    assert_eq!(one.import(0).schema, one.import(1).import(0).schema);
    assert_eq!(one.import(0).linked().package(), "example:p@2.3.0");
    let two = build(&root("1.9.0"), &[&p("1.9.0"), &p("2.3.0"), &q("2.3.0")]).unwrap();
    assert_ne!(two.import(0).schema, two.import(1).import(0).schema);
}

#[test]
fn limit_counts_packages() {
    let names: Vec<String> = (0..4094).map(|i| format!("p{i}")).collect();
    let uses: Vec<String> = names.iter().map(|n| format!(r#""{n}":"example:{n}""#)).collect();
    let root = doc(&format!(r#""$use":{{{},"x":"example:v@1.0.0","y":"example:v"}}"#, uses.join(",")));
    let mut docs: Vec<String> = names.iter().map(|n| package(n, r#""t":"u8""#)).collect();
    docs.push(package("v@1.0.0", r#""t":"u8""#));
    let mut texts = texts(&docs.iter().map(String::as_str).collect::<Vec<_>>());
    texts.push(("example:v".into(), docs[4094].clone().into_bytes()));
    leak(root.as_bytes(), &texts).unwrap();
}
