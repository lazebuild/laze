#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^pub const COMPILED_HEADER.*LAZE\\x\([0-9a-f][0-9a-f]\).*/\1/p' crates/laze/src/linked.rs)
byte=$(printf '\\%03o' "0x$version")
for f in $(git ls-files '*.laze'); do
	printf "$byte" | dd of="$f" bs=1 seek=4 conv=notrunc 2>/dev/null
done
state() {
	{ git status --porcelain; git diff --binary; } | cksum
}
for run in 1 2 3 4; do
	before=$(state)
	LAZE_UPDATE=1 cargo test --workspace --no-fail-fast -q >/dev/null 2>&1 || :
	if [ "$(state)" = "$before" ]; then
		cargo test --workspace --no-fail-fast -q
		RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps -q
		RUSTDOCFLAGS='-D warnings' cargo doc -p lazebuild --no-deps --features guest -q
		exec cargo test --manifest-path examples/bookstore/Cargo.toml -p bookstore-rust-host -q
	fi
done
echo "tools/update.sh: the files still change after 4 runs" >&2
exit 1
