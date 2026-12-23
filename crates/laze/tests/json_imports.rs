#[allow(dead_code)]
mod common;

use laze::json::{decode, encode};
use common::loader::leak;
use laze::view::{Arena, View};
use laze::Type;

fn link(decls: &str, name: &str) -> Type<'static> {
    let package = |i: u32| format!("example:k{i:02}");
    let texts: Vec<(String, Vec<u8>)> = (0..65)
        .map(|i| (package(i), format!(r#"{{"$schema":"laze:schema","$package":"{}","s":"string","t":"s"}}"#, package(i)).into_bytes()))
        .collect();
    let uses: Vec<String> = (0..65).map(|i| format!(r#""k{i:02}":"{}""#, package(i))).collect();
    let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:r","$use":{{{}}},{decls}}}"#, uses.join(","));
    leak(doc.as_bytes(), &texts).unwrap().get(name).unwrap()
}

fn round_trip(t: Type<'_>, text: &str) {
    let (mut a, mut out) = (Arena::new(), Vec::new());
    let off = decode(t, text.as_bytes(), &mut a).unwrap();
    encode(&mut Arena::new(), t, View { mem: a.as_bytes(), off }, &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), text);
}

#[test]
fn nested_maps_keyed_from_many_schemas() {
    let maps: Vec<String> = (0..64)
        .map(|i| {
            let value = if i == 63 { "k64.s".to_string() } else { format!("m{:02}", i + 1) };
            format!(r#""m{i:02}":{{"$type":"map","key":"k{i:02}.s","value":"{value}"}}"#)
        })
        .collect();
    let text = format!(r#"{}"x"{}"#, r#"{"a":"#.repeat(64), "}".repeat(64));
    round_trip(link(&maps.join(","), "m00"), &text);
}

#[test]
fn nested_tags_from_many_schemas() {
    let variants: Vec<String> = (0..32)
        .map(|i| {
            let next = if i == 31 { "k64.s".to_string() } else { format!("v{:02}", i + 1) };
            format!(
                r#""v{i:02}":{{"$type":"variant","$json":{{"tag":"t","fallback":"other","shorthand":true}},"other":"r{i:02}"}},
                "r{i:02}":{{"$type":"record","t":"k{:02}.t","o":"k{:02}.s","n":"{next}"}}"#,
                2 * i,
                2 * i + 1
            )
        })
        .collect();
    let text = format!(r#"{}"x"{}"#, r#"{"t":"a","o":"b","n":"#.repeat(32), "}".repeat(32));
    round_trip(link(&variants.join(","), "v00"), &text);
}
