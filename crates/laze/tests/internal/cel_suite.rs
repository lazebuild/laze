use laze::Budget;
use crate::common;

use std::path::Path;

use super::encode;
use laze::view::{Arena, View};
use laze::value::{HostError, Out, Value, ValueRef};
use laze::machine::check::{CheckError, Rules};
use laze::Spent;
use laze::cel::{Env, EvalError};
use crate::common::tree::{self, Value as Json};

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex")).collect()
}

fn get<'a>(v: &'a Json, key: &str) -> &'a Json {
    v.get(key).unwrap_or_else(|| panic!("missing {key:?}"))
}

fn str_of<'a>(v: &'a Json, key: &str) -> &'a str {
    get(v, key).as_str().unwrap_or_else(|| panic!("{key:?} isn't a string"))
}

fn u32_of(v: &Json, key: &str) -> u32 {
    get(v, key).as_u64().unwrap_or_else(|| panic!("{key:?} isn't a number")) as u32
}

fn arr<'a>(v: &'a Json, key: &str) -> &'a [Json] {
    get(v, key).as_array().unwrap_or_else(|| panic!("{key:?} isn't an array"))
}

fn spent(v: &Json, got: Spent) -> Option<String> {
    let want = (v.get("steps").and_then(Json::as_u64), v.get("bytes").and_then(Json::as_u64));
    (want != (Some(got.steps), Some(got.bytes))).then(|| format!("{got:?}, want {want:?}"))
}

fn stopped(v: &Json, s: &EvalError) -> Option<String> {
    let EvalError::Limit { limit, .. } = s else { return Some(format!("got {s:?}, want {v:?}")) };
    let code = limit.name();
    (v.get("stop").and_then(Json::as_str) != Some(code)).then(|| format!("stopped with {code}, want {v:?}"))
}

fn run(l: laze::Package<'static>, env: &mut Env, c: &Json) -> (Vec<String>, Vec<Spent>) {
    let t = l.get(str_of(c, "type")).expect("declared type");
    let mut errs = Vec::new();
    let Some(expr) = c.get("expr").and_then(Json::as_str) else {
        let rules = Rules::new(t).unwrap();
        let mut work = Arena::new();
        let mut vs = Vec::new();
        let r = rules.check(&mut work, View { mem: &hex(str_of(c, "arena")), off: u32_of(c, "root") }, &mut |v| {
            vs.push((v.path().to_string(), v.rule(), if v.eval_error { "eval_error" } else { v.message() }));
            Ok(())
        }, Budget::Untrusted);
        let (stop, got) = match r {
            Ok(spent) => (None, spent),
            Err(CheckError::Limit { limit, path, spent }) => (Some((limit, path)), spent),
            Err(e) => return (vec![format!("check: {e}")], Vec::new()),
        };
        let want = arr(c, "violations");
        let ok = stop.is_none()
            && vs.len() == want.len()
            && vs.iter().zip(want).all(|((path, rule, message), w)| {
                path == str_of(w, "path") && *rule == str_of(w, "rule") && *message == str_of(w, "message")
            });
        if !ok {
            errs.push(format!("got {:?}, want {want:?}", (vs, stop)));
        }
        errs.extend(spent(c, got));
        return (errs, vec![got]);
    };
    let short: String = expr.chars().take(120).collect();
    if let Some(is) = c.get("imports") {
        let (errs, spent) = run_host(l, c, expr, is);
        return (errs.into_iter().map(|e| format!("{e}: {short}")).collect(), spent);
    }
    if c.get("strings").and_then(Json::as_bool) == Some(true) {
        env.declare_strings();
    }
    let p = match (env.compile(t, expr), get(c, "compiles").as_bool().unwrap()) {
        (Ok(p), true) => p,
        (Ok(_), false) => return (vec![format!("compiles, expected to fail: {short}")], Vec::new()),
        (Err(e), true) => return (vec![format!("fails ({e}), expected to compile: {short}")], Vec::new()),
        (Err(_), false) => return (errs, Vec::new()),
    };
    let mut all = Vec::new();
    for (j, v) in c.get("values").and_then(Json::as_array).unwrap_or(&[]).iter().enumerate() {
        let mem = hex(str_of(v, "arena"));
        let limits = common::limits(v);
        let mut work = Arena::new();
        let r = env.eval_at(&mut work, &p, &mem, u32_of(v, "root"), limits);
        let got = super::spent_of(&r);
        let bad = match r {
            Ok((r, _)) => {
                let r = encode(env, r);
                (v.get("result").is_none_or(|want| !common::same(&r, want))).then(|| format!("got {r:?}, want {v:?}"))
            }
            Err(s) => stopped(v, &s),
        };
        errs.extend(bad.into_iter().chain(spent(v, got)).map(|e| format!("value {j}: {e}: {short}")));
        all.push(got);
    }
    (errs, all)
}

