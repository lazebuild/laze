//! The type check of an expression (`spec/rules.md` Types).

use crate::cel::ast::{Callee, Expr, ExprKind, Lit, Node, NodeRef};
use crate::cel::functions::StdFn;
use crate::cel::infer::{Fail, Infer, Type, TypeId, Types, MAX_NAMES, MAX_TYPE_LEVELS, MAX_TYPE_SIZE};
use crate::cel::parse::ACCU;
use crate::cel::scope::{Fields, Functions, Scope};
use crate::cel::{Error, Function};
use crate::formats::layout::NodeKind as Kind;
use alloc::collections::BTreeMap;
use alloc::{format, string::String, vec, vec::Vec};

/// The type of each node of a checked expression.
#[derive(Clone, Debug)]
pub(crate) struct Checked {
    nodes: Vec<TypeId>,
    /// The object and the field index of each select from an object, by node id.
    pub(crate) fields: BTreeMap<u32, (u32, u32)>,
}

impl Checked {
    pub(crate) fn id(&self, e: &Node) -> TypeId {
        self.nodes[e.id as usize]
    }

    /// The number of node ids.
    pub(crate) fn count(&self) -> usize {
        self.nodes.len()
    }
}

pub(crate) fn check_with<'s>(
    scope: &Scope<'s>,
    types: &mut Types,
    vars: &[(&str, TypeId)],
    functions: &Functions,
    expr: &Expr,
    fields: &mut Fields<'s>,
) -> Result<Checked, Error> {
    let mut c = Checker {
        scope,
        functions,
        expr,
        infer: Infer::new(types),
        fields,
        selected: BTreeMap::new(),
        nodes: Vec::new(),
        done: Vec::new(),
        vars: BTreeMap::new(),
        made: Vec::new(),
        maps: Vec::new(),
    };
    for &(name, t) in vars {
        c.vars.entry(name).or_default().push(t);
    }
    c.check()?;
    for &(t, e) in &c.made {
        if c.infer.unbound(t).ok_or_else(|| too_large(e))? {
            let what = match &e.kind {
                ExprKind::List(_) => "[]",
                ExprKind::Map(_) => "{}",
                _ => "optional.none()",
            };
            return Err(err(e, format!("the type of {what} is not known")));
        }
    }
    for &(k, e) in &c.maps {
        let k = c.infer.resolve(k).ok_or_else(|| too_large(e))?;
        if !c.infer.types.get(k).is_key() {
            let k = c.infer.types.name(scope, k);
            return Err(err(e, format!("a map's key is a bool, an integer, a char or a string, not {k}")));
        }
    }
    for t in &mut c.nodes {
        *t = c.infer.resolve(*t).ok_or_else(|| too_large(expr.root()))?;
    }
    Ok(Checked { nodes: c.nodes, fields: c.selected })
}

pub(crate) fn lit_type(l: &Lit) -> TypeId {
    match l {
        Lit::Bool(_) => TypeId::BOOL,
        Lit::Int(_) => TypeId::S64,
        Lit::Uint(_) => TypeId::U64,
        Lit::Double(_) => TypeId::F64,
        Lit::String(_) => TypeId::STRING,
    }
}

fn err(e: &Node, message: impl core::fmt::Display) -> Error {
    Error { offset: e.start, message: format!("type error: {message}") }
}

fn too_large(e: &Node) -> Error {
    err(e, format!("a type here is written with more than {MAX_TYPE_SIZE} types, or {MAX_TYPE_LEVELS} inside one another"))
}

enum Next {
    Child(NodeRef),
    Done(TypeId),
}

