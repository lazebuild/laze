mod counting;
#[allow(dead_code)]
#[path = "../tests/common/given.rs"]
mod given;
#[allow(dead_code)]
#[path = "../tests/common/loader.rs"]
mod loader;
#[allow(dead_code)]
#[path = "../tests/common/schemas.rs"]
mod schemas;
#[allow(dead_code)]
#[path = "../tests/common/sets.rs"]
pub(crate) mod sets;
mod timing;
#[allow(dead_code)]
#[path = "../tests/common/tree.rs"]
mod tree;

use std::fmt::Write as _;
use std::hint::black_box;

pub(crate) use counting::{ALLOCS, BYTES};
use laze::json::decode;
use laze::link::{Arg, Call, CallError, Implementation, Refused};
use laze::templates::{Export, Mode};
use laze::view::{Arena, List, Str, View};
use laze::{Budget, Interface, Package, RESERVED, Type};
use timing::best;

const LIST_SCHEMA: &str = r#"{"$schema": "laze:schema", "$package": "example:case",
  "item": {"$type": "record", "name": "string", "qty": "u32"},
  "order": {"$type": "record", "id": "string", "items": {"$type": "list", "of": "item"}}}"#;

const PAGE: &str = r#"<!DOCTYPE html>
<ul>
{% for x in order.items %}<li><a href="/items/{{ x.name }}" title="{{ x.name }}">{{ x.name }}</a></li>
{% end %}</ul>
"#;

const MAP_PAGE: &str = r#"<!DOCTYPE html>
<ul>
{% for x in items %}<li><a href="/items/{{ x['name'] }}" title="{{ x['name'] }}">{{ x['name'] }}</a></li>
{% end %}</ul>
"#;

const MIXED_SCHEMA: &str = r#"{"$schema": "laze:schema", "$package": "example:case",
  "user": {"$type": "record", "id": "s64", "name": "string", "role": "string", "site": "string", "admin": "bool"},
  "boot": {"$type": "record", "user": "string", "n": "s64"},
  "page": {"$type": "record", "lang": "string", "title": "string", "css": "string", "boot": "boot",
    "users": {"$type": "list", "of": "user"}}}"#;

const MIXED_PAGE: &str = r#"<!DOCTYPE html>
<html lang="{{ page.lang }}">
<head>
<title>{{ page.title }}</title>
<link rel="stylesheet" href="/static/{{ page.css }}">
<script type="application/json" id="boot">{{ page.boot }}</script>
</head>
<body>
{% for u in page.users %}<div class="user {{ u.role }}" {% if u.admin %}data-admin {% end %}>
<a href="{{ u.site }}">{{ u.name }}</a> <img src="/avatars/{{ u.id }}.png" alt="{{ u.name }}">
</div>
{% end %}</body>
</html>
"#;

const HOST_PAGE: &str = r#"<!DOCTYPE html>
{% let lens = t.lens(names) %}<ul>
{% for x in t.echo(names) %}<li title="{{ t.upper(x) }}">{{ lens[x] }}</li>
{% end %}</ul>
"#;

const HOST_DECLS: &str = r#""strs": {"$type": "list", "of": "string"},
  "lens": {"$type": "map", "key": "string", "value": "s64"},
  "t": {"$type": "interface",
    "echo": {"$type": "func", "params": {"names": "strs"}, "result": "strs"},
    "lens": {"$type": "func", "params": {"names": "strs"}, "result": "lens"},
    "upper": {"$type": "func", "params": {"s": "string"}, "result": "string"}}"#;

struct Strings {
    interface: Interface<'static>,
    echo: Vec<u8>,
    lens: Vec<u8>,
}

impl Implementation for Strings {
    fn interface(&self) -> Interface<'_> {
        self.interface
    }

    fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        match member {
            0 | 1 => {
                let b = if member == 0 { &self.echo } else { &self.lens };
                Ok(call.out.push_raw(&b[RESERVED as usize..], 8)?.into())
            }
            _ => {
                let s = args[0].text()?;
                let mut buf = [0; 64];
                let b = &mut buf[..s.len()];
                b.copy_from_slice(s.as_bytes());
                b.make_ascii_uppercase();
                let r = call.out.alloc::<Str>()?;
                let s = call.out.alloc_str(std::str::from_utf8(b).unwrap())?;
                call.out.at(r).set(s);
                Ok(r.off().into())
            }
        }
    }
}

fn encode(t: Type<'_>, json: &str) -> Vec<u8> {
    let mut a = Arena::new();
    assert_eq!(decode(t, json.as_bytes(), &mut a).unwrap(), RESERVED);
    a.as_bytes().to_vec()
}

