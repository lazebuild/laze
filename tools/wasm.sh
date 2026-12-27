#!/bin/sh
# Builds liblaze.wasm, the world runtime of laze:lib, and liblazec.wasm, the world compiler. The
# linker pads every address to 5 bytes unless told to compress them. Only the cdylib is built,
# since link time optimization keeps more of the code when an rlib is built with it.
set -eu
cd "$(dirname "$0")/.."
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$(pwd -P)=$(printf '\037')-Clink-arg=--compress-relocations"
mkdir -p target/wasm
sizes=""
for f in liblaze.wasm liblazec.wasm; do
	features=""
	[ "$f" = liblazec.wasm ] && features="--features compiler"
	# shellcheck disable=SC2086
	cargo rustc --crate-type cdylib --profile wasm --target wasm32-unknown-unknown --target-dir "target/$f" -p laze-lib $features
	cp "target/$f/wasm32-unknown-unknown/wasm/laze_lib.wasm" "target/wasm/$f"
	size=$(wc -c <"target/wasm/$f" | tr -d ' ')
	gz=$(gzip -9c "target/wasm/$f" | wc -c | tr -d ' ')
	was=$(sed -n "s/.*\"$f\": *\([0-9]*\).*/\1/p" size.json)
	echo "$f: $size bytes ($gz gzip -9), was ${was:-none}"
	sizes="$sizes${sizes:+, }\"$f\": $size"
done
printf '{%s}\n' "$sizes" >size.json
