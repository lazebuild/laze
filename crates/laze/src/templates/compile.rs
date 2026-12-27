use alloc::{boxed::Box, format, string::String, string::ToString, vec, vec::Vec};
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;

use super::declare::{fault, line_starts, Declared};
use super::flow::Flow;
use super::html::Hole;
use super::parse::{self, Define, Node, Src};
use super::{bundle, At, Error};
use crate::cel::ast::{Callee, Expr, ExprKind, Node as ExprNode, NodeRef};
use crate::cel::infer::{Class, Type, TypeId, Types};
use crate::cel::scope::Fields;
use crate::cel::{is_name, Expression, Scope};
use crate::html::TrustedKind;
use crate::formats::program::Escaper;
use crate::link::Refused;
use crate::{Package, Text};
use core::fmt;

pub(super) const MAX_SOURCE: usize = 1 << 22;

pub(super) const MAX_SOURCES: usize = 1 << 10;

pub(crate) const MAX_NESTING: usize = 100;

const MAX_VALUE_DEPTH: u32 = 250;

pub(super) struct Source {
    pub(super) label: Arc<str>,
    pub(super) rank: u32,
    pub(super) lines: Vec<u32>,
    pub(super) len: u32,
    defines: Vec<Define>,
}

impl Source {
    pub(super) fn error(&self, at: u32, message: impl Into<Text>) -> Error {
        locate(&self.label, &self.lines, at, message)
    }
}

/// What a template set writes (`spec/template.md` Sets).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Text, with each value written as it is. Each export ends with a sink of `u8`.
    Text,
    /// HTML, with each value escaped for its place. Each export ends with a sink of `html.html` and
    /// a sink of `html.report`.
    Html,
}

/// Compiles the template set of `package` (`spec/template.md` Sets) to a `.laze` file, which
/// [`Set::load`](super::Set::load) loads. Each source is a label and a text.
///
/// Writes each error to `diagnostics` in order of place, and then fails with
/// [`CompileError::Invalid`]. A set without errors writes its warnings instead: a param, `let` or
/// loop variable that nothing reads, unless its name is `_`, and a define that nothing calls,
/// unless it is an export.
///
/// The compiler stops after the first kind of error that it finds, in this order:
///
/// 1. an error of the package or of the size of the set
/// 2. each duplicate label, and the first parse error of each source
/// 3. the first error in the name or params of each define
/// 4. the first error in the body of each define
pub fn compile(
    mode: Mode,
    package: Package<'_>,
    sources: &[(&str, &str)],
    diagnostics: &mut dyn FnMut(&Diagnostic) -> Result<(), Refused>,
) -> Result<Vec<u8>, CompileError> {
    let mut found = Found::default();
    let program = build(mode, package, sources, &mut found).unwrap_or_else(|e| {
        found.errors.push(e);
        None
    });
    let (list, severity) = match found.errors.is_empty() {
        true => (found.warnings, Severity::Warning),
        false => (found.errors, Severity::Error),
    };
    for Error { at, message } in list {
        diagnostics(&Diagnostic { severity, at, message }).map_err(|Refused| CompileError::Refused)?;
    }
    program.ok_or(CompileError::Invalid)
}

/// Whether a [`Diagnostic`] keeps the set from compiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// The set does not compile.
    Error,
    /// The set compiles, but has something that it does not use.
    Warning,
}

/// An error or a warning that [`compile`] finds in a template set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Whether it is an error or a warning.
    pub severity: Severity,
    /// Where it is.
    pub at: At,
    /// A description for a person to read.
    pub message: Text,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.severity {
            Severity::Error => self.at.say(f, &self.message),
            Severity::Warning => self.at.say(f, &format_args!("warning: {}", self.message)),
        }
    }
}

/// Why [`compile`] failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// The set has an error, which `diagnostics` received.
    Invalid,
    /// `diagnostics` refused an error or a warning.
    Refused,
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CompileError::Invalid => "the template set has errors",
            CompileError::Refused => "the diagnostics refused a write",
        })
    }
}

impl core::error::Error for CompileError {}

struct Decl<'a> {
    name: String,
    params: Vec<(String, TypeId)>,
    export: Option<u32>,
    of: Option<(usize, &'a Define)>,
}

