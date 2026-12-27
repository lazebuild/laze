use alloc::{format, string::String, string::ToString, vec, vec::Vec};
use super::compile::MAX_NESTING;
use crate::cel::parse::WS;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Src {
    pub text: String,
    pub at: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Text {
    pub text: String,
    pub runs: Vec<(u32, u32)>,
}

impl Text {
    pub fn at(&self, i: usize) -> u32 {
        let (start, at) = self.runs[self.runs.partition_point(|r| r.0 as usize <= i) - 1];
        at + (i as u32 - start)
    }

    fn push(&mut self, s: &str, at: usize) {
        if self.at(self.text.len() - 1) + 1 != at as u32 {
            self.runs.push((self.text.len() as u32, at as u32));
        }
        self.text.push_str(s);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Node {
    Text(Text),
    Expr(Src),
    If(Src),
    Elif(u32, Src),
    Else(u32),
    For { index: Option<Src>, var: Src, list: Src },
    Let { name: Src, value: Src },
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Define {
    pub name: Src,
    /// The params that the define states. None for an export, whose params are in the package.
    pub params: Option<Vec<(Src, Src)>>,
    pub body: Vec<Node>,
    pub end: u32,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Fail {
    pub at: u32,
    pub message: String,
}

fn fail<T>(at: usize, message: impl Into<String>) -> Result<T, Fail> {
    Err(Fail { at: at as u32, message: message.into() })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tok<'a> {
    Text(&'a str, usize),
    Expr(&'a str, usize),
    Tag(&'a str, usize),
    Comment(&'a str, usize),
}

pub(super) fn lex(src: &str) -> Result<Vec<Tok<'_>>, Fail> {
    let b = src.as_bytes();
    let mut toks = Vec::new();
    let mut text = if src.starts_with('\u{feff}') { 3 } else { 0 };
    let mut i = text;
    while i + 1 < b.len() {
        if b[i] != b'{' || !matches!(b[i + 1], b'{' | b'%' | b'#') {
            i += 1;
            continue;
        }
        push_text(&mut toks, &src[text..i], text);
        let open = b[i + 1];
        let start = i + 2;
        let end = match open {
            b'#' => src[start..].find("#}").map(|n| start + n),
            b'{' => scan_code(b, start, b'}')?,
            _ => scan_code(b, start, b'%')?,
        };
        let Some(end) = end else {
            let tag = core::str::from_utf8(&b[i..i + 2]).unwrap();
            return fail(i, format!("unclosed {tag}"));
        };
        let inner = &src[start..end];
        toks.push(match open {
            b'#' => Tok::Comment(inner, start),
            b'{' => Tok::Expr(inner, start),
            _ => Tok::Tag(inner, start),
        });
        i = end + 2;
        text = i;
    }
    push_text(&mut toks, &src[text..], text);
    Ok(toks)
}

fn push_text<'a>(toks: &mut Vec<Tok<'a>>, mut s: &'a str, mut at: usize) {
    while let Some(n) = s.find('\n') {
        toks.push(Tok::Text(&s[..=n], at));
        s = &s[n + 1..];
        at += n + 1;
    }
    if !s.is_empty() {
        toks.push(Tok::Text(s, at));
    }
}

fn scan_code(b: &[u8], mut i: usize, close: u8) -> Result<Option<usize>, Fail> {
    let mut depth = 0usize;
    while i < b.len() {
        match b[i] {
            c if c == close && depth == 0 && b.get(i + 1) == Some(&b'}') => return Ok(Some(i)),
            b'"' | b'\'' => {
                i = skip_string(b, i)?;
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' && !(depth == 0 && b[i] == close && b.get(i + 1) == Some(&b'}')) {
                    i += 1;
                }
                continue;
            }
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    Ok(None)
}

fn skip_string(b: &[u8], i: usize) -> Result<usize, Fail> {
    let q = b[i];
    let raw = i > 0 && matches!(b[i - 1], b'r' | b'R');
    let triple = b[i..].starts_with(&[q, q, q]);
    let mut j = i + if triple { 3 } else { 1 };
    while j < b.len() {
        if b[j] == b'\\' && !raw {
            j += 2;
        } else if triple && b[j..].starts_with(&[q, q, q]) {
            return Ok(j + 3);
        } else if !triple && b[j] == q {
            return Ok(j + 1);
        } else if !triple && matches!(b[j], b'\n' | b'\r') {
            break;
        } else {
            j += 1;
        }
    }
    fail(i, "unterminated string")
}

fn trim_lines(toks: Vec<Tok<'_>>) -> Vec<Tok<'_>> {
    fn flush<'a>(line: &mut Vec<Tok<'a>>, out: &mut Vec<Tok<'a>>) {
        if tag_only(line) {
            out.extend(line.drain(..).filter(|t| !matches!(t, Tok::Text(..))));
        } else {
            out.append(line);
        }
    }
    let mut out = Vec::with_capacity(toks.len());
    let mut line = Vec::new();
    for t in toks {
        let eol = matches!(t, Tok::Text(s, _) if s.ends_with('\n'));
        line.push(t);
        if eol {
            flush(&mut line, &mut out);
        }
    }
    flush(&mut line, &mut out);
    out
}

pub(super) fn tag_only(line: &[Tok<'_>]) -> bool {
    let tagged = line.iter().any(|t| matches!(t, Tok::Tag(..) | Tok::Comment(..)));
    let blank = line.iter().all(|t| match t {
        Tok::Text(s, _) => s.trim_matches(BLANK).is_empty(),
        Tok::Expr(..) => false,
        _ => true,
    });
    tagged && blank
}

const BLANK: [char; 4] = [' ', '\t', '\r', '\n'];

pub(super) struct Cur<'a> {
    pub s: &'a str,
    pub at: usize,
}

impl<'a> Cur<'a> {
    fn ws(&mut self) {
        let n = self.s.len() - self.s.trim_start_matches(WS).len();
        self.skip(n);
    }

    fn skip(&mut self, n: usize) {
        self.s = &self.s[n..];
        self.at += n;
    }

    pub(super) fn ident(&mut self) -> Option<Src> {
        self.ws();
        let b = self.s.as_bytes();
        if b.is_empty() || !(b[0].is_ascii_alphabetic() || b[0] == b'_') {
            return None;
        }
        let n = b.iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
        let src = Src { text: self.s[..n].to_string(), at: self.at as u32 };
        self.skip(n);
        Some(src)
    }

    pub(super) fn need_ident(&mut self, what: &str) -> Result<Src, Fail> {
        match self.ident() {
            Some(s) => Ok(s),
            None => fail(self.at, format!("expected {what}")),
        }
    }

    pub(super) fn eat(&mut self, tok: &str) -> bool {
        self.ws();
        let ok = self.s.starts_with(tok);
        if ok {
            self.skip(tok.len());
        }
        ok
    }

    pub(super) fn need(&mut self, tok: &str) -> Result<(), Fail> {
        if self.eat(tok) {
            Ok(())
        } else {
            fail(self.at, format!("expected {tok:?}"))
        }
    }

    pub(super) fn rest(&mut self, what: &str) -> Result<Src, Fail> {
        self.ws();
        let text = self.s.trim_end_matches(WS);
        if text.is_empty() {
            return fail(self.at, format!("expected {what}"));
        }
        let src = Src { text: text.to_string(), at: self.at as u32 };
        self.skip(self.s.len());
        Ok(src)
    }

    fn end(&mut self) -> Result<(), Fail> {
        self.ws();
        if self.s.is_empty() {
            Ok(())
        } else {
            fail(self.at, format!("unexpected {:?}", self.s.trim_end_matches(WS)))
        }
    }
}

enum Block {
    Define,
    If,
    Else,
    For,
}

pub(crate) fn parse(src: &str) -> Result<Vec<Define>, Fail> {
    const OUTSIDE: &str = "only a define may be here";
    let mut defines: Vec<Define> = Vec::new();
    let mut open: Vec<(Block, usize)> = Vec::new();
    for tok in trim_lines(lex(src)?) {
        let define = defines.last_mut().filter(|_| !open.is_empty());
        let (inner, at) = match tok {
            Tok::Comment(..) => continue,
            Tok::Text(s, at) => {
                let Some(Define { body, .. }) = define else {
                    match s.find(|c| !BLANK.contains(&c)) {
                        Some(i) => return fail(at + i, OUTSIDE),
                        None => continue,
                    }
                };
                match body.last_mut() {
                    Some(Node::Text(t)) => t.push(s, at),
                    _ => body.push(Node::Text(Text { text: s.to_string(), runs: vec![(0, at as u32)] })),
                }
                continue;
            }
            Tok::Expr(inner, at) => {
                let Some(Define { body, .. }) = define else {
                    return fail(at - 2, OUTSIDE);
                };
                body.push(Node::Expr(Cur { s: inner, at }.rest("an expression")?));
                continue;
            }
            Tok::Tag(inner, at) => (inner, at),
        };
        let mut c = Cur { s: inner, at };
        let tag_at = at - 2;
        let node = match c.ident().map(|s| s.text).as_deref() {
            Some("if" | "for" | "let") if define.is_none() => return fail(tag_at, OUTSIDE),
            Some("if") => Node::If(c.rest("a condition")?),
            Some("elif") => {
                let cond = c.rest("a condition")?;
                if !matches!(open.last(), Some((Block::If, _))) {
                    return fail(tag_at, "elif outside an if, or after its else");
                }
                Node::Elif(tag_at as u32, cond)
            }
            Some("else") => {
                c.end()?;
                match open.last_mut() {
                    Some((block @ Block::If, _)) => *block = Block::Else,
                    _ => return fail(tag_at, "else outside an if, or after its else"),
                }
                Node::Else(tag_at as u32)
            }
            Some("end") => {
                c.end()?;
                match (open.pop(), define) {
                    (Some((Block::Define, _)), Some(define)) => {
                        define.end = tag_at as u32;
                        continue;
                    }
                    (Some(_), _) => Node::End,
                    (None, _) => return fail(tag_at, "end without a block to close"),
                }
            }
            Some("for") => {
                let mut var = c.need_ident("a variable")?;
                let mut index = None;
                if c.eat(",") {
                    index = Some(var);
                    var = c.need_ident("a variable")?;
                }
                c.ws();
                let in_at = c.at;
                if c.ident().map(|s| s.text).as_deref() != Some("in") {
                    return fail(in_at, "expected \"in\"");
                }
                Node::For { index, var, list: c.rest("a list")? }
            }
            Some("let") => {
                let name = c.need_ident("a variable")?;
                c.need("=")?;
                if c.s.starts_with('=') {
                    return fail(c.at - 1, "expected \"=\"");
                }
                Node::Let { name, value: c.rest("a value")? }
            }
            Some("define") => {
                if !open.is_empty() {
                    return fail(tag_at, "define is only allowed at the top level");
                }
                let name = c.need_ident("a name")?;
                defines.push(Define { name, params: sig(&mut c)?, body: Vec::new(), end: 0 });
                open.push((Block::Define, tag_at));
                continue;
            }
            Some(other) => return fail(tag_at, format!("unknown tag {other:?}")),
            None => return fail(c.at, "expected a tag name"),
        };
        let block = match node {
            Node::If(_) => Some(Block::If),
            Node::For { .. } => Some(Block::For),
            _ => None,
        };
        if let Some(block) = block {
            if open.len() >= MAX_NESTING {
                return fail(tag_at, format!("blocks nest more than {MAX_NESTING} deep"));
            }
            open.push((block, tag_at));
        }
        defines.last_mut().expect("the define around").body.push(node);
    }
    if let Some((_, at)) = open.last() {
        return fail(*at, "block has no end");
    }
    Ok(defines)
}

pub(super) fn sig(c: &mut Cur) -> Result<Option<Vec<(Src, Src)>>, Fail> {
    c.ws();
    if c.s.is_empty() {
        return Ok(None);
    }
    c.need("(")?;
    let params = params(c)?;
    c.end()?;
    Ok(Some(params))
}

fn params(c: &mut Cur) -> Result<Vec<(Src, Src)>, Fail> {
    let mut params = Vec::new();
    if c.eat(")") {
        return Ok(params);
    }
    loop {
        let name = c.need_ident("a param name")?;
        c.need(":")?;
        c.ws();
        let mut depth = 0usize;
        let n = c.s.bytes().position(|b| match b {
            b'<' => {
                depth += 1;
                false
            }
            b'>' => {
                depth = depth.saturating_sub(1);
                false
            }
            b',' => depth == 0,
            b')' => true,
            _ => false,
        });
        let Some(n) = n else {
            return fail(c.at, "expected \")\"");
        };
        let text = c.s[..n].trim_end_matches(WS);
        if text.is_empty() {
            return fail(c.at, "expected a type");
        }
        params.push((name, Src { text: text.to_string(), at: c.at as u32 }));
        let closed = c.s.as_bytes()[n] == b')';
        c.skip(n + 1);
        if closed {
            return Ok(params);
        }
    }
}
