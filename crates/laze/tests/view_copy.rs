#[allow(dead_code)]
mod common;

use common::loader::leak;
use laze::view::{Arena, Code, View};
use laze::{json, Package, Type, RESERVED};

const LEAF: &str = r#"{"$schema":"laze:schema","$package":"example:leaf",
 "leaf":{"$type":"record","s":"string","n":"u8","l":{"$type":"list","of":"string"}},
 "pt":{"$type":"record","a":"u8","b":"u32"},
 "lstr":{"$type":"string","$rules":["maxLength(32)"]}
}"#;

const MID: &str = r#"{"$schema":"laze:schema","$package":"example:mid",
 "$use":{"lf":"example:leaf"},
 "mid":{"$type":"record","x":"lf.leaf","y":{"$type":"list","of":"lf.leaf"},"z":"lf.lstr","p":"lf.pt"},
 "midalias":"lf.leaf"
}"#;

const ROOT: &str = r#"{"$schema":"laze:schema","$package":"example:root",
 "$use":{"md":"example:mid","lf":"example:leaf"},
 "r1":{"$type":"record","a":"md.mid","b":"string","c":{"$type":"list","of":"md.mid"},"d":"md.midalias","e":"u16"},
 "fixrec":{"$type":"list","of":"inner","len":3},
 "inner":{"$type":"record","a":"u8","s":"string","b":"u32"},
 "fixfix":{"$type":"list","of":{"$type":"list","of":"string","len":2},"len":2},
 "fixplain":{"$type":"list","of":"u16","len":3},
 "fixlist":{"$type":"list","of":{"$type":"list","of":"u8"},"len":2},
 "wrap":{"$type":"record","a":"fixrec","b":"fixfix","c":"fixplain","d":"fixlist","e":"u8"},
 "m1":{"$type":"map","key":"u8","value":"string"},
 "m2":{"$type":"map","key":"string","value":"u64"},
 "m3":{"$type":"map","key":"u16","value":"u8"},
 "m4":{"$type":"map","key":"string","value":{"$type":"list","of":"inner"}},
 "o1":{"$type":"option","of":"u8"},
 "o2":{"$type":"option","of":{"$type":"box","of":"inner"}},
 "o3":{"$type":"option","of":"fixfix"},
 "bb":{"$type":"box","of":{"$type":"box","of":"string"}},
 "v1":{"$type":"variant","a":null,"b":"u64","c":"inner","d":"fixrec","e":{"$type":"box","of":"v1"},"f":"string"},
 "res":{"$type":"result","ok":"string","error":"u8"},
 "lastonly":{"$type":"list","of":{"$type":"record","a":"u32","b":"u8","c":"string"}},
 "lastrec":{"$type":"record","a":"u8","r":"inner"},
 "nest":{"$type":"record","a":{"$type":"list","of":"nest"},"s":"string"},
 "empty":{"$type":"record","a":"u8","b":"u32"},
 "withempty":{"$type":"record","e":"empty","l":{"$type":"list","of":"empty"},"s":"string"},
 "en":{"$type":"enum","cases":["x","y","z"]},
 "fl":{"$type":"flags","flags":["p","q"]},
 "lenum":{"$type":"list","of":"en"},
 "lfl":{"$type":"list","of":"fl"},
 "tup":{"$type":"tuple","items":["u8","string","u64"]},
 "refd":{"$type":"inner","$rules":[{"id":"x","expression":"true"}]},
 "lrefd":{"$type":"list","of":"refd"},
 "lch":{"$type":"list","of":"char"},
 "lb":{"$type":"list","of":"bool"},
 "oo":{"$type":"option","of":{"$type":"option","of":"string"}},
 "mv":{"$type":"map","key":"string","value":"v1"},
 "lor":{"$type":"list","of":{"$type":"option","of":"inner"}},
 "fxo":{"$type":"list","of":{"$type":"option","of":"string"},"len":3},
 "bfx":{"$type":"box","of":"fixfix"},
 "al1":"inner", "al2":"al1",
 "lal":{"$type":"list","of":"al2"},
 "imfx":{"$type":"record","a":"u8","b":{"$type":"list","of":"lf.leaf","len":2},"c":"lf.pt"}
}"#;