fn build(mode: Mode, package: Package<'_>, sources: &[(&str, &str)], found: &mut Found) -> Result<Option<Vec<u8>>, Error> {
    let mut declared = Declared::new(package, mode)?;
    if sources.len() > MAX_SOURCES {
        return Err(Error { at: At::None, message: format!("a set has more than {MAX_SOURCES} sources").into() });
    }
    let mut size = 0;
    for &(label, text) in sources {
        size += label.len() + text.len();
        within(label, size)?;
    }
    let mut parsed: Vec<Source> = Vec::new();
    let mut labels = BTreeMap::new();
    for &(label, text) in sources {
        if labels.contains_key(label) {
            found.errors.push(Error { at: At::Source(Text::new(label)), message: "duplicate source".into() });
            continue;
        }
        labels.insert(label, parsed.len());
        let (label, lines) = (Arc::from(label), line_starts(text));
        let defines = parse::parse(text).unwrap_or_else(|e| {
            found.errors.push(locate(&label, &lines, e.at, e.message));
            Vec::new()
        });
        parsed.push(Source { label, rank: 0, lines, len: text.len() as u32, defines });
    }
    if !found.errors.is_empty() {
        return Ok(None);
    }
    for (rank, &i) in labels.values().enumerate() {
        parsed[i].rank = rank as u32;
    }
    let decls = declare(&mut declared, &parsed, found);
    if !found.errors.is_empty() {
        return Ok(None);
    }
    let types = core::mem::take(&mut declared.types);
    let Declared { scope, values, .. } = &declared;
    let mut c = Compiler {
        declared: &declared,
        types,
        vars: Vars::new(),
        first: scope.functions().iter().position(|f| f.define).expect("an export") as u32,
        source: &parsed[0],
        unit: 0,
        called: vec![false; decls.len()],
        hosts: BTreeSet::new(),
        fields: Fields::default(),
        warnings: Vec::new(),
    };
    for v in values {
        c.vars.push(&v.name, Var::new(&c.types, v.ty, None));
    }
    let mut order: Vec<usize> = (0..decls.len()).collect();
    order.sort_by_key(|&k| decls[k].of.map(|(source, d)| (source, d.name.at)));
    let mut compiled = Vec::new();
    for k in order {
        let d = &decls[k];
        let (source, define) = d.of.expect("a define");
        c.vars.leave(values.len());
        (c.unit, c.source) = (k, &parsed[source]);
        for (i, (name, ty)) in d.params.iter().enumerate() {
            let at = match (&define.params, d.export) {
                (Some(params), _) => c.source.error(params[i].0.at, "").at,
                (None, Some(e)) => {
                    let e = &declared.exports[e as usize];
                    At::Package(format!("{}.{}.{name}", e.interface.name(), e.name).into())
                }
                (None, None) => unreachable!("a define that is not an export has a line"),
            };
            c.vars.push(name, Var::new(&c.types, *ty, Some((at, "param"))));
        }
        match c.body(define, mode == Mode::Html) {
            Ok(exprs) => {
                c.unbind(values.len());
                let id = c.first + k as u32;
                compiled.push(bundle::Define { id, export: d.export, params: &d.params, source, define, exprs });
            }
            Err(e) => found.errors.push(e),
        }
    }
    for (d, called) in decls.iter().zip(&c.called) {
        if d.export.is_none() && !called {
            let (source, define) = d.of.expect("a define");
            let source = &parsed[source];
            c.warnings.push((source.rank, source.error(define.name.at, format!("define {} is never called", d.name))));
        }
    }
    c.warnings.sort_by(|(r, a), (s, b)| match (&a.at, &b.at) {
        (At::Place { line, col, .. }, At::Place { line: l, col: k, .. }) => (r, line, col).cmp(&(s, l, k)),
        (x, y) => x.cmp(y),
    });
    found.warnings = c.warnings.into_iter().map(|(_, w)| w).collect();
    if !found.errors.is_empty() {
        return Ok(None);
    }
    let read: Vec<bool> = c.vars.list[..values.len()].iter().map(|v| v.1.used).collect();
    let set = bundle::Compiled { sources: &parsed, declared: &declared, defines: compiled, hosts: c.hosts, values: read };
    bundle::lower(scope, &c.types, set).map(Some)
}

