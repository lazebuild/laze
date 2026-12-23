mod common;

use std::fs;
use std::path::Path;

#[test]
fn golden() {
    let update = std::env::var("LAZE_UPDATE").is_ok_and(|v| v == "1");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../laze/templates");
    let mut sets: Vec<_> = fs::read_dir(&root).unwrap().map(|e| e.unwrap().path()).collect();
    sets.sort();
    let mut failed = Vec::new();
    let mut count = 0;
    for set in sets.iter().filter(|s| s.join("testdata").is_dir()) {
        let templates = laze_cli::TemplateSet::read(set).unwrap();
        let data = set.join("testdata");
        let mut names: Vec<String> = fs::read_dir(&data)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".json") || n.ends_with(".golden"))
            .collect();
        names.sort();
        let schemas = data.join("schemas");
        let mut docs = Vec::new();
        let mut links = Vec::new();
        for e in fs::read_dir(&schemas).into_iter().flatten() {
            let file = e.unwrap().file_name().into_string().unwrap();
            let text = fs::read(schemas.join(&file)).unwrap();
            let package = common::loader::package_of(&text);
            links.push((package.clone(), format!("crate::{}", file.split('.').next().unwrap())));
            docs.push((package, text));
        }
        for n in &names {
            let golden = data.join(n);
            let Some(name) = n.strip_suffix(".json") else {
                if !names.contains(&n.replace(".golden", ".json")) {
                    if update {
                        fs::remove_file(&golden).unwrap();
                    } else {
                        failed.push(format!("{}: no input", golden.display()));
                    }
                }
                continue;
            };
            count += 1;
            let doc = fs::read(data.join(n)).unwrap();
            let out = common::generate(&doc, &docs, &links, &templates, &[])
                .unwrap_or_else(|e| panic!("{}: {e}", data.join(n).display()));
            let golden = data.join(format!("{name}.golden"));
            if update {
                fs::write(&golden, &out.main).unwrap();
            } else if fs::read_to_string(&golden).ok().as_deref() != Some(out.main.as_str()) {
                failed.push(format!("{}: differs; LAZE_UPDATE=1 rewrites it", golden.display()));
            }
        }
    }
    assert!(count > 0, "no golden inputs");
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
