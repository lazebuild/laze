use crate::formats::program::Escaper;
use alloc::vec::Vec;

pub(crate) const INVALID_URL: &str = "about:invalid#laze";

const INVALID_COMPONENT: &[u8] = b"laze-invalid";

pub(crate) trait Sink {
    fn put(&mut self, b: &[u8]);
}

impl Sink for Vec<u8> {
    fn put(&mut self, b: &[u8]) {
        self.extend_from_slice(b);
    }
}

pub(crate) struct Fill<'a> {
    pub(crate) to: &'a mut [u8],
    pub(crate) n: usize,
}

impl Sink for Fill<'_> {
    #[inline]
    fn put(&mut self, b: &[u8]) {
        let to = &mut self.to[self.n..self.n + b.len()];
        if b.len() <= 8 {
            to.iter_mut().zip(b).for_each(|(t, &c)| *t = c);
        } else {
            to.copy_from_slice(b);
        }
        self.n += b.len();
    }
}

impl Sink for u64 {
    fn put(&mut self, b: &[u8]) {
        *self += b.len() as u64;
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Escaped<'a> {
    Value(Escaper, &'a [u8]),
    Script(&'a [u8]),
    JsonString(&'a [u8]),
}

impl Escaped<'_> {
    pub(crate) fn most(self) -> u64 {
        match self {
            Escaped::Value(esc, s) => most(esc == Escaper::Verbatim, s.len()),
            Escaped::Script(s) | Escaped::JsonString(s) => most(false, s.len()),
        }
    }

    pub(crate) fn count(self) -> u64 {
        let mut n = 0;
        self.write(&mut n);
        n
    }

    pub(crate) fn write(self, out: &mut impl Sink) -> bool {
        match self {
            Escaped::Value(esc, s) => escape(esc, s, out),
            Escaped::Script(j) => {
                script(j, out);
                false
            }
            Escaped::JsonString(s) => {
                json_string(s, out);
                false
            }
        }
    }
}

pub(crate) fn most(verbatim: bool, n: usize) -> u64 {
    match verbatim {
        true => n as u64,
        false => 6 * n as u64 + INVALID_URL.len() as u64,
    }
}

pub(crate) fn escape(esc: Escaper, s: &[u8], out: &mut impl Sink) -> bool {
    match esc {
        Escaper::Verbatim => {
            out.put(s);
            false
        }
        Escaper::Text => {
            text(s, out);
            false
        }
        Escaper::Url if !safe_scheme(s) => {
            out.put(INVALID_URL.as_bytes());
            true
        }
        Escaper::Url | Escaper::Normalise => {
            percent(s, true, out);
            false
        }
        Escaper::Component => {
            percent(s, false, out);
            false
        }
        Escaper::ResourceComponent => {
            let ok = s.first() != Some(&b'.') && s.iter().all(|&c| c.is_ascii_alphanumeric() || b"._~-".contains(&c));
            out.put(if ok { s } else { INVALID_COMPONENT });
            !ok
        }
        Escaper::Json => unreachable!("a JSON hole writes through the JSON walk"),
    }
}

pub(crate) fn is_scheme(s: &[u8]) -> bool {
    ["http", "https", "mailto", "tel"].iter().any(|p| s.eq_ignore_ascii_case(p.as_bytes()))
}

pub(crate) fn safe_scheme(s: &[u8]) -> bool {
    match s.iter().position(|c| b":/?#".contains(c)) {
        Some(i) if s[i] == b':' => is_scheme(&s[..i]),
        _ => true,
    }
}

fn percent(s: &[u8], norm: bool, out: &mut impl Sink) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut last = 0;
    for (i, &c) in s.iter().enumerate() {
        let keep = match c {
            b'!' | b'#' | b'$' | b'*' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'?' | b'@' | b'[' | b']' => norm,
            b'-' | b'.' | b'_' | b'~' => true,
            b'%' => norm && s.get(i + 1..i + 3).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)),
            b'&' if norm => {
                out.put(&s[last..i]);
                out.put(b"&amp;");
                last = i + 1;
                continue;
            }
            c => c.is_ascii_alphanumeric(),
        };
        if keep {
            continue;
        }
        out.put(&s[last..i]);
        out.put(&[b'%', HEX[(c >> 4) as usize], HEX[(c & 15) as usize]]);
        last = i + 1;
    }
    out.put(&s[last..]);
}

