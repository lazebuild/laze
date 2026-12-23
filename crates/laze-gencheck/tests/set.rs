#![deny(warnings)]

use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
use laze::{Budget, Limits};
use laze::html::{Html, HtmlRef, Report};
use laze::link::{Arg, Call, CallError, Implementation, Limit, Refused};
use laze::templates::{compile, Instance, Mode, Set};
use laze::view::{self, Arena, View};

include!(concat!(env!("OUT_DIR"), "/set.rs"));

const PAGES: &str = include_str!("../../../conformance/gen/set/pages/pages.tmpl");
const ORDER: &str = include_str!("../../../conformance/gen/set/pages/order.json");

struct Site;

impl pages::Data for Site {
    fn site(&self, out: &mut Arena, result: view::Ref<shop::Site<'static>>) -> Result<(), CallError> {
        let (name, home) = (out.alloc_str("A&B")?, out.alloc_str("javascript:x")?);
        let mut site = out.at(result);
        site.set_name(name);
        site.set_home(home);
        Ok(())
    }

    fn tags(&self, out: &mut Arena, result: view::Ref<shop::Tags<'static>>) -> Result<(), CallError> {
        let tags = out.alloc_strs(&["new", "sale"])?;
        out.at(result).set(tags);
        Ok(())
    }
}

struct Catalog;

impl pages::I18n for Catalog {
    fn t(&self, key: &str, out: &mut Arena, result: view::Ref<view::Str<'static>>) -> Result<(), CallError> {
        let s = out.alloc_str(if key == "order" { "Order" } else { key })?;
        out.at(result).set(s);
        Ok(())
    }

    fn label(&self, i: shop::Item<'_>, out: &mut Arena, result: view::Ref<Html<'static>>) -> Result<(), CallError> {
        let html = HtmlRef::escape(out, i.title().as_str())?;
        out.at(result).set(html);
        Ok(())
    }
}

fn order() -> (Arena, u32) {
    let mut a = Arena::new();
    let off = laze::json::decode(shop::TYPE_ORDER, ORDER.as_bytes(), &mut a).unwrap();
    (a, off)
}

#[test]
fn renders_with_host_code() {
    let file = compile(Mode::Html, pages::PACKAGE, &[("pages.tmpl", PAGES)], &mut |d| panic!("{d}")).unwrap();
    let set = Set::load(&file, &[pages::PACKAGE, shop::PACKAGE]).unwrap();
    let (site, catalog) = (pages::implement_data(&Site), pages::implement_i18n(&Catalog));
    let instance = Instance::new(&set, &[&site, &catalog]).unwrap();
    let export = instance.export("pages").unwrap();
    let (a, off) = order();
    let o = shop::Order(View { mem: a.as_bytes(), off });

    let client = pages::PagesClient::new(&export).unwrap();
    let mut out = Arena::new();
    let mut call = Call::new(&mut out);
    let (mut html, mut reports) = (Vec::new(), Vec::new());
    let mut put = |v: View<'_>| -> Result<(), Refused> {
        reports.push(Report(v).to_string());
        Ok(())
    };
    client.order(o, "TEN", &mut html, &mut put, &mut call).unwrap();
    assert_eq!(String::from_utf8(html).unwrap(), include_str!("../../../conformance/gen/set/pages/order.html"));
    assert_eq!(reports, ["pages.tmpl:3:13: a URL with a scheme other than http, https, mailto or tel, written as about:invalid#laze"]);

    // Each call may spend the whole limit. A limit of exactly what the call spends does not stop
    // it.
    let order = |call: &mut Call<'_>| client.order(o, "TEN", &mut Vec::new(), &mut |_: View<'_>| -> Result<(), Refused> { Ok(()) }, call);
    let spent = call.spent;
    call.limits = Budget::Fixed(Limits { steps: spent.steps, ..Limits::untrusted(0) });
    for _ in 0..2 {
        assert_eq!((order(&mut call), call.spent), (Ok(()), spent));
    }
    call.limits = Budget::Fixed(Limits { steps: spent.steps - 1, ..Limits::untrusted(0) });
    assert_eq!(order(&mut call), Err(CallError::Limit(Limit::Cost)));
}

const FRAME: &str = r#"{
  "$schema": "laze:schema",
  "$package": "example:frame",
  "$use": { "pages": "example:pages", "shop": "example:shop", "html": "laze:html" },
  "frame": {
    "$type": "interface",
    "page": {
      "$type": "func",
      "params": {
        "o": "shop.order",
        "out": { "$type": "sink", "of": "html.html" },
        "reports": { "$type": "sink", "of": "html.report" }
      }
    }
  },
  "site": { "$type": "world", "imports": ["pages.pages"], "exports": ["frame"] }
}"#;

#[test]
fn links_to_another_set() {
    let file = compile(Mode::Html, pages::PACKAGE, &[("pages.tmpl", PAGES)], &mut |d| panic!("{d}")).unwrap();
    let set = Set::load(&file, &[pages::PACKAGE, shop::PACKAGE]).unwrap();
    let (site, catalog) = (pages::implement_data(&Site), pages::implement_i18n(&Catalog));
    let instance = Instance::new(&set, &[&site, &catalog]).unwrap();
    let export = instance.export("pages").unwrap();

    let mut a = Arena::new();
    let uses = [shop::PACKAGE.linked().schema, pages::PACKAGE.linked().schema];
    let doc = laze::json::decode(TYPE_SCHEMA, FRAME.as_bytes(), &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let built = laze::schemas::build(&[a.get(doc)], &uses, &mut |e| panic!("{e}")).unwrap();
    let schemas = built.schemas();
    let frame = schemas.package("example:frame").unwrap();
    let source = r#"{% define page %}<main>{{ pages.pages.order(o, "TEN") }}</main>{% end %}"#;
    let file = compile(Mode::Html, frame, &[("frame.tmpl", source)], &mut |d| panic!("{d}")).unwrap();
    let outer = Set::load(&file, &[frame, pages::PACKAGE, shop::PACKAGE]).unwrap();
    let linked: &dyn Implementation = &export;
    let instance = Instance::new(&outer, &[linked]).unwrap();
    let export = instance.export("frame").unwrap();

    let (a, off) = order();
    let mut text = Vec::new();
    let mut reports = |_: View<'_>| -> Result<(), Refused> { Ok(()) };
    let mut args = [Arg::Value(View { mem: a.as_bytes(), off }), Arg::Sink(&mut text), Arg::Values(&mut reports)];
    export.func("page").unwrap().render(&mut Arena::new(), &mut args, Budget::Untrusted).unwrap();
    let html = include_str!("../../../conformance/gen/set/pages/order.html");
    assert_eq!(String::from_utf8(text).unwrap(), format!("<main>{html}</main>"));
}
