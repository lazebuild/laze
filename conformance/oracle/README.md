# Test corpus

Temporary: the conformance suites (laze issue 0043) replace this file and the tests that read
it.

| file | cases |
| --- | --- |
| `parse.json` | `{"doc" or "doc_hex", "ok", "types"}`: whether a document parses, and a description of each declared type |

A type description has `kind`, `name`, `size`, `align`, and as the kind needs `len`, `elem`,
`fields` (`name`, `offset`, `type`), `cases` (`name`, `type`), `disc_size`, `payload_offset`,
`flags` and `rules`. A named type other than the one described is `{"ref": "name"}`.

## Runner

Rust runs it in `crates/laze/tests/internal/schema_oracle.rs` and `crates/laze/tests/json_corpus.rs`.
