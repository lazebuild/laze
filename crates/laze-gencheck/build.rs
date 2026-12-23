#[allow(dead_code)]
#[path = "../laze/tests/common/tree.rs"]
mod tree;

use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
use laze::view::Arena;
use laze_cli::TemplateSet;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo = manifest.join("../..");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let values = repo.join("conformance/values/schemas.json");
    let basecase = repo.join("conformance/gen/basecase/schema.json");
    let inputs = repo.join("conformance/gen");
    let extra = inputs.join("extra.json");
    let templates = repo.join("crates/laze/templates/rust");
    let linked = ["api", "library", "cycle", "branch"].map(|n| (n, inputs.join(format!("linked/{n}.json"))));
    for p in [&values, &basecase, &extra, &templates, &manifest.join("walk.tmpl")].into_iter().chain(linked.iter().map(|l| &l.1)) {
        println!("cargo:rerun-if-changed={}", p.display());
    }

    let corpus = tree::parse(&read(&values)).unwrap();
    let mut docs: Vec<Vec<u8>> = corpus
        .get("schemas")
        .and_then(|s| s.as_array())
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap().as_bytes().to_vec())
        .collect();
    docs.push(read(&basecase));
    docs.push(read(&extra));

    let views = TemplateSet::read(&templates).unwrap();
    let mut walk = views.clone();
    let main = walk.sources.iter_mut().find(|(label, _)| label == "main.tmpl").expect("templates/rust's main.tmpl");
    main.1 = String::from_utf8(read(&manifest.join("walk.tmpl"))).unwrap();

    let (mut all, mut roots) = (String::new(), String::new());
    for (i, doc) in docs.iter().enumerate() {
        for (set, name) in [(&views, format!("s{i}.rs")), (&walk, format!("w{i}.rs"))] {
            generate(&out, &name, doc, &[], &[], set).unwrap_or_else(|e| panic!("schema {i}: {e}"));
        }
        writeln!(
            all,
            "pub mod s{i} {{\n    include!(concat!(env!(\"OUT_DIR\"), \"/s{i}/s{i}.rs\"));\n    pub mod walk {{\n        include!(concat!(env!(\"OUT_DIR\"), \"/w{i}/w{i}.rs\"));\n    }}\n}}"
        )
        .unwrap();
        let mut a = Arena::new();
        let root = laze::json::decode(TYPE_SCHEMA, doc, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
        let built = laze::schemas::build(&[a.get(root)], &[], &mut |e| panic!("{e}")).unwrap();
        let l = built.compiled().last().unwrap().linked();
        for k in (0..l.decl_count()).filter(|&k| l.layout.types().get(k).kind().is_type()) {
            let name = l.schema.declarations().entries().get(k).key().as_str();
            writeln!(
                roots,
                "    crate::Root {{ schema: {i}, name: {name:?}, validate: s{i}::walk::v{k}, walk: s{i}::walk::w{k}, copy: s{i}::walk::c{k} }},"
            )
            .unwrap();
        }
    }
    writeln!(all, "pub static ROOTS: &[crate::Root] = &[\n{roots}];").unwrap();

    let package = |name: &str| format!("example:{name}");
    let texts = linked.each_ref().map(|(_, path)| read(path));
    let links = ["api", "library"].map(|n| (package(n), format!("crate::linked::{n}")));
    all.push_str("pub mod linked {\n");
    for (name, path) in &linked {
        let file = format!("linked_{name}.rs");
        generate(&out, &file, &read(path), &texts, &links, &views).unwrap_or_else(|e| panic!("{name}: {e}"));
        writeln!(
            all,
            "    pub mod {name} {{\n        include!(concat!(env!(\"OUT_DIR\"), \"/linked_{name}/linked_{name}.rs\"));\n    }}"
        )
        .unwrap();
    }
    all.push_str("}\n");

    let html = [("laze:html".to_string(), "laze::html".to_string())];
    for name in ["catalog", "trusted"] {
        let doc = inputs.join(format!("{name}.json"));
        println!("cargo:rerun-if-changed={}", doc.display());
        generate(&out, &format!("{name}.rs"), &read(&doc), &[], &html, &views).unwrap_or_else(|e| panic!("{name}: {e}"));
        writeln!(all, "pub mod {name} {{\n    include!(concat!(env!(\"OUT_DIR\"), \"/{name}/{name}.rs\"));\n}}").unwrap();
    }
    fs::write(out.join("all.rs"), all).unwrap();

    let sets = inputs.join("set");
    println!("cargo:rerun-if-changed={}", sets.display());
    let shop = read(&sets.join("shop.json"));
    let mut a = Arena::new();
    let shop = laze::json::decode(TYPE_SCHEMA, &shop, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let uses = [a.get(shop)];
    let files = views.generate(("package.json", &read(&sets.join("pages/package.json"))), &uses, &html, &[]);
    for f in files.unwrap_or_else(|e| panic!("pages: {e}")) {
        fs::write(out.join(&f.path), f.bytes).unwrap();
    }
    let root = ["shop", "pages"].map(|m| format!("pub mod {m} {{\n    include!(concat!(env!(\"OUT_DIR\"), \"/{m}.rs\"));\n}}\n"));
    fs::write(out.join("set.rs"), root.concat()).unwrap();
}

fn generate(
    dir: &Path,
    name: &str,
    doc: &[u8],
    uses: &[Vec<u8>],
    links: &[(String, String)],
    set: &TemplateSet,
) -> Result<(), laze::templates::Error> {
    let mut a = Arena::new();
    let refs: Vec<_> = uses.iter().map(|t| laze::json::decode(TYPE_SCHEMA, t, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap()).collect();
    let uses: Vec<_> = refs.into_iter().map(|r| a.get(r)).collect();
    let dir = dir.join(name.strip_suffix(".rs").expect("a .rs file"));
    fs::create_dir_all(&dir).unwrap();
    for f in set.generate((name, doc), &uses, links, &[])? {
        let path = if f.path.ends_with(".laze") { f.path } else { name.to_string() };
        fs::write(dir.join(path), f.bytes).unwrap();
    }
    Ok(())
}

fn read(p: &Path) -> Vec<u8> {
    fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}