fn declare<'a>(declared: &mut Declared, sources: &'a [Source], found: &mut Found) -> Vec<Decl<'a>> {
    let exports = declared.exports.iter().zip(0..);
    let mut decls: Vec<Decl> = exports.map(|(e, k)| Decl { name: e.name.clone(), params: e.params.clone(), export: Some(k), of: None }).collect();
    let mut index: BTreeMap<String, usize> = decls.iter().enumerate().map(|(k, d)| (d.name.clone(), k)).collect();
    for (si, source) in sources.iter().enumerate() {
        for d in &source.defines {
            let name = &d.name.text;
            let mut one = || -> Result<(), (u32, String)> {
                let at_name = |m: String| (d.name.at, m);
                let known = index.get(name).copied();
                if known.is_some_and(|k| decls[k].of.is_some()) {
                    return Err(at_name(format!("{name} is defined twice")));
                }
                let of = Some((si, d));
                let sig = match (known, &d.params) {
                    (Some(k), None) => {
                        decls[k].of = of;
                        return Ok(());
                    }
                    (Some(_), Some(_)) => {
                        return Err(at_name(format!("{name} is a func of an exported interface, which gives its params")));
                    }
                    (None, None) => {
                        return Err(at_name(format!("{name} is not a func of an exported interface: it needs its params")));
                    }
                    (None, Some(sig)) => sig,
                };
                if !is_name(name) {
                    return Err(at_name(format!("CEL can't call {name}")));
                }
                let mut params: Vec<(String, TypeId)> = Vec::new();
                let mut names = BTreeSet::new();
                for (p, t) in sig {
                    declared.bindable(&p.text).map_err(|m| (p.at, m))?;
                    if !names.insert(&p.text) {
                        return Err((p.at, format!("duplicate param {}", p.text)));
                    }
                    params.push((p.text.clone(), declared.written(&t.text).map_err(|m| (t.at, m))?));
                }
                declared.define(name, &params).map_err(at_name)?;
                index.insert(name.clone(), decls.len());
                decls.push(Decl { name: name.clone(), params, export: None, of });
                Ok(())
            };
            if let Err((at, m)) = one() {
                found.errors.push(source.error(at, m));
            }
        }
    }
    for d in decls.iter().filter(|d| d.of.is_none()) {
        let e = &declared.exports[d.export.expect("an export") as usize];
        found.errors.push(fault(format!("{}.{}", e.interface.name(), d.name), format!("no define for the func {}", d.name)));
    }
    decls
}

pub(super) fn within(label: &str, size: usize) -> Result<(), Error> {
    if size > MAX_SOURCE {
        let message = format!("the sources are larger than {MAX_SOURCE} bytes");
        return Err(Error { at: At::Source(Text::new(label)), message: message.into() });
    }
    Ok(())
}

pub(super) fn locate(label: &Arc<str>, lines: &[u32], at: u32, message: impl Into<Text>) -> Error {
    let line = lines.partition_point(|&s| s <= at);
    let col = at - lines[line - 1] + 1;
    Error { at: At::Place { label: label.clone().into(), line: line as u32, col }, message: message.into() }
}

pub(super) struct CExpr {
    pub(super) expression: Box<Expression>,
    pub(super) names: Vec<String>,
    ty: TypeId,
    depth: u32,
    pub(super) at: u32,
    pub(super) escaper: Escaper,
    /// Whether the expression is the whole of a hole that writes it unescaped, and calls a define
    /// or a func that renders. The call then writes to the output of the render.
    pub(super) stream: bool,
}

struct Var {
    ty: TypeId,
    depth: u32,
    bound: Option<(At, &'static str)>,
    used: bool,
}

impl Var {
    fn new(types: &Types, ty: TypeId, bound: Option<(At, &'static str)>) -> Var {
        Var { depth: types.levels(ty), ty, bound, used: false }
    }
}

pub(super) struct Vars<V> {
    pub(super) list: Vec<(String, V)>,
    named: BTreeMap<String, Vec<usize>>,
}

impl<V> Vars<V> {
    pub(super) fn new() -> Vars<V> {
        Vars { list: Vec::new(), named: BTreeMap::new() }
    }

    pub(super) fn push(&mut self, name: &str, v: V) {
        self.named.entry(name.to_string()).or_default().push(self.list.len());
        self.list.push((name.to_string(), v));
    }

    pub(super) fn find(&self, name: &str) -> Option<usize> {
        self.named.get(name)?.last().copied()
    }

    pub(super) fn leave(&mut self, mark: usize) -> Vec<(String, V)> {
        let left = self.list.split_off(mark);
        for (name, _) in &left {
            self.named.get_mut(name).expect("a variable in scope").pop();
        }
        left
    }
}

struct Compiler<'a, 's> {
    declared: &'a Declared<'s>,
    types: Types,
    vars: Vars<Var>,
    first: u32,
    unit: usize,
    source: &'a Source,
    called: Vec<bool>,
    hosts: BTreeSet<u32>,
    fields: Fields<'s>,
    warnings: Vec<(u32, Error)>,
}

impl<'a, 's> Compiler<'a, 's> {
    fn scope(&self) -> &'a Scope<'s> {
        &self.declared.scope
    }

