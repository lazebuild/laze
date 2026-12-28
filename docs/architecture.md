# Architecture

The specification in `spec/` is normative. This document says where each part of laze lives and why. The
public names are in `api.md`.

## Overview

Laze lays out typed values in a byte array from a schema, and reads them in place. Five functions are
built on that: values, rules, templates, code generation and wasm calls. All of them fit one model:

```
schema  ->  compiler  ->  program  ->  call
```

| Part | Is |
| --- | --- |
| schema | A package of types and funcs. laze's own operations are funcs of its built-in packages. |
| compiler | Funcs that turn sources into programs. It is the core, in Rust. |
| program | Compiled code in a `.laze` file. It exports funcs, and a schema gives the signature of each. |
| call | One func, run on typed arguments, with a typed result, and sinks and sources for its output and input. |

Host code, the machine or a wasm module runs a call, and the caller cannot tell which. The caller sets
the limits of a call, steps, bytes and memory, and a func never limits itself. The caller also chooses
what it trusts: it validates a result unless it trusts the implementation that gave it.

The work splits in two:

- The **compiler** reads trusted sources once per build: package documents, which the host decodes,
  and the `*.tmpl` files of template sets. It selects versions, lays out and hashes types,
  lowers CEL to a program, checks templates and finds their HTML contexts, and computes func hashes.
  It writes `.laze` files and generated code. It is the Rust crate `laze` with its `compile`
  feature, and it does no I/O.
- The **runtime** reads `.laze` files in place and handles untrusted values per request. It decodes
  JSON or CBOR into a capped arena, validates layouts, runs the check funcs of rules, renders template
  funcs, encodes values and calls wasm funcs. Each language has its own. A runtime parses only JSON and
  CBOR.

| Principle | Consequence |
| --- | --- |
| Compile once, run natively | The core is one Rust crate. It parses CEL, regular expressions and templates. A runtime parses only values, as JSON or CBOR. |
| One format | A `.laze` file is a laze arena. The runtime reads it through generated views, as it reads any value. |
| Types at run time | Every operation works from the layout in a file. Generated code is a typed layer over the same operations. |
| No I/O, no hidden memory | The caller gives the documents, each sink and source, and each arena. An operation that needs working memory takes a work arena, and an arena grows on the heap that the caller chose. |
| A bound before the work | Each step on untrusted input has a limit that is fixed before it starts. |
| Compile may be slow, the runtime may not | Work moves to the compiler where it can. Resolving a build is allowed to take microseconds. A render is held to the speed of the release before it. |

## Values

An arena (`view::Arena`) is a byte array. A value is a type and an offset in it. A pointer is a `u32`
offset from byte 0, so an arena can be copied, stored or mapped without a change. Bytes 0 to 7 are
reserved (`RESERVED`), so offset 0 can mean null.

Sizes, alignments and field offsets are those of the Component Model Canonical ABI. Laze adds two
kinds. A box is a pointer to one value, for recursive types. A map is a list of entries in strictly
ascending key order, so lookups use binary search and equal maps have equal bytes.

An arena grows values up from its start and a top region down from its end. The space between them
is its free space, and `Arena::with_max` caps the values and the top region together. Builders stage
a list or map in the top region, then move it into place.

Layout validation (`spec/layout.md` Validation) checks untrusted bytes once: bounds, alignment, no
shared regions, UTF-8, discriminants, key order, and a depth of at most 64 (`view::MAX_DEPTH`), or
63 for a schema document, which a `.laze` file holds inside its compiled schema. A
view also checks its bounds on each read. A string, list or value is less than 2^28 bytes
(`view::MAX_BYTES`).

A **contained** value is an arena with one value at byte 8 and zeros in its gaps (`spec/layout.md`
Contained values). A value built first in an empty arena is contained. Validation marks each used
byte, so `wasm::validate_contained` finds containment in the same walk. A contained value crosses a
wasm call with one copy, because its pointers are offsets in its own bytes.

## Packages and versions

One JSON document is one package (`spec/schema.md`). It declares types, rules, interfaces and
worlds:

```json
{
	"$schema": "laze:schema",
	"$package": "example:shop@1.4.0",
	"$use": { "money": "example:money@2.1.0" },

	"order": {
		"$type": "record",
		"id": "string",
		"total": "money.amount",
		"items": { "$type": "list", "of": "string" }
	},
	"error": { "$type": "enum", "cases": ["notFound", "declined"] },

	"catalog": {
		"$type": "interface",
		"getOrder": {
			"$type": "func",
			"params": { "id": "string" },
			"result": { "$type": "result", "ok": "order", "error": "error" }
		}
	},
	"server": { "$type": "world", "exports": ["catalog"] }
}
```

