use laze::view::View;
use laze::formats::layout::NodeKind;
use laze::formats::meta::{self, TypeCase};

#[test]
fn schema_reads_itself() {
    meta::PACKAGE.check().unwrap();
    let t = meta::PACKAGE.get("schema").unwrap().deref();
    assert_eq!(t.node().kind(), NodeKind::Record);
    let Some(TypeCase::Record(r)) = t.expr().map(|x| x.case()) else { panic!("not a record") };
    let f = r.fields().iter().find(|f| f.name() == "declarations").unwrap();
    assert_eq!(f.type_().json_name().map(|n| n.as_str()), Some("..."));
}

#[test]
fn schema_json_matches_spec() {
    for (name, ours) in [
        ("schema.json", laze::schemas::SCHEMA_JSON),
        ("layout.json", include_str!("../src/schemas/layout.json")),
        ("program.json", include_str!("../src/schemas/program.json")),
        ("bundle.json", include_str!("../src/schemas/bundle.json")),
    ] {
        let path = format!("{}/../../spec/{name}", env!("CARGO_MANIFEST_DIR"));
        let spec = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert!(spec == ours, "our {name} differs from {path}");
    }
}

#[test]
fn version_is_the_spec_one() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/bundle.md");
    let spec = std::fs::read_to_string(path).unwrap();
    let row = "| 4 to 5 | the file format version, a little-endian `u16`, ";
    let rest = spec.split_once(row).expect("the File table gives the version").1;
    let version = rest.split_once(" |").unwrap().0;
    assert_eq!(version.parse(), Ok(u16::from_le_bytes([laze::COMPILED_HEADER[4], laze::COMPILED_HEADER[5]])));
    assert_eq!(laze::COMPILED_HEADER[..6], laze::PROGRAM_HEADER[..6]);
}

#[test]
fn version_names_its_schemas() {
    let schemas = [laze::formats::bundle::SCHEMA_HASH, laze::formats::layout::SCHEMA_HASH, laze::formats::program::SCHEMA_HASH];
    let pinned = [
        "sha256:bbefa41c8bc13c9d42bae1ffbf455631ef8e9b42151627e317d49d18ec454302",
        "sha256:09fdb7629918fd36588cd18d6035d619ad2b6f81373b949114abf7796f0291e2",
        "sha256:78e7b61885e10b651bb2a7ab5f22057321ac4eb76b7e6300eed87a7430fdc3f8",
    ];
    assert_eq!((laze::COMPILED_HEADER[4], schemas), (2, pinned));
}

#[test]
fn files_are_canonical() {
    for (file, hash) in [
        (laze::formats::meta::BUNDLE, laze::formats::meta::SCHEMA_HASH),
        (laze::formats::layout::BUNDLE, laze::formats::layout::SCHEMA_HASH),
        (laze::formats::program::BUNDLE, laze::formats::program::SCHEMA_HASH),
        (laze::formats::bundle::BUNDLE, laze::formats::bundle::SCHEMA_HASH),
    ] {
        let c = laze::formats::bundle::Compiled::open(file, &mut laze::view::Arena::new()).unwrap();
        assert_eq!(c.hash().as_str(), hash);
        let mut a = laze::view::Arena::new();
        laze::formats::bundle::TYPE_COMPILED.copy(View { mem: file, off: laze::RESERVED }, &mut a).unwrap();
        assert!(a.as_bytes()[8..] == file[8..]);
    }
}
