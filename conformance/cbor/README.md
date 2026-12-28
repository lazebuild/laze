# CBOR codec suite

Cases for `spec/cbor.md`. Each file but `schema.json` is

```json
{ "schema": "schema.json", "cases": [ ... ] }
```

`schema`, `imports` and `type` are as in `../json/README.md`, with paths from this directory. A message
is in hex.

| Case | Check |
| --- | --- |
| `{"type", "json", "map", "array"}` | One value as JSON text, in the map form and in the array form. Each that is a string decodes to the value, and the value encodes as each of the three. One that is an object, `{"code", "pointer"}`, is the error of that encoding. JSON is left out for a value that it doesn't hold exactly, the bits of a NaN. |
| `{"type", "arena", "root", "json", "map", "array"}` | as above, where the value is given as the bytes of an arena, because nothing decodes to it |
| `{"type", "cbor", "array"}` | `cbor`, which another encoder may write, decodes to the value that has this array form |
| `{"type", "cbor", "error": {"code", "offset", "pointer"}}` | decoding fails with this error |

A runner also checks, for every case:

- A decoded value is valid.
- The JSON and the map form of a value leave the same arena, byte for byte. The array form can leave the
  parts of a value in another order.
- Decoding from a source that gives one byte at a time leaves the same arena, or fails with the same code
  and offset.
- A failed decode leaves the arena as it was, and a failed encode leaves the output as it was.
- Encoding to a sink gives the same bytes.
- Every proper prefix of `map` and `array` fails with `syntax`, and so does each with a byte `00` after it,
  at the length of the message.

| File | Covers |
| --- | --- |
| `forms.json` | both forms of every kind and `$json` option, the widths of heads, and the values that one form does not hold |
| `decoding.json` | wide heads, indefinite lengths, chunks, floats and integers of other widths, `undefined`, members in any order, and both forms in one message |
| `errors.json` | the code, offset and pointer of each error, and which of two errors comes first |
| the others | the values of the file of the same name in `../json` |

## Oracle

`oracle/cbor.py` is a model of the spec in Python, apart from any runtime. `python3 oracle/suite.py` writes
the cases with it.

## Runner

Rust runs the suite in `crates/laze/tests/cbor_suite.rs`.
