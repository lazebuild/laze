#[allow(dead_code)]
#[path = "common/given.rs"]
mod given;
#[allow(dead_code)]
#[path = "common/tree.rs"]
mod tree;

use given::Args;
use laze::values::Rules;
use laze::link::{Arg, ArgKind, Refused};
use laze::templates::{Instance, RenderError, Set};
use laze::view::{Arena, View};
use laze::{Budget, Limits, Linked, Package};

fn str_of<'a>(v: &'a tree::Value, key: &str) -> &'a str {
    v.get(key).and_then(tree::Value::as_str).unwrap_or_else(|| panic!("{key} is not a string"))
}

fn list<'a>(v: &'a tree::Value, key: &str) -> &'a [tree::Value] {
    v.get(key).map_or(&[], |l| l.as_array().unwrap_or_else(|| panic!("{key} is not an array")))
}

fn u64_of(v: &tree::Value, key: &str) -> u64 {
    v.get(key).and_then(tree::Value::as_u64).unwrap_or_else(|| panic!("{key} is not a number"))
}

fn unhex(s: &str) -> &'static [u8] {
    let b: Vec<u8> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect();
    Box::leak(b.into_boxed_slice())
}

struct Suite {
    doc: tree::Value,
    bundles: Vec<Package<'static>>,
    sets: Vec<(String, &'static [u8], Vec<Package<'static>>)>,
}

fn suite() -> Suite {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../conformance/program/template.json");
    let doc = tree::parse(&std::fs::read(path).unwrap()).unwrap();
    let mut list_of = Vec::new();
    for b in list(&doc, "bundles") {
        let imports: Vec<u32> = list(b, "imports").iter().map(|i| i.as_u64().unwrap() as u32).collect();
        let hash = Box::leak(str_of(b, "hash").to_string().into_boxed_str());
        list_of.push(Linked::embed(unhex(str_of(b, "file")), hash, imports.leak()));
    }
    let schemas: &'static [Linked<'static>] = list_of.leak();
    let bundles: Vec<Package<'static>> = (0..schemas.len() as u32).map(|schema| Package::new(schemas, schema)).collect();
    let sets = list(&doc, "sets")
        .iter()
        .map(|s| {
            let given = list(s, "bundles").iter().map(|i| bundles[i.as_u64().unwrap() as usize]).collect();
            (str_of(s, "name").to_string(), unhex(str_of(s, "program")), given)
        })
        .collect();
    Suite { doc, bundles, sets }
}

#[test]
fn load_says_to_compile_an_old_set_again() {
    let s = suite();
    let (_, program, given) = &s.sets[0];
    let v = 1;
    let again = format!("compile the set again, with a laze compile or library that writes version {v}");
    let load = |file: &[u8]| Set::load(file, given).err().unwrap().to_string();
    let mut old = program.to_vec();
    let at = laze::RESERVED as usize;
    old[at] = 3;
    assert_eq!(load(&old), format!("the set's program is of version 3, and this runtime reads version {v}: {again}"));
    old.truncate(at);
    assert_eq!(load(&old), format!("the set's program is not valid for version {v}, out_of_bounds at offset 8: {again}"));
}

#[test]
fn load_refuses_an_old_schema() {
    let v = 1;
    let mut old = laze::formats::program::BUNDLE.to_vec();
    let at = u32::from_le_bytes(old[28..32].try_into().unwrap()) as usize;
    old[40..].fill(0xff);
    old[at..at + 4].copy_from_slice(&3u32.to_le_bytes());
    let program = laze::formats::program::Program(laze::view::View { mem: &old, off: at as u32 });
    let l = [Linked { program, hash: "sha256:00", ..Linked::embed(laze::formats::program::BUNDLE, laze::formats::program::SCHEMA_HASH, &[]) }];
    let l = Package::new(&l, 0);
    let want = format!("the program of sha256:00 is of version 3, and this runtime reads version {v}: run laze gen on its schema again, with a laze that writes version {v}");
    assert_eq!(Rules::new(l.at(0)).err().unwrap().to_string(), want);
    let s = suite();
    assert_eq!(Set::load(s.sets[0].1, &[l]).err().unwrap().to_string(), want);
}

