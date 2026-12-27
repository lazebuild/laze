use alloc::{format, string::String, string::ToString, vec::Vec};
use alloc::collections::BTreeSet;

use super::compile::Mode;
use super::run::{MAX_MEMORIES, MAX_PARAMS};
use super::{At, Error};
use crate::cel::infer::{TypeId, Types};
use crate::cel::{is_name, Scope};
use crate::formats::layout::{Member, MemberKind, NodeKind as Kind};
use crate::html::TrustedKind;
use crate::{Interface, Package, Text, Type};

pub(super) struct Declared<'s> {
    pub(super) scope: Scope<'s>,
    pub(super) types: Types,
    /// The type of the output of a define, and so of a call of one.
    pub(super) output: TypeId,
    pub(super) imports: Vec<Interface<'s>>,
    pub(super) renders: Vec<bool>,
    pub(super) members: Vec<(u32, u32)>,
    pub(super) values: Vec<Value<'s>>,
    pub(super) exports: Vec<Export<'s>>,
    roots: BTreeSet<String>,
    package: Package<'s>,
    aliases: Vec<&'s str>,
}

pub(super) struct Value<'s> {
    pub(super) name: String,
    pub(super) ty: TypeId,
    pub(super) laze: Type<'s>,
    pub(super) import: u32,
    pub(super) member: u32,
}

pub(super) struct Export<'s> {
    pub(super) name: String,
    pub(super) params: Vec<(String, TypeId)>,
    pub(super) interface: Interface<'s>,
    pub(super) member: u32,
}

pub(super) fn fault(at: String, message: impl Into<Text>) -> Error {
    Error { at: At::Package(at.into()), message: message.into() }
}

fn seen(scope: &Scope, types: &mut Types, t: Type<'_>) -> Result<TypeId, String> {
    if matches!(t.node().kind(), Kind::Sink | Kind::Source) {
        return Err("a template set takes no sink or source but its own".into());
    }
    if t.trusted().is_some() && TrustedKind::of(t).is_none() {
        return Err("a template takes the trusted types of laze:html and no other".into());
    }
    types.schema(scope, t).ok_or_else(|| "its type nests too deeply for a template".into())
}

impl Mode {
    /// If `member` has no result and ends with the sinks of this mode, the number of params before
    /// them.
    fn renders(self, i: Interface<'_>, member: Member<'_>) -> Option<u32> {
        let params = member.params();
        let n = params.len().checked_sub(match self {
            Mode::Text => 1,
            Mode::Html => 2,
        })?;
        let sink = |j: u32| {
            let t = i.at(params.get(j).type_()).deref();
            (t.node().kind() == Kind::Sink).then(|| t.at(t.node().elem_ty()).deref())
        };
        let ends = match self {
            Mode::Text => sink(n).is_some_and(|t| t.node().kind() == Kind::U8),
            Mode::Html => {
                sink(n).is_some_and(|t| TrustedKind::of(t) == Some(TrustedKind::Html))
                    && sink(n + 1).is_some_and(|t| t.same(crate::html::TYPE_REPORT))
            }
        };
        (ends && member.type_().get().is_none()).then_some(n)
    }

    fn exports(self) -> &'static str {
        match self {
            Mode::Text => "a func that a template set exports ends with a sink of u8, and has no result",
            Mode::Html => "a func that a template set exports ends with a sink of html.html and a sink of html.report, and has no result",
        }
    }
}

