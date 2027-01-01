# Call ABI

A host and a wasm module call the members of interfaces (`interface.md`) across the module's linear
memory. A module is a unit that implements a world (`schema.md` Interfaces), also called a guest.
The guest runtime for Rust is `laze::wasm::guest`, and `templates/rust` generates a world's exports
and imports on top of it. `examples/bookstore` runs a Rust guest in a Rust host on wasmtime.
`conformance/abi` has the suites.

A scalar crosses as one core value. Text and bytes cross as a pointer and a length. Any other value
crosses in an arena, as the pointer to byte 0 of the arena and its length. Every pointer inside the
value is an offset from that byte, so the other side reads the value where it is. A sink or a source
crosses as an fd, which the guest writes or reads with WASI.

## Signature

| Param type | Core params |
| --- | --- |
| `bool`, `char`, an enum, a flags type, an integer of at most 32 bits | `i32` |
| `s64`, `u64` | `i64` |
| `f32`, `f64` | `f32`, `f64` |
| `string`, a trusted type | `i32` pointer, `i32` length: UTF-8 |
| a `list` of `u8` without `len` | `i32` pointer, `i32` length: the bytes |
| a sink, a source | `i32`, an fd (Sinks and sources) |
| any other type | `i32` pointer, `i32` length: an arena with the value at byte 8 (Values) |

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
  its `i32`, sign-extended if its type is signed and zero-extended if not.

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

## Values

An argument is an arena that holds its value and nothing else: the value is at byte 8, and each byte
that no part of it uses is 0. The sender makes it as a copy into an empty arena (`layout.md`
Canonical bytes), so no other value of the sender crosses. A value that is not valid fails the call
first (`interface.md` Calling a member). The bytes need no alignment, and their length bounds every
read. `customer` is `{ id: u32, name: string }`, and `{ 7, "Ada" }` is 23 bytes:

```
 0  00 00 00 00 00 00 00 00   reserved
 8  07 00 00 00               id
12  14 00 00 00               name: pointer, 20
16  03 00 00 00               name: length, 3
20  41 64 61                  "Ada"
```

A result is an arena with its value at byte 8 too, but its other bytes may hold anything. So a guest
runs a func in an empty arena, and returns that arena with all that the func left there. It
allocates the place at byte 8 before the func runs, and copies the inline part of the result there
when the func returns. The receiver validates the value, and copies the value alone.

A list, a map or a box at byte 8 is a pointer, which only says where the value is. Its own bytes are
not part of the value, in an argument or a result, so the value may lie over them.

## Module

A guest is a core module for `wasm32-wasip1`, with 32-bit pointers. It is a reactor and imports
`wasi_snapshot_preview1`, which the host provides.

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
- `cabi_realloc(0, 0, 1, n)` returns the address of a buffer of `n` bytes, or 0 if the guest can't
  give one, for want of memory or of an entry to note it in. `cabi_realloc(ptr, len, 1, 0)` frees
  the region of `len` bytes at `ptr`, a buffer or a result that the guest holds for the host (Call).
  No region is at 0, not even an empty one. A guest traps on any other arguments, and on a region
  that it does not hold.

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

| | Who | Does |
| --- | --- | --- |
| 1 | host | Validates each argument in memory, and finds the length of its copy (Values). |
| 2 | host | For each that the guest does not hold already, calls `cabi_realloc(0, 0, 1, length)` and makes the copy there. |
| 3 | host | Calls the export, with the pointer and length of each region. |
| 4 | guest | Reads each argument where it is: text, bytes, or a value at byte 8. Runs the func in an arena of its own memory. |
| 5 | guest | Holds the arena, or the text or bytes in it, writes the pair, and returns its address. |
| 6 | host | Checks the pair and the result (Host checks). |
| 7 | host | Adds a copy of the result to the arena of the call (`interface.md` Calling a member). |
| 8 | host | Frees each region it is done with: `cabi_realloc(ptr, len, 1, 0)`, with the pointer and length of an argument, or those of the result's pair. |

- Steps 6 and 7 are only for a result in memory.
- The host pays from its arena for each value that it validates, and for each copy that it makes into
  the guest's memory or out of it (`interface.md` Steps). So it does for an import and for a value
  that the guest writes to a sink. The copy of a value from a sink is of the arena that the guest
  wrote, 1 step for each 8 bytes of its length, which the host pays before it takes room for it.
