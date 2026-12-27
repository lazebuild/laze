use alloc::{format, string::String, string::ToString, vec::Vec};
use alloc::collections::BTreeSet;
use alloc::rc::Rc;

use super::compile::MAX_NESTING;
use super::escape::is_scheme;
use crate::formats::program::Escaper;
use crate::html::TrustedKind;

/// The kinds of value that escaping tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hole {
    /// A string or an integer.
    Text,
    /// A trusted type of `laze:html`.
    Trusted(TrustedKind),
    /// Any other value.
    Other,
}

#[cfg(test)]
pub(crate) mod fuzz;

const MAX_ATTRS: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct State {
    mode: Mode,
    stack: Rc<Vec<&'static str>>,
    /// Whether the browser may be at the start of the content of a `template`. A `<col>` there
    /// makes the browser ignore every later start tag but `col` and `template`, so that the body of
    /// a `title`, `textarea` or raw element would be markup.
    template: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Data,
    RcData(&'static str),
    Tag(Rc<Tag>, Option<Attr>),
    JsonHole,
    JsonEnd,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Tag {
    name: Rc<str>,
    attrs: BTreeSet<Rc<str>>,
    json: bool,
    inert: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Attr {
    name: Rc<str>,
    kind: Kind,
    quote: u8,
    url: Url,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Url {
    text: String,
    hole: bool,
    path: bool,
    colon: bool,
    other: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plain,
    Url,
    ResourceUrl,
    None,
}

type Fail = (usize, String);

const RESTRICTED: [&str; 4] = ["svg", "math", "select", "noscript"];
const REJECTED: [&str; 7] = ["xmp", "noembed", "noframes", "plaintext", "listing", "frameset", "frame"];
/// The elements that may hold only text inside `svg`, `math`, `select` or `noscript`: `title`,
/// `textarea` and the integration points. The browser may read their children as HTML, as RCDATA or
/// as foreign elements.
const TEXT_ONLY: [&str; 10] =
    ["title", "textarea", "desc", "foreignobject", "mi", "mo", "mn", "ms", "mtext", "annotation-xml"];

fn is_space(c: u8) -> bool {
    matches!(c, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}

fn is_json_space(c: u8) -> bool {
    matches!(c, b'\t' | b'\n' | b'\r' | b' ')
}

fn starts_with(b: &[u8], p: &str) -> bool {
    b.len() >= p.len() && b[..p.len()].eq_ignore_ascii_case(p.as_bytes())
}

fn fail<T>(at: usize, message: impl Into<String>) -> Result<T, Fail> {
    Err((at, message.into()))
}

impl State {
    pub fn fragment() -> State {
        State { template: true, ..State::default() }
    }

    pub fn name(&self) -> String {
        match &self.mode {
            Mode::Data => match self.stack.last() {
                None => "element content".to_string(),
                Some(e) => format!("element content inside <{e}>"),
            },
            Mode::RcData(e) => format!("<{e}> content"),
            Mode::Tag(t, None) => format!("the <{}> tag", t.name),
            Mode::Tag(_, Some(a)) => format!("the value of attribute {}", a.name),
            Mode::JsonHole => "a JSON script".to_string(),
            Mode::JsonEnd => "a JSON script after its {{ }}".to_string(),
        }
    }

    pub fn same(&self, other: &State) -> bool {
        self.stack == other.stack
            && match (&self.mode, &other.mode) {
                (Mode::Data, Mode::Data) | (Mode::JsonHole, Mode::JsonHole) | (Mode::JsonEnd, Mode::JsonEnd) => true,
                (Mode::RcData(a), Mode::RcData(b)) => a == b,
                (Mode::Tag(a, x), Mode::Tag(b, y)) => {
                    a.name == b.name
                        && match (x, y) {
                            (None, None) => true,
                            (Some(x), Some(y)) => x.name == y.name && x.quote == y.quote && x.kind == y.kind,
                            _ => false,
                        }
                }
                _ => false,
            }
    }

    pub fn join(&mut self, other: &State) -> Result<(), String> {
        assert!(self.same(other), "joining {} and {}", self.name(), other.name());
        self.template |= other.template;
        if let (Mode::Tag(a, _), Mode::Tag(b, _)) = (&mut self.mode, &other.mode)
            && a != b
        {
            let a = Rc::make_mut(a);
            a.attrs.extend(b.attrs.iter().cloned());
            a.json &= b.json;
            a.inert &= b.inert;
            if a.attrs.len() > MAX_ATTRS {
                return Err(too_many_attrs());
            }
        }
        Ok(())
    }

    pub fn text(&mut self, s: &str) -> Result<(), Fail> {
        let b = s.as_bytes();
        if let Some(i) = b.iter().position(|&c| c == 0) {
            return fail(i, "NUL in HTML");
        }
        let mut i = 0;
        while i < b.len() {
            // With scripting on, the body of a noscript is raw text up to the first </noscript, so
            // only the end tag may contain that text.
            let noscript = self.stack.contains(&"noscript");
            let depth = self.stack.len();
            let j = match &self.mode {
                Mode::Data => self.data(b, i)?,
                &Mode::RcData(e) => self.rcdata(b, i, e)?,
                Mode::Tag(_, None) => self.tag(b, i)?,
                Mode::Tag(_, Some(_)) => self.value(b, i)?,
                Mode::JsonHole => match b[i..].iter().position(|&c| !is_json_space(c)).map(|j| i + j) {
                    None => b.len(),
                    Some(j) if (j..b.len()).any(|p| starts_with(&b[p..], "</script")) => self.raw(b, j, "script")?,
                    Some(j) => return fail(j, JSON_BODY),
                },
                Mode::JsonEnd => match b[i..].iter().position(|&c| !is_json_space(c)).map(|j| i + j) {
                    None => b.len(),
                    Some(j) if starts_with(&b[j..], "</script") => self.end_raw(b, j, "script")?,
                    Some(j) => return fail(j, JSON_BODY),
                },
            };
            if noscript
                && self.stack.len() >= depth
                && let Some(p) = (i..j).find(|&p| starts_with(&b[p..], "</noscript"))
            {
                return fail(p, "inside <noscript>, write a literal < as &lt;");
            }
            i = j;
        }
        if let Some(p) = b.iter().rposition(|&c| c == b'<')
            && self.stack.contains(&"noscript")
            && b.len() - p < 10
            && starts_with(b"</noscript", &s[p..])
        {
            return fail(p, "inside <noscript>, write a literal < as &lt;");
        }
        Ok(())
    }

    fn data(&mut self, b: &[u8], i: usize) -> Result<usize, Fail> {
        let Some(p) = b[i..].iter().position(|&c| c == b'<').map(|p| i + p) else { return Ok(b.len()) };
        let rest = &b[p..];
        let alpha = |j: usize| rest.get(j).is_some_and(u8::is_ascii_alphabetic);
        if rest.starts_with(b"<!--") {
            return comment(b, p);
        }
        if starts_with(rest, "<!doctype") {
            return doctype(b, p);
        }
        if rest.starts_with(b"<![CDATA[") {
            return fail(p, "<![CDATA[ isn't allowed in HTML");
        }
        if rest.starts_with(b"<?") {
            return fail(p, "<? isn't allowed in HTML");
        }
        if rest.starts_with(b"</") && alpha(2) {
            let (name, end) = end_tag(b, p)?;
            // This may return to the start of an outer template.
            self.template |= name == "template";
            if RESTRICTED.contains(&name.as_str()) {
                match self.stack.last() {
                    Some(&e) if e == name => {
                        Rc::make_mut(&mut self.stack).pop();
                    }
                    Some(e) if self.stack.contains(&name.as_str()) => {
                        return fail(p, format!("close <{e}> before </{name}>"))
                    }
                    _ => return fail(p, format!("</{name}> closes no open <{name}>")),
                }
            }
            return Ok(end);
        }
        if !alpha(1) {
            return fail(p, "write a literal < as &lt;");
        }
        let end = p
            + 1
            + rest[1..]
                .iter()
                .position(|&c| is_space(c) || c == b'/' || c == b'>')
                .ok_or_else(|| (p, "a tag name must end in the same literal text".to_string()))?;
        let name = String::from_utf8_lossy(&b[p + 1..end]).to_ascii_lowercase();
        if REJECTED.contains(&name.as_str()) {
            return fail(p, format!("the <{name}> element isn't allowed in HTML mode"));
        }
        // Inside a template the browser ignores the end tag of an element around the template.
        if let (Some(e), "script" | "style" | "iframe" | "template") = (self.stack.last(), name.as_str()) {
            return fail(p, format!("<{name}> can't be inside <{e}>"));
        }
        // The browser reads these as it does in a head, which leaves it at the start of a template.
        // Any other start tag does not.
        match name.as_str() {
            "col" if self.template => return fail(p, "a <template> can't start with <col>; write <colgroup> before it"),
            "template" => self.template = true,
            "base" | "basefont" | "bgsound" | "link" | "meta" | "script" | "style" | "title" => {}
            _ => self.template = false,
        }
        if name == "noscript" && self.stack.contains(&"noscript") {
            return fail(p, "<noscript> can't be inside <noscript>");
        }
        if RESTRICTED.contains(&name.as_str()) && self.stack.len() >= MAX_NESTING {
            return fail(p, format!("svg, math, select and noscript elements nest more than {MAX_NESTING} deep"));
        }
        let tag = Tag { name: name.into(), attrs: BTreeSet::new(), json: false, inert: false };
        self.mode = Mode::Tag(Rc::new(tag), None);
        Ok(end)
    }

    fn rcdata(&mut self, b: &[u8], i: usize, e: &'static str) -> Result<usize, Fail> {
        let close = format!("</{e}");
        for p in i..b.len() {
            if b[p] != b'<' {
                continue;
            }
            if starts_with(&b[p..], &close) {
                return self.end_raw(b, p, e);
            }
            let r = &b[p..];
            if r.len() < close.len() && close.as_bytes()[..r.len()].eq_ignore_ascii_case(r) {
                return fail(p, "an end tag must end in the same literal text");
            }
            if let Some(s) = self.stack.last() {
                return fail(p, format!("write a literal < as &lt; in <{e}> inside <{s}>"));
            }
        }
        Ok(b.len())
    }

    fn end_raw(&mut self, b: &[u8], p: usize, e: &str) -> Result<usize, Fail> {
        let (name, end) = end_tag(b, p)?;
        if name != e {
            return fail(p, format!("write the end tag as </{e}>"));
        }
        self.mode = Mode::Data;
        Ok(end)
    }

    fn raw(&mut self, b: &[u8], i: usize, e: &str) -> Result<usize, Fail> {
        let close = format!("</{e}");
        let Some(p) = (i..b.len()).find(|&p| starts_with(&b[p..], &close)) else {
            return fail(b.len(), format!("a <{e}> body must end with </{e}> in the same literal text"));
        };
        if let Some(c) = (e == "script").then(|| b[i..p].windows(4).position(|w| w == b"<!--")).flatten() {
            return fail(i + c, "a <script> body can't contain <!--");
        }
        self.end_raw(b, p, e)
    }

    fn value(&mut self, b: &[u8], i: usize) -> Result<usize, Fail> {
        let Mode::Tag(_, Some(a)) = &mut self.mode else { unreachable!() };
        let q = b[i..].iter().position(|&c| c == a.quote).map(|q| i + q);
        if a.kind == Kind::Url || a.kind == Kind::ResourceUrl {
            url_text(&mut a.url, &b[..q.unwrap_or(b.len())], i)?;
        }
        let Some(q) = q else { return Ok(b.len()) };
        self.mode = match core::mem::take(&mut self.mode) {
            Mode::Tag(t, _) => Mode::Tag(t, None),
            _ => unreachable!(),
        };
        after_quote(b, q)
    }

    fn tag(&mut self, b: &[u8], i: usize) -> Result<usize, Fail> {
        let Mode::Tag(tag, attr) = &mut self.mode else { unreachable!() };
        match b[i] {
            c if is_space(c) => return Ok(i + 1),
            b'/' if b.get(i + 1) == Some(&b'>') => return self.open(b, i + 2, true),
            b'/' => return Ok(i + 1),
            b'>' => return self.open(b, i + 1, false),
            b'=' => return fail(i, "= needs an attribute name before it in the same literal text"),
            _ => {}
        }
        let end = i + b[i..]
            .iter()
            .position(|&c| is_space(c) || matches!(c, b'/' | b'>' | b'='))
            .ok_or_else(|| (i, "an attribute name must end in the same literal text".to_string()))?;
        let name: Rc<str> = String::from_utf8_lossy(&b[i..end]).to_ascii_lowercase().into();
        if tag.attrs.contains(&name) {
            return fail(i, format!("duplicate attribute {name}"));
        }
        if tag.attrs.len() == MAX_ATTRS {
            return fail(i, too_many_attrs());
        }
        if &*tag.name == "meta" && &*name == "http-equiv" && tag.attrs.contains("content") {
            return fail(i, "write http-equiv before content");
        }
        let tag = Rc::make_mut(tag);
        tag.attrs.insert(name.clone());
        let Some(eq) = b[end..].iter().position(|&c| !is_space(c)).map(|j| end + j).filter(|&j| b[j] == b'=') else {
            return Ok(end);
        };
        let v = b[eq + 1..].iter().position(|&c| !is_space(c)).map_or(b.len(), |j| eq + 1 + j);
        match b.get(v) {
            None => fail(v, format!("quote the value of {name}: an unquoted value must end in the same literal text")),
            Some(&q @ (b'"' | b'\'')) => match b[v + 1..].iter().position(|&c| c == q) {
                Some(j) => {
                    literal(tag, &name, &b[v + 1..v + 1 + j]);
                    after_quote(b, v + 1 + j)
                }
                None => {
                    *attr = Some(Attr { kind: kind(tag, &name, &self.stack), name, quote: q, url: Url::default() });
                    self.value(b, v + 1)
                }
            },
            Some(_) => {
                let n = b[v..].iter().position(|&c| is_space(c) || c == b'>').ok_or_else(|| {
                    (v, format!("quote the value of {name}: an unquoted value must end in the same literal text"))
                })?;
                literal(tag, &name, &b[v..v + n]);
                Ok(v + n)
            }
        }
    }

    fn open(&mut self, b: &[u8], i: usize, closed: bool) -> Result<usize, Fail> {
        let Mode::Tag(tag, _) = core::mem::take(&mut self.mode) else { unreachable!() };
        match &*tag.name {
            "title" => self.mode = Mode::RcData("title"),
            "textarea" => self.mode = Mode::RcData("textarea"),
            // Inside svg or math, `/>` closes the element. A browser that has left them for HTML
            // ignores the `/` and reads what follows as the content, which is HTML either way.
            n if closed && matches!(self.stack.last(), Some(&("svg" | "math"))) && TEXT_ONLY.contains(&n) => {}
            n if !self.stack.is_empty() && TEXT_ONLY.contains(&n) => {
                self.mode = Mode::RcData(TEXT_ONLY.iter().find(|&&e| e == n).unwrap())
            }
            "script" if tag.json => self.mode = Mode::JsonHole,
            e @ ("script" | "style" | "iframe") => return self.raw(b, i, e),
            "svg" | "math" if closed => {}
            n => {
                if let Some(&e) = RESTRICTED.iter().find(|&&e| e == n) {
                    Rc::make_mut(&mut self.stack).push(e);
                }
            }
        }
        Ok(i)
    }

    pub fn no_hole(&self) -> Option<String> {
        match &self.mode {
            Mode::Tag(_, None) => Some("{{ }} can't be in a tag outside a quoted attribute value".to_string()),
            Mode::Tag(t, Some(a)) => match (a.kind, &a.url) {
                (Kind::Plain, _) => None,
                (Kind::None, _) => Some(format!("{{{{ }}}} can't be in attribute {} of <{}>", a.name, t.name)),
                (_, Url { other: Some(s), .. }) => Some(format!("{{{{ }}}} can't be in a URL with scheme {s:?}")),
                (Kind::ResourceUrl, u) if !u.start() && !u.fixed() => Some(format!(
                    "{{{{ }}}} in resource URL attribute {} needs literal text before it that fixes the origin, such as /x or https://host/",
                    a.name
                )),
                (Kind::Url | Kind::ResourceUrl, _) => None,
            },
            Mode::JsonEnd => Some(JSON_BODY.to_string()),
            Mode::Data | Mode::RcData(_) | Mode::JsonHole => None,
        }
    }

    pub fn no_block(&self) -> Option<String> {
        match &self.mode {
            Mode::Tag(_, Some(a)) if matches!(a.kind, Kind::Url | Kind::ResourceUrl) => {
                Some(format!("a block can't be in URL attribute {}", a.name))
            }
            Mode::JsonHole | Mode::JsonEnd => Some("a block can't be in a JSON script".to_string()),
            _ => None,
        }
    }

    pub fn hole(&self, h: Hole) -> Option<Escaper> {
        let text = h == Hole::Text;
        let url = h == Hole::Trusted(TrustedKind::Url);
        let resource = h == Hole::Trusted(TrustedKind::ResourceUrl);
        match &self.mode {
            Mode::JsonHole => Some(Escaper::Json),
            Mode::Tag(_, Some(a)) if a.kind == Kind::Url => match a.url.start() {
                true if url || resource => Some(Escaper::Normalise),
                true if text => Some(Escaper::Url),
                false if text => Some(Escaper::Component),
                _ => None,
            },
            Mode::Tag(_, Some(a)) if a.kind == Kind::ResourceUrl => match a.url.start() {
                true if resource => Some(Escaper::Normalise),
                false if text => Some(Escaper::ResourceComponent),
                _ => None,
            },
            Mode::Data if h == Hole::Trusted(TrustedKind::Html) && self.stack.is_empty() => Some(Escaper::Verbatim),
            _ if text || url || resource => Some(Escaper::Text),
            _ => None,
        }
    }

    pub fn filled(&mut self, esc: Escaper) {
        match &mut self.mode {
            Mode::Tag(_, Some(a)) => a.url.hole = true,
            Mode::JsonHole => self.mode = Mode::JsonEnd,
            Mode::Data => self.template |= esc == Escaper::Verbatim,
            _ => {}
        }
    }

    pub fn needs(&self) -> String {
        let what = match &self.mode {
            Mode::Data if self.stack.is_empty() => "a string, an integer, html, url or resourceUrl",
            Mode::Tag(_, Some(a)) if matches!(a.kind, Kind::Url | Kind::ResourceUrl) => {
                let (kind, what) = match (a.kind, a.url.start()) {
                    (Kind::Url, true) => ("URL", "a string, an integer, url or resourceUrl"),
                    (Kind::ResourceUrl, true) => ("resource URL", "a resourceUrl"),
                    (Kind::Url, false) => ("URL", "a string or an integer"),
                    _ => ("resource URL", "a string or an integer"),
                };
                let at = if a.url.start() { "at the start of" } else { "after the start of" };
                return format!("{{{{ }}}} {at} {kind} attribute {} needs {what}", a.name);
            }
            _ => "a string, an integer, url or resourceUrl",
        };
        format!("{{{{ }}}} in {} needs {what}", self.name())
    }
}

const JSON_BODY: &str = "a JSON script holds literal JSON, or one {{ }} and whitespace";

const NO_HOLE: [&str; 17] = [
    "style", "srcdoc", "srcset", "imagesrcset", "ping", "integrity", "sandbox", "allow", "csp", "http-equiv",
    "charset", "is", "attributename", "bind", "script", "hx-sse", "hx-ws",
];
const NO_HOLE_PREFIX: [&str; 13] = [
    "on", "xmlns", "x-", "v-", "ng-", "ng:", "wire:", "hx-on", "hx-vals", "hx-vars", "hx-headers", "hx-request",
    "hx-trigger",
];
/// Attributes whose URL htmx loads as HTML into the page, where scripts in it may run.
const SWAPPED: [&str; 7] = ["hx-get", "hx-post", "hx-put", "hx-patch", "hx-delete", "sse-connect", "ws-connect"];
const URL: [&str; 14] = [
    "href", "src", "action", "formaction", "cite", "poster", "background", "data", "manifest", "icon", "longdesc",
    "usemap", "profile", "classid",
];

fn kind(tag: &Tag, name: &str, stack: &[&str]) -> Kind {
    let el = &*tag.name;
    if matches!(el, "animate" | "set" | "animatemotion" | "animatetransform") {
        return Kind::None;
    }
    // A prefix of a framework applies to the whole name: x-on:click is a handler.
    let n = match name.strip_prefix("data-") {
        Some(n) => n,
        None => name.split_once(':').filter(|(ns, _)| !ns.is_empty()).map_or(name, |(_, n)| n),
    };
    if !n.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        || NO_HOLE.contains(&n)
        || NO_HOLE_PREFIX.iter().any(|p| n.starts_with(p) || name.starts_with(p))
        || (n == "type" && matches!(el, "script" | "link" | "object" | "embed"))
        || (matches!(n, "rel" | "as") && el == "link")
        || (n == "content" && el == "meta" && tag.attrs.contains("http-equiv"))
    {
        return Kind::None;
    }
    let resource = matches!(
        (el, n),
        ("script", "src" | "href")
            | ("iframe" | "frame" | "embed", "src")
            | ("object", "data" | "codebase")
            | ("base", "href")
    ) || (el == "link" && n == "href" && !tag.inert)
        || SWAPPED.contains(&n);
    let url = URL.contains(&n) || ["src", "uri", "url"].iter().any(|p| n.contains(p));
    let foreign = matches!(el, "svg" | "math") || stack.iter().any(|&e| matches!(e, "svg" | "math"));
    if resource || url && foreign {
        Kind::ResourceUrl
    } else if url {
        Kind::Url
    } else {
        Kind::Plain
    }
}

fn literal(tag: &mut Tag, name: &str, v: &[u8]) {
    let v = String::from_utf8_lossy(v).to_ascii_lowercase();
    match (&*tag.name, name) {
        ("script", "type") => {
            tag.json = matches!(v.trim_matches(is_space_char), "application/json" | "application/ld+json")
        }
        ("link", "rel") => {
            let inert =
                ["alternate", "author", "bookmark", "canonical", "help", "license", "me", "next", "prev", "search"];
            tag.inert = v.split(is_space_char).filter(|t| !t.is_empty()).all(|t| inert.contains(&t));
        }
        _ => {}
    }
}

impl Url {
    fn start(&self) -> bool {
        !self.hole && self.text.is_empty()
    }

    fn fixed(&self) -> bool {
        if self.hole { !self.text.is_empty() } else { fixes_origin(&self.text) }
    }
}

fn too_many_attrs() -> String {
    format!("a tag has more than {MAX_ATTRS} attributes")
}

/// Neither a hole nor a character reference may make a scheme. So up to the first `/`, `?` or `#`,
/// a `:` may not follow a hole, a scheme that [`is_scheme`] refuses forbids holes, and a `&` must
/// be `&amp;`.
fn url_text(u: &mut Url, b: &[u8], i: usize) -> Result<(), Fail> {
    let base = u.text.len();
    if !u.hole {
        u.text.push_str(&String::from_utf8_lossy(&b[i..]));
    }
    for p in i..b.len() {
        if u.path {
            break;
        }
        match b[p] {
            b'/' | b'?' | b'#' => u.path = true,
            b':' if u.hole => return fail(p, "a : after {{ }} in a URL needs a literal /, ? or # before it"),
            b':' if !u.colon => {
                u.colon = true;
                let scheme = &u.text[..base + p - i];
                if !is_scheme(scheme.as_bytes()) {
                    u.other = Some(scheme.to_string());
                }
            }
            b'&' if !b[p..].starts_with(b"&amp;") => {
                return fail(p, "write a literal & before a URL's first /, ? or # as &amp;")
            }
            _ => {}
        }
    }
    Ok(())
}

/// Whether `s` fixes the origin of a URL. The browser drops tabs and newlines anywhere in a URL,
/// and a character reference may hide a `/`.
fn fixes_origin(s: &str) -> bool {
    let s: Vec<u8> = s.bytes().filter(|c| !matches!(c, b'\t' | b'\n' | b'\r')).collect();
    if let [b'/', c, ..] = s.as_slice() {
        return !matches!(c, b'/' | b'\\' | b'&');
    }
    ["http://", "https://"].iter().any(|p| {
        let rest = if starts_with(&s, p) { &s[p.len()..] } else { return false };
        let host = rest.iter().position(|&c| c == b'/').map_or(&[][..], |n| &rest[..n]);
        !host.is_empty() && host.iter().all(|&c| c.is_ascii_alphanumeric() || b".-:[]".contains(&c))
    })
}

fn after_quote(b: &[u8], q: usize) -> Result<usize, Fail> {
    if q + 1 == b.len() {
        return fail(q + 1, "write a space after the closing quote");
    }
    Ok(q + 1)
}

fn is_space_char(c: char) -> bool {
    c.is_ascii() && is_space(c as u8)
}

fn comment(b: &[u8], p: usize) -> Result<usize, Fail> {
    let body = &b[p + 4..];
    if body.starts_with(b">") {
        return Ok(p + 5);
    }
    if body.starts_with(b"->") {
        return Ok(p + 6);
    }
    let end = (0..body.len()).find_map(|j| {
        let r = &body[j..];
        (r.starts_with(b"-->")).then_some(3).or(r.starts_with(b"--!>").then_some(4)).map(|n| j + n)
    });
    match end {
        Some(e) => Ok(p + 4 + e),
        None => fail(p, "a comment must end in the same literal text"),
    }
}

fn doctype(b: &[u8], p: usize) -> Result<usize, Fail> {
    let mut i = p + "<!doctype".len();
    let ws = |i: usize| i + b[i..].iter().position(|&c| !is_space(c)).unwrap_or(b.len() - i);
    let j = ws(i);
    if j > i && starts_with(&b[j..], "html") {
        i = ws(j + 4);
        if b.get(i) == Some(&b'>') {
            return Ok(i + 1);
        }
    }
    fail(p, "write the doctype as <!DOCTYPE html>")
}

fn end_tag(b: &[u8], p: usize) -> Result<(String, usize), Fail> {
    let split = || (p, "an end tag must end in the same literal text".to_string());
    let n = b[p + 2..].iter().position(|&c| is_space(c) || c == b'/' || c == b'>').ok_or_else(split)?;
    let name = String::from_utf8_lossy(&b[p + 2..p + 2 + n]).to_ascii_lowercase();
    let i = p + 2 + n;
    let i = i + b[i..].iter().position(|&c| !is_space(c)).ok_or_else(split)?;
    if b[i] != b'>' {
        return fail(p, format!("write the end tag as </{name}>"));
    }
    Ok((name, i + 1))
}

#[cfg(test)]
#[test]
fn kinds() {
    use Kind::*;
    let cases = [
        ("a", "href", "", Url),
        ("img", "data-src", "", Url),
        ("a", "xlink:href", "", Url),
        ("div", "data-api-url", "", Url),
        ("object", "codebase", "", ResourceUrl),
        ("script", "src", "", ResourceUrl),
        ("link", "href", "", ResourceUrl),
        ("link", "href", "rel", Url),
        ("base", "href", "", ResourceUrl),
        ("a", "href", "svg", ResourceUrl),
        ("svg", "href", "", ResourceUrl),
        ("a", "title", "", Plain),
        ("a", "data-x", "", Plain),
        ("a", "xmlns:x", "", None),
        ("p", "data-xmlns", "", None),
        ("a", "@click", "", None),
        ("a", "x-on:click", "", None),
        ("a", ":href", "", None),
        ("button", "hx-get", "", ResourceUrl),
        ("button", "data-hx-delete", "", ResourceUrl),
        ("button", "hx-trigger", "", None),
        ("button", "data-hx-request", "", None),
        ("button", "hx-target", "", Plain),
        ("button", "hx-push-url", "", Url),
        ("p", "data-bind", "", None),
        ("p", "data-script", "", None),
        ("p", "ng:click", "", None),
        ("p", "wire:click", "", None),
        ("meta", "content", "", Plain),
        ("meta", "content", "http-equiv", None),
        ("link", "as", "", None),
        ("embed", "type", "", None),
        ("input", "type", "", Plain),
    ];
    for (el, name, ctx, want) in cases {
        let attrs = (ctx == "http-equiv").then(|| ctx.into()).into_iter().collect();
        let tag = Tag { name: el.into(), attrs, json: false, inert: ctx == "rel" };
        let stack: &[&str] = if ctx == "svg" { &["svg"] } else { &[] };
        assert_eq!(kind(&tag, name, stack), want, "<{el} {name}> {ctx}");
    }
}
