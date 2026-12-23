#!/bin/sh
# Builds the files of a release into target/dist, from the tracked files as they are on disk:
#
#   laze-kit.tar.gz             what a port generates from and tests against
#   laze-<system>-<arch>.tar.gz the laze tool, named by `uname -s` and `uname -m`
#   CLaze.artifactbundle.zip    liblaze.a, as the binary target of the Swift package
#   SHA256SUMS                  the hash of each
#
# The tool and liblaze.a are for this machine. With the argument `all` they are for every target of a
# release, which takes a Mac. `rustup target add` installs each. The Linux tool is static, so it runs
# on any distribution, and Rust's own linker links it.
set -eu
cd "$(dirname "$0")/.."
case ${1-} in
'' | all) ;;
*)
	echo "usage: tools/dist.sh [all]" >&2
	exit 1
	;;
esac
# Each Rust target, with the name of its tool.
tools="aarch64-apple-darwin=Darwin-arm64 x86_64-apple-darwin=Darwin-x86_64
	aarch64-unknown-linux-musl=Linux-aarch64 x86_64-unknown-linux-musl=Linux-x86_64"
# Each Rust target, with its Swift triple.
libs="aarch64-apple-darwin=arm64-apple-macosx x86_64-apple-darwin=x86_64-apple-macosx
	aarch64-apple-ios=arm64-apple-ios aarch64-apple-ios-sim=arm64-apple-ios-simulator
	x86_64-apple-ios=x86_64-apple-ios-simulator
	aarch64-unknown-linux-gnu=aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu=x86_64-unknown-linux-gnu"
if [ -z "${1-}" ]; then
	tools=$(printf '%s\n' $tools | grep "=$(uname -s)-$(uname -m)\$")
	libs=$(printf '%s\n' $libs | grep "^$(rustc -vV | sed -n 's/^host: //p')=")
fi
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
# A zip holds local times.
export TZ=UTC

dist=target/dist
mkdir -p $dist
rm -f $dist/*
# A commit of the tracked files as they are, or nothing if they are those of HEAD.
tree=$(git stash create)
# archive writes the file $1 with the licenses and what the options after it add. git gives every file
# the time of the commit and no owner, so the same sources give the same bytes.
archive() {
	file=$1
	shift
	git archive -o "$dist/$file" "$@" "${tree:-HEAD}" LICENSE LICENSE-THIRD-PARTY $files
}

tools/wasm.sh
# The names of the guest's symbols hold a hash of this directory, since its workspace is not that of
# crates/laze.
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$(pwd -P)=$(printf '\037')-Cstrip=symbols" cargo build --release -p bookstore-rust-guest \
	--manifest-path examples/bookstore/Cargo.toml --target wasm32-wasip1 --target-dir target/bookstore
files="spec conformance examples/bookstore/schema.json examples/bookstore/requests.jsonl"
archive laze-kit.tar.gz --add-file=crates/laze-lib/lib.json --add-file=crates/laze-cli/src/generator.json \
	--add-file=target/wasm/liblaze.wasm --add-file=target/wasm/liblazec.wasm \
	--prefix=examples/bookstore/ --add-file=target/bookstore/wasm32-wasip1/release/bookstore_rust.wasm --prefix=
files=

cargo build --release -p lazebuild-cli $(printf -- '--target %s\n' $tools | sed 's/=.*//') --target-dir target
for t in $tools; do
	archive "laze-${t#*=}.tar.gz" --prefix=bin/ --add-file="target/${t%=*}/release/laze" --prefix=
done

bundle=CLaze.artifactbundle
variants=
set --
for t in $libs; do
	tools/lib.sh "${t%=*}"
	set -- "$@" --prefix="$bundle/${t%=*}/" --add-file="target/lib/${t%=*}/liblaze.a"
	variants="$variants${variants:+,}
        {
          \"path\": \"${t%=*}/liblaze.a\",
          \"supportedTriples\": [\"${t#*=}\"],
          \"staticLibraryMetadata\": { \"headerPaths\": [\"include\"], \"moduleMapPath\": \"include/module.modulemap\" }
        }"
done
archive $bundle.zip "$@" --prefix=$bundle/include/ --add-file=crates/laze-lib/laze.h \
	--add-virtual-file="$bundle/include/module.modulemap:module CLaze {
	header \"laze.h\"
	export *
}
" --add-virtual-file="$bundle/info.json:{
  \"schemaVersion\": \"1.0\",
  \"artifacts\": {
    \"CLaze\": {
      \"version\": \"$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)\",
      \"type\": \"staticLibrary\",
      \"variants\": [$variants
      ]
    }
  }
}
" --prefix=$bundle/

cd $dist
shasum -a 256 *.gz *.zip | tee SHA256SUMS