- An argument in memory is a whole buffer that the guest holds, with its pointer and length. The
  guest traps on any other pointer or length.
- A func has at most 8 arguments in memory.
- The guest does not move or reuse a region that it holds until the host frees it. The pair is
  valid until then too.
- The host frees the regions of a call before its next call. A guest may take back the bytes of a
  region only when each region that it gave later is free too. So a host takes a buffer that it
  keeps for many calls before those calls, and frees the last one first.
- Any call into the guest can grow its memory. The host gets the memory again after each call.
- A call of an import is the same with the sides exchanged. The guest sends a copy of each value.
  The host reads each argument in the guest's memory, checks it and runs the implementation. Then
  the host copies a result in memory into a buffer from the guest's `cabi_realloc`, with a value at
  byte 8, and writes the pair at the address that the guest passed. The buffer is the guest's, and
  the host does not free it. If the guest has no room for it, the import fails with `too_large`.
- The host runs each import in the arena of the export's call (`interface.md` Arenas). Steps do not
  cross: a guest counts those of its own arena. The host's arena bounds neither the memory of a
  guest nor its work. The host sets both bounds in the wasm runtime that runs the guest, such as a
  limit on the pages of its memory, and fuel or a deadline.
- Calls on one instance run one at a time. Instances form an acyclic graph (`interface.md` Data
  model), so only host code can lead a call back to the same instance. That call does not wait. It
  fails with `busy`. So does an import that the guest calls from its `cabi_realloc`.

### Host checks

The host runs these checks as it reads the guest's memory. Each address is a `u32`, but the end of a
region can be past 2^32. The host must compute the end without overflow.

| Check | Error, `call_failed` with |
| --- | --- |
| The 8 bytes of a pair are in the guest's memory. | `a pair at <addr> past the end of memory` |
| The length of an argument or a result is below 2^28. | `a region of <len> bytes, 2^28 or more` |
| Its bytes, or a buffer from `cabi_realloc`, are in the guest's memory. | `a region at <ptr> past the end of memory` |
| A result or an argument is valid. A region too short for the inline part at byte 8 is `out_of_bounds` at offset 8. | as `interface.md` Calling a member gives it |

## Sinks and sources

The host opens an fd for each sink and source of a call, and passes the fd as the param. The guest
writes a sink with `fd_write` of `wasi_snapshot_preview1`, and reads a source with `fd_read`. So a
guest uses the file API of its language. The fds of a call are `2^30`, `2^30 + 1` and on, in the
order of the params, above any fd of the runtime's own WASI. They are open until the export returns.

- `fd_write` writes every byte, or returns an errno. `fd_read` returns at least one byte, or none at
  the end of the source. Neither returns `EAGAIN`.
- Both return `EBADF` (8) for an fd that the call did not open, or that is of the other kind. A write
  to the fd `2^31 - 1` is the guest's own error (Out of room or steps).
- `fd_write` returns `EINVAL` (28) and writes nothing if its buffers add up to more bytes than the
  guest's memory has. This bounds a write whose buffers lie over each other.
- To write to a sink of values, the guest writes each as an argument (Values), one after another.
  Bytes 0 to 3 of each hold its length, a `u32`, and bytes 4 to 7 are 0. The length lets the host
  find where a value ends, so a write may hold part of a value or several values. The host sets the
  length bytes to 0, checks the value and passes it to the caller. Three things break the ABI, with
  `call_failed`: a value that is not valid, a length below 8 or of 2^28 or more
  (`a value of <len> bytes`), and a call that ends inside a value
  (`a sink of values ends inside a value`).
- A guest may pass an fd of the export in progress to an import, as one `i32`. The import then has
  the caller's sink or source itself. Any other fd fails the import with `call_failed` and
  `an fd that the host did not open for the call`. So does a sink of values that the guest has
  written part of a value to, with `a sink of values passed inside a value`.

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
| 3 | host | Does not read the result, and frees it if it is in memory. A result of 0 is no pair, so the host frees nothing for it. The call fails `refused`, and the instance stays usable. |

An import that fails stops the call in the same way, from step 1 on. The call then fails with the
error of the import, such as `cost_limit`, in place of `refused`. An argument that fails a check
(Host checks) fails the import too.

