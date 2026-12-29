#[allow(dead_code)]
mod common;

use std::path::Path;

use common::loader::{leak, package_of};
use common::sets;
use common::tree::{self, Value};
use laze::link::{bind, Arg, Call, CallError, Implementation, Need};
use laze::templates::Instance;
use laze::view::{Arena, Elem, List, Str, View};
use laze::wasm::info::{InfoClient, INTERFACE_INFO};
use laze::{Interface, Package};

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
        let needs: Vec<Need> = imports.iter().zip(&used).map(|(i, ms)| Need { interface: at(i), members: ms }).collect();
        let stubs: Vec<Stub> = c
            .get("given")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|g| Stub { interface: at(g), height: g.get("height").and_then(Value::as_u64).unwrap_or(0) as u32 })
            .collect();
        let given: Vec<&dyn Implementation> = stubs.iter().map(|s| s as &dyn Implementation).collect();
        match (bind(&needs, &given), c.get("error")) {
            (Ok(bound), None) => {
                let got: Vec<Vec<u32>> = bound.into_iter().map(|b| b.members).collect();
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
                let got = (e.code.name(), e.package.as_str(), e.interface.as_str(), e.member.as_deref());
                let member = want.get("member").and_then(Value::as_str);
                assert_eq!(got, (str_of(want, "code"), str_of(want, "package"), str_of(want, "interface"), member), "{name}");
            }
            // `instance_height` tests the height, which is of an instance and not of a binding.
            (Ok(_), Some(want)) if str_of(want, "code") == "instance_height" => {}
            (got, _) => panic!("{name}: got {:?}", got.map(|b| b.len())),
        }
    }
}

#[test]
fn instance_height() {
    let case = r#"{"$schema": "laze:schema", "$package": "example:case", "t": "u8"}"#;
    let l = sets::package(case, r#""h": {"$type": "interface", "f": {"$type": "func", "result": "u32"}}"#, &["h"], &sets::main_of("string"));
    let set = sets::set(l, &[("main.tmpl", "{% define main %}{{ h.f() }}{% end %}")]).unwrap();
    let interface = l.interface("h").unwrap();
    for (height, want) in [(0, Ok(1)), (15, Ok(16)), (16, Err("instance_height: example:set h".to_string())), (u32::MAX, Err("instance_height: example:set h".to_string()))] {
        let got = Instance::new(set, &[&Stub { interface, height }]).map(|i| i.export("page").unwrap().height()).map_err(|e| e.to_string());
        assert_eq!(got, want, "above an implementation of height {height}");
    }
    let highest = Stub { interface: INTERFACE_INFO, height: 16 };
    assert!(InfoClient::new(&highest).is_ok(), "a client is not an instance");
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
                Ok(0)
            }
            _ => {
                let [data] = laze::link::args(args)?;
                let data = data.bytes()?;
                let r = call.out.alloc::<List<u8>>()?;
                let l = call.out.alloc_slice(&data.iter().rev().copied().collect::<Vec<u8>>())?;
                call.out.at(r).set(l);
                Ok(0)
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
    let given: [&dyn Implementation; 1] = [&host];
    let bound = bind(&[Need { interface: x, members: &members }], &given).unwrap();
    let (implementation, members) = (bound[0].implementation, &bound[0].members);

    let book = l.get("book").unwrap();
    let mut a = Arena::new();
    let off = laze::json::decode(book, br#"{"title": "Dune", "price": 9}"#, &mut a).unwrap();
    let book = View { mem: a.as_bytes(), off };

    let mut out = Arena::new();
    let mut call = Call::new(&mut out);
    assert_eq!(implementation.call(members[0], &mut [Arg::Value(book), Arg::Scalar(3)], &mut call), Ok(27));

    call.clear();
    assert_eq!(implementation.call(members[1], &mut [Arg::Value(book)], &mut call), Ok(0));
    assert_eq!(call.result::<Str>().as_str(), "<b>Dune</b>");

    call.clear();
    assert_eq!(implementation.call(members[2], &mut [Arg::Bytes(&[1, 2, 3])], &mut call), Ok(0));
    assert_eq!(call.result::<List<u8>>().bytes(), [3, 2, 1]);

    let bad = Arg::Value(View { mem: &[0xff; 16], off: 0 });
    assert!(matches!(implementation.call(members[0], &mut [bad, Arg::Scalar(1)], &mut call), Err(CallError::Failed(_))));
}
