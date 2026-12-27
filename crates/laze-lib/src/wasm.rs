//! The wasm guest: `liblaze.wasm` exports the world `runtime` of `laze:lib`, and `liblazec.wasm`,
//! with the feature `compiler`, the world `compiler` (`spec/abi.md` liblaze).

use core::fmt::Write;
use core::panic::PanicInfo;

use dlmalloc::GlobalDlmalloc;
use laze::wasm::guest::Stderr;

#[global_allocator]
static HEAP: GlobalDlmalloc = GlobalDlmalloc;

/// Writes the message to stderr, for the host to report, and traps.
#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    let _ = writeln!(Stderr, "{info}");
    core::arch::wasm32::unreachable()
}

#[cfg(feature = "compiler")]
export_compiler!(crate::Lib);
#[cfg(not(feature = "compiler"))]
export_runtime!(crate::Lib);
