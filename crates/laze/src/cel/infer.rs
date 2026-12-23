//! The types of expressions (`spec/rules.md` Types): laze types, `any`, and parts that inference
//! has yet to fill.

use crate::cel::functions::TypePattern;
use crate::cel::parse::WS;
use crate::cel::scope::Scope;
use crate::formats::layout::NodeKind as Kind;
use alloc::collections::BTreeMap;
use alloc::{format, string::String, vec, vec::Vec};

/// The most types that one type may contain, itself included.
pub(crate) const MAX_TYPE_SIZE: u32 = 4096;

/// The most levels of types inside one another.
pub(crate) const MAX_TYPE_LEVELS: u32 = 256;

/// The most types in a table.
const MAX_TYPES: usize = 1 << 20;

/// The most bytes of type names in an error.
pub(crate) const MAX_NAMES: usize = 1024;

const NONE: u32 = u32::MAX;

/// A type in a [`Types`] table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TypeId(u32);

const LEAVES: [Type; 14] = [
    Type::Any,
    Type::Bool,
    Type::S8,
    Type::S16,
    Type::S32,
    Type::S64,
    Type::U8,
    Type::U16,
    Type::U32,
    Type::U64,
    Type::F32,
    Type::F64,
    Type::Char,
    Type::String,
];

impl TypeId {
    pub(crate) const ANY: TypeId = TypeId(0);
    pub(crate) const BOOL: TypeId = TypeId(1);
    pub(crate) const S64: TypeId = TypeId(5);
    pub(crate) const U64: TypeId = TypeId(9);
    pub(crate) const F64: TypeId = TypeId(11);
    pub(crate) const STRING: TypeId = TypeId(13);
}

const _: () = {
    assert!(matches!(LEAVES[TypeId::ANY.0 as usize], Type::Any));
    assert!(matches!(LEAVES[TypeId::BOOL.0 as usize], Type::Bool));
    assert!(matches!(LEAVES[TypeId::S64.0 as usize], Type::S64));
    assert!(matches!(LEAVES[TypeId::U64.0 as usize], Type::U64));
    assert!(matches!(LEAVES[TypeId::F64.0 as usize], Type::F64));
    assert!(matches!(LEAVES[TypeId::STRING.0 as usize], Type::String));
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Type {
    Any,
    Bool,
    S8,
    S16,
    S32,
    S64,
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
    Char,
    String,
    /// An enum of a schema, by its scope id.
    Enum(u32),
    /// A record, tuple, variant, result, flags or trusted type of a schema, by its scope id.
    Object(u32),
    List(TypeId),
    Map(TypeId, TypeId),
    Option(TypeId),
    /// A part that inference fills.
    Var(u32),
    /// A part of the `this` of a declared rule that no type fills, written `?`.
    Unknown(u32),
}

/// The CEL type of a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Any,
    Bool,
    Int,
    Uint,
    Double,
    String,
    List,
    Map,
    Option,
    Object,
    Var,
    Unknown,
}

impl Class {
    /// The widest type of a primitive class.
    pub(crate) fn widest(self) -> Option<TypeId> {
        Some(match self {
            Class::Bool => TypeId::BOOL,
            Class::Int => TypeId::S64,
            Class::Uint => TypeId::U64,
            Class::Double => TypeId::F64,
            Class::String => TypeId::STRING,
            _ => return None,
        })
    }
}

impl Type {
    fn class(self) -> Class {
        match self {
            Type::Any => Class::Any,
            Type::Bool => Class::Bool,
            Type::S8 | Type::S16 | Type::S32 | Type::S64 => Class::Int,
            Type::U8 | Type::U16 | Type::U32 | Type::U64 => Class::Uint,
            Type::F32 | Type::F64 => Class::Double,
            Type::Char | Type::String | Type::Enum(_) => Class::String,
            Type::Object(_) => Class::Object,
            Type::List(_) => Class::List,
            Type::Map(..) => Class::Map,
            Type::Option(_) => Class::Option,
            Type::Var(_) => Class::Var,
            Type::Unknown(_) => Class::Unknown,
        }
    }

    fn parts(self) -> [Option<TypeId>; 2] {
        match self {
            Type::List(t) | Type::Option(t) => [Some(t), None],
            Type::Map(k, v) => [Some(k), Some(v)],
            _ => [None, None],
        }
    }

