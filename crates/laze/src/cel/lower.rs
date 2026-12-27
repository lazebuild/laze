use crate::cel::ast::{self, Callee, ExprKind, Lit, Macro, MapEntry, NodeRef};
use crate::cel::infer::{Class, Type, Types};
use crate::cel::functions::StdFn;
use crate::cel::re::{Pattern, Regex};
use crate::cel::{Error, Expression, Scope};
use crate::formats::layout::NodeKind as Kind;
use crate::machine::{self, kind, space, Sizes, Slot};
use crate::formats::program::{self, Builtin, Load, Opcode};
use crate::view::{Elem, Str};
use crate::Linked;
use alloc::collections::BTreeMap;
use alloc::{format, string::String, string::ToString, vec, vec::Vec};
use core::cmp::Ordering;

/// Where the code of an expression finds a variable.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Var {
    Local(u32),
    /// A param of a rule, by its local. `matches` may take it as its pattern.
    Arg(u32),
    Value(u32),
}

pub(crate) struct Func {
    pub(crate) code: Vec<u32>,
    pub(crate) params: u32,
    pub(crate) locals: u32,
    pub(crate) stack: u32,
    pub(crate) spans: Vec<u32>,
}

pub(crate) struct Export {
    pub(crate) link: u32,
    pub(crate) interface: u32,
    pub(crate) member: u32,
    pub(crate) func: u32,
}

pub(crate) struct ValueRef {
    pub(crate) import: u32,
    pub(crate) member: u32,
    pub(crate) ty: u32,
}

pub(crate) struct HostFn {
    #[cfg(test)]
    pub(crate) id: u32,
    pub(crate) import: u32,
    pub(crate) member: u32,
}

pub(crate) struct Source {
    pub(crate) label: String,
    pub(crate) start: u32,
    pub(crate) lines: Vec<u32>,
}

#[derive(Default)]
pub(crate) struct Tables {
    pub(crate) imports: Vec<(u32, u32)>,
    pub(crate) values: Vec<ValueRef>,
    pub(crate) hosts: Vec<HostFn>,
    pub(crate) exports: Vec<Export>,
    pub(crate) sources: Vec<Source>,
}

pub(crate) struct Select {
    pub(crate) field: u32,
    pub(crate) name: u32,
    pub(crate) offset: u32,
    pub(crate) load: u32,
}

#[derive(Default)]
pub(crate) struct Node {
    pub(crate) names: u32,
    pub(crate) check: Option<u32>,
}

pub(crate) struct Rule<'s> {
    pub(crate) id: Str<'s>,
    pub(crate) message: Str<'s>,
    pub(crate) func: u32,
    pub(crate) args: Vec<u32>,
}

