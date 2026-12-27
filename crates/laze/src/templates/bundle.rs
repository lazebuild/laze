use alloc::{format, string::String, string::ToString, vec, vec::Vec};
use alloc::collections::BTreeSet;

use super::compile::{CExpr, Source, Vars};
use super::declare::Declared;
use super::parse::{self, Node};
use super::Error;
use crate::cel::lower::{self, Arg, Builder, Emitter, Label, Var, MAX_FRAME};
use crate::cel::infer::{TypeId, Types};
use crate::cel::Scope;
use crate::formats::program::Opcode;

pub(super) struct Compiled<'t, 's> {
    pub sources: &'t [Source],
    pub declared: &'t Declared<'s>,
    pub defines: Vec<Define<'t>>,
    pub hosts: BTreeSet<u32>,
    pub values: Vec<bool>,
}

pub(super) struct Define<'t> {
    pub id: u32,
    pub export: Option<u32>,
    pub params: &'t [(String, TypeId)],
    pub source: usize,
    pub define: &'t parse::Define,
    pub exprs: Vec<Option<CExpr>>,
}

pub(super) fn lower(scope: &Scope, types: &Types, set: Compiled) -> Result<Vec<u8>, Error> {
    let too_large = || Error::plain("the template set compiles to more than a program holds");
    let fs = scope.functions();
    let d = set.declared;
    let mut defines: Vec<&Define> = set.defines.iter().collect();
    defines.sort_by_key(|d| fs[d.id as usize].name.as_str());
    let ids: Vec<u32> = defines.iter().map(|d| d.id).collect();

    let mut b = Builder::for_set(scope, &ids);
    let mut order: Vec<usize> = (0..set.sources.len()).collect();
    order.sort_by_key(|&i| set.sources[i].rank);
    let mut starts = vec![0; set.sources.len()];
    let mut at = 0;
    for &i in &order {
        let f = &set.sources[i];
        starts[i] = at;
        b.source(lower::Source { label: f.label.to_string(), start: at, lines: f.lines.clone() });
        at += f.len + 1;
    }
    let mut used = vec![false; d.imports.len()];
    for (v, _) in d.values.iter().zip(&set.values).filter(|x| *x.1) {
        used[v.import as usize] = true;
    }
    for &id in &set.hosts {
        used[d.members[id as usize].0 as usize] = true;
    }
    let mut number = vec![0; d.imports.len()];
    for (k, i) in d.imports.iter().enumerate().filter(|(k, _)| used[*k]) {
        number[k] = b.tables.imports.len() as u32;
        b.import(i.linked(), i.index);
    }
    let mut vars = Vars::new();
    let mut n = 0;
    for (v, &read) in d.values.iter().zip(&set.values) {
        if read {
            b.value(number[v.import as usize], v.member, v.laze);
            vars.push(&v.name, Var::Value(n));
            n += 1;
        }
    }
    let mut hosts: Vec<u32> = set.hosts.iter().copied().collect();
    hosts.sort_by_key(|&id| d.members[id as usize]);
    for id in hosts {
        let (import, member) = d.members[id as usize];
        b.host(id, number[import as usize], member);
    }
    let values = vars.list.len();
    let mut l = Lowering { b, types, e: Emitter::default(), vars, next: 0, locals: 0, source: &set.sources[0], start: 0 };
    let mut exports = Vec::new();
    for def in &defines {
        for (k, (name, _)) in def.params.iter().enumerate() {
            l.vars.push(name, Var::Local(k as u32));
        }
        (l.source, l.start) = (&set.sources[def.source], starts[def.source]);
        let func = l.func(def);
        if l.b.full() {
            return Err(too_large());
        }
        let func = func?;
        l.vars.leave(values);
        if let Some(e) = def.export {
            exports.push((e, func));
        }
    }
    exports.sort_by_key(|x| x.0);
    for (e, func) in exports {
        let e = &d.exports[e as usize];
        l.b.export(e.interface.linked(), e.interface.index, e.member, func);
    }
    l.b.finish(None).ok_or_else(too_large)
}

struct Open {
    vars: usize,
    locals: u32,
    block: Block,
}

enum Block {
    If { exit: Label, next: Option<Label> },
    For { at: u32, index: bool, head: Label, body: Label },
}

struct Lowering<'e, 's, 't> {
    b: Builder<'e, 's>,
    types: &'t Types,
    e: Emitter,
    vars: Vars<Var>,
    next: u32,
    locals: u32,
    source: &'t Source,
    start: u32,
}

impl<'t> Lowering<'_, '_, 't> {
    fn op(&mut self, op: Opcode, a: Arg, w: Arg) {
        self.e.emit(op, [a, w, Arg::None], 0);
    }

