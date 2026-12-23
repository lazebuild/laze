//! RE2 as Go's `regexp` accepts it. This is a port of the parser of Go's `regexp/syntax` with
//! `Perl` flags, including its limits and error text, and of its compiler. The output is encoded
//! for the matcher in [`crate::machine::regex`].

use crate::machine::regex::{
    self as m, EMPTY_BEGIN_LINE, EMPTY_BEGIN_TEXT, EMPTY_END_LINE, EMPTY_END_TEXT, EMPTY_NO_WORD_BOUNDARY,
    EMPTY_WORD_BOUNDARY,
};
use alloc::{collections::VecDeque, string::String, string::ToString, vec, vec::Vec};

mod unicode;

const FOLD_CASE: u16 = 1;
const CLASS_NL: u16 = 1 << 2;
const DOT_NL: u16 = 1 << 3;
const ONE_LINE: u16 = 1 << 4;
const NON_GREEDY: u16 = 1 << 5;
const PERL_X: u16 = 1 << 6;
const UNICODE_GROUPS: u16 = 1 << 7;
const PERL: u16 = CLASS_NL | ONE_LINE | PERL_X | UNICODE_GROUPS;

const OTHER: u8 = 0;
const EMPTY_MATCH: u8 = 2;
const LITERAL: u8 = 3;
const CHAR_CLASS: u8 = 4;
const ANY_CHAR_NOT_NL: u8 = 5;
const ANY_CHAR: u8 = 6;
const BEGIN_LINE: u8 = 7;
const END_LINE: u8 = 8;
const BEGIN_TEXT: u8 = 9;
const END_TEXT: u8 = 10;
const WORD_BOUNDARY: u8 = 11;
const NO_WORD_BOUNDARY: u8 = 12;
const CAPTURE: u8 = 13;
const STAR: u8 = 14;
const PLUS: u8 = 15;
const QUEST: u8 = 16;
const REPEAT: u8 = 17;
const CONCAT: u8 = 18;
const ALTERNATE: u8 = 19;
const PSEUDO: u8 = 128;
const LEFT_PAREN: u8 = PSEUDO;
const VERTICAL_BAR: u8 = PSEUDO + 1;

const MAX_INSTS: usize = 1 << 16;
const MAX_HEIGHT: u32 = 1000;
const MAX_SIZE: i64 = (128 << 20) / 40;
const MAX_RUNES: usize = (128 << 20) / 4;
const MAX_RUNE: i32 = 0x10ffff;
const MERGE_LEN: usize = 1 << 16;
const MAX_COPIES: i32 = 1000;

const INVALID_CHAR_RANGE: &str = "invalid character class range";
const INVALID_ESCAPE: &str = "invalid escape sequence";
const INVALID_NAMED_CAPTURE: &str = "invalid named capture";
const INVALID_PERL_OP: &str = "invalid or unsupported Perl syntax";
const INVALID_REPEAT_OP: &str = "invalid nested repetition operator";
const INVALID_REPEAT_SIZE: &str = "invalid repeat count";
const MISSING_BRACKET: &str = "missing closing ]";
const MISSING_PAREN: &str = "missing closing )";
const MISSING_REPEAT_ARGUMENT: &str = "missing argument to repetition operator";
const TRAILING_BACKSLASH: &str = "trailing backslash at end of expression";
const UNEXPECTED_PAREN: &str = "unexpected )";
const NESTING_DEPTH: &str = "expression nests too deeply";
const LARGE: &str = "expression too large";
const TOO_MANY_INSTS: &str = "expression compiles to more than 65536 instructions";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Error {
    code: &'static str,
    expr: String,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "error parsing regexp: {}: `{}`", self.code, self.expr)
    }
}

impl core::error::Error for Error {}

