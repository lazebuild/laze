use laze_cli::TemplateSet;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let schema = manifest.join("lib.json");
    let templates = manifest.join("../laze/templates/rust");
    for p in [&schema, &templates] {
        println!("cargo:rerun-if-changed={}", p.display());
    }
    let set = TemplateSet::read(&templates).unwrap();
    let dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let input = ("lib.json", &fs::read(&schema).unwrap()[..]);
    let links = [("laze:schema", "laze::formats::meta"), ("laze:program", "laze::formats::program")].map(|(p, m)| (p.to_string(), m.to_string()));
    let files = set.generate(input, &[], &links, &[]);
    for f in files.unwrap_or_else(|e| panic!("{e}")) {
        fs::write(dir.join(f.path), f.bytes).unwrap();
    }
}
