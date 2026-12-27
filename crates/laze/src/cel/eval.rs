//! Evaluates one expression, for the tests of the compiler and the machine. Rules run through
//! [`crate::values`], and templates through [`crate::templates`].

use super::infer::{Class, Type as Ty, TypeId, Types};
use super::{Error, Expression, Function};
use super::scope::{is_name, Fields, Scope};
use super::lower;
use crate::machine::{self, Bound, Bundles, Machine, Run, Shape, Slot};
use crate::link::Limit;
use crate::view::Arena;
use crate::value::{HostError, ListRef, Out, Value, ValueRef};
use crate::{heap, Limits, Package, Spent, Type, GLOBAL};
use alloc::collections::BTreeMap;
use alloc::{format, string::String, string::ToString, vec, vec::Vec};
use core::ops::Range;

/// A compiled expression, which only the [`Env`] that compiled it evaluates.
#[derive(Clone, Debug)]
pub struct Program {
    ty: TypeId,
    /// The name of each variable, with its type as an index into `shapes` and by name.
    vars: Vec<(String, u32, String)>,
    this: Option<u32>,
    pub(crate) code: Vec<u8>,
    bound: Bound,
    /// The function of each host call, with its result type as an index into `shapes` and by name.
    hosts: Vec<(u32, u32, String)>,
    shapes: Vec<Shape>,
    env: u64,
}

impl Program {
    /// The type of its value.
    pub fn ty(&self) -> TypeId {
        self.ty
    }
}

/// A function that [`Env::declare`] declared. It equals no function of another [`Env`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FnId {
    env: u64,
    index: u32,
}

/// Runs the calls of declared functions for [`Env::eval_with`]. It takes the function and its
/// arguments, and writes the result to the [`Out`].
pub type Host<'a> = dyn FnMut(FnId, ListRef<'_>, &mut Out<'_>) -> Result<(), HostError> + 'a;

/// Why an evaluation ended without a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EvalError {
    Limit {
        limit: Limit,
        spent: Spent,
    },
    /// A host function failed, or its result is not of the declared type.
    Host {
        name: String,
        /// The byte offset of the call in the expression.
        offset: u32,
        /// The message of the function, or what is wrong with its result.
        message: String,
        spent: Spent,
    },
    /// The value of a variable is not of its type.
    Variable {
        name: String,
        /// What is wrong with the value.
        message: String,
        /// What the evaluation spent on the values before it.
        spent: Spent,
    },
    /// The work arena has no room for the evaluation.
    Arena,
}

impl core::fmt::Display for EvalError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            EvalError::Limit { limit, .. } => limit.fmt(f),
            EvalError::Host { name, offset, message, .. } => write!(f, "host_error: {name} at {offset}: {message}"),
            EvalError::Variable { name, message, .. } => write!(f, "{name} {message}"),
            EvalError::Arena => crate::view::ValidateError::Arena.fmt(f),
        }
    }
}

impl core::error::Error for EvalError {}

struct Dispatch<'h, 'a> {
    env: u64,
    program: &'h Program,
    host: &'h mut Host<'a>,
}

impl machine::Calls for Dispatch<'_, '_> {
    fn host(&mut self, m: &mut Machine<'_>, run: &Run, func: u32, offset: u32, args: Range<usize>) -> Result<Slot, machine::Stop> {
        let (index, result, ref name) = self.program.hosts[func as usize];
        let id = FnId { env: self.env, index };
        m.call_host(run, func, offset, args, (&self.program.shapes, result, name), |args, out| (self.host)(id, args, out))
    }
}

/// The types that the host values of an [`Env`] are checked against, each once.
#[derive(Default)]
struct Shapes {
    list: Vec<Shape>,
    pool: BTreeMap<Shape, u32>,
}

