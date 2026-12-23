use std::cell::{Cell, RefCell};

use crate::{Budget, Limits};
use crate::common::given::{self, Host};
use crate::common::sets::{self, main_of};

use html5ever::tendril::TendrilSink;
use html5ever::tree_builder::TreeBuilderOpts;
use html5ever::{parse_document, ParseOpts};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

use super::{Mode, State};
use crate::formats::program::Escaper;
use crate::html::{Url, UrlRef};
use crate::templates::Instance;
use crate::view::Str;

const CASES: u64 = 20000;

thread_local! {
    static SEEN: RefCell<Vec<(u32, State, Escaper)>> = const { RefCell::new(Vec::new()) };
    static UNCACHED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn seen(at: u32, state: &State, esc: Escaper) {
    SEEN.with(|s| s.borrow_mut().push((at, state.clone(), esc)));
}

pub(crate) fn uncached() -> bool {
    UNCACHED.get()
}

fn last_seen() -> Vec<(u32, State, Escaper)> {
    let mut seen = SEEN.with(|s| s.take());
    seen.reverse();
    seen.sort_by_key(|s| s.0);
    seen.dedup_by_key(|s| s.0);
    seen
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, p: usize) -> bool {
        self.below(100) < p
    }

    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hole {
    Str,
    Html,
    Url,
    ResourceUrl,
    Call,
}

const TAGS: &[&str] = &[
    "p", "div", "span", "a", "b", "i", "table", "tr", "td", "tbody", "caption", "col", "colgroup", "form", "input",
    "img", "br", "link", "meta", "base", "script", "style", "iframe", "title", "textarea", "svg", "math", "select",
    "option", "optgroup", "noscript", "template", "object", "embed", "area", "video", "source", "button", "ul", "li",
    "h1", "pre", "html", "head", "body", "foreignObject", "desc", "mi", "mo", "mtext", "annotation-xml", "path",
    "use", "image", "animate", "set", "font", "details", "dialog", "nobr", "applet", "marquee", "keygen", "mglyph",
    "malignmark", "a", "p", "svg", "math", "template", "select", "noscript", "title", "textarea", "svg", "math",
    "select", "noscript", "template", "mtext", "foreignObject", "a", "link", "script",
];
const TRICKY: &[&str] = &[
    "template", "col", "colgroup", "title", "textarea", "noscript", "svg", "math", "select", "foreignObject", "mtext",
    "desc", "table", "script", "link", "meta", "style", "iframe", "p", "a", "annotation-xml", "option", "mi", "base",
];
const REJECTED: &[&str] = &["frameset", "xmp", "plaintext", "listing", "noembed", "noframes", "frame"];
const VOID: &[&str] =
    &["br", "img", "input", "link", "meta", "base", "col", "area", "source", "embed", "keygen", "frame", "image"];
const RAW: &[&str] = &["script", "style", "iframe", "xmp", "noembed", "noframes", "plaintext", "title", "textarea"];
const ATTRS: &[&str] = &[
    "title", "class", "id", "alt", "value", "name", "lang", "data-x", "href", "src", "action", "formaction", "data",
    "poster", "cite", "xlink:href", "data-src", "data-url", "codebase", "to", "values", "from", "begin", "target",
    "color", "face", "hx-get", "size", "encoding", "definitionurl", "selected", "TITLE", "Href", "for", "background", "href",
    "src", "content", "type", "rel", "as", "xlink:title", "data-href", "x", "d",
];
const NO_HOLE: &[&str] = &[
    "srcdoc", "onclick", "onerror", "style", "http-equiv", "charset", "is", "xmlns", "xmlns:xlink", "x-on:click",
    ":href", "@click", "ng-click", "hx-on", "hx-trigger", "data-bind", "attributename", "srcset", "ping", "sandbox", "onload", "ONCLICK",
];
const VALUES: &[&str] = &[
    "", "a", " ", "https://h/", "http://h/x", "/x/", "//h/", "/", "?q=", "#f", "javascript:", "data:", "java",
    "script:", "mailto:", "tel:", ":", "&amp;", "&", "&#58;", "&colon;", "\t", "x y", "application/json",
    "text/html", "stylesheet", "alternate", "refresh", "0;url=", ">", "<", "\"", "'", "`", "/\\", "&#47;", "\n",
    "importmap", "module", "icon", "</noscript>", "</title>", "\"><x y=\"",
];
const SOUP: &[&str] = &[
    "<", "</", ">", "/", "/>", "\"", "'", "=", " ", "\t", "\n", "a", "p", "b", "x", "title", "textarea", "script",
    "style", "noscript", "template", "col", "svg", "math", "select", "img", "onerror", "href", "src", "type", "<!--",
    "-->", "--!>", "!", "?", "&", "&lt;", "#", ":", "javascript", "application/json", "</noscript", "</title",
    "</script", "<col", "<template", "<svg", "<title", "<textarea", "<!DOCTYPE html>", "<mtext", "<foreignObject",
    "</template", "<table", "<a", "<p", "\x0c", "-", "--",
];
const TEXT: &[&str] = &["x", " ", "\n", "a &lt; b", "&amp;", "&", ">", "&#60;", "\u{a0}", "é", "&lt;/p&gt;", "\t"];
const RAW_BODY: &[&str] = &["a < b", "x", "</scr", "<!--", "{}", "</style>", "</title>", "</p>", "<p>"];
const JUNK: &[&str] = &[
    "</p>", "<col>", "</noscript>", "<svg/>", "<math/>", "<br/>", "</template>", "</select>", "<", "</svg>",
    "</math>", "<p/>", "</table>", "</title>", "</b>", "</body>", "</html>", "<!DOCTYPE html>", "<![CDATA[x]]>",
    "<?x>", "<!x>", "</ x>", "</>", "<colgroup>", "</td>", "<tr>", "<td>", "<hr>", "</a>", "</textarea>", "</script>",
    "</style>", "<!-- x -->", "<!---->", "<!--x--!>", "<!-->", "<select>", "<template>", "<svg>", "<math>", "<table>",
    "<noscript>", "<title>", "<textarea>", "<mi>", "<foreignObject>", "<option>", "<desc>", "<p>", "<a>",
];
const JSON_TYPES: &[&str] =
    &["application/json", "application/ld+json", " Application/JSON ", "importmap", "module", "text/json"];
const HTML: &[&str] = &[
    "<b>{m}</b>",
    "<template><b>{m}</b>",
    "<table><b>{m}</b>",
    "<p><b>{m}</b>",
    "<a href=\"/x\"><b>{m}</b>",
    "<pre><b>{m}</b>",
    "<option><b>{m}</b>",
    "<select></select><b>{m}</b><colgroup>",
];

const HOSTILE: &[&str] = &[
    "<script>alert(1)</script>",
    "\"><img src=x onerror=alert(1)>",
    "' onmouseover='x",
    "</title><svg onload=x>",
    "javascript:alert(1)",
    " JaVaScRiPt:x",
    "\tjavascript:x",
    "java\nscript:x",
    "data:text/html,<x>",
    "//evil.example/x",
    "/\\evil",
    "\\\\evil",
    "&lt;b&gt;",
    "&#x3c;x&#62;",
    "--><x>",
    "<!--",
    "</noscript><img src=x onerror=1>",
    "</textarea><x>",
    "</script><x>",
    "]]><x>",
    "<![CDATA[x",
    "\0<x>",
    "\u{2028}x\u{1b}",
    "`${x}`",
    "a b=c",
    "x=y",
    "{{ s }}",
    "%2f%2fevil",
    "&#58;",
    "about:blank",
    "?x=<y>",
    "#\"><x>",
    "<x y=\"z\">",
    "<svg><x>",
    "<math><mi><x>",
    "/></b><x",
    "<col><style>",
    "</select><x>",
    "vbscript:x",
    "..",
    ".x",
    "https://evil/",
    "<plaintext>",
    "<p onclick=x>",
    "&quot;><x>",
];

struct Gen {
    rng: Rng,
    src: String,
    holes: Vec<Hole>,
    define: bool,
    in_define: bool,
    depth: u32,
}

impl Gen {
    fn new(seed: u64) -> Gen {
        let mut rng = Rng(seed);
        let define = rng.chance(40);
        let depth = 1 + rng.below(4) as u32;
        Gen { rng, src: String::new(), holes: Vec::new(), define, in_define: false, depth }
    }

    fn source(mut self) -> (String, Vec<Hole>) {
        self.src.push_str("{% define main %}");
        if self.rng.chance(20) {
            self.src.push_str("<!DOCTYPE html>");
        }
        self.content(0);
        self.src.push_str("{% end %}");
        if self.define {
            self.in_define = true;
            self.src.push_str("{% define q() %}");
            self.content(1);
            self.src.push_str("{% end %}");
        }
        (self.src, self.holes)
    }

    fn content(&mut self, depth: u32) {
        for _ in 0..1 + self.rng.below(2 + self.depth as usize) {
            match self.rng.below(20) {
                0..=3 => self.text(),
                4..=7 => self.hole(true),
                8..=13 if depth < self.depth => self.element(depth),
                14 if depth < self.depth => {
                    self.src.push_str("{% if site.c %}");
                    self.content(depth + 1);
                    if self.rng.chance(50) {
                        self.src.push_str("{% else %}");
                        self.content(depth + 1);
                    }
                    self.src.push_str("{% end %}");
                }
                15 if depth < self.depth => {
                    self.src.push_str("{% for x in site.l %}");
                    self.content(depth + 1);
                    self.src.push_str("{% end %}");
                }
                16 => self.junk(),
                17 => {
                    for _ in 0..1 + self.rng.below(10) {
                        let t = self.rng.pick(SOUP);
                        self.src.push_str(t);
                    }
                }
                _ => self.text(),
            }
        }
    }

    fn junk(&mut self) {
        for _ in 0..1 + self.rng.below(4) {
            let j = self.rng.pick(JUNK);
            self.src.push_str(j);
        }
    }

    fn text(&mut self) {
        let t = self.rng.pick(TEXT);
        self.src.push_str(t);
    }

    fn hole(&mut self, data: bool) {
        let h = match self.rng.below(10) {
            0..=5 => Hole::Str,
            6 if data => Hole::Html,
            7 => Hole::Url,
            8 => Hole::ResourceUrl,
            _ if data && self.define && !self.in_define => Hole::Call,
            _ => Hole::Str,
        };
        let n = self.holes.len();
        self.holes.push(h);
        match h {
            Hole::Call => self.src.push_str("{{ q() }}"),
            _ => self.src.push_str(&format!("{{{{ site.g{n} }}}}")),
        }
    }

    fn element(&mut self, depth: u32) {
        let tag = match self.rng.below(100) {
            0..=2 => self.rng.pick(REJECTED),
            3..=50 => self.rng.pick(TRICKY),
            _ => self.rng.pick(TAGS),
        };
        let name = if self.rng.chance(10) { tag.to_uppercase() } else { tag.to_string() };
        self.src.push('<');
        self.src.push_str(&name);
        let json = tag == "script" && self.rng.chance(60);
        if json {
            let t = self.rng.pick(JSON_TYPES);
            self.src.push_str(&format!(" type=\"{t}\""));
        }
        for _ in 0..self.rng.below(4) {
            self.attr();
        }
        if self.rng.chance(1) {
            self.src.push(' ');
            self.hole(false);
        }
        if self.rng.chance(10) {
            self.cross(tag, &name, json, depth);
        }
        let end = self.rng.pick(&[">", ">", ">", " >", "/>", " />"]);
        self.src.push_str(end);
        if VOID.contains(&tag) {
            return;
        }
        if tag == "template" && self.rng.chance(30) {
            let t = self.rng.pick(&["<col>", "<colgroup>", "<colgroup><col>", "<caption>", "<tr>", "<td>"]);
            self.src.push_str(t);
        }
        if TRICKY[..13].contains(&tag) && self.rng.chance(50) {
            self.junk();
        }
        if json {
            self.src.push_str(self.rng.pick(&["", " ", "\n"]));
            self.hole(true);
            self.src.push_str(self.rng.pick(&["", " ", "\n"]));
        } else if RAW.contains(&tag) && !matches!(tag, "title" | "textarea") && self.rng.chance(70) {
            let b = self.rng.pick(RAW_BODY);
            self.src.push_str(b);
        } else {
            self.content(depth + 1);
        }
        if self.rng.chance(85) {
            self.src.push_str(&format!("</{name}>"));
        }
    }

    fn cross(&mut self, tag: &str, name: &str, json: bool, depth: u32) {
        let own = match tag {
            "meta" => "content",
            "link" | "base" | "a" => "href",
            "script" | "iframe" => "src",
            _ => "title",
        };
        let open = self.rng.chance(40).then(|| if self.rng.chance(50) { own } else { self.rng.pick(ATTRS) });
        if let Some(a) = open {
            self.src.push_str(&format!(" {a}=\""));
        }
        let block = self.rng.pick(&[" {% for x in site.l %}", " {% if site.c %}", " {% if site.c %}{% else %}"]);
        self.src.push_str(block);
        if open.is_some() {
            self.src.push('"');
        }
        self.src.push('>');
        if json {
            self.hole(true);
        } else if RAW.contains(&tag) && !matches!(tag, "title" | "textarea") {
            let b = self.rng.pick(RAW_BODY);
            self.src.push_str(b);
        } else if !VOID.contains(&tag) && self.rng.chance(50) {
            self.content(depth + 1);
        }
        if !VOID.contains(&tag) {
            self.src.push_str(&format!("</{name}>"));
        }
        self.src.push_str(&format!("<{name}"));
        match tag {
            "script" if self.rng.chance(70) => {
                let t = self.rng.pick(JSON_TYPES);
                self.src.push_str(&format!(" type=\"{t}\""));
            }
            "link" if self.rng.chance(70) => {
                let r = self.rng.pick(&["stylesheet", "alternate", "icon", "next"]);
                self.src.push_str(&format!(" rel=\"{r}\""));
            }
            "meta" if self.rng.chance(70) => self.src.push_str(" http-equiv=\"refresh\""),
            _ => {}
        }
        for _ in 0..self.rng.below(3) {
            self.attr();
        }
        match open {
            Some(a) => {
                self.src.push_str(&format!(" {a}=\"{{% end %}}"));
                self.hole(false);
                self.src.push_str("\" ");
            }
            None => self.src.push_str(" {% end %}"),
        }
    }

    fn attr(&mut self) {
        self.src.push(' ');
        let cond = self.rng.chance(15);
        if cond {
            self.src.push_str("{% if site.c %}");
        }
        let no_hole = self.rng.chance(10);
        let name = self.rng.pick(if no_hole { NO_HOLE } else { ATTRS });
        self.src.push_str(name);
        let holes = if no_hole { 1 } else { 5 };
        match self.rng.below(10) {
            0 => {}
            1 => {
                self.src.push('=');
                if self.rng.chance(70) {
                    let v = self.rng.pick(&["x", "a/b", "javascript:x", "/x", "application/json"]);
                    self.src.push_str(v);
                } else {
                    self.hole(false);
                }
            }
            n => {
                let q = if n < 7 { '"' } else { '\'' };
                self.src.push('=');
                self.src.push(q);
                let url = is_url(&name.to_ascii_lowercase());
                if url && self.rng.chance(50) {
                    let v = self.rng.pick(&["/x/", "https://h/", "http://h:1/a?", "/", "#"]);
                    self.src.push_str(v);
                }
                for _ in 0..self.rng.below(4) {
                    match self.rng.below(10) {
                        n if n < 9 - holes => {
                            let v = self.rng.pick(VALUES);
                            self.src.push_str(v);
                        }
                        n if n < 9 => self.hole(false),
                        _ if url && self.rng.chance(80) => {}
                        _ => {
                            let v = self.rng.pick(VALUES);
                            self.src.push_str(&format!("{{% if site.c %}}{v}{{% end %}}"));
                        }
                    }
                }
                self.src.push(q);
            }
        }
        if cond {
            self.src.push_str(" {% end %}");
        }
    }
}

#[derive(Debug)]
enum Item {
    El(&'static str, String, Vec<(String, String)>),
    Text(String),
    Comment(String),
    Up,
}

fn parse(html: &str, scripting: bool) -> Vec<Item> {
    let opts = ParseOpts {
        tree_builder: TreeBuilderOpts { scripting_enabled: scripting, ..Default::default() },
        ..Default::default()
    };
    let dom = parse_document(RcDom::default(), opts).one(html);
    let mut out = Vec::new();
    walk(&dom.document, &mut out);
    out
}

fn walk(h: &Handle, out: &mut Vec<Item>) {
    match &h.data {
        NodeData::Element { name, attrs, template_contents, .. } => {
            let ns = match &*name.ns {
                "http://www.w3.org/1999/xhtml" => "html",
                "http://www.w3.org/2000/svg" => "svg",
                "http://www.w3.org/1998/Math/MathML" => "math",
                _ => "other",
            };
            let attrs = attrs
                .borrow()
                .iter()
                .map(|a| {
                    let n = match &a.name.prefix {
                        Some(p) => format!("{p}:{}", a.name.local),
                        None => a.name.local.to_string(),
                    };
                    (n, a.value.to_string())
                })
                .collect();
            out.push(Item::El(ns, name.local.to_string(), attrs));
            if let Some(t) = template_contents.borrow().as_ref() {
                walk(t, out);
            }
        }
        NodeData::Text { contents } => out.push(Item::Text(contents.borrow().to_string())),
        NodeData::Comment { contents } => out.push(Item::Comment(contents.to_string())),
        _ => {}
    }
    for c in h.children.borrow().iter() {
        walk(c, out);
    }
    if matches!(h.data, NodeData::Element { .. }) {
        out.push(Item::Up);
    }
}

fn marker(k: usize) -> String {
    format!("zq{k}x")
}

fn markers(s: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find("zq") {
        rest = &rest[i + 2..];
        let n = rest.bytes().take_while(u8::is_ascii_digit).count();
        if n > 0 && rest.as_bytes().get(n) == Some(&b'x') {
            out.push(rest[..n].parse().unwrap());
        }
    }
    out
}

fn misplaced(items: &[Item], want: &[(State, Escaper)], scripting: bool, json_call: bool) -> Vec<String> {
    let mut bad = Vec::new();
    let mut open = Vec::new();
    for it in items {
        match it {
            Item::El(ns, name, attrs) => {
                if name.contains("zq") {
                    bad.push(format!("a marker in element name {ns}:{name}"));
                }
                for (k, v) in attrs {
                    if k.contains("zq") {
                        bad.push(format!("a marker in attribute name {k} of {ns}:{name}"));
                    }
                    for m in markers(v) {
                        let (state, _) = &want[m];
                        let foreign = foreign(state) || matches!(name.as_str(), "svg" | "math");
                        let ok = match &state.mode {
                            Mode::Tag(t, Some(a)) => {
                                // The browser renames <image> to img.
                                (name.eq_ignore_ascii_case(&t.name) || (name.as_str(), &*t.name) == ("img", "image"))
                                    && k.eq_ignore_ascii_case(&a.name)
                                    && (*ns == "html" || foreign)
                            }
                            _ => false,
                        };
                        if !ok {
                            bad.push(format!("hole {m} ({}) in attribute {k} of {ns}:{name}", state.name()));
                        }
                        if no_hole(name, &k.to_ascii_lowercase(), attrs) {
                            bad.push(format!("hole {m} in attribute {k} of {ns}:{name}, which takes none"));
                        }
                    }
                }
                open.push(it);
            }
            Item::Up => {
                open.pop();
            }
            Item::Comment(t) if t.contains("zq") => bad.push(format!("a marker in a comment: {t:?}")),
            Item::Comment(_) => {}
            Item::Text(t) => {
                for m in markers(t) {
                    let (state, esc) = &want[m];
                    let (ns, name, attrs) = match open.last() {
                        Some(Item::El(ns, name, attrs)) => (*ns, name.as_str(), attrs.as_slice()),
                        _ => ("html", "", &[][..]),
                    };
                    let raw_noscript = scripting && state.stack.contains(&"noscript") && (ns, name) == ("html", "noscript");
                    let data = || {
                        let raw = ns == "html"
                            && (RAW.contains(&name)
                                || name == "noscript" && scripting && !state.stack.contains(&"noscript"));
                        !raw && (ns == "html" || foreign(state))
                    };
                    let json = (ns, name) == ("html", "script")
                        && attrs.iter().any(|(k, v)| {
                            k == "type"
                                && matches!(
                                    v.trim_matches(|c: char| c.is_ascii_whitespace()).to_ascii_lowercase().as_str(),
                                    "application/json" | "application/ld+json"
                                )
                        });
                    let ok = raw_noscript || json_call && json || match &state.mode {
                        Mode::Data if *esc == Escaper::Verbatim => (ns, name) == ("html", "b"),
                        Mode::Data => data(),
                        // Inside svg, math, select and noscript the browser may not read one of
                        // these as an element. Its text, which has no <, is then the text of the
                        // element around it.
                        Mode::RcData(e) => name.eq_ignore_ascii_case(e) || !state.stack.is_empty() && data(),
                        Mode::JsonHole => json,
                        _ => false,
                    };
                    if !ok {
                        bad.push(format!("hole {m} ({}) in text of {ns}:{name}", state.name()));
                    }
                }
            }
        }
    }
    bad
}

fn no_hole(el: &str, name: &str, attrs: &[(String, String)]) -> bool {
    let n = name.strip_prefix("data-").unwrap_or(name);
    let n = n.rsplit(':').next().unwrap();
    const NAMES: &[&str] = &[
        "style", "srcdoc", "srcset", "imagesrcset", "ping", "integrity", "sandbox", "allow", "csp", "http-equiv",
        "charset", "is", "attributename",
    ];
    NAMES.contains(&n)
        || ["on", "xmlns", "x-", "v-", "ng-", "hx-on", "hx-vals", "hx-headers"].iter().any(|p| n.starts_with(p) || name.starts_with(p))
        || name.contains(['@', ':']) && !name.starts_with("xlink:") && !name.starts_with("xml:")
        || matches!(el, "animate" | "set" | "animateMotion" | "animateTransform")
        || n == "type" && matches!(el, "script" | "link" | "object" | "embed")
        || matches!(n, "rel" | "as") && el == "link"
        || n == "content" && el == "meta" && attrs.iter().any(|(k, _)| k.eq_ignore_ascii_case("http-equiv"))
}

fn foreign(state: &State) -> bool {
    state.stack.iter().any(|e| matches!(*e, "svg" | "math"))
}

fn skeleton(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|it| match it {
            Item::El(ns, n, a) => {
                Some(format!("<{ns}:{n} {}>", a.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(" ")))
            }
            Item::Up => Some("/".to_string()),
            Item::Comment(_) => Some("<!---->".to_string()),
            Item::Text(_) => None,
        })
        .collect()
}

fn is_url(name: &str) -> bool {
    let n = name.strip_prefix("xlink:").unwrap_or(name);
    const URL: &[&str] = &[
        "href", "src", "action", "formaction", "cite", "poster", "background", "data", "manifest", "icon",
        "longdesc", "usemap", "profile", "classid",
    ];
    URL.contains(&n) || ["src", "uri", "url"].iter().any(|p| n.contains(p))
}

fn is_resource(ns: &str, el: &str, name: &str, attrs: &[(String, String)]) -> bool {
    let inert = |v: &str| {
        let inert = ["alternate", "author", "bookmark", "canonical", "help", "license", "me", "next", "prev", "search"];
        v.split_ascii_whitespace().all(|t| inert.contains(&t.to_ascii_lowercase().as_str()))
    };
    ns != "html" && is_url(name)
        || matches!(
            (el, name),
            ("script", "src" | "href")
                | ("iframe" | "frame" | "embed", "src")
                | ("object", "data" | "codebase")
                | ("base", "href")
        )
        || (el, name) == ("link", "href") && !attrs.iter().any(|(k, v)| k == "rel" && inert(v))
}

/// The URL `v` as the browser reads it, in lower case: without tabs, LF, CR and leading C0 controls
/// and spaces, and with `\` as `/`.
fn url(v: &str) -> String {
    let v: String = v.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    v.trim_start_matches(|c: char| c <= ' ').replace('\\', "/").to_ascii_lowercase()
}

fn scheme(u: &str) -> Option<&str> {
    let i = u.find([':', '/', '?', '#'])?;
    let s = &u[..i];
    let ok = u.as_bytes()[i] == b':'
        && s.bytes().next().is_some_and(|c| c.is_ascii_alphabetic())
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(&c));
    ok.then_some(s)
}

