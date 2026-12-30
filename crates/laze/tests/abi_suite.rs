#[allow(dead_code)]
mod common;

use std::path::Path;

use common::tree::{self, Value};
use laze::view::{Arena, View};
use laze::{wasm, Interface, RESERVED};

fn suite(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/abi").join(name);
    tree::parse(&common::read(&path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("{key} is not a string"))
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn contained_suite() {
    let doc = suite("contained.json");
    let l = common::link_case(&doc).unwrap();
    for c in doc.get("cases").and_then(Value::as_array).unwrap() {
        let name = str_of(c, "name");
        let ty = l.get(str_of(c, "type")).unwrap();
        let mut a = Arena::new();
        let (mem, off) = match c.get("json") {
            Some(j) => {
                let off = laze::json::decode(ty, j.as_str().unwrap().as_bytes(), &mut a).unwrap();
                (a.as_bytes().to_vec(), off)
            }
            None => (hex(str_of(c, "bytes")), c.get("off").and_then(Value::as_u64).unwrap() as u32),
        };
        let got = wasm::validate_contained(ty, &mut Arena::new(), View { mem: &mem, off }).map_err(|e| e.to_string());
        match c.get("error") {
            Some(e) => assert_eq!(got, Err(e.as_str().unwrap().to_string()), "{name}"),
            None => assert_eq!(got, Ok(c.get("contained") == Some(&Value::Bool(true))), "{name}"),
        }
    }
}

#[test]
fn shared_text_does_not_cross() {
    let doc = r#"{"$schema":"laze:schema","$package":"example:case","texts":{"$type":"record","a":"string","b":"string","c":"string"}}"#;
    let l = common::loader::link(doc.as_bytes());
    // `a` and `b` are the byte at 32. `c` is a byte after it: text, not UTF-8, or past the arena.
    for (c, byte) in [(33u32, b'c'), (33, 0xff), (1 << 31, b'c')] {
        let words = [0, 0, 32, 1, 32, 1, c, 1];
        let mut mem: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        mem.extend([b'a', byte]);
        let arg = laze::link::Arg::Value(View { mem: &mem, off: RESERVED });
        let (mut work, mut copy) = (Arena::new(), Arena::new());
        let got = wasm::lower(l.get("texts").unwrap(), &arg, &mut work, &mut copy).map_err(|e| e.to_string());
        assert_eq!(got, Err("call_failed: an argument is not valid: overlap at offset 32".into()), "c is {byte:#x} at {c}");
    }
}

#[test]
fn signatures_suite() {
    let doc = suite("signatures.json");
    let l = common::link_case(&doc).unwrap();
    let x = l.interface(str_of(&doc, "interface")).unwrap();
    assert_eq!(wasm::module_name(x), str_of(&doc, "module"));
    let names = |v: &Value| -> Vec<String> { v.as_array().unwrap().iter().map(|t| t.as_str().unwrap().to_string()).collect() };
    let cases = doc.get("cases").and_then(Value::as_array).unwrap();
    assert_eq!(cases.len(), x.members().len() as usize);
    for c in cases {
        let name = str_of(c, "member");
        let j = x.member(name).unwrap_or_else(|| panic!("no member {name}"));
        let (params, result, memory) = signature(x, j);
        assert_eq!(wasm::export_name(x, j), str_of(c, "export"), "{name}");
        assert_eq!(params, names(c.get("params").unwrap()), "{name}");
        assert_eq!(result.as_deref(), c.get("result").and_then(Value::as_str), "{name}");
        assert_eq!(memory, c.get("memory") == Some(&Value::Bool(true)), "{name}");
    }
}

fn signature(x: Interface<'_>, j: u32) -> (Vec<String>, Option<String>, bool) {
    let m = x.members().get(j);
    let params = m.params().iter().flat_map(|p| wasm::params(x.at(p.type_()))).map(|t| t.name().to_string());
    let result = m.type_().get().map(|t| x.at(t));
    let memory = result.is_some_and(|t| t.arg_kind() != laze::link::ArgKind::Scalar);
    (params.collect(), result.map(|t| wasm::result(t).name().to_string()), memory)
}

#[test]
fn lower_and_lift() {
    let doc = suite("contained.json");
    let l = common::link_case(&doc).unwrap();
    let ty = l.get("customer").unwrap();
    let mut a = Arena::new();
    a.push_raw(b"garbage!", 1).unwrap();
    let off = laze::json::decode(ty, br#"{"id":7,"name":"Ada"}"#, &mut a).unwrap();
    assert_ne!(off, RESERVED);
    let (mut work, mut copy) = (Arena::new(), Arena::new());
    let arg = laze::link::Arg::Value(laze::view::View { mem: a.as_bytes(), off });
    let bytes = wasm::lower(ty, &arg, &mut work, &mut copy).unwrap().to_vec();
    assert_eq!(bytes, hex("0000000000000000070000001400000003000000416461"));
    assert_eq!(wasm::validate_contained(ty, &mut work, View { mem: &bytes, off: RESERVED }), Ok(true));

    let mut out = Arena::new();
    wasm::lift(ty, &bytes, &mut out).unwrap();
    assert_eq!(out.as_bytes(), &bytes[..]);
    assert_eq!(wasm::lift(ty, &bytes, &mut Arena::with_max(16)), Err(laze::link::CallError::Arena));
    assert_eq!(wasm::pair(&[0; 12], 8).unwrap_err().to_string(), "call_failed: a pair at 8 past the end of memory");
    let mut mem = vec![0; 16];
    mem[8..16].copy_from_slice(&[4, 0, 0, 0, 0, 0, 0, 16]);
    assert_eq!(wasm::pair(&mem, 8).unwrap_err().to_string(), "call_failed: a region of 268435456 bytes, 2^28 or more");
    assert_eq!(wasm::pair(&mem, u32::MAX).unwrap_err().to_string(), "call_failed: a pair at 4294967295 past the end of memory");
    assert_eq!(wasm::region(&mem, u32::MAX, 2).unwrap_err().to_string(), "call_failed: a region at 4294967295 past the end of memory");
}