#[derive(Debug, PartialEq)]
struct Rendered {
    output: String,
    filtered: Vec<String>,
}

fn bundled(instance: &Instance<'_>, c: &tree::Value) -> (Result<Rendered, String>, (u64, u64)) {
    let (export, func) = str_of(c, "func").split_once('.').expect("a func as interface.member");
    let export = instance.export(export).expect("an export");
    let member = laze::link::Implementation::interface(&export).member(func).expect("a func");
    let args = Args::decode(&export, member, list(c, "args")).unwrap();
    let limits = match c.get("limits") {
        None => Budget::Untrusted,
        Some(l) => Budget::Fixed(Limits {
            steps: u64_of(l, "steps"),
            bytes: u64_of(l, "bytes"),
            output: u64_of(l, "output") as u32,
            depth: u64_of(l, "depth") as u32,
        }),
    };
    let (mut output, mut filtered) = (Vec::new(), Vec::new());
    let mut put = |v: View<'_>| -> Result<(), Refused> {
        filtered.push(laze::html::Report(v).to_string());
        Ok(())
    };
    let mut args = args.get();
    let i = laze::link::Implementation::interface(&export);
    let params = i.members().get(member).params();
    if params.iter().any(|p| i.at(p.type_()).arg_kind() == ArgKind::Sink) {
        args.push(Arg::Sink(&mut output));
    }
    if params.iter().any(|p| i.at(p.type_()).arg_kind() == ArgKind::Values) {
        args.push(Arg::Values(&mut put));
    }
    let r = export.func(func).expect("a func").render(&mut Arena::new(), &mut args, limits);
    drop(args);
    let spent = match &r {
        Ok(spent) | Err(RenderError::Limit { spent, .. } | RenderError::Failed { spent, .. }) => *spent,
        Err(RenderError::Arena | RenderError::Refused) => panic!("the work arena is unbounded, and the sinks take every write"),
    };
    let got = r.map(|_| Rendered { output: String::from_utf8(output).unwrap(), filtered }).map_err(|e| e.to_string());
    (got, (spent.steps, spent.bytes))
}

#[test]
fn template_json() {
    let s = suite();
    assert!(!s.bundles.is_empty());
    let (mut errs, mut n) = (Vec::new(), 0);
    for c in list(&s.doc, "cases") {
        n += 1;
        let name = str_of(c, "set");
        let (_, program, given) = s.sets.iter().find(|s| s.0 == name).expect("the case's set");
        let set: &'static Set<'static> = Box::leak(Box::new(Set::load(program, given).unwrap_or_else(|e| panic!("{name}: {e}"))));
        let hosts = given::hosts(set.imports(), &c.get("answers").cloned().unwrap_or(tree::Value::Object(Vec::new())));
        let (got, spent) = match Instance::new(set, &hosts) {
            Ok(instance) => bundled(&instance, c),
            Err(e) => (Err(e.to_string()), (0, 0)),
        };
        let want = match (c.get("output"), c.get("error")) {
            (Some(o), None) => {
                let filtered = list(c, "filtered").iter().map(|f| f.as_str().unwrap().to_string()).collect();
                Ok(Rendered { output: o.as_str().unwrap().to_string(), filtered })
            }
            (None, Some(e)) => Err(e.as_str().unwrap().to_string()),
            _ => panic!("{name}: a case has output or error"),
        };
        let want_spent = (u64_of(c, "steps"), u64_of(c, "bytes"));
        if got != want || spent != want_spent {
            errs.push(format!("{name}: got {got:?} spending {spent:?}, want {want:?} spending {want_spent:?}"));
        }
    }
    assert!(errs.is_empty(), "{} of {n} cases fail:\n{}", errs.len(), errs.join("\n"));
}
