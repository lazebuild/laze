use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
use laze::view::{Arena, Code, List, Ref, Str, View};
use laze::Package;
use laze_gencheck::s33::{self, Deep};
use laze_gencheck::ROOTS;

fn link(doc: &[u8]) -> Package<'static> {
    let mut a = Arena::new();
    let doc = laze::json::decode(TYPE_SCHEMA, doc, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let built: &'static laze::schemas::Built = Box::leak(Box::new(laze::schemas::build(&[a.get(doc)], &[], &mut |e| panic!("{e}")).unwrap()));
    let schemas: &'static laze::Schemas<'static> = Box::leak(Box::new(built.schemas()));
    schemas.at(schemas.list().len() as u32 - 1).unwrap()
}

/// A `deep` of `n` lists of one list each, written root first, which is the order that a copy
/// writes.
fn deep(a: &mut Arena, n: u32) -> Ref<Deep<'static>> {
    let r = a.alloc::<Deep>().unwrap();
    let mut at = r;
    for _ in 0..n {
        let l = a.alloc_list::<Deep>(1).unwrap();
        a.at(at).set(l);
        at = l.at(0);
    }
    r
}

#[test]
fn mutations_of_r_validate_as_resolved() {
    let s = link(include_bytes!("../../../conformance/gen/extra.json"));
    let root = ROOTS.iter().find(|r| r.schema == 33 && r.name == "r").unwrap();
    let mut a = Arena::new();
    let r = a.alloc::<s33::R>().unwrap();
    let outer = a.alloc_list::<List<Str>>(1).unwrap();
    let xy = a.alloc_strs(&["xy"]).unwrap();
    a.at(outer.at(0)).set(xy);
    let (zw, q) = (a.alloc_strs(&["zw"]).unwrap(), a.alloc_str("q").unwrap());
    let mut m = a.at(r);
    m.set_a(outer);
    m.set_b(zw);
    m.set_c(q);
    let r = r.off();

    let t = s.get("r").unwrap();
    let mut buf = a.as_bytes().to_vec();
    let (mut compared, mut failures) = (0, Vec::new());
    for at in 0..buf.len() {
        let b = buf[at];
        for x in [0, 1, 0xFF, b ^ 1, b.wrapping_add(4), b.wrapping_add(8), b.wrapping_sub(4), b.wrapping_sub(8)] {
            buf[at] = x;
            let want = t.validate(&mut Arena::new(), View { mem: &buf, off: r }).map(drop);
            let got = (root.validate)(&buf, r);
            compared += 1;
            if got != want {
                failures.push(format!("byte {at} = {x:#x}: got {got:?}, want {want:?}"));
            }
        }
        buf[at] = b;
    }
    assert_eq!((root.validate)(&buf, r), Ok(()));
    assert!(failures.is_empty(), "{compared} compared:\n{}", failures.join("\n"));
}

#[test]
fn every_extra_type_validates_as_resolved() {
    let s = link(include_bytes!("../../../conformance/gen/extra.json"));
    for root in ROOTS.iter().filter(|r| r.schema == 33) {
        let t = s.get(root.name).unwrap();
        for fill in [0, 1] {
            let buf = vec![fill; 64];
            let want = t.validate(&mut Arena::new(), View { mem: &buf, off: 8 }).map(drop);
            let got = (root.validate)(&buf, 8);
            assert_eq!(got, want, "{} filled with {fill}", root.name);
        }
    }
}

