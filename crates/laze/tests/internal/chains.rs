use crate::common;

use laze::Budget;
use laze::cel::{Env, EvalError};
use laze::machine::check::Rules;
use laze::{Limits, Spent};
use laze::view::{Arena, View};
use laze::Package;

const SCHEMA: &str = r#"{"$schema":"laze:schema","$package":"example:case",
    "link":{"$type":"box","of":{"$type":"option","of":"link"}},
    "links":{"$type":"record","l":{"$type":"list","of":"link"}}}"#;

const MOST: usize = u16::MAX as usize;

fn schema() -> (Package<'static>, Env<'static>) {
    let l = common::loader::link(SCHEMA.as_bytes());
    (l, Env::new(l))
}

fn links(somes: &[usize]) -> Vec<u8> {
    let mut words = vec![0, 0, 16, somes.len() as u32];
    let mut boxes = words.len();
    words.resize(boxes + somes.len(), 0);
    for (i, &n) in somes.iter().enumerate() {
        boxes = 4 + i;
        for set in (0..=n).map(|k| (k < n) as u32) {
            words[boxes] = 4 * words.len() as u32;
            words.extend([set, 0]);
            boxes = words.len() - 1;
        }
    }
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn check_chain(n: usize) -> impl FnMut() -> u64 {
    let ruled = SCHEMA.replacen(r#""of":"link"}}"#, r#""of":"link"},"$rules":["r"]},"r":{"$type":"rule","of":["box"],"expression":"true"}"#, 1);
    let l = common::loader::link(ruled.as_bytes());
    let rules = Rules::new(l.get("link").unwrap()).unwrap();
    let mut work = Arena::new();
    let mem = links(&[n]);
    move || {
        rules.check(&mut work, View { mem: &mem, off: 16 }, &mut |_| Ok(()), Budget::Untrusted).unwrap().steps
    }
}

#[test]
fn a_check_reads_a_chain_once() {
    let (short, long) = (check_chain(1000)(), check_chain(4000)());
    assert_eq!(long - short, 3 * (short - check_chain(0)()), "{short} then {long} steps");
}

fn timed(mut f: impl FnMut() -> u64) -> (std::time::Duration, u64) {
    let mut best = (std::time::Duration::MAX, 0);
    for _ in 0..5 {
        let start = std::time::Instant::now();
        let steps = f();
        best = best.min((start.elapsed(), steps));
    }
    best
}

#[test]
#[cfg_attr(debug_assertions, ignore = "times a release build")]
fn chains_cost_their_work() {
    let (l, mut env) = schema();
    let t = l.get("links").unwrap();
    let mem = links(&[MOST, MOST]);
    let limits = Limits { steps: u64::MAX, bytes: Limits::MAX_BYTES, output: 0, depth: 0 };
    let mut work = Arena::new();
    let mut run = |source: &str| {
        let p = env.compile(t, source).unwrap();
        timed(|| {
            env.eval_at(&mut work, &p, &mem, 8, limits).unwrap().1.steps
        })
    };
    let list = format!("[{}]", (0..200).map(|i| i.to_string()).collect::<Vec<_>>().join(","));
    let ordinary = run(&format!("{list}.all(i, {list}.all(j, i + j >= 0))"));
    let check = timed(check_chain(MOST));
    let per_step = |(d, steps): (std::time::Duration, u64)| d.as_nanos() as f64 / steps as f64;
    assert!(per_step(check) < 16.0 * per_step(ordinary), "{check:?} against {ordinary:?}");
}

#[test]
fn json_follows_any_chain() {
    let (l, _) = schema();
    let mut out = Vec::new();
    let e = laze::json::encode(&mut Arena::new(), l.get("links").unwrap(), View { mem: &links(&[2 * MOST]), off: 8 }, &mut out).unwrap_err();
    assert_eq!(e.code, laze::json::Code::Unrepresentable);
}

#[test]
fn a_result_from_memory_costs_what_a_written_one_does() {
    let (l, mut env) = schema();
    let result = env.ty("option<s64>").unwrap();
    env.declare("f", &[], result).unwrap();
    let p = env.compile_with("f()", &[]).unwrap();
    let mem = links(&[300]);
    let run = |laze: bool, steps: u64| {
        let limits = Limits { steps, bytes: Limits::MAX_BYTES, output: 0, depth: 0 };
        let mut work = Arena::new();
        let r = env.eval_with(&mut work, &p, &mem, &[], limits, &mut |_, _, out| {
            if laze {
                out.laze(l.get("link").unwrap(), &mem, 16).unwrap();
            } else {
                (0..300).for_each(|_| out.some());
                out.none();
            }
            Ok(())
        });
        r.map(|_| ()).unwrap_err()
    };
    for limit in 0..10 {
        assert_eq!(run(true, limit), run(false, limit), "{limit} steps");
    }
    assert_eq!(run(true, 1000), run(false, 1000));
    assert!(matches!(run(true, 1000), EvalError::Host { spent: Spent { steps: 302, bytes: 2408 }, .. }));
}
