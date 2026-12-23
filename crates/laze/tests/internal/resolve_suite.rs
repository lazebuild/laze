
use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
use std::path::Path;

use crate::common::loader::leak;
use crate::common::tree::{self, Value};
use crate::schemas::build_list as build;
use laze::schemas::{check, Error};
use laze::view::Arena;

const ROOT: &str = "example:case";

const BUILT_IN: [laze::Package<'static>; 2] = [laze::formats::meta::PACKAGE, laze::formats::layout::PACKAGE];

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("{key} is not a string"))
}

fn documents(c: &Value, key: &str) -> Vec<(String, Vec<u8>)> {
    let root = c.get("package").and_then(Value::as_str).unwrap_or(ROOT);
    let mut docs = vec![(root.to_string(), str_of(c, "schema").as_bytes().to_vec())];
    if let Some(Value::Object(m)) = c.get(key) {
        docs.extend(m.iter().map(|(n, d)| (n.clone(), d.as_str().expect("a document").as_bytes().to_vec())));
    }
    docs
}

fn parts(e: Error) -> (String, String, String) {
    (e.package, e.code.name().into(), e.pointer)
}

type Outcome = Result<String, (String, String, String)>;

/// Builds the root of the case as a host does.
fn run(c: &Value) -> Outcome {
    let root = c.get("package").and_then(Value::as_str).unwrap_or(ROOT);
    let text = str_of(c, "schema").as_bytes();
    if let Err(e) = laze::json::decode(TYPE_SCHEMA, text, &mut Arena::new()) {
        let mut at = Vec::new();
        laze::json::decode_pointer(text, e, &mut at);
        return Err((root.into(), e.code.name().into(), String::from_utf8(at).unwrap()));
    }
    let docs = documents(c, "imports");
    let l = leak(text, &docs[1..]).map_err(parts)?;
    l.check().unwrap_or_else(|e| panic!("check: {e}"));
    Ok(l.linked().schema.0.mem.iter().map(|b| format!("{b:02x}")).collect())
}

/// Compiles the document of the case against a build of the packages that it uses.
fn compile(c: &Value) -> Result<(), (String, String, String)> {
    let mut a = Arena::new();
    let doc = laze::json::decode(TYPE_SCHEMA, str_of(c, "schema").as_bytes(), &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap_or_else(|e| panic!("{e:?}"));
    let docs = documents(c, "given");
    let refs: Vec<_> = docs[1..].iter().map(|(_, t)| laze::json::decode(TYPE_SCHEMA, t, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap()).collect();
    let checked = check(a.get(doc));
    if let Some(e) = checked.error() {
        return Err(parts(e.clone()));
    }
    let given: Vec<_> = refs.into_iter().map(|r| a.get(r)).collect();
    let doc_of = |name: &str| match docs[1..].iter().position(|(n, _)| n == name) {
        Some(i) => given[i],
        None => BUILT_IN.iter().map(|p| p.linked()).find(|l| l.package() == name).unwrap_or_else(|| panic!("no document of {name}")).schema,
    };
    let mut roots: Vec<String> = checked.uses().iter().map(|(_, to)| to.clone()).collect();
    roots.sort();
    roots.dedup();
    let root_docs: Vec<_> = roots.iter().map(|n| doc_of(n)).collect();
    let built = build(&root_docs, &given).unwrap_or_else(|e| panic!("{e}"));
    let schemas = laze::Schemas::new(built.iter().map(|c| c.linked()).collect());
    let list = schemas.list();
    let place = |name: &str| list.iter().position(|l| l.package() == doc_of(name).package().as_str()).unwrap() as u32;
    let imports: Vec<u32> = checked.uses().iter().map(|(_, to)| place(to)).collect();
    checked.compile(list, &imports).map(|_| ()).map_err(parts)
}

const FILE: &str = r#""ok":true,"file":""#;

fn update(path: &Path) {
    let text = std::fs::read_to_string(path).unwrap();
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let Some(at) = line.find(FILE) else {
            out.push_str(line);
            continue;
        };
        let c = tree::parse(line.trim_end().trim_end_matches(',').as_bytes()).unwrap();
        let file = run(&c).unwrap_or_else(|e| panic!("{}: {e:?}", str_of(&c, "name")));
        let end = line.rfind('"').unwrap();
        out.push_str(&line[..at + FILE.len()]);
        out.push_str(&file);
        out.push_str(&line[end..]);
    }
    std::fs::write(path, out).unwrap();
}

#[test]
fn resolve_suite() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/resolve");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    if std::env::var_os("LAZE_UPDATE").is_some() {
        files.iter().for_each(|f| update(f));
    }
    let (mut errs, mut n) = (Vec::new(), 0);
    for f in &files {
        let doc = tree::parse(&std::fs::read(f).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        for c in doc.get("cases").and_then(Value::as_array).unwrap() {
            n += 1;
            let name = format!("{}: {}", f.file_name().unwrap().to_string_lossy(), str_of(c, "name"));
            let want = c.get("error").map(|e| (str_of(e, "package").into(), str_of(e, "code").into(), str_of(e, "pointer").into()));
            let got = match c.get("given") {
                Some(_) => compile(c).map(|()| None),
                None => run(c).map(Some),
            };
            match (got, want) {
                (Err(got), Some(want)) if got != want => errs.push(format!("{name}: got {got:?}, want {want:?}")),
                (Ok(Some(file)), None) if file != str_of(c, "file") => errs.push(format!("{name}: file {file}, want {}", str_of(c, "file"))),
                (Ok(_), Some(e)) => errs.push(format!("{name}: builds, want {e:?}")),
                (Err(e), None) => errs.push(format!("{name}: fails {e:?}")),
                _ => {}
            }
        }
    }
    assert!(errs.is_empty(), "{} of {n} cases fail:\n{}", errs.len(), errs.join("\n"));
}
