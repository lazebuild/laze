# Call ABI

A host and a wasm module call the members of interfaces (`interface.md`) across the module's linear
memory. A module is a unit that implements a world (`schema.md` Interfaces), also called a guest.
The guest runtime for Rust is `laze::wasm::guest`, and `templates/rust` generates a world's exports
and imports on top of it. `examples/bookstore` runs a Rust guest in a Rust host on wasmtime.
`conformance/abi` has the suites.

A scalar crosses as one core value. Text and bytes cross as a pointer and a length. Any other value
crosses as a pointer and a length over a contained value (`layout.md` Contained values), which is
the whole arena that holds it. Every pointer inside the value is an offset from byte 0 of that
arena. So one `memcpy` copies the value into the other side's memory, and no pointer changes. A sink
or a source crosses as an fd, which the guest writes or reads with WASI.

## Signature

| Param type | Core params |
| --- | --- |
| `bool`, `char`, an enum, a flags type, an integer of at most 32 bits | `i32` |
| `s64`, `u64` | `i64` |
| `f32`, `f64` | `f32`, `f64` |
| `string`, a trusted type | `i32` pointer, `i32` length: UTF-8 |
| a `list` of `u8` without `len` | `i32` pointer, `i32` length: the bytes |
| a sink, a source | `i32`, an fd (Sinks and sources) |
| any other type | `i32` pointer, `i32` length: a contained value |

| Result type | Core result |
| --- | --- |
| none | none |
| a scalar | that value |
| any other | `i32`, the address of a pair in memory: an `i32` pointer and an `i32` length, as a param of the type |

- An alias or a refinement passes as the type that it names.
- A func has at most 16 core params. The compiler rejects the declaration of a func with more, with
  `too_many_params` (`schema.md` Errors).
- An import whose result is in memory has no core result. It takes the address of the pair as an
  extra last param, and the callee writes the pair there. The extra param does not count towards the
  16.
- A value member is a func without params.
- A scalar passes as in the Canonical ABI. An integer narrower than 32 bits is in the low bits of
  its `i32`, sign-extended if its type is signed and zero-extended if not. A callee checks the range
  of a `bool`, a `char` and an enum on arrival.

```json
"greet": {
	"$type": "func",
	"params": { "name": "string", "who": "customer", "times": "u32" },
	"result": "string"
}
```

```wat
(func (export "example:shop/greeter#greet")
	(param $name_ptr i32) (param $name_len i32)
	(param $who_ptr i32) (param $who_len i32)
	(param $times i32)
	(result i32))
```

In terms of the Canonical ABI, each laze func takes and returns only scalars, `string` and
`list<u8>`. So a guest can implement an interface with the code of a standard bindings generator,
and its language needs no component support.

## Contained value

The bytes of a value in memory are a whole arena that holds one value.

| Bytes | Hold |
| --- | --- |
| 0 to 7 | reserved, 0 |
| 8 on | the inline part, then every region that it reaches, in any order |
| gaps | 0 |

The bytes need no alignment, and their length bounds every read. `customer` is
`{ id: u32, name: string }`, and `{ 7, "Ada" }` is 23 bytes:

```
 0  00 00 00 00 00 00 00 00   reserved
 8  07 00 00 00               id
12  14 00 00 00               name: pointer, 20
16  03 00 00 00               name: length, 3
20  41 64 61                  "Ada"
```

A sender finds whether a value is contained in the same pass that validates it. It sends the arena
of a contained value as it is. It makes a typed copy of any other value in an empty arena, and that
copy is contained. A value that shares a region (`layout.md` Writing) fails validation with
`overlap`. The sender copies it too, and the copy shares nothing. So a receiver never gets bytes
that the sender replaced, or another value of the sender's arena.

## Module

A guest is a core module with 32-bit pointers, such as one for `wasm32-wasip1`. It is a reactor. It
may import `wasi_snapshot_preview1`, which the host provides.

| Export | Name | Type |
| --- | --- | --- |
| memory | `memory` | |
| start | `_initialize` | `()`. If it is present, the host calls it once, before any other export. |
| allocator | `cabi_realloc` | `(old, old_size, align, new_size: i32) -> i32` |
| a func | its export name, such as `example:shop/catalog@1.4.0#get-order` | its signature |
| link info | `laze:guest/info#funcs` | `() -> i32`, the address of the pair of a `list<funcInfo>` |

