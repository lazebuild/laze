# ABI suites

Cases of the call ABI (`spec/abi.md`). Each file's `schema` is the text of the schema document whose
types its cases use.

## contained.json

Whether a value is contained (`spec/layout.md` Contained values). A case names a declared `type` and
gives either `json`, which decodes into an empty arena, or `bytes`, an arena in hex with the value at
`off`. It validates the value and expects `contained`, or `error`, the validation error as
`<code> at offset <offset>`.

## signatures.json

The names and core signatures of the members of the interface `interface`, whose module name is
`module`. Each case gives a `member`, its `export` name, its core `params`, its core `result` if it
has one, and whether its result is in `memory`.

## guests.json

A host against small guests, each a WAT module. The interface `interface` of the schema is the one
that the host takes from the guest and calls.

A case gives `wat`, and `info`, the guest's link info, if it has one. Each entry of `info` is a
`funcInfo`, whose `hash` is the name of the member of `interface` whose func hash it is, or `zero`
for 32 zero bytes. A host encodes the list as a contained value, and adds to the module, before its
last `)`:

```wat
  (func (export "laze:guest/info#funcs") (result i32) (i32.const 4088))
  (data (i32.const 4088) "<the pair: 4096 and the length, then the bytes>")
```

With `host` true, the host gives an implementation of `interface` for the guest to import. The host
instantiates the guest and takes `interface` from it. A case with `error` expects that to fail with
that message. Otherwise it makes each of `calls` in order: `member`, with `args`, each a `string`,
and expects `result`, the JSON of the result, or `error`, the message of the call's error. A guest
that breaks the ABI breaks the instance, so a later call fails too.

## ports.json

Sinks and sources (`spec/abi.md` Sinks and sources), in the form of `guests.json`. The host code
that a guest imports writes the text of `say` to its sink. An argument is a `string`, or an object
for a sink or a source:

| Argument | Is |
| --- | --- |
| `{"sink": true}` | a sink that takes every write. `false` refuses every write. |
| `{"source": [...]}` | a source that gives each string as a piece, then the end |
| `{"values": true}` | a sink of values that takes each one |

A call may give `written`: for each sink in its arguments, in order, the text it took, or for a
sink of values, the JSON of each value it took.

## Runner

In Rust, `crates/laze/tests/abi_suite.rs` runs `contained.json` and `signatures.json`, and the
bookstore host's `examples/bookstore/rust-host/src/tests.rs` runs `guests.json` and `ports.json`.