pub(crate) fn text(s: &[u8], out: &mut impl Sink) {
    let mut last = 0;
    for (i, &c) in s.iter().enumerate() {
        let r: &[u8] = match c {
            b'&' => b"&amp;",
            b'<' => b"&lt;",
            b'>' => b"&gt;",
            b'"' => b"&#34;",
            b'\'' => b"&#39;",
            0 | 0x1b => "\u{fffd}".as_bytes(),
            _ => continue,
        };
        out.put(&s[last..i]);
        out.put(r);
        last = i + 1;
    }
    out.put(&s[last..]);
}

/// Writes the JSON text `j` with `<`, `>`, `&`, U+2028 and U+2029 as `\uXXXX`, so that it can't end
/// a script, open a comment, or end a line in older JavaScript. JSON has these characters only in
/// strings, where the escape means the same.
fn script(j: &[u8], out: &mut impl Sink) {
    let mut last = 0;
    let mut i = 0;
    while i < j.len() {
        let (r, len): (&[u8], usize) = match &j[i..] {
            [b'<', ..] => (b"\\u003c", 1),
            [b'>', ..] => (b"\\u003e", 1),
            [b'&', ..] => (b"\\u0026", 1),
            [0xe2, 0x80, 0xa8, ..] => (b"\\u2028", 3),
            [0xe2, 0x80, 0xa9, ..] => (b"\\u2029", 3),
            _ => {
                i += 1;
                continue;
            }
        };
        out.put(&j[last..i]);
        out.put(r);
        i += len;
        last = i;
    }
    out.put(&j[last..]);
}

fn json_string(s: &[u8], out: &mut impl Sink) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.put(b"\"");
    let mut last = 0;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        let mut u = [b'\\', b'u', b'0', b'0', HEX[c as usize >> 4], HEX[c as usize & 15]];
        let (r, len): (&[u8], usize) = match &s[i..] {
            [b'"', ..] => (b"\\\"", 1),
            [b'\\', ..] => (b"\\\\", 1),
            [b'\n', ..] => (b"\\n", 1),
            [b'\r', ..] => (b"\\r", 1),
            [b'\t', ..] => (b"\\t", 1),
            [0x08, ..] => (b"\\b", 1),
            [0x0c, ..] => (b"\\f", 1),
            [c, ..] if *c < 0x20 => (&u[..], 1),
            [b'<', ..] => (b"\\u003c", 1),
            [b'>', ..] => (b"\\u003e", 1),
            [b'&', ..] => (b"\\u0026", 1),
            [0xe2, 0x80, x @ (0xa8 | 0xa9), ..] => {
                u = *b"\\u2028";
                u[5] = if *x == 0xa8 { b'8' } else { b'9' };
                (&u[..], 3)
            }
            _ => {
                i += 1;
                continue;
            }
        };
        out.put(&s[last..i]);
        out.put(r);
        i += len;
        last = i;
    }
    out.put(&s[last..]);
    out.put(b"\"");
}

#[cfg(test)]
#[test]
fn escapers() {
    use alloc::string::String;
    let all: String = (0u8..0x80).map(char::from).chain("\u{A0}\u{100}\u{2028}\u{2029}\u{feff}\u{1D11E}".chars()).collect();
    let inputs = ["", " ", "%", "%2", "%z", "%7c", "%7C", "x:", "javascript:x", "\"\"\"", "<>&", "/foo|bar/%5c\u{1234}", &all];
    let inputs = inputs.iter().chain(&["http://example.com:80/foo/bar?q=foo%20&bar=x+y#frag"]);
    for s in inputs {
        let b = s.as_bytes();
        let values = [Escaper::Text, Escaper::Verbatim, Escaper::Url, Escaper::Normalise, Escaper::Component, Escaper::ResourceComponent];
        for e in values.map(|esc| Escaped::Value(esc, b)).into_iter().chain([Escaped::Script(b), Escaped::JsonString(b)]) {
            let (mut out, mut n) = (Vec::new(), 0u64);
            assert_eq!(e.write(&mut out), e.write(&mut n));
            assert_eq!(n, out.len() as u64, "{s:?}");
            assert!(n <= e.most(), "{s:?}: {n}");
        }
        let mut once = Vec::new();
        escape(Escaper::Normalise, b, &mut once);
        let once = String::from_utf8(once).unwrap();
        let mut twice = Vec::new();
        escape(Escaper::Normalise, once.replace("&amp;", "&").as_bytes(), &mut twice);
        assert_eq!(String::from_utf8(twice).unwrap(), once, "not idempotent: {s:?}");
    }
}
