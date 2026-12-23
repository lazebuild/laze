use alloc::collections::BTreeSet;
use alloc::{format, string::String, vec::Vec};

use super::fault::Fault;
use super::hash::hex;
use super::layout_hash::trusted_word;
use super::nodes::{Interface, Node, NONE};
use super::sha::sha256;
use super::Code;
use crate::formats::layout::NodeKind as Kind;
use crate::formats::meta::{Schema, TypeCase, WorldNames};
use crate::Package;

const MAX_PARAMS: u32 = 16;

pub(super) struct World {
    pub decl: u32,
    pub imports: Vec<(u32, u32)>,
    pub exports: Vec<(u32, u32)>,
}

pub(super) fn check_params(nodes: &[Node], ends: &[u32], interfaces: &[Interface<'_>]) -> Result<(), Fault> {
    for m in interfaces.iter().flat_map(|i| &i.members) {
        let Some(params) = &m.params else { continue };
        for &(name, t) in params {
            let n = &nodes[t as usize];
            if n.kind == Kind::Source && !matches!(nodes[ends[n.elem as usize] as usize].kind, Kind::U8 | Kind::Trusted) {
                return Err(Fault::new(Code::SourceOf, m.te, &format!("/params/{name}/of")));
            }
        }
        let count: u32 = params.iter().map(|&(_, t)| match nodes[ends[t as usize] as usize].kind {
            k if k.is_scalar() => 1,
            Kind::Sink | Kind::Source => 1,
            _ => 2,
        }).sum();
        if count > MAX_PARAMS {
            return Err(Fault::new(Code::TooManyParams, m.te, ""));
        }
    }
    Ok(())
}

pub(super) fn worlds(doc: Schema<'_>, imports: &[Package<'_>], interfaces: &[Interface<'_>]) -> Result<Vec<World>, Fault> {
    let mut worlds = Vec::new();
    for (d, decl) in doc.declarations().iter().zip(0..) {
        let te = d.value();
        let TypeCase::World(w) = te.case() else { continue };
        let side = |names: Option<WorldNames<'_>>, key: &str| -> Result<Vec<(u32, u32)>, Fault> {
            let mut entries = Vec::new();
            let mut seen = BTreeSet::new();
            for (name, i) in names.into_iter().flatten().zip(0..) {
                let fail = |code| Fault::new(code, te, &format!("/{key}/{i}"));
                let e = entry(doc, imports, interfaces, name.as_str()).map_err(fail)?;
                if !seen.insert(e) {
                    return Err(fail(Code::DuplicateInterface));
                }
                entries.push(e);
            }
            Ok(entries)
        };
        worlds.push(World { decl, imports: side(w.imports().get(), "imports")?, exports: side(w.exports().get(), "exports")? });
    }
    Ok(worlds)
}

fn entry(doc: Schema<'_>, imports: &[Package<'_>], interfaces: &[Interface<'_>], name: &str) -> Result<(u32, u32), Code> {
    let Some((alias, name)) = name.split_once('.') else {
        let decl = doc.declarations().find(name).map_err(|_| Code::UnknownType)?;
        let i = interfaces.binary_search_by_key(&decl, |x| x.decl).map_err(|_| Code::NotInterface)?;
        return Ok((0, i as u32));
    };
    let from = doc.uses().get().and_then(|m| m.find(alias).ok()).ok_or(Code::UnknownImport)?;
    let import = imports[from as usize];
    let decl = import.linked().schema.declarations().find(name).map_err(|_| Code::UnknownType)?;
    let i = import.interface_of(decl).ok_or(Code::NotInterface)?;
    Ok((from + 1, i.index))
}

pub(super) fn func_hashes(doc: Schema<'_>, nodes: &[Node], ends: &[u32], hashes: &[Option<[u8; 32]>], interfaces: &[Interface<'_>], imports: &[Package<'_>]) -> Vec<[u8; 32]> {
    let data = |t: u32| -> String {
        let t = ends[t as usize];
        match nodes[t as usize].kind {
            k if k.is_primitive() => k.name().into(),
            Kind::Trusted => trusted_word(doc, nodes, imports, t),
            _ => hex(&hashes[t as usize].expect("a hashed type")),
        }
    };
    let word = |t: u32| -> String {
        match nodes[t as usize].kind {
            k @ (Kind::Sink | Kind::Source) => format!("{} {}", k.name(), data(nodes[t as usize].elem)),
            _ => data(t),
        }
    };
    let mut out = Vec::new();
    for m in interfaces.iter().flat_map(|i| &i.members) {
        let mut text = String::from("func 1\n");
        match &m.params {
            Some(params) => {
                text.push_str("params");
                for &(_, t) in params {
                    text.push(' ');
                    text.push_str(&word(t));
                }
                if m.ty != NONE {
                    text.push_str(" result ");
                    text.push_str(&word(m.ty));
                }
            }
            None => {
                text.push_str("value ");
                text.push_str(&word(m.ty));
            }
        }
        text.push('\n');
        out.push(sha256(text.as_bytes()));
    }
    out
}