| Topic | Rule |
| --- | --- |
| Name | `namespace:name`, with an optional `@major.minor.patch`. Each number has at most 9 digits. |
| Version in `$use` | One exact version, or none. None means the package without a version, else the highest version among the documents of a build. |
| Selection | A build keeps the highest version named on each compatibility line (`1.x.x`, `0.3.x`, `0.0.5` alone). There are no ranges, no solver and no lock file. A package without a version is a line of its own. |
| Identity | A runtime compares hashes, never versions. A layout hash covers a type's bytes. A func hash covers the layout hashes of a func's params and result. |
| Two builds | If the hashes differ, linking fails. Conversion between versions comes after 0.1. |

### The build

`schemas::build(roots, uses, diagnostics)` takes decoded documents and returns the compiled schemas
as a list, each after those it imports: the `list<linked>` that `laze:lib` and the C API give. In
Rust, `Built` owns the files, and `Built::schemas` gives `Schemas`, which finds a package or a type
by name by searching the list. It does no I/O. The host finds the documents: it decodes the roots, then
the document of each name in a `$use` that no document it has holds, and calls `build` once with all
of them. The built-in packages are part of every build and are never loaded. A `$use` whose package
no document has fails `load` at its entry, and the host adds why to the message.

A build selects versions among the documents it reaches, finds cycles, and compiles each selected
package once, after its imports. It reaches at most 4,096 packages and an import height of 65.
Several roots build together, so two roots that share a package share one schema of it.

`schemas::compile` compiles one document against compiled imports, for tools. A build compiles each
package the same way.

## Interfaces and linking

An interface has members. A member is a func, or a value. A world lists the interfaces that a unit
imports and exports. Units are linked at whole interfaces (`spec/interface.md`).

| Thing | Holds | In Rust |
| --- | --- | --- |
| interface | a package name, an interface name, and for each member its name, types and func hash | `laze::Interface`, read from a package's layout |
| unit | code, and the interface of each import and export. A template set or a wasm module. | `templates::Set`, or a guest module |
| implementation | one interface, and code that runs its members | `link::Implementation` |
| instance | a unit, with one implementation bound to each import | `templates::Instance` |

There are two operations:

```
instantiate(unit, implementations) -> instance
instance.export(interface)         -> implementation
```

The output of the second is an input of the first. Host code, a template set and a wasm module
compose in one way, and no object holds a table of names. An implementation exists before an instance
uses it, so instances form an acyclic graph by construction.

Instantiating matches each import by package, compatibility line and interface name. It compares
the func hash of each member the unit uses, and keeps the member's index, so a call uses no names. A
missing interface, a missing func or a different hash fails there, before any call. The height of
host code is 0, and an instance is 1 higher than its highest implementation. A height past 16
(`link::MAX_HEIGHT`) fails, which bounds how deep calls between units nest. `link::bind` does the
same matching for a program that calls an implementation without a unit.

### The call contract

`Implementation::call(member, args, call)` runs a member with one `link::Arg` for each param:

| Arg | For |
| --- | --- |
| `Scalar` | a number, `bool`, `char`, enum or flags: 64 bits |
| `Text` | a `string` or a trusted type, and which type vouched for it |
| `Bytes` | a `list` of `u8` without `len` |
| `Value` | any other type: a memory and an offset in it |
| `Sink` | a sink of `u8` or of a trusted type, where the func writes in order |
| `Values` | a sink of a data type, where the func writes one whole value at a time |
| `Source` | a source of `u8` or of a trusted type, which the func reads in order |

A sink or a source is only a param. The func writes and reads while it runs, and is done with both
when it returns. A write takes all its bytes or fails, so a caller stops a func by refusing one, and
the func then fails `refused`. A func that fails has failed, whatever it wrote.

`link::Call` holds the result arena `out`, the `limits` (a `Budget`) and what the call `spent`. The
limits are those for untrusted values unless the caller sets others, and each call has all of them. An
implementation adds a result in memory to `out` and returns its offset. The caller clears `out` before
each call (`spec/interface.md` Arenas).

The side that reads a value validates it: an implementation validates each argument in memory that it
reads (`Arg::value` does so), and a caller validates a result from a wasm module. A template set spends
its caller's steps and bytes, so nesting sets does not multiply the work. It pays for the bytes of each
argument it passes, so a loop that passes a whole list to each call stops at a limit. What host code
and wasm do is not counted.