fn link() -> Package<'static> {
    let texts = [("example:leaf", LEAF), ("example:mid", MID)];
    let docs: Vec<_> = texts.iter().map(|(n, t)| (n.to_string(), t.as_bytes().to_vec())).collect();
    leak(ROOT.as_bytes(), &docs).unwrap_or_else(|e| panic!("{e}"))
}

const LEAFV: &str = r#"{"s":"hi","n":3,"l":["a","","bcd"]}"#;

fn cases() -> Vec<(&'static str, String)> {
    let mid = format!(r#"{{"x":{LEAFV},"y":[{LEAFV},{{"s":"","n":0,"l":[]}}],"z":"zz","p":{{"a":1,"b":2}}}}"#);
    let mut v: Vec<(&str, String)> = vec![
        ("r1", format!(r#"{{"a":{mid},"b":"bee","c":[{mid},{mid}],"d":{LEAFV},"e":7}}"#)),
        ("r1", format!(r#"{{"a":{mid},"b":"","c":[],"d":{LEAFV},"e":7}}"#)),
        ("fixrec", r#"[{"a":1,"s":"x","b":2},{"a":3,"s":"","b":4},{"a":5,"s":"yy","b":6}]"#.into()),
        ("fixfix", r#"[["a","b"],["","cc"]]"#.into()),
        ("fixplain", "[1,2,3]".into()),
        ("fixlist", "[[1,2],[]]".into()),
        ("m1", r#"{"1":"a","2":"","3":"ccc"}"#.into()),
        ("m1", r#"{}"#.into()),
        ("m2", r#"{"a":1,"b":2}"#.into()),
        ("m3", r#"{"1":2,"3":4}"#.into()),
        ("m4", r#"{"a":[{"a":1,"s":"x","b":2}],"b":[]}"#.into()),
        ("o1", "5".into()),
        ("o1", "null".into()),
        ("o2", r#"{"a":1,"s":"q","b":2}"#.into()),
        ("o2", "null".into()),
        ("o3", r#"[["a","b"],["","cc"]]"#.into()),
        ("bb", r#""boxed""#.into()),
        ("bb", r#""""#.into()),
        ("v1", r#"{"a":null}"#.into()),
        ("v1", r#"{"b":9}"#.into()),
        ("v1", r#"{"c":{"a":1,"s":"x","b":2}}"#.into()),
        ("v1", r#"{"d":[{"a":1,"s":"x","b":2},{"a":3,"s":"","b":4},{"a":5,"s":"yy","b":6}]}"#.into()),
        ("v1", r#"{"e":{"e":{"f":"deep"}}}"#.into()),
        ("res", r#"{"ok":"fine"}"#.into()),
        ("res", r#"{"error":3}"#.into()),
        ("lastonly", r#"[{"a":1,"b":2,"c":"x"},{"a":3,"b":4,"c":""},{"a":5,"b":6,"c":"zz"}]"#.into()),
        ("lastrec", r#"{"a":1,"r":{"a":1,"s":"x","b":2}}"#.into()),
        ("nest", r#"{"a":[{"a":[],"s":"x"},{"a":[{"a":[],"s":"y"}],"s":""}],"s":"top"}"#.into()),
        ("empty", r#"{"a":1,"b":2}"#.into()),
        ("withempty", r#"{"e":{"a":1,"b":2},"l":[{"a":1,"b":2},{"a":3,"b":4}],"s":"x"}"#.into()),
        ("lenum", r#"["x","z","y"]"#.into()),
        ("lfl", r#"[["p"],[],["p","q"]]"#.into()),
        ("tup", r#"[1,"two",3]"#.into()),
        ("refd", r#"{"a":1,"s":"x","b":2}"#.into()),
        ("lrefd", r#"[{"a":1,"s":"x","b":2},{"a":3,"s":"y","b":4}]"#.into()),
        ("lch", r#"["a","b"]"#.into()),
        ("lb", r#"[true,false]"#.into()),
        ("oo", r#""x""#.into()),
        ("mv", r#"{"a":{"f":"s"},"b":{"c":{"a":1,"s":"x","b":2}},"c":{"a":null}}"#.into()),
        ("lor", r#"[null,{"a":1,"s":"x","b":2},null]"#.into()),
        ("fxo", r#"["a",null,""]"#.into()),
        ("bfx", r#"[["a","b"],["","cc"]]"#.into()),
        ("al2", r#"{"a":1,"s":"x","b":2}"#.into()),
        ("lal", r#"[{"a":1,"s":"x","b":2},{"a":3,"s":"","b":4}]"#.into()),
        ("imfx", format!(r#"{{"a":1,"b":[{LEAFV},{LEAFV}],"c":{{"a":1,"b":2}}}}"#)),
    ];
    let wrap = r#"{"a":[{"a":1,"s":"x","b":2},{"a":3,"s":"","b":4},{"a":5,"s":"yy","b":6}],"b":[["a","b"],["","cc"]],"c":[1,2,3],"d":[[1],[2,3]],"e":9}"#;
    v.push(("wrap", wrap.into()));
    v
}

fn enc(t: Type<'_>, mem: &[u8], off: u32) -> String {
    let mut out = Vec::new();
    json::encode(&mut Arena::new(), t, View { mem, off }, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn copies_and_relocates() {
    let l = link();
    for (name, text) in cases() {
        let t = l.get(name).unwrap_or_else(|| panic!("no {name}"));
        let mut a = Arena::new();
        let off = json::decode(t, text.as_bytes(), &mut a).unwrap_or_else(|e| panic!("{name} {text}: {e:?}"));
        let src = a.as_bytes().to_vec();
        let want = enc(t, &src, off);
        for prefill in [0u32, 1, 3] {
            let mut x = Arena::new();
            x.alloc_raw(prefill, 1).unwrap();
            let at = t.copy(View { mem: &src, off }, &mut x).unwrap();
            t.validate(&mut Arena::new(), View { mem: x.as_bytes(), off: at }).unwrap_or_else(|e| panic!("{name} prefill {prefill}: {e:?}"));
            assert_eq!(enc(t, x.as_bytes(), at), want, "{name} prefill {prefill}");
        }
        let mut c = Arena::new();
        let coff = t.copy(View { mem: &src, off }, &mut c).unwrap();
        let canon = c.as_bytes().to_vec();
        for max in 8..canon.len() as u32 {
            let mut x = Arena::with_max(max);
            assert_eq!(t.copy(View { mem: &src, off }, &mut x).map_err(|e| e.code), Err(Code::TooLarge), "{name} max {max}");
            assert_eq!(x.len(), RESERVED, "{name} max {max}");
        }
        for (mem, at, delta) in [(&src, off, 24), (&canon, coff, 8), (&canon, coff, 16), (&canon, coff, 1024)] {
            let mut r = mem.clone();
            t.relocate(&mut r, at, delta);
            let mut s = r[..8].to_vec();
            s.extend(std::iter::repeat_n(0u8, delta as usize));
            s.extend(&r[8..]);
            t.validate(&mut Arena::new(), View { mem: &s, off: at + delta }).unwrap_or_else(|e| panic!("{name} delta {delta}: {e:?}"));
            assert_eq!(enc(t, &s, at + delta), want, "{name} delta {delta}");
            let mut back = Arena::new();
            t.copy(View { mem: &s, off: at + delta }, &mut back).unwrap();
            assert!(back.as_bytes() == canon.as_slice(), "{name} delta {delta} recopy");
        }
    }
}
