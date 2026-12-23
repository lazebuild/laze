module
public import Aeneas
@[expose] public section
open Aeneas Aeneas.Std

/-! The types of the Rust standard library that Aeneas does not have. -/

@[rust_type "core::str::error::Utf8Error"]
def core.str.error.Utf8Error : Type := Unit

@[rust_type "alloc::collections::TryReserveError"]
def alloc.collections.TryReserveError : Type := Unit
