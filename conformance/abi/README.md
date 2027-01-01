# ABI suites

Cases of the call ABI (`spec/abi.md`). Each file's `schema` is the text of the schema document whose
types its cases use.

## values.json

The bytes that a value crosses as (`spec/abi.md` Values). A case names a declared `type` and gives
either `json`, which decodes into an empty arena, or `bytes`, an arena in hex with the value at
`off`. `sent` is the hex of the argument that a sender makes of the value. It is also what an empty
arena holds once a receiver has added the value to it as a result, but for a list, a map or a box,
whose pointer at 8 is not part of the value. A value that is not valid does not cross. Its case has
`error` in place of `sent`, the end of the error's message: `<code> at offset <offset>`.

A case with `received`, the hex of the bytes of a region, is of the other side. A host reads such
bytes as a result of an export, and as an argument of an import. It gets the value whose JSON is
`json`, or fails with `error`.

## signatures.json

The names and core signatures of the members of the interface `interface`, whose module name is
`module`. Each case gives a `member`, its `export` name, its core `params`, its core `result` if it
has one, and whether its result is in `memory`.

## guests.json

A host against small guests. The interface `interface` of the schema is the one that the host takes
from the guest and calls. A case may name another with an `interface` of its own.

A case gives `wasm`, the guest's module in hex, which a host instantiates. `wat` is the text that the
module is compiled from, and `info` is the guest's link info, if it has one. Each entry of `info` is
a `funcInfo`, whose `hash` is the name of the member of `interface` whose func hash it is, or `zero`
for 32 zero bytes. The bytes of the list are those of an argument (`spec/abi.md` Values), and the
module has them as if `wat` had, before its last `)`:

```wat
  (func (export "laze:guest/info#funcs") (result i32) (i32.const 4088))
  (data (i32.const 4088) "<the pair: 4096 and the length, then the bytes>")
```

With `host` true, the host gives an implementation of `interface` for the guest to import, whose
`echo` and `same` return their argument. The host instantiates the guest and takes `interface` from
it. A case with `error` expects that to fail with that message. Otherwise it makes each of `calls`
in order: `member`, with `args`, each a `string` or `{"value": v}`, a value whose JSON is v. It
expects `result`, the JSON of the result, or `error`. An `error` is the message of a `call_failed`,
with the code before it, or the code alone of another error. A guest that breaks the ABI breaks the
instance, so a later call fails too. One that has no room, or that says so, does not, and neither
does one whose import fails, so a later call succeeds.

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

In Rust, `crates/laze/tests/abi_suite.rs` runs `values.json` and `signatures.json`, and the
bookstore host's `examples/bookstore/rust-host/src/tests.rs` runs `guests.json` and `ports.json`.
