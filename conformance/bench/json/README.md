# JSON and CBOR codec benchmarks

Inputs for the benchmarks of `spec/json.md` and `spec/cbor.md`, run by each library. `workloads.json` lists them in report
order:

| Field | Meaning |
| --- | --- |
| `name` | row label |
| `schema` | schema document, relative to this directory |
| `type` | declaration in `schema` |
| `input` | file holding one JSON text of `type` |
| `decodeOnly` | `true`: no encode row, because the encoding equals another workload's |
| `values` | instead of `schema`, `type` and `input`: a file of many values |

A `values` file is `{"schemas": [doc, ...], "values": [{"schema", "type", "input"}, ...]}`:
schema documents as strings, and per value the index of its schema, a declaration and its JSON
text.

Every input decodes. Inputs other than `wide-shuffled.json` and the meta-schema are compact and
canonical, so encoding the decoded value gives the input back.

## Measure

One op is one pass over a workload's values. A library with a CBOR codec encodes each decoded value in
the map form and in the array form, and measures both beside the JSON. Per workload and codec, after a
warm-up:

| Column | Value |
| --- | --- |
| bytes | input bytes per op |
| decode ns/op, MB/s, allocs/op | decode each value with one decoder into one arena, cleared between values |
| from a source ns/op | the same decode, where the codec reads a source |
| encode ns/op, MB/s, allocs/op | encode each decoded value with one encoder into one output buffer, cleared between values |

The decoder, encoder, arena and output buffer are reused across ops, so allocs/op counts what the
codec allocates after the warm-up. MB/s is bytes / ns × 1000 for both directions.

| File | Bytes | Content |
| --- | ---: | --- |
| `schema.json` | | `small`, `smalls`, `strs`, `f64s`, `s64s`, `wide` (40 fields) |
| `small.json` | 57 | one `small` |
| `wide.json`, `wide-shuffled.json` | 773 | one `wide`, members in order and shuffled |
| `smalls.json` | 605337 | 10k `small` |
| `strs.json` | 295559 | 10k strings of 1 to 8 words, with escapes and non-ASCII |
| `f64s.json` | 184829 | 10k `f64` over the exponent range |
| `s64s.json` | 112919 | 10k `s64` over the magnitude range |
| `values.json` | 153787 | 1495 values over 32 schemas of mixed kinds |
| `../../../spec/schema.json` | | the meta-schema as `schema.json#schema` |