    /// The type of a primitive kind.
    pub(crate) fn of_kind(k: Kind) -> Option<Type> {
        Some(match k {
            Kind::Bool => Type::Bool,
            Kind::S8 => Type::S8,
            Kind::S16 => Type::S16,
            Kind::S32 => Type::S32,
            Kind::S64 => Type::S64,
            Kind::U8 => Type::U8,
            Kind::U16 => Type::U16,
            Kind::U32 => Type::U32,
            Kind::U64 => Type::U64,
            Kind::F32 => Type::F32,
            Kind::F64 => Type::F64,
            Kind::Char => Type::Char,
            Kind::String => Type::String,
            _ => return None,
        })
    }

    /// Whether the key of a map may have this type (`spec/schema.md` Data kinds).
    pub(crate) fn is_key(self) -> bool {
        self.kind_name().is_some() && self.class() != Class::Double
    }

    fn kind_name(self) -> Option<&'static str> {
        Some(match self {
            Type::Bool => "bool",
            Type::S8 => "s8",
            Type::S16 => "s16",
            Type::S32 => "s32",
            Type::S64 => "s64",
            Type::U8 => "u8",
            Type::U16 => "u16",
            Type::U32 => "u32",
            Type::U64 => "u64",
            Type::F32 => "f32",
            Type::F64 => "f64",
            Type::Char => "char",
            Type::String => "string",
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    ty: Type,
    size: u32,
    levels: u32,
    /// Whether it holds a `Var`.
    open: bool,
    /// Whether it holds `any` or `?`, so that only evaluation knows the classes of its values.
    inexact: bool,
}

/// The types of a compile, each held once.
#[derive(Clone, Debug)]
pub(crate) struct Types {
    entries: Vec<Entry>,
    ids: BTreeMap<Type, TypeId>,
    /// The type of each schema type, by its scope id, or `NONE` if it is not added yet.
    schema: Vec<u32>,
}

impl Default for Types {
    fn default() -> Types {
        let mut entries = Vec::with_capacity(64);
        entries.extend(LEAVES.map(|ty| Entry { ty, size: 1, levels: 1, open: false, inexact: ty == Type::Any }));
        let ids = LEAVES.into_iter().zip(0..).map(|(ty, i)| (ty, TypeId(i))).collect();
        Types { entries, ids, schema: Vec::new() }
    }
}

impl Types {
    pub(crate) fn get(&self, t: TypeId) -> Type {
        self.entry(t).ty
    }

    pub(crate) fn class(&self, t: TypeId) -> Class {
        self.get(t).class()
    }

    /// Whether `t` is or holds `any` or `?`, so that only evaluation knows the class of a value.
    pub(crate) fn inexact(&self, t: TypeId) -> bool {
        self.entry(t).inexact
    }

    /// The levels of types inside one another in `t`.
    pub(crate) fn levels(&self, t: TypeId) -> u32 {
        self.entry(t).levels
    }

    fn entry(&self, t: TypeId) -> &Entry {
        &self.entries[t.0 as usize]
    }

    /// Adds the type `ty`. None past a limit.
    pub(crate) fn add(&mut self, ty: Type) -> Option<TypeId> {
        if let Some(&t) = self.ids.get(&ty) {
            return Some(t);
        }
        let open = matches!(ty, Type::Var(_));
        let inexact = matches!(ty, Type::Unknown(_));
        let mut e = Entry { ty, size: 1, levels: 1, open, inexact };
        for part in ty.parts().into_iter().flatten() {
            let p = self.entry(part);
            e.size += p.size;
            e.levels = e.levels.max(p.levels + 1);
            e.open |= p.open;
            e.inexact |= p.inexact;
        }
        if e.size > MAX_TYPE_SIZE || e.levels > MAX_TYPE_LEVELS || self.entries.len() == MAX_TYPES {
            return None;
        }
        self.entries.push(e);
        let t = TypeId(self.entries.len() as u32 - 1);
        self.ids.insert(ty, t);
        Some(t)
    }

    /// The type of the schema type `t`. None if `scope` does not hold it, or past a limit.
    pub(crate) fn schema(&mut self, scope: &Scope<'_>, t: crate::Type<'_>) -> Option<TypeId> {
        scope.schemas.find(t.linked().hash)?;
        let mut work = vec![(t, false)];
        let mut done: Vec<TypeId> = Vec::new();
        while let Some((t, ready)) = work.pop() {
            let id = scope.id(t);
            if let Some(&c) = self.schema.get(id as usize).filter(|&&c| c != NONE) {
                done.push(TypeId(c));
                continue;
            }
            if work.len() as u32 > 2 * MAX_TYPE_LEVELS {
                return None;
            }
            let d = t.deref();
            let n = d.node();
            let ty = match n.kind() {
                k if Type::of_kind(k).is_some() => Type::of_kind(k).expect("a primitive"),
                Kind::Enum => Type::Enum(id),
                Kind::Map if !ready => {
                    let entry = d.at(n.elem_ty()).node().fields();
                    work.extend([(t, true), (d.at(entry.get(1).type_()), false), (d.at(entry.get(0).type_()), false)]);
                    continue;
                }
                Kind::List | Kind::Option | Kind::Box if !ready => {
                    work.extend([(t, true), (d.at(n.elem_ty()), false)]);
                    continue;
                }
                Kind::Box => {
                    let payload = *done.last().expect("a box's payload");
                    self.cache(id, payload);
                    continue;
                }
                Kind::List => Type::List(done.pop().expect("a list's element")),
                Kind::Option => Type::Option(done.pop().expect("an option's payload")),
                Kind::Map => {
                    let v = done.pop().expect("a map's value");
                    Type::Map(done.pop().expect("a map's key"), v)
                }
                _ => Type::Object(id),
            };
            let ty = self.add(ty)?;
            self.cache(id, ty);
            done.push(ty);
        }
        done.pop()
    }

    fn cache(&mut self, id: u32, t: TypeId) {
        let i = id as usize;
        if self.schema.len() <= i {
            self.schema.resize(i + 1, NONE);
        }
        self.schema[i] = t.0;
    }

    /// The type of `this` in a rule declared for the kind `k`, with `?` for the parts that `k`
    /// leaves open (`spec/rules.md` Types).
    pub(crate) fn of_rule_kind(&mut self, k: Kind) -> TypeId {
        let unknown = |types: &mut Types, n: u32| types.add(Type::Unknown(n)).expect("a small type");
        let ty = match k {
            Kind::List => Type::List(unknown(self, 0)),
            Kind::Map => Type::Map(unknown(self, 0), unknown(self, 1)),
            Kind::Option => Type::Option(unknown(self, 0)),
            k => Type::of_kind(k).unwrap_or(Type::Unknown(0)),
        };
        self.add(ty).expect("a small type")
    }

    /// The name of `t`. Past [`MAX_NAMES`] bytes the rest is `...`.
    pub(crate) fn name(&self, scope: &Scope<'_>, t: TypeId) -> String {
        enum Part {
            Type(TypeId),
            Text(&'static str),
        }
        let mut out = String::new();
        let mut work = vec![Part::Type(t)];
        while let Some(part) = work.pop() {
            let ty = match part {
                Part::Text(s) => {
                    out.push_str(s);
                    continue;
                }
                Part::Type(t) => self.get(t),
            };
            match ty {
                Type::Any => out.push_str("any"),
                Type::Var(_) | Type::Unknown(_) => out.push('?'),
                Type::Enum(id) | Type::Object(id) => out.push_str(&scope.name(id)),
                Type::List(e) => {
                    out.push_str("list<");
                    work.extend([Part::Text(">"), Part::Type(e)]);
                }
                Type::Option(e) => {
                    out.push_str("option<");
                    work.extend([Part::Text(">"), Part::Type(e)]);
                }
                Type::Map(k, v) => {
                    out.push_str("map<");
                    work.extend([Part::Text(">"), Part::Type(v), Part::Text(", "), Part::Type(k)]);
                }
                ty => out.push_str(ty.kind_name().expect("a kind's name")),
            }
            if out.len() > MAX_NAMES {
                out.truncate(out.floor_char_boundary(MAX_NAMES));
                out.push_str("...");
                break;
            }
        }
        out
    }

    /// Reads a type as a define writes it (`spec/template.md` Types). `decl` finds the type of a
    /// name that is not a kind.
    pub(crate) fn parse(
        &mut self,
        source: &str,
        decl: &mut dyn FnMut(&mut Types, &str) -> Result<TypeId, String>,
    ) -> Result<TypeId, String> {
        enum Part<'s> {
            Type(&'s str),
            Build(Type),
        }
        let invalid = || format!("invalid type {source:?}");
        let mut work = vec![Part::Type(source)];
        let mut done: Vec<TypeId> = Vec::new();
        while let Some(part) = work.pop() {
            let s = match part {
                Part::Build(ty) => {
                    let mut last = || done.pop().expect("a type's parts");
                    let ty = match ty {
                        Type::List(_) => Type::List(last()),
                        Type::Option(_) => Type::Option(last()),
                        _ => {
                            let (v, k) = (last(), last());
                            if !self.get(k).is_key() {
                                return Err(invalid());
                            }
                            Type::Map(k, v)
                        }
                    };
                    done.push(self.add(ty).ok_or_else(invalid)?);
                    continue;
                }
                Part::Type(s) => s.trim_matches(WS),
            };
            if let Some(&ty) = LEAVES.iter().find(|ty| ty.kind_name() == Some(s)) {
                done.push(self.add(ty).expect("a leaf"));
                continue;
            }
            if s.bytes().all(|c| c.is_ascii_alphanumeric() || b"._".contains(&c)) {
                let t = decl(self, s)?;
                done.push(t);
                continue;
            }
            let (name, inner) = s.strip_suffix('>').and_then(|s| s.split_once('<')).ok_or_else(invalid)?;
            if work.len() as u32 >= MAX_TYPE_LEVELS {
                return Err(invalid());
            }
            let (mut args, mut level, mut start) = (Vec::new(), 0u32, 0);
            for (i, c) in inner.char_indices() {
                match c {
                    '<' => level += 1,
                    '>' => level = level.checked_sub(1).ok_or_else(invalid)?,
                    ',' if level == 0 => {
                        args.push(Part::Type(&inner[start..i]));
                        start = i + 1;
                    }
                    _ => {}
                }
            }
            args.push(Part::Type(&inner[start..]));
            work.push(match (name.trim_matches(WS), args.len()) {
                ("list", 1) => Part::Build(Type::List(TypeId::ANY)),
                ("option", 1) => Part::Build(Type::Option(TypeId::ANY)),
                ("map", 2) => Part::Build(Type::Map(TypeId::ANY, TypeId::ANY)),
                _ => return Err(invalid()),
            });
            work.extend(args.into_iter().rev());
        }
        Ok(done.pop().expect("the type"))
    }
}

/// Why [`Infer::join`] or [`Infer::assign`] failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fail {
    /// The types do not join, or do not assign.
    Unlike,
    /// A type is past a limit.
    Large,
}

/// One step of a walk over one or two types.
enum Step {
    Pair(TypeId, TypeId),
    Build(Type),
    Rebind(u32),
}

/// Infers the types of one expression.
pub(crate) struct Infer<'t> {
    pub(crate) types: &'t mut Types,
    /// The binding of each `Var`.
    vars: Vec<Option<TypeId>>,
    undo: Vec<(u32, Option<TypeId>)>,
}

impl<'t> Infer<'t> {
    pub(crate) fn new(types: &'t mut Types) -> Infer<'t> {
        Infer { types, vars: Vec::new(), undo: Vec::new() }
    }

    /// Adds an unbound `Var`. None past a limit.
    pub(crate) fn fresh(&mut self) -> Option<TypeId> {
        let v = self.vars.len() as u32;
        self.vars.push(None);
        self.types.add(Type::Var(v))
    }

    /// The type of `p`. `params` holds the `Var`s of its `A` and `B`, which this adds as needed.
    pub(crate) fn instantiate(&mut self, p: TypePattern, params: &mut [Option<TypeId>; 2]) -> Option<TypeId> {
        let mut param = |c: &mut Infer, i: usize| match params[i] {
            Some(t) => Some(t),
            None => Some(*params[i].insert(c.fresh()?)),
        };
        let ty = match p {
            TypePattern::A => return param(self, 0),
            TypePattern::B => return param(self, 1),
            TypePattern::Bool => return Some(TypeId::BOOL),
            TypePattern::Int => return Some(TypeId::S64),
            TypePattern::Uint => return Some(TypeId::U64),
            TypePattern::Double => return Some(TypeId::F64),
            TypePattern::String => return Some(TypeId::STRING),
            TypePattern::List => Type::List(param(self, 0)?),
            TypePattern::Strings => Type::List(TypeId::STRING),
            TypePattern::Map => Type::Map(param(self, 0)?, param(self, 1)?),
            TypePattern::OptA => Type::Option(param(self, 0)?),
            TypePattern::OptB => Type::Option(param(self, 1)?),
            TypePattern::OptList => {
                let list = Type::List(param(self, 0)?);
                Type::Option(self.types.add(list)?)
            }
            TypePattern::OptMap => {
                let map = Type::Map(param(self, 0)?, param(self, 1)?);
                Type::Option(self.types.add(map)?)
            }
        };
        self.types.add(ty)
    }

    /// Follows bindings from `t` to a type that is not a bound `Var`.
    pub(crate) fn head(&self, mut t: TypeId) -> TypeId {
        while let Type::Var(v) = self.types.get(t) {
            match self.vars[v as usize] {
                Some(b) => t = b,
                None => break,
            }
        }
        t
    }

    pub(crate) fn get(&self, t: TypeId) -> Type {
        self.types.get(self.head(t))
    }

    /// The last `Var` of the chain of bound `Var`s from `t`, if `t` is a `Var`.
    fn root(&self, mut t: TypeId) -> Option<u32> {
        let mut root = None;
        while let Type::Var(v) = self.types.get(t) {
            root = Some(v);
            match self.vars[v as usize] {
                Some(b) => t = b,
                None => break,
            }
        }
        root
    }

    /// Replaces each bound `Var` in `t` with its binding. None past a limit.
    pub(crate) fn resolve(&mut self, t: TypeId) -> Option<TypeId> {
        if !self.types.entry(t).open {
            return Some(t);
        }
        let mut work = vec![Step::Pair(t, t)];
        let mut done = Vec::new();
        while let Some(step) = work.pop() {
            match step {
                Step::Pair(t, _) => {
                    let t = self.head(t);
                    let ty = self.types.get(t);
                    if !self.types.entry(t).open || matches!(ty, Type::Var(_)) {
                        done.push(t);
                        continue;
                    }
                    work.push(Step::Build(ty));
                    work.extend(ty.parts().into_iter().flatten().rev().map(|p| Step::Pair(p, p)));
                }
                Step::Build(ty) => {
                    let t = build(self.types, &mut done, ty)?;
                    done.push(t);
                }
                Step::Rebind(_) => unreachable!("a rebind in a resolve"),
            }
        }
        done.pop()
    }

    /// Whether `t` holds the unbound `Var` `v`, or any unbound `Var` if `v` is none.
    ///
    /// Bound `Var`s can make the tree of `t` far larger than the table. So the walk returns none
    /// past [`MAX_TYPE_SIZE`] steps, where `t` would be past that limit once resolved.
    fn holds(&self, t: TypeId, v: Option<u32>) -> Option<bool> {
        let mut work = vec![t];
        let mut steps = 0;
        while let Some(t) = work.pop() {
            steps += 1;
            if steps > MAX_TYPE_SIZE {
                return None;
            }
            let t = self.head(t);
            if !self.types.entry(t).open {
                continue;
            }
            match self.types.get(t) {
                Type::Var(w) if v.is_none_or(|v| v == w) => return Some(true),
                ty => work.extend(ty.parts().into_iter().flatten()),
            }
        }
        Some(false)
    }

    /// Whether `t` holds an unbound `Var`. None past a limit.
    pub(crate) fn unbound(&self, t: TypeId) -> Option<bool> {
        self.holds(t, None)
    }

    /// Binds the `Var` `v` to `t`. If `t` is a `Var` too, the newer one is bound to the older one,
    /// which keeps chains short.
    fn bind(&mut self, v: u32, t: TypeId) {
        self.undo.push((v, self.vars[v as usize].replace(t)));
    }

    /// Runs `f`, and undoes its bindings if it fails.
    pub(crate) fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, Fail>) -> Result<T, Fail> {
        let mark = self.undo.len();
        let r = f(self);
        if r.is_err() {
            while self.undo.len() > mark {
                let (v, prev) = self.undo.pop().expect("a binding");
                self.vars[v as usize] = prev;
            }
        }
        r
    }

