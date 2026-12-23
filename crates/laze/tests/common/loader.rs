use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use laze::formats::meta::{Schema, SchemaRef, TYPE_SCHEMA};
use laze::schemas::{Built, Code, Error};
use laze::view::Arena;
use laze::Package;

/// Calls [`laze::schemas::build`], and returns the error that it writes.
pub fn build(roots: &[Schema<'_>], uses: &[Schema<'_>]) -> Result<Built, Error> {
    let mut error = None;
    let built = laze::schemas::build(roots, uses, &mut |e| {
        error = Some(e.clone());
        Ok(())
    });
    built.map_err(|_| error.expect("an error"))
}

/// Builds the document `root` as a host does. It loads the document of each package that a `$use`
/// names through `fetch`, and puts the reason for a missing one in the `load` error. If the root
/// does not decode, the error has no package name.
pub fn build_by_name(root: &[u8], mut fetch: impl FnMut(&str) -> Result<Vec<u8>, String>) -> Result<Built, Error> {
    if let Err(e) = laze::json::decode(TYPE_SCHEMA, root, &mut Arena::new()) {
        let mut at = Vec::new();
        laze::json::decode_pointer(root, e, &mut at);
        return Err(Error { package: String::new(), code: Code::Json(e.code), pointer: String::from_utf8(at).unwrap(), message: String::new() });
    }
    let mut texts = vec![root.to_vec()];
    let (mut loaded, mut why) = (BTreeSet::new(), BTreeMap::new());
    let mut i = 0;
    while i < texts.len() {
        let mut a = Arena::new();
        let doc = laze::json::decode(TYPE_SCHEMA, &texts[i], &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap_or_else(|e| panic!("{e:?}"));
        let doc = a.get(doc);
        loaded.insert(doc.package().as_str().to_string());
        let names: Vec<String> = doc.uses().get().into_iter().flatten().map(|e| e.value().as_str().to_string()).collect();
        for name in names {
            if !loaded.insert(name.clone()) {
                continue;
            }
            let mut b = Arena::new();
            match fetch(&name).and_then(|text| laze::json::decode(TYPE_SCHEMA, &text, &mut b).map(|off| -> SchemaRef { b.ref_at(off) }).map(|d| b.get(d).package().as_str().to_string()).map(|p| (text, p)).map_err(|e| e.to_string())) {
                Ok((text, package)) => {
                    loaded.insert(package);
                    texts.push(text);
                }
                Err(e) => drop(why.insert(name, e)),
            }
        }
        i += 1;
    }
    let mut a = Arena::new();
    let refs: Vec<_> = texts.iter().map(|t| laze::json::decode(TYPE_SCHEMA, t, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap()).collect();
    let docs: Vec<Schema<'_>> = refs.into_iter().map(|r| a.get(r)).collect();
    build(&docs[..1], &docs[1..]).map_err(|mut e| {
        if let (Code::Load, Some(w)) = (e.code, why.get(&e.message)) {
            e.message = format!("{}: {w}", e.message);
        }
        e
    })
}

/// Leaks the list of a build of one root, and returns the root.
pub fn leak_built(built: Built) -> Package<'static> {
    let built: &'static Built = Box::leak(Box::new(built));
    let schemas: &'static laze::Schemas<'static> = Box::leak(Box::new(built.schemas()));
    schemas.at(schemas.list().len() as u32 - 1).unwrap()
}

/// Builds the document `root` with the documents `docs`, each by the name in a `$use`, and leaks
/// the list.
pub fn leak(root: &[u8], docs: &[(String, Vec<u8>)]) -> Result<Package<'static>, Error> {
    let fetch = |name: &str| docs.iter().find(|(n, _)| n == name).map(|(_, t)| t.clone()).ok_or_else(|| "no document".to_string());
    build_by_name(root, fetch).map(leak_built)
}

/// Builds the document at `path` and leaks the list. The document of each package that it uses is
/// in the file beside it that is named for the package.
pub fn leak_file(path: &Path) -> Result<Package<'static>, Error> {
    let text = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let dir = path.parent().unwrap();
    let fetch = |name: &str| {
        let file = dir.join(format!("{}.json", name.split('@').next().unwrap().rsplit(':').next().unwrap()));
        std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))
    };
    build_by_name(&text, fetch).map(leak_built)
}

pub fn package_of(text: &[u8]) -> String {
    let mut a = Arena::new();
    let doc = laze::json::decode(TYPE_SCHEMA, text, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap_or_else(|e| panic!("{e:?}"));
    a.get(doc)
        .package()
        .as_str()
        .to_string()
}

pub fn link(doc: &[u8]) -> Package<'static> {
    leak(doc, &[]).unwrap_or_else(|e| panic!("{e}"))
}