`Call::run` makes every call. If the implementation drops a value that `out` held at the start, it
panics. If the call fails, `run` truncates `out` to its length at the start. A render gives each call an
arena apart from its own memory, so a host cannot touch another call's result. The render moves the
result out as raw bytes with its pointers shifted (`Type::relocate`), which costs about 0.9 µs per page
of the template bench, against 2.6 µs for a copy that walks the type.

Generated code wraps the contract in each direction. `templates/rust` writes, for each interface, a
trait, `implement_<interface>` that turns the trait into an `Implementation`, and a typed
`<Interface>Client` over any `Implementation`. A warm client call into host code allocates nothing.

## Compiler and file format

| Part | Is |
| --- | --- |
| Core | The Rust crate `laze` with its `compile` feature. It also builds as `liblaze.wasm`, `liblazec.wasm` and `liblaze.a` (`crates/laze-lib`). It compiles one document against its compiled imports, does no I/O, and calls nothing back. |
| `.laze` file | Bytes 0 to 3 are `LAZE`, bytes 4 and 5 the format version, 2, and bytes 6 and 7 the kind. The rest is one value of that kind (`spec/bundle.md`). It is read in place, so a program can embed it, as generated code does, or map it from disk. |
| Kinds | A `compiled` is a package: its document, layout, program and hash. A `program` is a template set or an expression. A reader refuses a file of the other kind by its header, so a set cannot be opened as a package, or a package as a set. |
| Program | Fixed-width `u32` instructions for a stack machine, version 1 (`spec/program.md`). CEL is type checked with laze types and lowered, so the machine needs no types at run time. A regular expression becomes a matcher program of at most 2^16 instructions. |
| Layout | Each type's node, and each interface with its members, their type nodes and func hashes (`spec/layout.md` Interfaces), so a program without generated code can call by name. |
| Trust | A runtime trusts a `.laze` file as it trusts the source. To check one that it did not make, a host compiles its document again and compares the bytes. |

The hashes of the built-in packages, and the two versions, are recorded in `spec/bundle.md` Built-in
packages, and a test fails if one changes without that table.

## Runtime

### The work arena

An operation that only reads values takes a work arena, `&mut Arena`, and uses its free space for
the operand stack, built values, the validation bitmap and walk frames. It leaves the arena's values
and top region as they were. One type with one limit covers validation (`Type::validate`), checks
(`Rules::check`), rendering (`Func::render`), and in `json` and `cbor` alike decoding from a source
(`decode_from`) and encoding (`encode` and `encode_to`). An operation that runs out of room fails
with its error's `Arena` case, `too_large`, which says nothing about the input: the same run in an
arena with a larger max gives what every runtime gives.

```rust
let mut work = Arena::new(); // one per worker
let n = ty.validate(&mut work, View { mem, off })?;
rules.check(&mut work, View { mem, off }, &mut |violation| { ... }, Budget::Untrusted)?;
```

### Bounds

An untrusted value takes this path: decode JSON or CBOR into the caller's arena, validate the
layout, fix the budget from the value's size `n` alone, then run the check of its type. A check is a
func of the schema's program, `check(value: T, out: sink<violation>)`, for each type with rules of
its own or inside it. It runs the type's rules and calls the checks of the values inside it on the
machine's own frames, so there is no walker and nothing recurses on a native stack. A violation's
path is the chain of calls that reached it.

| Limit | Value | Set by |
| --- | --- | --- |
| Steps of a check | the caller's, or 2^20 + 64 n for n bytes of value | caller |
| Bytes built by one rule | the caller's, or 2^20 + 16 n, at most 2^28 | caller |
| Steps, bytes and output of a render | the caller's, or `Limits::untrusted(n)` | caller |
| Memory of a decode | the max of the caller's arena, 2^32 - 1 bytes if it sets none: `too_large`. A short message can decode to a much larger value. In TypeScript the module makes the value first, in its own memory, which the same max bounds | caller |
| Memory of an operation | the max of the work arena: `too_large`. A render and all its calls share one max (Memories of a render) | caller |
| Depth of a value | 64 | specification |
| String, list or wasm argument | less than 2^28 bytes | specification |
| Packages in a build, import height | 4,096 and 65 | specification |
| Instance height | 16 | specification |
| Params of a func | 16, and for a set's export 8 that are not scalars | specification |