#[test]
fn names_never_clash() {
    use s33::{Choice, ChoiceCase, Naming, SetBits};
    let mut a = Arena::new();
    let r = a.alloc::<Naming>().unwrap();
    let s = a.alloc_str("s").unwrap();
    let mut n = a.at(r);
    n.set_set(1);
    n.set_set_x(s);
    n.set_x(2);
    n.set_type(3);
    n.set_self(4);
    n.set_get(5);
    n.set_case(6);
    n.set_reborrow(7);
    n.set_copy_from(8);
    let n = a.get(r);
    let got = (n.set_(), n.set_x_().as_str(), n.x(), n.type_(), n.self_(), n.get(), n.case(), n.reborrow(), n.copy_from());
    assert_eq!(got, (1, "s", 2, 3, 4, 5, 6, 7, 8));

    let c = a.alloc::<Choice>().unwrap();
    a.at(c).set_set(9);
    assert!(matches!(a.get(c).case(), ChoiceCase::Set(9)));
    a.at(c).set_set_x().set_of(10);
    assert!(matches!(a.get(c).case(), ChoiceCase::SetX(x) if x.of() == 10));
    a.at(c).set_x();
    assert!(matches!(a.get(c).case(), ChoiceCase::X));
    let s = a.alloc_str("case").unwrap();
    a.at(c).set_case(s);
    assert!(matches!(a.get(c).case(), ChoiceCase::Case(x) if x.as_str() == "case"));
    a.at(c).set_disc();
    assert!(matches!(a.get(c).case(), ChoiceCase::Disc));

    let b = a.alloc::<SetBits>().unwrap();
    a.at(b).set_set_x(true);
    let bits = a.get(b);
    assert_eq!((bits.set_(), bits.set_x_(), bits.x()), (false, true, false));
}

#[test]
fn lists_nest_to_the_depth_limit() {
    let s = link(include_bytes!("../../../conformance/gen/extra.json"));
    let (t, root) = (s.get("deep").unwrap(), ROOTS.iter().find(|r| r.schema == 33 && r.name == "deep").unwrap());
    for (n, want) in [(63, Ok(())), (64, Err(Code::DepthLimit.name()))] {
        let mut a = Arena::new();
        let r = deep(&mut a, n);
        let buf = a.as_bytes().to_vec();
        assert_eq!(t.validate(&mut Arena::new(), View { mem: &buf, off: r.off() }).map(drop).map_err(|e| e.code()), want, "{n}");
        assert_eq!((root.validate)(&buf, r.off()).map_err(|e| e.code()), want, "{n}");
    }
}

#[test]
fn copy_at_the_depth_limit() {
    let mut a = Arena::new();
    let r = deep(&mut a, 63);
    a.validate::<Deep>(r.off(), &mut Arena::new()).unwrap();
    let mut want = a.as_bytes().to_vec();
    let n = want.len();
    want[n - 8..n - 4].copy_from_slice(&4u32.to_le_bytes());
    let b = std::thread::Builder::new()
        .stack_size(64 << 10)
        .spawn(move || {
            let mut b = Arena::new();
            assert_eq!(b.copy(a.get(r)).unwrap().off(), r.off());
            b
        })
        .unwrap()
        .join()
        .unwrap();
    assert!(b.as_bytes() == want);
}

#[test]
fn allocation_fails_in_a_full_arena() {
    let mut a = Arena::with_max(64);
    let r = a.alloc::<s33::R>().unwrap();
    let e = a.alloc_strs(&["zw", "longer than the arena has room for"]).unwrap_err();
    assert_eq!((e.code, a.len()), (Code::TooLarge, r.off() + 24));
    let zw = a.alloc_strs(&["zw"]).unwrap();
    a.at(r).set_b(zw);
    assert_eq!(a.get(r).b().iter().map(|s| s.as_str()).collect::<Vec<_>>(), ["zw"]);
}

