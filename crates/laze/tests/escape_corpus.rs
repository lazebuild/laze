#[allow(dead_code)]
mod common;

use std::path::Path;

use laze::Budget;
use laze::html::{Html, HtmlRef, Url, UrlRef};
use laze::link::Arg;
use common::tree::{self, Value};
use laze::view::{Arena, Str, View};

const SEED: u64 = 0x6c61_7a65_2d65_7363;

const INPUTS: usize = 2000;
const VALUES: usize = 300;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }

    fn string(&mut self) -> String {
        const SPECIAL: &[&str] = &["&", "<", ">", "\"", "'", "%", ":", "/", "?", "#", "=", ";", "\\", "`", " ", "."];
        const OTHER: &[&str] = &["a", "Z", "0", "9", "-", "_", "~", "!", "$", "*", "+", ",", "@", "[", "]", "{", "|"];
        const MULTI: &[&str] = &["\u{e9}", "\u{a0}", "\u{100}", "\u{1d11e}", "\u{fffd}", "\u{2028}", "\u{2029}", "\u{feff}"];
        const LOOKALIKE: &[&str] = &["\u{17f}", "\u{212a}", "\u{ff1a}", "\u{ff48}\u{ff54}\u{ff54}\u{ff50}", "\u{ff4d}\u{ff41}\u{ff49}\u{ff4c}\u{ff54}\u{ff4f}", "\u{ff54}\u{ff45}\u{ff4c}", "\u{130}", "\u{131}"];
        const PERCENT: &[&str] = &["%41", "%2f", "%2F", "%e9", "%", "%4", "%g1", "%zz", "%%"];
        const SCHEME: &[&str] = &["http:", "HTTPS:", "https://", "mailto:", "MaIlTo:", "tel:", "javascript:", "JavaScript:", " javascript:", "data:", ":", "java\tscript:", "https :", "/a:", "?:", "#:"];
        let mut s = String::new();
        if self.below(4) == 0 {
            s.push_str(self.pick(SCHEME));
        }
        for _ in 0..self.below(25) {
            match self.below(16) {
                0..=4 => s.push_str(self.pick(SPECIAL)),
                5..=7 => s.push_str(self.pick(OTHER)),
                8 | 9 => s.push(char::from(*self.pick(&[0u8, 1, 8, 9, 10, 12, 13, 0x1b, 0x1f, 0x7f]))),
                10 | 11 => s.push_str(self.pick(MULTI)),
                12 | 13 => s.push_str(self.pick(LOOKALIKE)),
                _ => s.push_str(self.pick(PERCENT)),
            }
        }
        s
    }

    fn double(&mut self) -> f64 {
        const AT: &[f64] = &[0.0, -0.0, 5e-324, -5e-324, 2.225073858507201e-308, 2.2250738585072014e-308, 1.7976931348623157e308,
            9007199254740991.0, 9007199254740992.0, 9007199254740994.0, -9007199254740992.0, 1e21, 1e20, 1e-6, 1e-7, 0.1, 0.5, 1.0];
        match self.below(3) {
            0 => *self.pick(AT),
            1 => self.single() as f64,
            _ => loop {
                let x = f64::from_bits(self.next());
                if x.is_finite() {
                    break x;
                }
            },
        }
    }

    fn single(&mut self) -> f32 {
        const AT: &[f32] = &[0.0, -0.0, 1e-45, 1.1754942e-38, 1.1754944e-38, 3.4028235e38, 16777216.0, 16777217.0, 0.1, 32558.312];
        match self.below(2) {
            0 => *self.pick(AT),
            _ => loop {
                let x = f32::from_bits(self.next() as u32);
                if x.is_finite() {
                    break x;
                }
            },
        }
    }

    fn int(&mut self) -> i64 {
        const AT: &[i64] = &[0, 1, -1, 9007199254740991, 9007199254740992, 9007199254740993, -9007199254740991, -9007199254740992, -9007199254740993, i64::MAX, i64::MIN];
        if self.below(2) == 0 { *self.pick(AT) } else { self.next() as i64 >> self.below(64) }
    }

    fn uint(&mut self) -> u64 {
        const AT: &[u64] = &[0, 1, 9007199254740991, 9007199254740992, 9007199254740993, u64::MAX];
        if self.below(2) == 0 { *self.pick(AT) } else { self.next() >> self.below(64) }
    }

    fn value(&mut self, decl: &str) -> Value {
        let num = |s: String| Value::Number(s);
        let dbl = |x: f64| Value::Number(format!("{x:e}"));
        let n = self.below(6);
        match decl {
            "floats" => Value::Array((0..n).map(|_| dbl(self.double())).collect()),
            "wave" => {
                let samples = Value::Array((0..n).map(|_| num(format!("{:e}", self.single()))).collect());
                Value::Object(vec![("samples".to_string(), samples)])
            }
            "counts" => Value::Array((0..n).map(|_| num(self.int().to_string())).collect()),
            "unsigneds" => Value::Array((0..n).map(|_| num(self.uint().to_string())).collect()),
            "ranks" => {
                let mut es: Vec<(String, Value)> = Vec::new();
                for _ in 0..n {
                    let k = self.int().to_string();
                    if !es.iter().any(|e| e.0 == k) {
                        es.push((k, Value::String(self.string())));
                    }
                }
                Value::Object(es)
            }
            "switches" => {
                let mut es = Vec::new();
                for k in ["false", "true"] {
                    if self.below(3) > 0 {
                        let v = if self.below(3) == 0 { Value::Null } else { num(self.uint().to_string()) };
                        es.push((k.to_string(), v));
                    }
                }
                Value::Object(es)
            }
            "nested" => Value::Array(
                (0..n)
                    .map(|_| Value::Array((0..self.below(4)).map(|_| if self.below(4) == 0 { Value::Null } else { Value::String(self.string()) }).collect()))
                    .collect(),
            ),
            "deep" => {
                let mut es: Vec<(String, Value)> = Vec::new();
                for _ in 0..n {
                    let k = self.string();
                    if es.iter().any(|e| e.0 == k) {
                        continue;
                    }
                    let l = (0..self.below(3))
                        .map(|_| match self.below(3) {
                            0 => Value::Null,
                            _ => {
                                let mut m: Vec<(String, Value)> = Vec::new();
                                for _ in 0..self.below(3) {
                                    let k = self.int().to_string();
                                    if !m.iter().any(|e| e.0 == k) {
                                        m.push((k, dbl(self.double())));
                                    }
                                }
                                Value::Object(m)
                            }
                        })
                        .collect();
                    es.push((k, Value::Array(l)));
                }
                Value::Object(es)
            }
            _ => unreachable!("{decl}"),
        }
    }
}

