//! Writes what the Lean spec in `verify/spec` is compared with, to the directory given first:
//!
//! - `lists.json`: compiled schemas, each list with the names of its root's declarations.
//! - `values.bin`: as many values as the second argument says, most of them corrupted, with what
//!   `Type::validate` and `Type::copy` give for each.

#[allow(dead_code)]
#[path = "../tests/common/mod.rs"]
mod common;

use std::path::Path;

use common::loader::build_by_name;
use common::tree::{self, Value};
use laze::schemas::Built;
use laze::view::{Arena, ValidateError, View};

/// Types that hold those of the built-in packages, which use each other.
const LINKED: &str = r#"{"$schema":"laze:schema","$package":"example:linked",
"$use":{"bundle":"laze:bundle","html":"laze:html","layout":"laze:layout"},
"root":{"$type":"record","nodes":{"$type":"list","of":"layout.node"},"names":"json","byName":{"$type":"map","key":"string","value":"base"},"file":{"$type":"option","of":{"$type":"box","of":"bundle.compiled"}}},
"base":{"$type":"layout.nodeBase","$rules":[]},
"json":"layout.nodeJson"}"#;

/// A value of the `root` of [`LINKED`].
const ROOT: &str = r#"{"nodes":[
{"kind":"record","plain":false,"height":2,"align":4,"size":44,"expr":1,"shape":{"record":{"fields":[{"offset":0,"type":8},{"offset":8,"type":2}],"checks":[{"offset":0,"type":8,"levels":0,"kind":"string"}]}},"json":{"names":["id","name"],"slots":[1,0,2,0],"seed":3,"probes":2,"rest":1,"classes":[],"shift":30,"shorthand":false,"untagged":false,"entries":true}},
{"kind":"string","plain":false,"height":0,"align":4,"size":8,"expr":1,"shape":{"base":{"import":{"from":0,"decl":1}}}},
{"kind":"variant","plain":false,"height":1,"align":4,"size":8,"expr":1,"shape":{"variant":{"cases":[null,3],"discSize":1}}},
{"kind":"u32","plain":true,"height":0,"align":4,"size":4,"expr":1,"shape":{"leaf":null}}],
"names":{"names":["a"],"slots":[0,1],"seed":0,"probes":2,"tag":"kind","classes":[null,1],"shift":31,"shorthand":true,"untagged":false,"entries":false},
"byName":{"a":{"alias":2},"b":{"import":{"from":1,"decl":2}}}}"#;

/// The levels of [`nested`] values, on both sides of each limit.
const LEVELS: [u32; 10] = [1, 2, 3, 31, 32, 33, 62, 63, 64, 65];

