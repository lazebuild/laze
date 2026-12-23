// The views `laze gen` generates (bookstore.rs), at the root of the crate, as the world's macro
// `export_guest!` needs them.

#![no_std]

mod bookstore;
pub use bookstore::*;