- The module name of an interface is its package name, `/` and its name, then `@` and the version if
  the package has one: `example:shop/catalog@1.4.0`. The field name of a member is its name.
- These names are in kebab-case: `-` before each uppercase letter, which becomes lowercase.
  `getOrder` is `get-order`.
- A func's export name is its module name, `#` and its field name. An import has the module name as
  its module and the field name as its field.
- `cabi_realloc(0, 0, 1, n)` returns a buffer of `n` bytes. `cabi_realloc(ptr, len, 1, 0)` frees the
  region of `len` bytes at `ptr`, a buffer or a result that the guest holds for the host (Call). A
  Rust guest traps on any other arguments, on a region that it does not hold, and on a request for a
  buffer when it already holds 64 buffers and results.

### Link check

The link info is the value member `funcs` of the interface `info` of the package `laze:guest`
([`info.json`](info.json)). It lists every member of each interface of the guest's world, except
`funcs` itself. Each `funcInfo` is `{ name: string, import: bool, hash: list<u8, 32> }`. The `name`
is the export name of a func that the guest exports. For a func that it imports, `name` is the
module name, `#` and the field name. The `hash` is the func hash (`layout.md` Func hash).

The host reads the list once, after `_initialize`, and validates it. Then it compares the hash of
each func that it calls, and of each import that it implements, with the hash in its own interface.
So the host needs no compiler and does not need to know the versions of the guest's packages.

| Result | Error |
| --- | --- |
| the guest has no link info | `missing_info` |
| an import of the guest that no implementation serves | `missing_interface`, or `missing_func` for a member that the interface lacks |
| the guest does not export a member of an interface that the host calls | `missing_func` |
| the hashes differ, or the export does not have the member's core signature | `incompatible_func` |

An error names the func: `missing_func: example:shop/catalog@1.4.0#get-order`.

## Call

A call borrows its arguments. A result belongs to the caller until the caller frees it. So a host
may copy a value into the guest's memory once, such as a list of schemas, and pass it to many calls.
It may also pass a result to a later call without a copy.

| | Who | Does |
| --- | --- | --- |
| 1 | host | Validates each argument in memory, and finds whether it is contained. |
| 2 | host | For each that the guest does not hold already, calls `cabi_realloc(0, 0, 1, length)` and copies the bytes there. |
| 3 | host | Calls the export, with the pointer and length of each region. |
| 4 | guest | Reads each argument where it is: text, bytes, or a value at byte 8. Runs the func, which writes a result in memory at byte 8 of a new arena. |
| 5 | guest | Holds the result's bytes, writes the pair, and returns its address. |
| 6 | host | Reads the pair, and validates the bytes where they are: a value, or UTF-8 text. A scalar result is checked by its receiver. |
| 7 | host | Adds the result to `out` (`interface.md` Calling a member). It copies the bytes of a value whole, and adds the distance they moved to each pointer. It adds text or bytes as a value. Or it keeps the region where it is, to pass to a later call. |
| 8 | host | Frees each region it is done with: `cabi_realloc(ptr, len, 1, 0)`, with the pointer and length of an argument, or those of the result's pair. |

- Steps 6 and 7 are only for a result in memory.
- An argument in memory is a whole region that the guest holds, a buffer or a result, with the
  pointer and length of that region. The guest traps on any other pointer or length.
- A func has at most 8 arguments in memory.
- The guest does not move or reuse a region that it holds until the host frees it. The pair is
  valid until then too.
- Any call into the guest can grow its memory. The host gets the memory again after each call.
- A call of an import is the same with the sides exchanged. The guest sends a contained value from
  its own memory, and a typed copy of any other value. The host reads each argument in the guest's
  memory and runs the implementation, which validates what it reads. Then the host copies a result
  in memory into a buffer from the guest's `cabi_realloc`, and writes the pair at the address that
  the guest passed.
- Two guests never share memory. The host copies between them.
- Calls on one instance run one at a time. Instances form an acyclic graph (`interface.md` Data
  model), so only host code can lead a call back to the same instance. That call does not wait. It
  fails with `busy`. An import that the guest calls from its `cabi_realloc` fails with `busy` too.

### Host checks

The host runs these checks as it reads the guest's memory. Each address is a `u32`, but the end of a
region can be past 2^32. The host must compute the end without overflow.

