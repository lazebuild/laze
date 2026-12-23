//! The wasm guest: `liblaze.wasm` exports the world `runtime` of `laze:lib`, and `liblazec.wasm`,
//! with the feature `compiler`, the world `compiler` (`spec/abi.md` liblaze).

#[cfg(feature = "compiler")]
export_compiler!(crate::Lib);
#[cfg(not(feature = "compiler"))]
export_runtime!(crate::Lib);