fn origin(u: &str) -> String {
    let (s, rest) = match scheme(u) {
        Some(s) => (s, &u[s.len() + 1..]),
        None if u.starts_with("//") => ("", u),
        None => return String::new(),
    };
    let rest = rest.trim_start_matches('/');
    let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    format!("{s}//{host}")
}

fn url_changes(a: &[Item], b: &[Item]) -> Vec<String> {
    let mut bad = Vec::new();
    let els = |items: &'_ [Item]| -> Vec<_> {
        items
            .iter()
            .filter_map(|it| match it {
                Item::El(ns, n, at) => Some((*ns, n.clone(), at.clone())),
                _ => None,
            })
            .collect()
    };
    for ((ns, el, xs), (_, _, ys)) in els(a).iter().zip(els(b).iter()) {
        for ((k, x), (_, y)) in xs.iter().zip(ys) {
            let k = k.to_ascii_lowercase();
            let resource = is_resource(ns, el, &k, xs);
            if !is_url(&k) && !resource {
                continue;
            }
            let (x, y) = (url(x), url(y));
            let safe = |s| matches!(s, None | Some("http" | "https" | "mailto" | "tel"));
            if scheme(&x) != scheme(&y) && !safe(scheme(&y)) && !y.starts_with("about:invalid#laze") {
                bad.push(format!("attribute {k} of {ns}:{el} went from {x:?} to {y:?}"));
            }
            if resource && origin(&x) != origin(&y) {
                bad.push(format!("resource URL {k} of {ns}:{el} went from {x:?} to {y:?}"));
            }
        }
    }
    bad
}