fn give(out: &mut Out<'_>, r: &Json) {
    let Json::Object(kv) = r else { panic!("result {r:?}") };
    let int = |v: &Json| v.as_str().unwrap().parse::<i128>().unwrap();
    match (kv[0].0.as_str(), &kv[0].1) {
        ("error", _) => out.value(ValueRef::Error),
        ("bool", v) => out.value(v.as_bool().unwrap()),
        ("int", v) => out.value(int(v) as i64),
        ("uint", v) => out.value(int(v) as u64),
        ("double", v) => out.value(f64::from_bits(u64::from_str_radix(v.as_str().unwrap(), 16).unwrap())),
        ("string", v) => out.value(v.as_str().unwrap()),
        ("optional", Json::Null) => out.none(),
        ("optional", v) => {
            out.some();
            give(out, v);
        }
        (k, _) => panic!("a scripted result can't be {k}"),
    }
}

fn run_host(l: laze::Package<'static>, c: &Json, expr: &str, is: &Json) -> (Vec<String>, Vec<Spent>) {
    let mut env = Env::new(l);
    if c.get("strings").and_then(Json::as_bool) == Some(true) {
        env.declare_strings();
    }
    let cel = |env: &mut Env, name: &str| env.schema_type(l.get(name).unwrap()).ok_or_else(|| format!("{name} has no type CEL takes"));
    let ty = l.get(str_of(c, "type")).unwrap();
    let Json::Object(is) = is else { panic!("imports isn't an object") };
    let name = |t: &Json| t.as_str().unwrap().strip_prefix("host.").expect("a type host.name").to_string();
    let results: Vec<(String, String)> = is.iter().flat_map(|(i, fs)| {
        let Json::Object(fs) = fs else { panic!("interface {i} isn't an object") };
        fs.iter().map(move |(f, sig)| (format!("{i}.{f}"), name(get(sig, "result"))))
    }).collect();
    let declare = |env: &mut Env| -> Result<_, String> {
        let this = cel(env, str_of(c, "type"))?;
        for (i, fs) in is {
            let Json::Object(fs) = fs else { unreachable!("an object") };
            for (f, sig) in fs {
                let params = arr(sig, "params").iter().map(|p| Ok((str_of(p, "name"), cel(env, &name(get(p, "type")))?))).collect::<Result<Vec<_>, String>>()?;
                let result = cel(env, &name(get(sig, "result")))?;
                env.declare(&format!("{i}.{f}"), &params, result).map_err(|e| e.to_string())?;
            }
        }
        env.compile_with(expr, &[("this", this)]).map_err(|e| e.to_string())
    };
    let compiled = declare(&mut env);
    let p = match (compiled, get(c, "compiles").as_bool().unwrap()) {
        (Ok(p), true) => p,
        (Ok(_), false) => return (vec!["compiles, expected to fail".into()], Vec::new()),
        (Err(e), true) => return (vec![format!("fails ({e}), expected to compile")], Vec::new()),
        (Err(_), false) => return (Vec::new(), Vec::new()),
    };
    let (mut errs, mut all) = (Vec::new(), Vec::new());
    for (j, v) in c.get("values").and_then(Json::as_array).unwrap_or(&[]).iter().enumerate() {
        let mem = hex(str_of(v, "arena"));
        let calls = arr(v, "calls");
        let mut next = 0;
        let mut host = |id, args: laze::value::ListRef<'_>, out: &mut Out<'_>| {
            let name = &env.function(id).name;
            let Some(call) = calls.get(next) else {
                errs.push(format!("value {j}: an unscripted call of {name}"));
                return Err(HostError("unscripted".into()));
            };
            next += 1;
            let args: Vec<Json> = args.iter().map(|a| encode(&env, a)).collect();
            if str_of(call, "function") != name || !common::same(&Json::Array(args.clone()), get(call, "args")) {
                errs.push(format!("value {j}: called {name}{args:?}, want {call:?}"));
            }
            if let Some(m) = call.get("error") {
                return Err(HostError(m.as_str().unwrap().into()));
            }
            let r = get(call, "result");
            let Some(at) = r.get("at") else {
                give(out, r);
                return Ok(());
            };
            let result = || results.iter().find(|(n, _)| n == name).expect("a declared function").1.as_str();
            out.laze(l.get(r.get("type").and_then(Json::as_str).unwrap_or_else(result)).unwrap(), &mem, at.as_u64().unwrap() as u32).map_err(|e| HostError(e.to_string()))
        };
        let vars = [Value::Memory(ty, u32_of(v, "root"))];
        let limits = common::limits(v);
        let mut work = Arena::new();
        let r = env.eval_with(&mut work, &p, &mem, &vars, limits, &mut host);
        let got = super::spent_of(&r);
        if next != calls.len() {
            errs.push(format!("value {j}: {next} calls, want {}", calls.len()));
        }
        let bad = match (r, v.get("host_error")) {
            (Ok((r, _)), None) if v.get("result").is_some_and(|want| common::same(&encode(&env, r), want)) => None,
            (Err(EvalError::Host { name, offset, message, .. }), Some(want))
                if (name.as_str(), offset, message.as_str())
                    == (str_of(want, "function"), u32_of(want, "offset"), str_of(want, "message")) =>
            {
                None
            }
            (Err(s @ EvalError::Limit { .. }), None) => stopped(v, &s),
            (r, _) => Some(format!("got {r:?}, want {v:?}")),
        };
        errs.extend(bad.into_iter().chain(spent(v, got)).map(|e| format!("value {j}: {e}")));
        all.push(got);
    }
    (errs, all)
}

