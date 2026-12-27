use crate::cel::ast::{self, Expr};
use crate::cel::check;
use crate::cel::infer::{TypeId, Types};
use crate::cel::functions::StdFn;
use crate::cel::{parse, Error, Expression, Function};
use crate::formats::layout::{NodeBaseCase, NodeKind as Kind};
use crate::machine::Schemas;
use crate::{Linked, Package, Type, GLOBAL};
use alloc::collections::BTreeMap;
use alloc::{format, string::String, string::ToString, vec, vec::Vec};

#[derive(Default)]
pub(crate) struct Functions {
    pub(crate) list: Vec<Function>,
    by_name: BTreeMap<String, u32>,
    by_first: BTreeMap<String, u32>,
}

impl Functions {
    pub(crate) fn find(&self, name: &str) -> Option<u32> {
        self.by_name.get(name).copied()
    }

    pub(crate) fn shadowed(&self, var: &str) -> Option<&str> {
        self.by_first.get(var).map(|id| self.list[*id as usize].name.as_str())
    }

    fn push(&mut self, f: Function) -> u32 {
        let id = self.list.len() as u32;
        self.by_name.insert(f.name.clone(), id);
        if !f.define {
            let first = f.name.split('.').next().unwrap_or_default();
            self.by_first.entry(first.to_string()).or_insert(id);
        }
        self.list.push(f);
        id
    }
}

#[derive(Default)]
pub(crate) struct Fields<'s>(BTreeMap<u32, (u32, BTreeMap<&'s str, u32>)>);

impl<'s> Fields<'s> {
    const SEARCHES: u32 = 8;

    pub(crate) fn find(&mut self, scope: &Scope<'s>, object: Type<'s>, name: &str) -> Option<u32> {
        let (searches, index) = self.0.entry(scope.schemas.id(object)).or_default();
        if *searches < Self::SEARCHES {
            *searches += 1;
            return object.names().position(|n| n == name).map(|i| i as u32);
        }
        if index.is_empty() {
            *index = object.names().zip(0..).collect();
        }
        index.get(name).copied()
    }
}

fn decls_of<'a>(l: &'a Linked<'a>, aliases: bool) -> impl Iterator<Item = (u32, &'a str)> + 'a {
    (0..l.decl_count())
        .filter(move |&i| {
            let n = l.layout.types().get(i);
            let alias = n.base().is_some_and(|b| matches!(b.case(), NodeBaseCase::Alias(_)));
            (aliases || !alias) && n.kind().is_type()
        })
        .map(move |i| (i, l.schema.declarations().entries().get(i).key().as_str()))
}

/// Whether an error names a type of kind `k` by its declaration or path.
fn has_name(k: Kind) -> bool {
    matches!(k, Kind::Record | Kind::Variant | Kind::Result | Kind::Tuple | Kind::Flags | Kind::Enum | Kind::Trusted)
}

pub(crate) struct Scope<'s> {
    pub(crate) schemas: Schemas<'s>,
    names: Names<'s>,
    pub(crate) strings: bool,
    functions: Functions,
}

