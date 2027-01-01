use alloc::collections::{BTreeMap, BTreeSet};
use alloc::{format, vec, vec::Vec};

use super::fault::Fault;
use super::Code;
use crate::formats::layout::{NodeBaseCase, NodeKind as Kind};
use crate::linked::MAX_REFINEMENTS;
use crate::formats::meta::{self, Declarations, Schema, TypeCase as C};
use crate::expr::JSON_REST;
use crate::{Package, Type};

pub(super) const NONE: u32 = u32::MAX;

const MAX_NAMES: usize = 1 << 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Base {
    Alias(u32),
    Refines(u32),
    Import { from: u32, decl: u32 },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Field {
    pub offset: u32,
    pub ty: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Check {
    pub offset: u32,
    pub ty: u32,
    pub levels: u8,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub(super) struct Node {
    pub kind: Kind,
    pub base: Option<Base>,
    pub expr: u32,
    pub elem: u32,
    pub len: u32,
    pub fields: Vec<Field>,
    pub cases: Vec<u32>,
    pub size: u32,
    pub align: u32,
    pub payload_offset: u32,
    pub disc_size: u8,
    pub height: u8,
    pub plain: bool,
    pub checks: Vec<Check>,
    pub depth: u8,
}

impl Node {
    fn new(kind: Kind, expr: u32) -> Node {
        Node {
            kind,
            base: None,
            expr,
            elem: NONE,
            len: 0,
            fields: Vec::new(),
            cases: Vec::new(),
            size: 0,
            align: 0,
            payload_offset: 0,
            disc_size: 0,
            height: 0,
            plain: false,
            checks: Vec::new(),
            depth: 0,
        }
    }

    pub fn to(&self) -> Option<u32> {
        match self.base {
            Some(Base::Alias(t) | Base::Refines(t)) => Some(t),
            _ => None,
        }
    }
}

pub(super) struct Interface<'a> {
    pub decl: u32,
    pub members: Vec<Member<'a>>,
}

pub(super) struct Member<'a> {
    pub name: &'a str,
    pub params: Option<Vec<(&'a str, u32)>>,
    pub ty: u32,
    pub te: meta::Type<'a>,
}

pub(super) struct Part<'a> {
    pub index: u32,
    pub key: PartKey<'a>,
    pub te: meta::Type<'a>,
}

pub(super) enum PartKey<'a> {
    Key(&'static str),
    Item(u32),
    Name(&'a str),
    Param(&'a str),
}

pub(super) fn parts(te: meta::Type<'_>) -> Vec<Part<'_>> {
    let key = |index, key, te| Part { index, key: PartKey::Key(key), te };
    match te.case() {
        C::List(x) => vec![key(0, "of", x.of().get())],
        C::Option(x) | C::Box(x) => vec![key(0, "of", x.of().get())],
        C::Sink(x) | C::Source(x) => vec![key(0, "of", x.of().get())],
        C::Map(x) => vec![key(0, "key", x.key().get()), key(1, "value", x.value().get())],
        C::Result(x) => [(0, "ok", x.ok()), (1, "error", x.error())]
            .into_iter()
            .filter_map(|(i, k, p)| Some(key(i, k, p.get()?.get())))
            .collect(),
        C::Tuple(x) => x.items().iter().zip(0..).map(|(te, index)| Part { index, key: PartKey::Item(index), te }).collect(),
        C::Record(x) => x
            .fields()
            .iter()
            .zip(0..)
            .map(|(f, index)| Part { index, key: PartKey::Name(f.name().as_str()), te: f.type_() })
            .collect(),
        C::Variant(x) => x
            .cases()
            .iter()
            .zip(0..)
            .filter_map(|(c, index)| Some(Part { index, key: PartKey::Name(c.name().as_str()), te: c.type_().get()? }))
            .collect(),
        C::Interface(x) => x
            .members()
            .iter()
            .zip(0..)
            .map(|(m, index)| Part { index, key: PartKey::Name(m.name().as_str()), te: m.type_() })
            .collect(),
        C::Func(x) => {
            let params = x.params().get().into_iter().flatten().zip(0..);
            let params = params.map(|(p, index)| Part { index, key: PartKey::Param(p.name().as_str()), te: p.type_() });
            params.chain(x.result().get().map(|r| key(0, "result", r.get()))).collect()
        }
        _ => Vec::new(),
    }
}

/// Whether a reference in `place` may name the declaration `te`. A trusted type may be named only
/// as a value.
fn names_type(te: meta::Type<'_>, place: Place) -> bool {
    match te.case() {
        C::Rule(_) | C::Interface(_) | C::World(_) => false,
        C::Trusted(_) => place == Place::Value,
        _ => true,
    }
}

fn is_alias(te: meta::Type<'_>) -> bool {
    matches!(te.case(), C::Reference(_)) && te.rules().is_none()
}

fn kind_of(te: meta::Type<'_>) -> Kind {
    match te.case() {
        C::Bool(_) => Kind::Bool,
        C::S8(_) => Kind::S8,
        C::U8(_) => Kind::U8,
        C::S16(_) => Kind::S16,
        C::U16(_) => Kind::U16,
        C::S32(_) => Kind::S32,
        C::U32(_) => Kind::U32,
        C::S64(_) => Kind::S64,
        C::U64(_) => Kind::U64,
        C::F32(_) => Kind::F32,
        C::F64(_) => Kind::F64,
        C::Char(_) => Kind::Char,
        C::String(_) => Kind::String,
        C::List(_) => Kind::List,
        C::Record(_) => Kind::Record,
        C::Tuple(_) => Kind::Tuple,
        C::Variant(_) => Kind::Variant,
        C::Enum(_) => Kind::Enum,
        C::Option(_) => Kind::Option,
        C::Box(_) => Kind::Box,
        C::Result(_) => Kind::Result,
        C::Map(_) => Kind::Map,
        C::Flags(_) => Kind::Flags,
        C::Rule(_) => Kind::Rule,
        C::Trusted(_) => Kind::Trusted,
        C::Sink(_) => Kind::Sink,
        C::Source(_) => Kind::Source,
        C::Interface(_) => Kind::Interface,
        C::World(_) => Kind::World,
        C::Func(_) | C::Reference(_) => unreachable!("a func and a reference have no kind"),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Declaration,
    Field,
    Case,
    Inner,
    Value,
}

const LEAF: u32 = 1 << 31;

struct Walk<'a, 'l> {
    doc: Schema<'a>,
    decls: Declarations<'a>,
    imports: &'l [Package<'l>],
    nodes: Vec<Node>,
    leaves: Vec<Node>,
    prims: BTreeMap<Kind, u32>,
    stubs: BTreeMap<(u32, u32), u32>,
    stack: Vec<(u32, vec::IntoIter<Part<'a>>)>,
    interfaces: Vec<Interface<'a>>,
}

pub(super) struct Numbered<'a> {
    pub nodes: Vec<Node>,
    pub ends: Vec<u32>,
    pub interfaces: Vec<Interface<'a>>,
}

pub(super) fn number<'a>(doc: Schema<'a>, imports: &[Package<'_>]) -> Result<Numbered<'a>, Fault> {
    let decls = doc.declarations();
    let mut w = Walk {
        doc,
        decls,
        imports,
        nodes: decls.iter().map(|d| Node::new(Kind::Rule, d.value().0.off())).collect(),
        leaves: Vec::new(),
        prims: BTreeMap::new(),
        stubs: BTreeMap::new(),
        stack: Vec::new(),
        interfaces: Vec::new(),
    };
    for (d, i) in decls.iter().zip(0..) {
        w.declaration(i, d.value())?;
    }
    let (mut nodes, mut interfaces) = (w.nodes, w.interfaces);
    let base = nodes.len() as u32;
    nodes.append(&mut w.leaves);
    place_leaves(&mut nodes, &mut interfaces, base);
    let ends = follow(&mut nodes, imports)?;
    Ok(Numbered { nodes, ends, interfaces })
}

impl<'a> Walk<'a, '_> {
    fn declaration(&mut self, i: u32, te: meta::Type<'a>) -> Result<(), Fault> {
        match te.case() {
            C::Rule(_) => return Ok(()),
            C::World(_) => {
                self.nodes[i as usize].kind = Kind::World;
                return Ok(());
            }
            C::Interface(x) => {
                self.nodes[i as usize].kind = Kind::Interface;
                return self.interface(i, x, te);
            }
            _ => {}
        }
        check_position(te, Place::Declaration)?;
        if let C::Reference(r) = te.case() {
            let to = self.reference(r.type_().as_str(), te, Place::Declaration)?;
            self.nodes[i as usize].base = Some(if is_alias(te) { Base::Alias(to) } else { Base::Refines(to) });
            return Ok(());
        }
        self.open(i, te)?;
        self.close()
    }

    fn interface(&mut self, decl: u32, x: meta::InterfaceType<'a>, te: meta::Type<'a>) -> Result<(), Fault> {
        if x.members().len() as usize > MAX_NAMES {
            return Err(Fault::new(Code::TooLarge, te, ""));
        }
        let mut members = Vec::new();
        for m in x.members() {
            let te = m.type_();
            let (params, ty) = match te.case() {
                C::Func(f) => {
                    let mut params = Vec::new();
                    for p in f.params().get().into_iter().flatten() {
                        params.push((p.name().as_str(), self.member_part(p.type_())?));
                    }
                    let ty = match f.result().get() {
                        Some(r) => self.member_part(r.get())?,
                        None => NONE,
                    };
                    (Some(params), ty)
                }
                _ => (None, self.member_part(te)?),
            };
            members.push(Member { name: m.name().as_str(), params, ty, te });
        }
        self.interfaces.push(Interface { decl, members });
        Ok(())
    }

    fn member_part(&mut self, te: meta::Type<'a>) -> Result<u32, Fault> {
        let t = self.part(te, Place::Value)?;
        self.close()?;
        Ok(t)
    }

    fn close(&mut self) -> Result<(), Fault> {
        while let Some((holder, parts)) = self.stack.last_mut() {
            let holder = *holder;
            let Some(p) = parts.next() else {
                self.stack.pop();
                continue;
            };
            let place = match (&p.key, self.nodes[holder as usize].kind) {
                (PartKey::Name(_), Kind::Record) => Place::Field,
                (PartKey::Name(_), _) => Place::Case,
                (_, Kind::Sink | Kind::Source) => Place::Value,
                _ => Place::Inner,
            };
            let t = self.part(p.te, place)?;
            let n = &mut self.nodes[holder as usize];
            match n.kind {
                Kind::Record | Kind::Tuple => n.fields[p.index as usize].ty = t,
                Kind::Variant | Kind::Result => n.cases[p.index as usize] = t,
                Kind::Option => (n.elem, n.cases[1]) = (t, t),
                _ => n.elem = t,
            }
        }
        Ok(())
    }

    fn open(&mut self, i: u32, te: meta::Type<'a>) -> Result<(), Fault> {
        check_names(te)?;
        let parts = parts(te);
        let n = &mut self.nodes[i as usize];
        n.kind = kind_of(te);
        let mut holder = i;
        match te.case() {
            C::List(x) => n.len = x.len().get().unwrap_or(0),
            C::Enum(x) => n.len = x.cases().len(),
            C::Flags(x) => n.len = x.flags().len(),
            C::Record(_) | C::Tuple(_) => n.fields = vec![Field { offset: 0, ty: NONE }; parts.len()],
            C::Variant(x) => n.cases = vec![NONE; x.cases().len() as usize],
            C::Option(_) | C::Result(_) => n.cases = vec![NONE; 2],
            C::Map(_) => {
                holder = self.add(Kind::Tuple, te);
                self.nodes[i as usize].elem = holder;
                self.nodes[holder as usize].fields = vec![Field { offset: 0, ty: NONE }; 2];
            }
            _ => {}
        }
        self.stack.push((holder, parts.into_iter()));
        Ok(())
    }

    fn add(&mut self, kind: Kind, te: meta::Type<'a>) -> u32 {
        self.nodes.push(Node::new(kind, te.0.off()));
        self.nodes.len() as u32 - 1
    }

    fn part(&mut self, te: meta::Type<'a>, place: Place) -> Result<u32, Fault> {
        check_position(te, place)?;
        if let C::Reference(r) = te.case() {
            let to = self.reference(r.type_().as_str(), te, place)?;
            if is_alias(te) {
                return Ok(to);
            }
            let t = self.add(Kind::Rule, te);
            self.nodes[t as usize].base = Some(Base::Refines(to));
            return Ok(t);
        }
        let kind = kind_of(te);
        if kind.is_primitive() && te.rules().is_none() {
            let leaves = &mut self.leaves;
            let i = *self.prims.entry(kind).or_insert_with(|| {
                leaves.push(Node::new(kind, te.0.off()));
                leaves.len() as u32 - 1
            });
            return Ok(LEAF | i);
        }
        let t = self.add(kind, te);
        self.open(t, te)?;
        Ok(t)
    }

    fn reference(&mut self, name: &str, te: meta::Type<'a>, place: Place) -> Result<u32, Fault> {
        let place = if te.rules().is_some() { Place::Inner } else { place };
        let fail = |code| Err(Fault::new(code, te, ""));
        let (alias, name) = match name.split_once('.') {
            Some((alias, name)) => (Some(alias), name),
            None => (None, name),
        };
        let Some(alias) = alias else {
            return match self.decls.find(name) {
                Err(_) => fail(Code::UnknownType),
                Ok(i) if !names_type(self.decls.entries().get(i).value(), place) => fail(Code::NotData),
                Ok(i) => Ok(i),
            };
        };
        let Some(from) = self.doc.uses().get().and_then(|m| m.find(alias).ok()) else {
            return fail(Code::UnknownImport);
        };
        let import = self.imports[from as usize];
        let Ok(decl) = import.linked().schema.declarations().find(name) else {
            return fail(Code::UnknownType);
        };
        let d = import.at(decl).deref().node();
        if !d.kind().is_type() || d.kind() == Kind::Trusted && place != Place::Value {
            return fail(Code::NotData);
        }
        let leaves = &mut self.leaves;
        let i = *self.stubs.entry((from, decl)).or_insert_with(|| {
            leaves.push(Node {
                base: Some(Base::Import { from, decl }),
                size: d.size(),
                align: d.align() as u32,
                height: d.height(),
                plain: d.plain(),
                depth: import.linked().layout.depths().get(decl),
                ..Node::new(d.kind(), te.0.off())
            });
            leaves.len() as u32 - 1
        });
        Ok(LEAF | i)
    }
}

fn check_position(te: meta::Type<'_>, place: Place) -> Result<(), Fault> {
    let fail = |option: &str| Err(Fault::new(Code::JsonPosition, te, &format!("/$json/{option}")));
    let options = match te.case() {
        C::Variant(v) => v.json().get().map(|j| [(j.tag().get().is_some(), "tag"), (j.untagged().get() == Some(true), "untagged")]),
        C::List(l) => l.json().get().map(|j| [(j.entries().get() == Some(true), "entries"), (j.base64().get().is_some(), "base64")]),
        _ => None,
    };
    if let (true, Some((_, option))) = (place != Place::Declaration, options.iter().flatten().find(|o| o.0)) {
        return fail(option);
    }
    let name = te.json_name().map(|s| s.as_str());
    let named = match place {
        Place::Field => true,
        Place::Case => name != Some(JSON_REST),
        Place::Declaration | Place::Inner | Place::Value => name.is_none(),
    };
    if named {
        Ok(())
    } else {
        fail("name")
    }
}

fn check_names(te: meta::Type<'_>) -> Result<(), Fault> {
    let fail = |code, path: &str| Err(Fault::new(code, te, path));
    let (count, list) = match te.case() {
        C::Record(x) => (x.fields().len(), None),
        C::Variant(x) => (x.cases().len(), None),
        C::Enum(x) => (x.cases().len(), Some(("/cases", x.cases()))),
        C::Flags(x) => (x.flags().len(), Some(("/flags", x.flags()))),
        _ => return Ok(()),
    };
    if count as usize > MAX_NAMES {
        return fail(Code::TooLarge, "");
    }
    let Some((key, names)) = list else { return Ok(()) };
    let mut seen = BTreeSet::new();
    match names.iter().position(|s| !seen.insert(s.as_str())) {
        Some(i) => fail(Code::DuplicateName, &format!("{key}/{i}")),
        None => Ok(()),
    }
}

fn place_leaves(nodes: &mut [Node], interfaces: &mut [Interface<'_>], base: u32) {
    let fix = |x: &mut u32| {
        if *x != NONE && *x & LEAF != 0 {
            *x = base + (*x & !LEAF);
        }
    };
    for n in nodes {
        if let Some(Base::Alias(t) | Base::Refines(t)) = &mut n.base {
            fix(t);
        }
        fix(&mut n.elem);
        n.fields.iter_mut().for_each(|f| fix(&mut f.ty));
        n.cases.iter_mut().for_each(fix);
    }
    for m in interfaces.iter_mut().flat_map(|i| &mut i.members) {
        fix(&mut m.ty);
        m.params.iter_mut().flatten().for_each(|(_, t)| fix(t));
    }
}

fn follow(nodes: &mut [Node], imports: &[Package<'_>]) -> Result<Vec<u32>, Fault> {
    let mut ends: Vec<u32> = vec![NONE; nodes.len()];
    let mut depths = vec![0; nodes.len()];
    let mut chain = Vec::new();
    for i in 0..nodes.len() as u32 {
        let mut t = i;
        while let (Some(to), NONE) = (nodes[t as usize].to(), ends[t as usize]) {
            if chain.len() == nodes.len() {
                return Err(Fault::at(Code::ReferenceLoop, nodes[i as usize].expr));
            }
            chain.push(t);
            t = to;
        }
        if ends[t as usize] == NONE {
            ends[t as usize] = t;
            if let Some(Base::Import { from, decl }) = nodes[t as usize].base {
                let chain = core::iter::successors(Some(imports[from as usize].at(decl)), |t| t.base());
                let refines = |t: &Type<'_>| matches!(t.node().base().map(|b| b.case()), Some(NodeBaseCase::Refines(_)));
                depths[t as usize] = chain.filter(refines).count() as u32;
            }
        }
        let end = ends[t as usize];
        while let Some(c) = chain.pop() {
            let base = nodes[c as usize].base;
            let (Some(Base::Alias(to) | Base::Refines(to)), kind) = (base, nodes[end as usize].kind) else { unreachable!("a reference") };
            ends[c as usize] = end;
            depths[c as usize] = depths[to as usize] + matches!(base, Some(Base::Refines(_))) as u32;
            if depths[c as usize] > MAX_REFINEMENTS {
                return Err(Fault::at(Code::RefinementDepth, nodes[i as usize].expr));
            }
            let target = nodes[to as usize].base;
            let n = &mut nodes[c as usize];
            n.kind = kind;
            if let (Some(Base::Alias(_)), Some(Base::Alias(_))) = (base, target) {
                n.base = target;
            }
        }
    }
    Ok(ends)
}
