use laze::Budget;
use laze::link::{Arg, Implementation, Refused};
use laze::templates::{CHUNK, Instance};
use laze::view::{Arena, Elem, List, Str, View};

#[allow(dead_code)]
mod common;

use common::given::{give, Host};
use common::sets::{self, main_with};

const SCHEMA: &str = r#"{"$schema":"laze:schema","$package":"example:case",
"book":{"$type":"record","title":"string","initial":"char","tags":{"$type":"list","of":"string"}},
"pick":{"$type":"variant","word":"string","n":"u8"},
"maybe":{"$type":"option","of":"book"},
"aList":{"$type":"list","of":"string"},
"fixed":{"$type":"list","of":"u16","len":3},
"aMap":{"$type":"map","key":"string","value":"u32"},
"aOption":{"$type":"option","of":"string"},
"boxed":{"$type":"option","of":{"$type":"box","of":"book"}}
}"#;

#[test]
fn a_callee_writes_in_pieces() {
    let decls = r#""h":{"$type":"interface","write":{"$type":"func","params":{"out":{"$type":"sink","of":"u8"}}}}"#;
    let l = sets::package(SCHEMA, decls, &["h"], &main_with(&[], "string"));
    let host = Host {
        interface: l.interface("h").unwrap(),
        answer: Box::new(|_, args, _| {
            let [out] = laze::link::args::<1>(args)?;
            out.sink()?.write(&[b'x'; 2 * CHUNK + 1])?;
            Ok(0)
        }),
    };
    let set = sets::set(l, &[("main.tmpl", "{% define main %}{{ h.write() }}{% end %}")]).unwrap();
    let instance = Instance::new(set, &[&host]).unwrap();
    let mut pieces = Vec::new();
    let mut out = |bytes: &[u8]| -> Result<(), Refused> {
        pieces.push(bytes.len());
        Ok(())
    };
    sets::render_to(&instance.export("page").unwrap(), 0, &[], Budget::Untrusted, &mut Arena::new(), &mut out, &mut Vec::new()).unwrap();
    assert_eq!(pieces, [CHUNK, CHUNK, 1]);
}