fn with_spent(mut c: Json, s: &[Spent]) -> Json {
    let put = |v: &mut Json, &Spent { steps, bytes }: &Spent| {
        common::set(v, "steps", common::number(steps));
        common::set(v, "bytes", common::number(bytes));
    };
    if c.get("expr").is_none() {
        put(&mut c, &s[0]);
        return c;
    }
    if let Some(Json::Array(vs)) = c.get("values").cloned() {
        let vs: Vec<Json> = vs.into_iter().zip(s).map(|(mut v, s)| { put(&mut v, s); v }).collect();
        common::set(&mut c, "values", Json::Array(vs));
    }
    c
}

#[test]
fn cel_suite() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cel");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    let (mut errs, mut n) = (Vec::new(), 0);
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy();
        let mut doc = tree::parse_depth(&common::read(f), 2000).unwrap_or_else(|e| panic!("{name}: {e}"));
        let l = common::loader::link(&common::read(&dir.join(str_of(&doc, "schema"))));
        let mut env = Env::new(l);
        let mut spent = Vec::new();
        for (i, c) in arr(&doc, "cases").iter().enumerate() {
            n += 1;
            let (e, s) = run(l, &mut env, c);
            errs.extend(e.into_iter().map(|e| format!("{name} case {i}: {e}")));
            spent.push(s);
        }
        if common::update() {
            let Some(Json::Array(cases)) = doc.get("cases").cloned() else { unreachable!() };
            let cases: Vec<Json> = cases.into_iter().zip(spent).map(|(c, s)| with_spent(c, &s)).collect();
            common::set(&mut doc, "cases", Json::Array(cases.clone()));
            common::write_suite(f, &cases);
        }
    }
    if common::update() {
        errs.retain(|e| !e.contains("Spent "));
    }
    assert!(errs.is_empty(), "{} failures in {n} cases:\n{}", errs.len(), errs.join("\n"));
}
