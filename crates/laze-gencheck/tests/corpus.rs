#[allow(dead_code)]
#[path = "../../laze/tests/common/tree.rs"]
mod tree;

use laze::formats::layout::NodeKind as Kind;
use laze::formats::meta::{SchemaRef, TypeCase, TYPE_SCHEMA};
use tree::Value;
use laze::{Package, Type};
use laze::view::{Arena, ValidateError, View};
use laze_gencheck::{Out, Root, ROOTS};

fn link(doc: &[u8]) -> Package<'static> {
    let mut a = Arena::new();
    let doc = laze::json::decode(TYPE_SCHEMA, doc, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let built: &'static laze::schemas::Built = Box::leak(Box::new(laze::schemas::build(&[a.get(doc)], &[], &mut |e| panic!("{e}")).unwrap()));
    let schemas: &'static laze::Schemas<'static> = Box::leak(Box::new(built.schemas()));
    schemas.at(schemas.list().len() as u32 - 1).unwrap()
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    v.get(key).unwrap_or_else(|| panic!("missing {key:?}"))
}

struct Case<'a> {
    root: &'a Root,
    buf: Vec<u8>,
    off: u32,
    c: &'a Value,
}

fn corpus() -> (Value, Vec<Package<'static>>) {
    let read = |name: &str| {
        let path = format!("{}/../../conformance/values/{name}", env!("CARGO_MANIFEST_DIR"));
        tree::parse(&std::fs::read(path).unwrap()).unwrap()
    };
    let schemas = field(&read("schemas.json"), "schemas")
        .as_array()
        .unwrap()
        .iter()
        .map(|d| link(d.as_str().unwrap().as_bytes()))
        .collect();
    (read("cases.json"), schemas)
}

fn cases(corpus: &Value) -> Vec<Case<'_>> {
    field(corpus, "cases")
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let (schema, name) = (field(c, "schema").as_u64().unwrap() as usize, field(c, "type").as_str().unwrap());
            let root = ROOTS.iter().find(|r| r.schema == schema && r.name == name);
            Case {
                root: root.unwrap_or_else(|| panic!("no root for {schema}/{name}")),
                buf: hex(field(c, "arena").as_str().unwrap()),
                off: field(c, "root").as_u64().unwrap() as u32,
                c,
            }
        })
        .collect()
}

#[test]
fn every_declared_type_has_a_root() {
    let (_, schemas) = corpus();
    for (i, l) in schemas.iter().enumerate() {
        for d in l.linked().schema.declarations().entries().iter().filter(|d| l.get(d.key().as_str()).is_some()) {
            let name = d.key().as_str();
            assert!(ROOTS.iter().any(|r| r.schema == i && r.name == name), "{i}/{name}");
        }
    }
}