#[derive(Default, Debug)]
struct Counts {
    cases: u64,
    accepted: u64,
    renders: u64,
    markers: u64,
    escapers: [u64; 7],
    restricted: u64,
}

fn case(schema: &str, seed: u64, counts: &mut Counts, bad: &mut Vec<String>) {
    let (src, holes) = Gen::new(seed).source();
    counts.cases += 1;
    let names: Vec<String> = (0..holes.len()).map(|k| format!("g{k}")).collect();
    let mut values = vec![r#""c":"bool""#.to_string(), r#""l":{"$type":"list","of":"string"}"#.to_string()];
    for (n, h) in names.iter().zip(&holes) {
        let t = match h {
            Hole::Str | Hole::Call => "string",
            Hole::Html => "html.html",
            Hole::Url => "html.url",
            Hole::ResourceUrl => "html.resourceUrl",
        };
        values.push(format!("{n:?}:{t:?}"));
    }
    let doc = sets::doc(&format!(r#""site":{{"$type":"interface",{}}}"#, values.join(",")), &["site"], &main_of("html.html"));
    let texts = [("example:set".to_string(), doc.into_bytes()), ("example:case".to_string(), schema.as_bytes().to_vec())];
    let l = crate::common::loader::leak(&texts[0].1, &texts).unwrap();
    SEEN.with(|s| s.borrow_mut().clear());
    let Ok(program) = crate::common::sets::compile(super::super::Mode::Html, l, &[("main.tmpl", &src)]) else { return };
    let mut all = Vec::new();
    crate::common::schemas::add(l, &mut all);
    let set = super::super::Set::load(&program, &all).unwrap();
    counts.accepted += 1;
    let seen = last_seen();
    assert_eq!(seen.len(), holes.len(), "{src}");
    let want: Vec<(State, Escaper)> = seen.into_iter().map(|(_, s, e)| (s, e)).collect();
    for (s, e) in &want {
        counts.escapers[*e as usize] += 1;
        counts.restricted += !s.stack.is_empty() as u64;
    }

    let json_call = holes.iter().zip(&want).any(|(h, (s, _))| *h == Hole::Call && s.mode == Mode::JsonHole);
    let mut rng = Rng(!seed);
    for (c, n) in [(true, 1 + rng.below(2)), (false, rng.below(3))] {
        let (mut marked, mut hostile) = (Vec::new(), Vec::new());
        for (k, h) in holes.iter().enumerate() {
            let m = marker(k);
            let bad = rng.pick(HOSTILE).to_string();
            let (a, b) = match h {
                Hole::Str | Hole::Call => ((m, false), (bad, false)),
                Hole::Html => {
                    let v = rng.pick(HTML).replace("{m}", &m);
                    ((v.clone(), false), (v, false))
                }
                Hole::Url => ((m, false), (bad, true)),
                Hole::ResourceUrl => ((m.clone(), false), (m, false)),
            };
            marked.push(a);
            hostile.push(b);
        }
        let limits = Limits { steps: 1 << 20, bytes: 1 << 24, output: 1 << 20, depth: 16 };
        let site = l.interface("site").unwrap();
        let render = |given: &[(String, bool)]| {
            let host = Host {
                interface: site,
                answer: Box::new(move |name, _, call| {
                    call.out.clear();
                    match name {
                        "c" => return Ok(c as u64),
                        "l" => return given::give(site.at(site.members().get(site.member("l").unwrap()).type_().get().unwrap()), &format!("{:?}", vec!["x"; n]), call),
                        _ => {}
                    }
                    let k: usize = name[1..].parse().unwrap();
                    let r = call.out.alloc::<Str>()?;
                    match &given[k] {
                        (v, true) => {
                            let u = UrlRef::sanitize(call.out, v)?;
                            call.out.at(call.out.ref_at::<Url>(r.off())).set(u);
                        }
                        (v, false) => {
                            let s = call.out.alloc_str(v)?;
                            call.out.at(r).set(s);
                        }
                    }
                    Ok(0)
                }),
            };
            let instance = Instance::new(&set, &[&host]).map_err(|e| e.to_string())?;
            sets::render(&instance.export("page").unwrap(), "main", &[], Budget::Fixed(limits)).map(|r| r.0).map_err(|e| e.to_string())
        };
        let (Ok(a), Ok(b)) = (render(&marked), render(&hostile)) else { continue };
        counts.renders += 1;
        counts.markers += markers(&a).len() as u64;
        for scripting in [false, true] {
            let (x, y) = (parse(&a, scripting), parse(&b, scripting));
            let mut found = misplaced(&x, &want, scripting, json_call);
            let (sx, sy) = (skeleton(&x), skeleton(&y));
            if sx != sy {
                let i = sx.iter().zip(&sy).position(|(p, q)| p != q).unwrap_or(sx.len().min(sy.len()));
                found.push(format!(
                    "hostile values changed the elements at {i}: {:?} became {:?}",
                    sx.get(i),
                    sy.get(i)
                ));
            } else {
                found.extend(url_changes(&x, &y));
            }
            if !found.is_empty() {
                bad.push(format!(
                    "case {seed}, c = {c}, l has {n}, scripting {scripting}:\n  template {src:?}\n  marked   {a:?}\n  hostile  {b:?}\n  {}",
                    found.join("\n  ")
                ));
                return;
            }
        }
    }
}

#[test]
fn html_fuzz() {
    let cases = std::env::var("LAZE_HTML_FUZZ").map_or(CASES, |n| n.parse().expect("LAZE_HTML_FUZZ is a count"));
    let schema = r#"{"$schema": "laze:schema", "$package": "example:case", "x": "string"}"#;
    let mut counts = Counts::default();
    let mut bad = Vec::new();
    for seed in 0..cases {
        case(schema, seed, &mut counts, &mut bad);
        if bad.len() >= 5 {
            break;
        }
    }
    eprintln!("html_fuzz: {counts:?}");
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
    assert!(counts.accepted * 10 >= counts.cases, "{counts:?}");
}

struct Loops {
    rng: Rng,
    src: String,
    depth: u32,
    words: [&'static [&'static str]; 4],
}

const LOOP_TAGS: &[&str] = &["meta", "link", "a", "script", "p", "base", "img", "iframe", "svg"];
const LOOP_ATTRS: &[&str] = &["content", "href", "title", "src", "rel", "type", "class", "http-equiv"];
const LOOP_LITERALS: &[&str] = &[
    "http-equiv=\"refresh\" ",
    "rel=\"stylesheet\" ",
    "rel=\"alternate\" ",
    "type=\"application/json\" ",
    "type=\"module\" ",
    "name=\"x\" ",
    "hidden ",
    " ",
];
const LOOP_HOLES: &[&str] = &["{{ site.s }}", "{{ site.u }}", "{{ site.r }}", "{{ site.h }}"];

impl Loops {
    fn source(seed: u64) -> String {
        let words: [&[&str]; 4] = match seed % 2 {
            0 => [LOOP_TAGS, LOOP_ATTRS, LOOP_LITERALS, LOOP_HOLES],
            _ => [&["meta"], &["content"], &["http-equiv=\"refresh\" "], &["{{ site.u }}"]],
        };
        let mut g = Loops { rng: Rng(seed), src: "{% define main %}".to_string(), depth: 0, words };
        g.content();
        g.src.push_str("{% end %}");
        g.src
    }

    fn block(&mut self, f: &dyn Fn(&mut Loops)) {
        if self.depth == 4 {
            return;
        }
        self.depth += 1;
        let choice = self.rng.below(4);
        self.src.push_str(if choice < 2 { "{% for a in site.l %}" } else { "{% if site.c %}" });
        f(self);
        if choice == 3 {
            self.src.push_str("{% else %}");
            f(self);
        }
        self.src.push_str("{% end %}");
        self.depth -= 1;
    }

    fn content(&mut self) {
        for _ in 0..1 + self.rng.below(3) {
            match self.rng.below(6) {
                0 => self.src.push('x'),
                1 => self.src.push_str(self.rng.pick(self.words[3])),
                2 => self.block(&|g| g.content()),
                _ => self.element(),
            }
        }
    }

    fn element(&mut self) {
        let tag = self.rng.pick(self.words[0]);
        self.src.push_str(&format!("<{tag} "));
        self.attrs(tag);
        self.end(tag);
    }

    fn end(&mut self, tag: &str) {
        self.src.push('>');
        if matches!(tag, "script" | "iframe") {
            self.src.push_str(&format!("</{tag}>"));
        }
    }

    fn attrs(&mut self, tag: &'static str) {
        for _ in 0..self.rng.below(4) {
            match self.rng.below(5) {
                0 => self.src.push_str(self.rng.pick(self.words[2])),
                1 => self.block(&|g| g.attrs(tag)),
                2 => self.block(&|g| g.cross(tag, None)),
                _ => {
                    let name = self.rng.pick(self.words[1]);
                    self.src.push_str(&format!("{name}=\""));
                    self.value(tag, name);
                    self.src.push_str("\" ");
                }
            }
        }
    }

    fn value(&mut self, tag: &'static str, name: &'static str) {
        for _ in 0..self.rng.below(4) {
            match self.rng.below(4) {
                0 => self.src.push_str(self.rng.pick(&["x", "/x", "0;url="])),
                1 => self.src.push_str(self.rng.pick(self.words[3])),
                2 => self.block(&|g| g.value(tag, name)),
                _ => self.block(&|g| g.cross(tag, Some(name))),
            }
        }
    }

    fn cross(&mut self, tag: &'static str, attr: Option<&'static str>) {
        if let Some(a) = attr {
            self.value(tag, a);
            self.src.push_str("\" ");
        }
        self.attrs(tag);
        self.end(tag);
        self.src.push_str(&format!("<{tag} "));
        self.attrs(tag);
        if let Some(a) = attr {
            self.src.push_str(&format!("{a}=\""));
            self.value(tag, a);
        }
    }
}

#[test]
fn loop_cache() {
    let cases = std::env::var("LAZE_LOOP_FUZZ").map_or(CASES, |n| n.parse().expect("LAZE_LOOP_FUZZ is a count"));
    let schema = r#"{"$schema": "laze:schema", "$package": "example:case", "x": "string"}"#;
    let site = r#""site":{"$type":"interface","s":"string","u":"html.url","r":"html.resourceUrl","h":"html.html","c":"bool","l":{"$type":"list","of":"string"}}"#;
    let l = sets::package(schema, site, &["site"], &main_of("html.html"));
    let compile = |src: &str, uncached: bool| {
        UNCACHED.set(uncached);
        SEEN.with(|s| s.borrow_mut().clear());
        let result = crate::common::sets::compile(super::super::Mode::Html, l, &[("main.tmpl", src)]).map(|_| ()).map_err(|e| e.to_string());
        UNCACHED.set(false);
        let holes: Vec<(u32, Escaper)> = last_seen().into_iter().map(|(at, _, e)| (at, e)).collect();
        (result, holes)
    };
    let (mut accepted, mut bad) = (0, Vec::new());
    for seed in 0..cases {
        let src = Loops::source(seed);
        let (a, b) = (compile(&src, false), compile(&src, true));
        accepted += a.0.is_ok() as u64;
        if a.0 != b.0 || a.0.is_ok() && a.1 != b.1 {
            bad.push(format!("case {seed}: {src:?}\n  cached   {a:?}\n  uncached {b:?}"));
            if bad.len() == 5 {
                break;
            }
        }
    }
    eprintln!("loop_cache: {accepted} of {cases} accepted");
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
    assert!(accepted * 20 >= cases, "{accepted} of {cases} accepted");
}
