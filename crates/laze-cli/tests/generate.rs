mod common;

use common::{set, Output};
use laze::templates::Error;
use laze_cli::TemplateSet;

fn generate(doc: &[u8], set: &TemplateSet, params: &[(&str, &str)]) -> Result<Output, Error> {
    let params: Vec<_> = params.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    common::generate(doc, &[], &[], set, &params)
}

const PARAMS: &str = r#""params": {"$type": "interface", "pkg": "string"}"#;

fn basecase() -> Vec<u8> {
    let path = format!("{}/../../conformance/gen/basecase/schema.json", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

const MAIN: &str = r#"// package {{ params.pkg }}
{% for i, k in gen.input.schema.declarations.map(k, k) %}
{% let t = gen.input.layout.types[i] %}
{% if t.kind == "record" %}
{{ record(i, k) }}
{% elif t.kind == "variant" %}
{{ t.kind }} {{ k }}{% for c in gen.input.schema.declarations[k].variant.cases %} | {{ c.name }}{% end %}
{% end %}
{% end %}
{% for k in gen.input.schema.declarations.map(k, k) %}
{% let e = gen.input.schema.declarations[k] %}
{% if has(e.record) %}
{% if e.record.rules.hasValue() %}
{% for i, r in e.record.rules.value() %}
{{ k }}#{{ i }} {{ r.inline.id }}: {{ strings.quote(r.inline.message.value()) }}
{% end %}
{% end %}
{% for f in e.record.fields %}
{% let rs = has(f.type.string) ? f.type.string.rules : has(f.type.list) ? f.type.list.rules : optional.none() %}
{% if rs.hasValue() %}
{% for i, r in rs.value() %}
{{ k }}.{{ f.name }}#{{ i }} {{ r.inline.id }}: {{ strings.quote(r.inline.message.value()) }}
{% end %}
{% end %}
{% end %}
{% end %}
{% end %}
"#;

const TYPES: &str = r#"{# Defines shared by the set. #}
{% define record(i: s64, name: string) %}{% let t = gen.input.layout.types[i] %}
struct {{ name.upperAscii() }} {{ "{{" }} size {{ t.size }}, align {{ t.align }}
{% for j, f in t.shape.record.fields %}
    {{ j }}: {{ gen.input.schema.declarations[name].record.fields[j].name }} {{ typename(int(f.type)) }} @{{ f.offset }}
{% end %}
}{% end %}
{% define typename(i: s64) %}{% let t = gen.input.layout.types[i] %}{{ i < size(gen.input.schema.declarations) ? gen.input.schema.declarations.map(k, k)[i] : t.kind == "list" ? "[]" + typename(int(t.shape.elem.type)) : t.kind == "option" ? "?" + typename(int(t.shape.elem.type)) : t.kind == "box" ? "*" + typename(int(t.shape.elem.type)) : string(t.kind) }}{% end %}
"#;

#[test]
fn basecase_set() {
    let out = generate(&basecase(), &set(PARAMS, MAIN, &[("types.tmpl", TYPES)]), &[("pkg", "base")])
        .unwrap_or_else(|e| panic!("{e}"));
    let want = "// package base
struct CARD {{ size 72, align 4
    0: line1 string @0
    1: line2 string @8
    2: line3 string @16
    3: line4 string @24
    4: line5 string @32
    5: line6 string @40
    6: line7 string @48
    7: line8 string @56
    8: line9 string @64
}
struct EMPLOYEE {{ size 48, align 8
    0: profile profile @0
    1: manager ?*employee @40
}
struct PROFILE {{ size 40, align 8
    0: id u64 @0
    1: name string @8
    2: age u8 @16
    3: tags []string @20
    4: status status @28
}
variant status | active | suspended
employee#0 manager.not_self: \"an employee can't be their own manager\"
profile#0 suspension.reason: \"a suspension needs a reason\"
profile.name#0 name.not_empty: \"a name is required\"
profile.name#1 name.max_len: \"a name is at most 100 characters\"
profile.tags#0 tags.unique: \"tags must be unique\"
";
    assert_eq!(out.main, want, "got:\n{}", out.main);
}

#[test]
fn set_errors() {
    let cases = [
        ("{{ gen.input.layout.typs }}\n", "main.tmpl:2:4: type error: undefined field 'typs'"),
        ("x\n{% if gen.input.layout.types %}\n{% end %}\n", "main.tmpl:3:7: a condition must be a bool, not list<layout.node>"),
        (
            "{% for t in gen.input.layout.types %}\n  {{ t.size + 1.0 }}\n{% end %}\n",
            "main.tmpl:3:6: type error: found no matching overload for '_+_' applied to [u32, f64]",
        ),
        (
            "{{ record(gen.input.layout) }}\n",
            "main.tmpl:2:4: type error: found no matching overload for 'record' applied to [layout.layout]",
        ),
        ("{{ gen.input.layout }}\n", "main.tmpl:2:4: {{ }} needs a string, an integer or html, not layout.layout"),
    ];
    for (main, want) in cases {
        let e = generate(&basecase(), &set(PARAMS, main, &[("types.tmpl", TYPES)]), &[("pkg", "p")]);
        assert_eq!(e.err().map(|e| e.to_string()).as_deref(), Some(want), "{main:?}");
    }
    let defs = "{% define f(t: layout.layout) %}\n{{ t.hsh }}\n{% end %}\n";
    let e = generate(&basecase(), &set(PARAMS, "{{ f(gen.input.layout) }}", &[("defs.tmpl", defs)]), &[]).unwrap_err();
    assert_eq!(e.to_string(), "defs.tmpl:2:4: type error: undefined field 'hsh'");
    let e = generate(&basecase(), &set(r#""params": {"$type": "interface", "x": "gen.node_"}"#, "", &[]), &[]).unwrap_err();
    assert!(e.to_string().starts_with("package.json: "), "{e}");
}

#[test]
fn input_errors() {
    let main = set(PARAMS, "{{ params.pkg }}\n", &[]);
    let e = generate(b"{", &main, &[("pkg", "p")]).unwrap_err();
    assert!(e.to_string().starts_with("schema: "), "{e}");
    let imports = br#"{"$schema":"laze:schema","$package":"example:case","$use":{"api":"x:api"},"a":"u8"}"#;
    let e = generate(imports, &main, &[("pkg", "p")]).unwrap_err();
    assert_eq!(e.to_string(), "schema: load at \"example:case#/$use/api\": no document of x:api");
    assert!(generate(&basecase(), &main, &[]).unwrap_err().to_string().contains("no -D pkg"));
    let e = generate(&basecase(), &set(PARAMS, "a\n{{ gen.input.layout.types[1000].size }}\n", &[]), &[("pkg", "p")]).unwrap_err();
    assert!(e.to_string().starts_with("main.tmpl:3:"), "{e}");
}

#[test]
fn embed() {
    let embeds = |path: &str| {
        let mut s = set("", "{{ gen.input.embed.hash }}", &[]);
        s.sources[0].1 = s.sources[0].1.replace("out.txt", path);
        s
    };
    let generate = |path| common::generate(&basecase(), &[], &[], &embeds(path), &[]);
    let out = generate("dir/views.gen.rs").unwrap();
    let (name, file) = out.embed.unwrap();
    assert_eq!(name, "dir/views.laze");
    let linked = common::loader::link(&basecase());
    assert_eq!(out.main, linked.linked().hash);
    assert!(file == linked.linked().schema.0.mem);
    let e = generate("dir/views.laze").unwrap_err();
    assert_eq!(e.to_string(), "the file dir/views.laze has the name of the package's .laze file");
    assert!(common::generate(&basecase(), &[], &[], &set("", "x", &[]), &[]).unwrap().embed.is_none());
}

#[test]
fn paths() {
    for path in ["../a.txt", "a/../../b.txt", "/a.txt", "a/", ".", "", "a//b.txt", "c:/a.txt", "..\\a.txt"] {
        let mut s = set("", "x", &[]);
        s.sources[0].1 = s.sources[0].1.replace("out.txt", path);
        let e = generate(&basecase(), &s, &[]).unwrap_err();
        assert_eq!(e.to_string(), format!("generator.path gives {path:?}, not names separated by \"/\""));
    }
}

#[test]
fn set_uses_input() {
    let doc = |decl: &str| format!(r#"{{"$schema":"laze:schema","$package":"example:case","{decl}":"u8"}}"#).into_bytes();
    let mut s = set("", "{% for k in gen.input.schema.declarations.map(k, k) %}{{ k }}{% end %}", &[]);
    let package = String::from_utf8(s.package.1).unwrap();
    s.package.1 = package.replace(r#""$use": {"#, r#""$use": {"case": "example:case", "#).into_bytes();
    let out = common::generate(&doc("new"), &[], &[], &s, &[]).unwrap();
    assert_eq!(out.main, "new");
}

#[test]
fn nodes() {
    let doc = br#"{"$schema":"laze:schema","$package":"example:case",
        "b":{"$type":"record","n":"u32","m":{"$type":"map","key":"string","value":{"$type":"list","of":"u32"}},
            "r":{"$type":"result","ok":"a"},"t":{"$type":"tuple","items":["u32",{"$type":"enum","cases":["x","y"]}]}},
        "a":{"$type":"variant","v":{"$type":"option","of":{"$type":"box","of":"b"}},"w":null},
        "c":"a"}"#;
    let main = "{% for i, g in gen.input.nodes %}{{ g.index }} {{ gen.input.layout.types[i].kind }} {{ g.path }} [{{ g.names.join(\",\") }}]{{ g.entry ? \" entry\" : \"\" }}\n{% end %}";
    let out = generate(doc, &set("", main, &[]), &[]).unwrap();
    assert_eq!(
        out.main,
        "0 variant a [v,w]
1 record b [n,m,r,t]
2 variant c []
3 option a.v []
4 box a.v []
5 map b.m []
6 tuple b.m[] [0,1] entry
7 list b.m[].1 []
8 result b.r [ok,error]
9 tuple b.t [0,1]
10 enum b.t.1 [x,y]
11 u32 b.n []
12 string b.m[].0 []
"
    );
}

#[test]
fn deepest_schema() {
    let deep = |head: &str, n| {
        format!(
            r#"{{"$schema":"laze:schema",{head}"t":{}"u8"{}}}"#,
            r#"{"$type":"list","of":"#.repeat(n),
            "}".repeat(n)
        )
    };
    let set = common::set("", "{{ gen.input.schema.declarations.size() }}\n", &[]);
    let root = deep(r#""$package":"example:case","$use":{"a":"example:a"},"#, 29);
    let a = [("example:a".to_string(), deep(r#""$package":"example:a","#, 29).into_bytes())];
    let out = common::generate(root.as_bytes(), &a, &[("example:a".into(), "a".into())], &set, &[]).unwrap();
    assert_eq!(out.main, "1\n");
}
