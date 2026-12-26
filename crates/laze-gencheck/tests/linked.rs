
use laze::values::Rules;
use laze::json::{decode, encode};
use laze::formats::layout::{NodeBaseCase, NodeKind};
use laze::formats::meta::{RuleEntryCase, SchemaRef, TypeCase, TYPE_SCHEMA};
use laze::schemas::{build, Code};
use laze::link::{Call, CallError};
use laze::view::{self, Arena, View, validate as view_validate};
use laze::{Budget, LinkCode, Linked, Package, Type};
use laze_gencheck::linked::{api, cycle, library};

const SHELF: &str = r#"{"name":"fiction","books":[{"title":"Dune","tags":["sf"],"format":"paper"}],"byIsbn":{"9780441013593":{"title":"Dune","tags":[],"format":"ebook"}},"short":"sf"}"#;

fn field(t: Type<'static>, name: &str) -> Type<'static> {
    let j = match t.expr().map(|x| x.case()) {
        Some(TypeCase::Record(r)) => r.fields().iter().position(|f| f.name().as_str() == name),
        _ => name.parse().ok(),
    };
    t.at(t.node().fields().get(j.unwrap_or_else(|| panic!("no field {name}")) as u32).type_())
}

fn case(t: Type<'static>, name: &str) -> Type<'static> {
    let Some(TypeCase::Variant(v)) = t.expr().map(|x| x.case()) else { panic!("not a variant") };
    let j = v.cases().iter().position(|c| c.name().as_str() == name).unwrap_or_else(|| panic!("no case {name}"));
    t.at(t.node().cases().get(j as u32).get().unwrap())
}

fn elem(t: Type<'static>) -> Type<'static> {
    t.at(t.node().elem_ty())
}

fn decl(p: Package<'_>, name: &str) -> u32 {
    p.linked().schema.declarations().find(name).unwrap()
}

fn import(t: Type<'static>) -> Option<(u32, String, u32)> {
    let NodeBaseCase::Import(p) = t.node().base()?.case() else { return None };
    let name = t.package().import(p.from()).linked().schema.declarations().entries().get(p.decl()).key();
    Some((p.from(), name.as_str().to_string(), p.decl()))
}

fn rule_ids(t: Type<'static>) -> Vec<&'static str> {
    let chain: Vec<_> = std::iter::successors(Some(t), |t| t.base()).collect();
    let rules = chain.into_iter().rev().filter_map(|t| t.expr().and_then(|x| x.rules())).flatten();
    rules
        .map(|e| match e.case() {
            RuleEntryCase::Inline(r) => r.id().as_str(),
            RuleEntryCase::Call(c) => c.as_str().split('(').next().unwrap(),
        })
        .collect()
}

#[test]
fn layout_links_api() {
    let p = library::PACKAGE;
    let l = p.linked();
    let uses = l.schema.uses().get().unwrap();
    let uses: Vec<_> = uses.iter().map(|u| (u.key().as_str(), u.value().as_str())).collect();
    assert_eq!(uses, [("api", "example:api")]);
    assert_eq!(l.layout.imports().iter().map(|h| h.as_str()).collect::<Vec<_>>(), [api::SCHEMA_HASH]);
    assert!(p.import(0).linked().is(api::PACKAGE.linked()));
    p.check().unwrap();

    let book = library::TYPE_BOOK;
    assert_eq!(book.node().base().map(|b| matches!(b.case(), NodeBaseCase::Alias(_))), Some(true));
    let stub = book.base().unwrap();
    assert_eq!(import(stub), Some((0, "book".into(), decl(api::PACKAGE, "book"))));
    let shelf = library::TYPE_SHELF;
    assert_eq!(elem(field(shelf, "books")), stub);
    assert_eq!(elem(field(shelf, "featured")), stub);
    let entry = elem(field(shelf, "byIsbn"));
    assert_eq!(field(entry, "1"), stub);
    assert_eq!(case(library::TYPE_ITEM, "book"), stub);
    let key = field(entry, "0");
    assert_eq!((import(key), key.node().kind()), (Some((0, "isbn".into(), decl(api::PACKAGE, "isbn"))), NodeKind::U64));
    assert_eq!(key.deref(), api::TYPE_ISBN);
    let head = elem(field(library::TYPE_HOLDER, "head"));
    assert_eq!(import(head), Some((0, "boxed".into(), decl(api::PACKAGE, "boxed"))));

    let short = field(shelf, "short");
    assert_eq!(short.node().base().map(|b| matches!(b.case(), NodeBaseCase::Refines(_))), Some(true));
    assert_eq!(import(short.base().unwrap()).map(|l| l.1), Some("title".into()));
    assert_eq!(field(shelf, "name"), short.base().unwrap());
    assert_eq!(rule_ids(short), ["maxLength", "maxLength"]);
    let tagged = library::TYPE_TAGGED;
    assert_eq!(tagged.node().base().map(|b| matches!(b.case(), NodeBaseCase::Refines(_))), Some(true));
    assert_eq!(tagged.base(), Some(stub));
    assert_eq!(l.schema.declarations().entries().get(tagged.index()).key().as_str(), "tagged");
    assert_eq!(rule_ids(tagged), ["tagged"]);

    for (t, k) in [(stub, NodeKind::Record), (head, NodeKind::Box), (key, NodeKind::U64), (short, NodeKind::String)] {
        let d = t.deref();
        assert!(d.linked().is(api::PACKAGE.linked()));
        assert_eq!((t.node().kind(), t.node().size(), t.node().align()), (k, d.node().size(), d.node().align()));
    }
    assert_eq!(book.deref(), api::TYPE_BOOK);
    assert_eq!(tagged.deref(), api::TYPE_BOOK);
    assert_eq!(short.deref(), api::TYPE_TITLE);
    assert_ne!(book, api::TYPE_BOOK);
}

#[test]
fn codec_views_validate_copy() {
    let mut a = Arena::new();
    let off = decode(library::TYPE_SHELF, SHELF.as_bytes(), &mut a).unwrap();
    let mut out = Vec::new();
    encode(&mut Arena::new(), library::TYPE_SHELF, View { mem: a.as_bytes(), off }, &mut out).unwrap();
    assert_eq!(String::from_utf8_lossy(&out), SHELF);

    library::TYPE_SHELF.validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).unwrap();
    let shelf: library::Shelf = view_validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).unwrap();
    let b: api::Book = shelf.books().get(0);
    assert_eq!((b.title().as_str(), b.format()), ("Dune", api::Format::Paper));
    assert_eq!(shelf.by_isbn().get(9780441013593).unwrap().format(), api::Format::Ebook);
    assert!(shelf.featured().get().is_none());

    let mut dst = Arena::new();
    let moved = library::TYPE_SHELF.copy(View { mem: a.as_bytes(), off }, &mut dst).unwrap();
    let mut again = Vec::new();
    encode(&mut Arena::new(), library::TYPE_SHELF, View { mem: dst.as_bytes(), off: moved }, &mut again).unwrap();
    assert_eq!(String::from_utf8(again).unwrap(), SHELF);

    let item = r#"{"kind":"book","title":"Dune","tags":[],"format":"paper"}"#;
    a.clear();
    let off = decode(library::TYPE_ITEM, item.as_bytes(), &mut a).unwrap();
    let v: library::Item = view_validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).unwrap();
    assert!(matches!(v.case(), library::ItemCase::Book(b) if b.title().as_str() == "Dune"));
    out.clear();
    encode(&mut Arena::new(), library::TYPE_ITEM, View { mem: a.as_bytes(), off }, &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), item);
}