    fn name(&self, t: TypeId) -> String {
        self.types.name(self.scope(), t)
    }

    fn hole(&self, t: TypeId) -> Hole {
        match self.types.get(t) {
            Type::Object(id) => TrustedKind::of(self.scope().type_of(id)).map_or(Hole::Other, Hole::Trusted),
            _ if matches!(self.types.class(t), Class::String | Class::Int | Class::Uint) => Hole::Text,
            _ => Hole::Other,
        }
    }

    fn body(&mut self, define: &Define, html: bool) -> Result<Vec<Option<CExpr>>, Error> {
        let source = self.source;
        let mut flow = html.then(Flow::new);
        let mut exprs: Vec<Option<CExpr>> = Vec::with_capacity(define.body.len());
        let mut marks = Vec::new();
        let mut i = 0;
        while let Some(node) = define.body.get(i) {
            let next = match &mut flow {
                Some(flow) => flow.enter(i, node).map_err(|(at, m)| source.error(at, m))?,
                None => i + 1,
            };
            if i == exprs.len() {
                exprs.push(self.node(node, &mut marks)?);
            }
            if let (Node::Expr(_), Some(x)) = (node, &mut exprs[i]) {
                let hole = match (&mut flow, self.hole(x.ty)) {
                    (Some(flow), h) => flow.hole(x.at, h),
                    (None, Hole::Text | Hole::Trusted(TrustedKind::Html)) => Ok(Escaper::Verbatim),
                    (None, _) => Err((x.at, "{{ }} needs a string, an integer or html".into())),
                };
                x.escaper = hole.map_err(|(at, m)| source.error(at, format!("{m}, not {}", self.name(x.ty))))?;
                let root = x.expression.expr.root();
                x.stream = x.escaper == Escaper::Verbatim
                    && matches!(&root.kind, ExprKind::Call { func: Callee::Declared(id), .. } if self.declared.renders[*id as usize]);
            }
            i = next;
        }
        if let Some(flow) = flow {
            flow.finish(define.name.at).map_err(|(at, m)| source.error(at, m))?;
        }
        Ok(exprs)
    }

    fn unbind(&mut self, mark: usize) {
        for (name, v) in self.vars.leave(mark) {
            if let (Some((at, what)), false, false) = (v.bound, v.used, name == "_") {
                self.warnings.push((self.source.rank, Error { at, message: format!("{what} {name} is never used").into() }));
            }
        }
    }

    fn node(&mut self, node: &Node, marks: &mut Vec<usize>) -> Result<Option<CExpr>, Error> {
        match node {
            Node::If(_) | Node::For { .. } => marks.push(self.vars.list.len()),
            Node::Elif(..) | Node::Else(_) => self.unbind(*marks.last().expect("an open block")),
            Node::End => self.unbind(marks.pop().expect("an open block")),
            _ => {}
        }
        Ok(Some(match node {
            Node::Text(_) | Node::Else(_) | Node::End => return Ok(None),
            Node::Expr(e) => self.expr(e)?,
            Node::If(cond) | Node::Elif(_, cond) => self.typed(cond, "a condition must be a bool", Class::Bool)?,
            Node::For { index, var, list } => {
                let list = self.typed(list, "a for loop's range must be a list", Class::List)?;
                let Type::List(elem) = self.types.get(list.ty) else { unreachable!("a list") };
                self.bound_depth(&list)?;
                if let Some(i) = index {
                    self.bindable(i)?;
                    if i.text == var.text {
                        return Err(self.source.error(var.at, format!("{} is bound twice", var.text)));
                    }
                    self.bind(i, "loop variable", TypeId::S64, 1);
                }
                self.bindable(var)?;
                self.bind(var, "loop variable", elem, list.depth);
                list
            }
            Node::Let { name, value } => {
                self.bindable(name)?;
                let value = self.expr(value)?;
                self.bound_depth(&value)?;
                self.bind(name, "let", value.ty, value.depth);
                value
            }
        }))
    }

    fn bindable(&self, name: &Src) -> Result<(), Error> {
        self.declared.bindable(&name.text).map_err(|m| self.source.error(name.at, m))
    }

