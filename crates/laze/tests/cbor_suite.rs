#[allow(dead_code)]
mod common;

use common::tree::{self, Value};
use common::{hex, hexs, str_of, Trickle};
use laze::cbor::{self, EncodeOptions, Error, Form};
use laze::json;
use laze::link::Refused;
use laze::view::{Arena, View};
use laze::Type;

/// Decodes the message from memory and from a source.
fn decode(t: Type<'_>, data: &[u8]) -> Result<(Arena, u32), Error> {
    let (mut a, mut b) = (Arena::new(), Arena::new());
    let len = a.len();
    let whole = cbor::decode(t, data, &mut a);
    let trickled = cbor::decode_from(&mut Arena::new(), t, &mut Trickle(data), &mut b);
    assert_eq!(trickled, whole, "a byte at a time");
    assert_eq!(hexs(b.as_bytes()), hexs(a.as_bytes()), "the arena, a byte at a time");
    match whole {
        Ok(off) => {
            t.validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).expect("a valid value");
            Ok((a, off))
        }
        Err(e) => {
            assert_eq!(a.len(), len, "the arena after {e}");
            Err(e)
        }
    }
}

/// Encodes the value to memory and to a sink. An error is its code and pointer.
fn encode(t: Type<'_>, v: View<'_>, form: Form) -> Result<String, String> {
    let (mut work, mut out, mut to) = (Arena::new(), b"prefix".to_vec(), Vec::new());
    let options = EncodeOptions::new().form(form);
    let r = options.encode(&mut work, t, v, &mut out);
    assert_eq!(options.encode_to(&mut work, t, v, &mut to), r, "to a sink");
    let refused = options.encode_to(&mut work, t, v, &mut |_: &[u8]| Err(Refused));
    match r {
        Ok(()) => {
            assert_eq!(hexs(&to), hexs(&out[6..]), "to a sink");
            assert_eq!(refused, Err(Error { code: cbor::Code::Refused, offset: 0 }));
            Ok(hexs(&to))
        }
        Err(e) => {
            assert_eq!(out, b"prefix", "the output after {e}");
            Err(format!("{} {}", e.code, options.encode_pointer(&work, t, v, e).unwrap()))
        }
    }
}

fn encode_json(t: Type<'_>, v: View<'_>) -> Result<String, String> {
    let (mut work, mut out) = (Arena::new(), Vec::new());
    match json::encode(&mut work, t, v, &mut out) {
        Ok(()) => Ok(String::from_utf8(out).unwrap()),
        Err(e) => Err(format!("{} {}", e.code, json::encode_pointer(&work, t, v, e).unwrap())),
    }
}

/// Every prefix of a message is cut short, and a message with a byte after it is not well formed.
fn check_ends(t: Type<'_>, data: &[u8]) {
    for i in 0..data.len() {
        assert_eq!(decode(t, &data[..i]).map(|_| ()).map_err(|e| e.code), Err(cbor::Code::Syntax), "the first {i} bytes");
    }
    let e = Error { code: cbor::Code::Syntax, offset: data.len() as u32 };
    assert_eq!(decode(t, &[data, &[0]].concat()).map(|_| ()), Err(e), "with a byte after it");
}

fn check(t: Type<'_>, c: &Value) {
    if let Some(data) = str_of(c, "cbor").map(hex) {
        let got = decode(t, &data);
        let Some(e) = c.get("error") else {
            let (a, off) = got.unwrap_or_else(|e| panic!("{e} {}", cbor::decode_pointer(&data, e)));
            assert_eq!(encode(t, View { mem: a.as_bytes(), off }, Form::Array).as_deref(), Ok(str_of(c, "array").unwrap()));
            return;
        };
        let e = (str_of(e, "code").unwrap(), e.get("offset").and_then(Value::as_u64).unwrap() as u32, str_of(e, "pointer").unwrap());
        let got = got.map(|_| ()).expect_err("an error");
        assert_eq!((got.code.name(), got.offset, &*cbor::decode_pointer(&data, got).to_string()), e);
        return;
    }
    let mut values = Vec::new();
    if let Some(mem) = str_of(c, "arena") {
        values.push(("arena", Arena::from(&hex(mem)[..]), c.get("root").and_then(Value::as_u64).unwrap() as u32));
    }
    for name in ["json", "map", "array"] {
        let Some(text) = c.get(name).and_then(Value::as_str).filter(|_| c.get("arena").is_none()) else { continue };
        let (a, off) = if name == "json" {
            let mut a = Arena::new();
            let off = json::decode(t, text.as_bytes(), &mut a).unwrap();
            (a, off)
        } else {
            decode(t, &hex(text)).unwrap_or_else(|e| panic!("{name}: {e} {}", cbor::decode_pointer(&hex(text), e)))
        };
        values.push((name, a, off));
    }
    // The two forms give a rest field, a fallback's tag and the key of an entry in a box in another
    // order, so a value of the array form may have its parts in other places.
    values.dedup_by(|(name, a, off), (_, b, want)| {
        let same = (a.as_bytes(), *off) == (b.as_bytes(), *want);
        assert!(same || *name == "array", "{name}: arena {} root {off}, not {} root {want}", hexs(a.as_bytes()), hexs(b.as_bytes()));
        same
    });
    for (_, a, off) in &values {
        check_encode(t, c, View { mem: a.as_bytes(), off: *off });
    }
}

fn check_encode(t: Type<'_>, c: &Value, v: View<'_>) {
    let want = |name: &str| match c.get(name) {
        Some(Value::String(s)) => Some(Ok(s.clone())),
        Some(e) => Some(Err(format!("{} {}", str_of(e, "code").unwrap(), str_of(e, "pointer").unwrap()))),
        None => None,
    };
    if let Some(want) = want("json") {
        assert_eq!(encode_json(t, v), want);
    }
    for (name, form) in [("map", Form::Map), ("array", Form::Array)] {
        assert_eq!(Some(encode(t, v, form)), want(name), "{name}");
        if let Some(Ok(data)) = want(name) {
            check_ends(t, &hex(&data));
        }
    }
}

#[test]
fn suite() {
    let dir = common::dir("cbor");
    let (mut n, mut failed) = (0, Vec::new());
    for path in common::suites(&dir) {
        let doc = tree::parse(&common::read(&path)).unwrap();
        let (root, types) = common::schema(&dir, &doc);
        let name = path.file_name().unwrap().to_string_lossy();
        for (i, c) in doc.get("cases").and_then(Value::as_array).unwrap().iter().enumerate() {
            let ty = str_of(c, "type").unwrap();
            let t = types[common::name_index(root, ty) as usize];
            if std::panic::catch_unwind(|| check(t, c)).is_err() {
                let data = str_of(c, "cbor").or(c.get("array").and_then(Value::as_str)).unwrap_or_default();
                failed.push(format!("{name} {i} {ty}: {data}"));
            }
            n += 1;
        }
    }
    assert!(failed.is_empty(), "{} of {n} cases fail:\n{}", failed.len(), failed.join("\n"));
}
