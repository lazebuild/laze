//! Typed values in an arena, read and written in place.
//!
//! An [`Arena`] holds values in the Canonical ABI layout, with pointers as offsets from its start.
//! [`Arena::get`] returns a read view of a value, and [`Arena::at`] a write view. Reads are
//! bounds-checked, so bad bytes can cause a panic but never a read outside the arena. Call
//! [`validate`] once on bytes that come from elsewhere.
//!
//! To write a value, first allocate, then set fields to what you allocated:
//!
//! 1. [`Arena::alloc`] allocates a value, [`Arena::alloc_str`] a string, and [`Arena::alloc_list`]
//!    and [`Arena::alloc_slice`] a list. A [`Builder`] makes a list whose length is not known yet,
//!    and a [`MapBuilder`] makes a map. Each returns a handle: a [`Ref`], [`StrRef`], [`ListRef`] or
//!    [`MapRef`]. An allocation fails if the arena has no room.
//! 2. A setter points a field at a handle. It never fails.
//!
//! For a type that is known only at run time, [`Arena::alloc_value`] and a [`Writer`] do the same.
//!
//! ```
//! use laze::view::{Arena, List, Str};
//!
//! let mut a = Arena::new();
//! let tags = a.alloc::<List<Str>>()?;
//! let mut b = a.build::<Str>();
//! for tag in ["fiction", "classic"] {
//!     let s = b.arena().alloc_str(tag)?;
//!     b.push()?.set(s);
//! }
//! let list = b.finish()?;
//! a.at(tags).set(list);
//! let names: Vec<&str> = a.get(tags).iter().map(|s| s.as_str()).collect();
//! assert_eq!(names, ["fiction", "classic"]);
//! # Ok::<(), laze::view::Error>(())
//! ```
//!
//! # Generated code
//!
//! `laze gen -t templates/rust` writes these for a schema:
//!
//! - For each record, tuple, variant, result or flags type, a read view `T<'a>` that implements
//!   [`Elem`] and [`Typed`], a write view `TMut<'a>`, and the [`Family`] that links them.
//! - For each enum, a Rust enum that implements [`Scalar`] and [`Typed`], written through a
//!   [`Slot`].
//! - For any other type, the generic views of this module.
//!
//! The macros [`view_struct!`](crate::view_struct) and [`view_enum!`](crate::view_enum) define all
//! but the accessors, which are plain methods. The `Debug` of a view shows the value with the names
//! in its schema, as [`Type::debug`](crate::Type::debug) does.

mod arena;
mod debug;
mod generated;
mod key;
mod part;
mod read;
mod valid;
mod walk;
mod write;

pub use arena::*;
pub use key::*;
pub use part::*;
pub use read::*;
pub use valid::*;
pub use write::*;
pub(crate) use walk::*;

/// The Canonical ABI's limit on a list or string's byte length.
pub const MAX_BYTES: u64 = (1 << 28) - 1;

/// How many levels a value may nest (`spec/layout.md` Validation).
pub const MAX_DEPTH: u32 = 64;