/// The arena of a value of the type `name` of the last schema of `conformance/values`, with `levels`
/// values one inside another.
fn nested(name: &str, levels: u32) -> Vec<u8> {
    let mut words = vec![0, 0];
    for left in (0..levels).rev() {
        let (more, at) = ((left > 0) as u32, 4 * words.len() as u32);
        match name {
            "variants" | "payloads" | "nested" => words.extend([more, more * (at + 8)]),
            "lists" => words.extend([if left > 0 { at + 8 } else { 4 }, more]),
            "maps" if left > 0 => words.extend([at + 8, 1, left]),
            "maps" => words.extend([4, 0]),
            "options" => words.extend([more, more * (at + 12), 1 - more]),
            "node" => words.extend([left, more, more * (at + 12)]),
            _ => words.extend([if left > 0 { at + 12 } else { 4 }, more, 0x0201]),
        }
    }
    words.iter().flat_map(|w: &u32| w.to_le_bytes()).collect()
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// Makes one change to an arena, of a kind that often gives a value near a valid one.
fn corrupt(a: &mut Vec<u8>, rng: &mut Rng) {
    if a.len() < 4 {
        return;
    }
    let (at, from) = (rng.below(a.len()), rng.below(a.len()));
    let word = at.min(a.len() - 4) / 4 * 4;
    let old = u32::from_le_bytes(a[word..word + 4].try_into().unwrap());
    let new = match rng.below(6) {
        0 => return a[at] ^= 1 << rng.below(8),
        1 => return a[at] = [0, 1, 2, 4, 0x7f, 0x80, 0xff][rng.below(7)],
        2 => return a.swap(at, from),
        3 => return a.truncate(at),
        4 => rng.below(a.len() + 9) as u32,
        _ => old.wrapping_add([1, 4, 8, !0, !3, !7][rng.below(6)]),
    };
    a[word..word + 4].copy_from_slice(&new.to_le_bytes());
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex")).collect()
}

fn list(name: &str, built: &Built) -> String {
    let schemas = built.schemas();
    let bundle = |file: &[u8], imports: &[u32]| {
        let hex: String = file.iter().map(|b| format!("{b:02x}")).collect();
        format!(r#"{{"imports":{imports:?},"file":"{hex}"}}"#)
    };
    let bundles: Vec<String> = built.compiled().iter().zip(schemas.list()).map(|(c, l)| bundle(&c.file, l.imports)).collect();
    let root = schemas.list().last().expect("a root");
    let names: Vec<&str> = root.schema.declarations().iter().map(|d| d.key().as_str()).collect();
    format!(r#"{{"name":{name:?},"bundles":[{}],"names":{names:?}}}"#, bundles.join(","))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, count] = &args[..] else { panic!("usage: spec_values <dir> <count>") };
    let (out, count): (&Path, usize) = (out.as_ref(), count.parse().expect("a count"));
    let suites = common::dir().join("..");
    let suite = |name: &str| tree::parse(&common::read(&suites.join(name))).expect("a suite");
    let text = |v: &Value, key: &str| v.get(key).and_then(|s| s.as_str()).expect("a string").to_string();
    let int = |v: &Value, key: &str| v.get(key).and_then(|n| n.as_u64()).expect("a number") as u32;
    let none = |name: &str| Err(format!("no document of {name}"));

    // The schemas of `conformance/values` come first, so a case's schema is its place here.
    let schemas = suite("values/schemas.json");
    let docs = schemas.get("schemas").and_then(|s| s.as_array()).expect("schemas").iter().map(|d| d.as_str().expect("a document"));
    let builds: Vec<Built> = docs.chain([LINKED]).map(|d| build_by_name(d.as_bytes(), none).expect("a build")).collect();
    let mut lists: Vec<String> = builds.iter().enumerate().map(|(i, b)| list(&format!("values/{i}"), b)).collect();
    for file in ["types", "identity", "rules", "json", "docs", "imports", "versions", "limits"] {
        let cases = suite(&format!("resolve/{file}.json"));
        for c in cases.get("cases").and_then(|c| c.as_array()).expect("cases") {
            if c.get("file").is_some() {
                let fetch = |n: &str| c.get("imports").and_then(|i| i.get(n)?.as_str()).map(|d| d.as_bytes().to_vec()).ok_or("no document".into());
                let built = build_by_name(text(c, "schema").as_bytes(), fetch).expect("a build");
                lists.push(list(&format!("resolve/{file}: {}", text(c, "name")), &built));
            }
        }
    }
    std::fs::write(out.join("lists.json"), format!(r#"{{"lists":[{}]}}"#, lists.join(","))).expect("lists.json");

    let place = |s: usize, name: &str| {
        let schemas = builds[s].schemas();
        let root = schemas.list().last().expect("a root");
        root.schema.declarations().iter().position(|d| d.key().as_str() == name).expect("a declaration") as u32
    };
    let cases = suite("values/cases.json");
    let mut seeds: Vec<(usize, String, Vec<u8>, u32)> = Vec::new();
    for c in cases.get("cases").and_then(|c| c.as_array()).expect("cases") {
        seeds.push((int(c, "schema") as usize, text(c, "type"), unhex(&text(c, "arena")), int(c, "root")));
    }
    let suite_seeds = seeds.len();
    for name in ["node", "lists", "maps", "records", "variants", "payloads", "nested", "options"] {
        seeds.extend(LEVELS.map(|n| (builds.len() - 2, name.to_string(), nested(name, n), 8)));
    }

    let (linked, mut arena) = (builds.len() - 1, Arena::new());
    let schemas = builds[linked].schemas();
    let root = schemas.at(schemas.list().len() as u32 - 1).and_then(|p| p.get("root")).expect("the root");
    let off = laze::json::decode(root, ROOT.as_bytes(), &mut arena).expect("a value");
    seeds.push((linked, "root".to_string(), arena.as_bytes().to_vec(), off));

    let (mut rng, mut work, mut bytes) = (Rng(0x9e37_79b9_7f4a_7c15), Arena::new(), Vec::new());
    for i in 0..count {
        // Each seed as it is, then changed ones. Half are of the suite, a quarter are nested and a
        // quarter are linked.
        let k = match i % 4 {
            _ if i < seeds.len() => i,
            0 => suite_seeds + rng.below(seeds.len() - 1 - suite_seeds),
            1 => seeds.len() - 1,
            _ => rng.below(suite_seeds),
        };
        let (s, name, arena, root) = &seeds[k];
        let mut arena = arena.clone();
        for _ in 0..if i < seeds.len() { 0 } else { 1 + rng.below(3) } {
            corrupt(&mut arena, &mut rng);
        }
        let schemas = builds[*s].schemas();
        let ty = schemas.at(schemas.list().len() as u32 - 1).expect("a root").get(name).expect("a type");
        let v = View { mem: &arena, off: *root };
        let mut copy = Arena::new();
        let (code, at, size) = match ty.validate(&mut work, v) {
            Ok(size) => ("", ty.copy(v, &mut copy).expect("room"), size as u32),
            Err(ValidateError::Invalid(e)) => (e.code.name(), e.offset, 0),
            Err(ValidateError::Arena) => panic!("a work arena without a maximum"),
        };
        let copied: &[u8] = if code.is_empty() { copy.as_bytes() } else { &[] };
        bytes.extend([*s as u32, place(*s, name), *root, at, size].iter().flat_map(|w| w.to_le_bytes()));
        for blob in [code.as_bytes(), &arena, copied] {
            bytes.extend((blob.len() as u32).to_le_bytes());
            bytes.extend(blob);
        }
    }
    std::fs::write(out.join("values.bin"), bytes).expect("values.bin");
}