impl Shapes {
    /// The index of `t`, which is added after its parts.
    fn of(&mut self, env: &Env<'_>, t: TypeId) -> u32 {
        let mut work = vec![(t, false)];
        let mut done: Vec<u32> = Vec::new();
        while let Some((t, ready)) = work.pop() {
            let ty = env.types.get(t);
            if !ready {
                work.push((t, true));
                match ty {
                    Ty::List(e) | Ty::Option(e) => work.push((e, false)),
                    Ty::Map(k, v) => work.extend([(v, false), (k, false)]),
                    _ => {}
                }
                continue;
            }
            let mut part = || done.pop().expect("a part's entry");
            let shape = match ty {
                Ty::List(_) => Shape::List(part()),
                Ty::Option(_) => Shape::Optional(part()),
                Ty::Map(..) => {
                    let v = part();
                    Shape::Map(part(), v)
                }
                Ty::Object(id) => Shape::Object(machine::host::global(&env.bundles, env.scope.type_of(id))),
                Ty::Any | Ty::Var(_) | Ty::Unknown(_) => unreachable!("a declared type is a laze type"),
                _ => match env.types.class(t) {
                    Class::Bool => Shape::Bool,
                    Class::Int => Shape::Int,
                    Class::Uint => Shape::Uint,
                    Class::Double => Shape::Double,
                    _ => Shape::String,
                },
            };
            let next = self.list.len() as u32;
            let i = *self.pool.entry(shape).or_insert(next);
            if i == next {
                self.list.push(shape);
            }
            done.push(i);
        }
        done.pop().expect("the type's entry")
    }
}

/// The types and the declared functions that expressions compile and evaluate with.
pub struct Env<'s> {
    pub(crate) scope: Scope<'s>,
    pub(crate) bundles: Bundles<'s>,
    pub(crate) types: Types,
    fields: Fields<'s>,
    serial: u64,
}

static ENVS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

