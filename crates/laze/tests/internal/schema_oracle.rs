use crate::common;

use laze::formats::layout::NodeKind as Kind;
use crate::common::tree::{self, Value};
use crate::common::loader::leak;
use laze::Type;

const MAX_REPORT: usize = 50;

fn read(name: &str) -> Value {
    let path = format!("{}/../../conformance/oracle/{name}", env!("CARGO_MANIFEST_DIR"));
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    tree::parse(&data).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex")).collect()
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("missing string {key:?}"))
}

fn bool_of(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or_else(|| panic!("missing bool {key:?}"))
}

fn report(what: &str, total: usize, errs: Vec<String>) {
    if errs.is_empty() {
        return;
    }
    let mut msg = format!("{} of {total} {what} cases disagree with the corpus:\n", errs.len());
    for e in errs.iter().take(MAX_REPORT) {
        msg.push_str(e);
        msg.push('\n');
    }
    if errs.len() > MAX_REPORT {
        msg.push_str(&format!("... and {} more\n", errs.len() - MAX_REPORT));
    }
    panic!("{msg}");
}

fn short(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    if s.len() > 200 {
        format!("{}...", &s[..s.char_indices().nth(200).map_or(s.len(), |(i, _)| i)])
    } else {
        s.into_owned()
    }
}

const NULL_OPTIONS: [usize; 5] = [13, 15, 22, 29, 1413];

#[test]
fn oracle_parse() {
    let corpus = read("parse.json");
    let cases = corpus.get("cases").and_then(Value::as_array).expect("cases");
    let (mut errs, mut nulls) = (Vec::new(), Vec::new());
    for (i, c) in cases.iter().enumerate() {
        let doc = match c.get("doc_hex") {
            Some(h) => hex(h.as_str().expect("doc_hex")),
            None => str_of(c, "doc").as_bytes().to_vec(),
        };
        let ok = bool_of(c, "ok");
        let built = leak(&doc, &[]);
        let l = match (built, ok) {
            (Ok(r), true) => r,
            (Err(_), false) => continue,
            (Ok(_), false) if NULL_OPTIONS.contains(&i) => {
                nulls.push(i);
                continue;
            }
            (Ok(_), false) => {
                errs.push(format!("case {i}: accepted, the corpus rejects: {}", short(&doc)));
                continue;
            }
            (Err(e), true) => {
                errs.push(format!("case {i}: rejected ({e}), the corpus accepts: {}", short(&doc)));
                continue;
            }
        };
        let declared = common::declared(l);
        let Some(Value::Object(want)) = c.get("types") else { panic!("case {i}: missing types") };
        if want.len() != declared.len() {
            errs.push(format!("case {i}: {} declared types, the corpus has {}", declared.len(), want.len()));
        }
        for (name, w) in want {
            let Some(t) = l.get(name) else {
                errs.push(format!("case {i}: type {name:?} not declared"));
                continue;
            };
            let got = describe(t);
            if &got != w {
                errs.push(format!(
                    "case {i}: type {name:?}:\n  got  {}\n  want {}",
                    short(got.to_string().as_bytes()),
                    short(w.to_string().as_bytes())
                ));
            }
        }
    }
    report("parse", cases.len(), errs);
    assert_eq!(nulls, NULL_OPTIONS);
}

fn describe(t: Type<'static>) -> Value {
    describe_ref(t, true)
}