struct Checker<'a, 's, 't> {
    scope: &'a Scope<'s>,
    functions: &'a Functions,
    expr: &'a Expr,
    infer: Infer<'t>,
    fields: &'a mut Fields<'s>,
    selected: BTreeMap<u32, (u32, u32)>,
    nodes: Vec<TypeId>,
    done: Vec<TypeId>,
    /// The types of the variables of each name. The last one is in scope.
    vars: BTreeMap<&'a str, Vec<TypeId>>,
    /// The type of each `[]`, `{}` and `optional.none()`. None may hold an unbound `Var` at the end
    /// of the check.
    made: Vec<(TypeId, &'a Node)>,
    /// The key type of each map literal. Each must be a type that a key may have at the end of the
    /// check.
    maps: Vec<(TypeId, &'a Node)>,
}

impl<'a> Checker<'a, '_, '_> {
    fn check(&mut self) -> Result<(), Error> {
        let mut work = vec![(self.expr.root(), 0)];
        while let Some((e, n)) = work.last_mut() {
            let (e, i) = (*e, *n);
            *n += 1;
            let next = match &e.kind {
                ExprKind::Lit(l) => Next::Done(lit_type(l)),
                ExprKind::Ident(name) => Next::Done(self.ident(e, name)?),
                ExprKind::Select { .. } => self.select(e, i)?,
                ExprKind::Call { .. } => self.call(e, i)?,
                ExprKind::List { .. } => self.list(e, i)?,
                ExprKind::Map { .. } => self.map(e, i)?,
                ExprKind::Comprehension { .. } => self.comprehension(e, i)?,
            };
            match next {
                Next::Child(c) => work.push((&self.expr[c], 0)),
                Next::Done(t) => {
                    let id = e.id as usize;
                    if self.nodes.len() <= id {
                        self.nodes.resize(id + 1, TypeId::ANY);
                    }
                    self.nodes[id] = t;
                    self.done.push(t);
                    work.pop();
                }
            }
        }
        Ok(())
    }

    fn pop(&mut self) -> TypeId {
        self.done.pop().expect("a child's type")
    }

    fn add(&mut self, e: &Node, t: Type) -> Result<TypeId, Error> {
        self.infer.types.add(t).ok_or_else(|| too_large(e))
    }

    fn fresh(&mut self, e: &Node) -> Result<TypeId, Error> {
        self.infer.fresh().ok_or_else(|| too_large(e))
    }

    fn name(&mut self, e: &Node, t: TypeId) -> Result<String, Error> {
        let t = self.infer.resolve(t).ok_or_else(|| too_large(e))?;
        Ok(self.infer.types.name(self.scope, t))
    }

    fn list(&mut self, e: &'a Node, i: usize) -> Result<Next, Error> {
        let ExprKind::List(elems) = &e.kind else { unreachable!("a list") };
        if let Some(k) = i.checked_sub(1) {
            self.join(&self.expr[elems[k].node], (k > 0).then_some(1), elems[k].optional)?;
        }
        if let Some(el) = elems.get(i) {
            return Ok(Next::Child(el.node));
        }
        let elem = if elems.is_empty() { self.fresh(e)? } else { self.pop() };
        let t = self.add(e, Type::List(elem))?;
        if elems.is_empty() {
            self.made.push((t, e));
        }
        Ok(Next::Done(t))
    }

    fn map(&mut self, e: &'a Node, i: usize) -> Result<Next, Error> {
        let ExprKind::Map(entries) = &e.kind else { unreachable!("a map") };
        if let Some(k) = i.checked_sub(1) {
            let en = &entries[k / 2];
            match k % 2 {
                0 => self.join(&self.expr[en.key], (k > 0).then_some(2), false)?,
                _ => self.join(&self.expr[en.value], (k > 1).then_some(1), en.optional)?,
            }
        }
        if let Some(en) = entries.get(i / 2) {
            return Ok(Next::Child(if i.is_multiple_of(2) { en.key } else { en.value }));
        }
        let (k, v) = if entries.is_empty() {
            (self.fresh(e)?, self.fresh(e)?)
        } else {
            let v = self.pop();
            (self.pop(), v)
        };
        let t = self.add(e, Type::Map(k, v))?;
        if entries.is_empty() {
            self.made.push((t, e));
        }
        self.maps.push((k, e));
        Ok(Next::Done(t))
    }

    /// Joins the type of element `e` to that of the elements before it, which is `below` types down
    /// the stack.
    fn join(&mut self, e: &Node, below: Option<usize>, optional: bool) -> Result<(), Error> {
        let mut t = self.pop();
        if optional {
            t = match self.infer.get(t) {
                Type::Option(t) => t,
                _ => {
                    let t = self.name(e, t)?;
                    return Err(err(e, format!("expected an option but found {t}")));
                }
            };
        }
        let Some(below) = below else {
            self.done.push(t);
            return Ok(());
        };
        let at = self.done.len() - below;
        self.done[at] = self.infer.join(self.done[at], t, true).map_err(|_| too_large(e))?;
        Ok(())
    }

    fn comprehension(&mut self, e: &'a Node, i: usize) -> Result<Next, Error> {
        let ExprKind::Comprehension { var, range, init, cond, step, result, .. } = &e.kind else {
            unreachable!("a comprehension")
        };
        Ok(match i {
            0 => Next::Child(*range),
            1 => Next::Child(*init),
            2 => {
                let accu = self.pop();
                let range_t = self.pop();
                if let Some(f) = self.functions.shadowed(var) {
                    return Err(err(e, format!("the variable {var} shadows the function {f}")));
                }
                let range = &self.expr[*range];
                let var_t = match self.infer.get(range_t) {
                    Type::List(elem) => elem,
                    Type::Map(k, _) => k,
                    _ => {
                        let t = self.name(range, range_t)?;
                        return Err(err(range, format!("expression of type {t} cannot be the range of a comprehension")));
                    }
                };
                self.vars.entry(ACCU).or_default().push(accu);
                self.vars.entry(var).or_default().push(var_t);
                Next::Child(*cond)
            }
            3 => {
                self.expect(&self.expr[*cond], TypeId::BOOL)?;
                Next::Child(*step)
            }
            4 => {
                self.leave(var);
                let accu = self.vars[ACCU].last().copied().expect("the accumulator");
                self.expect(&self.expr[*step], accu)?;
                Next::Child(*result)
            }
            _ => {
                self.leave(ACCU);
                Next::Done(self.pop())
            }
        })
    }

    fn leave(&mut self, var: &str) {
        self.vars.get_mut(var).expect("a variable in scope").pop();
    }

    fn expect(&mut self, e: &Node, want: TypeId) -> Result<(), Error> {
        let got = self.pop();
        match self.infer.attempt(|i| i.assign(want, got)) {
            Ok(()) => return Ok(()),
            Err(Fail::Large) => return Err(too_large(e)),
            Err(Fail::Unlike) => {}
        }
        let (want, got) = (self.name(e, want)?, self.name(e, got)?);
        Err(err(e, format!("expected type {want} but found {got}")))
    }

    fn ident(&self, e: &Node, name: &str) -> Result<TypeId, Error> {
        match self.vars.get(name).and_then(|ts| ts.last()) {
            Some(t) if !name.starts_with('.') => Ok(*t),
            _ => Err(err(e, format!("undeclared reference to '{name}'"))),
        }
    }

    fn select(&mut self, e: &'a Node, i: usize) -> Result<Next, Error> {
        let ExprKind::Select { operand, field, optional, test } = &e.kind else { unreachable!("a select") };
        if i == 0 {
            return Ok(Next::Child(*operand));
        }
        let t = self.pop();
        let (t, opt) = match self.infer.get(t) {
            Type::Option(t) => (t, true),
            _ => (t, *optional),
        };
        let r = match self.infer.get(t) {
            Type::Map(k, v) if self.infer.attempt(|i| i.assign(k, TypeId::STRING)).is_ok() => v,
            Type::Object(o) => match self.field(e, o, field)? {
                Some(f) => f,
                None if *test => TypeId::BOOL,
                None => return Err(err(e, format!("{field} has no payload"))),
            },
            _ => {
                let t = self.name(e, t)?;
                return Err(err(e, format!("type {t} does not support field selection")));
            }
        };
        Ok(Next::Done(match (test, opt) {
            (true, _) => TypeId::BOOL,
            (_, true) => self.add(e, Type::Option(r))?,
            _ => r,
        }))
    }

    /// The type of field `name` of the object `id`. None for a case without a payload.
    fn field(&mut self, e: &Node, id: u32, name: &str) -> Result<Option<TypeId>, Error> {
        let d = self.scope.type_of(id).deref();
        let i = self.fields.find(self.scope, d, name).ok_or_else(|| err(e, format!("undefined field '{name}'")))?;
        self.selected.insert(e.id, (id, i));
        let n = d.node();
        let ty = match n.kind() {
            Kind::Flags => return Ok(Some(TypeId::BOOL)),
            Kind::Record | Kind::Tuple => n.fields().get(i).type_(),
            _ => match n.case(i) {
                Some(ty) => ty,
                None => return Ok(None),
            },
        };
        self.infer.types.schema(self.scope, d.at(ty)).map(Some).ok_or_else(|| too_large(e))
    }

    fn call(&mut self, e: &'a Node, i: usize) -> Result<Next, Error> {
        let ExprKind::Call { target, func, args } = &e.kind else { unreachable!("a call") };
        if let Some(c) = args.iter().chain(target).nth(i) {
            return Ok(Next::Child(*c));
        }
        let at = self.done.len() - i;
        if target.is_some() {
            self.done[at..].rotate_right(1);
        }
        let t = match func {
            Callee::Std(StdFn::And | StdFn::Or) => self.logic(e, at)?,
            Callee::Std(f) => self.overload(e, *f, target.is_some(), at)?,
            Callee::Declared(id) => self.declared(e, &self.functions.list[*id as usize], at)?,
            Callee::Undeclared(name) => return Err(err(e, format!("undeclared reference to '{name}'"))),
        };
        self.done.truncate(at);
        Ok(Next::Done(t))
    }

    fn logic(&mut self, e: &Node, at: usize) -> Result<TypeId, Error> {
        for k in at..self.done.len() {
            let t = self.done[k];
            match self.infer.attempt(|i| i.assign(TypeId::BOOL, t)) {
                Ok(()) => {}
                Err(Fail::Large) => return Err(too_large(e)),
                Err(Fail::Unlike) => return Err(err(e, format!("expected type bool but found {}", self.name(e, t)?))),
            }
        }
        Ok(TypeId::BOOL)
    }

    fn declared(&mut self, e: &Node, f: &Function, at: usize) -> Result<TypeId, Error> {
        if self.done.len() - at != f.params.len() {
            return Err(self.no_overload(e, &f.name, at));
        }
        for (k, (param, want)) in f.params.iter().enumerate() {
            let got = self.done[at + k];
            match self.infer.attempt(|i| i.assign(*want, got)) {
                Ok(()) => {}
                Err(Fail::Large) => return Err(too_large(e)),
                Err(Fail::Unlike) => {
                    let (name, got) = (&f.name, self.name(e, got)?);
                    return Err(err(e, format!("{name}'s argument {param} is of type {got}, which {name} can't take")));
                }
            }
        }
        Ok(f.result)
    }

    fn overload(&mut self, e: &'a Node, f: StdFn, method: bool, at: usize) -> Result<TypeId, Error> {
        let types = &self.done[at..];
        let admits = |o: &&crate::cel::functions::Overload| {
            o.method == method
                && o.params.len() == types.len()
                && types.iter().zip(o.params).all(|(&t, p)| p.admits(&self.infer, t))
        };
        let mut found = f.overloads().iter().filter(admits);
        let Some(o) = found.next() else { return Err(self.no_overload(e, f.name(), at)) };
        if found.next().is_some() {
            let types = self.names(e, at)?;
            return Err(err(e, format!("'{}' applied to {types} matches more than one overload", f.name())));
        }
        // A value of type `any` can only be compared, so it can't be a key.
        if matches!(f, StdFn::Index | StdFn::OptIndex) && self.infer.get(types[1]) == Type::Any {
            return Err(self.no_overload(e, f.name(), at));
        }
        let r = self.infer.attempt(|i| {
            let mut params = [None; 2];
            for (&t, p) in self.done[at..].iter().zip(o.params) {
                let p = i.instantiate(*p, &mut params).ok_or(Fail::Large)?;
                i.join(p, t, false)?;
            }
            i.instantiate(o.result, &mut params).ok_or(Fail::Large)
        });
        let r = match r {
            Ok(r) => r,
            Err(Fail::Large) => return Err(too_large(e)),
            Err(Fail::Unlike) => return Err(self.no_overload(e, f.name(), at)),
        };
        if f == StdFn::OptNone {
            self.made.push((r, e));
        }
        Ok(r)
    }

    fn no_overload(&mut self, e: &Node, name: &str, at: usize) -> Error {
        match self.names(e, at) {
            Ok(types) => err(e, format!("found no matching overload for '{name}' applied to {types}")),
            Err(e) => e,
        }
    }

    fn names(&mut self, e: &Node, at: usize) -> Result<String, Error> {
        let mut out = String::from("[");
        for k in at..self.done.len() {
            if k > at {
                out.push_str(", ");
            }
            out.push_str(&self.name(e, self.done[k])?);
            if out.len() > MAX_NAMES {
                out.truncate(out.floor_char_boundary(MAX_NAMES));
                out.push_str("...");
                break;
            }
        }
        out.push(']');
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cel::ast::ListElem;
    use crate::cel::Env;
    use crate::Type;

    const SCHEMA: &str = r#"{"$schema":"laze:schema","$package":"example:case",
"t":{"$type":"record","i":"s32","u":"u32","d":"f64","s":"string","b":"bool","c":"char",
 "e":{"$type":"enum","cases":["x","y"]},
 "l":{"$type":"list","of":"s32"},
 "ll":{"$type":"list","of":{"$type":"list","of":"s32"}},
 "lr":{"$type":"list","of":"rec"},
 "o":{"$type":"option","of":"s32"},
 "ob":{"$type":"option","of":{"$type":"box","of":"t"}},
 "v":{"$type":"variant","none":null,"n":"u32","r":"rec"},
 "res":{"$type":"result","ok":"s32"},
 "fl":{"$type":"flags","flags":["f1","f2"]},
 "tu":{"$type":"tuple","items":["s32","string"]},
 "m":{"$type":"map","key":"string","value":"s32"},
 "r":"rec",
 "bx":{"$type":"box","of":"rec"}
},
"rec":{"$type":"record","x":"s32"},
"selfish":{"$type":"list","of":"selfish"}
}"#;

    fn schema() -> (Env<'static>, impl Fn(&str) -> Type<'static>) {
        let l = crate::schemas::leak_link(SCHEMA.as_bytes());
        (Env::new(l), move |n: &str| l.get(n).unwrap())
    }

    /// Checks each expression with `this` of type `t`. The expected type is None if the expression
    /// does not compile.
    fn run(cases: &[(&str, Option<&str>)]) {
        let (mut env, get) = schema();
        let mut bad = Vec::new();
        for (src, want) in cases {
            let src = src.replace('D', "[1, 'a'][0]");
            let got = env.compile(get("t"), &src).map(|p| env.type_name(p.ty()));
            if got.as_deref().ok() != *want {
                bad.push(format!("{src}: got {got:?}, want {want:?}"));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn selection() {
        run(&[
            ("this.res", Some("t.res")),
            ("this.res.ok", Some("s32")),
            ("this.res.err", None),
            ("has(this.res.err)", None),
            ("this.tu", Some("t.tu")),
            ("this.tu.x", None),
            ("this.m", Some("map<string, s32>")),
            ("this.m.x", Some("s32")),
            ("this.m['a']", Some("s32")),
            ("this.m[1]", None),
            ("size(this.m)", Some("s64")),
            ("this.fl.f1", Some("bool")),
            ("this.fl.f3", None),
            ("this.v.none", None),
            ("this.v.n", Some("u32")),
            ("this.v.r.x", Some("s32")),
            ("this.e", Some("t.e")),
            ("this.c", Some("char")),
            ("this.o", Some("option<s32>")),
            ("this.ob", Some("option<t>")),
            ("this.ob.i", Some("option<s32>")),
            ("this.ob.?i", Some("option<s32>")),
            ("this.r.?x", Some("option<s32>")),
            ("this.bx.x", Some("s32")),
            (".this.i", None),
            ("this.r.x.y", None),
            ("has(this.r)", Some("bool")),
            ("has(this.o.x)", None),
            ("this.o.?x", None),
            ("{}.a", None),
            ("has({}.a)", None),
            ("{'a': {'b': 1}}.a.b", Some("s64")),
            ("D.x", None),
            ("optional.of({'x': 2}).x", Some("option<s64>")),
            ("{1: 2}.x", None),
            ("{1: 2}[[1, 'a'][0]]", None),
            ("x.y", None),
        ]);
    }

    #[test]
    fn calls() {
        run(&[
            ("this.r == this.bx", Some("bool")),
            ("this.i == 1u", None),
            ("this.i < 1.0", Some("bool")),
            ("this.u < 1", Some("bool")),
            ("this.s < 1", None),
            ("this.b < true", Some("bool")),
            ("this.s.size()", Some("s64")),
            ("size(this.s)", Some("s64")),
            ("this.i.size()", None),
            ("this.l.size()", Some("s64")),
            ("this.s.matches('a')", Some("bool")),
            ("matches(this.s, 'a')", Some("bool")),
            ("type(this)", None),
            ("dyn(1)", None),
            ("int", None),
            ("timestamp('x')", None),
            ("optional.of(1)", Some("option<s64>")),
            ("optional.none()", None),
            ("optional.ofNonZeroValue(1)", Some("option<s64>")),
            ("optional.unwrap([])", None),
            ("this.o.orValue(1)", Some("s64")),
            ("this.o.orValue('a')", None),
            ("this.o.or(optional.none())", Some("option<s32>")),
            ("this.o.hasValue()", Some("bool")),
            ("this.o.value() + 1", Some("s64")),
            ("this.ob.value().ob.value().i", Some("s32")),
            ("this.s.startsWith('a')", Some("bool")),
            ("this.s.contains(1)", None),
            ("contains(this.s, 'a')", None),
            ("string(true)", None),
            ("bool(true)", None),
            ("bool(1)", None),
            ("uint(1.0)", Some("u64")),
            ("int(this.u)", Some("s64")),
            ("double(this.s)", Some("f64")),
            ("D + 1", None),
            ("[] + []", None),
            ("this.l + [1.0]", None),
            ("'a' + 'b'", Some("string")),
            ("-this.u", None),
            ("!this.i", None),
            ("this.i % 2.0", None),
            ("this.d % 2.0", None),
            ("this.b && this.i", None),
            ("this.b || [][0]", Some("bool")),
            ("1 in this.m", None),
            ("1 in [1, 'a']", Some("bool")),
            ("1 in {1: 'a'}", Some("bool")),
            ("'a' in {1: 'a'}", None),
            ("true ? 1 : 'a'", None),
            ("this.lr[0] == this.r", Some("bool")),
            ("this.o[0]", None),
            ("this.l[?0]", Some("option<s32>")),
            ("{1: 1}[?1]", Some("option<s64>")),
            ("this.ob[?0]", None),
            ("optional.of([1])[0]", Some("option<s64>")),
            ("optional.of({1: 2})[?1]", Some("option<s64>")),
            ("[][0]", None),
            ("{}['a']", None),
            ("D[0]", None),
            ("[[1], 2][0]", Some("any")),
        ]);
    }

    #[test]
    fn literals() {
        run(&[
            ("[1, 'a']", Some("list<any>")),
            ("{1: 'a', 'b': 2}", None),
            ("[?[][0]]", None),
            ("[?this.o, 1]", Some("list<s64>")),
            ("[?this.i]", None),
            ("{?'a': this.o}", Some("map<string, s32>")),
            ("[[1], [1.0]]", Some("list<list<any>>")),
            ("[[1], []]", Some("list<list<s64>>")),
            ("[[], [1]]", Some("list<list<s64>>")),
            ("[optional.none(), this.o]", Some("list<option<s32>>")),
        ]);
    }

    #[test]
    fn comprehensions() {
        run(&[
            ("this.lr.map(x, x.x)", Some("list<s32>")),
            ("[].map(x, x)", None),
            ("[1, 'a'].all(x, x)", None),
            ("this.l.all(x, x)", None),
            ("this.m.all(x, true)", Some("bool")),
            ("this.m.all(k, k == 'a')", Some("bool")),
            ("this.m.all(k, k == 1)", None),
            ("this.o.all(x, true)", None),
            ("{'a': 1}.all(k, k == 'a')", Some("bool")),
            ("this.l.exists_one(x, x > 0)", Some("bool")),
            ("this.l.filter(x, x > 0)", Some("list<s32>")),
            ("this.l.map(x, x > 0, x)", Some("list<s32>")),
            ("this.l.all(this, this > 0)", Some("bool")),
            ("this.l.all(x, this > 0)", None),
        ]);
    }

    #[test]
    fn inference() {
        run(&[
            ("optional.none().value()", None),
            ("this.l.map(x, [x])", Some("list<list<s32>>")),
            ("[1, 2.0]", Some("list<any>")),
            ("{'a': 1, 'b': 'c'}", Some("map<string, any>")),
            ("[this.o, optional.none()]", Some("list<option<s32>>")),
            ("size([1, 'a'])", Some("s64")),
            ("D + D", None),
            ("-D", None),
            ("[].map(x, size(x))", None),
            ("[].map(x, bool(x))", Some("list<bool>")),
            ("[D] + [1]", Some("list<any>")),
            ("[1] + [D]", Some("list<any>")),
            ("{1: 2}.all(k, k)", None),
            ("true ? [] : [1]", Some("list<s64>")),
            ("(true ? optional.none() : this.o).value()", Some("s32")),
            ("this.v == this.v", Some("bool")),
            ("this.tu == this.tu", Some("bool")),
            ("this == this.ob.value()", Some("bool")),
            ("this.l.exists(x, x == 1u)", None),
            ("this.l[0u]", None),
            ("{this.r: 1}", None),
            ("{[1]: 1}", None),
            ("[1][?0].orValue(2)", Some("s64")),
            ("optional.of(this).?i", Some("option<s32>")),
            ("optional.of(1).x", None),
            ("this.ob.ob", Some("option<option<t>>")),
            ("this.ob.?ob.?i", None),
            ("[?optional.none()]", None),
            ("{?1: optional.none()}", None),
            ("0 in []", Some("bool")),
            ("null == null", None),
            ("[this.i, this.u]", Some("list<any>")),
            ("{'a': this.o}.?a", Some("option<option<s32>>")),
            ("{'a': 1}[1]", None),
            ("[1][0.0]", None),
            ("D[?0]", None),
            ("D + 1u", None),
            ("D.value()", None),
            ("D.orValue(1)", None),
            ("D.startsWith('a')", None),
            ("D.foo()", None),
            ("D.all(x, x)", None),
            ("D.map(x, x)", None),
            ("{}.map(k, k)", None),
            ("[optional.none(), optional.of(1)]", Some("list<option<s64>>")),
            ("[optional.of(1), optional.none()]", Some("list<option<s64>>")),
            ("[[], ['a'], [1]]", Some("list<list<any>>")),
            ("[{}, {'a': 1}]", Some("list<map<string, s64>>")),
            ("[this.r, this.v]", Some("list<any>")),
            ("this.r == this.v", None),
            ("this.o == optional.of(1u)", None),
            ("optional.none() == optional.of(1)", Some("bool")),
            ("this.l == []", Some("bool")),
            ("this.l == [1u]", None),
            ("[] == {}", None),
            ("{} == {}", None),
            ("this.l + []", Some("list<s32>")),
            ("[] + this.l", Some("list<s32>")),
            ("this.ll[0] + this.l", Some("list<s32>")),
            ("this.b && D", None),
            ("this.u in this.l", None),
            ("'a' in {'a': 1}", Some("bool")),
            ("this.l.map(x, 1, x)", None),
            ("this.l.filter(x, 1)", None),
            ("this.l.exists_one(x, x)", None),
            ("[1, 'a'].exists_one(x, x)", None),
            ("{}.a.b.c", None),
            ("{'a': 1}.a.b", None),
            ("optional.ofNonZeroValue(this.l)", Some("option<list<s32>>")),
            ("optional.of(1).or(optional.of('a'))", None),
            ("optional.of(1).or(1)", None),
            ("optional.of(1).orValue('a')", None),
            ("this.o.value().value()", None),
            ("int(true)", None),
            ("string(this.r)", None),
            ("int(this.o)", None),
            ("size(this.l, 1)", None),
            ("size()", None),
            ("this.l.size(1)", None),
            ("1.size()", None),
            ("'a'.size() + {1: 1}.size()", Some("s64")),
            ("D / D", None),
            ("D % D", None),
            ("D * 1.0", None),
            ("D < D", None),
            ("this.r < this.r", None),
            ("[1] < [2]", None),
            ("this.u % 5u", Some("u64")),
            ("-this.d", Some("f64")),
            ("this.d % 1.0", None),
        ]);
    }

    fn hints(program: crate::formats::program::Program<'_>) -> String {
        use crate::formats::program::Builtin;
        use crate::formats::program::Opcode::{self, *};
        let mut out = Vec::new();
        for f in program.funcs().iter() {
            let code: Vec<u32> = f.code().iter().collect();
            let mut pc = 0;
            while pc < code.len() {
                let op = Opcode::from_disc(code[pc] & 0xff).unwrap();
                if matches!(op, Eq | Ne | Lt | Le | Gt | Ge | Add | Sub | Mul | Div | Mod | Neg | Not | In) {
                    out.push(format!("{op} {:#04x}", code[pc] >> 8));
                }
                if let (Call, b @ (Builtin::ToInt | Builtin::ToString)) = (op, Builtin::from_disc(code[pc] >> 8 & 0xff).unwrap_or(Builtin::Size)) {
                    out.push(format!("{b} {:#04x}", code[pc] >> 16));
                }
                pc += 1 + crate::machine::words(op, code[pc] >> 8).1;
            }
        }
        out.join(", ")
    }

    #[test]
    fn exact_hints() {
        let (mut env, get) = schema();
        let mut bad = Vec::new();
        for (src, want) in [
            ("this.i + 1", "add 0x22"),
            ("-this.i < 0", "neg 0x02, lt 0x22"),
            ("!this.b", "not 0x01"),
            ("this.d * 2.0 / this.d", "mul 0x44, div 0x44"),
            ("this.s + 'a' == this.e", "add 0x55, eq 0x55"),
            ("this.u % 2u >= this.v.n", "mod 0x33, ge 0x33"),
            ("this.i < 1.0", "lt 0x42"),
            ("this.m.a + this.m['b'] + this.lr[0].x", "add 0x22, add 0x22"),
            ("this.o.orValue(1) + this.o.value() + this.o.or(optional.of(2)).value()", "add 0x22, add 0x22"),
            ("size(this.l) + int(this.u) + size(this.s)", "toInt 0x00, add 0x22, add 0x22"),
            ("this.l == [1]", "eq 0x22, eq 0x66"),
            ("1 in this.l", "eq 0x22, in 0x62"),
            ("'a' in this.m && this.l + [1] == this.ll[0]", "in 0x75, add 0x66, eq 0x22, eq 0x66"),
            ("this.l.map(x, x + 1).all(x, x > 0)", "add 0x22, gt 0x22"),
            ("this.m.exists(k, k == 'a')", "eq 0x55"),
            ("this.l.filter(x, true) == this.l.map(x, x)", "eq 0x22, eq 0x66"),
            ("this.l.exists_one(x, x != 1)", "ne 0x22, add 0x22, eq 0x22"),
            ("(true ? 1 : 2) + (true ? [] : [1])[0]", "add 0x22"),
            ("{'a': this.i}.a + [this.i][0]", "add 0x22"),
            ("0 < this.u && this.u <= 7", "lt 0x33, le 0x33"),
            ("this.u > -1", "gt 0x23"),
            ("[1, 'a'][0] == 1", "eq 0x20"),
            ("[1, 'a'].exists(x, x == 1)", "eq 0x20"),
            ("{'a': 1, 'b': 'c'}.a == 1", "eq 0x20"),
            ("int(this.i) + 1", "add 0x22"),
            ("this.ob.i.orValue(1) + 1", "add 0x22"),
            ("this.l[?0].orValue(1) + 1", "add 0x22"),
            ("this.ob.?v.?n.orValue(1u) + 1u", "add 0x33"),
        ] {
            let p = env.compile(get("t"), src).unwrap_or_else(|e| panic!("{src}: {e}"));
            let got = hints(crate::cel::program_of(&p.code));
            if got != want {
                bad.push(format!("{src}: got {got}, want {want}"));
            }
        }
        let mut env = schema().0;
        env.declare("f", &[], TypeId::S64).unwrap();
        let p = env.compile_with("f() + x", &[("x", TypeId::S64)]).unwrap();
        assert_eq!(hints(crate::cel::program_of(&p.code)), "add 0x22");
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn exact_template_hints() {
        use crate::common::sets::{main_with, package};
        let case = r#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#;
        let l = package(case, "", &[], &main_with(&[("g", "s64")], "string"));
        let src = "{% define f(n: s64) %}{{ n + 1 }}{% end %}{% define main %}{{ f(1) }}{{ g + 3 }}\
            {% let a = g %}{% let b = [1, 'a'][0] %}{{ a + 4 }}{% if b == 5 %}{% end %}\
            {% for i, x in [g] %}{{ x + i }}{% end %}{% for y in [1, 'a'] %}{% if y == 6 %}{% end %}{% end %}{% end %}";
        let program = crate::common::sets::compile(crate::templates::Mode::Text, l, &[("main.tmpl", src)]).unwrap();
        assert_eq!(hints(crate::cel::program_of(&program)), "add 0x22, add 0x22, add 0x22, eq 0x20, add 0x22, eq 0x20");
    }

    #[test]
    fn many_variables() {
        let many = format!("[[{}], [[1]]]", ["[]"; 20000].join(", "));
        run(&[
            (&many, Some("list<list<list<s64>>>")),
            ("[[], []]", None),
            ("[[[]], [[1]], [['a']]]", Some("list<list<list<any>>>")),
        ]);
    }

    #[test]
    fn schema_types() {
        let (mut env, get) = schema();
        let t = get("t");
        let mut ty = |t| env.schema_type(t).map(|t| env.type_name(t));
        let field = |n: &str| t.at(t.node().fields().get(t.names().position(|f| f == n).unwrap() as u32).type_());
        let (ll, ob) = (ty(field("ll")), ty(field("ob")));
        assert_eq!(ll.unwrap(), "list<list<s32>>");
        assert_eq!(ob.unwrap(), "option<t>");
        assert_eq!(ty(get("selfish")), None);
        assert!(env.compile(get("selfish"), "this").is_err());
    }

    #[test]
    fn long_paths() {
        let long = format!("a{}", "b".repeat(1000));
        let fields: Vec<String> = (0..2000).map(|i| format!(r#""f{i}":"u8""#)).collect();
        let mut ty = format!(r#"{{"$type":"record",{}}}"#, fields.join(","));
        for _ in 0..10 {
            ty = format!(r#"{{"$type":"record","{long}":{ty}}}"#);
        }
        let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:case","t":{ty}}}"#);
        let l = crate::schemas::leak_link(doc.as_bytes());
        let before = crate::counting::BYTES.get();
        let mut env = Env::new(l);
        assert!(crate::counting::BYTES.get() - before < 16 * doc.len() as u64);
        let t = l.get("t").unwrap();
        let inner = t.at(t.node().fields().get(0).type_());
        assert_eq!(env.scope.name(env.scope.id(inner)), format!("t.{long}"));
        let deeper = env.schema_type(inner.at(inner.node().fields().get(0).type_())).unwrap();
        let name = env.type_name(deeper);
        assert_eq!(name, format!("{}...", &format!("t.{long}.{long}")[..MAX_NAMES]));
    }

    #[test]
    fn unique_names() {
        let doc = br#"{"$schema":"laze:schema","$package":"example:case","$use":{"x":"example:x"},
            "x":{"$type":"record","y":{"$type":"record","a":"s32"}}}"#;
        let x = br#"{"$schema":"laze:schema","$package":"example:x","y":{"$type":"record","b":"bool"}}"#;
        let l = crate::schemas::leak_with(doc, &[x]);
        let mut env = Env::new(l);
        let t = l.get("x").unwrap();
        let mut type_of = |src: &str| env.compile(t, src).map(|p| env.type_name(p.ty()));
        assert_eq!(type_of("this.y.a"), Ok("s32".into()));
        assert!(type_of("this.y.b").is_err());
        assert_ne!(type_of("this.y"), Ok("x.y".into()));
    }

    #[test]
    fn deep() {
        let (mut env, _) = schema();
        let maps = format!("{}true{}", "[1].map(x, true, ".repeat(249), ")".repeat(249));
        assert!(env.compile_with(&maps, &[]).is_ok());
        let nest = |n: u32, f: &dyn Fn(NodeRef) -> ExprKind| {
            let kinds = (0..n).map(|i| f(NodeRef(i)));
            let kinds = core::iter::once(ExprKind::Lit(Lit::Bool(true))).chain(kinds);
            let nodes = kinds.zip(0..).map(|(kind, id)| Node { id, start: 0, end: 0, kind }).collect();
            let e = Expr { nodes, root: NodeRef(n) };
            let mut types = Types::default();
            check_with(&env.scope, &mut types, &[], &Functions::default(), &e, &mut Fields::default()).map(|_| ()).map_err(|e| e.message)
        };
        let not = |e| ExprKind::Call { target: None, func: Callee::Std(StdFn::Not), args: vec![e] };
        let list = |node| ExprKind::List(vec![ListElem { node, optional: false }]);
        assert_eq!(nest(100_000, &not), Ok(()));
        assert_eq!(nest(MAX_TYPE_LEVELS - 1, &list), Ok(()));
        let large = Err("type error: a type here is written with more than 4096 types, or 256 inside one another".to_string());
        assert_eq!(nest(MAX_TYPE_LEVELS, &list), large);
    }

    #[test]
    fn doubling() {
        let (mut env, _) = schema();
        let nest = |n: usize| format!("[1]{}", ".map(x, {x: x})".repeat(n));
        assert!(env.compile_with(&nest(1), &[]).is_ok());
        let e = env.compile_with(&nest(2), &[]).unwrap_err();
        assert!(e.message.ends_with("a map's key is a bool, an integer, a char or a string, not map<s64, s64>"), "{e}");
        for src in [nest(60), format!("{} == {}", nest(60), nest(60))] {
            let e = env.compile_with(&src, &[]).unwrap_err();
            assert!(e.message.ends_with("a type here is written with more than 4096 types, or 256 inside one another"), "{e}");
        }
        let deep = format!("{}1{}", "[".repeat(100), "]".repeat(100));
        let src = format!("[{deep}].map(y, size({}))", ["y"; 1000].join(", "));
        let e = env.compile_with(&src, &[]).unwrap_err();
        assert!(e.message.len() < MAX_NAMES + 200 && e.message.ends_with("...]"), "{:.100}", e.message);
    }
}
