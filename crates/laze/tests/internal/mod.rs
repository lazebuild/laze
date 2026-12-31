//! Tests that need private modules of the crate. `lib.rs` includes this folder as a module.

mod chains;
mod link_check;
mod resolve_suite;
mod schema_oracle;
mod schema_resolve;

use crate::cel::infer::Types;
use crate::cel::lower::{Builder, Var};
use crate::cel::scope::Fields;
use crate::cel::{rules_of, Error, Expression, Lit, Rule, Scope};
use crate::formats::layout::{NodeBaseCase, NodeKind, NodeShapeCase};
use crate::formats::meta::TypeCase;
use crate::formats::program::Program;
use crate::machine::{Bound, Bundles, Machine, Run, Slot, Stop, REGIONS};
use crate::view::{Arena, Mem, View};
use crate::{Limits, Package, Spent, Type};

pub struct TNode {
    pub kind: NodeKind,
    pub name: String,
    pub size: u32,
    pub align: u32,
    pub len: u32,
    pub disc_size: u32,
    pub payload_offset: u32,
    pub elem: Option<Type<'static>>,
    pub fields: Vec<TField>,
    pub cases: Vec<TCase>,
    pub flags: Vec<String>,
    pub rules: Vec<TRule>,
    pub link: Option<(u32, String)>,
    pub json: TJson,
}

pub struct TField {
    pub name: String,
    pub key: String,
    pub offset: u32,
    pub ty: Type<'static>,
    pub rest: bool,
}

pub struct TCase {
    pub name: String,
    pub ty: Option<Type<'static>>,
}

#[derive(Debug, PartialEq)]
pub struct TRule {
    pub id: String,
    pub message: String,
    pub expression: String,
    pub args: Vec<(String, Lit)>,
}

#[derive(Default)]
pub struct TJson {
    pub tag: String,
    pub shorthand: bool,
    pub untagged: bool,
    pub entries: bool,
    pub fallback: Option<u32>,
}

impl TNode {
    pub fn field(&self, name: &str) -> &TField {
        self.fields
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no field {name}"))
    }
}

pub fn decl_name(t: Type<'_>) -> String {
    let l = t.linked();
    if t.index >= l.decl_count() {
        return String::new();
    }
    let d = l.schema.declarations().entries().get(t.index);
    let base = t.node().base().map(|b| b.case());
    let x = d.value();
    let plain =
        base.is_none() && matches!(t.node().kind(), k if k.is_primitive()) && x.rules().is_none();
    if plain || matches!(base, Some(NodeBaseCase::Alias(_))) {
        return String::new();
    }
    d.key().as_str().to_string()
}

