mod common;

use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
use laze::view::View;
use common::Output;
use laze::templates::Error;
use laze_cli::TemplateSet;
use std::path::{Path, PathBuf};

fn generate(doc: &[u8], templates: &TemplateSet) -> Result<Output, Error> {
    let html = [("laze:html".to_string(), "laze::html".to_string())];
    common::generate(doc, &[], &html, templates, &[])
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn templates() -> TemplateSet {
    TemplateSet::read(&repo().join("crates/laze/templates/rust")).unwrap()
}

/// Returns the files that do not hold their bytes. With `LAZE_UPDATE=1`, writes them.
fn stale(files: Vec<(PathBuf, Vec<u8>)>) -> Vec<PathBuf> {
    let update = std::env::var("LAZE_UPDATE").is_ok_and(|v| v == "1");
    let mut stale = Vec::new();
    for (path, new) in files {
        if update {
            std::fs::write(&path, new).unwrap();
        } else if read(&path) != new {
            stale.push(path);
        }
    }
    stale
}

#[test]
fn views_are_current() {
    let modules = [
        ("schema", "meta"),
        ("layout", "layout"),
        ("program", "program"),
    ];
    let links = modules.map(|(name, module)| (format!("laze:{name}"), format!("laze::formats::{module}")));
    // The built-in schemas as their documents are now. This build holds them as they were.
    let b = laze::formats::bundle::PACKAGE;
    let mut list = b.schemas().to_vec();
    list.push(*laze_cli::generator::PACKAGE.linked());
    let mut built_in = Vec::new();
    for (place, doc) in [
        "crates/laze/src/schemas/layout.json",
        "crates/laze/src/schemas/schema.json",
        "crates/laze/src/schemas/program.json",
        "crates/laze/src/schemas/bundle.json",
        "crates/laze-cli/src/generator.json",
    ]
    .into_iter()
    .enumerate()
    {
        let mut a = laze::view::Arena::new();
        let schema = laze::json::decode(TYPE_SCHEMA, &read(&repo().join(doc)), &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
        let laze::Linked { hash: old, imports, .. } = list[place];
        let compiled = laze::schemas::compile(a.get(schema), &list[..place], imports, &mut |e| panic!("{e}")).unwrap();
        let (file, hash): (&[u8], &str) = (Vec::leak(compiled.file.into_owned()), String::leak(compiled.hash.into_owned()));
        list[place] = laze::Linked::embed(file, hash, imports);
        built_in.push((doc, file, old, hash));
    }
    let bundle = laze::Package::new(&list[..=b.place() as usize], b.place());
    let moved = (bundle.linked().hash != laze::formats::bundle::SCHEMA_HASH).then(|| bundle.get("compiled").unwrap());
    let mut files = Vec::new();
    for (schema, views) in [
        ("crates/laze/src/schemas/schema.json", "crates/laze/src/formats/meta.rs"),
        ("crates/laze/src/schemas/layout.json", "crates/laze/src/formats/layout.rs"),
        ("crates/laze/src/schemas/program.json", "crates/laze/src/formats/program.rs"),
        ("crates/laze/src/schemas/bundle.json", "crates/laze/src/formats/bundle.rs"),
        ("crates/laze-cli/src/generator.json", "crates/laze-cli/src/generator.rs"),
        ("crates/laze/src/wasm/info.json", "crates/laze/src/wasm/info.rs"),
        ("conformance/gen/basecase/schema.json", "testdata/basecase/basecase.rs"),
        ("examples/bookstore/schema.json", "examples/bookstore/gen/rust/src/bookstore.rs"),
    ] {
        let path = repo().join(views);
        let out = common::generate(&read(&repo().join(schema)), &[], &links, &templates(), &[])
            .unwrap_or_else(|e| panic!("{schema}: {e}"));
        let (embed, mut file) = out.embed.expect("templates/rust embeds a file");
        let mut code = out.main;
        for &(doc, now, old, hash) in &built_in {
            code = code.replace(old, hash);
            if doc == schema {
                file = now.to_vec();
            }
        }
        if let Some(to) = moved {
            let mut json = Vec::new();
            laze::json::encode(&mut laze::view::Arena::new(), laze::formats::bundle::TYPE_COMPILED, View { mem: &file, off: laze::RESERVED }, &mut json).unwrap();
            let mut tree = common::tree::parse(&json).unwrap();
            shift_exprs(&mut tree, to);
            let json = tree.to_string().into_bytes();
            let mut a = laze::view::Arena::new();
            let off = laze::json::decode(to, &json, &mut a).unwrap_or_else(|e| panic!("{schema}: {e}: only an option may be added or removed"));
            let mut out = laze::view::Arena::new();
            assert_eq!(to.copy(View { mem: a.as_bytes(), off }, &mut out).unwrap(), laze::RESERVED);
            file = out.into_vec();
            file[..laze::COMPILED_HEADER.len()].copy_from_slice(&laze::COMPILED_HEADER);
        }
        files.extend([(path.with_file_name(embed), file), (path, code.into_bytes())]);
    }
    let stale = stale(files);
    assert!(stale.is_empty(), "{stale:?} differ. LAZE_UPDATE=1 writes them");
}

#[test]
fn examples_are_current() {
    let examples = repo().join("examples");
    let hello = read(&examples.join("hello/schema.json"));
    let pages = read(&examples.join("pages/templates/package.json"));
    let uses = [("example:hello".to_string(), hello.clone())];
    let links = [("example:hello", "super::hello"), ("laze:html", "laze::html")].map(|(name, module)| (name.to_string(), module.to_string()));
    let mut files = Vec::new();
    for (doc, uses, links, dir) in [
        (&hello, &[][..], &[][..], "hello/src"),
        (&hello, &[], &[], "pages/src"),
        (&pages, &uses, &links, "pages/src"),
    ] {
        let out = common::generate(doc, uses, links, &templates(), &[]).unwrap_or_else(|e| panic!("{dir}: {e}"));
        let (embed, file) = out.embed.expect("templates/rust embeds a file");
        let dir = examples.join(dir);
        files.extend([(dir.join(embed), file), (dir.join(out.path), out.main.into_bytes())]);
    }
    let mut a = laze::view::Arena::new();
    let hello = laze::json::decode(TYPE_SCHEMA, &hello, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let set = TemplateSet::read(&examples.join("pages/templates")).unwrap();
    let file = set.compile(laze::templates::Mode::Html, &[a.get(hello)], &mut |d| panic!("{d}")).unwrap();
    files.push((examples.join("pages/pages.laze"), file));
    let stale = stale(files);
    assert!(stale.is_empty(), "{stale:?} differ. LAZE_UPDATE=1 writes them");
}

fn shift_exprs(compiled: &mut common::tree::Value, to: laze::Type<'_>) {
    use common::tree::Value;
    fn member<'v>(v: &'v mut Value, key: &str) -> Option<&'v mut Value> {
        match v {
            Value::Object(ms) => ms.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    let by = i64::from(to.node().size()) - i64::from(laze::formats::bundle::TYPE_COMPILED.node().size());
    assert!(by % 8 == 0, "a compiled schema's inline part grows by {by} bytes, which is not a multiple of 8");
    let Some(Value::Array(types)) = member(compiled, "layout").and_then(|l| member(l, "types")) else {
        panic!("a compiled schema has a layout");
    };
    for t in types {
        if let Some(Value::Number(n)) = member(t, "expr") {
            *n = (n.parse::<i64>().unwrap() + by).to_string();
        }
    }
}

#[test]
fn output_is_rustfmt_clean() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let corpus = common::tree::parse(&read(&repo().join("conformance/values/schemas.json"))).unwrap();
    let docs = corpus.get("schemas").and_then(|s| s.as_array()).unwrap();
    let mut docs: Vec<Vec<u8>> = docs.iter().map(|d| d.as_str().unwrap().as_bytes().to_vec()).collect();
    docs.push(read(&repo().join("conformance/gen/extra.json")));
    docs.push(read(&repo().join("conformance/gen/basecase/schema.json")));
    docs.push(read(&repo().join("conformance/gen/catalog.json")));
    docs.push(read(&repo().join("conformance/gen/trusted.json")));
    let templates = templates();
    let mut srcs: Vec<(String, String)> = Vec::new();
    for (i, doc) in docs.iter().enumerate() {
        srcs.push((format!("schema {i}"), generate(doc, &templates).unwrap_or_else(|e| panic!("{i}: {e}")).main));
    }
    for (name, src) in &srcs {
        let child =
            Command::new("rustfmt").args(["--edition", "2024"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
        let Ok(mut child) = child else {
            eprintln!("skipped: can't run rustfmt");
            return;
        };
        child.stdin.take().unwrap().write_all(src.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
        let got = String::from_utf8_lossy(&out.stdout);
        assert!(got == *src, "{name}: rustfmt gives\n{got}");
    }
}

fn nested(n: usize) -> Vec<u8> {
    let mut t = r#""v""#.to_string();
    for _ in 0..n {
        t = format!(r#"{{"$type":"list","of":{t}}}"#);
    }
    format!(r#"{{"$schema":"laze:schema","$package":"example:case","v":{{"$type":"record","f":{t}}}}}"#).into_bytes()
}

#[test]
fn deep_types() {
    let out = generate(&nested(27), &templates()).unwrap_or_else(|e| panic!("{e}"));
    assert!(out.main.contains(&format!("{}V<'a>{}", "view::List<'a, ".repeat(27), ">".repeat(27))));
    let e = generate(&nested(28), &templates()).unwrap_err();
    assert!(e.to_string().starts_with("schema: depth_limit at "), "{e}");
    let doc = br#"{"$schema":"laze:schema","$package":"example:case","a":{"$type":"box","of":{"$type":"option","of":"a"}}}"#;
    let out = generate(doc, &templates()).unwrap_or_else(|e| panic!("{e}"));
    assert!(out.main.contains("pub struct A as view::Boxed<'static, view::Opt<'static, A<'static>>>: PACKAGE.at(0);"));
    assert!(!out.main.contains("compile_error!"));
    let lists: Vec<String> = (0..60).map(|i| format!(r#""l{i}":{{"$type":"list","of":"l{}"}}"#, i + 1)).collect();
    let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:case",{},"l60":"u8"}}"#, lists.join(","));
    let out = generate(doc.as_bytes(), &templates()).unwrap_or_else(|e| panic!("{e}"));
    assert!(out.main.contains("pub type L0<'a> = view::List<'a, L1<'a>>;"), "{}", out.main);
}

#[test]
fn reserved_names() {
    let doc = br#"{"$schema":"laze:schema","$package":"example:case","$use":{"view":"x:view","core":"x:core","rustfmt":"x:rustfmt"},
        "arena":{"$type":"record","a":"view.some","b":"core.some"},"error":{"$type":"record","a":"u8"},"ok":"error","sync":"error","n":"error",
        "t":{"$type":"interface","f":{"$type":"func"}}}"#;
    let docs = ["x:view", "x:core", "x:rustfmt"].map(|name| {
        let doc = format!(r#"{{"$schema":"laze:schema","$package":"{name}","some":{{"$type":"flags","flags":["a"]}}}}"#);
        (name.to_string(), doc.into_bytes())
    });
    let links = ["view", "core", "rustfmt"].map(|name| (format!("x:{name}"), format!("crate::{name}")));
    let out = common::generate(doc, &docs, &links, &templates(), &[]).unwrap_or_else(|e| panic!("{e}"));
    for want in [
        "use crate::core as core_;",
        "use crate::rustfmt as rustfmt_;",
        "use crate::view as view_;",
        "pub struct Arena, ArenaMut:",
        "pub fn a(self) -> view_::Some_<'a> {",
        "pub struct Error, ErrorMut:",
        "pub type Ok_<'a> = Error<'a>;",
        "pub type OkRef = view::Ref<Ok_<'static>>;",
        "pub type Sync_<'a> = Error<'a>;",
        "pub type N_<'a> = Error<'a>;",
        "pub trait T_: Sync {",
        "pub struct TClient<'a> {",
    ] {
        assert!(out.main.contains(want), "{want}: {}", out.main);
    }
    let doc = br#"{"$schema":"laze:schema","$package":"example:case","t":"string"}"#;
    let out = generate(doc, &templates()).unwrap_or_else(|e| panic!("{e}"));
    assert!(out.main.contains("pub type T_<'a> = view::Str<'a>;"), "{}", out.main);
}

#[test]
fn keyword_modules() {
    let doc = br#"{"$schema":"laze:schema","$package":"example:case","$use":{"a":"example:type"},"t":"a.t"}"#;
    let used = br#"{"$schema":"laze:schema","$package":"example:type","t":"u8"}"#;
    let mut a = laze::view::Arena::new();
    let used = laze::json::decode(TYPE_SCHEMA, used, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let uses = [a.get(used)];
    let files = templates().generate(("case", doc), &uses, &[], &[]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["case.laze", "case.rs", "type_.laze", "type_.rs"]);
    assert!(std::str::from_utf8(&files[1].bytes).unwrap().contains("use super::type_ as a;"));
}

#[test]
fn clippy_allows() {
    let (new, own) = ("new_ret_no_self", "wrong_self_convention");
    for (decl, want) in [
        (r#"{"$type":"record","new":"u8"}"#, [vec![new], vec![]]),
        (r#"{"$type":"record","fromUrl":"u8","clone":"string"}"#, [vec!["should_implement_trait", own], vec![]]),
        (r#"{"$type":"record","toThing":{"$type":"record","a":"u8"}}"#, [vec![own], vec![own]]),
        (r#"{"$type":"flags","flags":["new"]}"#, [vec![new], vec![]]),
        (r#"{"$type":"variant","new":"u8","b":null}"#, [vec![], vec![]]),
        (r#"{"$type":"record","len":"u8"}"#, [vec!["len_without_is_empty"], vec![]]),
        (r#"{"$type":"record","news":"u8","isto":"u8"}"#, [vec![], vec![]]),
    ] {
        let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:case","x":{decl}}}"#);
        let out = generate(doc.as_bytes(), &templates()).unwrap_or_else(|e| panic!("{decl}: {e}"));
        let got = ["X", "XMut"].map(|t| {
            let (before, _) = out.main.split_once(&format!("impl<'a> {t}<'a> {{")).unwrap();
            let allows = before.rsplit("\n\n").next().unwrap().lines();
            allows.map(|l| l.strip_prefix("#[allow(clippy::").unwrap().trim_end_matches(")]")).collect::<Vec<_>>()
        });
        assert_eq!(got, want, "{decl}");
    }
}
