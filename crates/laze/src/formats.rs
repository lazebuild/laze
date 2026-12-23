//! Views of the formats of laze itself, generated from the schemas in `spec/`. Only a tool that
//! reads or writes these formats needs them.

/// The `.laze` file of a compiled schema, a [`Compiled`](bundle::Compiled) (`spec/bundle.md`).
#[allow(missing_docs)]
pub mod bundle;
/// The layout of the types of a schema, a [`Layout`](layout::Layout) (`spec/layout.md`).
#[allow(missing_docs)]
pub mod layout;
/// A schema document, a [`Schema`](meta::Schema) (`spec/schema.md`).
#[allow(missing_docs)]
pub mod meta;
/// Compiled rules or templates, a [`Program`](program::Program) (`spec/program.md`).
#[allow(missing_docs)]
pub mod program;
