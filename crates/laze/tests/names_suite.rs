#[allow(dead_code)]
mod common;

use std::path::Path;

use laze::formats::bundle::Compiled;
use laze::json;
use common::tree::{self, Value};
use laze::view::View;
use laze::RESERVED;

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("{key} is not a string"))
}

fn records_of(doc: &str) -> String {
    let file = common::loader::link(doc.as_bytes()).linked().schema.0.mem;
    let layout = Compiled(View { mem: file, off: RESERVED }).layout().get();
    let mut out = b"[".to_vec();
    for (i, n) in layout.types().iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        match n.json().get() {
            Some(j) => json::encode(&mut laze::view::Arena::new(), laze::formats::layout::TYPE_NODE_JSON, View { mem: file, off: j.get().0.off }, &mut out).unwrap(),
            None => out.extend_from_slice(b"null"),
        }
    }
    out.push(b']');
    String::from_utf8(out).unwrap()
}

const RECORDS: &str = r#""json":"#;

fn cases(text: &str) -> impl Iterator<Item = (Value, &str)> {
    text.lines().filter_map(|line| {
        let at = line.find(RECORDS)?;
        let body = line.trim_end().trim_end_matches(',');
        let c = tree::parse(body.as_bytes()).unwrap();
        Some((c, &body[at + RECORDS.len()..body.len() - 1]))
    })
}

#[test]
fn names_suite() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/names/layouts.json");
    let text = std::fs::read_to_string(&path).unwrap();
    if std::env::var_os("LAZE_UPDATE").is_some() {
        let mut out = text.clone();
        for (c, records) in cases(&text) {
            out = out.replacen(&format!("{RECORDS}{records}"), &format!("{RECORDS}{}", records_of(str_of(&c, "schema"))), 1);
        }
        std::fs::write(&path, &out).unwrap();
        return;
    }
    let mut n = 0;
    for (c, records) in cases(&text) {
        assert_eq!(records_of(str_of(&c, "schema")), records, "{}", str_of(&c, "name"));
        n += 1;
    }
    assert!(n > 0);
}

#[test]
fn layout_hash_suite() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/names/layout-hash.json");
    let doc = tree::parse(&std::fs::read(&path).unwrap()).unwrap();
    let cases = doc.get("cases").and_then(Value::as_array).unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let name = str_of(c, "name");
        let l = common::link_case(c).unwrap_or_else(|e| panic!("{name}: {e}"));
        l.check().unwrap();
        let Some(Value::Object(want)) = c.get("hashes") else { panic!("{name}: no hashes") };
        assert_eq!(l.linked().decl_count() as usize, want.len(), "{name}");
        for (i, (decl, want)) in want.iter().enumerate() {
            let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
            let want = want.as_str().unwrap();
            assert_eq!(hex(l.linked().layout.hashes().get(i as u32).bytes()), want, "{name}: {decl}");
            let rule = want == "0".repeat(64);
            assert_eq!(l.layout_hash(decl).map(|b| hex(b)), (!rule).then(|| want.into()), "{name}: {decl}");
        }
    }
}
