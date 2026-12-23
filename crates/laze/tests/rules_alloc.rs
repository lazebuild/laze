#[allow(dead_code)]
#[path = "../benches/rules.rs"]
mod rules;


use laze::Budget;
use laze::json::decode;
use laze::values::{CheckError, Rules};
use laze::Spent;
use laze::view::{Arena, View};

fn check(r: &Rules<'_>, work: &mut Arena, mem: &[u8], off: u32) -> (Vec<String>, Result<Spent, CheckError>) {
    let mut vs = Vec::new();
    let res = r.check(work, View { mem, off }, &mut |v| {
        vs.push(v.to_string());
        Ok(())
    }, Budget::Untrusted);
    (vs, res)
}

#[test]
fn warm_check_allocates_nothing() {
    for w in rules::workloads() {
        let mut a = Arena::new();
        let off = decode(w.ty, w.json.as_bytes(), &mut a).unwrap();
        let r = Rules::new(w.ty).unwrap();
        let mut work = Arena::new();
        let allocs = rules::allocs(|| assert_eq!(rules::validate_rules(&r, &mut work, a.as_bytes(), off), w.violations));
        assert_eq!(allocs, 0.0, "{}", w.name);
    }
}

#[test]
fn sized_work_arena_allocates_nothing() {
    for w in rules::workloads() {
        let mut a = Arena::new();
        let off = decode(w.ty, w.json.as_bytes(), &mut a).unwrap();
        let r = Rules::new(w.ty).unwrap();
        let mut work = Arena::from_vec(vec![0; 1 << 20]);
        work.truncate(laze::RESERVED);
        let before = rules::ALLOCS.get();
        assert_eq!(rules::validate_rules(&r, &mut work, a.as_bytes(), off), w.violations, "{}", w.name);
        assert_eq!(rules::ALLOCS.get(), before, "{}", w.name);
    }
}

#[test]
fn long_list_allocates_nothing() {
    let ty = rules::workloads().into_iter().find(|w| w.name.starts_with("linked shelf")).unwrap().ty;
    let r = Rules::new(ty).unwrap();
    let mut work = Arena::from_vec(vec![0; 1 << 13]);
    work.truncate(laze::RESERVED);
    for n in [1, 100_000] {
        let books = vec![r#"{"title":"Dune","tags":[],"format":"paper"}"#; n].join(",");
        let json = format!(r#"{{"name":"fiction","books":[{books}],"byIsbn":{{}},"short":"sf"}}"#);
        let mut a = Arena::new();
        let off = decode(ty, json.as_bytes(), &mut a).unwrap();
        let size = ty.validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).unwrap();
        let before = rules::ALLOCS.get();
        r.violations(&mut work, View { mem: a.as_bytes(), off }, size, &mut |v| panic!("{v}"), Budget::Untrusted).unwrap();
        assert_eq!(rules::ALLOCS.get(), before, "{n} elements");
    }
}

#[test]
fn checks_grow_to_max() {
    for w in rules::workloads() {
        let mut a = Arena::new();
        let off = decode(w.ty, w.json.as_bytes(), &mut a).unwrap();
        let r = Rules::new(w.ty).unwrap();
        let mut sized = Arena::from_vec(vec![0; 1 << 20]);
        sized.truncate(laze::RESERVED);
        let want = check(&r, &mut sized, a.as_bytes(), off);
        let mut work = Arena::with_max(1 << 20);
        let value = work.push_raw(b"a value", 1).unwrap();
        assert_eq!(check(&r, &mut work, a.as_bytes(), off), want, "{}", w.name);
        assert_eq!((work.len(), &work.as_bytes()[value as usize..]), (value + 7, &b"a value"[..]), "{}", w.name);
        let (_, short) = check(&r, &mut Arena::with_max(256), a.as_bytes(), off);
        assert!(matches!(short, Err(CheckError::Arena)), "{}: {short:?}", w.name);
    }
}
