mod counting;
#[allow(dead_code)]
#[path = "../tests/common/loader.rs"]
mod loader;
mod timing;

use std::fmt::Write as _;
use std::hint::black_box;
use std::path::Path;

pub(crate) use counting::ALLOCS;
use laze::values::Rules;
use laze::json::decode;
use laze::view::{Arena, View};
use laze::{Budget, Package, Type};
use timing::best;

fn rules_only(r: &Rules<'_>, work: &mut Arena, mem: &[u8], off: u32, n: u64) -> usize {
    let mut count = 0;
    r.violations(work, View::new(mem, off), n, &mut |_| {
        count += 1;
        Ok(())
    }, Budget::Untrusted)
    .unwrap();
    count
}

pub(crate) fn validate_rules(r: &Rules<'_>, work: &mut Arena, mem: &[u8], off: u32) -> usize {
    let mut count = 0;
    r.check(work, View::new(mem, off), &mut |_| {
        count += 1;
        Ok(())
    }, Budget::Untrusted)
    .unwrap();
    count
}

fn steps(r: &Rules<'_>, work: &mut Arena, mem: &[u8], off: u32, n: u64) -> u64 {
    r.violations(work, View::new(mem, off), n, &mut |_| Ok(()), Budget::Untrusted).unwrap().steps
}

const TYPES: &str = r#"{
  "$schema": "laze:schema", "$package": "example:case",
  "author": { "$type": "record", "givenName": "string", "familyName": "string" },
  "book": {
    "$type": "record",
    "path": "string",
    "isbn": {
      "$type": "list",
      "of": "string",
      "$rules": [{ "id": "isbn.required", "message": "a book needs an ISBN", "expression": "size(this) > 0" }]
    },
    "price": {
      "$type": "s32",
      "$rules": [{ "id": "price.non_negative", "message": "price must not be negative", "expression": "this >= 0" }]
    },
    "published": "bool",
    "edition": "s32",
    "author": { "$type": "list", "of": "author" }
  },
  "user": {
    "$type": "record",
    "name": {
      "$type": "string",
      "$rules": [
        { "id": "string.min_len", "expression": "size(this) >= 1" },
        { "id": "string.max_len", "message": "at most 5 characters", "expression": "size(this) <= 5" }
      ]
    },
    "password": "string",
    "confirmPassword": "string",
    "$rules": [{
      "id": "password.confirmation",
      "message": "password and confirmation must match",
      "expression": "this.password == this.confirmPassword"
    }]
  },
  "getBookRequest": {
    "$type": "record",
    "path": {
      "$type": "string",
      "$rules": [{
        "id": "path.pattern",
        "expression": "this.startsWith('publishers/') && this.contains('/books/')"
      }]
    }
  },
  "email": {
    "$type": "string",
    "$rules": [{ "id": "email", "expression": "this.matches('^[a-z0-9.]+@[a-z0-9-]+(\\\\.[a-z0-9-]+)+$')" }]
  },
  "scores": { "$type": "list", "of": "s64", "$rules": [{ "id": "scores.all", "expression": "this.all(x, x >= 0)" }] },
  "doubled": { "$type": "list", "of": "s64", "$rules": [{ "id": "doubled.all", "expression": "this.all(x, x * 2 + 1 - x >= 0)" }] },
  "small": { "$type": "list", "of": { "$type": "s64", "$rules": [{ "id": "small.max", "expression": "this < 1000" }] } },
  "ids": { "$type": "list", "of": "s64", "$rules": [{ "id": "ids.in", "expression": "999 in this" }] }
}"#;

fn link(text: &[u8], files: &Path) -> Package<'static> {
    let api = std::fs::read(files.join("api.json")).unwrap();
    loader::leak(text, &[("example:api".into(), api)]).unwrap_or_else(|e| panic!("{e}"))
}

fn build_link(root: &[u8], docs: &[(String, Vec<u8>)]) {
    black_box(loader::build_by_name(root, |n| Ok(docs.iter().find(|(m, _)| m == n).unwrap().1.clone())).unwrap_or_else(|e| panic!("{e}")));
}

fn repeat(n: usize, item: &str) -> String {
    (0..n).map(|i| item.replace("{i}", &i.to_string())).collect::<Vec<_>>().join(",")
}

pub(crate) struct Workload {
    pub(crate) name: &'static str,
    pub(crate) ty: Type<'static>,
    pub(crate) json: String,
    pub(crate) violations: usize,
}