    fn bind(&mut self, name: &Src, what: &'static str, ty: TypeId, depth: u32) {
        let bound = Some((self.source.error(name.at, "").at, what));
        self.vars.push(&name.text, Var { ty, depth, bound, used: false });
    }

    fn bound_depth(&self, e: &CExpr) -> Result<(), Error> {
        if e.depth > MAX_VALUE_DEPTH {
            return Err(self.source.error(e.at, format!("this value may nest more than {MAX_VALUE_DEPTH} deep")));
        }
        Ok(())
    }

    fn typed(&mut self, src: &Src, must: &str, class: Class) -> Result<CExpr, Error> {
        let x = self.expr(src)?;
        match self.types.class(x.ty) == class {
            true => Ok(x),
            false => Err(self.source.error(src.at, format!("{must}, not {}", self.name(x.ty)))),
        }
    }

    fn expr(&mut self, src: &Src) -> Result<CExpr, Error> {
        let scope = self.scope();
        let mut parsed = scope.parse(&src.text).map_err(|e| self.source.error(src.at + e.offset, e.message))?;
        parsed.fold_names(|n| self.vars.find(n).is_some());
        let mut s = scan(&parsed, scope, &self.types, self.first);
        let mut names = core::mem::take(&mut s.names);
        names.sort_unstable();
        names.dedup();
        let (mut vars, mut slots, mut deepest) = (Vec::new(), Vec::new(), 0);
        for n in names {
            if let Some(i) = self.vars.find(&n) {
                let (name, v) = &self.vars.list[i];
                vars.push((name.as_str(), v.ty));
                slots.push(i);
                deepest = deepest.max(v.depth);
            }
        }
        let expression = scope.check_with(&mut self.types, parsed, &vars, &mut self.fields).map_err(|e| self.source.error(src.at + e.offset, e.message))?;
        let names = vars.iter().map(|v| v.0.to_string()).collect();
        for i in slots {
            self.vars.list[i].1.used = true;
        }
        for f in s.calls {
            match f.checked_sub(self.first) {
                Some(k) => self.called[k as usize] |= self.unit != k as usize,
                None => _ = self.hosts.insert(f),
            }
        }
        let ty = expression.ty();
        let depth = s.depth + deepest.max(s.results);
        let depth = if self.types.inexact(ty) { depth } else { self.types.levels(ty).min(depth) };
        Ok(CExpr { expression: Box::new(expression), names, ty, depth, at: src.at, escaper: Escaper::Verbatim, stream: false })
    }
}

struct Scan {
    depth: u32,
    results: u32,
    names: Vec<String>,
    /// The function of each call.
    calls: Vec<u32>,
}

fn scan(expr: &Expr, scope: &Scope, types: &Types, first: u32) -> Scan {
    let mut s = Scan { depth: 0, results: 0, names: Vec::new(), calls: Vec::new() };
    let mut bound: Vec<(&str, Option<usize>)> = Vec::new();
    let mut work: Vec<(&ExprNode, u32, Option<usize>)> = vec![(expr.root(), 1, None)];
    while let Some((e, d, b)) = work.pop() {
        s.depth = u32::max(s.depth, d);
        let child = |x: &NodeRef| (&expr[*x], d + 1, b);
        match &e.kind {
            ExprKind::Lit(_) => {}
            ExprKind::Ident(n) => {
                let mut b = b;
                while let Some(i) = b.filter(|&i| bound[i].0 != n) {
                    b = bound[i].1;
                }
                if b.is_none() {
                    s.names.push(n.clone());
                }
            }
            ExprKind::Select { operand, .. } => work.push(child(operand)),
            ExprKind::Call { target, args, func } => {
                if let Callee::Declared(id) = func {
                    s.calls.push(*id);
                    if *id < first {
                        s.results = s.results.max(types.levels(scope.function(*id).result));
                    }
                }
                work.extend(target.iter().chain(args).map(child));
            }
            ExprKind::List(elems) => work.extend(elems.iter().map(|a| child(&a.node))),
            ExprKind::Map(entries) => work.extend(entries.iter().flat_map(|en| [child(&en.key), child(&en.value)])),
            ExprKind::Comprehension { var, range, init, cond, step, result, .. } => {
                work.extend([range, init].map(child));
                bound.push((var, b));
                let inner = Some(bound.len() - 1);
                work.extend([cond, step, result].map(|x| (&expr[*x], d + 1, inner)));
            }
        }
    }
    s
}

#[derive(Default)]
struct Found {
    errors: Vec<Error>,
    warnings: Vec<Error>,
}
