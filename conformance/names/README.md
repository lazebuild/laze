# Names suite

Cases for what a layout holds of a schema's names. They cover two sections of `spec/layout.md`:
JSON, with the hash and each node's `json`, and Layout hash. Each file is `{"cases": [...]}`.

| File | Case | Check |
| --- | --- | --- |
| `hash.json` | `{"key", "seed", "hash"}` | `hash(key, seed)` is `hash`, a `u32` |
| `layouts.json` | `{"name", "schema", "json"}` | `schema`, JSON text with no imports, resolves. `json[i]` is node `i`'s `json`: `null` for none, or the JSON of its `layout.json#nodeJson` value (`spec/json.md`). |
| `layout-hash.json` | `{"name", "schema", "imports"?, "hashes"}` | `schema`, JSON text, resolves with `imports`, which maps the name of each package it uses to its document. `hashes` maps each declaration, in `declarations` order, to the hex of its layout hash, and a rule to zeros. A runtime gives the same hash for each type, and none for a rule. |

`layout-hash.json` covers:

- each kind
- what the hash leaves out, as declarations with one hash
- what the hash covers, as declarations that all differ
- types that reach themselves and each other, a cycle that reaches another, and how a cycle is
  numbered
- imported types, beside the same types declared locally
- a rule

## Oracle

`oracle/layout_hash.py` computes layout hashes from the text of `spec/layout.md` alone and not from
any runtime. To change `layout-hash.json`, change a case's `name`, `schema` or `imports`. Then run
the oracle:

```sh
python3 -B conformance/names/oracle/layout_hash.py
```

The oracle writes every case's `hashes` and leaves the rest of the file as it is. It needs Python
3.10 or later and only the standard library.

## Runner

Rust runs it in `crates/laze/tests/names_suite.rs`.
