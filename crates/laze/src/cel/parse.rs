//! Parsing CEL source to `ast::Expr`, with macros expanded as cel-go expands them.
//!
//! The parser follows the grammar rules of cel-go (`expr`, `conditionalOr`, `conditionalAnd`,
//! `relation`, `calc`, `unary`, `member` and `primary`), because cel-go defines its limits in terms
//! of them. The limits decide which expressions compile:
//!
//! - at most 250 nested invocations of any one grammar rule. Only `expr`, `relation` and `calc` can
//!   reach this limit first, since every other rule nests at most as deep as one of them.
//! - at most 250 nested ternary, relation, arithmetic, select, member call and index nodes
//! - at most 100,000 code points of source, and 100,000 expression ids when a macro is expanded
//!
//! Ids are allocated in the order that cel-go allocates them, so both reach the id limit at the
//! same point.

use crate::cel::ast::{qualified_name, Callee, Expr, ExprKind, ListElem, Lit, Macro, MapEntry, Node, NodeRef};
use crate::cel::functions::StdFn;
use crate::cel::scope::Functions;
use crate::cel::Error;
use alloc::{format, string::String, string::ToString, vec, vec::Vec};

const MAX_DEPTH: u32 = 250;
pub(crate) const MAX_CODE_POINTS: usize = 100_000;
const MAX_NODES: u32 = 100_000;
pub(crate) const ACCU: &str = "@result";
pub(crate) const WS: [char; 5] = [' ', '\t', '\r', '\n', '\x0c'];

fn error(offset: usize, message: impl core::fmt::Display) -> Error {
    Error { offset: offset as u32, message: format!("syntax error: {message}") }
}

pub(crate) fn parse(source: &str, functions: &Functions, strings: bool) -> Result<Expr, Error> {
    let toks = lex(source)?;
    let mut p = Parser { src: source, functions, strings, toks, nodes: Vec::new(), pos: 0, next_id: 1, exprs: 0, rels: 0, calcs: 0, stack: Vec::new() };
    let mut step = Step::Expr;
    let root = loop {
        assert!(p.stack.len() <= MAX_FRAMES);
        step = match step {
            Step::Expr => {
                p.exprs += 1;
                p.nest(p.exprs)?;
                p.stack.push(Frame::Cond);
                Step::Binary
            }
            Step::Binary => Step::Operand(Binary { rels: p.rels, calcs: p.calcs, ..Binary::default() }),
            Step::Operand(b) => p.operand(b)?,
            Step::Member(x) => p.member(x)?,
            Step::Return(x) => match p.stack.pop() {
                Some(frame) => p.resume(frame, x)?,
                None => break x.0,
            },
        };
    };
    if p.peek() != &Tok::Eof {
        return Err(p.unexpected());
    }
    Ok(Expr { nodes: p.nodes, root })
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tok {
    Eof,
    Int,
    Uint,
    Float,
    Str(String),
    Ident(String),
    EscIdent(String),
    True,
    False,
    Null,
    In,
    Punct(&'static str),
}

pub(crate) struct Token {
    pub(crate) tok: Tok,
    pub(crate) start: u32,
    pub(crate) end: u32,
}

const PUNCTS: [&str; 24] = [
    "==", "!=", "<=", ">=", "&&", "||", "<", ">", "!", "[", "]", "{", "}", "(", ")", ".", ",", "-", "?", ":", "+", "*",
    "/", "%",
];

pub(crate) fn lex(src: &str) -> Result<Vec<Token>, Error> {
    let n = src.chars().count();
    if n > MAX_CODE_POINTS {
        return Err(error(0, format!("expression code point size exceeds limit: size: {n}, limit {MAX_CODE_POINTS}")));
    }
    let b = src.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let tok = match b[i] {
            b' ' | b'\t' | b'\r' | b'\n' | 0x0c => {
                i += 1;
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'0'..=b'9' => {
                let (end, tok) = number(b, i);
                i = end;
                tok
            }
            b'.' if b.get(i + 1).is_some_and(u8::is_ascii_digit) => {
                let (end, tok) = number(b, i);
                i = end;
                tok
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let mut j = i + 1;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                    j += 1;
                }
                let word = &src[i..j];
                if matches!(b.get(j), Some(b'"' | b'\'')) {
                    match word {
                        "r" | "R" => {
                            let (end, s) = string(src, j, true)?;
                            i = end;
                            toks.push(Token { tok: Tok::Str(s), start: start as u32, end: i as u32 });
                            continue;
                        }
                        "b" | "B" | "br" | "bR" | "Br" | "BR" => {
                            return Err(error(i, "bytes literals are not supported"));
                        }
                        _ => {}
                    }
                }
                i = j;
                match word {
                    "true" => Tok::True,
                    "false" => Tok::False,
                    "null" => Tok::Null,
                    "in" => Tok::In,
                    _ => Tok::Ident(word.to_string()),
                }
            }
            b'"' | b'\'' => {
                let (end, s) = string(src, i, false)?;
                i = end;
                Tok::Str(s)
            }
            b'`' => {
                let mut j = i + 1;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b"_.-/ ".contains(&b[j])) {
                    j += 1;
                }
                if j == i + 1 || b.get(j) != Some(&b'`') {
                    return Err(error(i, "invalid escaped identifier"));
                }
                i = j + 1;
                Tok::EscIdent(src[start + 1..j].to_string())
            }
            _ => {
                let p = PUNCTS
                    .iter()
                    .find(|p| b[i..].starts_with(p.as_bytes()))
                    .ok_or_else(|| error(i, "token recognition error"))?;
                i += p.len();
                Tok::Punct(p)
            }
        };
        toks.push(Token { tok, start: start as u32, end: i as u32 });
    }
    toks.push(Token { tok: Tok::Eof, start: b.len() as u32, end: b.len() as u32 });
    Ok(toks)
}

fn number(b: &[u8], i: usize) -> (usize, Tok) {
    let digits = |mut j: usize| {
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        j
    };
    let exponent = |j: usize| {
        if !matches!(b.get(j), Some(b'e' | b'E')) {
            return j;
        }
        let k = if matches!(b.get(j + 1), Some(b'+' | b'-')) { j + 2 } else { j + 1 };
        if b.get(k).is_some_and(u8::is_ascii_digit) {
            digits(k)
        } else {
            j
        }
    };
    let uint = |j: usize| match b.get(j) {
        Some(b'u' | b'U') => (j + 1, Tok::Uint),
        _ => (j, Tok::Int),
    };
    if b[i] == b'0' && b.get(i + 1) == Some(&b'x') && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit) {
        let mut j = i + 2;
        while j < b.len() && b[j].is_ascii_hexdigit() {
            j += 1;
        }
        return uint(j);
    }
    let j = if b[i] == b'.' { i } else { digits(i) };
    if b.get(j) == Some(&b'.') && b.get(j + 1).is_some_and(u8::is_ascii_digit) {
        return (exponent(digits(j + 1)), Tok::Float);
    }
    let k = exponent(j);
    if k > j {
        return (k, Tok::Float);
    }
    uint(j)
}

