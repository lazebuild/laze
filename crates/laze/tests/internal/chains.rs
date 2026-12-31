use crate::common;

use laze::Budget;
use laze::machine::check::Rules;
use laze::view::{Arena, View};

const SCHEMA: &str = r#"{"$schema":"laze:schema","$package":"example:case",
    "link":{"$type":"box","of":{"$type":"option","of":"link"}},
    "links":{"$type":"record","l":{"$type":"list","of":"link"}}}"#;

const MOST: usize = u16::MAX as usize;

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
    let list = format!("[{}]", (0..200).map(|i| i.to_string()).collect::<Vec<_>>().join(","));
    let ruled = format!(
        r#"{{"$schema":"laze:schema","$package":"example:case","t":{{"$type":"bool","$rules":[{{"id":"r","expression":"{list}.all(i, {list}.all(j, i + j >= 0))"}}]}}}}"#
    );
    let rules = Rules::new(common::loader::link(ruled.as_bytes()).get("t").unwrap()).unwrap();
    let mut work = Arena::new();
    let ordinary = timed(|| rules.check(&mut work, View { mem: &[0; 9], off: 8 }, &mut |_| Ok(()), Budget::Untrusted).unwrap().steps);
    let check = timed(check_chain(MOST));
    let per_step = |(d, steps): (std::time::Duration, u64)| d.as_nanos() as f64 / steps as f64;
    assert!(per_step(check) < 16.0 * per_step(ordinary), "{check:?} against {ordinary:?}");
}

#[test]
fn json_follows_any_chain() {
    let l = common::loader::link(SCHEMA.as_bytes());
    let mut out = Vec::new();
    let e = laze::json::encode(&mut Arena::new(), l.get("links").unwrap(), View { mem: &links(&[2 * MOST]), off: 8 }, &mut out).unwrap_err();
    assert_eq!(e.code, laze::json::Code::Unrepresentable);
}
