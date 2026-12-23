#[allow(dead_code)]
mod common;

use laze::json;
use laze::link::{Refused, Source};
use common::tree::{self, Value};
use laze::view::{Arena, ValidateError, View};
use laze::formats::layout::NodeKind;
use laze::{Package, Type};

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn hexs(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).map(|s| s.as_str().unwrap_or_else(|| panic!("{key} is not a string")))
}

/// A source that returns one byte for each read, so that every token is cut.
struct Trickle<'a>(&'a [u8]);

impl Source for Trickle<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
        let Some((&b, rest)) = self.0.split_first() else { return Ok(0) };
        (buf[0], self.0) = (b, rest);
        Ok(1)
    }
}

struct Suite {
    root: Package<'static>,
    types: Vec<Type<'static>>,
}

fn pointer(text: &[u8], e: json::Error) -> String {
    let mut p = Vec::new();
    json::decode_pointer(text, e, &mut p);
    String::from_utf8(p).unwrap()
}

impl Suite {
    fn ty(&self, name: &str) -> u32 {
        common::name_index(self.root, name)
    }

    fn decode(&self, t: u32, input: &[u8], a: &mut Arena) -> Result<u32, String> {
        let (len, ty) = (a.len(), self.types[t as usize]);
        let whole = json::decode(ty, input, a);
        let mut b = Arena::from_vec(a.as_bytes()[..len as usize].to_vec());
        let trickled = json::decode_from(&mut Arena::new(), ty, &mut Trickle(input), &mut b);
        if trickled != whole || b.as_bytes() != a.as_bytes() {
            return Err(format!("a byte at a time: {trickled:?}, not {whole:?}"));
        }
        match whole {
            Ok(off) => {
                self.types[t as usize].validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).map_err(|e| format!("invalid value: {e}"))?;
                Ok(off)
            }
            Err(e) if a.len() != len => Err(format!("arena changed by failed decode: {e}")),
            Err(e) => Err(format!("{} {}", e.code, pointer(input, e))),
        }
    }

    fn encode(&self, t: u32, a: &Arena, off: u32) -> Result<String, String> {
        let (mut out, mut work) = (b"prefix".to_vec(), Arena::new());
        let ty = self.types[t as usize];
        let r = json::encode(&mut work, ty, View { mem: a.as_bytes(), off }, &mut out);
        if r.is_err() && out != b"prefix" {
            return Err("text changed by a failed encode".into());
        }
        let mut to = Vec::new();
        let r_to = json::encode_to(&mut work, ty, View { mem: a.as_bytes(), off }, &mut to);
        if r_to != r || (r.is_ok() && to != out[6..]) {
            return Err(format!("encode_to gives {r_to:?} and other text"));
        }
        let mut writes = 0;
        let mut refused = |b: &[u8]| {
            assert!(!b.is_empty());
            writes += 1;
            Err(Refused)
        };
        let r2 = json::encode_to(&mut work, ty, View { mem: a.as_bytes(), off }, &mut refused);
        if r.is_ok() && (r2 != Err(json::Error { code: json::Code::Refused, offset: 0 }) || writes != 1) {
            return Err(format!("a refusing sink: {r2:?} after {writes} writes"));
        }
        match r {
            Ok(()) => Ok(String::from_utf8(out.split_off(6)).map_err(|e| e.to_string())?),
            Err(e) => {
                let mut p = Vec::new();
                json::encode_pointer(&mut work, self.types[t as usize], View { mem: a.as_bytes(), off }, e, &mut p);
                Err(format!("{} {}", e.code, String::from_utf8(p).unwrap()))
            }
        }
    }

    fn run(&self, c: &Value, input: Option<&[u8]>) -> Option<String> {
        let t = self.ty(str_of(c, "type").unwrap());
        if let Some(e) = c.get("invalid") {
            let a = Arena::from_vec(hex(str_of(c, "arena").unwrap()));
            let root = c.get("root").and_then(Value::as_u64).unwrap() as u32;
            let want = (str_of(e, "code").unwrap(), e.get("off").and_then(Value::as_u64).unwrap() as u32);
            return match self.types[t as usize].validate(&mut Arena::new(), View { mem: a.as_bytes(), off: root }) {
                Err(ValidateError::Invalid(e)) if (e.code.name(), e.offset) == want => None,
                got => Some(format!("validate: got {got:?}, want {want:?}")),
            };
        }
        let want = match c.get("error") {
            Some(e) => Err(format!("{} {}", str_of(e, "code").unwrap(), str_of(e, "pointer").unwrap())),
            None => Ok(str_of(c, "output").unwrap().to_string()),
        };
        let layout = str_of(c, "arena").map(|h| (hex(h), c.get("root").and_then(Value::as_u64).unwrap() as u32));
        let Some(input) = input else {
            let (bytes, off) = layout.unwrap();
            let a = Arena::from_vec(bytes);
            if let Err(e) = self.types[t as usize].validate(&mut Arena::new(), View { mem: a.as_bytes(), off }) {
                return Some(format!("invalid value: {e}"));
            }
            let got = self.encode(t, &a, off);
            return if got != want { Some(format!("got {got:?}, want {want:?}")) } else { self.reencodes(t, &got) };
        };
        let mut a = Arena::new();
        let decoded = self.decode(t, input, &mut a);
        let got = match (str_of(c, "encodeAs"), &decoded) {
            (Some(to), Ok(off)) => self.encode(self.ty(to), &a, *off),
            (Some(_), Err(e)) => return Some(format!("decode: {e}")),
            (None, r) => r.clone().and_then(|off| self.encode(t, &a, off)),
        };
        if got != want {
            return Some(format!("got {got:?}, want {want:?}"));
        }
        if let Some(f) = layout.and_then(|l| self.layout(c, t, input, l, &want)) {
            return Some(f);
        }
        if str_of(c, "encodeAs").is_none()
            && let Some(f) = self.reencodes(t, &got)
        {
            return Some(f);
        }
        match &want {
            Err(e) if e.starts_with("syntax ") || e.starts_with("too_large ") => None,
            _ => self.prefixes(t, input, &mut a),
        }
    }

    fn layout(
        &self,
        c: &Value,
        t: u32,
        input: &[u8],
        (bytes, root): (Vec<u8>, u32),
        want: &Result<String, String>,
    ) -> Option<String> {
        let mut a = str_of(c, "arenaBefore").map_or_else(Arena::new, |h| Arena::from_vec(hex(h)));
        match self.decode(t, input, &mut a) {
            Ok(off) if (a.as_bytes(), off) == (&bytes[..], root) => {
                let got = self.encode(t, &a, off);
                (&got != want).then(|| format!("after arenaBefore got {got:?}, want {want:?}"))
            }
            Ok(off) => Some(format!("arena {} root {off}", hexs(a.as_bytes()))),
            Err(e) => Some(format!("decode after arenaBefore: {e}")),
        }
    }

    fn reencodes(&self, t: u32, got: &Result<String, String>) -> Option<String> {
        let out = got.as_ref().ok()?;
        let mut b = Arena::new();
        let again = self.decode(t, out.as_bytes(), &mut b).and_then(|off| self.encode(t, &b, off));
        (again.as_ref() != Ok(out)).then(|| format!("output re-encodes as {again:?}"))
    }

    fn prefixes(&self, t: u32, input: &[u8], a: &mut Arena) -> Option<String> {
        let end = input.iter().rposition(|b| !b" \t\r\n".contains(b)).map_or(0, |i| i + 1);
        let start = input.iter().position(|b| !b" \t\r\n".contains(b)).unwrap_or(end);
        if !matches!(input.get(start), Some(b'[' | b'{' | b'"')) {
            return None;
        }
        let before = a.as_bytes().to_vec();
        for i in 0..end {
            match self.decode(t, &input[..i], a) {
                Ok(_) => return Some(format!("prefix {i} decodes")),
                Err(_) if a.as_bytes() != before => return Some(format!("prefix {i}: arena changed by failed decode")),
                Err(_) => {}
            }
        }
        None
    }
}

