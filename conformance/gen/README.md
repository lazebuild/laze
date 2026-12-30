# Inputs of generated code

The inputs that each port's generator templates are tested with. Every port generates code from
them, builds it, and runs it.

| Path | Holds |
| --- | --- |
| `basecase/schema.json` | a schema whose types have docs, with `profile_store.json`, the layout of its `profileStore` |
| `extra.json` | shapes that `conformance/values` lacks, and names that could clash: with a keyword, a runtime method, or another field's read or write (`docs/api.md` One naming rule for fields) |
| `linked/` | `api.json`, `library.json` and `cycle.json`, which import it, and `branch.json`, which imports both. They hold imported lists of fixed length, as fields and in a func |
| `set/` | template sets and the code generated for them (its own `README.md`) |

## Runner

In Rust, `crates/laze-cli/tests/generate.rs` and `crates/laze-cli/tests/rust.rs` generate code from these inputs, and the tests of `crates/laze-gencheck` build and run it.
