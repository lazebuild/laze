#[allow(dead_code)]
mod common;

use std::path::Path;

use common::loader::{leak, package_of};
use common::tree::{self, Value};
use laze::link::{bind, check_used, Arg, BindError, Call, CallError, Implementation};
use laze::view::{Arena, Elem, List, Str, View};
use laze::{Interface, Package, GLOBAL};

fn suite(name: &str) -> (std::path::PathBuf, Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/interfaces").join(name);
    let doc = tree::parse(&common::read(&path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    (path, doc)
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("{key} is not a string"))
}

fn interfaces(l: Package<'static>) -> impl Iterator<Item = Interface<'static>> {
    (0..l.linked().layout.interfaces().len()).map(move |index| l.interface_at(index))
}

fn hashes(c: &Value) -> Value {
    let l = common::link_case(c).unwrap_or_else(|e| panic!("{}: {e}", str_of(c, "name")));
    let mut out = Vec::new();
    for x in interfaces(l) {
        for m in x.members().iter() {
            let hex: String = m.hash().bytes().iter().map(|b| format!("{b:02x}")).collect();
            out.push((format!("{}.{}", x.name(), m.name().as_str()), Value::String(hex)));
        }
    }
    Value::Object(out)
}

#[test]
fn hashes_suite() {
    let (path, doc) = suite("hashes.json");
    let mut cases = doc.get("cases").and_then(Value::as_array).unwrap().to_vec();
    if common::update() {
        for c in cases.iter_mut() {
            let h = hashes(c);
            common::set(c, "hashes", h);
        }
        common::write_suite(&path, &cases);
        return;
    }
    for c in cases.iter() {
        let want = c.get("hashes").unwrap();
        assert!(common::same(&hashes(c), want), "{}: LAZE_UPDATE=1 rewrites the hashes", str_of(c, "name"));
    }
}

struct Stub {
    interface: Interface<'static>,
    height: u32,
}

impl Implementation for Stub {
    fn interface(&self) -> Interface<'_> {
        self.interface
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn call(&self, _: u32, _: &mut [Arg<'_>], _: &mut Call<'_>) -> Result<u64, CallError> {
        unreachable!("bind calls nothing")
    }
}

#[test]
fn bind_suite() {
    let (_, doc) = suite("bind.json");
    let schemas: Vec<Package<'static>> = doc
        .get("schemas")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .map(|d| {
            let text = d.as_str().unwrap().as_bytes();
            let name = package_of(text);
            leak(text, &[]).unwrap_or_else(|e| panic!("{name}: {e}"))
        })
        .collect();
    let at = |v: &Value| {
        let l = schemas[v.get("schema").and_then(Value::as_u64).unwrap() as usize];
        l.interface(str_of(v, "interface")).unwrap()
    };
    for c in doc.get("cases").and_then(Value::as_array).unwrap() {
        let name = str_of(c, "name");
        let imports = c.get("imports").and_then(Value::as_array).unwrap();
        let used: Vec<Vec<u32>> = imports
            .iter()
            .map(|i| {
                let x = at(i);
                let ms = i.get("members").and_then(Value::as_array).unwrap();
                ms.iter().map(|m| x.member(m.as_str().unwrap()).unwrap()).collect()
            })
            .collect();
        let stubs: Vec<Stub> = c
            .get("given")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|g| Stub { interface: at(g), height: g.get("height").and_then(Value::as_u64).unwrap_or(0) as u32 })
            .collect();
        let given: Vec<&dyn Implementation> = stubs.iter().map(|s| s as &dyn Implementation).collect();
        let link = || -> Result<Vec<Vec<u32>>, BindError> {
            let (mut bound, mut members) = (Vec::new(), Vec::new());
            for (i, ms) in imports.iter().zip(&used) {
                let b = bind(at(i), &given, GLOBAL)?;
                members.push(ms.iter().map(|&m| b.member(m)).collect::<Result<_, _>>()?);
                bound.push(b);
            }
            check_used(&bound, &given, GLOBAL)?;
            Ok(members)
        };
        match (link(), c.get("error")) {
            (Ok(got), None) => {
                let want: Vec<Vec<u32>> = c
                    .get("bound")
                    .and_then(Value::as_array)
                    .unwrap()
                    .iter()
                    .map(|b| b.as_array().unwrap().iter().map(|j| j.as_u64().unwrap() as u32).collect())
                    .collect();
                assert_eq!(got, want, "{name}");
            }
            (Err(e), Some(want)) => {
                let got = (e.code.name(), e.package(), e.interface(), e.member());
                let member = want.get("member").and_then(Value::as_str);
                assert_eq!(got, (str_of(want, "code"), str_of(want, "package"), str_of(want, "interface"), member), "{name}");
            }
            (got, _) => panic!("{name}: got {:?}", got.map(|b| b.len())),
        }
    }
}

const CATALOG: &str = r#"{"$schema": "laze:schema", "$package": "example:catalog", "$use": {"html": "laze:html"},
    "book": {"$type": "record", "title": "string", "price": "u32"},
    "catalog": {"$type": "interface",
        "price": {"$type": "func", "params": {"book": "book", "copies": "u32"}, "result": "u64"},
        "blurb": {"$type": "func", "params": {"book": "book"}, "result": "html.html"},
        "cover": {"$type": "func", "params": {"data": {"$type": "list", "of": "u8"}}, "result": {"$type": "list", "of": "u8"}}}}"#;

struct Catalog(Interface<'static>);

impl Implementation for Catalog {
    fn interface(&self) -> Interface<'_> {
        self.0
    }

    fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        let m = self.0.members().get(member);
        let param = |i: u32| self.0.at(m.params().get(i).type_());
        match m.name().as_str() {
            "price" => {
                let [book, copies] = laze::link::args(args)?;
                let book = book.value(param(0), call.out)?;
                Ok(book.u32(8) as u64 * copies.scalar::<u64>()?)
            }
            "blurb" => {
                let [book] = laze::link::args(args)?;
                let title: Str<'_> = Elem::of(book.value(param(0), call.out)?);
                let r = call.out.alloc::<Str>()?;
                let s = call.out.alloc_str(&format!("<b>{}</b>", title.as_str()))?;
                call.out.at(r).set(s);
                Ok(r.off().into())
            }
            _ => {
                let [data] = laze::link::args(args)?;
                let data = data.bytes()?;
                let r = call.out.alloc::<List<u8>>()?;
                let l = call.out.alloc_slice(&data.iter().rev().copied().collect::<Vec<u8>>())?;
                call.out.at(r).set(l);
                Ok(r.off().into())
            }
        }
    }
}

