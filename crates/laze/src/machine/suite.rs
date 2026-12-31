use crate::Budget;
use crate::common;

use std::path::{Path, PathBuf};

use laze::machine::check::{CheckError, Rules};
use laze::formats::bundle::Compiled;
use laze::machine::Spent;
use common::tree::{self, Value};
use laze::view::{Arena, View};
use laze::Package;

fn suite(dir: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance").join(dir)
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("{key} is not a string"))
}

fn u64_of(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or_else(|| panic!("{key} is not a number"))
}

fn hex(b: &[u8]) -> Value {
    Value::String(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn unhex(s: &str) -> &'static [u8] {
    let b: Vec<u8> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect();
    Box::leak(b.into_boxed_slice())
}

fn object(ms: Vec<(&str, Value)>) -> Value {
    Value::Object(ms.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

#[derive(Default)]
struct Bundles {
    out: Vec<Value>,
    hashes: Vec<&'static str>,
}

impl Bundles {
    fn add(&mut self, l: Package<'static>) -> usize {
        let mut work = vec![l];
        while let Some(&l) = work.last() {
            if self.hashes.contains(&l.linked().hash) {
                work.pop();
                continue;
            }
            let imports: Vec<_> = (0..l.linked().imports.len() as u32).map(|i| l.import(i)).collect();
            let missing: Vec<_> = imports.iter().copied().filter(|i| !self.hashes.contains(&i.linked().hash)).collect();
            if !missing.is_empty() {
                work.extend(missing);
                continue;
            }
            let imports = imports.iter().map(|i| common::number(self.index(i.linked().hash) as u64)).collect();
            self.out.push(object(vec![
                ("hash", Value::String(l.linked().hash.into())),
                ("imports", Value::Array(imports)),
                ("file", hex(l.linked().schema.0.mem)),
            ]));
            self.hashes.push(l.linked().hash);
            work.pop();
        }
        self.index(l.linked().hash)
    }

    fn index(&self, hash: &str) -> usize {
        self.hashes.iter().position(|&h| h == hash).unwrap()
    }
}

fn write(name: &str, bundles: &Bundles, cases: &[Value]) {
    let mut out = String::from("{\"bundles\":[");
    for (i, b) in bundles.out.iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        common::compact(&mut out, b);
    }
    out.push_str("\n],\"cases\":[");
    for (i, c) in cases.iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        common::compact(&mut out, c);
    }
    out.push_str("\n]}\n");
    let path = suite("program").join(name);
    if common::update() {
        std::fs::write(path, out).unwrap();
    } else {
        assert!(common::read(&path) == out.as_bytes(), "{name} is not what the suites give: run with LAZE_UPDATE=1");
    }
}

fn from_rules(name: &str) {
    let doc = tree::parse(&common::read(&suite("rules").join(name))).unwrap();
    let mut bundles = Bundles::default();
    let mut cases = Vec::new();
    for c in doc.get("cases").and_then(Value::as_array).unwrap() {
        let l = common::link_case(c).unwrap();
        let t = l.get(str_of(c, "type")).unwrap();
        let pad = |i: usize| c.get("pad").map_or(0, |p| p.as_array().unwrap()[i].as_u64().unwrap() as u32);
        let mut a = Arena::new();
        a.alloc_raw(pad(0), 1).unwrap();
        let off = laze::json::decode(t, str_of(c, "input").as_bytes(), &mut a).unwrap();
        a.alloc_raw(pad(1), 1).unwrap();
        let mut o = vec![
            ("bundle", common::number(bundles.add(l) as u64)),
            ("type", Value::String(str_of(c, "type").into())),
            ("arena", hex(a.as_bytes())),
            ("root", common::number(off as u64)),
        ];
        o.extend(["violations", "error", "steps", "bytes"].into_iter().filter_map(|k| Some((k, c.get(k)?.clone()))));
        cases.push(object(o));
    }
    write(name, &bundles, &cases);
}

/// Writes the file `name` from the document of the same name in `schemas`, which holds the rules of
/// its cases, and from its own cases.
fn from_schema(name: &str) {
    let l = common::loader::link(&common::read(&suite("program/schemas").join(name)));
    let doc = tree::parse(&common::read(&suite("program").join(name))).unwrap();
    let mut bundles = Bundles::default();
    bundles.add(l);
    let mut cases = doc.get("cases").and_then(Value::as_array).unwrap().to_vec();
    if common::update() {
        for c in &mut cases {
            let rules = Rules::new(l.get(str_of(c, "type")).unwrap()).unwrap();
            let view = View { mem: unhex(str_of(c, "arena")), off: u64_of(c, "root") as u32 };
            let spent = match rules.check(&mut Arena::new(), view, &mut |_| Ok(()), Budget::Untrusted) {
                Ok(spent) | Err(CheckError::Limit { spent, .. }) => spent,
                Err(e) => panic!("{e}"),
            };
            common::set(c, "steps", common::number(spent.steps));
            common::set(c, "bytes", common::number(spent.bytes));
        }
    }
    write(name, &bundles, &cases);
}

fn load(doc: &Value) -> Vec<Package<'static>> {
    let mut list = Vec::new();
    for b in doc.get("bundles").and_then(Value::as_array).unwrap() {
        let imports: Vec<u32> = b.get("imports").and_then(Value::as_array).unwrap().iter().map(|i| i.as_u64().unwrap() as u32).collect();
        let hash = Box::leak(str_of(b, "hash").to_string().into_boxed_str());
        list.push(crate::Linked::embed(unhex(str_of(b, "file")), hash, imports.leak()));
    }
    let schemas: &'static [crate::Linked<'static>] = list.leak();
    (0..schemas.len() as u32).map(|schema| Package { schemas, schema }).collect()
}