#[test]
fn option_of_imported_box() {
    let mut a = Arena::new();
    for json in [r#"{"head":{"title":"Ubik","tags":[],"format":"ebook"}}"#, "{}"] {
        a.clear();
        let off = decode(library::TYPE_HOLDER, json.as_bytes(), &mut a).unwrap();
        let h: library::Holder = view_validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).unwrap();
        let head: Option<api::Book> = h.head().get().map(|b| b.get());
        let want = (json != "{}").then_some(("Ubik", api::Format::Ebook));
        assert_eq!(head.map(|b| (b.title().as_str(), b.format())), want);
        let mut out = Vec::new();
        encode(&mut Arena::new(), library::TYPE_HOLDER, View { mem: a.as_bytes(), off }, &mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), json);
    }
    assert_eq!(field(library::TYPE_HOLDER, "head").node().size(), 8);
}

#[test]
fn imported_fixed_lists() {
    struct Packer;
    impl library::Packer for Packer {
        fn pack(&self, dims: api::Dims<'_>, labels: api::Labels<'_>, out: &mut Arena, result: view::Ref<api::Labels<'static>>) -> Result<(), CallError> {
            let label = out.alloc_str(&format!("{}{:?}", labels.get(0).as_str(), dims.bytes()))?;
            out.at(result).at(0).set(label);
            Ok(())
        }
    }
    let (mut a, mut out) = (Arena::new(), Arena::new());
    let off = decode(library::TYPE_PARCEL, br#"{"dims":[1,2,3],"labels":["box"]}"#, &mut a).unwrap();
    let parcel = library::Parcel(View { mem: a.as_bytes(), off });
    let host = library::implement_packer(&Packer);
    let client = library::PackerClient::new(&host).unwrap();
    let mut call = Call::new(&mut out);
    let packed = client.pack(parcel.dims(), parcel.labels(), &mut call).unwrap();
    assert_eq!(out.get(packed).get(0).as_str(), "box[1, 2, 3]");
}

#[test]
fn rules_across_links() {
    let rules = Rules::new(library::TYPE_SHELF).unwrap();
    let mut a = Arena::new();
    let off = decode(library::TYPE_SHELF, SHELF.as_bytes(), &mut a).unwrap();
    assert_eq!(violations(&rules, a.as_bytes(), off), []);
    let long = SHELF.replace(r#""short":"sf""#, r#""short":"too long a title""#);
    a.clear();
    let off = decode(library::TYPE_SHELF, long.as_bytes(), &mut a).unwrap();
    let vs: Vec<String> = violations(&rules, a.as_bytes(), off).into_iter().map(|v| v.0).collect();
    assert_eq!(vs, ["/short: maxLength: too long"]);

    let untagged = r#"{"title":"Dune","tags":[],"format":"paper"}"#;
    a.clear();
    let off = decode(api::TYPE_BOOK, untagged.as_bytes(), &mut a).unwrap();
    let tagged = Rules::new(library::TYPE_TAGGED).unwrap();
    let vs: Vec<&str> = violations(&tagged, a.as_bytes(), off).into_iter().map(|v| v.1).collect();
    assert_eq!(vs, ["tagged"]);
    assert_eq!(violations(&Rules::new(api::TYPE_BOOK).unwrap(), a.as_bytes(), off), []);
}

#[test]
fn tag_collision_across_links() {
    let api_doc = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../conformance/gen/linked/api.json")).unwrap();
    let api_doc = String::from_utf8(api_doc).unwrap().replace(r#""format": "format""#, r#""kind": "format""#);
    let lib = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../conformance/gen/linked/library.json")).unwrap();
    let mut a = Arena::new();
    let (lib, api) = (decode(TYPE_SCHEMA, &lib, &mut a).unwrap(), decode(TYPE_SCHEMA, api_doc.as_bytes(), &mut a).unwrap());
    let (lib, api): (SchemaRef, SchemaRef) = (a.ref_at(lib), a.ref_at(api));
    let mut errors = Vec::new();
    let r = build(&[a.get(lib)], &[a.get(api)], &mut |e| {
        errors.push(e.clone());
        Ok(())
    });
    assert!(r.is_err());
    let e = &errors[0];
    assert_eq!((e.package.as_str(), e.code, e.pointer.as_str()), ("example:library", Code::TagType, "/item/book"));
}

const CYCLE_FILE: Linked<'static> = Linked::embed(cycle::BUNDLE, cycle::SCHEMA_HASH, &[]);
static WRONG_HASH: [Linked<'static>; 2] =
    [Linked { hash: "sha256:00", ..api::SCHEMAS[0] }, Linked::embed(library::BUNDLE, library::SCHEMA_HASH, &[0])];
static NO_IMPORTS: [Linked<'static>; 1] = [Linked::embed(library::BUNDLE, library::SCHEMA_HASH, &[])];
static NOT_API: [Linked<'static>; 1] = [Linked { hash: api::SCHEMA_HASH, ..CYCLE_FILE }];
static SHORT_LAYOUT: [Linked<'static>; 2] =
    [api::SCHEMAS[0], Linked { layout: CYCLE_FILE.layout, ..Linked::embed(library::BUNDLE, library::SCHEMA_HASH, &[0]) }];
static OTHER_NODES: [Linked<'static>; 2] =
    [api::SCHEMAS[0], Linked { nodes: CYCLE_FILE.nodes, ..Linked::embed(library::BUNDLE, library::SCHEMA_HASH, &[0]) }];
static CYCLE: [Linked<'static>; 1] = [Linked { hash: api::SCHEMA_HASH, imports: &[0], ..CYCLE_FILE }];

#[test]
#[should_panic(expected = "the .laze file is of another schema: regenerate it")]
fn embed_refuses_another_schema() {
    Linked::embed(cycle::BUNDLE, api::SCHEMA_HASH, &[]);
}

#[test]
fn compiled_fields() {
    let s = laze::formats::bundle::TYPE_COMPILED;
    let fields: Vec<_> = s.names().zip(s.node().fields().iter().map(|f| f.offset())).collect();
    assert_eq!(fields, [("document", 0), ("layout", 4), ("program", 8), ("hash", 12)]);
}

#[test]
fn check_rejects_bad_links() {
    for (schemas, code) in [
        (&WRONG_HASH[..], LinkCode::Hash),
        (&NO_IMPORTS, LinkCode::Imports),
        (&NOT_API, LinkCode::Imports),
        (&SHORT_LAYOUT, LinkCode::File),
        (&OTHER_NODES, LinkCode::File),
        (&CYCLE, LinkCode::Imports),
    ] {
        let schema = schemas.len() as u32 - 1;
        let e = Package::new(schemas, schema).check().unwrap_err();
        assert_eq!((e.code, std::ptr::eq(e.linked, &schemas[schema as usize]), e.index), (code, true, 0), "{e}");
    }
    cycle::PACKAGE.check().unwrap();
}

#[test]
fn rules_need_each_linked_schema() {
    let e = Rules::new(Package::new(&NO_IMPORTS, 0).get("shelf").unwrap()).err().unwrap();
    let api = api::SCHEMA_HASH;
    assert_eq!(e.to_string(), format!("the program of {} links the schema {api}, which is not loaded: run laze gen again on its schema and on those it imports", library::SCHEMA_HASH));
}

fn violations(r: &Rules<'static>, mem: &[u8], off: u32) -> Vec<(String, &'static str)> {
    let mut vs = Vec::new();
    r.check(&mut Arena::new(), View { mem, off }, &mut |v| {
        vs.push((v.to_string(), v.rule()));
        Ok(())
    }, Budget::Untrusted)
    .unwrap();
    vs
}