    fn func(&mut self, d: &'t Define<'t>) -> Result<u32, Error> {
        let params = d.params.len() as u32;
        (self.next, self.locals) = (params, params);
        let mut open: Vec<Open> = Vec::new();
        for (node, x) in d.define.body.iter().zip(&d.exprs) {
            if let Node::Elif(tag, _) | Node::Else(tag) = node {
                let Some(Open { vars, locals, block: Block::If { exit, next } }) = open.last_mut() else {
                    unreachable!("an arm outside an if")
                };
                self.leave(*vars, *locals);
                self.e.span(self.start + tag);
                self.op(Opcode::Jump, Arg::L(*exit), Arg::None);
                self.e.bind(next.take().expect("an arm before the else"));
            }
            if let Some(x) = x {
                self.expr(x)?;
            }
            match node {
                Node::Text(t) => {
                    self.e.span(self.start + t.at(0));
                    let k = self.b.string(&t.text);
                    self.op(Opcode::Text, Arg::Imm(k), Arg::None);
                }
                Node::Expr(_) => {
                    let x = x.as_ref().expect("a hole's expression");
                    if x.stream {
                        self.e.stream();
                    }
                    self.op(Opcode::Emit, Arg::Imm(x.escaper as u32), Arg::None);
                }
                Node::If(_) => {
                    let (exit, next) = (self.e.label(), self.e.label());
                    self.op(Opcode::Test, Arg::L(next), Arg::None);
                    let block = Block::If { exit, next: Some(next) };
                    open.push(Open { vars: self.vars.list.len(), locals: self.next, block });
                }
                Node::Elif(..) => {
                    let Some(Open { block: Block::If { next, .. }, .. }) = open.last_mut() else {
                        unreachable!("an arm outside an if")
                    };
                    let arm = *next.insert(self.e.label());
                    self.op(Opcode::Test, Arg::L(arm), Arg::None);
                }
                Node::Else(_) => {}
                Node::For { index, var, list } => {
                    let (head, body) = (self.e.label(), self.e.label());
                    let block = Block::For { at: self.start + list.at, index: index.is_some(), head, body };
                    open.push(Open { vars: self.vars.list.len(), locals: self.next, block });
                    let r = self.alloc(if index.is_some() { 4 } else { 3 });
                    self.op(Opcode::ForInit, Arg::Imm(r), Arg::None);
                    self.op(Opcode::Jump, Arg::L(head), Arg::None);
                    self.e.edge(body, 0);
                    self.e.bind(body);
                    if let Some(i) = index {
                        self.vars.push(&i.text, Var::Local(r + 3));
                    }
                    self.vars.push(&var.text, Var::Local(r + 2));
                }
                Node::Let { name, .. } => {
                    let r = self.alloc(1);
                    self.op(Opcode::Bind, Arg::Imm(r), Arg::None);
                    self.vars.push(&name.text, Var::Local(r));
                }
                Node::End => {
                    let Open { vars, locals, block } = open.pop().expect("a block to end");
                    match block {
                        Block::If { exit, next } => {
                            next.into_iter().chain([exit]).for_each(|l| self.e.bind(l));
                        }
                        Block::For { at, index, head, body } => {
                            self.e.bind(head);
                            self.e.span(at);
                            let bit = if index { 1 << 23 } else { 0 };
                            self.op(Opcode::ForNext, Arg::Imm(locals | bit), Arg::L(body));
                        }
                    }
                    self.leave(vars, locals);
                }
            }
        }
        self.e.span(self.start + d.define.end);
        let f = core::mem::take(&mut self.e).finish(Opcode::End, params, self.locals);
        self.b.push(f).map_err(|_| {
            let (name, most) = (&d.define.name, MAX_FRAME - 1);
            self.source.error(name.at, format!("define {} holds more than {most} values at once", name.text))
        })
    }

    fn expr(&mut self, x: &'t CExpr) -> Result<(), Error> {
        let at = self.start + x.at;
        self.e.span(at);
        let var = |n: &'t String| {
            let i = self.vars.find(n).expect("a variable in scope");
            (n.as_str(), self.vars.list[i].1)
        };
        let vars: Vec<(&str, Var)> = x.names.iter().map(var).collect();
        let most = self
            .b
            .inline(self.types, &x.expression, &vars, &mut self.e, self.next, at)
            .map_err(|e| self.source.error(x.at + e.offset, e.message))?;
        self.locals = self.locals.max(most);
        Ok(())
    }

    fn leave(&mut self, vars: usize, locals: u32) {
        self.vars.leave(vars);
        self.next = locals;
    }

    fn alloc(&mut self, n: u32) -> u32 {
        let r = self.next;
        self.next += n;
        self.locals = self.locals.max(self.next);
        r
    }
}
