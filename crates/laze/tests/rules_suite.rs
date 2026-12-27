#[allow(dead_code)]
mod common;

use laze::Budget;
use std::path::Path;

use laze::values::{CheckError, Rules, Violation};
use laze::Spent;
use common::tree::{self, Value};
use laze::view::{Arena, View};

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("{key} is not a string"))
}

fn show(v: Violation) -> String {
    format!("{:?} {} {:?}", v.path().to_string(), v.rule(), if v.eval_error { "eval_error" } else { v.message() })
}

fn run(c: &Value, work: &mut Arena) -> Result<(Vec<String>, Option<String>, Spent), String> {
    let l = common::link_case(c).map_err(|e| format!("resolve: {e}"))?;
    let t = l.get(str_of(c, "type")).ok_or("no such type")?;
    let pad = |i: usize| c.get("pad").map_or(0, |p| p.as_array().unwrap()[i].as_u64().unwrap() as u32);
    let mut a = Arena::new();
    a.alloc_raw(pad(0), 1).unwrap();
    let off = laze::json::decode(t, str_of(c, "input").as_bytes(), &mut a)
        .map_err(|e| format!("decode: {e}"))?;
    a.alloc_raw(pad(1), 1).unwrap();
    let mut vs = Vec::new();
    let r = Rules::new(t).unwrap().check(work, View { mem: a.as_bytes(), off }, &mut |v| {
        vs.push(show(v));
        Ok(())
    }, Budget::Untrusted);
    match r {
        Ok(spent) => Ok((vs, None, spent)),
        Err(CheckError::Limit { limit, path, spent }) => Ok((vs, Some(format!("{limit} {path:?}")), spent)),
        Err(e) => Err(format!("check: {e}")),
    }
}

#[test]
fn rules_suite() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/rules");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    let (mut errs, mut n) = (Vec::new(), 0);
    let mut work = Arena::new();
    for f in &files {
        let doc = tree::parse(&std::fs::read(f).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        let mut cases = doc.get("cases").and_then(Value::as_array).unwrap().to_vec();
        for c in &mut cases {
            n += 1;
            let name = format!("{}: {}", f.file_name().unwrap().to_string_lossy(), str_of(c, "name"));
            let want_vs: Vec<String> = c
                .get("violations")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .map(|v| format!("{:?} {} {:?}", str_of(v, "path"), str_of(v, "rule"), str_of(v, "message")))
                .collect();
            let want_err = c.get("error").map(|e| format!("{} {:?}", str_of(e, "code"), str_of(e, "path")));
            let (got_vs, got_err, got) = match run(c, &mut work) {
                Ok(got) => got,
                Err(e) => {
                    errs.push(format!("{name}: {e}"));
                    continue;
                }
            };
            if (&got_vs, &got_err) != (&want_vs, &want_err) {
                errs.push(format!("{name}: got {:?}, want {:?}", (got_vs, got_err), (want_vs, want_err)));
            }
            let want = (c.get("steps").and_then(Value::as_u64), c.get("bytes").and_then(Value::as_u64));
            if common::update() {
                common::set(c, "steps", common::number(got.steps));
                common::set(c, "bytes", common::number(got.bytes));
            } else if want != (Some(got.steps), Some(got.bytes)) {
                errs.push(format!("{name}: spent {:?} (steps, bytes), want {want:?}", (got.steps, got.bytes)));
            }
        }
        if common::update() {
            common::write_suite(f, &cases);
        }
    }
    assert!(errs.is_empty(), "{} of {n} cases fail:\n{}", errs.len(), errs.join("\n"));
}
