//! Checks of a value against the rules of its type (`spec/rules.md`).
//!
//! [`Rules`] loads the rules of a type once. [`Rules::check`] then validates a value and reports
//! each rule that it breaks as a [`Violation`].

pub use crate::machine::check::{CheckError, Rules, Violation};
