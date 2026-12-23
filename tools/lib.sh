#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
target=${1:-$(rustc -vV | sed -n 's/^host: //p')}
# A static library alone, because the crate's cdylib would need the target's linker.
cargo rustc --profile lib -p laze-lib --lib --crate-type staticlib --target "$target" --target-dir target
mkdir -p "target/lib/$target"
cp "target/$target/lib/liblaze_lib.a" "target/lib/$target/liblaze.a"
cp crates/laze-lib/laze.h "target/lib/$target/laze.h"