/// A triple quote that is not closed is an empty string and then a quote, which is the longest
/// match for ANTLR.
fn string(src: &str, i: usize, raw: bool) -> Result<(usize, String), Error> {
    let b = src.as_bytes();
    let q = b[i];
    if b[i..].starts_with(&[q, q, q]) {
        match quoted(src, i + 3, q, true, raw) {
            Ok(r) => return Ok(r),
            Err((true, e)) => return Err(e),
            Err((false, _)) => return Ok((i + 2, String::new())),
        }
    }
    quoted(src, i + 1, q, false, raw).map_err(|(_, e)| e)
}

fn quoted(src: &str, mut j: usize, q: u8, triple: bool, raw: bool) -> Result<(usize, String), (bool, Error)> {
    let b = src.as_bytes();
    let mut out = String::new();
    let mut run = j;
    loop {
        match b.get(j) {
            None => return Err((false, error(j, "unterminated string"))),
            Some(&c) if c == q && (!triple || b[j..].starts_with(&[q, q, q])) => {
                out.push_str(&src[run..j]);
                return Ok((j + if triple { 3 } else { 1 }, out));
            }
            Some(b'\n' | b'\r') if !triple => return Err((false, error(j, "newline in string"))),
            Some(b'\r') => {
                out.push_str(&src[run..j]);
                out.push('\n');
                j += if b.get(j + 1) == Some(&b'\n') { 2 } else { 1 };
                run = j;
            }
            Some(b'\\') if !raw => {
                out.push_str(&src[run..j]);
                let (c, n) = escape(b, j)?;
                out.push(c);
                j += n;
                run = j;
            }
            _ => j += 1,
        }
    }
}

fn escape(b: &[u8], j: usize) -> Result<(char, usize), (bool, Error)> {
    let lexical = || (false, error(j, "invalid escape sequence"));
    let num = |n: usize, radix: u32| -> Option<u32> {
        let s = b.get(j + 2..j + 2 + n)?;
        s.iter().try_fold(0u32, |v, &d| Some(v * radix + (d as char).to_digit(radix)?))
    };
    let c = *b.get(j + 1).ok_or_else(lexical)?;
    let simple = match c {
        b'a' => Some('\x07'),
        b'b' => Some('\x08'),
        b'f' => Some('\x0c'),
        b'n' => Some('\n'),
        b'r' => Some('\r'),
        b't' => Some('\t'),
        b'v' => Some('\x0b'),
        b'"' | b'\'' | b'\\' | b'?' | b'`' => Some(c as char),
        _ => None,
    };
    if let Some(ch) = simple {
        return Ok((ch, 2));
    }
    let (v, n) = match c {
        b'0'..=b'3' => {
            let v = num(2, 8).ok_or_else(lexical)?;
            ((c - b'0') as u32 * 64 + v, 4)
        }
        b'x' | b'X' => (num(2, 16).ok_or_else(lexical)?, 4),
        b'u' => (num(4, 16).ok_or_else(lexical)?, 6),
        b'U' => (num(8, 16).ok_or_else(lexical)?, 10),
        _ => return Err(lexical()),
    };
    let ch = char::from_u32(v).ok_or_else(|| (true, error(j, "invalid unicode code point")))?;
    Ok((ch, n))
}

type Val = (NodeRef, u32);

const MAX_FRAMES: usize = 4 * MAX_DEPTH as usize;

struct Parser<'a> {
    src: &'a str,
    functions: &'a Functions,
    strings: bool,
    toks: Vec<Token>,
    nodes: Vec<Node>,
    pos: usize,
    next_id: u32,
    exprs: u32,
    rels: u32,
    calcs: u32,
    stack: Vec<Frame>,
}

enum Step {
    Expr,
    Binary,
    Operand(Binary),
    Member(Val),
    Return(Val),
}

enum Frame {
    Cond,
    Then { id: u32, cond: Val },
    Else { id: u32, cond: NodeRef, then: NodeRef, depth: u32 },
    Binary(Binary),
    Unary { id: u32, start: u32, func: StdFn },
    Paren,
    List(List),
    Key(Map),
    Value(Map, NodeRef),
    Args(Args),
    Index { id: u32, func: StdFn, operand: Val },
}

/// The binary operators of one expression, whose grammar is:
///
/// ```text
/// conditionalOr: conditionalAnd ('||' conditionalAnd)*
/// conditionalAnd: relation ('&&' relation)*
/// relation: calc | relation ('<'|'<='|'>='|'>'|'=='|'!='|'in') relation
/// calc: unary | calc ('*'|'/'|'%') calc | calc ('+'|'-') calc
/// ```
///
/// As in cel-go, the terms of `||` and `&&` become a balanced tree, and the other operators
/// associate to the left.
///
/// ANTLR parses a chain of relation or calc operators in a loop, and invokes the rule again for
/// each right-hand side: `relation(2)` after a relation operator, `calc(2)` after `+` or `-`, and
/// `calc(3)` after `*`, `/` or `%`, inside the `calc(2)` if there is one. These invocations count
/// towards the limit of 250.
#[derive(Default)]
struct Binary {
    rels: u32,
    calcs: u32,
    ors: Chain,
    ands: Chain,
    pending: Vec<Pending>,
}

struct Pending {
    level: u32,
    lhs: Val,
    func: StdFn,
    id: u32,
}

#[derive(Default)]
struct Chain {
    terms: Vec<NodeRef>,
    ids: Vec<u32>,
    depth: u32,
}

impl Chain {
    /// Adds a term. The operator before it gets its id after the term does, as in cel-go.
    fn push(&mut self, p: &mut Parser, (e, d): Val) {
        if !self.terms.is_empty() {
            self.ids.push(p.id());
        }
        self.terms.push(e);
        self.depth = self.depth.max(d);
    }