    /// The join of `a` and `b` (`spec/rules.md` Types). Binds an unbound `Var` of either to the
    /// other, and a bound `Var` of `a` to the join. Types of different classes join to `any` if
    /// `literal` is true, and otherwise fail with [`Fail::Unlike`]. Call this inside
    /// [`Infer::attempt`] if the bindings of a failure must be undone.
    pub(crate) fn join(&mut self, a: TypeId, b: TypeId, literal: bool) -> Result<TypeId, Fail> {
        let mut work = vec![Step::Pair(a, b)];
        let mut done = Vec::new();
        while let Some(step) = work.pop() {
            let (a, b) = match step {
                Step::Pair(a, b) => (a, b),
                Step::Build(ty) => {
                    let t = build(self.types, &mut done, ty).ok_or(Fail::Large)?;
                    done.push(t);
                    continue;
                }
                Step::Rebind(v) => {
                    let t = *done.last().expect("a join");
                    if self.vars[v as usize] != Some(t) {
                        self.bind(v, t);
                    }
                    continue;
                }
            };
            let (ha, hb) = (self.head(a), self.head(b));
            if ha == hb {
                done.push(ha);
                continue;
            }
            if let Some(v) = self.root(a) {
                if self.vars[v as usize].is_some() {
                    work.extend([Step::Rebind(v), Step::Pair(ha, hb)]);
                    continue;
                }
                if self.holds(hb, Some(v)).ok_or(Fail::Large)? {
                    return Err(Fail::Unlike);
                }
                match self.types.get(hb) {
                    Type::Var(w) if w > v => self.bind(w, ha),
                    _ => self.bind(v, hb),
                }
                done.push(hb);
                continue;
            }
            let (ta, tb) = (self.types.get(ha), self.types.get(hb));
            if let Type::Var(v) = tb {
                if self.holds(ha, Some(v)).ok_or(Fail::Large)? {
                    return Err(Fail::Unlike);
                }
                self.bind(v, ha);
                done.push(ha);
                continue;
            }
            let t = match (ta, tb) {
                (Type::Any, _) | (_, Type::Any) => TypeId::ANY,
                (Type::List(x), Type::List(y)) | (Type::Option(x), Type::Option(y)) => {
                    work.extend([Step::Build(ta), Step::Pair(x, y)]);
                    continue;
                }
                (Type::Map(k1, v1), Type::Map(k2, v2)) => {
                    work.extend([Step::Build(ta), Step::Pair(v1, v2), Step::Pair(k1, k2)]);
                    continue;
                }
                _ => match ta.class().widest().filter(|_| ta.class() == tb.class()) {
                    Some(t) => t,
                    None if literal => TypeId::ANY,
                    None => return Err(Fail::Unlike),
                },
            };
            done.push(t);
        }
        Ok(done.pop().expect("the join"))
    }

