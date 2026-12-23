#[allow(dead_code)]
mod common;

use std::collections::BTreeMap;

use std::path::{Path, PathBuf};

use common::loader;
use common::schemas;
use common::given::{self, Args};
use common::sets;
use common::tree::{self, Value};
use laze::link::{Arg, Implementation};
use laze::templates::{Instance, Mode, RenderError};
use laze::view::Arena;
use laze::{Budget, Limits, Package, Type};

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("{key} is not a string"))
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).map_or(&[], |l| l.as_array().unwrap_or_else(|| panic!("{key} is not an array")))
}

fn hex(b: &[u8]) -> Value {
    Value::String(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn schema_docs(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut docs = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap_or_else(|e| panic!("{}: {e}", d.display())) {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "json") {
                let text = std::fs::read(&p).unwrap();
                docs.push((loader::package_of(&text), text));
            }
        }
    }
    docs
}

fn object(ms: Vec<(&str, Value)>) -> Value {
    Value::Object(ms.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn suite(dir: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance").join(dir)
}

#[derive(Debug, PartialEq)]
struct Rendered {
    output: String,
    filtered: Vec<String>,
}

struct Got {
    result: Result<Rendered, String>,
    spent: Option<(u64, u64)>,
    bundled: Option<(Vec<u8>, Vec<u64>, Value)>,
}

fn run(docs: &[(String, Vec<u8>)], doc: &Value, c: &Value, bundles: &mut Vec<Package<'static>>) -> Got {
    let failed = |e: String| Got { result: Err(e), spent: None, bundled: None };
    let set = doc.get("sets").and_then(|s| s.get(str_of(c, "set"))).unwrap_or_else(|| panic!("no set {}", str_of(c, "set")));
    let Some(Value::Object(sources)) = set.get("sources") else { panic!("a set's sources") };
    let sources: Vec<(&str, &str)> = sources.iter().map(|(n, s)| (n.as_str(), s.as_str().expect("a source"))).collect();
    let package = set.get("package").expect("a set's package");
    let package = package.to_string();
    let l = match loader::leak(package.as_bytes(), docs) {
        Ok(l) => l,
        Err(e) => return failed(e.to_string()),
    };
    let mode = match str_of(set, "mode") {
        "text" => Mode::Text,
        "html" => Mode::Html,
        m => panic!("a mode of text or html, not {m}"),
    };
    let program = match sets::compile(mode, l, &sources) {
        Ok(p) => p,
        Err(e) => return failed(e.to_string()),
    };
    let set = sets::set_in(mode, l, &sources).expect("a set that compiled");
    let mut used = Vec::new();
    schemas::add(l, &mut used);
    used.iter().for_each(|&s| schemas::add(s, bundles));
    let given: Vec<u64> = used.iter().map(|s| bundles.iter().position(|b| b.linked().hash == s.linked().hash).unwrap() as u64).collect();
    let hosts = given::hosts(set.imports(), &c.get("answers").cloned().unwrap_or(Value::Object(Vec::new())));
    let instance = match Instance::new(set, &hosts) {
        Ok(i) => &*Box::leak(Box::new(i)),
        Err(e) => return failed(e.to_string()),
    };
    let (export, func) = str_of(c, "func").split_once('.').expect("a func as interface.member");
    let export = instance.export(export).unwrap_or_else(|| panic!("no export {export}"));
    let member = sets::export_member(&export, func);
    if member == u32::MAX {
        return failed(format!("{} has no func {func}", export.interface().name()));
    }
    let params = export.interface().members().get(member).params();
    let args = match Args::decode(&export, member, list(c, "args")) {
        Ok(a) => a,
        Err(e) => return failed(e),
    };
    let args = args.get();
    let budget = match c.get("limits") {
        None => Budget::Untrusted,
        Some(m) => {
            let get = |k: &str| m.get(k).map(|v| v.as_u64().unwrap_or_else(|| panic!("limits.{k}")));
            let n = match (get("steps"), get("bytes")) {
                (Some(_), Some(_)) => 0,
                _ => args.iter().enumerate().map(|(j, a)| 8 + size(a, || export.interface().at(params.get(j as u32).type_()))).sum(),
            };
            let mut limits = Limits::untrusted(n);
            limits.steps = get("steps").unwrap_or(limits.steps);
            limits.bytes = get("bytes").unwrap_or(limits.bytes);
            limits.output = get("output").map_or(limits.output, |v| v as u32);
            limits.depth = get("depth").map_or(limits.depth, |v| v as u32);
            Budget::Fixed(limits)
        }
    };
    let bundled = Some((program, given, bundled(c, budget)));
    let mut filtered = Vec::new();
    let mut out = Vec::new();
    let mut work = Arena::new();
    let r = sets::render_to(&export, member, &args, budget, &mut work, &mut out, &mut filtered);
    let spent = match &r {
        Ok(spent) | Err(RenderError::Limit { spent, .. } | RenderError::Failed { spent, .. }) => *spent,
        Err(RenderError::Arena | RenderError::Refused) => panic!("the work arena is unbounded, and the sinks take every write"),
    };
    let spent = Some((spent.steps, spent.bytes));
    let output = String::from_utf8(out).unwrap();
    let result = r.map(|_| Rendered { output, filtered }).map_err(|e| e.to_string());
    Got { result, spent, bundled }
}

fn bundled(c: &Value, budget: Budget) -> Value {
    let mut o = vec![("set", Value::Null)];
    for k in ["answers", "func", "args"] {
        if let Some(v) = c.get(k) {
            o.push((k, v.clone()));
        }
    }
    if let Budget::Fixed(l) = budget {
        let n = |x: u64| common::number(x);
        o.push(("limits", object(vec![("steps", n(l.steps)), ("bytes", n(l.bytes)), ("output", n(l.output as u64)), ("depth", n(l.depth as u64))])));
    }
    for k in ["output", "filtered", "error", "steps", "bytes"] {
        if let Some(v) = c.get(k) {
            o.push((k, v.clone()));
        }
    }
    object(o)
}

fn size<'t>(a: &Arg, t: impl FnOnce() -> Type<'t>) -> u64 {
    match *a {
        Arg::Scalar(_) => 0,
        Arg::Text(x) => x.len() as u64,
        Arg::Bytes(b) => b.len() as u64,
        Arg::Value(v) => t().validate(&mut Arena::new(), v).unwrap(),
        Arg::Sink(_) | Arg::Values(_) | Arg::Source(_) => unreachable!("a template takes no sink or source"),
    }
}

#[derive(Default)]
struct Bundled {
    bundles: Vec<Package<'static>>,
    sets: BTreeMap<String, (Vec<u8>, Vec<u64>)>,
    cases: Vec<Value>,
}

impl Bundled {
    fn case(&mut self, set: String, program: Vec<u8>, given: Vec<u64>, mut c: Value) {
        let old = self.sets.insert(set.clone(), (program.clone(), given));
        assert!(old.is_none_or(|p| p.0 == program), "{set}: one program");
        common::set(&mut c, "set", Value::String(set));
        self.cases.push(c);
    }

    fn text(&self) -> String {
        let mut out = String::from("{\"bundles\":[");
        for (i, p) in self.bundles.iter().enumerate() {
            out.push_str(if i == 0 { "\n" } else { ",\n" });
            let l = p.linked();
            let at = |i: Package<'_>| self.bundles.iter().position(|b| b.linked().hash == i.linked().hash).expect("an import's bundle") as u64;
            let imports = (0..l.imports.len() as u32).map(|i| common::number(at(p.import(i)))).collect();
            let bundle = object(vec![("hash", Value::String(l.hash.into())), ("imports", Value::Array(imports)), ("file", hex(l.schema.0.mem))]);
            common::compact(&mut out, &bundle);
        }
        out.push_str("\n],\"sets\":[");
        for (i, (name, (p, given))) in self.sets.iter().enumerate() {
            out.push_str(if i == 0 { "\n" } else { ",\n" });
            let given = Value::Array(given.iter().map(|&i| common::number(i)).collect());
            common::compact(&mut out, &object(vec![("name", Value::String(name.clone())), ("program", hex(p)), ("bundles", given)]));
        }
        out.push_str("\n],\"cases\":[");
        for (i, c) in self.cases.iter().enumerate() {
            out.push_str(if i == 0 { "\n" } else { ",\n" });
            common::compact(&mut out, c);
        }
        out.push_str("\n]}\n");
        out
    }
}

#[test]
fn template_suite() {
    let dir = suite("template");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json") && !p.ends_with("escape-corpus.json"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty());
    let (mut errs, mut n) = (Vec::new(), 0);
    let mut out = Bundled::default();
    for p in &paths {
        let text = String::from_utf8(std::fs::read(p).unwrap()).unwrap();
        let doc = tree::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let docs = schema_docs(&dir.join("schemas"));
        let stem = p.file_stem().unwrap().to_string_lossy().to_string();
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        for c in list(&doc, "cases") {
            n += 1;
            let filtered = list(c, "filtered").iter().map(|e| e.as_str().unwrap().to_string()).collect();
            let want = match (c.get("output"), c.get("error")) {
                (Some(o), None) => Ok(Rendered { output: o.as_str().unwrap().to_string(), filtered }),
                (None, Some(e)) => Err(e.as_str().unwrap().to_string()),
                _ => panic!("{}: a case has output or error", str_of(c, "name")),
            };
            let name = format!("{}: {}", p.file_name().unwrap().to_string_lossy(), str_of(c, "name"));
            let got = run(&docs, &doc, c, &mut out.bundles);
            if got.result != want {
                errs.push(format!("{name}: got {:?}, want {want:?}", got.result));
            }
            let count = |k: &str| c.get(k).map(|v| v.as_u64().unwrap());
            let spent = count("steps").zip(count("bytes"));
            let mut bundled = got.bundled;
            if common::update() {
                let mut line = String::new();
                common::spaced(&mut line, c);
                let at = lines.iter().position(|l| l.trim_end_matches(',') == line).unwrap_or_else(|| panic!("{name}: its line"));
                let mut c = c.clone();
                if let Value::Object(ms) = &mut c {
                    ms.retain(|(k, _)| k != "steps" && k != "bytes");
                }
                if let Some((steps, bytes)) = got.spent {
                    common::set(&mut c, "steps", common::number(steps));
                    common::set(&mut c, "bytes", common::number(bytes));
                }
                let mut new = String::new();
                common::spaced(&mut new, &c);
                lines[at] = if lines[at].ends_with(',') { new + "," } else { new };
                if let Some((_, _, b)) = &mut bundled {
                    for k in ["steps", "bytes"] {
                        common::set(b, k, c.get(k).unwrap().clone());
                    }
                }
            } else if got.spent != spent {
                errs.push(format!("{name}: spent {:?}, want {spent:?}", got.spent));
            }
            if let Some((program, given, b)) = bundled {
                out.case(format!("{stem}/{}", str_of(c, "set")), program, given, b);
            }
        }
        if common::update() {
            std::fs::write(p, lines.join("\n") + "\n").unwrap();
        }
    }
    let path = suite("program").join("template.json");
    if common::update() {
        std::fs::write(&path, out.text()).unwrap();
    } else if std::fs::read(&path).unwrap() != out.text().as_bytes() {
        errs.push(format!("{} is not what the suite gives: run with LAZE_UPDATE=1", path.display()));
    }
    assert!(errs.is_empty(), "{} of {n} cases fail:\n{}", errs.len(), errs.join("\n"));
}
