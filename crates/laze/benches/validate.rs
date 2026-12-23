#[allow(dead_code)]
#[path = "../tests/common/loader.rs"]
mod loader;
mod timing;

use std::fmt::Write as _;
use std::hint::black_box;
use std::path::Path;

use laze::json::decode;
use laze::view::{Arena, View};
use laze::formats::{layout, meta};
use laze::{Type, RESERVED};
use timing::best;

fn linked() -> laze::Package<'static> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/gen/linked");
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
    loader::leak(&read("library.json"), &[("example:api".to_string(), read("api.json"))]).unwrap_or_else(|e| panic!("{e}"))
}

fn shelf(ty: Type<'_>) -> Arena {
    let mut json = String::from(r#"{"name":"fiction","books":["#);
    for i in 0..100 {
        let sep = if i > 0 { "," } else { "" };
        let _ = write!(json, r#"{sep}{{"title":"Dune {i}","tags":["sf","classic"],"format":"paper"}}"#);
    }
    json.push_str(r#"],"byIsbn":{"9780441013593":{"title":"Dune","tags":[],"format":"ebook"}},"short":"sf"}"#);
    let mut a = Arena::new();
    assert_eq!(decode(ty, json.as_bytes(), &mut a).unwrap(), RESERVED);
    a
}

fn main() {
    let filter: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
    let library = linked();
    let shelf_ty = library.get("shelf").unwrap();
    let shelf = shelf(shelf_ty);
    let small = loader::link(br#"{"$schema":"laze:schema","$package":"example:case","p":{"$type":"record","x":"u8"}}"#);
    let small_doc = small.linked().schema.0.off;

    let cases: [(&str, Type<'_>, &[u8], u32); 4] = [
        ("meta schema", meta::TYPE_SCHEMA, meta::BUNDLE, meta::PACKAGE.linked().schema.0.off),
        ("layout", layout::TYPE_LAYOUT, layout::BUNDLE, layout::PACKAGE.linked().layout.0.off),
        ("linked shelf, 100 books", shelf_ty, shelf.as_bytes(), RESERVED),
        ("small schema", meta::TYPE_SCHEMA, small.linked().schema.0.mem, small_doc),
    ];

    let mut table = String::from("| value | bytes | ns |\n| --- | ---: | ---: |\n");
    for (name, ty, mem, off) in cases {
        if !filter.is_empty() && !filter.iter().any(|f| name.contains(f.as_str())) {
            continue;
        }
        let work = &mut Arena::new();
        ty.validate(work, View { mem, off }).unwrap();
        let s = best(|| assert!(ty.validate(work, View { mem: black_box(mem), off }).is_ok()));
        let _ = writeln!(table, "| {name} | {} | {s:.0} |", mem.len());
    }
    print!("{table}");
}