fn item_name(i: usize) -> String {
    format!(r#"pen & "ink" <{i}>"#)
}

fn order() -> String {
    let items: Vec<String> = (0..100).map(|i| format!(r#"{{"name":{:?},"qty":{i}}}"#, item_name(i))).collect();
    format!(r#"{{"id":"o-1","items":[{}]}}"#, items.join(","))
}

fn mixed() -> String {
    let sites = ["https://example.com/a?b=c&d", "JaVaScRiPt:alert(1)", "/local/path", "mailto:x@example.com"];
    let users: Vec<String> = (0..50)
        .map(|i| {
            let name = format!(r#"Ann "<b>" & co {i}"#);
            format!(r#"{{"id":{i},"name":{name:?},"role":"x\" onclick=\"alert(1)","site":"{}","admin":{}}}"#, sites[i % 4], i % 3 == 0)
        })
        .collect();
    format!(
        r#"{{"lang":"en","title":"Users </title><script>alert(1)</script>","css":"app.css","boot":{{"user":"</script><script>","n":50}},"users":[{}]}}"#,
        users.join(",")
    )
}

pub(crate) struct Workload {
    pub(crate) name: &'static str,
    pub(crate) package: Package<'static>,
    pub(crate) mode: Mode,
    pub(crate) source: String,
    pub(crate) export: Export<'static>,
    pub(crate) mem: Vec<u8>,
    pub(crate) arg: u32,
}

impl Workload {
    fn new(name: &'static str, schema: &str, decls: &str, (param, ty): (&str, &str), json: &str, (page, html): (&str, bool), host: bool) -> Workload {
        let result = if html { "html.html" } else { "string" };
        let imports: &[&str] = if host { &["t"] } else { &[] };
        let package = sets::package(schema, decls, imports, &sets::main_with(&[(param, ty)], result));
        let source = format!("{{% define main %}}\n{page}{{% end %}}\n");
        let mode = if html { Mode::Html } else { Mode::Text };
        let set = sets::set_in(mode, package, &[("main.tmpl", &source)]).unwrap();
        let hosts: Vec<&'static dyn Implementation> = match host {
            true => {
                let echo = encode(package.get("strs").unwrap(), json);
                let names: List<'_, Str<'_>> = laze::view::Elem::of(laze::view::View { mem: &echo, off: RESERVED });
                let lens: Vec<String> = names.iter().map(|n| format!("{:?}:{}", n.as_str(), n.as_str().len())).collect();
                let lens = encode(package.get("lens").unwrap(), &format!("{{{}}}", lens.join(",")));
                vec![Box::leak(Box::new(Strings { interface: package.interface("t").unwrap(), echo, lens }))]
            }
            false => Vec::new(),
        };
        let export = sets::instance(set, &hosts).export("page").unwrap();
        let t = match ty.split_once('.') {
            Some((_, n)) => package.import(0).get(n),
            None => package.get(ty),
        };
        let mut a = Arena::new();
        let arg = decode(t.unwrap(), json.as_bytes(), &mut a).unwrap();
        Workload { name, package, mode, source, export, mem: a.as_bytes().to_vec(), arg }
    }

    pub(crate) fn compile(&self) -> Vec<u8> {
        sets::compile(self.mode, self.package, &[("main.tmpl", &self.source)]).unwrap()
    }

    pub(crate) fn render(&self, work: &mut Arena, out: &mut dyn std::io::Write) {
        let mut sink = |b: &[u8]| -> Result<(), Refused> {
            out.write_all(b).unwrap();
            Ok(())
        };
        let mut reports = |_: View<'_>| -> Result<(), Refused> { Ok(()) };
        let arg = Arg::Value(View { mem: black_box(&self.mem), off: self.arg });
        let mut args = [arg, Arg::Sink(&mut sink), Arg::Values(&mut reports)];
        let n = if self.mode == Mode::Html { 3 } else { 2 };
        self.export.func("main").unwrap().render(work, &mut args[..n], Budget::Untrusted).unwrap();
    }
}

pub(crate) fn workloads() -> Vec<Workload> {
    let items: Vec<String> = (0..100).map(|i| format!(r#"{{"name":{:?}}}"#, item_name(i))).collect();
    let items = format!("[{}]", items.join(","));
    let names: Vec<String> = (0..100).map(|i| format!("{:?}", format!("{i:03} {}", item_name(i)))).collect();
    let names = format!("[{}]", names.join(","));
    let maps = r#""items": {"$type": "list", "of": {"$type": "map", "key": "string", "value": "string"}}"#;
    vec![
        Workload::new("page, html", LIST_SCHEMA, "", ("order", "c.order"), &order(), (PAGE, true), false),
        Workload::new("page, text", LIST_SCHEMA, "", ("order", "c.order"), &order(), (PAGE, false), false),
        Workload::new("page, html, list of maps", LIST_SCHEMA, maps, ("items", "items"), &items, (MAP_PAGE, true), false),
        Workload::new("mixed page, html", MIXED_SCHEMA, "", ("page", "c.page"), &mixed(), (MIXED_PAGE, true), false),
        Workload::new("host page, html", LIST_SCHEMA, HOST_DECLS, ("names", "strs"), &names, (HOST_PAGE, true), true),
    ]
}

pub(crate) fn allocs(mut f: impl FnMut()) -> (f64, f64) {
    f();
    let (n, b) = (ALLOCS.get(), BYTES.get());
    for _ in 0..100 {
        f();
    }
    ((ALLOCS.get() - n) as f64 / 100.0, (BYTES.get() - b) as f64 / 100.0)
}

fn main() {
    let filter: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
    let mut table = String::from("| workload | output bytes | render ns | allocs | bytes allocated | compile ns |\n| --- | ---: | ---: | ---: | ---: | ---: |\n");
    for w in workloads() {
        if !filter.is_empty() && !filter.iter().any(|f| w.name.contains(f.as_str())) {
            continue;
        }
        let mut work = Arena::new();
        let mut out = Vec::new();
        w.render(&mut work, &mut out);
        let mut r = || w.render(&mut work, &mut std::io::sink());
        let (ns, (allocs, bytes)) = (best(&mut r), allocs(&mut r));
        let compile = best(&mut || {
            black_box(w.compile());
        });
        let _ = writeln!(table, "| {} | {} | {ns:.0} | {allocs:.1} | {bytes:.0} | {compile:.0} |", w.name, out.len());
    }
    print!("{table}");
}
