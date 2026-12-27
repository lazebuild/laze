use alloc::alloc::Global;
use alloc::vec::Vec;
use core::alloc::{AllocError, Allocator};

/// The allocator that an arena or a loaded program takes its memory from. It lives as long as the
/// program, such as one in a `static`.
///
/// [`Arena::new_in`](crate::view::Arena::new_in) and the other functions that end in `_in` take a
/// heap. Without `_in`, they use [`GLOBAL`]. An arena calls its heap only to grow. An operation
/// with a work arena takes any other memory that it needs from the heap of that arena.
///
/// If a heap refuses, the operation fails. Only `clone` aborts instead, as it does for a `Vec`.
///
/// The compilers of the feature `compile` always use [`GLOBAL`], and so does `wasm::guest`.
pub type Heap = &'static (dyn Allocator + Sync);

/// The heap of the program's `#[global_allocator]`.
pub const GLOBAL: Heap = &Global;

/// An empty list with room for `n` items.
pub(crate) fn list<T>(n: usize, heap: Heap) -> Result<Vec<T, Heap>, AllocError> {
    let mut items = Vec::new_in(heap);
    items.try_reserve_exact(n).map_err(|_| AllocError)?;
    Ok(items)
}

/// A list of the items of `each`.
pub(crate) fn collect<T>(each: impl ExactSizeIterator<Item = T>, heap: Heap) -> Result<Vec<T, Heap>, AllocError> {
    let mut items = list(each.len(), heap)?;
    items.extend(each);
    Ok(items)
}

/// Adds the items of `each` to `items`.
#[cfg(feature = "runtime")]
pub(crate) fn extend<T>(items: &mut Vec<T, Heap>, each: impl IntoIterator<IntoIter: ExactSizeIterator<Item = T>>) -> Result<(), AllocError> {
    let each = each.into_iter();
    items.try_reserve(each.len()).map_err(|_| AllocError)?;
    items.extend(each);
    Ok(())
}
