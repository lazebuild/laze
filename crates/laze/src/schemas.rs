//! The compiler of schema documents (`spec/schema.md` Building).
//!
//! [`build`] compiles root documents and the packages that they use. [`compile`] compiles one
//! document against schemas that are already compiled. The result of each document is a
//! [`Compiled`] schema, which is a `.laze` file and a hash.
//!
//! The compiler also runs in WebAssembly, on the default stack of 1 MiB.

mod check_json;
pub(crate) mod fault;
mod hash;
mod interfaces;
mod layout_hash;
mod make_json;
mod make_layout;
mod nodes;
mod build;
mod rules;
mod sha;
mod sizes;

pub(crate) use build::accepts;
pub(crate) use build::check;
#[cfg(test)]
pub(crate) use build::build_list;
pub use build::{build, compile, Built, Code, CompileError, Compiled, Error};

/// The `$schema` of every schema document, which is the package name of the meta-schema.
pub const SCHEMA_PACKAGE: &str = "laze:schema";

/// The meta-schema, `spec/schema.json`.
pub const SCHEMA_JSON: &str = include_str!("schemas/schema.json");

/// The schema of layouts, `spec/layout.json`.
pub const LAYOUT_JSON: &str = include_str!("schemas/layout.json");

#[cfg(test)]
pub(crate) fn leak_link(doc: &[u8]) -> crate::Package<'static> {
    leak_with(doc, &[])
}

/// Builds `doc` with the documents `uses`, and leaks the list.
#[cfg(test)]
pub(crate) fn leak_with(doc: &[u8], uses: &[&[u8]]) -> crate::Package<'static> {
    let a: &'static mut crate::view::Arena = Box::leak(Box::new(crate::view::Arena::new()));
    let refs: Vec<_> = [doc].iter().chain(uses).map(|t| crate::json::decode(crate::formats::meta::TYPE_SCHEMA, t, a).map(|off| -> crate::formats::meta::SchemaRef { a.ref_at(off) }).unwrap_or_else(|e| panic!("{e:?}"))).collect();
    let a: &'static crate::view::Arena = a;
    let docs: Vec<_> = refs.into_iter().map(|r| a.get(r)).collect();
    let built: &'static [Compiled] = build_list(&docs[..1], &docs[1..]).unwrap_or_else(|e| panic!("{e}")).leak();
    let list: &'static [crate::Linked<'static>] = built.iter().map(Compiled::linked).collect::<Vec<_>>().leak();
    let schema = list.iter().position(|l| l.package() == docs[0].package().as_str()).expect("the root built") as u32;
    crate::Package { schemas: list, schema }
}
