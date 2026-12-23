use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn statements(file: &Path) -> Vec<String> {
    let text = fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let (mut out, mut open) = (Vec::new(), false);
    for line in text.lines() {
        if open {
            let s: &mut String = out.last_mut().unwrap();
            s.push(' ');
            s.push_str(line.trim());
            open = !line.contains(';');
        } else if line.starts_with("pub ") {
            open = line.starts_with("pub use ") && !line.contains(';');
            out.push(line.to_string());
        }
    }
    out
}

fn names(file: PathBuf, dir: PathBuf, out: &mut BTreeSet<String>) {
    let mut files = vec![(file, dir)];
    while let Some((file, dir)) = files.pop() {
        for s in statements(&file) {
            if let Some(path) = s.strip_prefix("pub use ") {
                let path = path.trim_end_matches(';');
                if let Some(m) = path.strip_suffix("::*") {
                    files.push((dir.join(format!("{m}.rs")), dir.join(m)));
                } else if let Some((_, list)) = path.split_once("::{") {
                    let list = list.trim_end_matches('}').split(',').map(str::trim).filter(|n| !n.is_empty());
                    out.extend(list.map(|n| n.rsplit(' ').next().unwrap().to_string()));
                } else {
                    out.insert(path.rsplit("::").next().unwrap().to_string());
                }
                continue;
            }
            let words: Vec<&str> = s.split_whitespace().skip(1).collect();
            let at = words.iter().take(3).position(|&w| w == "fn").unwrap_or(0);
            if words[at] == "mod" {
                continue;
            }
            let name = words[at + 1];
            let end = name.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(name.len());
            out.insert(name[..end].to_string());
        }
    }
}

fn macros(out: &mut BTreeSet<String>) {
    let mut dirs = vec![src()];
    while let Some(dir) = dirs.pop() {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
                continue;
            }
            if p.extension().is_none_or(|x| x != "rs") {
                continue;
            }
            let text = fs::read_to_string(&p).unwrap();
            let mut lines = text.lines();
            while let Some(l) = lines.next() {
                if l == "#[macro_export]" {
                    let m = lines.next().unwrap().strip_prefix("macro_rules! ").unwrap();
                    out.insert(m.trim_end_matches(" {").to_string());
                }
            }
        }
    }
}

#[test]
fn api_doc_lists_each_modules_names() {
    let doc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/api.md");
    let doc = fs::read_to_string(&doc).unwrap();
    let table = doc.split("#### `laze`\n").nth(1).unwrap().trim_start().split("\n\n").next().unwrap();
    let (mut rows, mut errs) = (0, Vec::new());
    for row in table.lines().skip(2) {
        let cols: Vec<&str> = row.split('|').map(str::trim).collect();
        let (module, listed) = (cols[1].trim_matches('`'), cols[4]);
        rows += 1;
        if listed.is_empty() {
            continue;
        }
        let want: BTreeSet<String> = listed.split('`').skip(1).step_by(2).map(str::to_string).collect();
        let parts: Vec<&str> = module.split("::").skip(1).collect();
        let mut got = BTreeSet::new();
        if parts.is_empty() {
            names(src().join("lib.rs"), src(), &mut got);
            macros(&mut got);
        } else {
            let dir = parts.iter().fold(src(), |d, p| d.join(p));
            names(dir.with_extension("rs"), dir, &mut got);
        }
        if got != want {
            let missing: Vec<_> = got.difference(&want).collect();
            let extra: Vec<_> = want.difference(&got).collect();
            errs.push(format!("{module}: api.md lacks {missing:?} and lists {extra:?}"));
        }
    }
    assert!(rows > 10 && errs.is_empty(), "{rows} rows:\n{}", errs.join("\n"));
}