fn error<T>(code: &'static str, expr: &str) -> Result<T, Error> {
    Err(Error { code, expr: expr.to_string() })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pattern {
    pub start: u32,
    pub code: Vec<u32>,
    pub ranges: Vec<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct Regex {
    insts: Vec<Inst>,
    runes: Vec<i32>,
    start: u32,
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Alt,
    Empty(u8),
    Match,
    Fail,
    Nop,
    Rune {
        lo: u32,
        hi: u32,
        fold: bool,
    },
}

#[derive(Clone, Copy, Debug)]
struct Inst {
    op: Op,
    out: u32,
    arg: u32,
}

impl Regex {
    pub(crate) fn new(pattern: &str) -> Result<Regex, Error> {
        let mut p = Parser { flags: PERL, nodes: Vec::new(), stack: Vec::new(), whole: pattern, num_runes: 0, named: true };
        let root = p.parse()?;
        let mut c =
            Compiler { nodes: &p.nodes, insts: Vec::new(), runes: Vec::new(), classes: vec![(0, 0); p.nodes.len()] };
        c.inst(Op::Fail);
        let Some(f) = c.compile(root) else { return error(TOO_MANY_INSTS, pattern) };
        let m = c.inst(Op::Match).i;
        c.patch(f.out, m);
        if c.insts.len() > MAX_INSTS {
            return error(TOO_MANY_INSTS, pattern);
        }
        Ok(Regex { insts: c.insts, runes: c.runes, start: f.i })
    }

    #[cfg(test)]
    fn insts(&self) -> usize {
        self.insts.len()
    }

    pub(crate) fn encode(&self) -> Pattern {
        let mut code = Vec::with_capacity(2 * self.insts.len());
        let mut ranges = Vec::new();
        let mut sets = vec![0u32; self.runes.len()];
        for i in &self.insts {
            let (op, arg) = match i.op {
                Op::Fail => (m::FAIL, 0),
                Op::Match => (m::MATCH, 0),
                Op::Alt => (m::ALT, i.arg),
                Op::Empty(cond) => (m::EMPTY | u32::from(cond) << 4, 0),
                Op::Nop => (m::NOP, 0),
                Op::Rune { lo, hi, .. } if lo == hi => {
                    ranges.push(0);
                    (m::RUNE, ranges.len() as u32 - 1)
                }
                Op::Rune { lo, hi, fold } => {
                    if sets[lo as usize] == 0 {
                        let at = ranges.len();
                        sets[lo as usize] = at as u32 + 1;
                        match (fold, &self.runes[lo as usize..hi as usize]) {
                            (true, &[r]) => push_orbit(&mut ranges, r),
                            (false, &[r]) => ranges.extend([1, r as u32, r as u32]),
                            (_, rs) => {
                                ranges.push(rs.len() as u32 / 2);
                                ranges.extend(rs.iter().map(|&r| r as u32));
                            }
                        }
                        if ranges[at] > 1 {
                            let mut ascii = [0u32; 4];
                            for pair in ranges[at + 1..].as_chunks::<2>().0 {
                                for r in pair[0]..=pair[1].min(127) {
                                    ascii[r as usize / 32] |= 1 << (r % 32);
                                }
                            }
                            ranges.splice(at + 1..at + 1, ascii);
                        }
                    }
                    (m::RUNE, sets[lo as usize] - 1)
                }
            };
            code.extend([op | i.out << 16, arg]);
        }
        Pattern { start: self.start, code, ranges }
    }
}

fn push_orbit(ranges: &mut Vec<u32>, r: i32) {
    let mut orbit = [r; 4];
    let mut n = 1;
    let mut f = simple_fold(r);
    while f != r {
        assert!(n < 4, "a fold orbit is at most four runes");
        orbit[n] = f;
        n += 1;
        f = simple_fold(f);
    }
    orbit[..n].sort_unstable();
    let at = ranges.len();
    ranges.push(0);
    for &x in &orbit[..n] {
        let x = x as u32;
        if ranges.len() > at + 1 && ranges[ranges.len() - 1] + 1 == x {
            *ranges.last_mut().unwrap() = x;
        } else {
            ranges.extend([x, x]);
        }
    }
    ranges[at] = (ranges.len() - at - 1) as u32 / 2;
}

fn simple_fold(r: i32) -> i32 {
    match unicode::FOLD.binary_search_by_key(&r, |&(from, _)| from) {
        Ok(i) => unicode::FOLD[i].1,
        Err(_) => r,
    }
}

fn min_fold_rune(r: i32) -> i32 {
    let (mut m, r0) = (r, r);
    let mut r = simple_fold(r);
    while r != r0 {
        m = m.min(r);
        r = simple_fold(r);
    }
    m
}

#[derive(Clone, Default)]
struct Node {
    op: u8,
    flags: u16,
    sub: VecDeque<usize>,
    runes: Vec<i32>,
    min: i32,
    max: i32,
    capture: bool,
    height: u32,
    size: i64,
    copies: i32,
}

struct Parser<'a> {
    flags: u16,
    nodes: Vec<Node>,
    stack: Vec<usize>,
    whole: &'a str,
    num_runes: usize,
    /// Whether a `:]` may be ahead, so that a pattern without one is searched only once.
    named: bool,
}

fn next_rune(t: &str) -> (i32, &str) {
    match t.chars().next() {
        Some(c) => (c as i32, &t[c.len_utf8()..]),
        None => (0xfffd, t),
    }
}

fn byte(s: &str, i: usize) -> u8 {
    s.as_bytes().get(i).copied().unwrap_or(0)
}

fn unhex(c: i32) -> i32 {
    match u8::try_from(c).map(char::from) {
        Ok(c @ '0'..='9') => c as i32 - '0' as i32,
        Ok(c @ 'a'..='f') => c as i32 - 'a' as i32 + 10,
        Ok(c @ 'A'..='F') => c as i32 - 'A' as i32 + 10,
        _ => -1,
    }
}

fn is_alnum(c: i32) -> bool {
    u8::try_from(c).is_ok_and(|b| b.is_ascii_alphanumeric())
}

impl<'a> Parser<'a> {
    fn new_node(&mut self, op: u8) -> usize {
        self.nodes.push(Node { op, ..Node::default() });
        self.nodes.len() - 1
    }

    fn check_limits(&mut self, re: usize) -> Result<(), Error> {
        if self.num_runes > MAX_RUNES {
            return error(LARGE, self.whole);
        }
        self.nodes[re].height = 0;
        let mut work = vec![re];
        while let Some(&re) = work.last() {
            let n = &self.nodes[re];
            let known = work.len();
            work.extend(n.sub.iter().filter(|&&s| self.nodes[s].height == 0));
            if work.len() > known {
                continue;
            }
            work.pop();
            let (mut height, mut size, mut copies) = (0, 0, 1);
            for s in n.sub.iter().map(|&s| &self.nodes[s]) {
                (height, size, copies) = (height.max(s.height), size + s.size, copies.max(s.copies));
            }
            let (min, max) = (n.min as i64, n.max as i64);
            let size = match n.op {
                LITERAL => n.runes.len() as i64,
                CAPTURE | STAR => 2 + size,
                PLUS | QUEST => 1 + size,
                CONCAT => size,
                ALTERNATE => size + n.sub.len() as i64 - 1,
                REPEAT => match (min, max) {
                    (0, -1) => 2 + size,
                    (_, -1) => 1 + min * size,
                    _ => max * size + (max - min),
                },
                _ => 1,
            };
            copies = match (n.op, n.max) {
                (REPEAT, 0) => 1,
                (REPEAT, -1) => copies * n.min.max(1),
                (REPEAT, max) => copies * max,
                _ => copies,
            };
            let n = &mut self.nodes[re];
            (n.height, n.size, n.copies) = (height + 1, size.max(1), copies);
            if n.size > MAX_SIZE {
                return error(LARGE, self.whole);
            }
            if n.height > MAX_HEIGHT {
                return error(NESTING_DEPTH, self.whole);
            }
        }
        Ok(())
    }

    fn push(&mut self, re: usize) -> Result<Option<usize>, Error> {
        self.num_runes += self.nodes[re].runes.len();
        let n = &self.nodes[re];
        let r = &n.runes;
        if n.op == CHAR_CLASS && r.len() == 2 && r[0] == r[1] {
            if self.maybe_concat(r[0], self.flags & !FOLD_CASE) {
                return Ok(None);
            }
            let n = &mut self.nodes[re];
            (n.op, n.flags) = (LITERAL, self.flags & !FOLD_CASE);
            n.runes.truncate(1);
        } else if n.op == CHAR_CLASS
            && (r.len() == 4 && r[0] == r[1] && r[2] == r[3] && simple_fold(r[0]) == r[2] && simple_fold(r[2]) == r[0]
                || r.len() == 2 && r[0] + 1 == r[1] && simple_fold(r[0]) == r[1] && simple_fold(r[1]) == r[0])
        {
            if self.maybe_concat(r[0], self.flags | FOLD_CASE) {
                return Ok(None);
            }
            let n = &mut self.nodes[re];
            (n.op, n.flags) = (LITERAL, self.flags | FOLD_CASE);
            n.runes.truncate(1);
        } else {
            self.maybe_concat(-1, 0);
        }
        self.stack.push(re);
        self.check_limits(re)?;
        Ok(Some(re))
    }

    fn maybe_concat(&mut self, r: i32, flags: u16) -> bool {
        let n = self.stack.len();
        if n < 2 {
            return false;
        }
        let (re1, re2) = (self.stack[n - 1], self.stack[n - 2]);
        let (a, b) = (&self.nodes[re1], &self.nodes[re2]);
        if a.op != LITERAL || b.op != LITERAL || a.flags & FOLD_CASE != b.flags & FOLD_CASE {
            return false;
        }
        let runes = core::mem::take(&mut self.nodes[re1].runes);
        self.nodes[re2].runes.extend_from_slice(&runes);
        self.nodes[re2].height = 0;
        if r >= 0 {
            (self.nodes[re1].runes, self.nodes[re1].flags) = (vec![r], flags);
            return true;
        }
        self.stack.pop();
        false
    }

    fn literal(&mut self, mut r: i32) -> Result<(), Error> {
        let re = self.new_node(LITERAL);
        self.nodes[re].flags = self.flags;
        if self.flags & FOLD_CASE != 0 {
            r = min_fold_rune(r);
        }
        self.nodes[re].runes = vec![r];
        self.push(re).map(|_| ())
    }

    fn op(&mut self, op: u8) -> Result<Option<usize>, Error> {
        let re = self.new_node(op);
        self.nodes[re].flags = self.flags;
        self.push(re)
    }

    fn repeat(
        &mut self,
        op: u8,
        min: i32,
        max: i32,
        before: &'a str,
        mut after: &'a str,
        last_repeat: &'a str,
    ) -> Result<&'a str, Error> {
        let mut flags = self.flags;
        if after.starts_with('?') {
            after = &after[1..];
            flags ^= NON_GREEDY;
        }
        if !last_repeat.is_empty() {
            return error(INVALID_REPEAT_OP, &last_repeat[..last_repeat.len() - after.len()]);
        }
        let operand = &before[..before.len() - after.len()];
        let Some(&sub) = self.stack.last() else { return error(MISSING_REPEAT_ARGUMENT, operand) };
        if self.nodes[sub].op >= PSEUDO {
            return error(MISSING_REPEAT_ARGUMENT, operand);
        }
        let re = self.new_node(op);
        let n = &mut self.nodes[re];
        (n.min, n.max, n.flags, n.sub) = (min, max, flags, [sub].into());
        *self.stack.last_mut().expect("an operand") = re;
        self.check_limits(re)?;
        if op == REPEAT && (min >= 2 || max >= 2) && self.nodes[re].copies > MAX_COPIES {
            return error(INVALID_REPEAT_SIZE, operand);
        }
        Ok(after)
    }

    fn take_operands(&mut self) -> Vec<usize> {
        let mut i = self.stack.len();
        while i > 0 && self.nodes[self.stack[i - 1]].op < PSEUDO {
            i -= 1;
        }
        self.stack.split_off(i)
    }

    fn concat(&mut self) -> Result<(), Error> {
        self.maybe_concat(-1, 0);
        let subs = self.take_operands();
        let re = match subs.is_empty() {
            true => self.new_node(EMPTY_MATCH),
            false => self.collapse(subs, CONCAT),
        };
        self.push(re).map(|_| ())
    }

    fn alternate(&mut self) -> Result<(), Error> {
        let subs = self.take_operands();
        self.clean_alt(*subs.last().expect("a concatenation"));
        let re = self.collapse(subs, ALTERNATE);
        self.push(re).map(|_| ())
    }

    fn clean_alt(&mut self, re: usize) {
        let n = &mut self.nodes[re];
        if n.op != CHAR_CLASS {
            return;
        }
        clean_class(&mut n.runes);
        if n.runes == [0, MAX_RUNE] {
            (n.runes, n.op) = (Vec::new(), ANY_CHAR);
        } else if n.runes == [0, '\n' as i32 - 1, '\n' as i32 + 1, MAX_RUNE] {
            (n.runes, n.op) = (Vec::new(), ANY_CHAR_NOT_NL);
        }
    }

    fn collapse(&mut self, subs: Vec<usize>, op: u8) -> usize {
        if subs.len() == 1 {
            return subs[0];
        }
        let root = self.flatten(subs, op);
        let mut work = Vec::from_iter((op == ALTERNATE).then_some(root));
        while let Some(re) = work.pop() {
            self.factor(re, &mut work);
        }
        root
    }

    fn flatten(&mut self, subs: Vec<usize>, op: u8) -> usize {
        let mut out = VecDeque::with_capacity(subs.len());
        for s in subs {
            match self.nodes[s].op == op {
                true => out.append(&mut self.nodes[s].sub),
                false => out.push_back(s),
            }
        }
        let re = self.new_node(op);
        self.nodes[re].sub = out;
        re
    }

    fn prefixed(&mut self, prefix: usize, subs: &[usize], work: &mut Vec<usize>) -> usize {
        let suffix = self.flatten(subs.to_vec(), ALTERNATE);
        work.push(suffix);
        let re = self.new_node(CONCAT);
        self.nodes[re].sub = [prefix, suffix].into();
        re
    }

    fn factor(&mut self, re: usize, work: &mut Vec<usize>) {
        let mut sub = Vec::from(core::mem::take(&mut self.nodes[re].sub));

        let (mut s, mut sflags, mut start, mut out) = (Vec::new(), 0, 0, Vec::new());
        for i in 0..=sub.len() {
            let (mut is, mut iflags) = (Vec::new(), 0);
            if i < sub.len() {
                (is, iflags) = self.leading_string(sub[i]);
                if iflags == sflags {
                    let same = s.iter().zip(&is).take_while(|(a, b)| a == b).count();
                    if same > 0 {
                        s.truncate(same);
                        continue;
                    }
                }
            }
            if i == start + 1 {
                out.push(sub[start]);
            } else if i > start + 1 {
                let prefix = self.new_node(LITERAL);
                (self.nodes[prefix].flags, self.nodes[prefix].runes) = (sflags, s.clone());
                for x in &mut sub[start..i] {
                    *x = self.remove_leading_string(*x, s.len());
                }
                out.push(self.prefixed(prefix, &sub[start..i], work));
            }
            (start, s, sflags) = (i, is, iflags);
        }
        sub = out;

        let (mut start, mut out, mut first) = (0, Vec::new(), None);
        for i in 0..=sub.len() {
            let mut ifirst = None;
            if i < sub.len() {
                ifirst = self.leading_regexp(sub[i]);
                if let (Some(f), Some(fi)) = (first, ifirst) {
                    let n = &self.nodes[f];
                    let class =
                        self.is_char_class(f) || n.op == REPEAT && n.min == n.max && self.is_char_class(n.sub[0]);
                    if class && self.equal(f, fi) {
                        continue;
                    }
                }
            }
            if i == start + 1 {
                out.push(sub[start]);
            } else if i > start + 1 {
                let prefix = first.expect("a leading regexp");
                for x in &mut sub[start..i] {
                    *x = self.remove_leading_regexp(*x);
                }
                out.push(self.prefixed(prefix, &sub[start..i], work));
            }
            (start, first) = (i, ifirst);
        }
        sub = out;

        let (mut start, mut out) = (0, Vec::new());
        for i in 0..=sub.len() {
            if i < sub.len() && self.is_char_class(sub[i]) {
                continue;
            }
            if i == start + 1 {
                out.push(sub[start]);
            } else if i > start + 1 {
                let mut max = start;
                for j in start + 1..i {
                    let (m, n) = (&self.nodes[sub[max]], &self.nodes[sub[j]]);
                    if m.op < n.op || m.op == n.op && m.runes.len() < n.runes.len() {
                        max = j;
                    }
                }
                sub.swap(start, max);
                for j in start + 1..i {
                    self.merge_char_class(sub[start], sub[j]);
                }
                self.clean_alt(sub[start]);
                out.push(sub[start]);
            }
            if i < sub.len() {
                out.push(sub[i]);
            }
            start = i + 1;
        }
        sub = out;

        let mut out = Vec::with_capacity(sub.len());
        for i in 0..sub.len() {
            if i + 1 < sub.len() && self.nodes[sub[i]].op == EMPTY_MATCH && self.nodes[sub[i + 1]].op == EMPTY_MATCH {
                continue;
            }
            out.push(sub[i]);
        }
        match out[..] {
            [one] => self.nodes[re] = core::mem::take(&mut self.nodes[one]),
            _ => self.nodes[re].sub = out.into(),
        }
    }

    fn leading_string(&self, mut re: usize) -> (Vec<i32>, u16) {
        if self.nodes[re].op == CONCAT {
            re = self.nodes[re].sub[0];
        }
        let n = &self.nodes[re];
        match n.op {
            LITERAL => (n.runes.clone(), n.flags & FOLD_CASE),
            _ => (Vec::new(), 0),
        }
    }

    fn remove_leading_string(&mut self, re: usize, k: usize) -> usize {
        let concat = self.nodes[re].op == CONCAT;
        let first = if concat { self.nodes[re].sub[0] } else { re };
        self.nodes[re].height = 0;
        let n = &mut self.nodes[first];
        n.runes.drain(..k);
        n.height = 0;
        if !n.runes.is_empty() {
            return re;
        }
        n.op = EMPTY_MATCH;
        if concat { self.remove_first(re) } else { re }
    }

    fn remove_first(&mut self, re: usize) -> usize {
        let n = &mut self.nodes[re];
        n.height = 0;
        n.sub.pop_front();
        if n.sub.len() == 1 { n.sub[0] } else { re }
    }

    fn leading_regexp(&self, re: usize) -> Option<usize> {
        let n = &self.nodes[re];
        match n.op {
            EMPTY_MATCH => None,
            CONCAT => Some(n.sub[0]).filter(|&s| self.nodes[s].op != EMPTY_MATCH),
            _ => Some(re),
        }
    }

    fn remove_leading_regexp(&mut self, re: usize) -> usize {
        match self.nodes[re].op {
            CONCAT => self.remove_first(re),
            _ => self.new_node(EMPTY_MATCH),
        }
    }

    fn is_char_class(&self, re: usize) -> bool {
        let n = &self.nodes[re];
        n.op == LITERAL && n.runes.len() == 1 || matches!(n.op, CHAR_CLASS | ANY_CHAR_NOT_NL | ANY_CHAR)
    }

    fn equal(&self, mut x: usize, mut y: usize) -> bool {
        loop {
            let (a, b) = (&self.nodes[x], &self.nodes[y]);
            if a.op != b.op {
                return false;
            }
            let same = |flag| a.flags & flag == b.flags & flag;
            match a.op {
                LITERAL | CHAR_CLASS => return same(FOLD_CASE) && a.runes == b.runes,
                REPEAT if !same(NON_GREEDY) || (a.min, a.max) != (b.min, b.max) => return false,
                REPEAT => (x, y) = (a.sub[0], b.sub[0]),
                _ => return true,
            }
        }
    }

    fn merge_char_class(&mut self, dst: usize, src: usize) {
        let s = self.nodes[src].clone();
        let d = &mut self.nodes[dst];
        match d.op {
            ANY_CHAR_NOT_NL if match_rune(&s, '\n' as i32) => d.op = ANY_CHAR,
            CHAR_CLASS if s.op == LITERAL => append_literal(&mut d.runes, s.runes[0], s.flags),
            CHAR_CLASS => append_class(&mut d.runes, &s.runes),
            LITERAL if s.runes[0] == d.runes[0] && s.flags == d.flags => {}
            LITERAL => {
                let (r0, f) = (d.runes[0], d.flags);
                d.op = CHAR_CLASS;
                d.runes.clear();
                append_literal(&mut d.runes, r0, f);
                append_literal(&mut d.runes, s.runes[0], s.flags);
            }
            _ => {}
        }
    }

    fn swap_vertical_bar(&mut self) -> bool {
        let n = self.stack.len();
        if n >= 3
            && self.nodes[self.stack[n - 2]].op == VERTICAL_BAR
            && self.is_char_class(self.stack[n - 1])
            && self.is_char_class(self.stack[n - 3])
        {
            let (mut re1, mut re3) = (self.stack[n - 1], self.stack[n - 3]);
            if self.nodes[re1].op > self.nodes[re3].op {
                (re1, re3) = (re3, re1);
                self.stack[n - 3] = re3;
            }
            self.merge_char_class(re3, re1);
            self.stack.truncate(n - 1);
            return true;
        }
        if n >= 2 && self.nodes[self.stack[n - 2]].op == VERTICAL_BAR {
            if n >= 3 {
                self.clean_alt(self.stack[n - 3]);
            }
            self.stack.swap(n - 2, n - 1);
            return true;
        }
        false
    }

    fn parse_vertical_bar(&mut self) -> Result<(), Error> {
        self.concat()?;
        if !self.swap_vertical_bar() {
            self.op(VERTICAL_BAR)?;
        }
        Ok(())
    }

    fn parse_right_paren(&mut self) -> Result<(), Error> {
        self.concat()?;
        if self.swap_vertical_bar() {
            self.stack.pop();
        }
        self.alternate()?;
        let n = self.stack.len();
        if n < 2 {
            return error(UNEXPECTED_PAREN, self.whole);
        }
        let (re1, re2) = (self.stack[n - 1], self.stack[n - 2]);
        self.stack.truncate(n - 2);
        if self.nodes[re2].op != LEFT_PAREN {
            return error(UNEXPECTED_PAREN, self.whole);
        }
        self.flags = self.nodes[re2].flags;
        if !self.nodes[re2].capture {
            return self.push(re1).map(|_| ());
        }
        (self.nodes[re2].op, self.nodes[re2].sub) = (CAPTURE, [re1].into());
        self.push(re2).map(|_| ())
    }

    fn parse(&mut self) -> Result<usize, Error> {
        let s = self.whole;
        let (mut t, mut last_repeat) = (s, "");
        while !t.is_empty() {
            let mut repeat = "";
            match t.as_bytes()[0] {
                b'(' if byte(t, 1) == b'?' => t = self.parse_perl_flags(t)?,
                b'(' => {
                    let re = self.op(LEFT_PAREN)?.expect("a paren");
                    self.nodes[re].capture = true;
                    t = &t[1..];
                }
                b'|' => {
                    self.parse_vertical_bar()?;
                    t = &t[1..];
                }
                b')' => {
                    self.parse_right_paren()?;
                    t = &t[1..];
                }
                b'^' => {
                    self.op(if self.flags & ONE_LINE != 0 { BEGIN_TEXT } else { BEGIN_LINE })?;
                    t = &t[1..];
                }
                b'$' => {
                    self.op(if self.flags & ONE_LINE != 0 { END_TEXT } else { END_LINE })?;
                    t = &t[1..];
                }
                b'.' => {
                    self.op(if self.flags & DOT_NL != 0 { ANY_CHAR } else { ANY_CHAR_NOT_NL })?;
                    t = &t[1..];
                }
                b'[' => t = self.parse_class(t)?,
                c @ (b'*' | b'+' | b'?') => {
                    let op = match c {
                        b'*' => STAR,
                        b'+' => PLUS,
                        _ => QUEST,
                    };
                    let before = t;
                    t = self.repeat(op, 0, 0, before, &t[1..], last_repeat)?;
                    repeat = before;
                }
                b'{' => {
                    let before = t;
                    match parse_repeat(t) {
                        None => {
                            self.literal('{' as i32)?;
                            t = &t[1..];
                        }
                        Some((min, max, after)) => {
                            if !(0..=1000).contains(&min) || max > 1000 || max >= 0 && min > max {
                                return error(INVALID_REPEAT_SIZE, &before[..before.len() - after.len()]);
                            }
                            t = self.repeat(REPEAT, min, max, before, after, last_repeat)?;
                            repeat = before;
                        }
                    }
                }
                b'\\' => t = self.parse_backslash(t)?,
                _ => {
                    let (c, rest) = next_rune(t);
                    self.literal(c)?;
                    t = rest;
                }
            }
            last_repeat = repeat;
        }
        self.concat()?;
        if self.swap_vertical_bar() {
            self.stack.pop();
        }
        self.alternate()?;
        if self.stack.len() != 1 {
            return error(MISSING_PAREN, s);
        }
        Ok(self.stack[0])
    }

    fn parse_backslash(&mut self, t: &'a str) -> Result<&'a str, Error> {
        let op = match byte(t, 1) {
            b'A' => BEGIN_TEXT,
            b'b' => WORD_BOUNDARY,
            b'B' => NO_WORD_BOUNDARY,
            b'z' => END_TEXT,
            b'C' => return error(INVALID_ESCAPE, &t[..2]),
            b'Q' => {
                let rest = &t[2..];
                let (lit, after) = rest.split_once("\\E").unwrap_or((rest, ""));
                for c in lit.chars() {
                    self.literal(c as i32)?;
                }
                return Ok(after);
            }
            _ => 0,
        };
        if op != 0 {
            self.op(op)?;
            return Ok(&t[2..]);
        }
        let mut class = Vec::new();
        let mut rest = self.parse_unicode_class(t, &mut class)?;
        if rest.is_none() {
            rest = self.parse_perl_class_escape(t, &mut class);
        }
        if let Some(rest) = rest {
            let re = self.new_node(CHAR_CLASS);
            (self.nodes[re].flags, self.nodes[re].runes) = (self.flags, class);
            self.push(re)?;
            return Ok(rest);
        }
        let (c, rest) = parse_escape(t)?;
        self.literal(c)?;
        Ok(rest)
    }

    fn parse_perl_flags(&mut self, s: &'a str) -> Result<&'a str, Error> {
        let t = s;
        let with_p = t.len() > 4 && byte(t, 2) == b'P' && byte(t, 3) == b'<';
        let with_name = t.len() > 3 && byte(t, 2) == b'<';
        if with_p || with_name {
            let start = if with_name { 3 } else { 4 };
            let Some(end) = t.find('>') else { return error(INVALID_NAMED_CAPTURE, s) };
            let (capture, name) = (&t[..end + 1], &t[start..end]);
            if name.is_empty() || !name.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric()) {
                return error(INVALID_NAMED_CAPTURE, capture);
            }
            let re = self.op(LEFT_PAREN)?.expect("a paren");
            self.nodes[re].capture = true;
            return Ok(&t[end + 1..]);
        }
        let mut t = &t[2..];
        let (mut flags, mut negated, mut saw_flag) = (self.flags, false, false);
        while !t.is_empty() {
            let (c, rest) = next_rune(t);
            t = rest;
            match char::from_u32(c as u32).unwrap_or('\0') {
                'i' => (flags, saw_flag) = (flags | FOLD_CASE, true),
                'm' => (flags, saw_flag) = (flags & !ONE_LINE, true),
                's' => (flags, saw_flag) = (flags | DOT_NL, true),
                'U' => (flags, saw_flag) = (flags | NON_GREEDY, true),
                '-' if !negated => (negated, flags, saw_flag) = (true, !flags, false),
                c @ (':' | ')') if !negated || saw_flag => {
                    if negated {
                        flags = !flags;
                    }
                    if c == ':' {
                        self.op(LEFT_PAREN)?;
                    }
                    self.flags = flags;
                    return Ok(t);
                }
                _ => break,
            }
        }
        error(INVALID_PERL_OP, &s[..s.len() - t.len()])
    }

    fn parse_perl_class_escape(&self, s: &'a str, r: &mut Vec<i32>) -> Option<&'a str> {
        let (sign, class) = perl_group(s.as_bytes().get(..2)?)?;
        self.append_group(r, sign, class);
        Some(&s[2..])
    }

    fn parse_named_class(&mut self, s: &'a str, r: &mut Vec<i32>) -> Result<Option<&'a str>, Error> {
        if !self.named || !s.starts_with("[:") {
            return Ok(None);
        }
        let Some(i) = s[2..].find(":]") else {
            self.named = false;
            return Ok(None);
        };
        let (name, rest) = s.split_at(i + 4);
        let Some((sign, class)) = posix_group(name) else { return error(INVALID_CHAR_RANGE, name) };
        self.append_group(r, sign, class);
        Ok(Some(rest))
    }

    fn append_group(&self, r: &mut Vec<i32>, sign: i32, class: &[i32]) {
        let mut tmp = Vec::new();
        let class = match self.flags & FOLD_CASE {
            0 => class,
            _ => {
                tmp.extend_from_slice(class);
                fold_class(&mut tmp);
                &tmp
            }
        };
        match sign {
            -1 => append_negated_class(r, class),
            _ => append_class(r, class),
        }
    }

    fn parse_unicode_class(&self, s: &'a str, r: &mut Vec<i32>) -> Result<Option<&'a str>, Error> {
        if byte(s, 0) != b'\\' || !matches!(byte(s, 1), b'p' | b'P') {
            return Ok(None);
        }
        let mut sign = if byte(s, 1) == b'P' { -1 } else { 1 };
        let (c, mut t) = next_rune(&s[2..]);
        let (seq, mut name);
        if c != '{' as i32 {
            seq = &s[..s.len() - t.len()];
            name = &seq[2..];
        } else {
            let Some(end) = s.find('}') else { return error(INVALID_CHAR_RANGE, s) };
            (seq, t, name) = (&s[..end + 1], &s[end + 1..], &s[3..end]);
        }
        if let Some(n) = name.strip_prefix('^') {
            (sign, name) = (-sign, n);
        }
        let Some((tab, fold, tsign)) = unicode_table(name) else { return error(INVALID_CHAR_RANGE, seq) };
        sign *= tsign;
        let mut tmp = Vec::new();
        let class = match (self.flags & FOLD_CASE, fold.is_empty()) {
            (0, _) | (_, true) => tab,
            _ => {
                append_class(&mut tmp, tab);
                append_class(&mut tmp, fold);
                clean_class(&mut tmp);
                &tmp
            }
        };
        match sign {
            -1 => append_negated_class(r, class),
            _ => append_class(r, class),
        }
        Ok(Some(t))
    }

    fn parse_class(&mut self, s: &'a str) -> Result<&'a str, Error> {
        let mut t = &s[1..];
        let re = self.new_node(CHAR_CLASS);
        self.nodes[re].flags = self.flags;
        let mut class = Vec::new();
        let negated = t.starts_with('^');
        if negated {
            t = &t[1..];
        }
        let mut first = true;
        let mut merge_at = MERGE_LEN;
        while t.is_empty() || byte(t, 0) != b']' || first {
            first = false;
            if class.len() > merge_at {
                clean_class(&mut class);
                merge_at = MERGE_LEN.max(2 * class.len());
            }
            if t.len() > 2
                && let Some(rest) = self.parse_named_class(t, &mut class)?
            {
                t = rest;
                continue;
            }
            if let Some(rest) = self.parse_unicode_class(t, &mut class)? {
                t = rest;
                continue;
            }
            if let Some(rest) = self.parse_perl_class_escape(t, &mut class) {
                t = rest;
                continue;
            }
            let rng = t;
            let lo;
            (lo, t) = parse_class_char(t, s)?;
            let mut hi = lo;
            if t.len() >= 2 && byte(t, 0) == b'-' && byte(t, 1) != b']' {
                (hi, t) = parse_class_char(&t[1..], s)?;
                if hi < lo {
                    return error(INVALID_CHAR_RANGE, &rng[..rng.len() - t.len()]);
                }
            }
            append_range(&mut class, lo, hi);
        }
        match self.flags & FOLD_CASE {
            0 => clean_class(&mut class),
            _ => fold_class(&mut class),
        }
        if negated {
            negate_class(&mut class);
        }
        self.nodes[re].runes = class;
        self.push(re)?;
        Ok(&t[1..])
    }
}

fn parse_repeat(s: &str) -> Option<(i32, i32, &str)> {
    let s = s.strip_prefix('{')?;
    let (mut min, s) = parse_int(s)?;
    let (max, s) = match s.strip_prefix(',') {
        None => (min, s),
        Some(s) if s.starts_with('}') => (-1, s),
        Some(s) => {
            let (max, s) = parse_int(s)?;
            if max < 0 {
                min = -1;
            }
            (max, s)
        }
    };
    Some((min, max, s.strip_prefix('}')?))
}

fn parse_int(s: &str) -> Option<(i32, &str)> {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits >= 2 && byte(s, 0) == b'0' {
        return None;
    }
    let mut n: i32 = 0;
    for &b in &s.as_bytes()[..digits] {
        if n >= 100_000_000 {
            n = -1;
            break;
        }
        n = n * 10 + (b - b'0') as i32;
    }
    Some((n, &s[digits..]))
}

fn parse_escape(s: &str) -> Result<(i32, &str), Error> {
    let t = &s[1..];
    if t.is_empty() {
        return error(TRAILING_BACKSLASH, "");
    }
    let (c, mut t) = next_rune(t);
    let octal = |t: &str| (b'0'..=b'7').contains(&byte(t, 0));
    match char::from_u32(c as u32).unwrap_or('\u{fffd}') {
        c @ '0'..='7' if c == '0' || octal(t) => {
            let mut r = c as i32 - '0' as i32;
            for _ in 1..3 {
                if !octal(t) {
                    break;
                }
                r = r * 8 + (byte(t, 0) - b'0') as i32;
                t = &t[1..];
            }
            return Ok((r, t));
        }
        'x' if !t.is_empty() => {
            let c;
            (c, t) = next_rune(t);
            if c == '{' as i32 {
                let (mut r, mut nhex) = (0, 0);
                loop {
                    if t.is_empty() {
                        return error(INVALID_ESCAPE, &s[..s.len() - t.len()]);
                    }
                    let c;
                    (c, t) = next_rune(t);
                    if c == '}' as i32 {
                        break;
                    }
                    let v = unhex(c);
                    if v < 0 {
                        return error(INVALID_ESCAPE, &s[..s.len() - t.len()]);
                    }
                    r = r * 16 + v;
                    if r > MAX_RUNE {
                        return error(INVALID_ESCAPE, &s[..s.len() - t.len()]);
                    }
                    nhex += 1;
                }
                if nhex > 0 {
                    return Ok((r, t));
                }
            } else {
                let x = unhex(c);
                let y;
                (y, t) = next_rune(t);
                let y = unhex(y);
                if x >= 0 && y >= 0 {
                    return Ok((x * 16 + y, t));
                }
            }
        }
        'a' => return Ok((7, t)),
        'f' => return Ok((12, t)),
        'n' => return Ok((10, t)),
        'r' => return Ok((13, t)),
        't' => return Ok((9, t)),
        'v' => return Ok((11, t)),
        _ if c < 0x80 && !is_alnum(c) => return Ok((c, t)),
        _ => {}
    }
    error(INVALID_ESCAPE, &s[..s.len() - t.len()])
}

fn parse_class_char<'s>(s: &'s str, whole: &str) -> Result<(i32, &'s str), Error> {
    match byte(s, 0) {
        _ if s.is_empty() => error(MISSING_BRACKET, whole),
        b'\\' => parse_escape(s),
        _ => Ok(next_rune(s)),
    }
}

fn perl_group(name: &[u8]) -> Option<(i32, &'static [i32])> {
    const D: &[i32] = &[0x30, 0x39];
    const S: &[i32] = &[0x9, 0xa, 0xc, 0xd, 0x20, 0x20];
    const W: &[i32] = &[0x30, 0x39, 0x41, 0x5a, 0x5f, 0x5f, 0x61, 0x7a];
    Some(match name {
        b"\\d" => (1, D),
        b"\\D" => (-1, D),
        b"\\s" => (1, S),
        b"\\S" => (-1, S),
        b"\\w" => (1, W),
        b"\\W" => (-1, W),
        _ => return None,
    })
}

fn posix_group(name: &str) -> Option<(i32, &'static [i32])> {
    let (sign, name) = match name.strip_prefix("[:^") {
        Some(n) => (-1, n),
        None => (1, name.strip_prefix("[:")?),
    };
    let class: &[i32] = match name {
        "alnum:]" => &[0x30, 0x39, 0x41, 0x5a, 0x61, 0x7a],
        "alpha:]" => &[0x41, 0x5a, 0x61, 0x7a],
        "ascii:]" => &[0x0, 0x7f],
        "blank:]" => &[0x9, 0x9, 0x20, 0x20],
        "cntrl:]" => &[0x0, 0x1f, 0x7f, 0x7f],
        "digit:]" => &[0x30, 0x39],
        "graph:]" => &[0x21, 0x7e],
        "lower:]" => &[0x61, 0x7a],
        "print:]" => &[0x20, 0x7e],
        "punct:]" => &[0x21, 0x2f, 0x3a, 0x40, 0x5b, 0x60, 0x7b, 0x7e],
        "space:]" => &[0x9, 0xd, 0x20, 0x20],
        "upper:]" => &[0x41, 0x5a],
        "word:]" => &[0x30, 0x39, 0x41, 0x5a, 0x5f, 0x5f, 0x61, 0x7a],
        "xdigit:]" => &[0x30, 0x39, 0x41, 0x46, 0x61, 0x66],
        _ => return None,
    };
    Some((sign, class))
}

fn canonical_name(name: &str) -> String {
    let mut out = Vec::with_capacity(name.len());
    let mut first = true;
    for c in name.bytes() {
        match c {
            b'_' | b'-' | b' ' => {}
            _ if first => {
                first = false;
                out.push(c.to_ascii_uppercase());
            }
            _ => out.push(c.to_ascii_lowercase()),
        }
    }
    String::from_utf8(out).expect("ASCII bytes removed from UTF-8")
}

type Table = (&'static [i32], &'static [i32], i32);

fn unicode_table(name: &str) -> Option<Table> {
    const ANY: &[i32] = &[0, MAX_RUNE];
    const ASCII: &[i32] = &[0, 0x7f];
    const ASCII_FOLD: &[i32] = &[0, 0x7f, 0x17f, 0x17f, 0x212a, 0x212a];
    let find = |tabs: &'static [(&str, &[i32], &[i32])], key: &str| {
        tabs.iter().find(|t| t.0 == key).map(|&(_, t, f)| (t, f, 1))
    };
    let name = canonical_name(name);
    match name.as_str() {
        "Any" => return Some((ANY, ANY, 1)),
        "Assigned" => return find(unicode::CATEGORIES, "Cn").map(|(t, _, _)| (t, t, -1)),
        "Ascii" => return Some((ASCII, ASCII_FOLD, 1)),
        "Lc" => return find(unicode::CATEGORIES, "LC"),
        _ => {}
    }
    find(unicode::CATEGORIES, &name)
        .or_else(|| find(unicode::SCRIPTS, &name))
        .or_else(|| {
            let (_, actual) = unicode::CATEGORY_ALIASES.iter().find(|a| canonical_name(a.0) == name)?;
            find(unicode::CATEGORIES, actual)
        })
        .or_else(|| {
            let s = unicode::SCRIPTS.iter().find(|s| canonical_name(s.0) == name)?;
            find(unicode::SCRIPTS, s.0)
        })
}

fn match_rune(re: &Node, r: i32) -> bool {
    match re.op {
        LITERAL => re.runes.len() == 1 && re.runes[0] == r,
        CHAR_CLASS => re.runes.as_chunks::<2>().0.iter().any(|p| p[0] <= r && r <= p[1]),
        ANY_CHAR_NOT_NL => r != '\n' as i32,
        ANY_CHAR => true,
        _ => false,
    }
}

fn clean_class(r: &mut Vec<i32>) {
    let mut pairs: Vec<(i32, i32)> = r.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect();
    pairs.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    r.clear();
    for (lo, hi) in pairs {
        match r.last_mut() {
            Some(last) if lo <= *last + 1 => *last = (*last).max(hi),
            _ => r.extend([lo, hi]),
        }
    }
}

fn fold_class(r: &mut Vec<i32>) {
    clean_class(r);
    let at = |x| unicode::FOLD.partition_point(|&(from, _)| from < x);
    let n = r.len();
    for i in (0..n).step_by(2) {
        for &(c, mut f) in &unicode::FOLD[at(r[i])..at(r[i + 1] + 1)] {
            while f != c {
                let pairs = r[..n].as_chunks::<2>().0;
                if pairs.get(pairs.partition_point(|p| p[1] < f)).is_none_or(|p| f < p[0]) {
                    r.extend([f, f]);
                }
                f = simple_fold(f);
            }
        }
    }
    clean_class(r);
}

fn append_literal(r: &mut Vec<i32>, x: i32, flags: u16) {
    append_range(r, x, x);
    let mut f = if flags & FOLD_CASE != 0 { simple_fold(x) } else { x };
    while f != x {
        append_range(r, f, f);
        f = simple_fold(f);
    }
}

fn append_range(r: &mut Vec<i32>, lo: i32, hi: i32) {
    let n = r.len();
    for i in [2, 4] {
        if n >= i {
            let (rlo, rhi) = (r[n - i], r[n - i + 1]);
            if lo <= rhi + 1 && rlo <= hi + 1 {
                r[n - i] = rlo.min(lo);
                r[n - i + 1] = rhi.max(hi);
                return;
            }
        }
    }
    r.extend([lo, hi]);
}

fn append_class(r: &mut Vec<i32>, x: &[i32]) {
    for p in x.as_chunks::<2>().0 {
        append_range(r, p[0], p[1]);
    }
}

fn append_negated_class(r: &mut Vec<i32>, x: &[i32]) {
    let mut next = 0;
    for p in x.as_chunks::<2>().0 {
        if next < p[0] {
            append_range(r, next, p[0] - 1);
        }
        next = p[1] + 1;
    }
    if next <= MAX_RUNE {
        append_range(r, next, MAX_RUNE);
    }
}

fn negate_class(r: &mut Vec<i32>) {
    let x = core::mem::take(r);
    let mut next = 0;
    for p in x.as_chunks::<2>().0 {
        if next < p[0] {
            r.extend([next, p[0] - 1]);
        }
        next = p[1] + 1;
    }
    if next <= MAX_RUNE {
        r.extend([next, MAX_RUNE]);
    }
}

#[derive(Clone, Copy)]
struct Frag {
    i: u32,
    out: (u32, u32),
    nullable: bool,
    simple: (u8, bool),
}

#[derive(Clone, Copy)]
enum Step {
    Node(usize),
    Nop,
    Cat,
    CatReverse,
    Alt,
    Repetition(u8, bool),
}

struct Compiler<'n> {
    nodes: &'n [Node],
    insts: Vec<Inst>,
    runes: Vec<i32>,
    classes: Vec<(u32, u32)>,
}

impl Compiler<'_> {
    fn inst(&mut self, op: Op) -> Frag {
        self.insts.push(Inst { op, out: 0, arg: 0 });
        let i = self.insts.len() as u32 - 1;
        Frag { i, out: (i << 1, i << 1), nullable: true, simple: (OTHER, false) }
    }

    fn patch(&mut self, l: (u32, u32), val: u32) {
        let mut head = l.0;
        while head != 0 {
            let i = &mut self.insts[(head >> 1) as usize];
            let slot = if head & 1 == 0 { &mut i.out } else { &mut i.arg };
            head = *slot;
            *slot = val;
        }
    }

    fn append(&mut self, l1: (u32, u32), l2: (u32, u32)) -> (u32, u32) {
        if l1.0 == 0 {
            return l2;
        }
        if l2.0 == 0 {
            return l1;
        }
        let i = &mut self.insts[(l1.1 >> 1) as usize];
        *(if l1.1 & 1 == 0 { &mut i.out } else { &mut i.arg }) = l2.0;
        (l1.0, l2.1)
    }

    fn compile(&mut self, root: usize) -> Option<Frag> {
        let mut work = vec![Step::Node(root)];
        let mut frags: Vec<Frag> = Vec::new();
        while let Some(step) = work.pop() {
            if self.insts.len() > MAX_INSTS {
                return None;
            }
            let mut pop = || frags.pop().expect("a fragment");
            let f = match step {
                Step::Node(re) => match self.node(re, &mut work) {
                    Some(f) => f,
                    None => continue,
                },
                Step::Nop => self.inst(Op::Nop),
                Step::Cat => {
                    let (g, f) = (pop(), pop());
                    self.cat(f, g)
                }
                Step::CatReverse => {
                    let (f, g) = (pop(), pop());
                    self.cat(f, g)
                }
                Step::Alt => {
                    let (g, f) = (pop(), pop());
                    self.alt(f, g)
                }
                Step::Repetition(op, greedy) => {
                    let f = pop();
                    match f.simple.0 == EMPTY_MATCH || f.simple == (op, greedy) {
                        true => f,
                        false => self.repetition(op, f, greedy),
                    }
                }
            };
            frags.push(f);
        }
        frags.pop()
    }

    fn node(&mut self, re: usize, work: &mut Vec<Step>) -> Option<Frag> {
        use Step::{Alt, Cat, CatReverse, Node, Nop, Repetition};
        let n = &self.nodes[re];
        let greedy = n.flags & NON_GREEDY == 0;
        let start = work.len();
        let sub = |i: usize| Node(n.sub[i]);
        match n.op {
            CAPTURE => work.extend([Nop, sub(0), Cat, Nop, Cat]),
            STAR | PLUS | QUEST => work.extend([sub(0), Repetition(n.op, greedy)]),
            CONCAT | ALTERNATE => {
                work.push(sub(0));
                let join = if n.op == CONCAT { Cat } else { Alt };
                work.extend((1..n.sub.len()).flat_map(|i| [sub(i), join]));
            }
            REPEAT => match (n.min, n.max) {
                (0, 0) => return Some(Frag { simple: (EMPTY_MATCH, false), ..self.inst(Op::Nop) }),
                (0, -1) => work.extend([sub(0), Repetition(STAR, greedy)]),
                (min, max) => {
                    let copies = if max == -1 { min - 1 } else { min };
                    let mut tail = Vec::new();
                    if max == -1 {
                        tail.extend([sub(0), Repetition(PLUS, greedy)]);
                    } else if max > min {
                        tail.extend([sub(0), Repetition(QUEST, greedy)]);
                        let nested = [sub(0), CatReverse, Repetition(QUEST, greedy)];
                        tail.extend((min + 1..max).flat_map(|_| nested));
                    }
                    if copies > 0 {
                        work.push(sub(0));
                        work.extend((1..copies).flat_map(|_| [sub(0), Cat]));
                        if !tail.is_empty() {
                            tail.push(Cat);
                        }
                    }
                    work.append(&mut tail);
                }
            },
            _ => return Some(self.leaf(re)),
        }
        work[start..].reverse();
        None
    }

    fn leaf(&mut self, re: usize) -> Frag {
        let n = &self.nodes[re];
        match n.op {
            EMPTY_MATCH => Frag { simple: (EMPTY_MATCH, false), ..self.inst(Op::Nop) },
            LITERAL => {
                let mut f = self.rune(&n.runes[..1], n.flags);
                for r in n.runes[1..].chunks(1) {
                    let g = self.rune(r, n.flags);
                    f = self.cat(f, g);
                }
                f
            }
            CHAR_CLASS => {
                if self.classes[re].1 == 0 {
                    let lo = self.runes.len() as u32;
                    self.runes.extend_from_slice(&n.runes);
                    self.classes[re] = (lo, self.runes.len() as u32);
                }
                let (lo, hi) = self.classes[re];
                self.rune_at(lo, hi, n.flags)
            }
            ANY_CHAR_NOT_NL => self.rune(&[0, '\n' as i32 - 1, '\n' as i32 + 1, MAX_RUNE], 0),
            ANY_CHAR => self.rune(&[0, MAX_RUNE], 0),
            BEGIN_LINE => self.inst(Op::Empty(EMPTY_BEGIN_LINE)),
            END_LINE => self.inst(Op::Empty(EMPTY_END_LINE)),
            BEGIN_TEXT => self.inst(Op::Empty(EMPTY_BEGIN_TEXT)),
            END_TEXT => self.inst(Op::Empty(EMPTY_END_TEXT)),
            WORD_BOUNDARY => self.inst(Op::Empty(EMPTY_WORD_BOUNDARY)),
            NO_WORD_BOUNDARY => self.inst(Op::Empty(EMPTY_NO_WORD_BOUNDARY)),
            op => unreachable!("op {op} after parsing"),
        }
    }

    fn repetition(&mut self, op: u8, f: Frag, greedy: bool) -> Frag {
        let f = match op {
            STAR => self.star(f, greedy),
            PLUS => self.plus(f, greedy),
            _ => self.quest(f, greedy),
        };
        Frag { simple: (op, greedy), ..f }
    }

    fn cat(&mut self, f1: Frag, f2: Frag) -> Frag {
        self.patch(f1.out, f2.i);
        Frag { i: f1.i, out: f2.out, nullable: f1.nullable && f2.nullable, simple: (OTHER, false) }
    }

    fn alt(&mut self, f1: Frag, f2: Frag) -> Frag {
        let mut f = self.inst(Op::Alt);
        let i = &mut self.insts[f.i as usize];
        (i.out, i.arg) = (f1.i, f2.i);
        f.out = self.append(f1.out, f2.out);
        f.nullable = f1.nullable || f2.nullable;
        f
    }

    fn quest(&mut self, f1: Frag, greedy: bool) -> Frag {
        let mut f = self.inst(Op::Alt);
        let i = &mut self.insts[f.i as usize];
        if greedy {
            i.out = f1.i;
            f.out = (f.i << 1 | 1, f.i << 1 | 1);
        } else {
            i.arg = f1.i;
        }
        f.out = self.append(f.out, f1.out);
        f
    }

    fn loop_(&mut self, f1: Frag, greedy: bool) -> Frag {
        let mut f = self.inst(Op::Alt);
        let i = &mut self.insts[f.i as usize];
        if greedy {
            i.out = f1.i;
            f.out = (f.i << 1 | 1, f.i << 1 | 1);
        } else {
            i.arg = f1.i;
        }
        self.patch(f1.out, f.i);
        f
    }

    fn star(&mut self, f1: Frag, greedy: bool) -> Frag {
        if f1.nullable {
            let p = self.plus(f1, greedy);
            return self.quest(p, greedy);
        }
        self.loop_(f1, greedy)
    }

    fn plus(&mut self, f1: Frag, greedy: bool) -> Frag {
        let l = self.loop_(f1, greedy);
        Frag { i: f1.i, nullable: f1.nullable, ..l }
    }

    fn rune(&mut self, r: &[i32], flags: u16) -> Frag {
        let lo = self.runes.len() as u32;
        self.runes.extend_from_slice(r);
        self.rune_at(lo, self.runes.len() as u32, flags)
    }

    fn rune_at(&mut self, lo: u32, hi: u32, flags: u16) -> Frag {
        let one = (hi - lo == 1).then(|| self.runes[lo as usize]);
        let fold = flags & FOLD_CASE != 0 && one.is_some_and(|r| simple_fold(r) != r);
        let mut f = self.inst(Op::Rune { lo, hi, fold });
        f.nullable = false;
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::regex::scratch;
    use crate::machine::Words;

    #[test]
    fn unicode_version() {
        assert_eq!(unicode::VERSION, "17.0.0");
    }

    /// `insts` is `len(prog.Inst)` of Go's `syntax.Compile(re.Simplify())`.
    #[test]
    fn insts_as_go() {
        for (p, n) in [
            (r#"a"#, 3),
            (r#"abc"#, 5),
            (r#""#, 3),
            (r#"(a)"#, 5),
            (r#"(?:a)"#, 3),
            (r#"a*"#, 4),
            (r#"a+"#, 4),
            (r#"a?"#, 4),
            (r#"a*?"#, 4),
            (r#"(?:a*)*"#, 4),
            (r#"(?:a+)+"#, 4),
            (r#"(?:a?)?"#, 4),
            (r#"(?:a*)+"#, 5),
            (r#"(?:)*"#, 3),
            (r#"(?:)+"#, 3),
            (r#"()*"#, 7),
            (r#"a{0}"#, 3),
            (r#"a{1}"#, 3),
            (r#"a{2}"#, 4),
            (r#"a{0,}"#, 4),
            (r#"a{1,}"#, 4),
            (r#"a{3,}"#, 6),
            (r#"a{0,1}"#, 4),
            (r#"a{0,3}"#, 8),
            (r#"a{2,5}"#, 10),
            (r#"a{2,5}?"#, 10),
            (r#"(?:a{0,})*"#, 4),
            (r#"(?:a{1,1})*"#, 4),
            (r#"(?:a{0,0})*"#, 3),
            (r#"[a-z]+@[a-z]+\.com"#, 11),
            (r#"^\d{3}-\d{4}$"#, 12),
            (r#"(?i)hello|world"#, 13),
            (r#"(a|b|c)*d"#, 7),
            (r#"\b\w+\b"#, 6),
            (r#"x(?:)y"#, 5),
            (r#"(?:a|)*"#, 7),
            (r#"(?:a*|b)*"#, 8),
            (r#"(a*)*"#, 8),
            (r#"((a)|b)+"#, 10),
            (r#".*"#, 4),
            (r#"(?s).*"#, 4),
            (r#"[^a]"#, 3),
            (r#"(?:a{2}){3}"#, 8),
            (r#"(?:a{0,2}){0,2}"#, 11),
            (r#"\pL+"#, 4),
            (r#"\p{Greek}"#, 3),
            (r#"(?U)a*b+"#, 6),
            (r#"a{2,}?"#, 5),
            (r#"a{1000}"#, 1002),
            (r#"(?:ab|cd){5,10}"#, 57),
            (r#"(?:(?:){0,3})+"#, 8),
            (r#"(?:(?:a{600}){0}){600}"#, 602),
        ] {
            assert_eq!(Regex::new(p).unwrap().insts(), n, "{p}");
        }
    }

    fn is_match(re: &Regex, s: &str) -> bool {
        let e = re.encode();
        let bytes = |w: &[u32]| w.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let (code, ranges) = (bytes(&e.code), bytes(&e.ranges));
        let m = m::Regex { start: e.start, code: Words::of(&code), ranges: Words::of(&ranges) };
        assert_eq!(m.insts(), re.insts());
        m.is_match(s, &mut vec![0; scratch(re.insts())])
    }

    fn pairs(re: &str) -> Vec<u32> {
        let r = Regex::new(re).unwrap().encode().ranges;
        match r[0] {
            0 | 1 => r,
            _ => [&r[..1], &r[5..]].concat(),
        }
    }

    #[test]
    fn repeats_share_a_class() {
        let re = Regex::new("(?:[a-cx-z]){1000}").unwrap();
        assert_eq!(re.runes.len(), 4);
        assert_eq!(re.encode().ranges, [2, 0, 0, 0, 0b111 << 1 | 0b111 << 24, 0x61, 0x63, 0x78, 0x7a]);
        assert!(is_match(&re, &"z".repeat(1000)) && !is_match(&re, &"z".repeat(999)));
    }

    #[test]
    fn folds_merged_ranges() {
        assert_eq!(pairs(&format!("(?i)[{}]", "B-\\x{1e942}".repeat(9000))), [1, 0x41, 0x1e943]);
    }

    #[test]
    fn long_class() {
        let ranges = |p: &str| Regex::new(p).unwrap().encode().ranges;
        let repeated = r"\pL\p{Greek}".repeat(MERGE_LEN / 500);
        assert_eq!(ranges(&format!("[^{repeated}z0]")), ranges(r"[^\pL\p{Greek}0]"));
        assert_eq!(ranges("[^0]")[1..5], [!0, !(1 << 16), !0, !0]);
        assert_eq!(ranges("0"), [1, 0x30, 0x30]);
        assert_eq!(ranges(&format!("[{}]", "[:a".repeat(1 << 18))), ranges("[[:a]"));
    }

    #[test]
    fn too_many_insts() {
        for p in ["(?:a{100}){10}".repeat(66), format!("(?:{}){{1000}}", "a".repeat(3000))] {
            assert_eq!(Regex::new(&p).unwrap_err().code, TOO_MANY_INSTS);
        }
    }

    #[test]
    fn encode_folds() {
        for (p, ranges) in [
            ("k", &[1, 0x6b, 0x6b][..]),
            ("(?i)k", &[3, 0x4b, 0x4b, 0x6b, 0x6b, 0x212a, 0x212a]),
            ("(?i)\\x{212A}", &[3, 0x4b, 0x4b, 0x6b, 0x6b, 0x212a, 0x212a]),
            ("(?i)θ", &[4, 0x398, 0x398, 0x3b8, 0x3b8, 0x3d1, 0x3d1, 0x3f4, 0x3f4]),
            ("(?i)ā", &[1, 0x100, 0x101]),
            ("(?i)1", &[1, 0x31, 0x31]),
            ("[^\\x00-\\x{10FFFF}]", &[0]),
        ] {
            assert_eq!(pairs(p), ranges, "{p}");
        }
        assert!(is_match(&Regex::new("(?i)\\x{212A}").unwrap(), "k"));
    }

    #[test]
    fn long_common_prefix() {
        let run = "[ab][cd]".repeat(1 << 16);
        assert_eq!(Regex::new(&format!("{run}x|{run}y")).unwrap_err().code, NESTING_DEPTH);
    }

    #[test]
    fn small_stack() {
        let t = std::thread::Builder::new().stack_size(128 << 10);
        let h = t.spawn(|| {
            let deep = format!("{}a{{0,1000}}{}", "(".repeat(998), ")".repeat(998));
            let prefixes = (1..400).map(|n| "a".repeat(n)).collect::<Vec<_>>().join("|");
            for p in [&deep, "(?:(?:a{0,30}){0,33})", &"(a)".repeat(2000), &"a|".repeat(3000), &prefixes] {
                assert!(is_match(&Regex::new(p).unwrap(), &"a".repeat(2000)));
            }
        });
        h.unwrap().join().unwrap();
    }
}