#[test]
fn validators_agree_with_the_corpus() {
    let (corpus, _) = corpus();
    let mut failures = Vec::new();
    for c in cases(&corpus) {
        let want = match c.c.get("invalid") {
            None => Ok(()),
            Some(e) => Err((field(e, "code").as_str().unwrap().to_string(), field(e, "off").as_u64().unwrap() as u32)),
        };
        let got = (c.root.validate)(&c.buf, c.off).map_err(|e| match e {
            ValidateError::Invalid(e) => (e.code.to_string(), e.offset),
            ValidateError::Arena => panic!("a work arena without a maximum"),
        });
        if got != want {
            failures.push(format!("{}/{} off {}: got {got:?}, want {want:?}", c.root.schema, c.root.name, c.off));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn embedded_types_validate_as_resolved() {
    let (corpus, schemas) = corpus();
    let (mut compared, mut failures) = (0usize, Vec::new());
    for c in cases(&corpus) {
        let t = schemas[c.root.schema].get(c.root.name).unwrap();
        let mut compare = |buf: &[u8], what: &dyn Fn() -> String| {
            let want = t.validate(&mut Arena::new(), View { mem: buf, off: c.off }).map(drop);
            let got = (c.root.validate)(buf, c.off);
            compared += 1;
            if got != want && failures.len() < 20 {
                failures.push(format!("{}/{} {}: got {got:?}, want {want:?}", c.root.schema, c.root.name, what()));
            }
        };
        compare(&c.buf, &|| "corpus".into());
        let mut m = c.buf.clone();
        for at in 0..m.len() {
            let b = m[at];
            for x in [0, 1, 0xFF, b ^ 1, b ^ 0x80, b.wrapping_add(4)] {
                m[at] = x;
                compare(&m, &|| format!("byte {at} = {x:#x}"));
            }
            m[at] = b;
        }
        if let Some((_, short)) = c.buf.split_last() {
            compare(short, &|| "truncated".into());
        }
    }
    assert!(failures.is_empty(), "{compared} compared:\n{}", failures.join("\n"));
}

#[test]
fn views_read_what_the_layout_says() {
    let (corpus, schemas) = corpus();
    let (mut walked, mut failures) = (0usize, Vec::new());
    for c in cases(&corpus) {
        if c.c.get("invalid").is_some() {
            continue;
        }
        let (mut got, mut want) = (Out::default(), Out::default());
        (c.root.walk)(&c.buf, c.off, &mut got);
        read(schemas[c.root.schema].get(c.root.name).unwrap(), &c.buf, c.off, &mut want);
        walked += 1;
        if got.0 != want.0 && failures.len() < 20 {
            failures.push(format!("{}/{} off {}:\n got {}\nwant {}", c.root.schema, c.root.name, c.off, got.0, want.0));
        }
    }
    assert!(walked > 1000, "{walked} walked");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn read(t: Type<'_>, buf: &[u8], off: u32, o: &mut Out) {
    let load = |at: u32, n: u32| -> u64 {
        let mut b = [0u8; 8];
        b[..n as usize].copy_from_slice(&buf[at as usize..][..n as usize]);
        u64::from_le_bytes(b)
    };
    let t = t.deref();
    let ty = t.node();
    match ty.kind() {
        Kind::Bool => o.n(buf[off as usize] != 0),
        Kind::U8 | Kind::U16 | Kind::U32 | Kind::U64 | Kind::F32 | Kind::F64 | Kind::Char => o.n(load(off, ty.size())),
        Kind::S8 | Kind::S16 | Kind::S32 | Kind::S64 => {
            let shift = 64 - 8 * ty.size();
            o.n(((load(off, ty.size()) << shift) as i64) >> shift)
        }
        Kind::String => {
            let (ptr, n) = (load(off, 4) as usize, load(off + 4, 4) as usize);
            o.s(&buf[ptr..][..n]);
        }
        Kind::List | Kind::Map => {
            let e = t.child(ty.elem_ty());
            let (ptr, n) = if ty.len() > 0 { (off, ty.len()) } else { (load(off, 4) as u32, load(off + 4, 4) as u32) };
            o.open();
            for i in 0..n {
                read(e, buf, ptr + i * e.node().size(), o);
            }
            o.close();
        }
        Kind::Option => {
            if buf[off as usize] != 0 {
                o.n("some");
                read(t.at(ty.elem_ty()), buf, off + ty.payload_offset(), o);
            } else {
                o.n("none");
            }
        }
        Kind::Box => read(t.at(ty.elem_ty()), buf, load(off, 4) as u32, o),
        Kind::Record | Kind::Tuple => {
            o.open();
            for f in ty.fields().iter() {
                read(t.at(f.type_()), buf, off + f.offset(), o);
            }
            o.close();
        }
        Kind::Enum => o.n(load(off, ty.size())),
        Kind::Variant | Kind::Result => {
            let d = load(off, ty.disc_size());
            o.n(d);
            if let Some(p) = ty.case(d as u32) {
                read(t.at(p), buf, off + ty.payload_offset(), o);
            }
        }
        Kind::Flags => {
            let Some(TypeCase::Flags(f)) = t.expr().map(|x| x.case()) else { panic!("flags without names") };
            let bits = load(off, ty.size());
            for i in 0..f.flags().len() {
                o.n(bits >> i & 1 != 0);
            }
        }
        Kind::Rule | Kind::Interface | Kind::World => unreachable!("a rule, an interface or a world has no values"),
        Kind::Trusted | Kind::Sink | Kind::Source => unreachable!("no type of the corpus holds a trusted type, a sink or a source"),
    }
}

#[test]
fn copies_read_as_their_sources() {
    let (corpus, _) = corpus();
    let (mut copied, mut failures) = (0usize, Vec::new());
    for c in cases(&corpus) {
        if c.c.get("invalid").is_some() {
            continue;
        }
        let (buf, off) = (c.root.copy)(&c.buf, c.off);
        let (mut got, mut want) = (Out::default(), Out::default());
        if let Err(e) = (c.root.validate)(&buf, off) {
            failures.push(format!("{}/{}: copy is invalid: {}", c.root.schema, c.root.name, e.code()));
            continue;
        }
        (c.root.walk)(&buf, off, &mut got);
        (c.root.walk)(&c.buf, c.off, &mut want);
        copied += 1;
        if got.0 != want.0 && failures.len() < 20 {
            failures.push(format!("{}/{}:\n got {}\nwant {}", c.root.schema, c.root.name, got.0, want.0));
        }
    }
    assert!(copied > 1000, "{copied} copied");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn basecase_views() {
    use laze::view::{Arena, Code, Error};
    use laze_gencheck::s32::*;

    let mut a = Arena::new();
    let e = a.alloc::<Employee>().unwrap();
    let ann = a.alloc_str("ann").unwrap();
    let boss = a.alloc::<Employee>().unwrap();
    let (lead, away) = (a.alloc_strs(&["lead"]).unwrap(), a.alloc_str("away").unwrap());
    let mut m = a.at(e);
    m.profile().set_id(7);
    m.profile().set_name(ann);
    m.manager().insert().set(boss);
    let mut b = a.at(boss);
    let mut p = b.profile();
    p.set_age(50);
    p.set_tags(lead);
    p.status().set_suspended(away);

    let e = a.validate::<Employee>(e.off(), &mut Arena::new()).unwrap();
    let x = a.get(e);
    assert_eq!(x.profile().id(), 7);
    assert_eq!(x.profile().name(), "ann");
    assert!(matches!(x.profile().status().case(), StatusCase::Active));
    let m = x.manager().get().unwrap().get();
    assert!(m.manager().get().is_none());
    let p = m.profile();
    assert_eq!(p.age(), 50);
    assert_eq!(p.tags().iter().map(|t| t.as_str()).collect::<Vec<_>>(), ["lead"]);
    assert!(matches!(p.status().case(), StatusCase::Suspended(s) if s == "away"));

    let mut b = Arena::new();
    let c = b.copy(x).unwrap();
    assert_eq!(format!("{:?}", b.get(c)), format!("{x:?}"));
    assert!(format!("{x:?}").contains(r#"status: suspended("away")"#));

    let mut b = Arena::new();
    let book = b.alloc::<Employee>().unwrap();
    let mut t = b.build::<laze::view::Str>();
    for s in ["a", "b"] {
        let s = t.arena().alloc_str(s).unwrap();
        t.push().unwrap().set(s);
    }
    let tags = t.finish().unwrap();
    b.at(book).profile().set_tags(tags);
    let z = b.alloc_str("z").unwrap();
    b.at(tags.at(0)).set(z);
    assert_eq!(b.get(book).profile().tags().iter().map(|t| t.as_str()).collect::<Vec<_>>(), ["z", "b"]);

    let status = a.get(e).manager().0.u32(4) + 28;
    a.as_bytes_mut()[status as usize] = 2;
    let err = a.validate::<Employee>(e.off(), &mut Arena::new()).unwrap_err();
    assert_eq!(err, Error { code: Code::BadDiscriminant, offset: status }.into());
}