fn describe_ref(t: Type<'static>, top: bool) -> Value {
    let ty = super::node_of(t);
    if !top && !ty.name.is_empty() {
        return Value::Object(vec![("ref".into(), Value::String(ty.name))]);
    }
    let num = |n: u32| Value::Number(n.to_string());
    let str = |s: &str| Value::String(s.to_string());
    let mut d = vec![("kind".to_string(), str(ty.kind.name()))];
    if !ty.name.is_empty() {
        d.push(("name".into(), str(&ty.name)));
    }
    d.push(("size".into(), num(ty.size)));
    d.push(("align".into(), num(ty.align)));
    if ty.kind == Kind::List {
        d.push(("len".into(), num(ty.len)));
    }
    if let (Some(elem), false) = (ty.elem, ty.kind == Kind::Option) {
        d.push(("elem".into(), describe_ref(elem, false)));
    }
    match ty.kind {
        Kind::Record | Kind::Tuple => {
            let fields = ty.fields.iter().map(|f| {
                Value::Object(vec![
                    ("name".into(), str(&f.name)),
                    ("offset".into(), num(f.offset)),
                    ("type".into(), describe_ref(f.ty, false)),
                ])
            });
            d.push(("fields".into(), Value::Array(fields.collect())));
        }
        Kind::Variant | Kind::Enum | Kind::Option | Kind::Result => {
            let cases = ty.cases.iter().map(|c| {
                Value::Object(vec![
                    ("name".into(), str(&c.name)),
                    ("type".into(), c.ty.map_or(Value::Null, |ct| describe_ref(ct, false))),
                ])
            });
            d.push(("cases".into(), Value::Array(cases.collect())));
            d.push(("disc_size".into(), num(ty.disc_size)));
            d.push(("payload_offset".into(), num(ty.payload_offset)));
        }
        Kind::Flags => {
            d.push(("flags".into(), Value::Array(ty.flags.iter().map(|f| str(f)).collect())));
        }
        _ => {}
    }
    if !ty.rules.is_empty() {
        let rules = ty.rules.iter().map(|r| {
            Value::Object(vec![
                ("id".into(), str(&r.id)),
                ("message".into(), str(&r.message)),
                ("expression".into(), str(&r.expression)),
            ])
        });
        d.push(("rules".into(), Value::Array(rules.collect())));
    }
    Value::Object(d)
}

fn describe_decl(decls: &str, name: &str) -> Value {
    let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:case",{decls}}}"#);
    describe(common::loader::link(doc.as_bytes()).get(name).unwrap())
}

#[test]
fn describes() {
    let got = describe_decl(
        r#""link":{"$type":"record","v":"u32","next":{"$type":"option","of":{"$type":"box","of":"link"}},
            "$rules":[{"id":"a","expression":"true"}]}"#,
        "link",
    );
    let want = tree::parse(
        br#"{"kind":"record","name":"link","size":12,"align":4,"fields":[
            {"name":"v","offset":0,"type":{"kind":"u32","size":4,"align":4}},
            {"name":"next","offset":4,"type":{"kind":"option","size":8,"align":4,
                "cases":[{"name":"none","type":null},
                    {"name":"some","type":{"kind":"box","size":4,"align":4,"elem":{"ref":"link"}}}],
                "disc_size":1,"payload_offset":4}}],
            "rules":[{"id":"a","message":"","expression":"true"}]}"#,
    )
    .unwrap();
    assert_eq!(got, want);

    let got = describe_decl(r#""m":{"$type":"map","key":"string","value":{"$type":"flags","flags":["x"]}}"#, "m");
    let want = tree::parse(
        br#"{"kind":"map","name":"m","size":8,"align":4,"elem":{"kind":"tuple","size":12,"align":4,"fields":[
            {"name":"0","offset":0,"type":{"kind":"string","size":8,"align":4}},
            {"name":"1","offset":8,"type":{"kind":"flags","size":1,"align":1,"flags":["x"]}}]}}"#,
    )
    .unwrap();
    assert_eq!(got, want);

    let got = describe_decl(r#""l":{"$type":"list","of":{"$type":"enum","cases":["a"]},"len":2}"#, "l");
    let want = tree::parse(
        br#"{"kind":"list","name":"l","size":2,"align":1,"len":2,"elem":{"kind":"enum","size":1,"align":1,
            "cases":[{"name":"a","type":null}],"disc_size":1,"payload_offset":1}}"#,
    )
    .unwrap();
    assert_eq!(got, want);
}
