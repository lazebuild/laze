#!/bin/sh
# Runs the spec on the conformance suites, and compares it with Rust on 200,000 values.
set -eu
cd "$(dirname "$0")"
mkdir -p ../../target/spec
cargo run --release -q --manifest-path ../../crates/laze/Cargo.toml --example spec_values -- ../../target/spec "${1:-200000}"
lake build -q
.lake/build/bin/suite ../.. ../../target/spec