struct Group {
    set: String,
    result: &'static str,
    body: String,
    param: &'static str,
    ty: String,
    constructor: Option<&'static str>,
    inputs: Vec<Value>,
}

impl Group {
    fn set(&self) -> Value {
        let object = |ms: Vec<(&str, Value)>| Value::Object(ms.into_iter().map(|(k, v)| (k.to_string(), v)).collect());
        let string = |s: &str| Value::String(s.into());
        let sink = |of: &str| object(vec![("$type", string("sink")), ("of", string(of))]);
        let html = self.result == "html.html";
        let mut params = vec![(self.param, string(&self.ty)), ("out", sink(if html { "html.html" } else { "u8" }))];
        if html {
            params.push(("reports", sink("html.report")));
        }
        let main = object(vec![("$type", string("func")), ("params", object(params))]);
        object(vec![
            ("mode", string(if html { "html" } else { "text" })),
            (
                "package",
                object(vec![
                    ("$schema", string("laze:schema")),
                    ("$package", string(&format!("conformance:{}", self.set))),
                    ("$use", object(vec![("shop", string("conformance:shop")), ("html", string("laze:html"))])),
                    ("page", object(vec![("$type", string("interface")), ("main", main)])),
                    ("web", object(vec![("$type", string("world")), ("exports", Value::Array(vec![string("page")]))])),
                ]),
            ),
            ("sources", object(vec![("main.tmpl", Value::String(format!("{{% define main %}}{}{{% end %}}", self.body)))])),
        ])
    }
}

fn groups() -> Vec<Group> {
    let mut rng = Rng(SEED);
    let mut out = Vec::new();
    let strings = [
        ("text", "html.html", "<p>{{ s }}</p>", "s", "string", None),
        ("verbatim", "string", "{{ s }}", "s", "string", None),
        ("url", "html.html", "<a href=\"{{ s }}\">.</a>", "s", "string", None),
        ("normalise", "html.html", "<a href=\"{{ u }}\">.</a>", "u", "html.url", Some("known")),
        ("component", "html.html", "<a href=\"/p/{{ s }}\">.</a>", "s", "string", None),
        ("resource-component", "html.html", "<script src=\"/static/{{ s }}\"></script>", "s", "string", None),
        ("json", "html.html", "<script type=\"application/json\">{{ s }}</script>", "s", "string", None),
        ("escape", "html.html", "<div>{{ h }}</div>", "h", "html.html", Some("escape")),
        ("normalise", "html.html", "<a href=\"{{ u }}\">.</a>", "u", "html.url", Some("sanitize")),
    ];
    for (set, result, body, param, ty, constructor) in strings {
        let inputs = (0..INPUTS).map(|_| Value::String(rng.string())).collect();
        out.push(Group { set: set.into(), result, body: body.into(), param, ty: ty.into(), constructor, inputs });
    }
    for decl in ["floats", "wave", "counts", "unsigneds", "ranks", "switches", "nested", "deep"] {
        let inputs = (0..VALUES).map(|_| rng.value(decl)).collect();
        let e = if decl == "wave" { "v.samples" } else { "v" };
        let body = format!("<script type=\"application/json\">{{{{ {e} }}}}</script>");
        let set = format!("json-{decl}");
        out.push(Group { set, result: "html.html", body, param: "v", ty: format!("shop.{decl}"), constructor: None, inputs });
    }
    out
}