pub fn chain_rules(t: Type<'static>) -> Vec<Rule<'static>> {
    let chain: Vec<_> = std::iter::successors(Some(t), |t| t.base()).collect();
    chain.into_iter().rev().flat_map(rules_of).collect()
}

pub fn node_of(t: Type<'static>) -> TNode {
    let mut t = t;
    if let Some(NodeBaseCase::Alias(to)) = t.node().base().map(|b| b.case()) {
        t = t.at(to);
    }
    let n = t.node();
    let mut out = TNode {
        kind: n.kind(),
        name: decl_name(t),
        size: n.size(),
        align: n.align() as u32,
        len: 0,
        disc_size: 0,
        payload_offset: 0,
        elem: None,
        fields: Vec::new(),
        cases: Vec::new(),
        flags: Vec::new(),
        rules: Vec::new(),
        link: None,
        json: TJson::default(),
    };
    let import = matches!(
        n.base().map(|b| b.case()),
        Some(NodeBaseCase::Import(_))
    );
    if n.kind().is_type() && !import {
        out.rules = chain_rules(t)
            .into_iter()
            .map(|r| TRule {
                id: r.id.to_string(),
                message: r.message.map_or(String::new(), |m| m.to_string()),
                expression: r.expression.to_string(),
                args: r
                    .args
                    .iter()
                    .map(|(n, a)| (n.to_string(), a.clone()))
                    .collect(),
            })
            .collect();
    }
    let mut s = t;
    while let Some(b) = s.node().base() {
        match b.case() {
            NodeBaseCase::Import(p) => {
                let imp = s.package().import(p.from()).linked();
                let name = imp
                    .schema
                    .declarations()
                    .entries()
                    .get(p.decl())
                    .key()
                    .as_str()
                    .to_string();
                out.link = Some((p.from(), name));
                return out;
            }
            NodeBaseCase::Alias(to) | NodeBaseCase::Refines(to) => s = s.at(to),
        }
    }
    let d = s.node();
    let x = s.expr().map(|x| x.case());
    if matches!(out.kind, NodeKind::Variant | NodeKind::Option | NodeKind::Result | NodeKind::Enum) {
        (out.disc_size, out.payload_offset) = (d.disc_size(), d.payload_offset());
    }
    let mut fields = Vec::new();
    match d.shape().case() {
        NodeShapeCase::Elem(e) => (out.elem, out.len) = (Some(s.at(e.type_())), e.len()),
        NodeShapeCase::Labels(n) => out.len = n,
        NodeShapeCase::Record(f) => fields.extend(f.fields()),
        NodeShapeCase::Variant(_) | NodeShapeCase::Leaf | NodeShapeCase::Base(_) => {}
    }
    for (i, f) in fields.into_iter().enumerate() {
        let (mut name, mut key, mut rest) = (i.to_string(), i.to_string(), false);
        if let (NodeKind::Record, Some(TypeCase::Record(r))) = (out.kind, x) {
            let rf = r.fields().get(i as u32);
            name = rf.name().as_str().to_string();
            key = name.clone();
            if let Some(j) = rf.type_().json_name() {
                (key, rest) = (j.as_str().to_string(), j.as_str() == laze::expr::JSON_REST);
            }
        }
        out.fields.push(TField {
            name,
            key,
            offset: f.offset(),
            ty: s.at(f.type_()),
            rest,
        });
    }
    let names: Vec<String> = match (out.kind, x) {
        (NodeKind::Option, _) => vec!["none".into(), "some".into()],
        (NodeKind::Result, _) => vec!["ok".into(), "error".into()],
        (NodeKind::Enum, Some(TypeCase::Enum(e))) => {
            e.cases().iter().map(|c| c.as_str().to_string()).collect()
        }
        (NodeKind::Variant, Some(TypeCase::Variant(v))) => {
            let names: Vec<String> = v
                .cases()
                .iter()
                .map(|c| c.name().as_str().to_string())
                .collect();
            if let Some(j) = v.json().get() {
                out.json.tag = j
                    .tag()
                    .get()
                    .map_or(String::new(), |t| t.as_str().to_string());
                out.json.shorthand = j.shorthand().get().unwrap_or(false);
                out.json.untagged = j.untagged().get().unwrap_or(false);
                out.json.fallback = j
                    .fallback()
                    .get()
                    .and_then(|f| names.iter().position(|c| c == f.as_str()))
                    .map(|i| i as u32);
            }
            names
        }
        (NodeKind::Flags, Some(TypeCase::Flags(f))) => {
            out.flags = f.flags().iter().map(|f| f.as_str().to_string()).collect();
            Vec::new()
        }
        (NodeKind::List, Some(TypeCase::List(l))) => {
            out.json.entries = l
                .json()
                .get()
                .and_then(|j| j.entries().get())
                .unwrap_or(false);
            Vec::new()
        }
        _ => Vec::new(),
    };
    for (i, name) in names.into_iter().enumerate() {
        let payload = if out.kind == NodeKind::Enum { None } else { d.case(i as u32) };
        let ty = payload.map(|c| s.at(c));
        out.cases.push(TCase { name, ty });
    }
    out
}

pub fn node(l: Package<'static>, name: &str) -> TNode {
    node_of(l.get(name).unwrap_or_else(|| panic!("no type {name}")))
}

/// One expression compiled alone, for tests of what no check or render gives: the type of an
/// expression, its code, and the slot it leaves.
pub struct Harness {
    pub scope: Scope<'static>,
    pub types: Types,
    pub bundles: Bundles<'static>,
}

impl Harness {
    pub fn new(package: Package<'static>) -> Harness {
        let scope = Scope::for_package(package);
        let bundles = Bundles::number(scope.schemas.clone());
        Harness { scope, types: Types::default(), bundles }
    }

    /// Checks `source` with `this` of the type `this`.
    pub fn check(&mut self, this: Type<'_>, source: &str) -> Result<Expression, Error> {
        let ty = self.types.schema(&self.scope, this).ok_or_else(|| Error::whole("this nests too deeply"))?;
        self.scope.check(&mut self.types, source, &[("this", ty)], &mut Fields::default())
    }

    /// The program of the one func that `e` lowers to.
    pub fn lower(&self, e: &Expression) -> Result<Vec<u8>, Error> {
        let mut b = Builder::new(&self.scope, None);
        b.lower(&self.types, e, &[("this", Var::Local(0))])?;
        Ok(b.finish(None).expect("a program of one func"))
    }

    /// Runs func 0 of `code` with no limit on its steps, over `this` if it takes it: a type and the
    /// offset of its value in `mem`. Returns the slot it leaves and what it spent.
    pub fn run(&self, code: &[u8], this: Option<(Type<'_>, u32)>, mem: &[u8]) -> (Result<Slot, Stop>, Spent) {
        let program = program_of(code);
        let bound = Bound::new(&self.bundles, program, None, Vec::new());
        let run = Run { bundles: &self.bundles, program, bound: &bound, mem: Mem::new(mem), args: &[], values: &[], bounds: &[] };
        let mut work = Arena::new();
        let mut m = Machine::new(&mut work);
        let limits = Limits { steps: u64::MAX, bytes: Limits::MAX_BYTES, output: 0, depth: 0 };
        m.ready(&Machine::plan(&bound.sizes, 1, [0; REGIONS], [0; REGIONS]), limits).unwrap();
        if let Some((ty, off)) = this {
            m.push_value(&run, crate::machine::host::global(&self.bundles, ty), off).unwrap();
        }
        let r = m.run(&run, 0);
        (r, m.spent())
    }
}

pub fn program_of(code: &[u8]) -> Program<'_> {
    Program(View::new(code, crate::RESERVED))
}
