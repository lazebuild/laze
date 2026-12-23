use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
use std::path::Path;

use crate::common;

use crate::common::loader::leak_file;
use laze::formats::bundle::Compiled;
use laze::formats::layout::NodeBase;
use laze::values::Rules;
use laze::schemas::check;
use laze::view::{Arena, Elem, View};
use laze::{Budget, LinkCode, LinkError, Linked, Package};

struct Held {
    file: Vec<u8>,
    hash: String,
    imports: Vec<u32>,
}

fn graph(root: Package<'_>) -> Vec<Held> {
    let mut out: Vec<Held> = Vec::new();
    let mut work = vec![(root, false)];
    while let Some((p, done)) = work.pop() {
        let l = p.linked();
        if out.iter().any(|h| h.hash == l.hash) {
            continue;
        }
        if !done {
            work.push((p, true));
            work.extend((0..l.imports.len() as u32).rev().map(|i| (p.import(i), false)));
            continue;
        }
        let place = |i: u32| out.iter().position(|h| h.hash == p.import(i).linked().hash).unwrap() as u32;
        let imports = (0..l.imports.len() as u32).map(place).collect();
        out.push(Held { file: l.schema.0.mem.to_vec(), hash: l.hash.to_string(), imports });
    }
    out
}

fn library() -> Vec<Held> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/json/link");
    graph(leak_file(&dir.join("library.json")).unwrap())
}

fn link<'a>(held: &'a [Held], files: &'a [Vec<u8>]) -> Option<Vec<Linked<'a>>> {
    let mut out = Vec::new();
    for (s, file) in held.iter().zip(files) {
        let c = Compiled::open(file, &mut laze::view::Arena::new()).ok()?;
        if c.hash().as_str() != s.hash {
            return None;
        }
        out.push(Linked::embed(file, &s.hash, &s.imports));
    }
    Some(out)
}

fn check_all<'a>(list: &'a [Linked<'a>]) -> Result<(), LinkError<'a>> {
    (0..list.len() as u32).try_for_each(|schema| Package::new(list, schema).check())
}

fn use_all(p: Package<'_>) {
    let l = p.linked();
    let mut decls = String::new();
    for d in l.schema.declarations() {
        if p.get(d.key().as_str()).is_some() {
            decls += &format!(r#","f{}":"x.{}""#, decls.len(), d.key().as_str());
        }
    }
    let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:used","$use":{{"x":"{}"}},"t":{{"$type":"record","a":"u8"{decls}}}}}"#, l.package());
    let mut a = Arena::new();
    let doc = laze::json::decode(TYPE_SCHEMA, doc.as_bytes(), &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let _ = check(a.get(doc)).compile(p.schemas(), &[p.place()]);
    let mut work = Arena::new();
    for d in l.schema.declarations() {
        let Some(t) = p.get(d.key().as_str()) else { continue };
        let rules = Rules::new(t).unwrap();
        for input in ["null", "0", "1", "\"x\"", "[]", "[0]", "{}", r#"{"a":"b"}"#, "true", "\"AA==\""] {
            let mut a = Arena::new();
            let Ok(off) = laze::json::decode(t, input.as_bytes(), &mut a) else { continue };
            let mut out = Vec::new();
            laze::json::encode(&mut Arena::new(), t, View { mem: a.as_bytes(), off }, &mut out).unwrap();
            t.validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).unwrap();
            let _ = rules.check(&mut work, View { mem: a.as_bytes(), off }, &mut |_| Ok(()), Budget::Untrusted);
        }
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[test]
fn check_refuses_a_layout_its_document_does_not_give() {
    let res = library();
    let api = res.last().unwrap().imports[0];
    let files: Vec<Vec<u8>> = res.iter().map(|s| s.file.clone()).collect();
    let api = api as usize;
    let l = link(&res, &files).unwrap();
    check_all(&l).unwrap();

    let mut high = files.clone();
    high[api][l[api].layout.0.off as usize + 32] = 1;
    let high = link(&res, &high).unwrap();
    assert_eq!(high[api].import_height(), 1);
    assert_eq!(check_all(&high).map_err(|e| e.code).unwrap_err(), LinkCode::File);

    let mut deep = files.clone();
    let depths = l[api].layout.depths();
    deep[api][depths.0.u32(0) as usize] = 200;
    let l = link(&res, &deep).unwrap();
    assert_eq!(check_all(&l).map_err(|e| e.code).unwrap_err(), LinkCode::File);

    let doc = br#"{"$schema":"laze:schema","$package":"example:case","a":{"$type":"b","$rules":["required"]},"b":{"$type":"c","$rules":["required"]},"c":"string"}"#;
    let root = common::loader::link(doc).linked();
    let base = root.layout.types().get(1).base().unwrap().0;
    let to = (4..NodeBase::SIZE).step_by(4).find(|&o| base.u32(o) == 2).unwrap();
    let mut file = root.schema.0.mem.to_vec();
    file[(base.off + to) as usize] = 0;
    let looped = [Linked::embed(&file, root.hash, &[])];
    assert_eq!(check_all(&looped).map_err(|e| e.code).unwrap_err(), LinkCode::File);
}

#[test]
fn check_refuses_a_use_entry_that_names_no_package() {
    let p = common::loader::link(br#"{"$schema":"laze:schema","$package":"example:case","$use":{"x":"laze:layout"},"a":"x.alphabet"}"#);
    p.check().unwrap();
    let l = p.linked();
    let at = l.schema.uses().get().unwrap().entries().get(0).value().0.u32(0) as usize;
    for name in [b"laze@layout", b"laze@1.2.3.", b"laze@1.2..4", b"laze@1.2345"] {
        let mut file = l.schema.0.mem.to_vec();
        file[at..at + name.len()].copy_from_slice(name);
        Compiled::open(&file, &mut Arena::new()).unwrap();
        let mut list = p.schemas.to_vec();
        list[p.schema as usize] = Linked::embed(&file, l.hash, l.imports);
        let bad = Package::new(&list, p.schema);
        assert_eq!(bad.check().map_err(|e| e.code).unwrap_err(), LinkCode::Package);
    }
}

#[test]
fn open_and_check_gate_every_use() {
    let n: u64 = std::env::var("LAZE_FUZZ").map_or(300, |v| v.parse().unwrap());
    let res = library();
    let meta = graph(laze::formats::meta::PACKAGE);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let (mut opened, mut passed) = (0, 0);
    for i in 0..n {
        let r = if i % 8 == 7 { &meta } else { &res };
        let mut files: Vec<Vec<u8>> = r.iter().map(|s| s.file.clone()).collect();
        let k = rng.below(files.len());
        let f = &mut files[k];
        for _ in 0..1 + rng.below(4) {
            let at = rng.below(f.len());
            match rng.below(4) {
                0 => f[at] ^= 1 << rng.below(8),
                1 => f[at] = rng.next() as u8,
                2 => f[at] = [0, 1, 0x40, 0x7f, 0x80, 0xff][rng.below(6)],
                _ => f.truncate(at.max(8)),
            }
        }
        let Some(linked) = link(r, &files) else { continue };
        opened += 1;
        if check_all(&linked).is_err() {
            continue;
        }
        passed += 1;
        (0..linked.len() as u32).for_each(|schema| use_all(Package::new(&linked, schema)));
    }
    eprintln!("of {n} mutated graphs, {opened} opened and {passed} passed the check");
}