impl<'s> Scope<'s> {
    #[cfg(test)]
    pub(crate) fn of(package: Package<'s>) -> Scope<'s> {
        Scope::named(&[(None, package)])
    }

    pub(crate) fn for_package(package: Package<'s>) -> Scope<'s> {
        let aliases = package.linked().schema.uses().get().into_iter().flatten().map(|e| Some(e.key().as_str()));
        let imports = (0..package.linked().imports.len() as u32).map(|i| package.import(i));
        let all: Vec<_> = core::iter::once((None, package)).chain(aliases.zip(imports)).collect();
        Scope { strings: true, ..Scope::named(&all) }
    }

    pub(crate) fn for_rules(package: Package<'s>) -> Scope<'s> {
        Scope::new(&[package])
    }

    pub(crate) fn new(packages: &[Package<'s>]) -> Scope<'s> {
        let schemas = Schemas::new(packages, GLOBAL).expect("memory for the types");
        Scope { schemas, names: Names::default(), strings: false, functions: Functions::default() }
    }

    fn named(schemas: &[(Option<&'s str>, Package<'s>)]) -> Scope<'s> {
        let mut scope = Scope::new(&schemas.iter().map(|s| s.1).collect::<Vec<_>>());
        let count = scope.schemas.count() as usize;
        let mut n = Names { of: vec![NONE; count], ..Names::default() };
        n.aliases = schemas.iter().filter_map(|s| Some(s.0?.to_string())).collect();
        let first = |n: &Names, s: &'s str| match n.aliases.binary_search_by(|a| a.as_str().cmp(s)) {
            Ok(i) => Segment::Alias(i as u32),
            Err(_) => Segment::Name(s),
        };
        let (mut own, mut imported) = (Vec::new(), Vec::new());
        for &(alias, package) in schemas {
            let root = alias.map_or(NONE, |a| n.node(NONE, first(&n, a)));
            for (index, name) in decls_of(package.linked(), alias.is_some()) {
                own.push((package.at(index), n.node(root, Segment::Name(name))));
            }
            let aliases = package.linked().schema.uses().get().into_iter().flatten().map(|e| e.key().as_str());
            for (alias, i) in aliases.zip(0..) {
                let (root, import) = (n.node(NONE, first(&n, alias)), package.import(i));
                imported.extend(decls_of(import.linked(), false).map(|(index, name)| (import.at(index), n.node(root, Segment::Name(name)))));
            }
        }
        for &(_, name) in &own {
            n.taken[name as usize] = true;
        }
        let home = |&&(t, _): &&(Type<'s>, u32)| scope.type_of(scope.id(t)).linked().hash == t.linked().hash;
        for &(t, name) in own.iter().filter(home).chain(&own) {
            let of = &mut n.of[scope.id(t) as usize];
            if *of == NONE {
                *of = name;
            }
        }
        for &(t, name) in &imported {
            let id = scope.id(t) as usize;
            if n.of[id] == NONE && !core::mem::replace(&mut n.taken[name as usize], true) {
                n.of[id] = name;
            }
        }
        let mut seen = vec![false; count];
        let mut work: Vec<(Type<'s>, u32, Option<&'s str>)> = Vec::new();
        for (t, name) in own.into_iter().chain(imported) {
            work.push((t, name, None));
            while let Some((t, parent, segment)) = work.pop() {
                let id = scope.id(t);
                if core::mem::replace(&mut seen[id as usize], true) {
                    continue;
                }
                if n.of[id as usize] == NONE {
                    let name = match segment {
                        Some(s) => n.node(parent, Segment::Name(s)),
                        None => parent,
                    };
                    n.of[id as usize] = match core::mem::replace(&mut n.taken[name as usize], true) {
                        true => n.node(NONE, Segment::Number(id)),
                        false => name,
                    };
                }
                let name = n.of[id as usize];
                let d = t.deref();
                let node = d.node();
                let start = work.len();
                match node.kind() {
                    Kind::Record => {
                        let fields = node.fields().iter().zip(d.names());
                        work.extend(fields.map(|(f, s)| (d.at(f.type_()), name, Some(s))));
                    }
                    Kind::Variant | Kind::Result => {
                        let cases = node.cases().iter().zip(d.names());
                        work.extend(cases.filter_map(|(c, s)| Some((d.at(c.get()?), name, Some(s)))));
                    }
                    Kind::List => work.push((d.at(node.elem_ty()), name, Some("[]"))),
                    Kind::Map => {
                        let entry = d.at(node.elem_ty()).node();
                        work.push((d.at(entry.fields().get(1).type_()), name, Some("[]")));
                    }
                    Kind::Option => work.push((d.at(node.elem_ty()), name, Some("some"))),
                    Kind::Box => {
                        let payload = d.at(node.elem_ty());
                        let of = &mut n.of[scope.id(payload) as usize];
                        if *of == NONE {
                            *of = name;
                        }
                        work.push((payload, name, None));
                    }
                    _ => {}
                }
                work[start..].reverse();
            }
        }
        for id in 0..count as u32 {
            if !has_name(scope.type_of(id).node().kind()) {
                n.of[id as usize] = NONE;
            }
        }
        scope.names = n;
        scope
    }

    pub(crate) fn id(&self, mut t: Type<'_>) -> u32 {
        while let Some(NodeBaseCase::Alias(_) | NodeBaseCase::Import(_)) = t.node().base().map(|b| b.case()) {
            t = t.base().expect("a reference's base");
        }
        self.schemas.id(t)
    }

    pub(crate) fn type_of(&self, id: u32) -> Type<'s> {
        self.schemas.type_of(id)
    }

    pub(crate) fn name(&self, id: u32) -> String {
        let n = &self.names;
        let mut segments = Vec::new();
        let mut at = n.of.get(id as usize).copied().unwrap_or(NONE);
        if at == NONE {
            return format!("#{id}");
        }
        while at != NONE {
            let (parent, segment) = n.nodes[at as usize];
            segments.push(segment);
            at = parent;
        }
        let mut out = String::new();
        for (i, segment) in segments.into_iter().rev().enumerate() {
            match segment {
                Segment::Name("[]") => out.push_str("[]"),
                Segment::Name(s) => {
                    if i > 0 {
                        out.push('.');
                    }
                    out.push_str(s);
                }
                Segment::Alias(a) => out.push_str(&n.aliases[a as usize]),
                Segment::Number(id) => out.push_str(&format!("#{id}")),
            }
        }
        out
    }

    /// Declares the function `name`, which is a define of a template set if `define` is true.
    pub(crate) fn declare(&mut self, name: &str, params: Vec<(String, TypeId)>, result: TypeId, define: bool) -> Result<u32, Error> {
        const MACROS: [&str; 6] = ["has", "all", "exists", "exists_one", "map", "filter"];
        const RESERVED: [&str; 19] = [
            "dyn", "type", "bytes", "timestamp", "duration", "list", "null_type", "optMap", "optFlatMap",
            "getDate", "getDayOfMonth", "getDayOfWeek", "getDayOfYear", "getFullYear", "getHours",
            "getMilliseconds", "getMinutes", "getMonth", "getSeconds",
        ];
        const NAMESPACES: [&str; 9] = ["cel", "optional", "strings", "math", "lists", "sets", "base64", "regex", "proto"];
        let fail = |msg: &str| Err(Error::whole(format!("function {name:?} {msg}")));
        if qualified_name(name).as_deref() != Some(name) {
            return fail("is not an identifier or a dotted name");
        }
        let (namespace, last) = match name.split_once('.') {
            Some((n, _)) => (Some(n), name.rsplit('.').next()),
            None => (None, None),
        };
        if StdFn::find(true, name).is_some()
            || MACROS.contains(&name)
            || RESERVED.contains(&name)
            || namespace.is_some_and(|n| NAMESPACES.contains(&n))
            || last.is_some_and(|n| MACROS[1..].contains(&n))
        {
            return fail("is a builtin");
        }
        if self.functions.find(name).is_some() {
            return fail("is declared twice");
        }
        Ok(self.functions.push(Function { name: name.to_string(), params, result, define }))
    }

    pub(crate) fn functions(&self) -> &[Function] {
        &self.functions.list
    }

    pub(crate) fn function(&self, id: u32) -> &Function {
        &self.functions.list[id as usize]
    }

    pub(crate) fn shadowed(&self, var: &str) -> Option<&str> {
        self.functions.shadowed(var)
    }

    pub(crate) fn parse(&self, source: &str) -> Result<Expr, Error> {
        parse::parse(source, &self.functions, self.strings)
    }

    /// Checks `expr`, which may call the declared functions.
    pub(crate) fn check_with(
        &self,
        types: &mut Types,
        expr: Expr,
        vars: &[(&str, TypeId)],
        fields: &mut Fields<'s>,
    ) -> Result<Expression, Error> {
        if let Some((v, f)) = vars.iter().find_map(|(v, _)| Some((v, self.shadowed(v)?))) {
            return Err(Error::whole(format!("the variable {v} shadows the function {f}")));
        }
        let checked = check::check_with(self, types, vars, &self.functions, &expr, fields)?;
        Ok(Expression { expr, checked })
    }

    /// Parses and checks `source`, which may not call them.
    pub(crate) fn check(&self, types: &mut Types, source: &str, vars: &[(&str, TypeId)], fields: &mut Fields<'s>) -> Result<Expression, Error> {
        let none = Functions::default();
        let expr = parse::parse(source, &none, self.strings)?;
        let checked = check::check_with(self, types, vars, &none, &expr, fields)?;
        Ok(Expression { expr, checked })
    }
}

pub(crate) fn qualified_name(source: &str) -> Option<String> {
    let e = parse::parse(source, &Functions::default(), false).ok()?;
    ast::qualified_name(&e.nodes, e.root()).filter(|n| !n.starts_with('.'))
}

pub(crate) fn is_name(name: &str) -> bool {
    !name.contains('.') && qualified_name(name).as_deref() == Some(name)
}

const NONE: u32 = u32::MAX;

#[derive(Default)]
struct Names<'s> {
    nodes: Vec<(u32, Segment<'s>)>,
    index: BTreeMap<(u32, Segment<'s>), u32>,
    taken: Vec<bool>,
    of: Vec<u32>,
    aliases: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Segment<'s> {
    Name(&'s str),
    Alias(u32),
    Number(u32),
}

impl<'s> Names<'s> {
    fn node(&mut self, parent: u32, segment: Segment<'s>) -> u32 {
        let next = self.nodes.len() as u32;
        let at = *self.index.entry((parent, segment)).or_insert(next);
        if at == next {
            self.nodes.push((parent, segment));
            self.taken.push(false);
        }
        at
    }
}
