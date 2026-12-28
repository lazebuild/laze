# Contributing

This repository holds the specification of Laze, the conformance suites that every port passes, and the
implementation in Rust.

| Path | Contents |
| --- | --- |
| `spec/` | The specification. |
| `conformance/` | The test suites, in JSON, for a port in any language. |
| `crates/` | The Rust crates, listed below. |
| `examples/` | `hello`, the program of the README, `pages`, a template set, and `bookstore`, a Wasm guest behind a host. |
| `docs/` | The architecture and its decisions (`architecture.md`), guides to encoding values, to the JSON and CBOR codecs and to writing a port (`encoding.md`, `json-codec.md`, `cbor-codec.md`, `ports.md`), the public API of each language (`api.md`), and measurements (`benchmarks.md`). |
| `tools/` | Build and update scripts. |
| `verify/` | The proofs in Lean that `validate`, the readers of a value and generated Rust follow the layout specification (`verify/README.md`). |
| `testdata/` | Rust test data: generated views to match, and layouts from the Canonical ABI. |

## Crates

On crates.io `laze` is another project, so the crate `laze` is published as the package `lazebuild`,
and `laze-cli` as `lazebuild-cli`. In Rust code their names are `laze` and `laze_cli`.

| Crate | Contents |
| --- | --- |
| `laze` | The library. `templates/rust` is the template set that generates Rust for any package, a template set's package included: views, interface code, and a guest's exports and imports. |
| `laze-cli` | The `laze` tool (`crates/laze-cli/README.md`). `laze gen` runs a generator once for each package of a build. A generator is a template set over the package `laze:generator` (`src/generator.json`). `laze check` type-checks a set without an input. `laze compile` compiles a set to the `.laze` file an application loads. |
| `laze-lib` | The interfaces of `laze:lib` (`lib.json`), run in the core: building schemas, compiling template sets, running generators, validating and checking values, and the JSON and CBOR codecs. `liblaze.wasm` exports the world `runtime`, and `liblazec.wasm` exports the world `compiler`. `liblaze.a` has the same funcs in C, and renders template sets too (`laze.h`). |
| `laze-gencheck` | Tests only. The crate compiles the code that `templates/rust` generates and checks it against `laze::schemas`: the views, with walkers, of `testdata/basecase`, `conformance/gen/extra.json` and `conformance/gen/linked`, the interface code of `conformance/gen/catalog.json` and `conformance/gen/trusted.json`, and the views of the package of the template set `conformance/gen/set/pages`, linked to host code and to another set. |

## Test

```sh
cargo test --workspace
```

## Build the libraries

`tools/wasm.sh` builds `liblaze.wasm` and `liblazec.wasm` for `wasm32-unknown-unknown` with the
profile `wasm`, into `target/wasm`. It records their sizes in `size.json`, so a change in a size
shows in the diff. The same sources and Rust release give the same bytes in any checkout. Each module
imports `fd_read` and `fd_write` of `wasi_snapshot_preview1`, and has no std.

`tools/lib.sh` builds `liblaze.a`, the core with the C ABI of `crates/laze-lib/laze.h`, into
`target/lib/<target>` with `laze.h` beside it. The target is this machine, or the Rust target you
give. A host links the library with `-llaze`.

## Build a release

`tools/dist.sh` writes the files of a release to `target/dist`. The ports generate their code and run
their tests with these files.

| File | Contents |
| --- | --- |
| `laze-kit.tar.gz` | `spec/`, `conformance/`, the schema, requests and Rust guest of `examples/bookstore/`, `lib.json`, `generator.json`, `liblaze.wasm` and `liblazec.wasm` |
| `laze-<system>-<arch>.tar.gz` | The tool, as `bin/laze`. The name is what `uname -s` and `uname -m` print, such as `laze-Linux-x86_64.tar.gz`. |
| `CLaze.artifactbundle.zip` | `liblaze.a` and `laze.h`, as the binary target of the Swift package |
| `SHA256SUMS` | The SHA-256 of each file above |

The tool and `liblaze.a` are for this machine. `tools/dist.sh all`, on a Mac, builds them for every
target of a release. The same commit and Rust release give the same bytes.

