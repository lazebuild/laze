//! Laze values: typed views over arena bytes, schemas, their rules, and templates.
//!
//! A schema declares types. A value of a type lies in an [`Arena`](view::Arena) in the Canonical
//! ABI layout, and a [`View`](view::View) reads it in place. The same bytes are encoded as JSON,
//! checked against rules, rendered by a template set and passed to a wasm guest, without a
//! conversion.
//!
//! An operation that needs working memory takes a work arena as its first argument. Keep one for
//! each thread and reuse it. An arena grows on the global allocator, or on the [`Heap`] that you give
//! it.
//!
//! # Build schemas at run time
//!
//! A schema document is a value of [`formats::meta::TYPE_SCHEMA`], which [`json::decode`] reads
//! from JSON. [`schemas::build`] compiles documents and the packages that they use. [`Schemas`]
//! finds a package or a type by name.
//!
//! ```
//! use laze::schemas::build;
//! use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
//! use laze::json;
//! use laze::view::Arena;
//!
//! let doc = br#"{"$schema": "laze:schema", "$package": "example:shop",
//!     "item": {"$type": "record", "name": {"$type": "string", "$rules": ["maxLength(8)"]}, "qty": "u32"},
//!     "pages": {"$type": "interface",
//!         "line": {"$type": "func", "params": {"i": "item", "out": {"$type": "sink", "of": "u8"}}}},
//!     "web": {"$type": "world", "exports": ["pages"]}}"#;
//! let mut a = Arena::new();
//! let off = json::decode(TYPE_SCHEMA, doc, &mut a)?;
//! let doc: SchemaRef = a.ref_at(off);
//! let built = build(&[a.get(doc)], &[], &mut |d| {
//!     eprintln!("{d}");
//!     Ok(())
//! })?;
//! let schemas = built.schemas();
//! let item = schemas.get("example:shop#item").unwrap();
//! assert_eq!(item.names().collect::<Vec<_>>(), ["name", "qty"]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! The examples below start from this `item`.
//!
//! # Create a value
//!
//! [`Arena::alloc_value`](view::Arena::alloc_value) allocates a zero value, and a
//! [`Writer`](view::Writer) sets its fields. To set a string, list, map or box, allocate it first.
//! Only an allocation can fail, if the arena has no room.
//!
//! For types that are known at compile time, `laze gen -t templates/rust` writes typed views with
//! setters such as `ItemMut::set_name`.
//!
//! ```
//! # use laze::schemas::build;
//! # use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
//! # use laze::json;
//! # use laze::view::{Arena, View};
//! # let doc = br#"{"$schema": "laze:schema", "$package": "example:shop",
//! #     "item": {"$type": "record", "name": {"$type": "string", "$rules": ["maxLength(8)"]}, "qty": "u32"},
//! #     "pages": {"$type": "interface",
//! #         "line": {"$type": "func", "params": {"i": "item", "out": {"$type": "sink", "of": "u8"}}}},
//! #     "web": {"$type": "world", "exports": ["pages"]}}"#;
//! # let mut a = Arena::new();
//! # let off = json::decode(TYPE_SCHEMA, doc, &mut a)?;
//! # let doc: SchemaRef = a.ref_at(off);
//! # let built = build(&[a.get(doc)], &[], &mut |_| Ok(()))?;
//! # let schemas = built.schemas();
//! # let item = schemas.get("example:shop#item").unwrap();
//! let mut v = Arena::new();
//! let r = v.alloc_value(item)?;
//! let name = v.alloc_str("pen")?;
//! let mut w = v.writer(item, r);
//! w.field("name").unwrap().set_str(name);
//! w.field("qty").unwrap().set(3u32);
//! let pen = View { mem: v.as_bytes(), off: r.off() };
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Encode and decode JSON
//!
//! [`json::encode`] writes a value as JSON, and [`json::decode`] reads JSON into an arena
//! (`spec/json.md`). The module [`cbor`] has the same funcs for CBOR, which is smaller, and faster
//! to read and to write (`spec/cbor.md`).
//!
//! ```
//! # use laze::schemas::build;
//! # use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
//! # use laze::json;
//! # use laze::view::{Arena, View};
//! # let doc = br#"{"$schema": "laze:schema", "$package": "example:shop",
//! #     "item": {"$type": "record", "name": {"$type": "string", "$rules": ["maxLength(8)"]}, "qty": "u32"},
//! #     "pages": {"$type": "interface",
//! #         "line": {"$type": "func", "params": {"i": "item", "out": {"$type": "sink", "of": "u8"}}}},
//! #     "web": {"$type": "world", "exports": ["pages"]}}"#;
//! # let mut a = Arena::new();
//! # let off = json::decode(TYPE_SCHEMA, doc, &mut a)?;
//! # let doc: SchemaRef = a.ref_at(off);
//! # let built = build(&[a.get(doc)], &[], &mut |_| Ok(()))?;
//! # let schemas = built.schemas();
//! # let item = schemas.get("example:shop#item").unwrap();
//! # let mut v = Arena::new();
//! # let r = v.alloc_value(item)?;
//! # let name = v.alloc_str("pen")?;
//! # let mut w = v.writer(item, r);
//! # w.field("name").unwrap().set_str(name);
//! # w.field("qty").unwrap().set(3u32);
//! # let pen = View { mem: v.as_bytes(), off: r.off() };
//! let mut work = Arena::new(); // working memory, kept for the next call
//! let mut text = Vec::new();
//! laze::json::encode(&mut work, item, pen, &mut text)?;
//! assert_eq!(text, br#"{"name":"pen","qty":3}"#);
//!
//! let mut b = Arena::new();
//! let off = laze::json::decode(item, &text, &mut b)?;
//! # assert_eq!(b.as_bytes()[off as usize..], v.as_bytes()[pen.off as usize..]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Check a value against its rules
//!
//! [`values::Rules`] runs the `$rules` of a type (`spec/rules.md`). A check passes each violation
//! to a closure, within a [`Budget`].
//!
//! ```
//! # use laze::schemas::build;
//! # use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
//! # use laze::json;
//! # use laze::view::{Arena, View};
//! # let doc = br#"{"$schema": "laze:schema", "$package": "example:shop",
//! #     "item": {"$type": "record", "name": {"$type": "string", "$rules": ["maxLength(8)"]}, "qty": "u32"},
//! #     "pages": {"$type": "interface",
//! #         "line": {"$type": "func", "params": {"i": "item", "out": {"$type": "sink", "of": "u8"}}}},
//! #     "web": {"$type": "world", "exports": ["pages"]}}"#;
//! # let mut a = Arena::new();
//! # let off = json::decode(TYPE_SCHEMA, doc, &mut a)?;
//! # let doc: SchemaRef = a.ref_at(off);
//! # let built = build(&[a.get(doc)], &[], &mut |_| Ok(()))?;
//! # let schemas = built.schemas();
//! # let item = schemas.get("example:shop#item").unwrap();
//! # let mut v = Arena::new();
//! # let r = v.alloc_value(item)?;
//! # let name = v.alloc_str("pen")?;
//! # let mut w = v.writer(item, r);
//! # w.field("name").unwrap().set_str(name);
//! # w.field("qty").unwrap().set(3u32);
//! # let pen = View { mem: v.as_bytes(), off: r.off() };
//! use laze::values::Rules;
//!
//! let rules = Rules::new(item)?; // once per type
//! let mut work = Arena::new();
//! let mut found = Vec::new();
//! let r = v.alloc_value(item)?;
//! let name = v.alloc_str("fountain pen")?;
//! v.writer(item, r).field("name").unwrap().set_str(name);
//! let long = View { mem: v.as_bytes(), off: r.off() };
//! rules.check(&mut work, long, &mut |x| {
//!     found.push(format!("{}: {}", x.path(), x.rule()));
//!     Ok(())
//! }, laze::Budget::Untrusted)?;
//! assert_eq!(found, ["/name: maxLength"]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Render a value with a template set
//!
//! [`templates::compile`] compiles the templates of a package to a `.laze` file.
//! [`templates::Set::load`] loads the file, [`templates::Instance`] links it to the interfaces that
//! it imports, and [`templates::Func::render`] renders a func that it exports.
//!
//! Generated code has a typed client for each interface, with a method for each func.
//!
//! ```
//! # use laze::schemas::build;
//! # use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
//! # use laze::json;
//! # use laze::view::{Arena, View};
//! # let doc = br#"{"$schema": "laze:schema", "$package": "example:shop",
//! #     "item": {"$type": "record", "name": {"$type": "string", "$rules": ["maxLength(8)"]}, "qty": "u32"},
//! #     "pages": {"$type": "interface",
//! #         "line": {"$type": "func", "params": {"i": "item", "out": {"$type": "sink", "of": "u8"}}}},
//! #     "web": {"$type": "world", "exports": ["pages"]}}"#;
//! # let mut a = Arena::new();
//! # let off = json::decode(TYPE_SCHEMA, doc, &mut a)?;
//! # let doc: SchemaRef = a.ref_at(off);
//! # let built = build(&[a.get(doc)], &[], &mut |_| Ok(()))?;
//! # let schemas = built.schemas();
//! # let item = schemas.get("example:shop#item").unwrap();
//! # let mut v = Arena::new();
//! # let r = v.alloc_value(item)?;
//! # let name = v.alloc_str("pen")?;
//! # let mut w = v.writer(item, r);
//! # w.field("name").unwrap().set_str(name);
//! # w.field("qty").unwrap().set(3u32);
//! # let pen = View { mem: v.as_bytes(), off: r.off() };
//! use laze::link::Arg;
//! use laze::templates::{compile, Instance, Mode, Set};
//!
//! let shop = schemas.package("example:shop").unwrap();
//! let source = "{% define line %}{{ i.qty }} x {{ i.name }}{% end %}";
//! let file = compile(Mode::Text, shop, &[("line.tmpl", source)], &mut |_| Ok(()))?;
//! let set = Set::load(&file, &[shop])?;
//! let instance = Instance::new(&set, &[])?; // no imports to link
//! let pages = instance.export("pages").unwrap();
//! let line = pages.func("line").unwrap();
//!
//! let mut out = Vec::new();
//! let mut work = Arena::new();
//! line.render(&mut work, &mut [Arg::Value(pen), Arg::Sink(&mut out)], laze::Budget::Untrusted)?;
//! assert_eq!(out, b"3 x pen");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Call a wasm function
//!
//! A value passes to a wasm guest as the bytes of its arena, with one copy and no encoding
//! (`spec/abi.md`). [`wasm`] has the parts of the call ABI that a host needs, and the feature
//! `guest` adds those of a guest.
//!
//! The library has no wasm engine. A host implements [`Implementation`](link::Implementation) over
//! an engine. `examples/bookstore/rust-host` does so over wasmtime.
//!
//! # Features
//!
//! The crate is `no_std` and needs `alloc`. With `default-features = false` it has [`view`],
//! [`link`], [`html`], [`wasm`] and [`formats`]. The features add:
//!
//! - `json`: the module [`json`].
//! - `cbor`: the module [`cbor`]. Needs `json`.
//! - `runtime`: [`values`], and the part of [`templates`] that loads and renders a set. Needs
//!   `json`.
//! - `compile`: [`schemas`], and the part of [`templates`] that compiles a set. Needs `runtime`
//!   and `json`.
//! - `guest`: the module `wasm::guest`.
//!
//! The default is `compile`, `runtime`, `json` and `cbor`.
#![cfg_attr(not(test), no_std)]
#![deny(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;
extern crate self as laze;