#[test]
fn debug_shows_the_schemas_names() {
    use s33::*;
    let mut a = Arena::new();
    let (m, v, r) = (a.alloc::<Methods>().unwrap(), a.alloc::<View>().unwrap(), a.alloc::<NestedResult>().unwrap());
    a.at(m).set_to_owned(2);
    let place = a.alloc::<View>().unwrap();
    a.at(place).str().set_elem(true);
    let ok = a.alloc_list::<List<List<u8>>>(1).unwrap();
    let mut w = a.at(v);
    w.str().set_len(true);
    w.set_key(Key::Self_);
    w.pair().set_1(Key::Self_);
    w.ref_().set_place(place);
    a.at(r).set_ok(ok);
    assert_eq!(
        format!("{:?}", a.get(m)),
        "methods { clone: 0, toOwned: 2, fmt: 0, into: 0, tryInto: 0, new: 0, fromUrl: 0 }"
    );
    let want = "view { str: {len}, key: self, ref: place(view { str: {elem}, key: scalar, ref: none, \
                pair: pair({}, scalar) }), pair: pair({}, self) }";
    assert_eq!(format!("{:?}", a.get(v)), want);
    let s = link(include_bytes!("../../../conformance/gen/extra.json"));
    assert_eq!(format!("{:?}", s.get("view").unwrap().debug(a.get(v).0)), want);
    assert_eq!(format!("{:?}", a.get(r)), "ok([[]])");
    let pretty = "view {
    str: {
        len,
    },
    key: self,
    ref: place(
        view {
            str: {
                elem,
            },
            key: scalar,
            ref: none,
            pair: pair(
                {},
                scalar,
            ),
        },
    ),
    pair: pair(
        {},
        self,
    ),
}";
    assert_eq!(format!("{:#?}", a.get(v)), pretty);

    let s = link(br#"{"$schema":"laze:schema","$package":"example:case",
        "t":{"$type":"record","m":{"$type":"map","key":"string","value":{"$type":"option","of":"u8"}},
            "x":{"$type":"record","at":{"$type":"list","of":"s16","len":2}}}}"#);
    let t = s.get("t").unwrap();
    let mut a = Arena::new();
    let off = laze::json::decode(t, br#"{"m":{"b":null,"a":1},"x":{"at":[-1,2]}}"#, &mut a).unwrap();
    let at = laze::view::View { mem: a.as_bytes(), off };
    assert_eq!(format!("{:?}", t.debug(at)), r#"t { m: {"a": Some(1), "b": None}, x: record { at: [-1, 2] } }"#);
    let pretty = r#"t {
    m: {
        "a": Some(1),
        "b": None,
    },
    x: record {
        at: [
            -1,
            2,
        ],
    },
}"#;
    assert_eq!(format!("{:#?}", t.debug(at)), pretty);
}

#[test]
fn debug_shows_every_level() {
    let s = link(br#"{"$schema":"laze:schema","$package":"example:case",
        "n":{"$type":"record","next":{"$type":"option","of":{"$type":"box","of":"n"}}}}"#);
    let t = s.get("n").unwrap();
    let mut a = Arena::new();
    let doc = format!("{}{{}}{}", r#"{"next":"#.repeat(63), "}".repeat(63));
    let off = laze::json::decode(t, doc.as_bytes(), &mut a).unwrap();
    let at = laze::view::View { mem: a.as_bytes(), off };
    let want = format!("{}n {{ next: None }}{}", "n { next: Some(".repeat(63), ") }".repeat(63));
    assert_eq!(format!("{:?}", t.debug(at)), want);
}

#[test]
fn debug_at_the_depth_limit() {
    let mut a = Arena::new();
    let r = deep(&mut a, 63);
    let s = link(br#"{"$schema":"laze:schema","$package":"example:case",
        "n":{"$type":"record","next":{"$type":"option","of":{"$type":"box","of":"n"}}}}"#);
    let t = s.get("n").unwrap();
    let mut b = Arena::new();
    let doc = format!("{}{{}}{}", r#"{"next":"#.repeat(63), "}".repeat(63));
    let off = laze::json::decode(t, doc.as_bytes(), &mut b).unwrap();
    let (lists, records) = std::thread::Builder::new()
        .stack_size(64 << 10)
        .spawn(move || {
            let at = laze::view::View { mem: b.as_bytes(), off };
            let lists = [format!("{:?}", a.get(r)), format!("{:#?}", a.get(r))];
            (lists, [format!("{:?}", t.debug(at)), format!("{:#?}", t.debug(at))])
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(lists[0], format!("{}{}", "[".repeat(64), "]".repeat(64)));
    assert_eq!(lists[1].lines().count(), 127);
    assert_eq!(records[0], format!("{}n {{ next: None }}{}", "n { next: Some(".repeat(63), ") }".repeat(63)));
    assert_eq!(records[1].lines().count(), 129);
}

#[test]
fn debug_stops_at_the_depth_limit() {
    let mut a = Arena::new();
    let r = deep(&mut a, 1);
    let at = a.get(r).0.u32(0);
    a.as_bytes_mut().copy_within(r.off() as usize..r.off() as usize + 8, at as usize);
    let got = format!("{:?}", a.get(r));
    assert_eq!(got, format!("{}..{}", "[".repeat(65), "]".repeat(65)));
}
