# Values suite

Cases for validating and copying values (`spec/layout.md` Validation and Canonical bytes).

`schemas.json` is `{"schemas": [...]}`. Each schema is a document as JSON text that imports
nothing. The documents cover records, variants, enums, flags of each width, maps of each key kind,
recursive types, and names in several scripts.

`cases.json` is `{"cases": [...]}`. In each case, `schema` is the index of a schema in
`schemas.json`, and `type` names one of its declarations. `arena` is a whole arena in hex from byte
0, with its reserved bytes, and `root` is the offset of the value's inline part.

| Case | Check |
| --- | --- |
| `{"schema", "type", "arena", "root", "copy": {"arenaBefore", "arena", "root"}}` | the value is valid, and copying it into an arena holding `arenaBefore` leaves exactly `copy.arena`, with the copy's inline part at `copy.root` |
| `{"schema", "type", "arena", "root", "invalid": {"code", "off"}}` | validating the value fails with this code at this arena offset |

Some cases have more than one fault each, such as a list header whose length is too large and whose
pointer is also misaligned and past the arena. Each fails with the first fault in the order
Validation gives.

The last cases nest to level 64 and past it, through each part that can hold the first value too
deep: a list's element, a map's value, a box's target and a payload, an option's included. In
`nested`, each box is in a record inside another, so its target is two levels down.

## Runner

Rust runs it in `crates/laze/tests/values_suite.rs`, with the generated views of `crates/laze-gencheck/tests/corpus.rs`.