fn render(shop: &str, g: &Group) -> Vec<(String, bool)> {
    let set = g.set();
    let package = set.get("package").unwrap().to_string();
    let l = common::sets::packages(&[&package, shop])[0];
    let decl = g.ty.strip_prefix("shop.").map(|d| (0..l.linked().imports.len() as u32).map(|i| l.import(i)).find(|i| i.linked().package() == "conformance:shop").and_then(|i| i.get(d)).expect("a declaration"));
    let source = set.get("sources").and_then(|s| s.get("main.tmpl")).and_then(Value::as_str).unwrap();
    let set = common::sets::set(l, &[("main.tmpl", source)]).unwrap();
    let export = common::sets::instance(set, &[]).export("page").unwrap();
    let mut work = Arena::new();
    g.inputs
        .iter()
        .map(|x| {
            let mut arena = Arena::new();
            let off = decl.map(|t| {
                let text = x.to_string();
                laze::json::decode(t, text.as_bytes(), &mut arena).unwrap_or_else(|e| panic!("{text}: {e:?}"))
            });
            let made = g.constructor.map(|c| {
                let Value::String(s) = x else { unreachable!("text") };
                let r = arena.alloc::<Str>().unwrap();
                match c {
                    "known" => {
                        let s = arena.alloc_str(s).unwrap();
                        arena.at(r).set(s);
                    }
                    "sanitize" => {
                        let u = UrlRef::sanitize(&mut arena, s).unwrap();
                        arena.at(arena.ref_at::<Url>(r.off())).set(u);
                    }
                    _ => {
                        let h = HtmlRef::escape(&mut arena, s).unwrap();
                        arena.at(arena.ref_at::<Html>(r.off())).set(h);
                    }
                }
                r
            });
            let made = made.map(|r| arena.get(r).as_str());
            let arg = match (decl.zip(off), made, x) {
                (Some((_, off)), ..) => Arg::Value(View { mem: arena.as_bytes(), off }),
                (None, None, Value::String(s)) => Arg::Text(s),
                (None, Some(m), _) if g.ty == "html.url" => Arg::Text(m),
                (None, Some(m), _) => Arg::Text(m),
                _ => unreachable!(),
            };
            let (mut out, mut reports) = (Vec::new(), Vec::new());
            common::sets::render_to(&export, 0, &[arg], Budget::Untrusted, &mut work, &mut out, &mut reports).unwrap_or_else(|e| panic!("{}: {x:?}: {e}", g.set));
            (String::from_utf8(out).unwrap(), !reports.is_empty())
        })
        .collect()
}

#[test]
fn escape_corpus() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/template");
    let path = dir.join("escape-corpus.json");
    let shop = String::from_utf8(std::fs::read(dir.join("schemas/shop.json")).unwrap()).unwrap();
    let groups = groups();
    let rendered: Vec<_> = groups.iter().map(|g| render(&shop, g)).collect();
    let mut text = String::from("{\"schemas\": {\"shop\": \"schemas/shop.json\"},\n\"sets\": {");
    let mut sets: Vec<&str> = Vec::new();
    for g in &groups {
        if sets.contains(&g.set.as_str()) {
            continue;
        }
        text.push_str(if sets.is_empty() { "\n" } else { ",\n" });
        sets.push(&g.set);
        common::spaced(&mut text, &Value::String(g.set.clone()));
        text.push_str(": ");
        common::spaced(&mut text, &g.set());
    }
    text.push_str("\n},\n\"groups\": [");
    for (i, (g, r)) in groups.iter().zip(&rendered).enumerate() {
        text.push_str(if i == 0 { "\n" } else { ",\n" });
        let mut head = vec![
            ("set".to_string(), Value::String(g.set.clone())),
            ("param".to_string(), Value::String(g.param.into())),
            ("type".to_string(), Value::String(g.ty.clone())),
        ];
        if let Some(c) = g.constructor {
            head.push(("constructor".to_string(), Value::String(c.into())));
        }
        let mut h = String::new();
        common::spaced(&mut h, &Value::Object(head));
        text.push_str(&h[..h.len() - 1]);
        text.push_str(", \"inputs\": [");
        for (j, (x, (out, filtered))) in g.inputs.iter().zip(r).enumerate() {
            text.push_str(if j == 0 { "\n" } else { ",\n" });
            let mut e = vec![x.clone(), Value::String(out.clone())];
            if *filtered {
                e.push(Value::Bool(true));
            }
            common::spaced(&mut text, &Value::Array(e));
        }
        text.push_str("\n]}");
    }
    text.push_str("\n]}\n");
    if common::update() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let have = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
    tree::parse(have.as_bytes()).unwrap();
    if have != text {
        let at = have.lines().zip(text.lines()).position(|(a, b)| a != b).unwrap_or(0);
        panic!("escape-corpus.json is not what the generator and renderer give, from line {}: run with LAZE_UPDATE=1", at + 1);
    }
}
