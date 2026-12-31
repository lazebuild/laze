# JSON codec suite

Cases for `spec/json.md`. `schema.json`, `link/*.json` and `lexicon/*.json` are schemas. Each other
file is

```json
{ "schema": "schema.json", "cases": [ ... ] }
```

`schema` names a schema document in this directory. `type` in a case names one of its
declarations. A suite whose schema uses other packages gives `imports`. `imports` maps each package
the schema uses, directly or through another package, to its file here. A runner's loader reads that
file:

```json
{
  "schema": "link/library.json",
  "imports": {
    "example:api": "link/api.json",
    "example:base": "link/base.json"
  },
  "cases": [ ... ]
}
```

The input is `input`, JSON text as a string, or `inputHex`, its bytes in hex when they are not
UTF-8.

| Case | Check |
| --- | --- |
| `{"type", "input", "output"}` | decoding `input` as `type`, then encoding the value, gives compact JSON equal to `output` |
| `{"type", "input", "error": {"code", "pointer", "offset"?}}` | decoding fails with this code and RFC 6901 pointer, and at this byte of the input if `offset` is given |
| `{"type", "input", "encodeAs", "output"}` | decoding succeeds, and encoding the value as `encodeAs`, a type of the same layout, gives `output` |
| `{"type", "input", "encodeAs", "error"}` | as above, encoding fails with `error` |

`encodeAs` reaches values no JSON input decodes to, such as `some(none)` or a NaN payload, by
reading one type's value as another. It may name `type` itself, for an encoding error of a value
that decodes.

A value can also be given as bytes: `arena`, a whole arena in hex from byte 0 with its reserved
bytes, and `root`, the offset of its inline part (`encoding.md`).

| Case | Check |
| --- | --- |
| `{"type", "input", "arena", "root", "output"}` | as `{"type", "input", "output"}`, and decoding `input` into a new arena leaves exactly `arena` and returns `root` |
| `{"type", "input", "arenaBefore", "arena", "root", "output"}` | as above, decoding into an arena holding `arenaBefore`, which then encodes as `output` |
| `{"type", "arena", "root", "output" \| "error"}` | the value is valid, and encoding it gives `output` or fails with `error` |
| `{"type", "arena", "root", "invalid": {"code", "off"}}` | validating the value fails with this code at this arena offset (`layout.md` Validation) |

The decoded layout is the one `docs/json-codec.md` (Where bytes go) places: the root first,
aligned, then each string, box payload and closed list or map as it completes. A case with `arena`
and no `input` reaches values with no JSON input at any depth, such as an option chain thousands
deep. Such a chain must encode without exhausting a native stack.

A runner also checks, for every case:

- A decoded value is valid (`encoding.md`).
- A failed decode leaves the arena as it was, and an encode always does.
- A source that gives the input a byte at a time, or in parts of 7 bytes or of 1000, gives the same
  arena bytes, and the same error at the same offset.
- An arena with less room gives the same too, or fails with `too_large`. Its window is smaller, so
  short inputs reach the window's edge there.
- An encode whose sink refuses the first write, or the second, and so on, fails with that refusal.
  What the sink took is the start of the text.
- `output` decodes as `type` and encodes to itself, when there is no `encodeAs`.
- Every proper prefix of an input that is an array, object or string fails to decode, unless the
  case fails with `syntax` or `too_large`, or its input is over 1000 bytes. Each prefix decodes into
  the arena that holds the case's decoded value, whose bytes stay unchanged.

| File | Covers |
| --- | --- |
| `scalars.json` | `bool`, integer and float kinds, `char`, `string`, trusted types, whitespace. A string and a number that lie across the end of a window of 16 KiB. The longest number, and one that is longer. |
| `errors.json` | the byte offset of each code (`docs/json-codec.md` Errors) |
| `containers.json` | lists, records, tuples, maps, options, boxes, sizes. A key and a list longer than a window, and the pointer of an item past it. |
| `variants.json` | variants, enums, results, flags, `untagged`, `tag`. An object whose first member is not its tag, also one longer than a window. |
| `mapping.json` | `entries`, `...`, `base64`, case and dotted JSON names |
| `documents.json` | depth (`layout.md` Validation): for each kind that is a level, and for options, a value 64 levels deep, then one 65 levels deep that fails `depth_limit`, decoded and, in the case after it, as arena bytes at the offset of the region root the decoder's pointer names. Skipped JSON at the limit, and in a tagged variant whose members start past it. |
| `arena.json` | decoded layout, alignment after existing bytes, encoding from bytes |
| `lexicon.json` | the lexicon data model (`lexicon/data.json`): `$bytes`, `$link` and blobs, open unions with an unknown case, unknown fields and values kept in order, each re-encoding byte for byte |
| `pointers.json` | boxes are no level of a value (`depth/schema.json`, a chain of 63 boxes): a value 64 boxes deep decodes, validates and encodes, decoded and as arena bytes |
| `chain.json` | a chain of options, boxes and an untagged variant through every node of its schema (`chain/schema.json`), which is at the bound `spec/json.md` Options gives |
| `links.json` | types of imported schemas (`link/`): lists, options, boxes and maps of them, a tagged and an untagged variant with imported payloads, a chain of links, a link refinement, an imported recursive type, two aliases of one URL, imported primitive kinds, errors inside imported types |

## Runner

Rust runs it in `crates/laze/tests/json_suite.rs`, with `json_alloc.rs` and `link_check.rs` beside it.