Each port names the release it uses in its `laze.version`: the tag, and the SHA-256 of `SHA256SUMS`. To
test a port against a change here, run `tools/laze.sh ../laze/target/dist` in it.

## Change a built-in schema

The library and the tool read their own schemas through checked-in views: `meta.rs`, `layout.rs`,
`program.rs` and `bundle.rs` in `crates/laze/src/formats`, `info.rs` in `crates/laze/src/wasm`,
and `generator.rs` in `crates/laze-cli/src`. Each view has its `.laze` file beside it, named after
its package (`schema.laze` for `meta.rs`).

1. Change the schema where it lives, so that each crate holds its own copy:
   - `info.json`: change it in `spec/` and copy it to `crates/laze/src/wasm`.
   - `generator.json`: change it in `crates/laze-cli/src`.
   - Any other built-in schema: change it in `spec/` and copy it to `crates/laze/src/schemas`.
2. Run `tools/update.sh`. The script writes the views, the golden files, the conformance files
   and the bookstore's Rust views until no file changes, then runs the tests.

A field may move, and an option may be added or removed. A field that is not an option has no
value in the files written before the change. Add the field as an option, and make it required
once `tools/update.sh` has written it everywhere.

### Change the format of the `.laze` file

After a field of `layout.json`, `program.json` or `bundle.json` moves, the build from before the
change writes `.laze` files that the new build can't read. The test `views_are_current` compiles the
built-in schemas from their documents, and writes their new hashes in the views that use them. It
writes each `.laze` file in the new format through its JSON, with each layout `expr` moved as the
document moves.
`tools/update.sh` then runs the new build until no file changes.

When the hash of one of the three schemas changes, raise the version before you run
`tools/update.sh`. The version is in `COMPILED_HEADER` and `PROGRAM_HEADER`, in `spec/bundle.md`
and in `conformance/program/file.json`. `tools/update.sh` first sets the version in every `.laze`
file. The test `version_names_its_schemas` pins the version with the three hashes, and fails with
the new ones. Write them in the test and in `spec/bundle.md`.

### Changes that need a bootstrap

The build that writes the files reads them too, so `tools/update.sh` can't make these changes
alone:

- **`generator.json` renames what `templates/rust` reads.** Generate the new `generator.rs` and
  `generator.laze` with the `laze` of the commit before, from a worktree of that commit, run with
  that commit's `templates/rust`. Then change `templates/rust` and run `tools/update.sh`.
- **`layout.json` renames what `templates/rust` reads.** `views_are_current` converts a file through
  its JSON, which has the old name. Rename the key in that JSON for one run of
  `LAZE_UPDATE=1 cargo test -p lazebuild-cli --test rust views_are_current`. Then use the new name in the
  Rust code and in `templates/rust`, and run `tools/update.sh`.
- **A part of a node moves in `layout.json`.** The compiler reads the size, alignment and shape of a
  node at the offsets in `crates/laze/src/node.rs`, before it has the views of the layout. Run
  `LAZE_UPDATE=1 cargo test -p lazebuild-cli --test rust views_are_current`. Set the offsets, and the
  field numbers in the checks at the end of that file, to the new ones. Then run `tools/update.sh`.
- **`schema.json` changes.** The hashes of the built-in packages that use `schema.json` change,
  and with them the `SCHEMA_HASH` asserts of the views. Turn off the check that a package's
  `$schema` is the built-in `meta` package (`meta_package`). Set each assert to the hash the
  error gives. Run `LAZE_UPDATE=1 cargo test -p lazebuild --lib fixed_points` until no file changes.
  Then turn the check on and run `tools/update.sh`.
- **The program version changes** (`VERSION`, `spec/program.md`). The built-in `.laze` files hold
  programs of the old version, which the new build refuses to load. Let `Bundles` accept the old
  version too. Run `LAZE_UPDATE=1 cargo test -p lazebuild --lib fixed_points` until no file changes.
  Take the change to `Bundles` back, and run `tools/update.sh`. A set compiled before the change
  is refused and must be compiled again.

## Test data

`testdata/basecase` holds `basecase.rs` and `basecase.laze`, the views and the file that
`laze gen` must write for the schema `conformance/gen/basecase/schema.json`. `testdata/golden/layout_golden.json` holds layouts
computed by the Canonical ABI's `definitions.py`.