impl<'s> Env<'s> {
    /// An environment of the types of `package`. docs/cel.md, "Names", says how an expression names
    /// a type.
    pub fn new(package: Package<'s>) -> Env<'s> {
        let scope = Scope::of(package);
        let bundles = Bundles::number(scope.schemas.clone()).expect("memory for the types");
        let serial = ENVS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        Env { scope, bundles, types: Types::default(), fields: Fields::default(), serial }
    }

    /// Declares the function `name`, whose calls the host of [`Env::eval_with`] runs.
    ///
    /// `name` is an identifier, or identifiers joined by dots such as `i18n.t`. It fails if the
    /// name is declared already, or is taken by CEL or one of its extensions: a function, a macro,
    /// or a namespace such as `math.`.
    pub fn declare(&mut self, name: &str, params: &[(&str, TypeId)], result: TypeId) -> Result<FnId, Error> {
        let params = params.iter().map(|&(n, t)| (n.to_string(), t)).collect();
        self.scope.declare(name, params, result, false).map(|index| FnId { env: self.serial, index })
    }

    /// The name and signature of the function `id`.
    ///
    /// # Panics
    ///
    /// If another `Env` declared it.
    pub fn function(&self, id: FnId) -> &Function {
        assert_eq!(id.env, self.serial, "a function this Env declared");
        self.scope.function(id.index)
    }

    /// The type of the values of `t`. None if the `Env` does not hold the schema of `t`, or if `t`
    /// nests too deep, such as a list that contains itself.
    pub fn schema_type(&mut self, t: Type<'_>) -> Option<TypeId> {
        self.types.schema(&self.scope, t)
    }

    /// The type that `source` names, such as `list<item>` (`spec/rules.md` Types).
    pub fn ty(&mut self, source: &str) -> Result<TypeId, String> {
        let scope = &self.scope;
        self.types.parse(source, &mut |types, name| {
            let id = (0..scope.schemas.count()).find(|&id| scope.name(id) == name).ok_or_else(|| format!("no type {name}"))?;
            types.schema(scope, scope.type_of(id)).ok_or_else(|| format!("{name} nests too deeply"))
        })
    }

    /// The name of the schema type `t` in an error.
    pub fn object_name(&self, t: Type<'_>) -> String {
        self.scope.name(self.scope.id(t))
    }

    /// The name of `t`. Past 1024 bytes the rest is `...`.
    pub fn type_name(&self, t: TypeId) -> String {
        self.types.name(&self.scope, t)
    }

    /// Declares the string extension functions (docs/cel.md, "Strings").
    pub fn declare_strings(&mut self) {
        self.scope.strings = true;
    }

    /// Compiles `source` with the variables `vars` in scope. Fails if the name of a variable is not
    /// an identifier or is the first part of the name of a declared function, or if its type is or
    /// holds `any`. Also fails if the program of a schema does not load, because an evaluation
    /// reads it.
    pub fn compile_with(&mut self, source: &str, vars: &[(&str, TypeId)]) -> Result<Program, Error> {
        if let Some((v, _)) = vars.iter().find(|(v, _)| !is_name(v)) {
            return Err(Error::whole(format!("the variable {v:?} is not an identifier")));
        }
        if let Some((v, _)) = vars.iter().find(|&&(_, t)| self.types.inexact(t)) {
            return Err(Error::whole(format!("the variable {v} is of type any, which a variable can't be")));
        }
        let expr = self.scope.parse(source)?;
        let e = self.scope.check_with(&mut self.types, expr, vars, &mut self.fields)?;
        self.lowered(&e, vars, None)
    }

    fn lowered(&self, e: &Expression, vars: &[(&str, TypeId)], this: Option<u32>) -> Result<Program, Error> {
        self.bundles.schemas.check().map_err(|e| Error::whole(e.to_string()))?;
        let mut b = lower::Builder::new(&self.scope, None);
        let params: Vec<(&str, lower::Var)> = vars.iter().zip(0..).map(|((v, _), i)| (*v, lower::Var::Local(i))).collect();
        let lowered = b.lower(&self.types, e, &params);
        if !b.full() {
            lowered?;
        }
        let mut shapes = Shapes::default();
        let ids: Vec<u32> = b.tables.hosts.iter().map(|h| h.id).collect();
        let hosts = ids
            .iter()
            .map(|&id| {
                let t = self.scope.function(id).result;
                (id, shapes.of(self, t), self.types.name(&self.scope, t))
            })
            .collect();
        let vars = match this {
            Some(_) => Vec::new(),
            None => vars.iter().map(|&(v, t)| (v.to_string(), shapes.of(self, t), self.types.name(&self.scope, t))).collect(),
        };
        let (code, bound) = self.bind(b).ok_or_else(|| Error::whole("the expression compiles to more than a program holds"))?;
        Ok(Program { ty: e.ty(), vars, this, code, bound, hosts, shapes: shapes.list, env: self.serial })
    }

    pub(crate) fn bind(&self, b: lower::Builder<'_, '_>) -> Option<(Vec<u8>, Bound)> {
        let hosts = heap::collect(b.tables.hosts.iter().map(|h| self.scope.function(h.id).params.len() as u32), GLOBAL).ok()?;
        let code = b.finish(None)?;
        let bound = Bound::new(&self.bundles, program_of(&code), None, hosts).ok()?;
        Some((code, bound))
    }

    /// Evaluates a program of [`Env::compile_with`] within `limits`, and returns its result with
    /// what it spent. The result borrows from `work` and `mem`.
    ///
    /// `values` holds the value of each variable, in the order of `vars`. A value in memory is at
    /// an offset of `mem`, and must have validated. The values are copied into `work`, and cost
    /// steps and bytes. `host` runs the calls of declared functions (docs/cel.md, "Host variables
    /// and functions").
    ///
    /// Fails with [`EvalError::Variable`] if a value is not of the type of its variable, holds a
    /// map with a key twice, nests more than [`machine::MAX_COMPARE_DEPTH`] lists and maps, or is
    /// of a schema that this `Env` does not link.
    ///
    /// # Panics
    ///
    /// If [`Env::compile_with`] of this `Env` did not compile `program`, or if `values` does not
    /// hold one value for each variable.
    pub fn eval_with<'v>(
        &'v self,
        work: &'v mut Arena,
        program: &'v Program,
        mem: &'v [u8],
        values: &[Value<'_>],
        limits: Limits,
        host: &mut Host<'_>,
    ) -> Result<(ValueRef<'v>, Spent), EvalError> {
        assert!(program.env == self.serial && program.this.is_none(), "a program this Env compiled with compile_with");
        assert_eq!(values.len(), program.vars.len(), "a value for each variable");
        let run = self.run_of(program, mem);
        let mut m = Machine::new(work);
        let r = (|| {
            m.ready(&Machine::plan(&run.bound.sizes, values.len(), [0; machine::REGIONS], [0; machine::REGIONS]), limits).map_err(|s| self.stop(program, s, m.spent()))?;
            for ((name, t, ty), v) in program.vars.iter().zip(values) {
                let s = m.import(&run, 0, v, &program.shapes, *t).map_err(|s| self.stop(program, s, m.spent()))?;
                let s = s.map_err(|r| EvalError::Variable { name: name.clone(), message: r.message(ty, "linked"), spent: m.spent() })?;
                m.push_arg(s).map_err(|s| self.stop(program, s, m.spent()))?;
            }
            let calls = &mut Dispatch { env: self.serial, program, host };
            m.run(&run, 0, calls).map_err(|s| self.stop(program, s, m.spent()))
        })();
        let spent = m.spent();
        drop(m);
        r.map(|s| (machine::view(run, work, s), spent))
    }

    fn run_of<'v>(&'v self, program: &'v Program, mem: &'v [u8]) -> Run<'v> {
        Run { bundles: &self.bundles, program: program_of(&program.code), bound: &program.bound, mem, args: &[], values: &[], bounds: &[] }
    }

    fn stop(&self, program: &Program, s: machine::Stop, spent: Spent) -> EvalError {
        match s {
            machine::Stop::Limit(limit) => EvalError::Limit { limit, spent },
            machine::Stop::Arena => EvalError::Arena,
            machine::Stop::Host { func, offset, message } => {
                let name = self.scope.function(program.hosts[func as usize].0).name.clone();
                EvalError::Host { name, offset, message: message.to_string(), spent }
            }
            _ => unreachable!("an expression renders nothing"),
        }
    }

    /// Compiles `source` with `this` of the type `this`, and without host functions. Fails if
    /// [`Env::schema_type`] has no type for `this`, or if the program of a schema does not load.
    pub fn compile(&mut self, this: Type<'_>, source: &str) -> Result<Program, Error> {
        let ty = self.schema_type(this).ok_or_else(|| {
            Error::whole("this is of a type of a schema the Env does not hold, or that nests too deeply")
        })?;
        let vars = [("this", ty)];
        let e = self.scope.check(&mut self.types, source, &vars, &mut self.fields)?;
        self.lowered(&e, &vars, Some(machine::host::global(&self.bundles, this)))
    }

    /// Evaluates a program of [`Env::compile`] as [`Env::eval_with`] does. `this` is the value at
    /// `off` in `mem`, which must have validated. It costs a step for each box and option that it
    /// is in.
    ///
    /// # Panics
    ///
    /// If [`Env::compile`] of this `Env` did not compile `program`.
    pub fn eval_at<'v>(
        &'v self,
        work: &'v mut Arena,
        program: &'v Program,
        mem: &'v [u8],
        off: u32,
        limits: Limits,
    ) -> Result<(ValueRef<'v>, Spent), EvalError> {
        assert!(program.env == self.serial, "a program this Env compiled");
        let this = program.this.expect("a program this Env compiled with compile");
        let run = self.run_of(program, mem);
        let mut m = Machine::new(work);
        let r = m
            .ready(&Machine::plan(&run.bound.sizes, 1, [0; machine::REGIONS], [0; machine::REGIONS]), limits)
            .and_then(|()| m.push_value(&run, this, off))
            .and_then(|()| m.run(&run, 0, &mut machine::NoCalls));
        let spent = m.spent();
        drop(m);
        r.map(|s| (machine::view(run, work, s), spent)).map_err(|s| self.stop(program, s, spent))
    }
}

pub(crate) fn program_of(code: &[u8]) -> crate::formats::program::Program<'_> {
    crate::formats::program::Program(crate::view::View { mem: code, off: crate::RESERVED })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_holds_the_functions_it_calls() {
        let l = crate::schemas::leak_link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
        let mut env = Env::new(l);
        let f = env.declare("f", &[("x", TypeId::S64)], TypeId::S64).unwrap();
        let size = |env: &mut Env, source: &str| env.compile_with(source, &[]).unwrap().code.len();
        let (none, one) = (size(&mut env, "1 + 1"), size(&mut env, "f(1) + 1"));
        for i in 0..1000 {
            env.declare(&format!("g{i}"), &[("x", TypeId::S64)], TypeId::S64).unwrap();
        }
        assert_eq!((size(&mut env, "1 + 1"), size(&mut env, "f(1) + 1")), (none, one));
        assert_eq!(env.compile_with("g999(1)", &[]).unwrap().hosts[0].0, f.index + 1000);
    }
}