pub(crate) struct Builder<'e, 's> {
    scope: &'e Scope<'s>,
    own: Option<&'e Linked<'e>>,
    pub(crate) funcs: Vec<Func>,
    pub(crate) consts: Vec<Slot>,
    pub(crate) text: Vec<u8>,
    pub(crate) selects: Vec<Select>,
    pub(crate) regexes: Vec<Pattern>,
    pub(crate) links: Vec<String>,
    pub(crate) types: Vec<(u32, u32)>,
    pub(crate) nodes: Vec<Node>,
    pub(crate) checks: Vec<(u32, u32)>,
    pub(crate) rules: Vec<Rule<'s>>,
    pub(crate) sizes: Sizes,
    bytes: u64,
    pub(crate) max: u64,
    pub(crate) tables: Tables,
    calls: BTreeMap<u32, (Opcode, u32)>,
    host_params: Vec<u32>,
    define_params: Vec<u32>,
    strings: BTreeMap<String, u32>,
    scalars: BTreeMap<(u8, u64), u32>,
    patterns: BTreeMap<String, u32>,
    link_refs: BTreeMap<String, u32>,
    type_refs: BTreeMap<(u32, u32), u32>,
    check_refs: BTreeMap<(u32, u32), u32>,
    rule_refs: BTreeMap<(u32, u32, Vec<u32>), u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Label(u32);

#[derive(Clone, Copy, Debug)]
pub(crate) enum Arg {
    None,
    Imm(u32),
    L(Label),
}

use Arg::{Imm, L};

enum Task<'x> {
    Value(&'x ast::Node),
    Chain(&'x ast::Node, Label),
    Op(Opcode, Arg, Arg, Arg),
    Bind(Label),
    Scope(&'x str, u32),
    Unscope(&'x str),
    Free(u32),
}

const FLAG: u32 = 1 << 23;

pub(crate) const MAX_PROGRAM: u64 = 1 << 23;

pub(crate) const MAX_FRAME: u32 = 1 << 16;

impl<'e, 's> Builder<'e, 's> {
    pub(crate) fn new(scope: &'e Scope<'s>, own: Option<&'e Linked<'e>>) -> Builder<'e, 's> {
        Builder {
            scope,
            own,
            funcs: Vec::new(),
            consts: Vec::new(),
            text: Vec::new(),
            selects: Vec::new(),
            regexes: Vec::new(),
            links: Vec::new(),
            types: Vec::new(),
            nodes: Vec::new(),
            checks: Vec::new(),
            rules: Vec::new(),
            sizes: Sizes::default(),
            bytes: 0,
            max: MAX_PROGRAM,
            tables: Tables::default(),
            calls: BTreeMap::new(),
            host_params: Vec::new(),
            define_params: Vec::new(),
            strings: BTreeMap::new(),
            scalars: BTreeMap::new(),
            patterns: BTreeMap::new(),
            link_refs: BTreeMap::new(),
            type_refs: BTreeMap::new(),
            check_refs: BTreeMap::new(),
            rule_refs: BTreeMap::new(),
        }
    }

    pub(crate) fn for_set(scope: &'e Scope<'s>, defines: &[u32]) -> Builder<'e, 's> {
        let mut b = Builder::new(scope, None);
        for (k, &id) in defines.iter().enumerate() {
            b.calls.insert(id, (Opcode::CallDefine, k as u32));
            b.define_params.push(scope.functions()[id as usize].params.len() as u32);
        }
        b
    }

    pub(crate) fn grow(&mut self, n: usize) {
        self.bytes += n as u64;
    }

    pub(crate) fn full(&self) -> bool {
        self.bytes > self.max
    }

    pub(crate) fn host(&mut self, id: u32, import: u32, member: u32) -> u32 {
        let f = &self.scope.functions()[id as usize];
        self.grow(program::Host::SIZE as usize);
        let k = self.tables.hosts.len() as u32;
        self.tables.hosts.push(HostFn {
            #[cfg(test)]
            id,
            import,
            member,
        });
        self.host_params.push(f.params.len() as u32);
        self.calls.insert(id, (Opcode::CallHost, k));
        k
    }

    pub(crate) fn import(&mut self, linked: &Linked<'_>, index: u32) {
        let link = self.link(linked);
        self.grow(program::Import::SIZE as usize);
        self.tables.imports.push((link, index));
    }

    pub(crate) fn value(&mut self, import: u32, member: u32, t: crate::Type<'_>) {
        let ty = self.type_ref(t);
        self.grow(program::Value::SIZE as usize);
        self.tables.values.push(ValueRef { import, member, ty });
    }

    pub(crate) fn export(&mut self, linked: &Linked<'_>, index: u32, member: u32, func: u32) {
        let link = self.link(linked);
        self.grow(program::Export::SIZE as usize);
        self.tables.exports.push(Export { link, interface: index, member, func });
    }

    pub(crate) fn source(&mut self, s: Source) {
        self.grow(program::SourceFile::SIZE as usize + s.label.len() + 4 * s.lines.len());
        self.tables.sources.push(s);
    }

    pub(crate) fn names<'n>(&mut self, names: impl Iterator<Item = &'n str>) -> u32 {
        let first = self.consts.len() as u32;
        for n in names {
            self.push_string(n);
        }
        first
    }

    fn push_const(&mut self, c: Slot) -> u32 {
        self.grow(program::Constant::SIZE as usize);
        self.consts.push(c);
        self.consts.len() as u32 - 1
    }

    fn push_string(&mut self, s: &str) -> u32 {
        self.grow(s.len());
        let off = self.text.len() as u32;
        self.text.extend_from_slice(s.as_bytes());
        self.push_const(Slot::str(space::PROGRAM, off, s.len() as u32))
    }

    pub(crate) fn string(&mut self, s: &str) -> u32 {
        self.constant(&Lit::String(s.into()))
    }

    pub(crate) fn constant(&mut self, lit: &Lit) -> u32 {
        let (k, b, s) = lit.key();
        if k == kind::STR {
            if let Some(&i) = self.strings.get(s) {
                return i;
            }
            let i = self.push_string(s);
            self.strings.insert(s.into(), i);
            return i;
        }
        if let Some(&i) = self.scalars.get(&(k, b)) {
            return i;
        }
        let i = self.push_const(Slot { kind: k, b, ..Slot::EMPTY });
        self.scalars.insert((k, b), i);
        i
    }

    fn load(&mut self, t: crate::Type<'_>) -> u32 {
        let t = t.deref();
        let n = t.node();
        let load = machine::load_of(n);
        let named = match load {
            Load::General | Load::Object => t,
            Load::List | Load::Map => t.at(n.elem_ty()),
            _ => return load as u32,
        };
        load as u32 | self.type_ref(named) << 8
    }

    fn link(&mut self, linked: &Linked<'_>) -> u32 {
        if self.own.is_some_and(|o| o.hash == linked.hash) {
            return 0;
        }
        if let Some(&i) = self.link_refs.get(linked.hash) {
            return i;
        }
        self.grow(Str::SIZE as usize + linked.hash.len());
        self.links.push(linked.hash.into());
        let i = self.links.len() as u32;
        self.link_refs.insert(linked.hash.into(), i);
        i
    }

    fn type_ref(&mut self, t: crate::Type<'_>) -> u32 {
        let d = t.deref();
        let link = self.link(d.linked());
        if let Some(&i) = self.type_refs.get(&(link, d.index)) {
            return i;
        }
        self.grow(program::TypeRef::SIZE as usize);
        self.types.push((link, d.index));
        let i = self.types.len() as u32 - 1;
        self.type_refs.insert((link, d.index), i);
        i
    }

    /// The index in `checks` of the check of the node of `t`, which may be an alias or a
    /// refinement.
    pub(crate) fn check_ref(&mut self, t: crate::Type<'_>) -> u32 {
        let key = (self.link(t.linked()), t.index);
        if let Some(&i) = self.check_refs.get(&key) {
            return i;
        }
        self.grow(program::TypeRef::SIZE as usize);
        self.checks.push(key);
        let i = self.checks.len() as u32 - 1;
        self.check_refs.insert(key, i);
        i
    }

    /// The index in `rules` of `rule`. `report` is the number of its id and message.
    pub(crate) fn rule(&mut self, report: u32, rule: Rule<'s>) -> u32 {
        let next = self.rules.len() as u32;
        let i = *self.rule_refs.entry((report, rule.func, rule.args.clone())).or_insert(next);
        if i == next {
            self.grow(program::CheckRule::SIZE as usize + (rule.id.len() + rule.message.len()) as usize + 4 * rule.args.len());
            self.rules.push(rule);
        }
        i
    }

    /// Adds the func of `p`, whose params are `vars`. Returns its index, and whether each param is
    /// used as a pattern.
    pub(crate) fn lower(&mut self, types: &Types, p: &Expression, vars: &[(&str, Var)]) -> Result<(u32, Vec<bool>), Error> {
        let params = vars.len() as u32;
        let mut e = Emitter::default();
        let mut l = Lower::new(self, types, p, vars, &mut e, params, 0);
        l.run()?;
        let (locals, patterns) = (l.locals, l.uses.iter().map(|&u| u == Use::Pattern).collect());
        Ok((self.push(e.finish(Opcode::Ret, params, locals))?, patterns))
    }

    pub(crate) fn inline(&mut self, types: &Types, p: &Expression, vars: &[(&str, Var)], e: &mut Emitter, base: u32, at: u32) -> Result<u32, Error> {
        let mut l = Lower::new(self, types, p, vars, e, base, at);
        l.run()?;
        Ok(l.locals)
    }

    pub(crate) fn push(&mut self, f: Func) -> Result<u32, Error> {
        let kind = if !f.spans.is_empty() { FuncKind::Template } else { FuncKind::Expression };
        self.push_as(f, kind)
    }

    /// Adds a check's func (`spec/program.md` Checks).
    pub(crate) fn push_check(&mut self, f: Func) -> Result<u32, Error> {
        self.push_as(f, FuncKind::Check)
    }

    fn push_as(&mut self, f: Func, kind: FuncKind) -> Result<u32, Error> {
        if cfg!(debug_assertions) {
            verify_code(&f.code, f.stack, &self.host_params, &self.define_params, kind);
        }
        if f.stack >= MAX_FRAME || f.locals >= MAX_FRAME {
            return Err(Error::whole(format!("{} operands and {} locals, and a func has fewer than {MAX_FRAME}", f.stack, f.locals)));
        }
        self.grow(program::Function::SIZE as usize + 4 * (f.code.len() + f.spans.len()));
        let sizes = &mut self.sizes;
        (sizes.stack, sizes.locals) = (sizes.stack.max(f.stack), sizes.locals.max(f.locals));
        self.funcs.push(f);
        Ok(self.funcs.len() as u32 - 1)
    }

    pub(crate) fn pattern(&mut self, pattern: &str) -> Result<u32, String> {
        if let Some(&i) = self.patterns.get(pattern) {
            return Ok(i);
        }
        let re = Regex::new(pattern).map_err(|e| e.to_string())?.encode();
        self.grow(program::Regex::SIZE as usize + 4 * (re.code.len() + re.ranges.len()));
        if self.full() {
            return Err("the program's patterns compile to more than it holds".into());
        }
        let sizes = &mut self.sizes;
        sizes.regex = sizes.regex.max(re.code.len() as u32 / 2);
        let i = self.regexes.len() as u32;
        self.regexes.push(re);
        self.patterns.insert(pattern.into(), i);
        Ok(i)
    }
}

#[derive(Default)]
pub(crate) struct Emitter {
    code: Vec<u32>,
    depth: u32,
    max: u32,
    spans: Vec<u32>,
    unreachable: bool,
    labels: Vec<(Option<u32>, Option<u32>)>,
    fixups: Vec<(usize, Label, bool)>,
}

impl Emitter {
    pub(crate) fn label(&mut self) -> Label {
        self.labels.push((None, None));
        Label(self.labels.len() as u32 - 1)
    }

    pub(crate) fn span(&mut self, at: u32) {
        let pc = self.code.len() as u32;
        if let [.., p, _] = self.spans[..]
            && p == pc
        {
            self.spans.truncate(self.spans.len() - 2);
        }
        if self.spans.last() != Some(&at) {
            self.spans.extend([pc, at]);
        }
    }

    pub(crate) fn edge(&mut self, l: Label, d: u32) {
        let at = &mut self.labels[l.0 as usize].1;
        assert_eq!(*at.get_or_insert(d), d, "edges to a label disagree on the stack depth");
    }

    pub(crate) fn bind(&mut self, l: Label) {
        if self.unreachable {
            self.depth = self.labels[l.0 as usize].1.expect("a label no edge reaches");
            self.unreachable = false;
        } else {
            self.edge(l, self.depth);
        }
        let addr = &mut self.labels[l.0 as usize].0;
        assert!(addr.is_none(), "a label bound twice");
        *addr = Some(self.code.len() as u32);
    }

    pub(crate) fn emit(&mut self, op: Opcode, args: [Arg; 3], argc: u32) {
        assert!(!self.unreachable, "code no edge reaches");
        let (fall, edges) = effect(op, match args[0] {
            Imm(v) => v,
            _ => 0,
        }, argc);
        let pre = self.depth as i32;
        let at = self.code.len();
        self.code.push(op as u32);
        let mut n = 0;
        for (k, arg) in args.into_iter().enumerate() {
            let word = match arg {
                Arg::None => continue,
                Imm(v) => v,
                L(l) => {
                    self.edge(l, (pre + edges[n]) as u32);
                    n += 1;
                    match self.labels[l.0 as usize].0 {
                        Some(addr) => addr,
                        None => {
                            self.fixups.push((if k == 0 { at } else { self.code.len() }, l, k == 0));
                            0
                        }
                    }
                }
            };
            if k == 0 {
                assert!(word < 1 << 24, "an operand past 24 bits");
                self.code[at] |= word << 8;
            } else {
                self.code.push(word);
            }
        }
        match fall {
            Some(d) => {
                self.depth = (pre + d) as u32;
                self.max = self.max.max(self.depth);
            }
            None => self.unreachable = true,
        }
    }

    /// Sets the stream bit of the last call, which is the whole expression of a hole
    /// (`spec/program.md` Templates).
    pub(crate) fn stream(&mut self) {
        let at = self.code.len() - 2;
        let op = Opcode::from_disc(self.code[at] & 0xff).expect("an opcode");
        assert!(matches!(op, Opcode::CallDefine | Opcode::CallHost), "a call to stream, not {op}");
        self.code[at] |= FLAG << 8;
    }

    /// Emits an instruction followed by `words`, such as the table of `checkCase`.
    pub(crate) fn table(&mut self, op: Opcode, a: u32, words: &[u32]) {
        self.emit(op, [Imm(a), Arg::None, Arg::None], 0);
        self.code.extend_from_slice(words);
    }

    /// Ends the func of a check. It leaves no value, and its one local is the value that it checks.
    pub(crate) fn finish_check(mut self) -> Func {
        assert_eq!(self.depth, 0, "a check leaves no value");
        self.emit(Opcode::CheckEnd, [Arg::None; 3], 0);
        Func { code: self.code, params: 0, locals: 1, stack: self.max, spans: self.spans }
    }

    pub(crate) fn finish(mut self, last: Opcode, params: u32, locals: u32) -> Func {
        match last {
            Opcode::Ret => assert_eq!(self.depth, 1, "an expression leaves one value"),
            _ => assert_eq!((last, self.depth), (Opcode::End, 0), "a template func ends empty in end"),
        }
        self.emit(last, [Arg::None; 3], 0);
        for (at, l, in_a) in core::mem::take(&mut self.fixups) {
            let addr = self.labels[l.0 as usize].0.expect("a label bound");
            if in_a {
                self.code[at] |= addr << 8;
            } else {
                self.code[at] = addr;
            }
        }
        Func { code: self.code, params, locals, stack: self.max, spans: self.spans }
    }
}

fn effect(op: Opcode, a: u32, argc: u32) -> (Option<i32>, [i32; 2]) {
    use Opcode::*;
    match op {
        Ret | Jump | End | CheckEnd => (Option::None, [0, 0]),
        JumpUnlessTrue | JumpUnlessFalse => (Some(-1), [-1, 0]),
        Branch => (Some(-1), [-1, 0]),
        AndLeft | OrLeft => (Some(0), [0, 0]),
        OptOr | OptOrValue => (Some(-1), [0, 0]),
        Load | Const | None | ListNew | MapNew | Value => (Some(1), [0, 0]),
        Sel | IterNext => (Some(0), [0, 0]),
        Index => (Some(-1), [-1, 0]),
        HasSel | ChainEnd | NoneFalse | Neg | Not | MapSeal | Matches => (Some(0), [0, 0]),
        Store | AndJoin | OrJoin | Eq | Ne | Lt | Le | Gt | Ge | Add | Sub | Mul | Div | Mod | In | ListPush
        | ListPushOpt | MapPutAt => (Some(-1), [0, 0]),
        MapPut | MapPutOpt => (Some(-2), [0, 0]),
        IterInit | IterList => (Some(-1), [0, 0]),
        IterLists => (Some(-2), [0, -1]),
        AllJoin | ExistsJoin => (Some(-1), [-1, 0]),
        PushAcc => (Option::None, [-1, 0]),
        Call => (Some(1 - machine::arity(Builtin::from_disc(a & 0xff).expect("a builtin")) as i32), [0, 0]),
        ExitIfError => (Some(0), [-((a & !FLAG) as i32), 0]),
        CallHost | CallDefine => (Some(1 - argc as i32), [0, 0]),
        Text | ForNext | Rule | Check | CheckCase | Each => (Some(0), [0, 0]),
        Emit | Bind | ForInit => (Some(-1), [0, 0]),
        Test => (Some(-1), [-1, 0]),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum FuncKind {
    Expression,
    Template,
    Check,
}

fn verify_code(code: &[u32], stack: u32, hosts: &[u32], defines: &[u32], kind: FuncKind) {
    use Opcode::*;
    let mut depth: Vec<Option<u32>> = vec![Option::None; code.len()];
    let mut work = vec![(0, 0)];
    let mut max = 0;
    while let Some((pc, d)) = work.pop() {
        if let Some(e) = depth[pc] {
            assert_eq!(e, d, "paths to an instruction disagree on the stack depth");
            continue;
        }
        depth[pc] = Some(d);
        max = max.max(d);
        let op = Opcode::from_disc(code[pc] & 0xff).expect("an opcode");
        let a = code[pc] >> 8;
        let statement = matches!(op, Text | Emit | Test | Bind | ForInit | ForNext | End);
        let walk = matches!(op, Rule | Check | CheckCase | Each | CheckEnd);
        match kind {
            FuncKind::Template => assert!(op != Ret && !walk, "{op} in a template's func"),
            FuncKind::Expression => assert!(!statement && !walk && op != Value, "{op} in a rule's func"),
            FuncKind::Check => assert!(walk, "{op} in a check's func"),
        }
        match op {
            Emit | Test | Bind | ForInit => assert_eq!(d, 1, "{op} takes one value"),
            Text | ForNext | End => assert_eq!(d, 0, "{op} on an empty stack"),
            _ => {}
        }
        assert!(op != Emit || crate::formats::program::Escaper::from_disc(a).is_some(), "an escaper past program.json's");
        let argc = match op {
            CallHost => hosts[(a & !FLAG) as usize],
            CallDefine => defines[(a & !FLAG) as usize],
            _ => 0,
        };
        let (fall, edges) = effect(op, a, argc);
        let (in_a, n, labelled) = machine::words(op, a);
        let after = |e: i32| u32::try_from(d as i32 + e).expect("a stack depth below zero");
        let mut labels = Vec::with_capacity(2);
        if in_a {
            labels.push(a as usize);
        }
        if labelled {
            labels.extend(code[pc + 1..pc + 1 + n].iter().map(|&w| w as usize));
        }
        for (l, e) in labels.into_iter().zip(edges) {
            work.push((l, after(e)));
        }
        match fall {
            Some(e) => work.push((pc + 1 + n, after(e))),
            Option::None => assert!(op != Ret || d == 1, "ret leaves one value"),
        }
    }
    assert_eq!(max, stack, "the most operands the code holds");
    let mut pc = 0;
    while pc < code.len() {
        assert!(depth[pc].take().is_some(), "an instruction no path reaches");
        pc += 1 + machine::words(Opcode::from_disc(code[pc] & 0xff).expect("an opcode"), code[pc] >> 8).1;
    }
    assert!(depth.iter().all(Option::is_none), "a jump into an instruction's operands");
}

#[derive(Clone, Copy, PartialEq)]
enum Use {
    None,
    Value,
    Pattern,
}

struct Lower<'b, 'e, 's, 'x> {
    b: &'b mut Builder<'e, 's>,
    p: &'x Expression,
    /// The variables of each name. The last one is in scope.
    vars: BTreeMap<&'x str, Vec<Var>>,
    uses: Vec<Use>,
    e: &'x mut Emitter,
    types: &'x Types,
    uints: Vec<bool>,
    next_local: u32,
    locals: u32,
    at: u32,
}

fn hint_code(c: Class) -> u32 {
    match c {
        Class::Bool => 1,
        Class::Int => 2,
        Class::Uint => 3,
        Class::Double => 4,
        Class::String => 5,
        Class::List => 6,
        Class::Map => 7,
        _ => 0,
    }
}

impl Lit {
    pub(crate) fn key(&self) -> (u8, u64, &str) {
        match self {
            Lit::Bool(v) => (kind::BOOL, *v as u64, ""),
            Lit::Int(v) => (kind::INT, *v as u64, ""),
            Lit::Uint(v) => (kind::UINT, *v, ""),
            Lit::Double(v) => (kind::DOUBLE, Slot::double(*v).b, ""),
            Lit::String(s) => (kind::STR, 0, s),
        }
    }
}

/// The order of two constant keys of the same kind (`spec/program.md` Key order).
fn lit_order(x: &Lit, y: &Lit) -> Ordering {
    match (x, y) {
        (Lit::Bool(a), Lit::Bool(b)) => a.cmp(b),
        (Lit::Int(a), Lit::Int(b)) => a.cmp(b),
        (Lit::Uint(a), Lit::Uint(b)) => a.cmp(b),
        (Lit::String(a), Lit::String(b)) => a.as_bytes().cmp(b.as_bytes()),
        _ => unreachable!("the keys of a map are of one kind"),
    }
}

impl<'b, 'e, 's, 'x> Lower<'b, 'e, 's, 'x> {
    fn new(b: &'b mut Builder<'e, 's>, types: &'x Types, p: &'x Expression, vars: &'x [(&'x str, Var)], e: &'x mut Emitter, base: u32, at: u32) -> Self {
        let uses = vec![Use::None; vars.len()];
        let uints = vec![false; p.checked.count()];
        let vars = vars.iter().map(|&(n, v)| (n, vec![v])).collect();
        Lower { b, p, vars, uses, e, types, uints, next_local: base, locals: base, at }
    }

    fn run(&mut self) -> Result<(), Error> {
        let mut work = vec![Task::Value(self.p.expr.root())];
        while let Some(t) = work.pop() {
            match t {
                Task::Value(e) => {
                    let seq = self.value(e)?;
                    work.extend(seq.into_iter().rev());
                }
                Task::Chain(e, exit) => {
                    let seq = self.chain(e, exit);
                    work.extend(seq.into_iter().rev());
                }
                Task::Op(op, a, w, w2) => {
                    let argc = match (op, a) {
                        (Opcode::CallHost, Imm(f)) => self.b.host_params[f as usize],
                        (Opcode::CallDefine, Imm(f)) => self.b.define_params[f as usize],
                        _ => 0,
                    };
                    self.e.emit(op, [a, w, w2], argc)
                }
                Task::Bind(l) => self.e.bind(l),
                Task::Scope(name, local) => self.vars.entry(name).or_default().push(Var::Local(local)),
                Task::Unscope(name) => {
                    self.vars.get_mut(name).expect("a variable in scope").pop();
                }
                Task::Free(r) => self.next_local = r,
            }
        }
        Ok(())
    }

    fn alloc(&mut self, n: u32) -> u32 {
        let r = self.next_local;
        self.next_local += n;
        self.locals = self.locals.max(self.next_local);
        r
    }

    fn at(&self, r: NodeRef) -> &'x ast::Node {
        &self.p.expr[r]
    }

    fn class(&self, e: &ast::Node) -> Class {
        self.types.class(self.p.checked.id(e))
    }

    /// Whether every value of `x` is an error or of the class of its checked type
    /// (`spec/program.md` Lowering).
    fn exact(&self, x: &ast::Node) -> bool {
        !self.types.inexact(self.p.checked.id(x))
    }

    fn constant(&mut self, lit: &Lit) -> Task<'x> {
        Task::Op(Opcode::Const, Imm(self.b.constant(lit)), Arg::None, Arg::None)
    }

    fn literal(&mut self, e: &ast::Node, lit: &Lit) -> Task<'x> {
        match lit {
            Lit::Int(v) if self.uints[e.id as usize] => self.constant(&Lit::Uint(*v as u64)),
            _ => self.constant(lit),
        }
    }

    fn var(&self, n: &str) -> Option<Var> {
        self.vars.get(n)?.last().copied()
    }

    fn mark(&mut self, x: &ast::Node, n: &str, i: u32, u: Use) -> Result<(), Error> {
        match core::mem::replace(&mut self.uses[i as usize], u) {
            Use::None => Ok(()),
            was if was == u => Ok(()),
            _ => Err(Error { offset: x.start, message: format!("{n} is a pattern, and a pattern is used only as one") }),
        }
    }

    fn code(&self, x: &ast::Node) -> u32 {
        match self.class(x) {
            _ if self.uints[x.id as usize] => hint_code(Class::Uint),
            c if self.exact(x) => hint_code(c),
            _ => 0,
        }
    }

    fn may_fail(&self, e: &ast::Node) -> bool {
        !matches!(&e.kind, ExprKind::Lit(_) | ExprKind::Ident(_) | ExprKind::Call { func: Callee::Std(StdFn::OptNone), .. })
    }

    fn operand(&self, seq: &mut Vec<Task<'x>>, x: &'x ast::Node, below: u32, last: bool, exit: Label) {
        seq.push(Task::Value(x));
        if !last && self.may_fail(x) {
            seq.push(Task::Op(Opcode::ExitIfError, Imm(below), L(exit), Arg::None));
        }
    }

    fn strict(&mut self, seq: &mut Vec<Task<'x>>, operands: &[&'x ast::Node], last: Task<'x>) {
        let exit = self.e.label();
        for (i, x) in operands.iter().enumerate() {
            self.operand(seq, x, i as u32, i + 1 == operands.len(), exit);
        }
        seq.extend([last, Task::Bind(exit)]);
    }

    fn name(&mut self, e: &ast::Node, n: &str) -> Result<Task<'x>, Error> {
        let v = self.var(n).unwrap_or_else(|| unreachable!("the checker rejects {n}"));
        if let Var::Arg(r) = v {
            self.mark(e, n, r, Use::Value)?;
        }
        Ok(match v {
            Var::Local(r) | Var::Arg(r) => Task::Op(Opcode::Load, Imm(r), Arg::None, Arg::None),
            Var::Value(g) => Task::Op(Opcode::Value, Imm(g), Arg::None, Arg::None),
        })
    }

    fn opens(&self, x: &ast::Node) -> bool {
        !self.exact(x) || !matches!(self.class(x), Class::Object | Class::List | Class::Map)
    }

    fn chain_exits_none(&self, e: &'x ast::Node) -> bool {
        let mut work = vec![e];
        while let Some(x) = work.pop() {
            match &x.kind {
                ExprKind::Select { operand, optional, test: false, .. } => {
                    if *optional || self.opens(self.at(*operand)) {
                        return true;
                    }
                    work.push(self.at(*operand));
                }
                ExprKind::Call { func: Callee::Std(f @ (StdFn::Index | StdFn::OptIndex)), args, .. } => {
                    if *f == StdFn::OptIndex || self.opens(self.at(args[0])) {
                        return true;
                    }
                    work.push(self.at(args[0]));
                }
                ExprKind::Call { func: Callee::Std(StdFn::Cond), args, .. } => {
                    work.extend([self.at(args[1]), self.at(args[2])]);
                }
                _ => {}
            }
        }
        false
    }

    fn site(&mut self, e: &ast::Node, field: &str) -> u32 {
        let s = match self.p.checked.fields.get(&e.id) {
            Some(&(t, i)) => {
                let object = self.b.scope.type_of(t).deref();
                let (offset, load) = match object.node().kind() {
                    Kind::Record => {
                        let f = object.node().fields().get(i);
                        (f.offset(), self.b.load(object.at(f.type_())))
                    }
                    _ => (0, Load::None as u32),
                };
                Select { field: i, name: 0, offset, load }
            }
            None => Select { field: 0, name: self.b.constant(&Lit::String(field.into())), offset: 0, load: Load::None as u32 },
        };
        self.b.grow(program::Select::SIZE as usize);
        self.b.selects.push(s);
        self.b.selects.len() as u32 - 1
    }

    fn chain(&mut self, e: &'x ast::Node, exit: Label) -> Vec<Task<'x>> {
        match &e.kind {
            ExprKind::Select { operand, field, optional, test: false } => {
                let operand = self.at(*operand);
                let s = self.site(e, field);
                let opt = if *optional { FLAG } else { 0 };
                vec![Task::Chain(operand, exit), Task::Op(Opcode::Sel, Imm(s | opt), L(exit), Arg::None)]
            }
            ExprKind::Call { func: Callee::Std(f @ (StdFn::Index | StdFn::OptIndex)), args, .. } => {
                let opt = if *f == StdFn::OptIndex { FLAG } else { 0 };
                let (operand, key) = (self.at(args[0]), self.at(args[1]));
                let mut seq = vec![Task::Chain(operand, exit)];
                let step = matches!(&operand.kind, ExprKind::Select { test: false, .. })
                    || matches!(&operand.kind, ExprKind::Call { func: Callee::Std(StdFn::Index | StdFn::OptIndex), .. });
                let none = if self.opens(operand) { FLAG } else { 0 };
                if !step && (none != 0 || self.may_fail(operand)) {
                    seq.push(Task::Op(Opcode::ExitIfError, Imm(none), L(exit), Arg::None));
                }
                seq.extend([Task::Value(key), Task::Op(Opcode::Index, Imm(opt), L(exit), Arg::None)]);
                seq
            }
            ExprKind::Call { func: Callee::Std(StdFn::Cond), args, .. } => {
                let (lf, join) = (self.e.label(), self.e.label());
                vec![
                    Task::Value(self.at(args[0])),
                    Task::Op(Opcode::Branch, L(lf), L(exit), Arg::None),
                    Task::Chain(self.at(args[1]), exit),
                    Task::Op(Opcode::Jump, L(join), Arg::None, Arg::None),
                    Task::Bind(lf),
                    Task::Chain(self.at(args[2]), exit),
                    Task::Bind(join),
                ]
            }
            _ => vec![Task::Value(e)],
        }
    }

    fn value(&mut self, e: &'x ast::Node) -> Result<Vec<Task<'x>>, Error> {
        let mut seq = Vec::new();
        match &e.kind {
            ExprKind::Lit(l) => seq.push(self.literal(e, l)),
            ExprKind::Ident(n) => seq.push(self.name(e, n)?),
            ExprKind::Select { operand, field, test: true, .. } => {
                let exit = self.e.label();
                let operand = self.at(*operand);
                let s = self.site(e, field);
                seq.extend([Task::Chain(operand, exit), Task::Op(Opcode::HasSel, Imm(s), Arg::None, Arg::None), Task::Bind(exit)]);
                if self.chain_exits_none(operand) {
                    seq.push(Task::Op(Opcode::NoneFalse, Arg::None, Arg::None, Arg::None));
                }
            }
            ExprKind::Select { .. } | ExprKind::Call { func: Callee::Std(StdFn::Index | StdFn::OptIndex), .. } => {
                self.chain_value(e, &mut seq)
            }
            ExprKind::List(elems) => {
                seq.push(Task::Op(Opcode::ListNew, Arg::None, Arg::None, Arg::None));
                let exit = self.e.label();
                for (i, x) in elems.iter().enumerate() {
                    self.operand(&mut seq, self.at(x.node), 1, i + 1 == elems.len(), exit);
                    if x.optional {
                        seq.push(Task::Op(Opcode::ListPushOpt, Arg::None, Arg::None, Arg::None));
                        if i + 1 < elems.len() {
                            seq.push(Task::Op(Opcode::ExitIfError, Imm(0), L(exit), Arg::None));
                        }
                    } else {
                        seq.push(Task::Op(Opcode::ListPush, Arg::None, Arg::None, Arg::None));
                    }
                }
                seq.push(Task::Bind(exit));
            }
            ExprKind::Map(entries) => self.map(entries, &mut seq),
            ExprKind::Comprehension { macro_, var, range, step, .. } => self.comprehension(*macro_, var, self.at(*range), *step, &mut seq)?,
            ExprKind::Call { target, func, args } => {
                let operands: Vec<&ast::Node> = target.iter().chain(args).map(|x| self.at(*x)).collect();
                self.call(e, func, &operands, &mut seq)?
            },
        }
        Ok(seq)
    }

    fn chain_value(&mut self, e: &'x ast::Node, seq: &mut Vec<Task<'x>>) {
        let exit = self.e.label();
        seq.push(Task::Chain(e, exit));
        if self.chain_exits_none(e) {
            seq.push(Task::Op(Opcode::ChainEnd, Arg::None, Arg::None, Arg::None));
        }
        seq.push(Task::Bind(exit));
    }

    fn map(&mut self, entries: &'x [MapEntry], seq: &mut Vec<Task<'x>>) {
        let exit = self.e.label();
        let n = entries.len();
        let keys: Option<Vec<&Lit>> = entries
            .iter()
            .map(|en| match &self.at(en.key).kind {
                ExprKind::Lit(l) if !en.optional => Some(l),
                _ => None,
            })
            .collect();
        if let Some(keys) = keys {
            let mut sorted = keys.clone();
            sorted.sort_by(|a, b| lit_order(a, b));
            sorted.dedup_by(|a, b| lit_order(a, b) == Ordering::Equal);
            seq.push(Task::Op(Opcode::MapNew, Imm(sorted.len() as u32), Arg::None, Arg::None));
            for (i, (en, k)) in entries.iter().zip(keys).enumerate() {
                let pos = sorted.binary_search_by(|s| lit_order(s, k)).expect("a key's position");
                self.operand(seq, self.at(en.value), 1, i + 1 == n, exit);
                let c = self.b.constant(k);
                seq.push(Task::Op(Opcode::MapPutAt, Imm(pos as u32), Imm(c), Arg::None));
            }
        } else {
            seq.push(Task::Op(Opcode::MapNew, Imm(0), Arg::None, Arg::None));
            for (i, en) in entries.iter().enumerate() {
                self.operand(seq, self.at(en.key), 1, false, exit);
                self.operand(seq, self.at(en.value), 2, i + 1 == n, exit);
                if en.optional {
                    seq.push(Task::Op(Opcode::MapPutOpt, Arg::None, Arg::None, Arg::None));
                    if i + 1 < n {
                        seq.push(Task::Op(Opcode::ExitIfError, Imm(0), L(exit), Arg::None));
                    }
                } else {
                    seq.push(Task::Op(Opcode::MapPut, Arg::None, Arg::None, Arg::None));
                }
            }
            seq.push(Task::Op(Opcode::MapSeal, Arg::None, Arg::None, Arg::None));
        }
        seq.push(Task::Bind(exit));
    }

    fn comprehension(
        &mut self,
        m: Macro,
        var: &'x str,
        range: &'x ast::Node,
        step: NodeRef,
        seq: &mut Vec<Task<'x>>,
    ) -> Result<(), Error> {
        let malformed = || Error::whole("a macro's expansion is malformed");
        let (p, f) = m.parts(&self.p.expr, step);
        let r = self.alloc(4);
        let (head, next, exit, done) = (self.e.label(), self.e.label(), self.e.label(), self.e.label());
        let op = |op: Opcode, a: Arg, w: Arg| Task::Op(op, a, w, Arg::None);
        seq.extend([Task::Value(range), op(Opcode::IterInit, Imm(r), L(done))]);
        match m {
            Macro::All | Macro::Exists => {
                let p = p.ok_or_else(malformed)?;
                let (init, join) = match m {
                    Macro::All => (true, Opcode::AllJoin),
                    _ => (false, Opcode::ExistsJoin),
                };
                seq.extend([
                    self.constant(&Lit::Bool(init)),
                    op(Opcode::Store, Imm(r + 3), Arg::None),
                    Task::Bind(head),
                    op(Opcode::IterNext, Imm(r), L(exit)),
                    Task::Scope(var, r + 2),
                    Task::Value(p),
                    Task::Unscope(var),
                    op(join, Imm(r), L(head)),
                ]);
            }
            Macro::ExistsOne => {
                let p = p.ok_or_else(malformed)?;
                seq.extend([
                    self.constant(&Lit::Int(0)),
                    op(Opcode::Store, Imm(r + 3), Arg::None),
                    Task::Bind(head),
                    op(Opcode::IterNext, Imm(r), L(exit)),
                    Task::Scope(var, r + 2),
                    Task::Value(p),
                    Task::Unscope(var),
                    op(Opcode::Branch, L(head), L(next)),
                    op(Opcode::Load, Imm(r + 3), Arg::None),
                    self.constant(&Lit::Int(1)),
                    op(Opcode::Add, Imm(0x22), Arg::None),
                    op(Opcode::Store, Imm(r + 3), Arg::None),
                    op(Opcode::Jump, L(head), Arg::None),
                    Task::Bind(next),
                    op(Opcode::Store, Imm(r + 3), Arg::None),
                    op(Opcode::Jump, L(head), Arg::None),
                ]);
            }
            Macro::Map | Macro::MapFilter | Macro::Filter => {
                let f = f.ok_or_else(malformed)?;
                seq.extend([
                    op(Opcode::ListNew, Arg::None, Arg::None),
                    op(Opcode::Store, Imm(r + 3), Arg::None),
                    Task::Bind(head),
                    op(Opcode::IterNext, Imm(r), L(exit)),
                    Task::Scope(var, r + 2),
                ]);
                if m != Macro::Map {
                    seq.extend([Task::Value(p.ok_or_else(malformed)?), op(Opcode::Branch, L(head), L(next))]);
                }
                seq.extend([
                    op(Opcode::Load, Imm(r + 3), Arg::None),
                    op(Opcode::ExitIfError, Imm(0), L(next)),
                    op(Opcode::Store, Imm(r + 3), Arg::None),
                    Task::Value(f),
                    Task::Unscope(var),
                    op(Opcode::PushAcc, Imm(r), L(head)),
                    Task::Bind(next),
                    op(Opcode::Store, Imm(r + 3), Arg::None),
                    op(Opcode::Jump, L(head), Arg::None),
                ]);
            }
        }
        seq.push(Task::Bind(exit));
        if m == Macro::ExistsOne {
            seq.extend([
                op(Opcode::Load, Imm(r + 3), Arg::None),
                self.constant(&Lit::Int(1)),
                op(Opcode::Eq, Imm(0x22), Arg::None),
            ]);
        } else {
            seq.push(op(Opcode::Load, Imm(r + 3), Arg::None));
        }
        seq.extend([Task::Bind(done), Task::Free(r)]);
        Ok(())
    }

    fn call(
        &mut self,
        e: &'x ast::Node,
        func: &'x Callee,
        operands: &[&'x ast::Node],
        seq: &mut Vec<Task<'x>>,
    ) -> Result<(), Error> {
        let f = match func {
            Callee::Std(f) => *f,
            Callee::Declared(id) => {
                let (op, a) = match self.b.calls.get(id) {
                    Some(&call) => call,
                    None => (Opcode::CallHost, self.b.host(*id, 0, 0)),
                };
                self.strict(seq, operands, Task::Op(op, Imm(a), Imm(self.at + e.start), Arg::None));
                return Ok(());
            }
            Callee::Undeclared(name) => unreachable!("the checker rejects {name}"),
        };
        let op = |op: Opcode, a: Arg, w: Arg| Task::Op(op, a, w, Arg::None);
        if matches!(f, StdFn::Lt | StdFn::Le | StdFn::Gt | StdFn::Ge) {
            for (x, y) in [(operands[0], operands[1]), (operands[1], operands[0])] {
                if self.code(x) == hint_code(Class::Uint) && matches!(&y.kind, ExprKind::Lit(Lit::Int(0..))) {
                    self.uints[y.id as usize] = true;
                }
            }
        }
        let hint = operands.iter().take(2).enumerate().map(|(k, x)| self.code(x) << (4 * k)).sum::<u32>();
        let elem = |x: &ast::Node| match self.types.get(self.p.checked.id(x)) {
            Type::List(t) if self.exact(x) => hint_code(self.types.class(t)),
            _ => 0,
        };
        let inner = match operands[..] {
            [x, c] if f == StdFn::In => self.code(x) | elem(c) << 4,
            [a, b] => elem(a) | elem(b) << 4,
            _ => 0,
        };
        match f {
            StdFn::And | StdFn::Or => {
                let (left, join) = match f {
                    StdFn::And => (Opcode::AndLeft, Opcode::AndJoin),
                    _ => (Opcode::OrLeft, Opcode::OrJoin),
                };
                let mut terms = Vec::new();
                let mut work = vec![e];
                while let Some(x) = work.pop() {
                    match &x.kind {
                        ExprKind::Call { func: Callee::Std(g), args, .. } if *g == f => work.extend(args.iter().rev().map(|x| self.at(*x))),
                        _ => terms.push(x),
                    }
                }
                let exit = self.e.label();
                seq.push(Task::Value(terms[0]));
                for t in &terms[1..] {
                    seq.extend([op(left, L(exit), Arg::None), Task::Value(t), op(join, Arg::None, Arg::None)]);
                }
                seq.push(Task::Bind(exit));
            }
            StdFn::Cond => {
                let (lf, exit) = (self.e.label(), self.e.label());
                seq.extend([
                    Task::Value(operands[0]),
                    op(Opcode::Branch, L(lf), L(exit)),
                    Task::Value(operands[1]),
                    op(Opcode::Jump, L(exit), Arg::None),
                    Task::Bind(lf),
                    Task::Value(operands[2]),
                    Task::Bind(exit),
                ]);
            }
            StdFn::OptOr | StdFn::OptOrValue => {
                let exit = self.e.label();
                let opt = if f == StdFn::OptOr { Opcode::OptOr } else { Opcode::OptOrValue };
                seq.extend([Task::Value(operands[0]), op(opt, L(exit), Arg::None), Task::Value(operands[1]), Task::Bind(exit)]);
            }
            StdFn::OptNone => seq.push(op(Opcode::None, Arg::None, Arg::None)),
            StdFn::Matches => {
                let x = operands[1];
                let re = match &x.kind {
                    ExprKind::Lit(Lit::String(pattern)) => self.b.pattern(pattern).map_err(|message| Error { offset: x.start, message })?,
                    ExprKind::Ident(n) if let Some(Var::Arg(r)) = self.var(n) => {
                        self.mark(x, n, r, Use::Pattern)?;
                        r | FLAG
                    }
                    _ => return Err(Error { offset: x.start, message: "a pattern is a string literal or a param of the rule".into() }),
                };
                seq.extend([Task::Value(operands[0]), op(Opcode::Matches, Imm(re), Arg::None)]);
            }
            StdFn::Eq | StdFn::Ne if operands.iter().all(|x| self.class(x) == Class::List) => {
                let ne = f == StdFn::Ne;
                let r = self.alloc(5);
                let (head, yes, generic, exit) = (self.e.label(), self.e.label(), self.e.label(), self.e.label());
                let generic_op = if ne { Opcode::Ne } else { Opcode::Eq };
                self.operand(seq, operands[0], 0, false, exit);
                seq.extend([
                    Task::Value(operands[1]),
                    Task::Op(Opcode::IterLists, Imm(r | if ne { FLAG } else { 0 }), L(generic), L(exit)),
                    Task::Bind(head),
                    op(Opcode::IterNext, Imm(r | FLAG), L(yes)),
                    op(Opcode::Load, Imm(r + 2), Arg::None),
                    op(Opcode::Load, Imm(r + 4), Arg::None),
                    op(Opcode::Eq, Imm(inner), Arg::None),
                    op(Opcode::JumpUnlessFalse, L(head), Arg::None),
                    self.constant(&Lit::Bool(ne)),
                    op(Opcode::Jump, L(exit), Arg::None),
                    Task::Bind(yes),
                    self.constant(&Lit::Bool(!ne)),
                    op(Opcode::Jump, L(exit), Arg::None),
                    Task::Bind(generic),
                    op(generic_op, Imm(hint), Arg::None),
                    Task::Bind(exit),
                    Task::Free(r),
                ]);
            }
            StdFn::In if self.class(operands[1]) == Class::List => {
                let r = self.alloc(4);
                let (head, no, generic, exit) = (self.e.label(), self.e.label(), self.e.label(), self.e.label());
                self.operand(seq, operands[0], 0, false, exit);
                seq.extend([
                    Task::Value(operands[1]),
                    op(Opcode::IterList, Imm(r), L(generic)),
                    op(Opcode::Store, Imm(r + 3), Arg::None),
                    Task::Bind(head),
                    op(Opcode::IterNext, Imm(r), L(no)),
                    op(Opcode::Load, Imm(r + 3), Arg::None),
                    op(Opcode::Load, Imm(r + 2), Arg::None),
                    op(Opcode::Eq, Imm(inner), Arg::None),
                    op(Opcode::JumpUnlessTrue, L(head), Arg::None),
                    self.constant(&Lit::Bool(true)),
                    op(Opcode::Jump, L(exit), Arg::None),
                    Task::Bind(no),
                    self.constant(&Lit::Bool(false)),
                    op(Opcode::Jump, L(exit), Arg::None),
                    Task::Bind(generic),
                    op(Opcode::In, Imm(hint), Arg::None),
                    Task::Bind(exit),
                    Task::Free(r),
                ]);
            }
            _ => {
                let last = match operator(f) {
                    Some(o) => op(o, Imm(hint), Arg::None),
                    None => {
                        let b = builtin(f, operands.len());
                        let source = match b {
                            Builtin::ToInt | Builtin::ToUint | Builtin::ToDouble | Builtin::ToBool | Builtin::ToString => {
                                let x = operands[0];
                                match self.exact(x) {
                                    true if self.class(x) == self.class(e) => {
                                        seq.push(Task::Value(x));
                                        return Ok(());
                                    }
                                    true => 0,
                                    false => hint_code(self.class(x)),
                                }
                            }
                            _ => 0,
                        };
                        op(Opcode::Call, Imm(b as u32 | source << 8), Arg::None)
                    }
                };
                self.strict(seq, operands, last);
            }
        }
        Ok(())
    }
}

fn operator(f: StdFn) -> Option<Opcode> {
    Some(match f {
        StdFn::Eq => Opcode::Eq,
        StdFn::Ne => Opcode::Ne,
        StdFn::Lt => Opcode::Lt,
        StdFn::Le => Opcode::Le,
        StdFn::Gt => Opcode::Gt,
        StdFn::Ge => Opcode::Ge,
        StdFn::Add => Opcode::Add,
        StdFn::Sub => Opcode::Sub,
        StdFn::Mul => Opcode::Mul,
        StdFn::Div => Opcode::Div,
        StdFn::Mod => Opcode::Mod,
        StdFn::Neg => Opcode::Neg,
        StdFn::Not => Opcode::Not,
        StdFn::In => Opcode::In,
        _ => return None,
    })
}

fn builtin(f: StdFn, n: usize) -> Builtin {
    match (f, n) {
        (StdFn::Size, _) => Builtin::Size,
        (StdFn::Contains, _) => Builtin::Contains,
        (StdFn::StartsWith, _) => Builtin::StartsWith,
        (StdFn::EndsWith, _) => Builtin::EndsWith,
        (StdFn::Int, _) => Builtin::ToInt,
        (StdFn::Uint, _) => Builtin::ToUint,
        (StdFn::Double, _) => Builtin::ToDouble,
        (StdFn::Bool, _) => Builtin::ToBool,
        (StdFn::String, _) => Builtin::ToString,
        (StdFn::OptOf, _) => Builtin::OptOf,
        (StdFn::OptOfNonZero, _) => Builtin::OptOfNonZero,
        (StdFn::HasValue, _) => Builtin::HasValue,
        (StdFn::Value, _) => Builtin::Value,
        (StdFn::CharAt, _) => Builtin::CharAt,
        (StdFn::IndexOf, 2) => Builtin::IndexOf,
        (StdFn::IndexOf, _) => Builtin::IndexOfFrom,
        (StdFn::LastIndexOf, 2) => Builtin::LastIndexOf,
        (StdFn::LastIndexOf, _) => Builtin::LastIndexOfFrom,
        (StdFn::LowerAscii, _) => Builtin::LowerAscii,
        (StdFn::UpperAscii, _) => Builtin::UpperAscii,
        (StdFn::Replace, 3) => Builtin::Replace,
        (StdFn::Replace, _) => Builtin::ReplaceN,
        (StdFn::Split, 2) => Builtin::Split,
        (StdFn::Split, _) => Builtin::SplitN,
        (StdFn::Substring, 2) => Builtin::Substring,
        (StdFn::Substring, _) => Builtin::SubstringRange,
        (StdFn::Trim, _) => Builtin::Trim,
        (StdFn::Join, 1) => Builtin::Join,
        (StdFn::Join, _) => Builtin::JoinSep,
        (StdFn::Quote, _) => Builtin::Quote,
        _ => unreachable!("{f:?} has its own code"),
    }
}