    fn build(self, p: &mut Parser, func: StdFn) -> Val {
        let mut path: Vec<(usize, usize, Option<NodeRef>)> = Vec::new();
        let (mut lo, mut hi) = (0, self.ids.len());
        'term: for mut tree in self.terms {
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                path.push((mid, hi, None));
                hi = mid;
            }
            while let Some((mid, end, left)) = path.pop() {
                let Some(left) = left else {
                    path.push((mid, end, Some(tree)));
                    (lo, hi) = (mid + 1, end);
                    continue 'term;
                };
                tree = p.binary(self.ids[mid], func, left, tree);
            }
            return (tree, self.depth);
        }
        unreachable!("a chain has a term")
    }
}

#[derive(Default)]
struct List {
    start: u32,
    id: u32,
    elems: Vec<ListElem>,
    optional: bool,
    depth: u32,
}

#[derive(Default)]
struct Map {
    start: u32,
    id: u32,
    entries: Vec<MapEntry>,
    optional: bool,
    depth: u32,
}

struct Args {
    start: u32,
    id: u32,
    target: Option<NodeRef>,
    func: String,
    args: Vec<NodeRef>,
    depth: u32,
}

impl Parser<'_> {
    fn tok(&self, n: usize) -> &Token {
        let i = (self.pos + n).min(self.toks.len() - 1);
        &self.toks[i]
    }

    fn peek(&self) -> &Tok {
        &self.tok(0).tok
    }

    fn is(&self, n: usize, p: &str) -> bool {
        matches!(self.tok(n).tok, Tok::Punct(q) if q == p)
    }

    fn start(&self) -> u32 {
        self.tok(0).start
    }

    fn end(&self) -> u32 {
        self.toks[self.pos.saturating_sub(1).min(self.toks.len() - 1)].end
    }

    fn eat(&mut self, p: &str) -> bool {
        let ok = self.is(0, p);
        if ok {
            self.pos += 1;
        }
        ok
    }

    fn expect(&mut self, p: &str) -> Result<(), Error> {
        if self.eat(p) {
            return Ok(());
        }
        let mut e = self.unexpected();
        e.message += &format!(", expecting '{p}'");
        Err(e)
    }

    fn unexpected(&self) -> Error {
        let t = self.tok(0);
        match t.tok {
            Tok::Eof => error(t.start as usize, "unexpected end of input"),
            _ => error(t.start as usize, format!("unexpected '{}'", &self.src[t.start as usize..t.end as usize])),
        }
    }

    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    fn add(&mut self, id: u32, start: u32, end: u32, kind: ExprKind) -> NodeRef {
        self.nodes.push(Node { id, start, end, kind });
        NodeRef(self.nodes.len() as u32 - 1)
    }

    fn mk(&mut self, start: u32, end: u32, kind: ExprKind) -> NodeRef {
        let id = self.id();
        self.add(id, start, end, kind)
    }

    fn call(&mut self, id: u32, start: u32, end: u32, func: StdFn, args: Vec<NodeRef>) -> NodeRef {
        self.add(id, start, end, ExprKind::Call { target: None, func: Callee::Std(func), args })
    }

    fn binary(&mut self, id: u32, func: StdFn, l: NodeRef, r: NodeRef) -> NodeRef {
        self.call(id, self.node(l).start, self.node(r).end, func, vec![l, r])
    }

    fn node(&self, r: NodeRef) -> &Node {
        &self.nodes[r.0 as usize]
    }

    fn nest(&self, depth: u32) -> Result<(), Error> {
        if depth > MAX_DEPTH {
            return Err(error(self.start() as usize, format!("expression recursion limit exceeded: {MAX_DEPTH}")));
        }
        Ok(())
    }

    fn visit(&self, d: u32) -> Result<u32, Error> {
        if d + 1 > MAX_DEPTH {
            return Err(error(self.start() as usize, "max recursion depth exceeded"));
        }
        Ok(d + 1)
    }

    // A single '-' before a number is the sign of the literal, which is how ANTLR resolves the
    // ambiguity. A run of '-' is read whole, so `--1` is `1`.
    fn operand(&mut self, b: Binary) -> Result<Step, Error> {
        let rel = b.pending.first().is_some_and(|p| p.level == 2) as u32;
        self.rels = b.rels + 1 + rel;
        self.calcs = b.calcs + 1 + b.pending.len() as u32 - rel;
        self.nest(self.rels.max(self.calcs))?;
        self.stack.push(Frame::Binary(b));
        let start = self.start();
        let unary = match self.peek() {
            Tok::Punct("!") => Some(("!", StdFn::Not)),
            Tok::Punct("-") if !matches!(self.tok(1).tok, Tok::Int | Tok::Float) => Some(("-", StdFn::Neg)),
            _ => None,
        };
        if let Some((op, func)) = unary {
            let mut n = 0;
            while self.eat(op) {
                n += 1;
            }
            if n % 2 == 1 {
                let id = self.id();
                self.stack.push(Frame::Unary { id, start, func });
            }
        }
        let start = self.start();
        let lit = match self.peek() {
            Tok::Punct("(") => {
                self.pos += 1;
                self.stack.push(Frame::Paren);
                return Ok(Step::Expr);
            }
            Tok::Punct("[") => {
                self.pos += 1;
                let l = List { start, id: self.id(), ..List::default() };
                return self.list(l, !self.is(0, "]") && !self.is(0, ","));
            }
            Tok::Punct("{") => {
                self.pos += 1;
                let m = Map { start, id: self.id(), ..Map::default() };
                return self.map(m, !self.is(0, "}") && !self.is(0, ","));
            }
            Tok::Punct(".") | Tok::Ident(_) => return self.ident(),
            Tok::Punct("-") | Tok::Int | Tok::Uint | Tok::Float => return Ok(Step::Member((self.number()?, 0))),
            Tok::Str(s) => Lit::String(s.clone()),
            Tok::True => Lit::Bool(true),
            Tok::False => Lit::Bool(false),
            Tok::Null => {
                let message = "type error: null is not a value, and an absent value is optional.none()";
                return Err(Error { offset: start, message: message.into() });
            }
            _ => return Err(self.unexpected()),
        };
        self.pos += 1;
        Ok(Step::Member((self.mk(start, self.end(), ExprKind::Lit(lit)), 0)))
    }

    fn member(&mut self, (mut e, mut d): Val) -> Result<Step, Error> {
        loop {
            let start = self.node(e).start;
            if self.eat(".") {
                let optional = self.eat("?");
                let (field, escaped) = match self.peek() {
                    Tok::Ident(s) => (s.clone(), false),
                    Tok::EscIdent(s) => (s.clone(), true),
                    _ => {
                        let mut err = self.unexpected();
                        err.message += ", expecting IDENTIFIER";
                        return Err(err);
                    }
                };
                self.pos += 1;
                if !optional && !escaped && self.eat("(") {
                    let a = Args { start, id: self.id(), target: Some(e), func: field, args: Vec::new(), depth: d };
                    return self.args(a, !self.is(0, ")"));
                }
                d = self.visit(d)?;
                if optional {
                    self.id(); // cel-go's string literal for the field name.
                }
                e = self.mk(start, self.end(), ExprKind::Select { operand: e, field, optional, test: false });
            } else if self.eat("[") {
                let func = if self.eat("?") { StdFn::OptIndex } else { StdFn::Index };
                let id = self.id();
                self.stack.push(Frame::Index { id, func, operand: (e, d) });
                return Ok(Step::Expr);
            } else {
                return Ok(Step::Return((e, d)));
            }
        }
    }

    fn resume(&mut self, frame: Frame, (mut x, mut xd): Val) -> Result<Step, Error> {
        Ok(match frame {
            Frame::Cond => {
                if !self.eat("?") {
                    self.exprs -= 1;
                    return Ok(Step::Return((x, xd)));
                }
                let id = self.id();
                self.stack.push(Frame::Then { id, cond: (x, xd) });
                Step::Binary
            }
            Frame::Then { id, cond: (cond, depth) } => {
                self.expect(":")?;
                self.stack.push(Frame::Else { id, cond, then: x, depth: depth.max(xd) });
                Step::Expr
            }
            Frame::Else { id, cond, then, depth } => {
                let d = self.visit(depth.max(xd))?;
                self.exprs -= 1;
                Step::Return((self.call(id, self.node(cond).start, self.node(x).end, StdFn::Cond, vec![cond, then, x]), d))
            }
            Frame::Binary(mut b) => {
                let op = match self.peek() {
                    Tok::Punct("*") => Some((0, StdFn::Mul)),
                    Tok::Punct("/") => Some((0, StdFn::Div)),
                    Tok::Punct("%") => Some((0, StdFn::Mod)),
                    Tok::Punct("+") => Some((1, StdFn::Add)),
                    Tok::Punct("-") => Some((1, StdFn::Sub)),
                    Tok::Punct("<") => Some((2, StdFn::Lt)),
                    Tok::Punct("<=") => Some((2, StdFn::Le)),
                    Tok::Punct(">") => Some((2, StdFn::Gt)),
                    Tok::Punct(">=") => Some((2, StdFn::Ge)),
                    Tok::Punct("==") => Some((2, StdFn::Eq)),
                    Tok::Punct("!=") => Some((2, StdFn::Ne)),
                    Tok::In => Some((2, StdFn::In)),
                    _ => None,
                };
                let level = op.map_or(2, |op| op.0);
                while let Some(Pending { lhs: (l, ld), func, id, .. }) = b.pending.pop_if(|p| p.level <= level) {
                    xd = self.visit(ld.max(xd))?;
                    x = self.binary(id, func, l, x);
                }
                if let Some((level, func)) = op {
                    self.pos += 1;
                    b.pending.push(Pending { level, lhs: (x, xd), func, id: self.id() });
                    return Ok(Step::Operand(b));
                }
                if !b.ands.terms.is_empty() || self.is(0, "&&") {
                    b.ands.push(self, (x, xd));
                    if self.eat("&&") {
                        return Ok(Step::Operand(b));
                    }
                    (x, xd) = core::mem::take(&mut b.ands).build(self, StdFn::And);
                }
                if !b.ors.terms.is_empty() || self.is(0, "||") {
                    b.ors.push(self, (x, xd));
                    if self.eat("||") {
                        return Ok(Step::Operand(b));
                    }
                    (x, xd) = b.ors.build(self, StdFn::Or);
                }
                (self.rels, self.calcs) = (b.rels, b.calcs);
                Step::Return((x, xd))
            }
            Frame::Unary { id, start, func } => Step::Return((self.call(id, start, self.node(x).end, func, vec![x]), xd)),
            Frame::Paren => {
                self.expect(")")?;
                Step::Member((x, xd))
            }
            Frame::List(mut l) => {
                l.elems.push(ListElem { node: x, optional: l.optional });
                l.depth = l.depth.max(xd);
                let more = !self.is(1, "]") && self.eat(",");
                return self.list(l, more);
            }
            Frame::Key(mut m) => {
                self.expect(":")?;
                m.depth = m.depth.max(xd);
                self.stack.push(Frame::Value(m, x));
                Step::Expr
            }
            Frame::Value(mut m, key) => {
                m.entries.push(MapEntry { key, value: x, optional: m.optional });
                m.depth = m.depth.max(xd);
                let more = !self.is(1, "}") && self.eat(",");
                return self.map(m, more);
            }
            Frame::Args(mut a) => {
                a.args.push(x);
                a.depth = a.depth.max(xd);
                let more = self.eat(",");
                return self.args(a, more);
            }
            Frame::Index { id, func, operand: (e, d) } => {
                self.expect("]")?;
                let d = self.visit(d.max(xd))?;
                Step::Member((self.call(id, self.node(e).start, self.end(), func, vec![e, x]), d))
            }
        })
    }

    fn list(&mut self, mut l: List, more: bool) -> Result<Step, Error> {
        if more {
            l.optional = self.eat("?");
            self.stack.push(Frame::List(l));
            return Ok(Step::Expr);
        }
        self.eat(",");
        self.expect("]")?;
        Ok(Step::Member((self.add(l.id, l.start, self.end(), ExprKind::List(l.elems)), l.depth)))
    }

    fn map(&mut self, mut m: Map, more: bool) -> Result<Step, Error> {
        if more {
            self.id(); // cel-go's id for the entry.
            m.optional = self.eat("?");
            self.stack.push(Frame::Key(m));
            return Ok(Step::Expr);
        }
        self.eat(",");
        self.expect("}")?;
        Ok(Step::Member((self.add(m.id, m.start, self.end(), ExprKind::Map(m.entries)), m.depth)))
    }

    fn args(&mut self, mut a: Args, more: bool) -> Result<Step, Error> {
        if more {
            self.stack.push(Frame::Args(a));
            return Ok(Step::Expr);
        }
        self.expect(")")?;
        if a.target.is_some() {
            a.depth = self.visit(a.depth)?;
        }
        let end = self.end();
        let is_macro = matches!(
            (&a.target, a.func.as_str(), a.args.len()),
            (None, "has", 1) | (Some(_), "all" | "exists" | "exists_one" | "filter", 2) | (Some(_), "map", 2 | 3)
        );
        if !is_macro {
            let (target, func) = self.resolve(a.target, a.func);
            let kind = ExprKind::Call { target, func, args: a.args };
            return Ok(Step::Member((self.add(a.id, a.start, end, kind), a.depth)));
        }
        self.node_limit(a.start, &a.func)?;
        let e = self.expand(a.start, end, a.target, &a.func, a.args)?;
        self.node_limit(a.start, &a.func)?;
        Ok(Step::Member((e, a.depth)))
    }

    fn resolve(&self, target: Option<NodeRef>, func: String) -> (Option<NodeRef>, Callee) {
        let function = |name: &str| {
            let declared = self.functions.find(name).map(Callee::Declared);
            declared.or_else(|| StdFn::find(self.strings, name).map(Callee::Std))
        };
        let callee = match target {
            Some(t) => match qualified_name(&self.nodes, self.node(t)).and_then(|n| function(&format!("{n}.{func}"))) {
                Some(f) => return (None, f),
                None => StdFn::find(self.strings, &func).map(Callee::Std),
            },
            None => function(&func),
        };
        (target, callee.unwrap_or(Callee::Undeclared(func)))
    }

    fn ident(&mut self) -> Result<Step, Error> {
        let start = self.start();
        let dot = self.eat(".");
        let Tok::Ident(name) = self.peek() else {
            return Err(self.unexpected());
        };
        if RESERVED.contains(&name.as_str()) {
            return Err(error(start as usize, format!("reserved identifier: {name}")));
        }
        let name = if dot { format!(".{name}") } else { name.clone() };
        self.pos += 1;
        if self.eat("(") {
            let a = Args { start, id: self.id(), target: None, func: name, args: Vec::new(), depth: 0 };
            return self.args(a, !self.is(0, ")"));
        }
        Ok(Step::Member((self.mk(start, self.end(), ExprKind::Ident(name)), 0)))
    }

    fn number(&mut self) -> Result<NodeRef, Error> {
        let start = self.start();
        let neg = self.eat("-");
        let t = self.tok(0);
        let tok = t.tok.clone();
        let text = &self.src[t.start as usize..t.end as usize];
        let sign = if neg { "-" } else { "" };
        let (lit, kind) = match tok {
            Tok::Int => {
                let (digits, radix) = match text.strip_prefix("0x") {
                    Some(h) => (h, 16),
                    None => (text, 10),
                };
                (i64::from_str_radix(&format!("{sign}{digits}"), radix).ok().map(Lit::Int), "int")
            }
            Tok::Uint if !neg => {
                let text = &text[..text.len() - 1];
                let v = match text.strip_prefix("0x") {
                    Some(h) => u64::from_str_radix(h, 16),
                    None => text.parse(),
                };
                (v.ok().map(Lit::Uint), "uint")
            }
            Tok::Float => {
                let v = format!("{sign}{text}").parse::<f64>().ok().filter(|f| f.is_finite());
                (v.map(Lit::Double), "double")
            }
            _ => return Err(self.unexpected()),
        };
        self.pos += 1;
        let Some(lit) = lit else {
            return Err(error(start as usize, format!("invalid {kind} literal")));
        };
        Ok(self.mk(start, self.end(), ExprKind::Lit(lit)))
    }

    fn node_limit(&self, start: u32, func: &str) -> Result<(), Error> {
        if self.next_id - 1 > MAX_NODES {
            let msg = format!("expression count exceeds limit of {MAX_NODES} while expanding macro '{func}'");
            return Err(error(start as usize, msg));
        }
        Ok(())
    }

    fn expand(
        &mut self,
        s: u32,
        e: u32,
        target: Option<NodeRef>,
        func: &str,
        args: Vec<NodeRef>,
    ) -> Result<NodeRef, Error> {
        let first = args[0];
        let at = self.node(first).start as usize;
        let Some(range) = target else {
            let id = self.id();
            let select = &mut self.nodes[first.0 as usize];
            let ExprKind::Select { optional: false, test, .. } = &mut select.kind else {
                return Err(error(at, "invalid argument to has() macro"));
            };
            *test = true;
            (select.id, select.start, select.end) = (id, s, e);
            return Ok(first);
        };
        let var = match &self.node(first).kind {
            ExprKind::Ident(v) if v == ACCU || v == "__result__" => {
                Err("iteration variable overwrites accumulator variable")
            }
            ExprKind::Ident(v) => Ok(v.clone()),
            _ if func == "map" || func == "filter" => Err("argument is not an identifier"),
            _ => Err("argument must be a simple name"),
        };
        let var = var.map_err(|m| error(at, m))?;
        let (a, b) = (args[1], args.get(2).copied());
        let lit = |p: &mut Self, l: Lit| p.mk(s, e, ExprKind::Lit(l));
        let accu = |p: &mut Self| p.mk(s, e, ExprKind::Ident(ACCU.to_string()));
        let f = |p: &mut Self, func: StdFn, args: Vec<NodeRef>| {
            let id = p.id();
            p.call(id, s, e, func, args)
        };
        let list = |p: &mut Self, elems: Vec<ListElem>| p.mk(s, e, ExprKind::List(elems));
        let (macro_, init, cond, step, result) = match func {
            "all" => {
                let init = lit(self, Lit::Bool(true));
                let x = accu(self);
                let cond = f(self, StdFn::NotStrictlyFalse, vec![x]);
                let x = accu(self);
                let step = f(self, StdFn::And, vec![x, a]);
                (Macro::All, init, cond, step, accu(self))
            }
            "exists" => {
                let init = lit(self, Lit::Bool(false));
                let x = accu(self);
                let not = f(self, StdFn::Not, vec![x]);
                let cond = f(self, StdFn::NotStrictlyFalse, vec![not]);
                let x = accu(self);
                let step = f(self, StdFn::Or, vec![x, a]);
                (Macro::Exists, init, cond, step, accu(self))
            }
            "exists_one" => {
                let init = lit(self, Lit::Int(0));
                let cond = lit(self, Lit::Bool(true));
                let (x, one) = (accu(self), lit(self, Lit::Int(1)));
                let add = f(self, StdFn::Add, vec![x, one]);
                let x = accu(self);
                let step = f(self, StdFn::Cond, vec![a, add, x]);
                let (x, one) = (accu(self), lit(self, Lit::Int(1)));
                (Macro::ExistsOne, init, cond, step, f(self, StdFn::Eq, vec![x, one]))
            }
            _ => {
                let (macro_, filter, elem) = match (func, b) {
                    ("filter", _) => (Macro::Filter, Some(a), first),
                    (_, Some(b)) => (Macro::MapFilter, Some(a), b),
                    (_, None) => (Macro::Map, None, a),
                };
                let init = list(self, vec![]);
                let cond = lit(self, Lit::Bool(true));
                let x = accu(self);
                let l = list(self, vec![ListElem { node: elem, optional: false }]);
                let mut step = f(self, StdFn::Add, vec![x, l]);
                if let Some(filter) = filter {
                    let x = accu(self);
                    step = f(self, StdFn::Cond, vec![filter, step, x]);
                }
                (macro_, init, cond, step, accu(self))
            }
        };
        Ok(self.mk(s, e, ExprKind::Comprehension { macro_, var, range, init, cond, step, result }))
    }
}