Output goes to sinks. A check writes one violation at a time, and a render writes at most 16 KiB at a
time (`templates::CHUNK`). The caller can refuse any write, and the func fails there. For one file
and value, every port gives the same results and charges the same steps and bytes. No runtime uses
recursion, so input cannot exhaust a native stack.

`decode` reads a message in memory where it lies, and `decode_from` reads a source through a window in
the work arena. They are one decoder, so they give the same value, or the same error at the same
offset. For a source, the maxes of the caller's arena and the work arena bound a decode, whatever the
length of its message.

### JSON and CBOR

`json` and `cbor` have the same funcs over the same types, names and options. JSON is for a reader that
takes text. CBOR is smaller and faster to read and to write, in one of two forms (`spec/cbor.md` Forms).
The map form is the default. It names each field, for a reader that may not have the schema. The array
form, which an encoder's options choose, has no names, for two sides that have the schema, and is the
smallest and the fastest. A decoder takes both. `benchmarks.md` has the sizes and times.

## Templates and generation

A template set is a package document and its `*.tmpl` files (`spec/template.md` Sets). An exported
func is the define of the same name, and every other define is private.

```json
"$use": { "shop": "example:shop", "ui": "example:ui", "html": "laze:html" },
"site": { "$type": "interface", "name": "string" },
"pages": {
	"$type": "interface",
	"order": {
		"$type": "func",
		"params": {
			"frame": "ui.frame",
			"order": "shop.order",
			"out": { "$type": "sink", "of": "html.html" },
			"reports": { "$type": "sink", "of": "html.report" }
		}
	}
},
"web": { "$type": "world", "imports": ["ui.layout", "site"], "exports": ["pages"] }
```

```
{% define order %}
{{ ui.layout.header(frame) }}
<h1>{{ site.name }}: {{ order.id }}</h1>
<ul>
{% for i in order.items %}{{ orderRow(i) }}{% end %}
</ul>
{{ ui.layout.footer(frame) }}
{% end %}
```

| Data | Declared as | Example |
| --- | --- | --- |
| fixed when the set is instantiated | a value member of an imported interface | `site.name`, a generator's input |
| changes with each call | a param | `frame`, `order` |

A set has one mode, given to `templates.compile`. A text set's exports each end with `out`, a sink
of `u8`. An HTML set escapes each hole for its place, and each export ends with `out`, a sink of `html.html`, then `reports`, a sink of
`html.report`. A report says that a filter replaced a value, such as a URL whose scheme is
`javascript`, and the render goes on with a placeholder. A template never names a sink: a call in a
hole, such as `{{ ui.layout.header(frame) }}`, gives the callee the page's own sinks.

The runtime side is three steps:

```rust
let set = Set::load(file, &packages)?;              // a unit
let instance = Instance::new(&set, &[&ui, &site])?; // reads and validates each value once
let pages = instance.export("pages").unwrap();      // an Implementation
pages.func("page").unwrap().render(&mut work, &mut args, budget)?; // args end with the sinks
```

An `Export` is itself an `Implementation`, so one set links to another as host code does.

### Memories of a render

A render reads values where they are (`spec/program.md` Rendering a set). Its memories are the
instance's values, each argument in memory, and the results of its host calls. A list, map or
object read from any memory is read there and never copied, and one with its 8-byte header passes to
a host call in place.

A render pauses at each host call, and its caller makes the call and resumes it. A result is
validated where the host wrote it, then moved to the end of the render's results memory, which only
grows during the render and is reset at the next.

The work arena keeps three more arenas for the calls of a render: one that a call writes its result
in, one for the arguments the render built, and the results memory. A set that is called renders in
the first, which keeps three of its own. All of them share the max of the one work arena: what they
hold at once, at every height together, is at most the max. Each call is given what its caller
leaves, so whether a render fits depends on the max and the render, not on what ran before.

A buffer can be larger than what it holds. Before a call, a render gives back its spare memory if
its buffers are more than twice what they hold and a sixteenth of the max, so the buffers stay within
a few times the max at any height. Otherwise a warm render allocates nothing.

### Heaps in Rust

The Rust runtime takes memory only from a `Heap`, an allocator that the caller chooses. An arena is
a bump allocator over one block, so it calls its heap only to grow the block. `Rules`, `Set` and
`Instance` take their memory when they load. A check or a render takes the rest of what it needs,
such as the text of an error, from the heap of its work arena.

