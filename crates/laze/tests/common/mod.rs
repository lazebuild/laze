pub mod given;
pub mod loader;
pub mod schemas;
pub mod sets;
pub mod tree;

use std::path::{Path, PathBuf};

use tree::Value;
use laze::link::{Refused, Source};
use laze::{Limits, Package, Type};

/// The directory of the conformance suite `name`.
pub fn dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance").join(name)
}

pub fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

pub fn hexs(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).map(|s| s.as_str().unwrap_or_else(|| panic!("{key} is not a string")))
}

/// A source that returns one byte for each read, so that every token is cut.
pub struct Trickle<'a>(pub &'a [u8]);

impl Source for Trickle<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
        let Some((&b, rest)) = self.0.split_first() else { return Ok(0) };
        (buf[0], self.0) = (b, rest);
        Ok(1)
    }
}

pub fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The files of cases in `dir`.
pub fn suites(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json") && !p.ends_with("schema.json"))
        .collect();
    files.sort();
    files
}

/// The schema of a file of cases in `dir`, and its types.
pub fn schema(dir: &Path, doc: &Value) -> (Package<'static>, Vec<Type<'static>>) {
    let file = doc.get("schema").and_then(Value::as_str).unwrap();
    let text = read(&dir.join(file));
    let name = loader::package_of(&text);
    let mut texts = vec![(name.clone(), text)];
    if let Some(Value::Object(imports)) = doc.get("imports") {
        texts.extend(imports.iter().map(|(n, f)| (n.clone(), read(&dir.join(f.as_str().expect("a path"))))));
    }
    let root = loader::leak(&texts[0].1, &texts).unwrap_or_else(|e| panic!("{file}: {e}"));
    root.check().unwrap();
    (root, declared(root))
}

pub fn name_index(root: Package<'static>, name: &str) -> u32 {
    let t = root.get(name).unwrap_or_else(|| panic!("no type {name}"));
    declared(root)
        .iter()
        .position(|&d| d == t)
        .expect("a data declaration") as u32
}

pub fn link_case(c: &Value) -> Result<Package<'static>, laze::schemas::Error> {
    let schema = c.get("schema").and_then(Value::as_str).expect("a case's schema").as_bytes();
    let name = loader::package_of(schema);
    let mut texts = vec![(name.clone(), schema.to_vec())];
    if let Some(Value::Object(imports)) = c.get("imports") {
        texts.extend(imports.iter().map(|(n, t)| (n.clone(), t.as_str().expect("a document").as_bytes().to_vec())));
    }
    loader::leak(&texts[0].1, &texts)
}

pub fn declared(root: Package<'static>) -> Vec<Type<'static>> {
    let names = root.linked().schema.declarations().entries();
    (0..root.linked().decl_count())
        .filter_map(|i| root.get(names.get(i).key().as_str()))
        .collect()
}

pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b))
            if a.len() == 1 && b.len() == 1 && a[0].0 == b[0].0 =>
        {
            match (a[0].0.as_str(), &a[0].1, &b[0].1) {
                ("map", Value::Array(x), Value::Array(y)) => {
                    let mut used = vec![false; y.len()];
                    x.len() == y.len()
                        && x.iter().all(|p| {
                            match (0..y.len()).find(|&j| !used[j] && same(p, &y[j])) {
                                Some(j) => {
                                    used[j] = true;
                                    true
                                }
                                None => false,
                            }
                        })
                }
                (_, x, y) => same(x, y),
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
        }
        _ => a == b,
    }
}

pub fn limits(v: &Value) -> Limits {
    let limit = |k: &str| v.get("limits").and_then(|l| l.get(k)).map(|n| n.as_u64().unwrap());
    Limits { steps: limit("steps").unwrap_or(u64::MAX), bytes: limit("bytes").unwrap_or(Limits::MAX_BYTES), output: 0, depth: 0 }
}

pub fn update() -> bool {
    std::env::var("LAZE_UPDATE").is_ok_and(|v| v == "1")
}

pub fn set(v: &mut Value, key: &str, x: Value) {
    let Value::Object(ms) = v else {
        panic!("not an object")
    };
    match ms.iter_mut().find(|(k, _)| k == key) {
        Some((_, old)) => *old = x,
        None => ms.push((key.into(), x)),
    }
}

pub fn number(n: u64) -> Value {
    Value::Number(n.to_string())
}

pub fn write_suite(path: &Path, cases: &[Value]) {
    let text = String::from_utf8(read(path)).unwrap();
    let header = text.lines().next().unwrap();
    let mut out = String::from(header);
    for (i, c) in cases.iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        compact(&mut out, c);
    }
    out.push_str("\n]}\n");
    std::fs::write(path, out).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

pub fn compact(out: &mut String, v: &Value) {
    json(out, v, ",", ":");
}

pub fn spaced(out: &mut String, v: &Value) {
    json(out, v, ", ", ": ");
}

fn json(out: &mut String, v: &Value, comma: &'static str, colon: &'static str) {
    enum Item<'a> {
        Value(&'a Value),
        Key(&'a str),
        Text(&'static str),
    }
    let mut work = vec![Item::Value(v)];
    while let Some(w) = work.pop() {
        match w {
            Item::Text(t) => out.push_str(t),
            Item::Key(k) => {
                string(out, k);
                out.push_str(colon);
            }
            Item::Value(Value::Null) => out.push_str("null"),
            Item::Value(Value::Bool(b)) => out.push_str(if *b { "true" } else { "false" }),
            Item::Value(Value::Number(n)) => out.push_str(n),
            Item::Value(Value::String(s)) => string(out, s),
            Item::Value(Value::Array(a)) => {
                out.push('[');
                work.push(Item::Text("]"));
                for (i, x) in a.iter().enumerate().rev() {
                    work.push(Item::Value(x));
                    if i > 0 {
                        work.push(Item::Text(comma));
                    }
                }
            }
            Item::Value(Value::Object(ms)) => {
                out.push('{');
                work.push(Item::Text("}"));
                for (i, (k, x)) in ms.iter().enumerate().rev() {
                    work.push(Item::Value(x));
                    work.push(Item::Key(k));
                    if i > 0 {
                        work.push(Item::Text(comma));
                    }
                }
            }
        }
    }
}

fn string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}
