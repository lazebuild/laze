# Interfaces suite

Cases for `spec/interface.md` and the func hashes of `spec/layout.md`. Each file is
`{"cases": [...]}`.

| File | Case | Check |
| --- | --- | --- |
| `hashes.json` | `{"name", "schema", "imports"?, "hashes"}` | the root resolves, with `imports` as `conformance/resolve` gives them, and `hashes` is the hex of the func hash of each member of each of its interfaces, by `interface.member` |
| `bind.json` | `{"name", "imports", "given", "bound"}` | instantiate finds, for each import, the index in its implementation's interface of each member it uses, in order |
| `bind.json` | `{"name", "imports", "given", "error": {"code", "package", "interface", "member"?}}` | instantiate fails with this code, naming this interface and member |

`bind.json` also has `schemas`, documents without imports. An import is `{"schema", "interface",
"members"}`, the index of a document in `schemas`, an interface it declares, and the names of the
members the unit uses. A given implementation is `{"schema", "interface", "height"?}`, of height 0
if it has none.

`hashes.json` covers a param in place, by an alias, by a refinement and from an import, each shape
of a func and a value, `string` against the trusted types, and a record param renamed, documented
and with a rule (the same hash) or with a new field (another). `bind.json` covers a later version
of the line, two imports, each code, and heights 15 and 16.

## Runner

Rust runs it in `crates/laze/tests/interface_suite.rs`. `laze::link::bind` runs `bind.json`, except
the height of 16, which only `laze::templates::Instance::new` refuses.