#[test]
fn arguments_read_from_memory() {
    for (decl, json, src, want) in [
        ("book", r#"{"title":"Emma","initial":"E","tags":["a"]}"#, "x.title + x.tags[0]", "Emmaa"),
        ("pick", r#"{"n":7}"#, "x.n", "7"),
        ("aList", r#"["a","b"]"#, "x[1]", "b"),
        ("fixed", "[1,2,3]", "x[2]", "3"),
        ("aMap", r#"{"a":1,"b":2}"#, "x['b']", "2"),
        ("aOption", r#""some""#, "x.orValue('none')", "some"),
        ("aOption", "null", "x.orValue('none')", "none"),
        ("boxed", r#"{"title":"Emma","initial":"E","tags":[]}"#, "x.value().title", "Emma"),
    ] {
        let l = sets::package(SCHEMA, "", &[], &main_with(&[("x", &format!("c.{decl}"))], "string"));
        let ty = l.import(0).get(decl).unwrap();
        let set = sets::set(l, &[("main.tmpl", &format!("{{% define main %}}{{{{ {src} }}}}{{% end %}}"))]).unwrap();
        let export = sets::instance(set, &[]).export("page").unwrap();
        let render = |mem: &[u8], off: u32| sets::render(&export, "main", &[Arg::Value(View::new(mem, off))], Budget::Untrusted).map(|r| r.0).map_err(|e| e.to_string());
        let mut a = Arena::new();
        a.alloc_raw(8, 8).unwrap();
        let off = laze::json::decode(ty, json.as_bytes(), &mut a).unwrap();
        let mem = a.as_bytes();
        assert_eq!(render(mem, off).as_deref(), Ok(want), "{decl}");

        let check = |mem: &[u8], off: u32| {
            let got = render(mem, off);
            match ty.validate(&mut Arena::new(), View::new(mem, off)) {
                Ok(_) => assert!(!got.as_ref().is_err_and(|e| e.starts_with("page.main's argument x")), "{decl} at {off}: {got:?}"),
                Err(e) => assert_eq!(got, Err(format!("page.main's argument x: {e}")), "{decl}"),
            }
        };
        for n in 0..mem.len() {
            check(&mem[..n], off);
        }
        for at in (0..off + 8).chain([u32::MAX - 8, u32::MAX]) {
            check(mem, at);
        }
        let mut changed = mem.to_vec();
        for i in off as usize..mem.len() {
            for b in [1, 2, 0xff] {
                changed[i] ^= b;
                check(&changed, off);
                changed[i] ^= b;
            }
        }
    }
}

#[test]
fn a_sink_of_reports_is_of_html_report() {
    for (of, ok) in [(r#""html.report""#, true), (r#""alias""#, true), (r#""c.book""#, false), (r#""u8""#, false), (r#"{"$type":"record","label":"string"}"#, false)] {
        let main = format!(r#""main":{{"$type":"func","params":{{"out":{{"$type":"sink","of":"html.html"}},"reports":{{"$type":"sink","of":{of}}}}}}}"#);
        let l = sets::package(SCHEMA, r#""alias":"html.report""#, &[], &main);
        let got = sets::compile(laze::templates::Mode::Html, l, &[("main.tmpl", "{% define main %}{% end %}")]).map(|_| ()).map_err(|e| e.to_string());
        let want = "page.main: a func that a template set exports ends with a sink of html.html and a sink of html.report, and has no result";
        assert_eq!(got, if ok { Ok(()) } else { Err(want.to_string()) }, "{of}");
    }
}

#[test]
fn arguments_of_a_call() {
    let decls = r#""tags":{"$type":"list","of":"string"},
        "h":{"$type":"interface","f":{"$type":"func","params":{"b":"c.book","tags":"tags","built":"tags","title":"string","initial":"char"},"result":"bool"}}"#;
    let l = sets::package(SCHEMA, decls, &["h"], &main_with(&[("x", "c.book")], "string"));
    let book = l.import(0).get("book").unwrap();
    let tags = l.get("tags").unwrap();
    let mut a = Arena::new();
    let off = laze::json::decode(book, br#"{"title":"Emma","initial":"E","tags":["a","b"]}"#, &mut a).unwrap();
    let mem: &'static [u8] = Box::leak(a.into_vec().into_boxed_slice());
    let host = Host {
        interface: l.interface("h").unwrap(),
        answer: Box::new(move |_, args, _| {
            let [b, t, built, title, initial] = laze::link::args::<5>(args)?;
            let mut work = Arena::new();
            let b = b.value(book, &mut work)?;
            assert!(std::ptr::eq(b.mem().bytes(), mem) && b.off() == off, "an object read where it is");
            let strings = |v: View<'_>| -> Vec<String> {
                let l: List<'_, Str<'_>> = Elem::of(v);
                l.iter().map(|s| s.as_str().to_string()).collect()
            };
            assert_eq!(strings(t.value(tags, &mut work)?), ["a", "b"]);
            assert_eq!(strings(built.value(tags, &mut work)?), ["a", "b", "built"]);
            assert_eq!((title.text()?, initial.scalar::<char>()?), ("Emma", 'E'));
            Ok(1)
        }),
    };
    let src = "{% define main %}{{ h.f(x, x.tags, x.tags + ['built'], x.title, x.initial) ? 'yes' : 'no' }}{% end %}";
    let hosts: [&dyn Implementation; 1] = [&host];
    let out = sets::run(l, &[("main.tmpl", src)], &hosts, &[Arg::Value(View::new(mem, off))], Budget::Untrusted);
    assert_eq!(out.unwrap().0, "yes");
}

#[test]
fn objects_in_arguments() {
    let decls = r#""at":{"$type":"record","x":"u8"},
        "ats":{"$type":"list","of":{"$type":"record","x":"u8"}},
        "h":{"$type":"interface","at":"at","ats":"ats",
            "some":{"$type":"func","params":{"p":{"$type":"option","of":"at"}},"result":"string"},
            "many":{"$type":"func","params":{"ps":"ats"},"result":"string"}}"#;
    let l = sets::package(SCHEMA, decls, &["h"], &main_with(&[], "string"));
    let interface = l.interface("h").unwrap();
    let host = Host {
        interface,
        answer: Box::new(move |name, args, call| {
            let i = interface.member(name).unwrap();
            let m = interface.members().get(i);
            let json = match args {
                [] if name == "at" => r#"{"x":7}"#.to_string(),
                [] => r#"[{"x":8},{"x":9}]"#.to_string(),
                [Arg::Value(v)] => {
                    let mut text = Vec::new();
                    laze::json::encode(&mut Arena::new(), interface.at(m.params().get(0).type_()), *v, &mut text).unwrap();
                    format!("{:?}", String::from_utf8(text).unwrap())
                }
                _ => panic!("the arguments of {name}"),
            };
            give(interface.at(m.type_().get().unwrap()), &json, call)
        }),
    };
    for (src, want) in [
        ("h.some(optional.of(h.at))", r#"{"x":7}"#),
        ("h.many([h.ats[1]])", r#"[{"x":9}]"#),
        ("h.many(h.ats + [h.ats[0]])", r#"[{"x":8},{"x":9},{"x":8}]"#),
    ] {
        let out = sets::run(l, &[("main.tmpl", &format!("{{% define main %}}{{{{ {src} }}}}{{% end %}}"))], &[&host], &[], Budget::Untrusted);
        assert_eq!(out.map(|o| o.0).as_deref(), Ok(want), "{src}");
    }
}
