#![allow(dead_code)]

#[path = "../../../laze/tests/common/loader.rs"]
pub mod loader;
#[path = "../../../laze/tests/common/tree.rs"]
pub mod tree;

use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
use laze::templates::Error;
use laze::view::Arena;
use laze_cli::TemplateSet;

#[derive(Debug)]
pub struct Output {
    pub path: String,
    pub main: String,
    pub embed: Option<(String, Vec<u8>)>,
}

pub fn generate(
    doc: &[u8],
    uses: &[(String, Vec<u8>)],
    links: &[(String, String)],
    set: &TemplateSet,
    params: &[(String, String)],
) -> Result<Output, Error> {
    let mut a = Arena::new();
    let refs: Vec<_> = uses.iter().map(|(_, t)| laze::json::decode(TYPE_SCHEMA, t, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap()).collect();
    let uses: Vec<_> = refs.into_iter().map(|r| a.get(r)).collect();
    let mut files = set.generate(("schema", doc), &uses, links, params)?.into_iter();
    let mut main = files.next().expect("the code");
    let mut embed = None;
    if main.path.ends_with(".laze") {
        embed = Some((main.path, main.bytes));
        main = files.next().expect("the code");
    }
    Ok(Output { path: main.path, main: String::from_utf8(main.bytes).expect("rendered text is UTF-8"), embed })
}

pub fn set(decls: &str, main: &str, sources: &[(&str, &str)]) -> TemplateSet {
    let params = if decls.contains("\"params\"") { r#", "params""# } else { "" };
    let sep = if decls.is_empty() { "" } else { "," };
    let package = format!(
        r#"{{"$schema": "laze:schema", "$package": "example:generator",
            "$use": {{"gen": "laze:generator", "layout": "laze:layout", "meta": "laze:schema"}}{sep}{decls},
            "generate": {{"$type": "world", "imports": ["gen.input"{params}], "exports": ["gen.generator"]}}}}"#
    );
    let main = ("main.tmpl", &*format!("{{% define main %}}\n{main}{{% end %}}\n{{% define path %}}out.txt{{% end %}}"));
    let sources = [main].iter().chain(sources).map(|(l, t)| (l.to_string(), t.to_string())).collect();
    TemplateSet { package: ("package.json".into(), package.into_bytes()), sources }
}