#[cfg(feature = "cbor")]
pub mod cbor;
#[cfg(feature = "compile")]
mod cel;
#[cfg(all(test, feature = "compile"))]
#[allow(dead_code, missing_docs)]
#[path = "../tests/common/mod.rs"]
mod common;
#[cfg(all(test, feature = "compile"))]
#[path = "../tests/internal/mod.rs"]
mod internal;
#[cfg(test)]
#[allow(unsafe_code)]
#[path = "../benches/counting.rs"]
mod counting;
#[cfg(feature = "json")]
mod codec;
mod expr;
pub mod formats;
mod heap;
pub use heap::{Heap, GLOBAL};
pub mod html;
#[cfg(feature = "json")]
pub mod json;
#[cfg(feature = "runtime")]
mod machine;
#[cfg(feature = "runtime")]
pub use machine::LoadError;
mod limits;
pub use limits::{Budget, Limits, Spent};
pub mod link;
mod linked;
mod node;
pub use linked::{hash_eq, Interface, LinkCode, LinkError, Linked, Package, Schemas, Type, COMPILED_HEADER, PROGRAM_HEADER};
#[cfg(feature = "compile")]
pub mod schemas;
#[cfg(feature = "runtime")]
pub mod templates;
mod text;
pub use text::Text;
#[cfg(all(test, feature = "compile"))]
mod value;
#[cfg(feature = "runtime")]
pub mod values;
pub mod view;
pub mod wasm;

/// The bytes at the start of an arena that never hold a value, so that offset 0 can mean null.
pub const RESERVED: u32 = 8;
