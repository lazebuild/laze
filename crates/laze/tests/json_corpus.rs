#[allow(dead_code)]
mod common;

use laze::json::{decode, encode, Code};
use laze::formats::meta;
use common::tree::{self, Value};
use laze::schemas::SCHEMA_JSON;
use laze::view::{Arena, View, validate};

fn read(name: &str) -> Value {
    let path = format!("{}/../../conformance/oracle/{name}", env!("CARGO_MANIFEST_DIR"));
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    tree::parse(&data).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn cases(v: &Value) -> &[Value] {
    v.get("cases").and_then(Value::as_array).unwrap()
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap()
}

fn decode_schema(doc: &[u8]) -> Result<(Arena, u32), laze::json::Error> {
    let mut a = Arena::new();
    let off = decode(meta::TYPE_SCHEMA, doc, &mut a)?;
    validate::<meta::Schema>(&mut Arena::new(), View { mem: a.as_bytes(), off }).unwrap_or_else(|e| panic!("{e:?}"));
    Ok((a, off))
}

fn counts(mut codes: Vec<&str>) -> String {
    codes.sort();
    let mut out: Vec<(&str, usize)> = Vec::new();
    for c in codes {
        match out.last_mut() {
            Some((k, n)) if *k == c => *n += 1,
            _ => out.push((c, 1)),
        }
    }
    out.iter().map(|(c, n)| format!("{c} {n}")).collect::<Vec<_>>().join(", ")
}

#[test]
fn values_round_trip() {
    let values = |name: &str| tree::parse(&common::read(&common::dir().join("../values").join(name))).unwrap();
    let corpus = values("cases.json");
    let schemas: Vec<_> = values("schemas.json")
        .get("schemas")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .map(|d| common::loader::link(d.as_str().unwrap().as_bytes()))
        .collect();
    let (mut checked, mut refused) = (0, Vec::new());
    for (i, c) in cases(&corpus).iter().enumerate() {
        if c.get("invalid").is_some() {
            continue;
        }
        let s = c.get("schema").and_then(Value::as_u64).unwrap() as usize;
        let t = schemas[s].get(str_of(c, "type")).unwrap();
        let ty = t;
        let buf = hex(str_of(c, "arena"));
        let off = c.get("root").and_then(Value::as_u64).unwrap() as u32;

        let mut first = Vec::new();
        if let Err(e) = encode(&mut Arena::new(), ty, View { mem: &buf, off }, &mut first) {
            assert_eq!(e.code, Code::Unrepresentable, "case {i}: {e}");
            refused.push(e.code.name());
            continue;
        }
        let mut a = Arena::new();
        let text = String::from_utf8(first.clone()).unwrap();
        let got = decode(ty, &first, &mut a).unwrap_or_else(|e| panic!("case {i}: {e}: {text}"));
        t.validate(&mut Arena::new(), View { mem: a.as_bytes(), off: got }).unwrap_or_else(|e| panic!("case {i}: {e}: {text}"));
        let mut second = Vec::new();
        encode(&mut Arena::new(), ty, View { mem: a.as_bytes(), off: got }, &mut second).unwrap();
        assert_eq!(text, String::from_utf8(second).unwrap(), "case {i}");
        checked += 1;
    }
    println!("{checked} round trips; encoding refused {}: {}", refused.len(), counts(refused));
    assert!(checked > 1000);
}

#[test]
fn meta_decodes_itself() {
    let (a, off) = decode_schema(SCHEMA_JSON.as_bytes()).unwrap();
    let s: meta::Schema = validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).unwrap();
    assert_eq!((s.schema().as_str(), s.package().as_str()), ("laze:schema", "laze:schema"));
    let Value::Object(members) = tree::parse(SCHEMA_JSON.as_bytes()).unwrap() else { panic!() };
    assert_eq!(s.declarations().len() as usize, members.iter().filter(|(k, _)| !k.starts_with('$')).count());

    let mut first = Vec::new();
    encode(&mut Arena::new(), meta::TYPE_SCHEMA, View { mem: a.as_bytes(), off }, &mut first).unwrap();
    let (b, off) = decode_schema(&first).unwrap();
    let mut second = Vec::new();
    encode(&mut Arena::new(), meta::TYPE_SCHEMA, View { mem: b.as_bytes(), off }, &mut second).unwrap();
    assert_eq!(String::from_utf8(first).unwrap(), String::from_utf8(second).unwrap());
}

#[test]
fn parse_corpus_decodes() {
    let corpus = read("parse.json");
    let (mut valid, mut invalid, mut rejected) = (0, 0, Vec::new());
    for (i, c) in cases(&corpus).iter().enumerate() {
        let doc = match c.get("doc_hex") {
            Some(h) => hex(h.as_str().unwrap()),
            None => str_of(c, "doc").as_bytes().to_vec(),
        };
        let r = decode_schema(&doc);
        if c.get("ok").and_then(Value::as_bool).unwrap() {
            let (a, off) = r.unwrap_or_else(|e| panic!("case {i}: {e}: {}", String::from_utf8_lossy(&doc)));
            let d: meta::Schema = validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).unwrap();
            let got: Vec<&str> = d.declarations().into_iter().map(|e| e.key().as_str()).collect();
            let l = common::loader::link(&doc);
            for e in l.linked().schema.declarations() {
                assert!(got.contains(&e.key().as_str()), "case {i}: {} is not a declaration", e.key().as_str());
            }
            valid += 1;
        } else {
            invalid += 1;
            if let Err(e) = r {
                rejected.push(e.code.name());
            }
        }
    }
    let n = rejected.len();
    println!("{valid} valid decode; {n} of {invalid} invalid rejected: {}", counts(rejected));
    assert_eq!((valid, invalid, n), (753, 829, 695));
}

#[test]
fn meta_tables_shared() {
    let (a, off) = decode_schema(SCHEMA_JSON.as_bytes()).unwrap();
    let mut want = Vec::new();
    encode(&mut Arena::new(), meta::TYPE_SCHEMA, View { mem: a.as_bytes(), off }, &mut want).unwrap();
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                let mut out = Vec::new();
                for _ in 0..20 {
                    let (a, off) = decode_schema(SCHEMA_JSON.as_bytes()).unwrap();
                    out.clear();
                    encode(&mut Arena::new(), meta::TYPE_SCHEMA, View { mem: a.as_bytes(), off }, &mut out).unwrap();
                    assert_eq!(out, want);
                }
            });
        }
    });
}
