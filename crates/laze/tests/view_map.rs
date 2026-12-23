#[allow(dead_code)]
mod common;

use laze::view::{Arena, Code, Error, List, Map, Str, View};
use laze::{Package, Type};
use std::sync::OnceLock;

fn ty(name: &str) -> Type<'static> {
    static LINKED: OnceLock<Package<'static>> = OnceLock::new();
    let doc = br#"{"$schema":"laze:schema","$package":"example:case",
        "words":{"$type":"map","key":"string","value":"u32"},
        "tags":{"$type":"map","key":"s8","value":{"$type":"list","of":"string"}},
        "ids":{"$type":"map","key":"u64","value":"u8"},
        "chars":{"$type":"map","key":"char","value":"bool"},
        "bools":{"$type":"map","key":"bool","value":"char"},
        "charU8":{"$type":"map","key":"char","value":"u8"},
        "u8Str":{"$type":"map","key":"u8","value":"string"}}"#;
    let l = LINKED.get_or_init(|| {
        common::loader::link(doc)
    });
    l.get(name).unwrap()
}

type Words = Map<'static, Str<'static>, u32>;

fn keys(a: &Arena, r: laze::view::Ref<Words>) -> Vec<&str> {
    a.get(r).iter().map(|e| e.key().as_str()).collect()
}

#[test]
fn finish_sorts_and_keeps_the_last_of_a_key() {
    let mut a = Arena::new();
    let r = a.alloc::<Words>().unwrap();
    let mut b = a.build_map::<Str, u32>();
    for (k, v) in [("b", 2), ("ab", 3), ("a", 1), ("\u{e9}", 5), ("z", 4), ("", 0), ("b", 20)] {
        let k = b.arena().alloc_str(k).unwrap();
        b.insert(k).unwrap().set(v);
    }
    let m = b.finish().unwrap();
    a.at(r).set(m);
    assert_eq!(keys(&a, r), ["", "a", "ab", "b", "z", "\u{e9}"]);
    let m = a.get(r);
    assert_eq!(m.get("b"), Some(20));
    assert_eq!(m.get("ab"), Some(3));
    assert_eq!(m.get(""), Some(0));
    assert_eq!(m.get("c"), None);
    assert_eq!(m.get("\u{e9}"), Some(5));
    assert!(ty("words").validate(&mut Arena::new(), View { mem: a.as_bytes(), off: r.off() }).is_ok());
}

#[test]
fn nested_values_and_signed_keys() {
    type Tags = Map<'static, i8, List<'static, Str<'static>>>;
    let mut a = Arena::new();
    let r = a.alloc::<Tags>().unwrap();
    for entries in [&[(-1, "minus"), (1, "one")][..], &[(i8::MAX, "max"), (0, "first"), (i8::MIN, "min"), (0, "last")]] {
        let mut b = a.build_map::<i8, List<Str>>();
        for &(k, w) in entries {
            let l = b.arena().alloc_strs(&[w, w]).unwrap();
            b.insert(k).unwrap().set(l);
        }
        let m = b.finish().unwrap();
        a.at(r).set(m);
        assert!(ty("tags").validate(&mut Arena::new(), View { mem: a.as_bytes(), off: r.off() }).is_ok());
    }
    let m = a.get(r);
    assert_eq!(m.iter().map(|e| e.key()).collect::<Vec<_>>(), [i8::MIN, 0, i8::MAX]);
    assert_eq!(m.get(0).unwrap().iter().map(|s| s.as_str()).collect::<Vec<_>>(), ["last", "last"]);
}

#[test]
fn integer_char_and_bool_keys() {
    type Ids = Map<'static, u64, u8>;
    type Chars = Map<'static, char, bool>;
    type Bools = Map<'static, bool, char>;
    let mut a = Arena::new();
    let r = a.alloc::<Ids>().unwrap();
    let mut b = a.build_map::<u64, u8>();
    for (k, v) in [(256, 1), (u64::MAX, 2), (1, 3), (256, 4), (0, 5)] {
        b.insert(k).unwrap().set(v);
    }
    let m = b.finish().unwrap();
    a.at(r).set(m);
    let got: Vec<(u64, u8)> = a.get(r).iter().map(|e| (e.key(), e.value())).collect();
    assert_eq!(got, [(0, 5), (1, 3), (256, 4), (u64::MAX, 2)]);
    assert!(ty("ids").validate(&mut Arena::new(), View { mem: a.as_bytes(), off: r.off() }).is_ok());

    let c = a.alloc::<Chars>().unwrap();
    let mut b = a.build_map::<char, bool>();
    for k in ['\u{1F600}', '\u{FFFD}', 'z', '\u{e9}'] {
        b.insert(k).unwrap().set(true);
    }
    let m = b.finish().unwrap();
    a.at(c).set(m);
    let got: Vec<char> = a.get(c).iter().map(|e| e.key()).collect();
    assert_eq!(got, ['z', '\u{e9}', '\u{FFFD}', '\u{1F600}']);
    let t = a.alloc::<Bools>().unwrap();
    let mut b = a.build_map::<bool, char>();
    b.insert(true).unwrap().set('t');
    b.insert(false).unwrap().set('f');
    let m = b.finish().unwrap();
    a.at(t).set(m);
    assert_eq!(a.get(t).iter().map(|e| e.key()).collect::<Vec<_>>(), [false, true]);
    assert_eq!(a.get(t).get(true), Some('t'));
    assert!(ty("chars").validate(&mut Arena::new(), View { mem: a.as_bytes(), off: c.off() }).is_ok());
    assert!(ty("bools").validate(&mut Arena::new(), View { mem: a.as_bytes(), off: t.off() }).is_ok());
}

#[test]
fn validation_order() {
    let le = |ws: &[u32]| ws.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    let mem = le(&[0, 0, 16, 2, 'z' as u32, 0, 0xD800, 0]);
    assert_eq!(ty("charU8").validate(&mut Arena::new(), View { mem: &mem, off: 8 }).unwrap_err(), Error { code: Code::BadChar, offset: 24 }.into());
    let mem = le(&[0, 0, 16, 2, 'z' as u32, 0, 'a' as u32, 0]);
    assert_eq!(ty("charU8").validate(&mut Arena::new(), View { mem: &mem, off: 8 }).unwrap_err(), Error { code: Code::UnsortedMap, offset: 24 }.into());
    let mem = le(&[0, 0, 16, 3, 'a' as u32, 0, 'b' as u32, 0, 'b' as u32, 0]);
    assert_eq!(ty("charU8").validate(&mut Arena::new(), View { mem: &mem, off: 8 }).unwrap_err(), Error { code: Code::UnsortedMap, offset: 32 }.into());
    let mem = le(&[0, 0, 16, 2, 2, 0, 0, 1, 0xFFFF, 1]);
    assert_eq!(ty("u8Str").validate(&mut Arena::new(), View { mem: &mem, off: 8 }).unwrap_err(), Error { code: Code::UnsortedMap, offset: 28 }.into());
}