`Arena::new_in` and the other functions that end in `_in` take a heap. Without `_in`, they use
`GLOBAL`, the program's global allocator. If a heap refuses, the operation fails as it does past an
arena's max. The compilers always use the global allocator. So does `wasm::guest`, since a module has
one `cabi_realloc`.

A heap is a reference to an allocator that lives as long as the program. So `Arena` and the generated
types need no type parameter and no lifetime, and only growth pays for a virtual call.

### Trusted types

A trusted type is a declaration of kind `trusted`, with a string's bytes and a hash word of its
own, so a string never links in its place. The built-in package `laze:html` declares `html`, `url`
and `resourceUrl`, which a template set writes. A trusted type is allowed as a param, a result or a
value of an interface, and not inside a data type. A unit that returns `html.html` is trusted to
have escaped it. In Rust they are `laze::html::Html`, `Url` and `ResourceUrl`, with writers that
escape or sanitize. The compiler finds the HTML context of each hole and picks the escaper.

### Generators

A generator is a template set over the built-in package `laze:generator`
(`crates/laze-cli/src/generator.json`). It imports `input`, whose value members are a package's
document, layout, nodes and links, and `params`, and exports `generator` with the funcs `path` and
`main`. `templates.generate` runs it for one package of a build, writes the code to a sink, and
gives the code's path and, if the code reads it, the path of the package's `.laze` file. One run of
`laze gen` builds and calls it once for each package, so it writes the code of a whole build. `crates/laze/templates/rust` is the Rust
generator: views, interface code, and a guest's exports and imports.

## Wasm calls

A guest is a core module, such as one for `wasm32-wasip1` (`spec/abi.md`). It needs no component
support. A func's declaration gives its core signature: a scalar is one wasm value, and a `string`,
a trusted type or a `list` of `u8` is a pointer and a length. Any other type is the pointer and
length of a contained value, and a result in memory is the address of such a pair. A func has at most 16 core
params.

One call with an argument and a result in memory:

1. The host validates the argument and finds whether it is contained, else makes a typed copy into an
   empty arena.
2. The host calls `cabi_realloc` and copies the bytes into the guest with one `memcpy`.
3. The guest reads views over the bytes in place, and writes its result at byte 8 of a new arena.
   A call borrows its arguments, and its result is the caller's until it frees it.
4. The host validates the result in the guest's memory, adds it to the call's `out` with its pointers
   shifted, and frees the argument and the result with `cabi_realloc(ptr, len, 1, 0)`. A host may
   instead keep either in the guest, to pass to a later call.

A sink or a source in wasm is an fd, one `i32`, which the host opens for the call. The guest writes
with `fd_write` and reads with `fd_read` of `wasi_snapshot_preview1`, so it uses the file API of its
own language. The laze host serves these two for its fds and passes every other fd to the wasm
runtime's WASI. A value of a sink is written as a contained value, one after another.

A whole `getBook` call of the bookstore example through wasmtime takes about 2.4 µs, and a typed
copy for a value that is not contained adds 1% to 3% at that size. To avoid the copy, build an
argument in an arena of its own.

A guest exports `laze:guest/info#funcs`, the func hash of each export and import. The host compares
them when it instantiates the guest. It needs no compiler, and a guest built before a func was added
still loads. A value member is a func without params. Calls on one instance run one at a time, and a
call that reaches an instance already in a call fails `busy`. Two guests never share memory, and the
host copies between them.

In Rust, `laze::wasm` holds what hosts and guests share: names, core signatures, `lower`, `lift` and
the checks of a pair and a region. `laze::wasm::guest` (feature `guest`) is a guest's runtime, and
`templates/rust` writes a world's exports and imports as the macro `export_<world>!`. The host side
is any `Implementation` over a wasm engine. The bookstore example (`examples/bookstore`) has a
wasmtime host.

## The library

`laze:lib` (`crates/laze-lib/lib.json`) declares what a port may take from the core, as interfaces:

| Interface | Funcs |
| --- | --- |
| `schemas` | `build(roots, uses, diagnostics)`: the compiled schemas of decoded documents, as a `list<linked>` |
| `templates` | `compile(..., mode, sources, diagnostics)`: a set's program. `generate`: one package's code, to a sink |
| `values` | `validate`, and `check`, to a sink of violations |
| `json` | `decode` of bytes and `decodeFrom` a source, `encode` to bytes and `encodeTo` a sink |
| `cbor` | the same, and an encode takes its options |