| Check | Error, `call_failed` with |
| --- | --- |
| A buffer from `cabi_realloc` is in the guest's memory. | `a region at <ptr> past the end of memory` |
| The 8 bytes of the pair are in the guest's memory. | `a pair at <addr> past the end of memory` |
| A result's length is below 2^28. | `a region of <len> bytes, 2^28 or more` |
| A result's bytes are in the guest's memory. | `a region at <ptr> past the end of memory` |
| Text is UTF-8. | `text that is not UTF-8` |
| A value is valid. | `the result is not valid: <code> at offset <offset>` |

## Sinks and sources

The host opens an fd for each sink and source of a call, and passes the fd as the param. The guest
writes a sink with `fd_write` of `wasi_snapshot_preview1`, and reads a source with `fd_read`. So a
guest uses the file API of its language. The fds of a call are `2^30`, `2^30 + 1` and on, in the
order of the params, above any fd of the runtime's own WASI. They are open until the export returns.

- `fd_write` writes every byte, or returns an errno and writes none. `fd_read` returns at least one
  byte, or none at the end of the source. Neither returns `EAGAIN`.
- Both return `EBADF` (8) for an fd that the call did not open, or that is of the other kind.
- To write to a sink of values, the guest writes contained values, one after another. The reserved
  bytes 0 to 3 of each hold its length, a `u32`, and bytes 4 to 7 are 0. The length lets the host
  find where a value ends, so a write may hold part of a value or several values. The host sets the
  length bytes to 0, validates the value as it validates a result, and passes it to the caller. A
  value that is not valid, or a call that ends inside a value, breaks the ABI.
- A guest may pass an fd of the export in progress to an import, as one `i32`. The host serves the
  import's writes and reads with the caller's sink or source. If the guest passes any other fd, the
  call fails with `call_failed` and `an fd that the host did not open for the call`.

The host serves `fd_write` and `fd_read` for its own fds, and passes every other fd to the runtime's
WASI. In some runtimes, a func that replaces a WASI func cannot call the original. There the host
serves the guest's stdio itself, as the guest's WASI context would. The bookstore's wasmtime host
does so: fd 1 accepts the bytes and drops them, fd 2 is the host's stderr, fd 0 is at its end, and
no other fd is open.

### Refused

A caller stops a call by refusing a write or a read (`interface.md` Sinks and sources).

| | Who | Does |
| --- | --- | --- |
| 1 | host | Gives the guest `EIO` (29) for that write or read, and for every later one of the call. Runs no import of the call: it gives 0, and writes no pair. |
| 2 | guest | Returns from the export. A Rust guest gives 0, or the pair of an empty result. |
| 3 | host | Does not read the result, and frees it if it is in memory. The call fails `refused`, and the instance stays usable. |

A guest treats an import that wrote no pair as refused. A guest may go on after a refusal, because
the host discards whatever it returns.

## Errors

| When | Result |
| --- | --- |
| an argument is not valid | an error before the call |
| a func is missing or does not match | an error when the module is instantiated, or when the host takes an interface that it exports |
| the guest traps, breaks the ABI, or gives a result that fails a check | an error of the call. The instance is broken, and every later call fails `call_failed` with `the instance is broken: ` and the first error. |
| the host's arena for the result has no room | `too_large`. The instance stays usable. |
| the guest's arena for the result has no room | the guest traps |
| an implementation fails in the guest | the guest traps |
| the caller refuses a write or a read | `refused`. The instance stays usable. |

A domain error is part of the result type: `result<order, error>`.

## Funcs of other systems

Laze does not flatten records. To call a func that another system defines, declare its flat form: a
record param as one scalar param for each field, and a `list<string>` as a pointer and a length of
type `u32`. The guest builds the memory of the list itself.

## liblaze

laze's own wasm modules are guests of this ABI. `tools/wasm.sh` builds them from `crates/laze-lib`.
Each exports a world of the package `laze:lib` (`crates/laze-lib/lib.json`), so a host calls them
through the clients that it generates for that package.

| Module | World | Interfaces |
| --- | --- | --- |
| `liblaze.wasm` | `runtime` | `values`, `json`, `cbor` |
| `liblazec.wasm` | `compiler` | `values`, `json`, `schemas`, `templates` |