    /// Checks that a value of type `got` is assignable to `want` (`spec/rules.md` Types), and binds
    /// the unbound `Var`s of either. Stops past [`MAX_TYPE_SIZE`] steps, as [`Infer::holds`] does.
    /// Call this inside [`Infer::attempt`] if the bindings of a failure must be undone.
    pub(crate) fn assign(&mut self, want: TypeId, got: TypeId) -> Result<(), Fail> {
        let mut work = vec![(want, got)];
        let mut steps = 0;
        while let Some((w, g)) = work.pop() {
            steps += 1;
            if steps > MAX_TYPE_SIZE {
                return Err(Fail::Large);
            }
            let (w, g) = (self.head(w), self.head(g));
            if w == g {
                continue;
            }
            let (tw, tg) = (self.types.get(w), self.types.get(g));
            match (tw, tg) {
                (Type::Var(v), Type::Var(new)) if new > v => self.bind(new, w),
                (Type::Var(v), _) if !self.holds(g, Some(v)).ok_or(Fail::Large)? => self.bind(v, g),
                (_, Type::Var(v)) if !self.holds(w, Some(v)).ok_or(Fail::Large)? => self.bind(v, w),
                (Type::List(a), Type::List(b)) | (Type::Option(a), Type::Option(b)) => work.push((a, b)),
                (Type::Map(k1, v1), Type::Map(k2, v2)) => work.extend([(v1, v2), (k1, k2)]),
                _ if tw.class() == tg.class() && tw.class().widest().is_some() => {}
                _ => return Err(Fail::Unlike),
            }
        }
        Ok(())
    }
}

/// The type `ty` with its parts taken from the end of `done`.
fn build(types: &mut Types, done: &mut Vec<TypeId>, ty: Type) -> Option<TypeId> {
    let ty = match ty {
        Type::List(_) => Type::List(done.pop()?),
        Type::Option(_) => Type::Option(done.pop()?),
        Type::Map(..) => {
            let v = done.pop()?;
            Type::Map(done.pop()?, v)
        }
        ty => ty,
    };
    types.add(ty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_bind_to_the_oldest() {
        let mut types = Types::default();
        let mut infer = Infer::new(&mut types);
        let vars: Vec<TypeId> = (0..100).map(|_| infer.fresh().unwrap()).collect();
        let (joined, assigned) = vars.split_at(50);
        joined.iter().copied().reduce(|a, b| infer.join(a, b, true).ok().unwrap());
        assigned.windows(2).for_each(|w| infer.assign(w[0], w[1]).ok().unwrap());
        let bound = |oldest: TypeId| [vec![None], vec![Some(oldest); 49]].concat();
        assert_eq!(infer.vars, [bound(joined[0]), bound(assigned[0])].concat());
    }
}