#[test]
fn host_code_without_generated_code() {
    let l = leak(CATALOG.as_bytes(), &[]).unwrap();
    let x = l.interface("catalog").unwrap();
    let host = Catalog(x);
    let members = ["price", "blurb", "cover"].map(|m| x.member(m).unwrap());
    let bound = bind(x, &[&host], GLOBAL).unwrap();
    let (host, members) = (bound.implementation, members.map(|m| bound.member(m).unwrap()));

    let book = l.get("book").unwrap();
    let mut a = Arena::new();
    let off = laze::json::decode(book, br#"{"title": "Dune", "price": 9}"#, &mut a).unwrap();
    let book = View { mem: a.as_bytes(), off };

    let mut out = Arena::new();
    let mut call = Call::new(&mut out);
    assert_eq!(call.run(host, members[0], &mut [Arg::Value(book), Arg::Scalar(3)]), Ok(27));
    let blurb = call.run(host, members[1], &mut [Arg::Value(book)]).unwrap();
    let cover = call.run(host, members[2], &mut [Arg::Bytes(&[1, 2, 3])]).unwrap();
    let (blurb, cover) = (call.result::<Str>(blurb), call.result::<List<u8>>(cover));
    assert_eq!(out.get(blurb).as_str(), "<b>Dune</b>");
    assert_eq!(out.get(cover).bytes(), [3, 2, 1]);

    let bad = Arg::Value(View { mem: &[0xff; 16], off: 0 });
    assert!(matches!(Call::new(&mut out).run(host, members[0], &mut [bad, Arg::Scalar(1)]), Err(CallError::Failed(_))));
}

/// Host code that drops values of its call's arena. It holds the length of the arena before the call.
struct Drops(Interface<'static>, u32);

impl Implementation for Drops {
    fn interface(&self) -> Interface<'_> {
        self.0
    }

    fn call(&self, member: u32, _: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        call.out.alloc_str("dropped")?;
        match member {
            0 => return Err(CallError::Busy),
            1 => call.out.clear(),
            2 => call.out.truncate(laze::RESERVED),
            _ => call.out.truncate(self.1),
        }
        Ok(0)
    }
}

#[test]
fn a_call_leaves_the_values_of_its_arena() {
    let x = leak(CATALOG.as_bytes(), &[]).unwrap().interface("catalog").unwrap();
    let mut out = Arena::new();
    let kept = out.alloc::<Str>().unwrap();
    let s = out.alloc_str("kept").unwrap();
    out.at(kept).set(s);
    let before = out.as_bytes().to_vec();
    let host = Drops(x, out.len());
    assert_eq!(Call::new(&mut out).run(&host, 0, &mut []), Err(CallError::Busy));
    assert_eq!(out.as_bytes(), before);
    for member in [1, 2] {
        let run = std::panic::AssertUnwindSafe(|| Call::new(&mut out).run(&host, member, &mut []));
        assert!(std::panic::catch_unwind(run).is_err(), "member {member}");
        assert_eq!(out.as_bytes(), before);
    }
    assert_eq!(Call::new(&mut out).run(&host, 3, &mut []), Ok(0));
    assert_eq!(out.as_bytes(), before);
    out.clear();
    assert!(out.is_empty());
}