A port binds each interface of `laze:lib` to its own code or to the module's export. If it binds
both, instantiation fails with `duplicate_interface`. A host trusts the module, so it does not
validate a value that the module decoded. The module keeps nothing between calls.

C links the core itself, as `liblaze.a` with `laze.h`. The library has the same funcs, but the host
keeps schemas, rules and arenas between calls. It renders template sets too.

A call names its schemas with a `list<linked>`, such as `build` returns. Each `linked` has the
schema's `.laze` file, which holds its hash (`bundle.md`), and the place in the list of each schema
that it imports. A schema comes after those that it imports. If the header of a file is not that of
a compiled schema of this laze, for example because an older compiler wrote the file, the call fails
with `call_failed`. Beyond its header a file is trusted (`bundle.md`), so a call does not validate
the list.

A `typeRef` names a type by the place of its schema and the index of its node in the schema's
layout. The index of a declared type is its index among the declarations. If the list has no
such schema, or the schema no such type, the call fails with `call_failed` and
`schema <schema> of <count> has no type <index>`. A `compile` or `generate` of a package that is not
in the list fails with `call_failed` and `schema <place> of <count>`.

`decode` and `decodeFrom` decode a value for an arena of the host. The arena holds `base` bytes, at
least 8, and may hold at most `max`. The two funcs return the value's offset in that arena and the
bytes to append to it (`layout.md` Arena), or the error of a decode into that arena. One call may
add at most 2^28 - 64 bytes, including those that decoding stages. If the value needs more than that
or passes `max`, the call fails with `too_large` (`json.md` Errors, `cbor.md` Errors). `decodeFrom`
holds at most `max` bytes of its input at once, or 2^16 if that is more. The pointer of its error is
empty.

`encode` returns the JSON or the CBOR, and `encodeTo` writes it to a sink. Those of `cbor` take a
`cborEncodeOptions`, with the `form`, `map` or `array` (`cbor.md` Forms). Its `decode` and
`decodeFrom` take both forms. If the value is not valid, an encode fails with the code of the layout
error and an empty pointer. An error message is at most 2^16 bytes. A longer message, which can quote
an argument, is cut at a character boundary.

A result and its record take less than 2^28 bytes (Host checks). So what `encode` returns, a
pointer, and each string of a violation that `check` writes are at most 2^28 - 64 bytes. A call that
would return more fails with `too_large`, at offset 0 and with no pointer.

`build` writes the error that it finds to its sink of diagnostics, and then fails without an error
value. `compile` compiles the set of a package from its sources, in the mode `text` or `html`
(`template.md` Modes). It writes each error to its sink of diagnostics and then fails. For a set
without errors it writes each warning. A diagnostic of the package has an empty label and line 0,
and its message starts with the member at fault (`template.md` Errors). If the sink refuses a
diagnostic, the call fails with `refused`.

`generate` runs a generator for one package of the list, as `laze gen` does for each package that it
writes (`crates/laze-cli/README.md`). The limits are the same: 2^30 steps, 2^28 bytes, 2^28 bytes of
output, and define calls 64 deep. The call writes the package's code to the sink `code`. It returns
the path of the code, and the path of the package's `.laze` file if the code reads it. The host
writes the files once the run succeeds. If a filter replaces a value, the run fails. The generator
runs at build time over trusted input.

A generator is a template set whose world imports `input` and exports `generator`, both of the
package `laze:generator` (`crates/laze-cli/src/generator.json`). It may also import `params`, an
interface of its own package. The members of `params` are `string` values, each set by a `-D` flag.
`input` holds these values for the package that the generator runs for:

| Value | Holds |
| --- | --- |
| `schema` | the package's document |
| `layout` | its layout |
| `location` | where its generated code goes, as `-L` gives it, or empty |
| `nodes` | what its templates need of each node of the layout that the layout does not hold: names, docs and paths |
| `links` | the packages it uses, in the order of the layout's `imports`. Each has its alias, name and hash, and where its generated code is, as `-L` gives it, or empty for a package that the run writes. |
| `embed` | the package's hash. A run writes the package's `.laze` file beside its code for a set that reads it. |
| `inline` | the package's hash, and its `.laze` file in base64, for code that holds the file as text |
| `worlds` | the worlds the package declares, each interface of each with its module name, and each member with its field name, its core params and result, and whether its result is in memory (Signature) |

`generator` has two funcs: `path` writes the path of the package's code, and `main` writes the code.