A guest treats an import that wrote no pair as refused. It may go on, because the host discards
whatever it returns.

### Out of room or steps

A guest has memory and steps of its own, and a func may need more than that. The guest then says so
and returns, and stays usable:

| | Who | Does |
| --- | --- | --- |
| 1 | guest | Writes `too_large` or `cost_limit` to the fd `2^31 - 1`, as the one buffer of one write. |
| 2 | host | Takes the write. The call has failed with that error, and goes on as one that is refused, from step 1 on. |

- A guest does not trap for this, because a trap breaks the instance. The next call has all of the
  guest's memory and steps again.
- A guest does the same if it can't hold one more result for the host.
- If the call has failed already, the write gets `EIO`, and the first error stays.
- Any other write to that fd breaks the ABI, with `call_failed` and `an error that is not too_large or cost_limit`.
- The fd is open while the export runs, but not in `cabi_realloc`, which returns 0 instead.

## Errors

| When | Result |
| --- | --- |
| an argument of the export is not a value of its type | `call_failed`, before the guest runs. The instance stays usable. |
| a func is missing or does not match | an error when the module is instantiated, or when the host takes an interface that it exports |
| the guest traps, breaks the ABI, or gives a result or a buffer that fails a check | an error of the call. The instance is broken, and every later call fails `call_failed` with `the instance is broken: ` and the first error. |
| the host's arena has no room for the call or its result | `too_large`. The instance stays usable. |
| the host's arena has too few steps | `cost_limit`. The instance stays usable. |
| the guest has no buffer for an argument | `too_large`. The instance stays usable. |
| the guest has no room, or too few steps, for what its func does | `too_large` or `cost_limit` (Out of room or steps). The instance stays usable. |
| an implementation fails in the guest for another reason | the guest traps |
| the caller refuses a write or a read | `refused`. The instance stays usable. |
| an import fails, also for a bad argument or in `cabi_realloc` | the error of the import (Refused). The instance stays usable. |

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
| `liblaze.wasm` | `runtime` | `values`, `json` |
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
layout. The index of a declared type is its index among the declarations. If the schema has no such
type, the call fails with `call_failed` and `schema <schema> of <count> has no type <index>`. If the
list has no such schema, it fails with `call_failed` and `schema <place> of <count>`.

`decode` reads JSON from a source, and decodes a value for an arena of the host. The arena holds
`base` bytes, at least 8, and may hold at most `max`. The func returns the value's offset in that
arena and the bytes to append to it (`layout.md` Arena), or the error of a decode into that arena.
One call may add at most 2^28 - 64 bytes, including those that decoding stages. If the value needs
more than that or passes `max`, the call fails with `too_large` (`json.md` Errors). The pointer of
its error is empty. `decodePointer` gives the pointer, from the offset of the error and a source of
the same text.

`encode` validates a value, and then writes its JSON to a sink. If the value is not valid, it writes
nothing, and fails with the code of the layout error and an empty pointer. Neither func holds the
text (`json.md` Decoding and encoding). But the marks of a validation take up to 2 bits for each
byte of the value (`layout.md` Validation), so the memory of `encode` grows with the value.

An error message is at most 2^16 bytes. A longer message, which can quote an argument, is cut at a
character boundary.

A result and its record take less than 2^28 bytes (Host checks). So a pointer and each string of a
violation that `check` writes are at most 2^28 - 64 bytes. A call that would return more fails with
`too_large`, at offset 0 and with no pointer.

`build` writes the error that it finds to its sink of diagnostics, and then fails without an error
value. `compile` compiles the set of a package from its sources, in the mode `text` or `html`
(`template.md` Modes). It writes each error to its sink of diagnostics and then fails. For a set
without errors it writes each warning. A diagnostic of the package has an empty label and line 0,
and its message starts with the member at fault (`template.md` Errors). If the sink refuses a
diagnostic, the call fails with `refused`.

`generate` runs a generator for one package of the list, as `laze gen` does for each package that it
writes (`crates/laze-cli/README.md`), with the same 2^30 steps. The call writes the package's code
to the sink `code`. It returns the path of the code, and the path of the package's `.laze` file if
the code reads it. The host writes the files once the run succeeds. If a filter replaces a value,
the run fails. The generator runs at build time over trusted input.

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
