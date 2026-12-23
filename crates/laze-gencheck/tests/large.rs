use laze_cli::TemplateSet;
use std::path::Path;

fn sets() -> [TemplateSet; 2] {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let views = TemplateSet::read(&dir.join("../laze/templates/rust")).unwrap();
    let mut walk = views.clone();
    let main = walk.sources.iter_mut().find(|(label, _)| label == "main.tmpl").unwrap();
    main.1 = std::fs::read_to_string(dir.join("walk.tmpl")).unwrap();
    [views, walk]
}

fn schema(decls: impl Iterator<Item = (String, String)>) -> Vec<u8> {
    let decls: Vec<String> = decls.map(|(name, ty)| format!(r#""{name}":{ty}"#)).collect();
    format!(r#"{{"$schema":"laze:schema","$package":"example:case",{}}}"#, decls.join(",")).into_bytes()
}

#[test]
fn large_and_deep_schemas() {
    let n = 3000;
    let record = |i| format!(r#"{{"$type":"record","a":{{"$type":"record","x":"u8"}},"b":{{"$type":"list","of":"t{}"}}}}"#, (i + 1) % n);
    let large = schema((0..n).map(|i| (format!("t{i}"), record(i))));
    let rule = |i| format!(r#"[{{"id":"r{i}","expression":"true"}}]"#);
    let chain = (0..64).map(|i| (format!("a{i}"), format!(r#"{{"$type":"a{}","$rules":{}}}"#, i + 1, rule(i))));
    let deep = schema(chain.chain([("a64".to_string(), r#"{"$type":"record","x":"u8"}"#.to_string())]));
    let lists = (0..50).map(|i| (format!("l{i}"), format!(r#"{{"$type":"list","of":"l{}"}}"#, i + 1)));
    let nested = (0..25).fold(r#""l0""#.to_string(), |t, _| format!(r#"{{"$type":"list","of":{t}}}"#));
    let lists = schema(lists.chain([("l50".to_string(), nested)]));
    for (name, doc) in [("large", large), ("deep", deep), ("lists", lists)] {
        for set in &sets() {
            set.generate(("schema", &doc), &[], &[], &[]).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
}