fn run(bundles: &[Package<'static>], c: &Value) -> Option<String> {
    if let Some(file) = c.get("file").and_then(Value::as_str) {
        let got = Compiled::open(unhex(file), &mut crate::view::Arena::new()).err().map(|e| e.code());
        let want = c.get("error").map(|e| str_of(e, "code"));
        return (got != want).then(|| format!("got {got:?}, want {c:?}"));
    }
    let l = bundles[u64_of(c, "bundle") as usize];
    let mem = unhex(str_of(c, "arena"));
    let root = u64_of(c, "root") as u32;
    let want = Spent { steps: u64_of(c, "steps"), bytes: u64_of(c, "bytes") };
    let mut vs = Vec::new();
    let rules = Rules::new(l.get(str_of(c, "type")).unwrap()).unwrap();
    let got = rules.check(&mut Arena::new(), View { mem, off: root }, &mut |v| {
        vs.push((v.path(), v.rule(), if v.eval_error { "eval_error" } else { v.message() }));
        Ok(())
    }, Budget::Untrusted);
    let (stop, spent) = match &got {
        Ok(spent) => (None, *spent),
        Err(CheckError::Limit { limit, path, spent }) => (Some((limit.name(), path.as_str())), *spent),
        Err(e) => panic!("{e}"),
    };
    let errs = (vs.iter().map(|(path, rule, message)| (path.as_str(), *rule, *message)))
        .ne(c.get("violations").and_then(Value::as_array).unwrap().iter().map(|v| (str_of(v, "path"), str_of(v, "rule"), str_of(v, "message"))));
    let want_stop = c.get("error").map(|e| (str_of(e, "code"), str_of(e, "path")));
    (errs || stop != want_stop || spent != want).then(|| format!("got {:?}, want {c:?}", (vs, got)))
}

#[test]
fn program_suite() {
    let mut rules: Vec<_> = std::fs::read_dir(suite("rules")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    rules.retain(|n| n.ends_with(".json") && n != "meta.json");
    rules.sort();
    for name in &rules {
        from_rules(name);
    }
    for e in std::fs::read_dir(suite("program/schemas")).unwrap() {
        from_schema(&e.unwrap().file_name().into_string().unwrap());
    }
    let mut files: Vec<_> = std::fs::read_dir(suite("program")).unwrap().map(|e| e.unwrap().path()).collect();
    files.retain(|p| p.extension().is_some_and(|x| x == "json") && !p.ends_with("template.json"));
    files.sort();
    assert!(!files.is_empty());
    let (mut errs, mut n) = (Vec::new(), 0);
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy();
        let doc = tree::parse(&common::read(f)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let bundles = load(&doc);
        for (i, c) in doc.get("cases").and_then(Value::as_array).unwrap().iter().enumerate() {
            n += 1;
            errs.extend(run(&bundles, c).map(|e| format!("{name} case {i}: {e}")));
        }
    }
    assert!(errs.is_empty(), "{} of {n} cases fail:\n{}", errs.len(), errs.join("\n"));
}
