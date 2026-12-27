#[allow(dead_code)]
mod common;

use std::path::PathBuf;

use common::tree::{self, Value};
use laze::view::{Arena, ValidateError, View};

fn dir() -> PathBuf {
    common::dir().join("../values")
}

fn read(name: &str) -> Value {
    tree::parse(&common::read(&dir().join(name))).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex")).collect()
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn get<'a>(v: &'a Value, key: &str) -> &'a Value {
    v.get(key).unwrap_or_else(|| panic!("missing {key:?}"))
}

fn u32_of(v: &Value, key: &str) -> u32 {
    get(v, key).as_u64().unwrap_or_else(|| panic!("{key:?} isn't a number")) as u32
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    get(v, key).as_str().unwrap_or_else(|| panic!("{key:?} isn't a string"))
}

#[test]
fn values_suite() {
    let schemas: Vec<_> = get(&read("schemas.json"), "schemas")
        .as_array()
        .unwrap()
        .iter()
        .map(|d| common::loader::link(d.as_str().unwrap().as_bytes()))
        .collect();
    let suite = read("cases.json");
    let cases = get(&suite, "cases").as_array().unwrap();
    let mut errs = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let name = str_of(c, "type");
        let t = schemas[u32_of(c, "schema") as usize].get(name).unwrap_or_else(|| panic!("case {i}: no {name}"));
        let (arena, root) = (hex(str_of(c, "arena")), u32_of(c, "root"));
        let got = t.validate(&mut Arena::new(), View { mem: &arena, off: root }).map(drop).map_err(|e| match e {
            ValidateError::Invalid(e) => (e.code.name(), e.offset),
            ValidateError::Arena => panic!("case {i}: a work arena without a maximum"),
        });
        let want = c.get("invalid").map_or(Ok(()), |e| Err((str_of(e, "code"), u32_of(e, "off"))));
        if got != want {
            errs.push(format!("case {i} ({name}): validate {got:?}, want {want:?}"));
            continue;
        }
        if got.is_err() {
            continue;
        }
        let cp = get(c, "copy");
        let mut a = Arena::from(&hex(str_of(cp, "arenaBefore"))[..]);
        let moved = t.copy(View { mem: &arena, off: root }, &mut a).unwrap();
        let (want_arena, want_root) = (str_of(cp, "arena"), u32_of(cp, "root"));
        if moved != want_root || to_hex(a.as_bytes()) != want_arena {
            errs.push(format!("case {i} ({name}): copy to {moved} {}, want {want_root} {want_arena}", to_hex(a.as_bytes())));
        }
    }
    assert!(errs.is_empty(), "{} of {} cases fail:\n{}", errs.len(), cases.len(), errs.join("\n"));
}
