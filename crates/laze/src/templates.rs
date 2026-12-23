//! A template language whose expressions are CEL (`spec/template.md`).
//!
//! A template set is a package and its sources. The world of the package exports the interfaces
//! whose funcs the set renders, and imports the interfaces that the set uses.
//!
//! 1. [`compile`](compile()) compiles a set to a `.laze` file, with the feature `compile`.
//! 2. [`Set::load`] loads the file, with the feature `runtime`.
//! 3. [`Instance::new`] links the set to an implementation of each interface that it imports.
//! 4. [`Instance::export`] and [`Export::func`] find a func by name, and [`Func::render`] renders
//!    it.
//!
//! An [`Export`] is an [`Implementation`](crate::link::Implementation), so another set can import
//! it. The typed client that `laze gen -t templates/rust` writes for a package also calls it.

#[cfg(feature = "compile")]
mod bundle;
#[cfg(feature = "compile")]
mod compile;
#[cfg(feature = "compile")]
mod declare;
pub(crate) mod escape;
#[cfg(feature = "compile")]
mod flow;
#[cfg(feature = "compile")]
mod html;
#[cfg(feature = "compile")]
mod parse;
mod run;

#[cfg(feature = "compile")]
pub use compile::{compile, CompileError, Diagnostic, Mode, Severity};
pub use run::{
    At, Error, Export, Func, Instance, InstanceError, RenderError, Set, CHUNK, MAX_DEPTH, MAX_PARAMS,
};
pub(crate) use run::last;

#[cfg(test)]
pub(crate) mod tests;