pub(crate) fn workloads() -> Vec<Workload> {
    let linked_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/gen/linked");
    let types = link(TYPES.as_bytes(), &linked_dir);
    let library = link(&std::fs::read(linked_dir.join("library.json")).unwrap(), &linked_dir);
    let ty = |l: Package<'static>, name: &str| l.get(name).unwrap_or_else(|| panic!("no type {name}"));
    vec![
        Workload {
            name: "book, 100 isbns and authors",
            ty: ty(types, "book"),
            json: format!(
                r#"{{"path":"","isbn":[{}],"price":-1,"published":false,"edition":0,"author":[{}]}}"#,
                repeat(100, r#""978""#),
                repeat(100, r#"{"givenName":"Terry","familyName":""}"#)
            ),
            violations: 1,
        },
        Workload { name: "user", ty: ty(types, "user"), json: r#"{"name":"","password":"x","confirmPassword":""}"#.into(), violations: 2 },
        Workload {
            name: "linked shelf, 100 books",
            ty: ty(library, "shelf"),
            json: format!(
                r#"{{"name":"fiction","books":[{}],"byIsbn":{{"9780441013593":{{"title":"Dune","tags":[],"format":"ebook"}}}},"short":"sf"}}"#,
                repeat(100, r#"{"title":"Dune {i}","tags":["sf","classic"],"format":"paper"}"#)
            ),
            violations: 0,
        },
        Workload {
            name: "startsWith && contains",
            ty: ty(types, "getBookRequest"),
            json: r#"{"path":"publishers/penguin/books/dune"}"#.into(),
            violations: 0,
        },
        Workload {
            name: "matches",
            ty: ty(types, "email"),
            json: r#""ada.lovelace@analytical-engine.example.org""#.into(),
            violations: 0,
        },
        Workload {
            name: "all, 1000 elements",
            ty: ty(types, "scores"),
            json: format!("[{}]", repeat(1000, "{i}")),
            violations: 0,
        },
        Workload {
            name: "arithmetic, 1000 elements",
            ty: ty(types, "doubled"),
            json: format!("[{}]", repeat(1000, "{i}")),
            violations: 0,
        },
        Workload {
            name: "a rule on each of 1000 elements",
            ty: ty(types, "small"),
            json: format!("[{}]", repeat(1000, "{i}")),
            violations: 0,
        },
        Workload { name: "in, 1000 elements", ty: ty(types, "ids"), json: format!("[{}]", repeat(1000, "{i}")), violations: 0 },
    ]
}

pub(crate) fn allocs(mut f: impl FnMut()) -> f64 {
    f();
    let before = ALLOCS.get();
    for _ in 0..100 {
        f();
    }
    (ALLOCS.get() - before) as f64 / 100.0
}

fn main() {
    let filter: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
    let mut table = String::from(
        "| workload | bytes | compile ns | allocs | rules ns | allocs | steps | validate+rules ns | allocs |\n\
         | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n",
    );
    for w in workloads() {
        if !filter.is_empty() && !filter.iter().any(|f| w.name.contains(f.as_str())) {
            continue;
        }
        let mut a = Arena::new();
        let off = decode(w.ty, w.json.as_bytes(), &mut a).unwrap_or_else(|e| panic!("{e}"));
        let mem = a.as_bytes();
        let n = w.ty.validate(&mut Arena::new(), View::new(mem, off)).unwrap();
        let r = Rules::new(w.ty).unwrap();
        let mut work = Arena::new();
        assert_eq!(rules_only(&r, &mut work, mem, off, n), w.violations, "{}", w.name);
        assert_eq!(validate_rules(&r, &mut work, mem, off), w.violations, "{}", w.name);

        let mut c = || drop(black_box(Rules::new(black_box(w.ty))));
        let (compile_ns, compile_allocs) = (best(&mut c), allocs(&mut c));
        let mut ro = || assert_eq!(rules_only(&r, &mut work, black_box(mem), off, n), w.violations);
        let (rules_ns, rules_allocs) = (best(&mut ro), allocs(&mut ro));
        let steps = steps(&r, &mut work, mem, off, n);
        let mut vr = || assert_eq!(validate_rules(&r, &mut work, black_box(mem), off), w.violations);
        let (vr_ns, vr_allocs) = (best(&mut vr), allocs(&mut vr));
        let _ = writeln!(
            table,
            "| {} | {n} | {compile_ns:.0} | {compile_allocs:.1} | {rules_ns:.0} | {rules_allocs:.1} | {steps} | {vr_ns:.0} | {vr_allocs:.1} |",
            w.name,
        );
    }
    print!("{table}");

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/gen/linked");
    let api = std::fs::read(dir.join("api.json")).unwrap();
    let docs = [("types (book, user, ...)", TYPES.as_bytes().to_vec()), ("library.json (shelf)", std::fs::read(dir.join("library.json")).unwrap())];
    let mut table = String::from("\n| document | bytes | build ns | allocs |\n| --- | ---: | ---: | ---: |\n");
    for (label, text) in &docs {
        let read = [("example:api".to_string(), api.clone())];
        let mut rl = || build_link(text, black_box(&read));
        let (ns, n) = (best(&mut rl), allocs(&mut rl));
        let _ = writeln!(table, "| {label} | {} | {ns:.0} | {n:.1} |", text.len());
    }
    print!("{table}");
}