A func that names a type takes the schemas it needs as a param, and a `typeRef`: a place in the list
and the index of a type's node in its layout. No instance holds schemas, and each call keeps nothing after it
returns. A `linked` is a schema's `.laze` file as bytes and the places of the schemas it imports. A
call checks each file's header and trusts the rest, as a `.laze` file is trusted.

| Build | Is |
| --- | --- |
| `laze_lib::Lib` | the five interfaces in Rust, natively |
| `liblaze.wasm` | a guest of the world `runtime`: `values`, `json` and `cbor` |
| `liblazec.wasm` | a guest of the world `compiler`: all but `cbor` |
| `liblaze.a`, `laze.h` | the same funcs in C, and template sets |

The C library is made for a runtime that keeps things, as Swift does. Schemas, the rules of a type, a
template set and an instance are loaded once, each a read-only handle that threads share. A handle
holds what it was made from, so a host frees them in any order. The host gives each run its arenas, so a warm
one allocates nothing. Host code implements an interface with one func, `call`, and an export of an
instance is such an implementation too.

A port binds each interface to its own code or to the module's export, never both, and binding both
fails `duplicate_interface`. A host trusts the module, so it does not validate a value the module
decoded again. The modules are built without std, and import only `fd_read` and `fd_write` of WASI.
A panic writes its message to stderr and traps.

## Language ports

A port implements a capability natively or takes it from the core, and never both.

| Capability | Rust | Go | TypeScript | Swift |
| --- | --- | --- | --- | --- |
| Build, compile, generate | native | core, `liblazec.wasm` | core, `liblazec.wasm` | core, C |
| Views, builders | native | native | native | native |
| Validation, rules, rendering | native | native | native | core, C |
| JSON decode | native | native | core, wasm | core, C |
| JSON encode | native | native | native | core, C |
| CBOR decode | native | native | core, wasm | core, C |
| CBOR encode | native | native | native | core, C |
| Wasm host and guest | native | native | none | none |

The suites in `conformance/` define a port. They assert results, steps and bytes, and each README
names its Rust runner.

## Decisions

| Topic | Decision | Effect |
| --- | --- | --- |
| Pointers | An offset from byte 0 of the arena. | A contained value crosses a wasm call without a change to its bytes. |
| Linking | Units are linked at whole interfaces, with no linker object. | An instance needs its implementations first, so there are no cycles. |
| Values | A value member of an imported interface replaces globals. | A template set reads and validates it once, at instantiate. |
| Working memory | An arena in every port. | One type and one limit. Go may use `unsafe` for its slots only if measurements prove that safe code is too slow. |
| Memories | A render reads values and arguments where they are. | No copy of an argument, and a list crosses to a host call in place. |
| Call contract | A call adds its result to `out` and returns the offset. The caller resets `out` before each call. | A call treats its output as a decode and a copy do, and the same way in every language. A render gives each call an arena of its own, and the move out of it costs about 0.9 µs per bench page. |
| Build | It takes decoded documents and does no I/O. | The host finds documents, and the build has no callback and no steps. |
| `.laze` files | One value, a compiled package or a program, and the header says which. | A set cannot be opened as a package, or a package as a set, and a compile's result is a file but for its header. |
| Sinks and sources | A param of a func, written and read while it runs. In wasm, an fd. | A render, a check and a codec stream, and a caller stops any of them by refusing a write. |
| Check | A func of the schema's program for each type with rules. | No walker in any port. A check nests on the machine's frames. |
| Library | `laze:lib` is interfaces, and each call keeps nothing. | A port binds each interface natively or to the core, and `liblaze.wasm` has the ABI of any guest. |
| Interfaces | Stored in `layout.json`, with a hash for each func. | A program without generated code can call by name. |
| Trusted types | A kind, `trusted`. `laze:html` declares `html`, `url` and `resourceUrl`. | Any package can declare its own, such as a SQL query. A wasm module that returns `html.html` is trusted with the page. |
| Wasm ABI | One `cabi_realloc` for each argument in memory, and a typed copy for a value that is not contained. A call borrows its arguments, and the caller frees its result. | Each guest has a func that reports its func hashes, and a host can keep a list in the guest for many calls. |
| Versions | A new enum or variant case is major. A rule's expression is minor. | Authors follow this. The tool does not yet check it. |
| Conversion | None yet. A hash difference fails at instantiate. | A host and a guest with a changed type are updated together. |
| Numbers | An integer that does not fit an imported func's param ends the render, and a float is rounded to it. | The error is at the call. |
| Generation | One run of `laze gen` writes a whole build. | Teams share packages, and each program generates its own code. |
