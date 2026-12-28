#[allow(dead_code)]
mod common;
#[path = "../benches/counting.rs"]
mod counting;

use counting::ALLOCS;
use laze::cbor::{self, EncodeOptions, Form};
use laze::json::{decode, decode_from, encode, encode_to};
use common::hex;
use common::tree::{self, Value};
use laze::view::{Arena, View};

struct Case {
    m: usize,
    ty: u32,
    to: u32,
    input: Result<Vec<u8>, (Vec<u8>, u32)>,
    name: String,
}

fn load() -> (Vec<Vec<laze::Type<'static>>>, Vec<Case>) {
    let (mut models, mut cases) = (Vec::new(), Vec::new());
    let dir = common::dir("json");
    for path in common::suites(&dir) {
        let doc = tree::parse(&common::read(&path)).unwrap();
        let (root, types) = common::schema(&dir, &doc);
        let ty = |c: &Value, k: &str| c.get(k).and_then(Value::as_str).map(|n| common::name_index(root, n));
        for (i, c) in doc.get("cases").and_then(Value::as_array).unwrap().iter().enumerate() {
            if c.get("invalid").is_some() {
                continue;
            }
            let str_of = |k: &str| c.get(k).and_then(Value::as_str);
            let input = match (str_of("inputHex"), str_of("input"), str_of("arena")) {
                (Some(h), _, _) => Ok(hex(h)),
                (None, Some(i), _) => Ok(i.as_bytes().to_vec()),
                (None, None, a) => Err((hex(a.unwrap()), c.get("root").and_then(Value::as_u64).unwrap() as u32)),
            };
            let t = ty(c, "type").unwrap();
            let name = format!("{} {i}", path.file_name().unwrap().to_string_lossy());
            cases.push(Case { m: models.len(), ty: t, to: ty(c, "encodeAs").unwrap_or(t), input, name });
        }
        models.push(types);
    }
    (models, cases)
}

#[test]
fn warm_codec_allocates_nothing() {
    let (tables, cases) = load();
    let (mut arena, mut again, mut work, mut out) = (Arena::new(), Arena::new(), Arena::new(), Vec::new());
    let mut pass = |counts: &mut Vec<u64>| {
        for c in &cases {
            let (ty, to) = (tables[c.m][c.ty as usize], tables[c.m][c.to as usize]);
            let before = ALLOCS.get();
            arena.clear();
            out.clear();
            let value = match &c.input {
                Ok(input) => {
                    let _ = decode_from(&mut work, ty, &mut &input[..], &mut arena);
                    arena.clear();
                    decode(ty, input, &mut arena).ok().map(|off| View { mem: arena.as_bytes(), off })
                }
                Err((bytes, off)) => Some(View { mem: bytes, off: *off }),
            };
            if let Some(v) = value {
                let _ = encode(&mut work, to, v, &mut out);
                for form in [Form::Map, Form::Array] {
                    out.clear();
                    if EncodeOptions::new().form(form).encode(&mut work, to, v, &mut out).is_ok() {
                        again.clear();
                        cbor::decode_from(&mut work, to, &mut &out[..], &mut again).unwrap();
                        again.clear();
                        cbor::decode(to, &out, &mut again).unwrap();
                    }
                }
            }
            counts.push(ALLOCS.get() - before);
        }
    };
    let (mut cold, mut warm) = (Vec::new(), Vec::new());
    pass(&mut cold);
    pass(&mut warm);
    let allocating: Vec<String> =
        cases.iter().zip(&warm).filter(|&(_, &n)| n > 0).map(|(c, n)| format!("{}: {n}", c.name)).collect();
    assert!(allocating.is_empty(), "warm cases allocate:\n{}", allocating.join("\n"));
    assert!(cold.iter().sum::<u64>() > 0);
}

#[test]
fn warm_encode_to_a_sink_allocates_nothing() {
    let l = common::loader::link(
        br#"{"$schema":"laze:schema","$package":"example:case",
        "pair":{"$type":"record","k":"string","v":"u32"},
        "pairs":{"$type":"list","of":"pair","$json":{"entries":true}}}"#,
    );
    let t = l.get("pairs").unwrap();
    let members: Vec<String> = (0..1000).rev().map(|i| format!(r#""k{i:04}":{i}"#)).collect();
    let json = format!("{{{}}}", members.join(","));
    let mut a = Arena::new();
    let off = decode(t, json.as_bytes(), &mut a).unwrap();
    let mut work = Arena::new();
    let mut n = 0;
    let mut pass = || {
        let before = ALLOCS.get();
        let mut count = |b: &[u8]| {
            n += b.len();
            Ok(())
        };
        encode_to(&mut work, t, View { mem: a.as_bytes(), off }, &mut count).unwrap();
        ALLOCS.get() - before
    };
    assert!(pass() > 0, "the first pass grows the work arena");
    assert_eq!(pass(), 0);
    assert_eq!(n, 2 * json.len());
}