impl<'s> Declared<'s> {
    pub(super) fn new(package: Package<'s>, mode: Mode) -> Result<Declared<'s>, Error> {
        let linked = package.linked();
        let worlds = linked.layout.worlds();
        if worlds.len() != 1 {
            return Err(Error::plain(format!("{} declares {} worlds, and a template set's package declares one", linked.package(), worlds.len())));
        }
        let world = worlds.get(0);
        let aliases: Vec<&str> = linked.schema.uses().get().into_iter().flatten().map(|e| e.key().as_str()).collect();
        let interface = |e: crate::formats::layout::WorldEntry<'_>| {
            let of = match e.package() {
                0 => package,
                k => package.import(k - 1),
            };
            let prefix = match e.package() {
                0 => String::new(),
                k => format!("{}.", aliases[k as usize - 1]),
            };
            (Interface { schemas: of.schemas, schema: of.schema, index: e.interface() }, prefix)
        };
        let scope = Scope::for_package(package);
        let mut types = Types::default();
        let output = match mode {
            Mode::Text => TypeId::STRING,
            Mode::Html => types.schema(&scope, crate::html::TYPE_HTML).ok_or_else(|| Error::plain("a template set in HTML mode uses laze:html"))?,
        };
        let mut d = Declared {
            scope,
            types,
            output,
            imports: Vec::new(),
            renders: Vec::new(),
            members: Vec::new(),
            values: Vec::new(),
            exports: Vec::new(),
            roots: BTreeSet::new(),
            package,
            aliases: aliases.clone(),
        };
        for (k, e) in world.imports().iter().enumerate() {
            let (i, prefix) = interface(e);
            let root = format!("{prefix}{}", i.name());
            d.roots.insert(root.split('.').next().expect("a name").to_string());
            for (m, member) in i.members().iter().enumerate() {
                let name = format!("{root}.{}", member.name().as_str());
                let at = |message: String| fault(name.clone(), message);
                let ty = |node: u32| i.at(node);
                match member.kind() {
                    MemberKind::Value => {
                        let laze = ty(member.type_().get().expect("a value has a type"));
                        let cel = seen(&d.scope, &mut d.types, laze).map_err(at)?;
                        d.values.push(Value { name: name.clone(), ty: cel, laze, import: k as u32, member: m as u32 });
                    }
                    MemberKind::Func => {
                        let (n, result) = match (member.type_().get(), mode.renders(i, member)) {
                            (Some(r), _) => (member.params().len(), seen(&d.scope, &mut d.types, ty(r)).map_err(at)?),
                            (None, Some(n)) => (n, d.output),
                            (None, None) => continue,
                        };
                        if n as usize > MAX_PARAMS {
                            return Err(at(format!("a func that a template calls has at most {MAX_PARAMS} params")));
                        }
                        let params: Vec<_> = member.params().iter().take(n as usize).collect();
                        let mut typed = Vec::new();
                        for p in &params {
                            typed.push((p.name().as_str().to_string(), seen(&d.scope, &mut d.types, ty(p.type_())).map_err(at)?));
                        }
                        d.scope.declare(&name, typed, result, false).map_err(|e| at(e.message))?;
                        d.renders.push(member.type_().get().is_none());
                        d.members.push((k as u32, m as u32));
                    }
                }
            }
            d.imports.push(i);
        }
        let mut names = BTreeSet::new();
        for e in world.exports().iter() {
            let (i, _) = interface(e);
            for (m, member) in i.members().iter().enumerate() {
                let name = member.name().as_str();
                let at = |message: String| fault(format!("{}.{name}", i.name()), message);
                if member.kind() == MemberKind::Value {
                    return Err(at("a template set exports funcs, not values".into()));
                }
                if !is_name(name) {
                    return Err(at(format!("CEL can't call {name}")));
                }
                let n = mode.renders(i, member).ok_or_else(|| at(mode.exports().into()))?;
                let mut params = Vec::new();
                let mut memories = 0;
                for p in member.params().iter().take(n as usize) {
                    let t = i.at(p.type_());
                    let kind = t.deref().node().kind();
                    if kind == Kind::Flags {
                        return Err(at(format!("{} is flags, which a template set's export can't take", p.name().as_str())));
                    }
                    memories += usize::from(t.arg_kind() != crate::link::ArgKind::Scalar);
                    d.bindable(p.name().as_str()).map_err(at)?;
                    params.push((p.name().as_str().to_string(), seen(&d.scope, &mut d.types, t).map_err(at)?));
                }
                if params.len() > MAX_PARAMS || memories > MAX_MEMORIES {
                    return Err(at(format!("a func that a template set exports has at most {MAX_PARAMS} params, and {MAX_MEMORIES} that are not scalars")));
                }
                if !names.insert(name) {
                    return Err(at(format!("two exported interfaces have a func {name}")));
                }
                d.define(name, &params).map_err(at)?;
                d.exports.push(Export { name: name.to_string(), params, interface: i, member: m as u32 });
            }
        }
        Ok(d)
    }

    pub(super) fn define(&mut self, name: &str, params: &[(String, TypeId)]) -> Result<(), String> {
        self.scope.declare(name, params.to_vec(), self.output, true).map_err(|e| e.message)?;
        self.renders.push(true);
        Ok(())
    }

    pub(super) fn bindable(&self, name: &str) -> Result<(), String> {
        if self.roots.contains(name) {
            return Err(format!("{name} names an imported interface"));
        }
        if !is_name(name) {
            return Err(format!("CEL can't refer to {name}"));
        }
        Ok(())
    }

    /// The type that a define writes as `source`.
    pub(super) fn written(&mut self, source: &str) -> Result<TypeId, String> {
        let invalid = || format!("invalid type {source:?}");
        let (scope, package, aliases) = (&self.scope, self.package, &self.aliases);
        self.types.parse(source, &mut |types, name| {
            let t = match name.split_once('.') {
                Some((alias, name)) => {
                    let i = aliases.iter().position(|a| *a == alias).ok_or_else(|| format!("no package {alias}"))?;
                    package.import(i as u32).get(name).ok_or_else(|| format!("{alias} has no type {name}"))?
                }
                None if name.is_empty() => return Err(invalid()),
                None => package.get(name).ok_or_else(|| format!("no type {name}"))?,
            };
            types.schema(scope, t).ok_or_else(invalid)
        })
    }
}

pub(super) fn line_starts(text: &str) -> Vec<u32> {
    core::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i as u32 + 1)).collect()
}
