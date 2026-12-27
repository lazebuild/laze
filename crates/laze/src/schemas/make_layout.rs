use alloc::vec::Vec;

use super::interfaces::World;
use super::make_json::Entry;
use super::nodes::{Base, Interface, Node, NONE};

use crate::formats::bundle::Compiled;
use crate::formats::layout::{self, MemberKind, NodeKind as Kind};
use crate::view::{Arena, Error, FixedList, ListRef, Opt, Ref};
use crate::{Package, RESERVED};

pub(super) struct Parts<'p, 'a> {
    pub hashes: &'p [[u8; 32]],
    pub imports: &'p [Package<'p>],
    pub height: u8,
    pub interfaces: &'p [Interface<'a>],
    pub funcs: &'p [[u8; 32]],
    pub worlds: &'p [World],
}

pub(super) fn make_layout(file: &[u8], nodes: &[Node], parts: &Parts<'_, '_>, json: &[Entry<'_>]) -> Option<Vec<u8>> {
    let mut a = Arena::from(file);
    write(&mut a, nodes, parts, json).ok()?;
    Some(a.as_bytes().to_vec())
}

fn write(a: &mut Arena, nodes: &[Node], parts: &Parts<'_, '_>, json: &[Entry<'_>]) -> Result<(), Error> {
    let Parts { hashes, imports, height, interfaces, funcs, worlds } = *parts;
    let r = a.alloc::<layout::Layout>()?;
    let schema = a.ref_at::<Compiled>(RESERVED);
    a.at(schema).set_layout(r);
    let ids: Vec<&str> = imports.iter().map(|imp| imp.linked().hash).collect();
    let ids = a.alloc_strs(&ids)?;
    a.at(r).set_imports(ids);
    let types = a.alloc_list::<layout::Node>(nodes.len() as u32)?;
    for (i, n) in nodes.iter().enumerate() {
        let at = types.at(i as u32);
        let mut v = a.at(at);
        v.set_kind(n.kind);
        v.set_plain(n.plain);
        v.set_height(n.height);
        v.set_align(n.align as u8);
        v.set_size(n.size);
        v.set_expr(n.expr);
        write_shape(a, at, n)?;
        if let Some(e) = json.get(i) {
            e.write(n.kind, a, at)?;
        }
    }
    a.at(r).set_types(types);
    let hs = a.alloc_list::<FixedList<u8, 32>>(hashes.len() as u32)?;
    for (i, h) in hashes.iter().enumerate() {
        a.at(hs.at(i as u32)).set(h);
    }
    a.at(r).set_hashes(hs);
    let depths: Vec<u8> = nodes[..hashes.len()].iter().map(|n| n.depth).collect();
    let depths = a.alloc_slice(&depths)?;
    a.at(r).set_depths(depths);
    a.at(r).set_import_height(height);
    let xs = a.alloc_list::<layout::InterfaceDecl>(interfaces.len() as u32)?;
    let mut funcs = funcs.iter();
    for (i, x) in interfaces.iter().enumerate() {
        let ms = a.alloc_list::<layout::Member>(x.members.len() as u32)?;
        for (j, m) in x.members.iter().enumerate() {
            let name = a.alloc_str(m.name)?;
            let params = m.params.as_deref().unwrap_or_default();
            let ps = a.alloc_list::<layout::MemberParam>(params.len() as u32)?;
            for (k, &(name, ty)) in params.iter().enumerate() {
                let name = a.alloc_str(name)?;
                let mut p = a.at(ps.at(k as u32));
                p.set_name(name);
                p.set_type(ty);
            }
            let mut v = a.at(ms.at(j as u32));
            v.set_name(name);
            v.set_kind(if m.params.is_some() { MemberKind::Func } else { MemberKind::Value });
            v.set_params(ps);
            v.type_().set((m.ty != NONE).then_some(m.ty));
            v.hash().set(funcs.next().expect("a func hash for each member"));
        }
        let mut v = a.at(xs.at(i as u32));
        v.set_node(x.decl);
        v.set_members(ms);
    }
    a.at(r).set_interfaces(xs);
    let ws = a.alloc_list::<layout::WorldDecl>(worlds.len() as u32)?;
    for (i, w) in worlds.iter().enumerate() {
        let (imports, exports) = (entries(a, &w.imports)?, entries(a, &w.exports)?);
        let mut v = a.at(ws.at(i as u32));
        v.set_node(w.decl);
        v.set_imports(imports);
        v.set_exports(exports);
    }
    a.at(r).set_worlds(ws);
    Ok(())
}

fn write_shape(a: &mut Arena, at: Ref<layout::Node<'static>>, n: &Node) -> Result<(), Error> {
    if let Some(b) = n.base {
        let mut v = a.at(at);
        let mut shape = v.shape();
        let mut x = shape.set_base();
        match b {
            Base::Alias(t) => x.set_alias(t),
            Base::Refines(t) => x.set_refines(t),
            Base::Import { from, decl } => {
                let mut p = x.set_import();
                p.set_from(from);
                p.set_decl(decl);
            }
        }
        return Ok(());
    }
    match n.kind {
        Kind::Enum | Kind::Flags => a.at(at).shape().set_labels(n.len),
        Kind::List | Kind::Map | Kind::Option | Kind::Box | Kind::Sink | Kind::Source => {
            let mut v = a.at(at);
            let mut shape = v.shape();
            let mut x = shape.set_elem();
            x.set_type(n.elem);
            x.set_len(n.len);
        }
        Kind::Record | Kind::Tuple => {
            let fields = a.alloc_list::<layout::NodeField>(n.fields.len() as u32)?;
            for (j, f) in n.fields.iter().enumerate() {
                let mut x = a.at(fields.at(j as u32));
                x.set_offset(f.offset);
                x.set_type(f.ty);
            }
            let checks = a.alloc_list::<layout::NodeCheck>(n.checks.len() as u32)?;
            for (j, c) in n.checks.iter().enumerate() {
                let mut x = a.at(checks.at(j as u32));
                x.set_offset(c.offset);
                x.set_type(c.ty);
                x.set_levels(c.levels);
                x.set_kind(c.kind);
            }
            let mut v = a.at(at);
            let mut shape = v.shape();
            let mut x = shape.set_record();
            x.set_fields(fields);
            x.set_checks(checks);
        }
        Kind::Variant | Kind::Result => {
            let cases = a.alloc_list::<Opt<u32>>(n.cases.len() as u32)?;
            for (j, &c) in n.cases.iter().enumerate() {
                a.at(cases.at(j as u32)).set((c != NONE).then_some(c));
            }
            let mut v = a.at(at);
            let mut shape = v.shape();
            let mut x = shape.set_variant();
            x.set_cases(cases);
            x.set_disc_size(n.disc_size);
        }
        _ => a.at(at).shape().set_leaf(),
    }
    Ok(())
}

fn entries(a: &mut Arena, entries: &[(u32, u32)]) -> Result<ListRef<layout::WorldEntry<'static>>, Error> {
    let l = a.alloc_list::<layout::WorldEntry>(entries.len() as u32)?;
    for (k, &(package, interface)) in entries.iter().enumerate() {
        let mut e = a.at(l.at(k as u32));
        e.set_package(package);
        e.set_interface(interface);
    }
    Ok(l)
}

#[cfg(test)]
mod tests {
    use crate::formats::layout::NodeKind as Kind;
    use crate::schemas::{check, LAYOUT_JSON, SCHEMA_JSON};
    use crate::view::Arena;
    use crate::formats::{bundle, layout, meta, program};
    use crate::{html, Linked};

    #[test]
    fn fixed_points() {
        let program_json = include_str!("program.json");
        let bundle_json = include_str!("bundle.json");
        let html_json = include_str!("html.json");
        type FixedPoint<'a> = (&'a str, &'a [Linked<'a>], &'a [u8], &'a str, &'a str);
        let cases: [FixedPoint<'_>; 5] = [
            (html_json, &[], html::BUNDLE, html::SCHEMA_HASH, "html.laze"),
            (SCHEMA_JSON, &[], meta::BUNDLE, meta::SCHEMA_HASH, "formats/schema.laze"),
            (LAYOUT_JSON, &[], layout::BUNDLE, layout::SCHEMA_HASH, "formats/layout.laze"),
            (program_json, &[], program::BUNDLE, program::SCHEMA_HASH, "formats/program.laze"),
            (bundle_json, &bundle::SCHEMAS[..3], bundle::BUNDLE, bundle::SCHEMA_HASH, "formats/bundle.laze"),
        ];
        for (doc, imports, file, hash, name) in cases {
            let mut a = Arena::new();
            let doc = crate::json::decode(crate::formats::meta::TYPE_SCHEMA, doc.as_bytes(), &mut a).map(|off| -> crate::formats::meta::SchemaRef { a.ref_at(off) }).unwrap();
            let doc = a.get(doc);
            let places: Vec<u32> = (0..imports.len() as u32).collect();
            let c = check(doc).compile(imports, &places).unwrap();
            if std::env::var_os("LAZE_UPDATE").is_some() && (c.hash != hash || *c.file != *file) {
                std::fs::write(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(name), &c.file).unwrap();
                std::println!("{name}: {}", c.hash);
                continue;
            }
            assert_eq!(c.hash, hash);
            assert!(*c.file == *file, "{hash}");
        }
    }

    #[test]
    fn plain_and_checks() {
        let api = br#"{"$schema":"laze:schema","$package":"example:api","id":"string","pt":{"$type":"record","x":"u32","y":"u32"}}"#;
        let doc = br#"{"$schema":"laze:schema","$package":"example:case","$use":{"api":"example:api"},
            "a":{"$type":"record","p":"api.pt","q":"in","r":"b","s":{"$type":"list","of":"u8","len":4}},
            "b":"c","c":{"$type":"record","z":"char"},
            "in":{"$type":"record","u":"u8","v":"bool","w":"api.id"}}"#;
        let l = crate::schemas::leak_with(doc, &[api]);
        let a = l.get("a").unwrap().node();
        let got: Vec<_> = a.checks().iter().map(|f| (f.offset(), f.kind(), l.linked().layout.types().get(f.type_()))).collect();
        let kinds: Vec<_> = got.iter().map(|(o, k, n)| (*o, *k, n.kind(), n.base().is_some())).collect();
        let want = [(9, Kind::Bool, Kind::Bool, false), (12, Kind::String, Kind::String, true), (20, Kind::Char, Kind::Char, false)];
        assert_eq!(kinds, want);
        assert!(!a.plain());
        let f = |i| l.linked().layout.types().get(a.fields().get(i).type_());
        assert!(f(0).plain() && !f(1).plain() && !f(2).plain() && f(3).plain());
    }
}
