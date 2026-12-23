//! The CEL subset of rules and templates, which `crates/laze/docs/cel.md` describes.

pub(crate) mod ast;
pub(crate) mod call;
pub(crate) mod check;
pub(crate) mod emit;
mod functions;
pub(crate) mod infer;
pub(crate) mod lower;
pub(crate) mod parse;
mod re;
pub(crate) mod rules;
pub(crate) mod scope;

#[cfg(test)]
mod eval;

#[cfg(test)]
pub(crate) use ast::Lit;
#[cfg(test)]
pub(crate) use eval::{program_of, Env, EvalError, FnId, Program};
#[cfg(test)]
pub(crate) use rules::{rules_of, Rule};
pub(crate) use scope::Scope;
pub(crate) use scope::is_name;

use ast::Expr;
use check::Checked;
use infer::TypeId;
use alloc::{string::String, vec::Vec};

/// Why an expression does not compile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// The byte offset in the source, or 0 for an error of the whole expression or of a
    /// declaration.
    pub offset: u32,
    /// What is wrong, for a person to read.
    pub message: String,
}

impl Error {
    pub(crate) fn whole(message: impl Into<String>) -> Error {
        Error { offset: 0, message: message.into() }
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {}", self.offset, self.message)
    }
}

impl core::error::Error for Error {}

#[derive(Clone, Debug)]
pub(crate) struct Expression {
    pub(crate) expr: Expr,
    pub(crate) checked: Checked,
}

impl Expression {
    pub(crate) fn ty(&self) -> TypeId {
        self.checked.id(self.expr.root())
    }
}

/// A host function or a define of a template set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Function {
    /// The name, such as `i18n.t`.
    pub(crate) name: String,
    pub(crate) params: Vec<(String, TypeId)>,
    pub(crate) result: TypeId,
    pub(crate) define: bool,
}
