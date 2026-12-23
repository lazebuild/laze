# bookstore

This example is [AEP-131](https://aep.dev/131/) Get, served by a wasm guest in Rust behind a Rust
host. laze-go's `examples/bookstore` runs the same requests with a Go guest and a Go host. The host
reads requests as JSON, decodes each to a laze value, checks its rules, calls each guest over the
call ABI ([`spec/abi.md`](../../spec/abi.md)), and writes each result as JSON.

| path | |
| --- | --- |
| `schema.json` | the types, with `getBookResult`, `result<book, error>`, the interfaces `bookstore`, which the guest exports, and `shelf`, which the host gives it, and the world `guest` |
| `gen/rust/src/bookstore.rs` | `laze gen`'s views, which embed `bookstore.laze`: the `Bookstore` and `Shelf` traits, their clients, and the macro `export_guest!`, which writes the guest's exports and imports over `laze::wasm::guest` |
| `rust-host/src/wasmhost.rs` | the host's side of the ABI on wasmtime: it serves the guest's imports and the fds of its sinks and sources, checks its link info, and calls its exports through an `Implementation` |
| `rust-guest`, `rust-host` | user code |

It builds against `crates/laze` of this repository.

```sh
laze gen -t ../../crates/laze/templates/rust -o gen/rust/src schema.json

cargo build -p bookstore-rust-guest --target wasm32-wasip1 --release
cp target/wasm32-wasip1/release/bookstore_rust.wasm .

cargo run -p bookstore-rust-host -- bookstore_rust.wasm < requests.jsonl
cargo test -p bookstore-rust-host # conformance/abi/guests.json, and the guest, which it builds
```

The host prints this. A request that breaks a rule, or whose check passes a limit, gets one line,
with the rule's message or the limit and where it stopped. Every other request gets a line for each
guest:

```text
{"path": "publishers/lazebuild/books/good-omens"} -> bookstore_rust.wasm: {"ok":{"path":"publishers/lazebuild/books/good-omens","isbn":["978-0060853983"],"price":1099,"published":true,"edition":1,"author":[{"givenName":"Terry","familyName":"Pratchett"},{"givenName":"Neil","familyName":"Gaiman"}]}}
{"path": "publishers/lazebuild/books/missing"} -> bookstore_rust.wasm: {"error":{"code":"notFound","message":"publishers/lazebuild/books/missing not found"}}
{"path": "publishers/restricted/books/secret"} -> bookstore_rust.wasm: {"error":{"code":"permissionDenied","message":"no access to publishers/restricted/books/secret"}}
{"path": "shelves/1"} -> path must be publishers/{publisher_id}/books/{book_id}
```

The guest wasm is 181 KB, 31 KB of it the name section.