#[test]
fn suite() {
    let files = common::suites();
    let (mut n, mut fails) = (0, Vec::new());
    for path in &files {
        let doc = tree::parse(&common::read(path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let (root, types) = common::schema(&doc);
        let suite = Suite { root, types };
        let name = path.file_name().unwrap().to_string_lossy();
        for (i, c) in doc.get("cases").and_then(Value::as_array).unwrap().iter().enumerate() {
            let input = str_of(c, "inputHex").map(hex).or_else(|| str_of(c, "input").map(|s| s.as_bytes().to_vec()));
            if let Some(f) = suite.run(c, input.as_deref()) {
                let shown = input.as_deref().map_or("(arena)".into(), String::from_utf8_lossy);
                fails.push(format!("{name} {i} {}: {shown}: {f}", str_of(c, "type").unwrap()));
            }
            n += 1;
        }
    }
    assert!(fails.is_empty(), "{} of {n} cases fail:\n{}", fails.len(), fails.join("\n"));
    println!("{n} cases in {} files", files.len());
}

fn locate(mut t: Type<'static>, mem: &[u8], mut off: u32, pointer: &str) -> u32 {
    let word = |at: u32| u32::from_le_bytes(mem[at as usize..at as usize + 4].try_into().unwrap());
    let mut tokens = pointer.split('/').skip(1).peekable();
    loop {
        t = t.deref();
        let n = t.node();
        let elem = || t.at(n.elem_ty());
        let json = n.json().get().map(|j| j.get());
        match n.kind() {
            NodeKind::Box => (t, off) = (elem(), word(off)),
            NodeKind::Option => (t, off) = (elem(), off + n.payload_offset()),
            NodeKind::Variant if tokens.peek().is_some() && json.is_some_and(|j| j.untagged() || j.tag().get().is_some()) => {
                let disc = mem[off as usize] as u32;
                (t, off) = (t.at(n.cases().get(disc).get().unwrap()), off + n.payload_offset());
            }
            kind => {
                let Some(token) = tokens.next() else { return off };
                let names: Vec<&str> = match kind {
                    NodeKind::Result => vec!["ok", "error"],
                    _ => json.map_or(vec![], |j| j.names().iter().map(|s| s.as_str()).collect()),
                };
                let index = || token.parse().ok().or(names.iter().position(|&s| s == token).map(|i| i as u32)).unwrap();
                match kind {
                    NodeKind::Record | NodeKind::Tuple => {
                        let f = n.fields().get(index());
                        (t, off) = (t.at(f.type_()), off + f.offset());
                    }
                    NodeKind::List => {
                        let (e, i) = (elem(), index());
                        let at = if n.len() > 0 { off } else { word(off) };
                        (t, off) = (e, at + i * e.deref().node().size());
                    }
                    NodeKind::Map => {
                        let e = elem().deref();
                        let (key, value) = (e.node().fields().get(0), e.node().fields().get(1));
                        let size = e.node().size();
                        let entry = (0..word(off + 4)).map(|i| word(off) + i * size).find(|&at| {
                            let s = word(at + key.offset());
                            mem[s as usize..(s + word(at + key.offset() + 4)) as usize] == *token.as_bytes()
                        });
                        (t, off) = (t.at(value.type_()), entry.unwrap() + value.offset());
                    }
                    NodeKind::Variant | NodeKind::Result => {
                        (t, off) = (t.at(n.cases().get(index()).get().unwrap()), off + n.payload_offset());
                    }
                    k => panic!("no pointer into {k:?}"),
                }
            }
        }
    }
}

#[test]
fn depth_limits_agree() {
    let mut n = 0;
    for path in &common::suites() {
        let doc = tree::parse(&common::read(path)).unwrap();
        let (root, types) = common::schema(&doc);
        let suite = Suite { root, types };
        let cases = doc.get("cases").and_then(Value::as_array).unwrap();
        for (c, next) in cases.iter().zip(&cases[1..]) {
            let Some(e) = next.get("invalid").filter(|e| str_of(e, "code") == Some("depth_limit")) else { continue };
            let t = suite.types[suite.ty(str_of(c, "type").unwrap()) as usize];
            let pointer = str_of(c.get("error").unwrap(), "pointer").unwrap();
            let mem = hex(str_of(next, "arena").unwrap());
            let at = locate(t, &mem, next.get("root").and_then(Value::as_u64).unwrap() as u32, pointer);
            assert_eq!(at as u64, e.get("off").and_then(Value::as_u64).unwrap(), "{}: {pointer}", path.display());
            n += 1;
        }
    }
    assert_eq!(n, 11);
}