const RESERVED: [&str; 21] = [
    "as",
    "break",
    "const",
    "continue",
    "else",
    "false",
    "for",
    "function",
    "if",
    "import",
    "in",
    "let",
    "loop",
    "package",
    "namespace",
    "null",
    "return",
    "true",
    "var",
    "void",
    "while",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn sexp(e: &Expr, at: NodeRef) -> String {
        let one = |r: &NodeRef| sexp(e, *r);
        let all = |rs: &[NodeRef]| rs.iter().map(|r| format!(" {}", one(r))).collect::<String>();
        match &e[at].kind {
            ExprKind::Lit(Lit::Bool(b)) => b.to_string(),
            ExprKind::Lit(Lit::Int(i)) => i.to_string(),
            ExprKind::Lit(Lit::Uint(u)) => format!("{u}u"),
            ExprKind::Lit(Lit::Double(d)) => format!("d:{:016x}", d.to_bits()),
            ExprKind::Lit(Lit::String(s)) => format!("s:{}", s.bytes().map(|b| format!("{b:02x}")).collect::<String>()),
            ExprKind::Ident(n) => n.clone(),
            ExprKind::Select { operand, field, optional, test } => {
                let op = if *test {
                    "has"
                } else if *optional {
                    ".?"
                } else {
                    "."
                };
                format!("({op} {} {field})", one(operand))
            }
            ExprKind::Call { target: None, func, args } => format!("(call {}{})", name(func), all(args)),
            ExprKind::Call { target: Some(t), func, args } => format!("(mcall {} {}{})", name(func), one(t), all(args)),
            ExprKind::List(elems) => {
                let opt = |x: &ListElem| if x.optional { "?" } else { "" };
                let parts: Vec<String> = elems.iter().map(|x| format!("{}{}", opt(x), one(&x.node))).collect();
                format!("[{}]", parts.join(" "))
            }
            ExprKind::Map(entries) => {
                let opt = |m: &MapEntry| if m.optional { "?" } else { "" };
                let parts: Vec<String> =
                    entries.iter().map(|m| format!("{}({} {})", opt(m), one(&m.key), one(&m.value))).collect();
                format!("{{{}}}", parts.join(" "))
            }
            ExprKind::Comprehension { var, range, init, cond, step, result, .. } => {
                let p = [range, init, cond, step, result].map(one);
                format!("(comp {var} {} {ACCU} {} {} {} {})", p[0], p[1], p[2], p[3], p[4])
            }
        }
    }

    fn name(f: &Callee) -> &str {
        match f {
            Callee::Std(f) => f.name(),
            Callee::Undeclared(name) => name,
            Callee::Declared(_) => unreachable!("no function is declared"),
        }
    }

    fn ids(e: &Expr) -> Vec<u32> {
        let (mut out, mut work) = (Vec::new(), vec![e.root]);
        while let Some(r) = work.pop() {
            out.push(e[r].id);
            let mut children = match &e[r].kind {
                ExprKind::Lit(_) | ExprKind::Ident(_) => vec![],
                ExprKind::Select { operand, .. } => vec![*operand],
                ExprKind::Call { target, args, .. } => target.iter().chain(args).copied().collect(),
                ExprKind::List(elems) => elems.iter().map(|x| x.node).collect(),
                ExprKind::Map(entries) => entries.iter().flat_map(|m| [m.key, m.value]).collect(),
                ExprKind::Comprehension { range, init, cond, step, result, .. } => vec![*range, *init, *cond, *step, *result],
            };
            children.reverse();
            work.append(&mut children);
        }
        out
    }

    fn ok(src: &str) -> bool {
        parse(src, &Functions::default(), true).is_ok()
    }

    fn ok_in_small_stack(src: &str) -> bool {
        if cfg!(target_family = "wasm") {
            return ok(src);
        }
        let small = std::thread::Builder::new().stack_size(64 << 10);
        std::thread::scope(|s| small.spawn_scoped(s, || ok(src)).unwrap().join().unwrap())
    }

    // The expected trees are those of cel-go v0.33.4 with OptionalTypes.
    #[test]
    fn shapes() {
        let cases = [
            ("-1", "-1"),
            ("--1", "1"),
            ("---1", "(call -_ 1)"),
            ("-1.f()", "(mcall f -1)"),
            ("!-1", "(call !_ -1)"),
            ("- -x", "x"),
            ("!!x", "x"),
            ("!!!x", "(call !_ x)"),
            ("-9223372036854775808", "-9223372036854775808"),
            ("0x1Fu", "31u"),
            ("-0x8000000000000000", "-9223372036854775808"),
            ("1e-400", "d:0000000000000000"),
            ("-.5", "d:bfe0000000000000"),
            ("1.e5", "(. 1 e5)"),
            ("1in[1]", "(call @in 1 [1])"),
            ("a.if", "(. a if)"),
            (".x.y", "(. .x y)"),
            (".f(1)", "(call .f 1)"),
            ("a.`b-c`", "(. a b-c)"),
            ("a.?b", "(.? a b)"),
            ("a.?`b c`", "(.? a b c)"),
            ("a[?b]", "(call _[?_] a b)"),
            ("a[b].c(d)", "(mcall c (call _[_] a b) d)"),
            ("[?a, b,]", "[?a b]"),
            ("[,]", "[]"),
            ("{?a: b, c: d,}", "{?(a b) (c d)}"),
            ("{,}", "{}"),
            ("a ? b : c ? d : e", "(call _?_:_ a b (call _?_:_ c d e))"),
            ("a || b ? c : d", "(call _?_:_ (call _||_ a b) c d)"),
            ("a && b && c && d && e", "(call _&&_ (call _&&_ (call _&&_ a b) c) (call _&&_ d e))"),
            ("a || b && c || d", "(call _||_ (call _||_ a (call _&&_ b c)) d)"),
            ("a < b == c in d", "(call @in (call _==_ (call _<_ a b) c) d)"),
            ("1 + 2 * 3 - 4 / 5 % 6", "(call _-_ (call _+_ 1 (call _*_ 2 3)) (call _%_ (call _/_ 4 5) 6))"),
            ("1 * 2 + 3", "(call _+_ (call _*_ 1 2) 3)"),
            ("1 - -1", "(call _-_ 1 -1)"),
            ("1 -1", "(call _-_ 1 1)"),
            ("has(a.b)", "(has a b)"),
            ("has(has(a.b))", "(has a b)"),
            ("x.all(y, y > 0)", "(comp y x @result true (call @not_strictly_false @result) (call _&&_ @result (call _>_ y 0)) @result)"),
            ("x.exists(y, y)", "(comp y x @result false (call @not_strictly_false (call !_ @result)) (call _||_ @result y) @result)"),
            ("x.exists_one(y, y)", "(comp y x @result 0 true (call _?_:_ y (call _+_ @result 1) @result) (call _==_ @result 1))"),
            ("x.map(y, y + 1)", "(comp y x @result [] true (call _+_ @result [(call _+_ y 1)]) @result)"),
            ("x.map(y, y > 0, y * 2)", "(comp y x @result [] true (call _?_:_ (call _>_ y 0) (call _+_ @result [(call _*_ y 2)]) @result) @result)"),
            ("x.filter(y, y > 0)", "(comp y x @result [] true (call _?_:_ (call _>_ y 0) (call _+_ @result [y]) @result) @result)"),
            ("x.all(.y, true)", "(comp .y x @result true (call @not_strictly_false @result) (call _&&_ @result true) @result)"),
            ("x.existsOne(y, y)", "(mcall existsOne x y y)"),
            ("x.all(y)", "(mcall all x y)"),
            ("map(x, y)", "(call map x y)"),
            (".has(a.b)", "(call .has (. a b))"),
            ("x.has(y)", "(mcall has x y)"),
            (r#"'\a\b\f\n\r\t\v\?\`\'\"\\'"#, "s:07080c0a0d090b3f6027225c"),
            (r#"'\x41\X42\101\u00e9\U0001F600'"#, "s:414241c3a9f09f9880"),
            (r#"r'\n\x'"#, "s:5c6e5c78"),
            (r#"'''a'b"c'''"#, "s:6127622263"),
            (r#""""a""""#, "s:61"),
            (r#""""""""#, "s:"),
            ("'é日本'", "s:c3a9e697a5e69cac"),
            ("\"\"\"a\r\nb\rc\"\"\"", "s:610a620a63"),
            ("x.all(y,\n y)", "(comp y x @result true (call @not_strictly_false @result) (call _&&_ @result y) @result)"),
        ];
        for (src, want) in cases {
            let got = parse(src, &Functions::default(), true).map(|e| sexp(&e, e.root));
            assert_eq!(got.as_deref(), Ok(want), "{src:?}");
        }
    }

    #[test]
    fn ids_match_cel_go() {
        let cases: [(&str, &[u32]); 5] = [
            ("a.?b", &[3, 1]),
            ("{1: 2, 3: x.all(y, y)}", &[1, 3, 4, 6, 17, 7, 11, 13, 12, 15, 14, 10, 16]),
            ("a || b && c || d", &[7, 5, 1, 4, 2, 3, 6]),
            ("x.exists_one(y, y)", &[15, 1, 5, 6, 11, 4, 9, 7, 8, 10, 14, 12, 13]),
            ("-x[0] + !y.f(z)", &[5, 1, 3, 2, 4, 6, 8, 7, 9]),
        ];
        for (src, want) in cases {
            assert_eq!(ids(&parse(src, &Functions::default(), true).unwrap()), want, "{src:?}");
        }
    }

    #[test]
    fn rejects() {
        let cases = [
            "0XFF",
            "0x",
            "0xg",
            "1uu",
            "!-1u",
            "1.",
            "1e",
            "1e+",
            "1.5e",
            "1.5e3u",
            "1.5u",
            "1e3u",
            "1.0e400",
            "-1.0e400",
            "1.7976931348623159e308",
            "1.797693134862315808e308",
            "1..2",
            "1.2.3",
            "1 .5",
            "-9223372036854775809",
            "0x8000000000000000",
            "-0x8000000000000001",
            "18446744073709551616u",
            "0x10000000000000000u",
            "\"\"\"",
            "'''",
            "\"\"\"a\"\"",
            "\"\"\"a\"\"\"\"",
            "'''a''''",
            "\"a\"\"b\"",
            "\"a\" \"b\"",
            "'\\e'",
            "'\\q'",
            "'\\0'",
            "'\\00'",
            "'\\400'",
            "'\\777'",
            "'\\08'",
            "'\\x'",
            "'\\x4'",
            "'\\u'",
            "'\\u004'",
            "'\\U00110000'",
            "'\\ud800'",
            "'\\udfff'",
            "'\\U0000d800'",
            "\"\"\"\\ud800\"\"\"",
            "\"\"\"\\q\"\"\"",
            "\"\"\"x\" + r\"\\ud800\"\"\"",
            "\"\"\"x\" + \"\\q\"\"\"",
            "r'''a'''b'''",
            "r\"\"\"",
            "rr'a'",
            "r 'a'",
            "rb'a'",
            "in",
            "as",
            "break",
            "const",
            "continue",
            "else",
            "for",
            "function",
            "if",
            "import",
            "let",
            "loop",
            "package",
            "namespace",
            "return",
            "var",
            "void",
            "while",
            "as(1)",
            ".as",
            "a.in",
            "a.true",
            "a.null",
            "a.false",
            "a.in()",
            "a.null()",
            "{as: 1}",
            "[as]",
            "f(as)",
            "x.all(as, true)",
            "x.all(if, true)",
            "..x",
            ".true",
            ".null",
            ".(x)",
            ".[1]",
            "x.",
            "x.?",
            "x.?y()",
            "x.`y+z`",
            "x.``",
            "x.`y`()",
            "x.`y",
            "`y`",
            "x[?]",
            "x[]",
            "x[1,2]",
            "[?]",
            "[??1]",
            "{1: ?2}",
            "{?1: ?2}",
            "{?: 1}",
            "[,,]",
            "[1,,]",
            "[,1]",
            "{1:2,,}",
            "{,1:2}",
            "{1}",
            "{1:}",
            "{:1}",
            "{1:2 3:4}",
            "f(,)",
            "f(1,)",
            "f(,1)",
            "f(1 2)",
            "x.f(,)",
            "x.f(1,)",
            "f()()",
            "x.f()()",
            "(f)()",
            "(x.f)()",
            "x.(f)",
            "x.1",
            "-!x",
            "!-x",
            "!--1",
            "!-(1)",
            "a?b?c:d:e",
            "a?b",
            "a:b",
            "a?:b",
            "a??b:c",
            "a = b",
            "a === b",
            "a !== b",
            "a <> b",
            "a & b",
            "a | b",
            "a ^ b",
            "a >> b",
            "a << b",
            "a ** b",
            "!",
            "-",
            "+1",
            "+",
            "1 +",
            "(",
            ")",
            "()",
            "(1",
            "1)",
            "[",
            "]",
            "{",
            "}",
            "has(x)",
            "has(x[0])",
            "has(x.y())",
            "has(x.?y)",
            "x.all(1, y)",
            "x.all(y.z, y)",
            "x.all(__result__, y)",
            "x.all(@result, y)",
            "x.map(1, y)",
            "x.map(__result__, y)",
            "x.filter(1, y)",
            "x.filter(__result__, y)",
            "(x){}",
            "f(){}",
            "{}{}",
            "[]{}",
            "1{}",
            "// comment",
            "1 /* c */",
            "1 # c",
            "1;",
            "1,2",
            "@x",
            "$x",
            "x$",
            "\\x",
            "'a\nb'",
            "'''a\\\nb'''",
            "'a\rb'",
            "1\u{b}",
            "\0",
            "a b",
            "é",
            "",
            " ",
            "//",
        ];
        for src in cases {
            assert!(!ok(src), "{src:?} parsed");
        }
    }

    #[test]
    fn rejects_unsupported() {
        for src in ["b'a'", "B\"a\"", "br'a'", "b'''a'''", "T{}", "T{a: 1}", "a.b.T{?a: 1}", ".T{}", "x.f({}, y{})"] {
            assert!(!ok(src), "{src:?} parsed");
        }
    }

    #[test]
    fn spans() {
        let e = parse("a.b + f(c)", &Functions::default(), true).unwrap();
        let span = |r: NodeRef| (e[r].start, e[r].end);
        assert_eq!(span(e.root), (0, 10));
        let ExprKind::Call { args, .. } = &e.root().kind else { panic!("{e:?}") };
        assert_eq!((span(args[0]), span(args[1])), ((0, 3), (6, 10)));
        let e = parse(" -1 ", &Functions::default(), true).unwrap();
        assert_eq!((e.root().start, e.root().end), (1, 3));
        let e = parse("x.all(y, y)", &Functions::default(), true).unwrap();
        assert_eq!((e.root().start, e.root().end), (0, 11));
        assert_eq!(parse("a +", &Functions::default(), true).unwrap_err().offset, 3);
        assert_eq!(parse("a b", &Functions::default(), true).unwrap_err().offset, 2);
    }

    fn limit(f: impl Fn(usize) -> String, max: usize) {
        assert!(ok_in_small_stack(&f(max)), "{max} rejected: {}", f(1));
        assert!(!ok(&f(max + 1)), "{} accepted: {}", max + 1, f(1));
    }

    // The limits were found by probing cel-go.
    #[test]
    fn recursion_limits() {
        let nest = |open: &'static str, mid: &'static str, close: &'static str| {
            move |n| format!("{}{mid}{}", open.repeat(n), close.repeat(n))
        };
        limit(nest("(", "1", ")"), 249);
        limit(nest("[", "", "]"), 250);
        limit(nest("[", "1", "]"), 249);
        limit(nest("{1:", "1", "}"), 249);
        limit(nest("f(", "x", ")"), 249);
        limit(nest("x.f(", "x", ")"), 249);
        limit(nest("a[", "0", "]"), 249);
        limit(nest("-(", "x", ")"), 249);
        limit(nest("1<(", "1", ")"), 124);
        limit(nest("1+(", "1", ")"), 124);
        limit(nest("(1+", "1", ")"), 124);
        limit(nest("a.all(x,", "x", ")"), 249);
        limit(nest("has(", "a.b", ")"), 249);
        limit(nest("a?b:", "c", ""), 249);
        limit(nest("(", "a", "?b:c)"), 248);
        limit(|n| format!("a{}", ".b".repeat(n)), 250);
        limit(|n| format!("a{}", ".?b".repeat(n)), 250);
        limit(|n| format!("a{}", ".f()".repeat(n)), 250);
        limit(|n| format!("a{}", "[0]".repeat(n)), 250);
        limit(|n| format!("1{}", "+1".repeat(n)), 250);
        limit(|n| format!("1{}", "<1".repeat(n)), 250);
        limit(|n| format!("1{}", "+1*1".repeat(n)), 249);
        limit(|n| format!("a.b.c+{}1", "a.b+".repeat(n)), 247);
        assert!(ok(&format!("a{}", "&&a".repeat(20000))));
        assert!(ok(&format!("{}1", "-".repeat(20000))));
        assert!(ok_in_small_stack(&nest("a.map(x,", "x", ")")(249)));
        assert!(ok_in_small_stack(&nest("1<1+1*(", "1", ")")(83)));
        assert!(ok_in_small_stack(&nest("-[", "", "]")(250)));
    }

    #[test]
    fn size_limits() {
        limit(|n| format!("[{}]", vec!["x.map(x,x,x)"; n].join(",")), 7142);
        limit(|n| format!("'{}'", "\u{e9}".repeat(n - 2)), 100_000);
        limit(|n| format!("1{}", " ".repeat(n - 1)), 100_000);
    }

    #[test]
    fn no_panic() {
        let alphabet = [
            "a",
            "x",
            "1",
            "0x",
            "9",
            ".",
            "?",
            ":",
            "(",
            ")",
            "[",
            "]",
            "{",
            "}",
            ",",
            "+",
            "-",
            "*",
            "/",
            "%",
            "!",
            "<",
            "=",
            "&",
            "|",
            "'",
            "\"",
            "\\",
            "u",
            "U",
            "e",
            "r",
            "b",
            "`",
            " ",
            "\n",
            "\r",
            "\u{e9}",
            "\u{1f600}",
            "\0",
            "has(",
            ".all(",
            ".map(",
            "'''",
            "\"\"\"",
            "in",
            "//",
        ];
        let mut seed = 1u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        for _ in 0..20000 {
            let n = next() % 16;
            let s: String = (0..n).map(|_| alphabet[next() % alphabet.len()]).collect();
            let _ = parse(&s, &Functions::default(), true);
        }
    }
}
