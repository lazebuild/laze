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

Host code, the machine or a wasm module runs a call, and the caller cannot tell which. The caller
gives a call its arena, which bounds the memory and the work of all that the call leads to.

The work splits in two:

- The **compiler** reads trusted sources once per build: package documents, which the host decodes,
  and the `*.tmpl` files of template sets. It selects versions, lays out and hashes types,
  lowers CEL to a program, checks templates and finds their HTML contexts, and computes func hashes.
  It writes `.laze` files and generated code. It is the Rust crate `laze` with its `compile`
  feature, and it does no I/O.
- The **runtime** reads `.laze` files in place and handles untrusted values per request. It decodes
  JSON into an arena, validates layouts, runs the check funcs of rules, renders template funcs,
  encodes JSON and calls wasm funcs. Each language has its own. A runtime parses only JSON.

| Principle | Consequence |
| --- | --- |
| Compile once, run natively | The core is one Rust crate. It parses CEL, regular expressions and templates. A runtime parses only JSON values. |
| One format | A `.laze` file is a laze arena. The runtime reads it through generated views, as it reads any value. |
| Types at run time | Every operation works from the layout in a file. Generated code is a typed layer over the same operations. |
| No I/O, no hidden memory | The caller gives the documents, each sink and source, and one arena, which is all the memory that an operation takes. |
| A bound before the work | An arena has a fixed size and a fixed count of steps before a request starts. |
| Compile may be slow, the runtime may not | Work moves to the compiler where it can. Resolving a build is allowed to take microseconds. A render is held to the speed of the release before it. |

## Values

An arena (`view::Arena`) is a byte array. A value is a type and an offset in it. A pointer is a `u32`
offset from byte 0, so an arena can be copied, stored or mapped without a change. Bytes 0 to 7 are
reserved (`RESERVED`), so offset 0 can mean null.

Sizes, alignments and field offsets are those of the Component Model Canonical ABI. Laze adds two
kinds. A box is a pointer to one value, for recursive types. A map is a list of entries in strictly
ascending key order, so lookups use binary search and equal maps have equal bytes.

An arena is a block of a fixed size, with values at its front and working state at its end (The
arena). Builders stage a list or map at the end, then copy it into the values.

Layout validation (`spec/layout.md` Validation) checks untrusted bytes once: bounds, alignment, no
shared regions, UTF-8, discriminants, key order, and a depth of at most 64 (`view::MAX_DEPTH`), or
63 for a schema document, which a `.laze` file holds inside its compiled schema. A
view also checks its bounds on each read. A string, list or value is less than 2^28 bytes
(`view::MAX_BYTES`).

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
instantiate(arena, unit, implementations) -> instance
instance.export(interface)                -> implementation
```

The output of the second is an input of the first. Host code, a template set and a wasm module
compose in one way, and no object holds a table of names. An implementation exists before an instance
uses it, so instances form an acyclic graph by construction.

Instantiating matches each import by package, compatibility line and interface name. It compares
the func hash of each member the unit uses, and keeps the member's index, so a call uses no names. A
missing interface, a missing func or a different hash fails there, before any call. The arena is
free again after it, because an instance keeps its own copy of the values that it reads.
`link::bind` does the same matching for a program that calls an implementation without a unit.

### The call contract

`call(arena, member, args)` runs a member of an implementation, with one `link::Arg` for each param:

| Arg | For |
| --- | --- |
| `Scalar` | a number, `bool`, `char`, enum or flags: 64 bits |
| `Text` | a `string` or a trusted type. The param's type says which. |
| `Bytes` | a `list` of `u8` without `len` |
| `Value` | any other type: a memory and an offset in it |
| `Sink` | a sink of `u8` or of a trusted type, where the func writes in order |
| `Values` | a sink of a data type, where the func writes one whole value at a time |
| `Source` | a source of `u8` or of a trusted type, which the func reads in order |

A sink or a source is only a param. The func writes and reads while it runs, and is done with both
when it returns. A write takes all its bytes or fails, so a caller stops a func by refusing one. The
call then fails with `refused`, whatever the func returns.

The func adds a result in memory to the arena of the call, and returns its offset. It works in the
same arena, and so does each func that it calls. Calls nest at most 32 deep. Code may drop only what
it added itself, so a func can't drop what the arena held before the call. If the func fails, what
it added is dropped.

The code of a sink or a source gets bytes or a value, and no arena. So a write changes nothing in the
arena of the code that writes, and no rule says whose a value is that a sink adds.

A value in memory is validated on its way in and on its way out, so both sides may read it without a
check. No value whose fields share memory passes, in a call or anywhere else. One rule keeps a
validation to one pass, and lets code change a value in place without a change to another field.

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

### The arena

Every operation takes one arena (`spec/interface.md` Arenas). It adds its result to the values at the
front, and works at the end: the operand stack, built values, the marks of a validation, the state of
a decode. When it returns, the end is free again. An arena is a block that the caller made, and it
never grows, so a warm operation allocates nothing.

The arena also holds the steps that are left. Memory alone does not bound a request, because a small
rule can loop for a very long time in a few bytes. A render may call host code that checks a value or
renders again, and the arena is the one thing that reaches all of it. So one count covers the
request, and nothing has to be handed on or added up. Every operation takes a step for each 8 bytes
that it reads or writes (`spec/interface.md` Steps).

One arena serves a request. The caller makes it once, and resets it after each request, which
empties it and gives the steps back. An operation that runs out of room fails `too_large`, which
says nothing about the input: the same run in a larger arena gives what every runtime gives.

### Set-up and run

Work is done in the first of three phases that knows enough to do it:

| Phase | Runs | Does | Works in |
| --- | --- | --- | --- |
| compile | once, for all languages | resolves the types, lays them out, and lowers rules and templates to programs | the compiler's memory |
| set-up | once in a process | loads packages, takes the rules of types from them, loads template sets, and instantiates them | the language's memory |
| run | for each request | decodes, validates, checks, renders, encodes and calls | an arena, and its steps |

Set-up may be slow and allocate, so that a run does neither. It reads the tables of a program once,
and a run finds each type, field and func by its index. What set-up makes never changes, so every
thread shares it. Packages are loaded once, and the rules of any type and any number of sets use that
one load.

An arena is for runs. What set-up makes is never in one, so a reset empties the arena and nothing
depends on what was there. Only an instantiate takes one, as scratch, because it calls host code for
the values of a set.

### Bounds

An untrusted value takes this path: decode JSON into the arena, which validates it, then run the
check of its type. A check is a func of the schema's program, for each type with rules of its own or
inside it. It runs the type's rules and calls the checks of the values inside it on the machine's own
frames, so there is no walker and nothing recurses on a native stack. A violation's path is the chain
of calls that reached it.

| Limit | Value | Set by |
| --- | --- | --- |
| Memory | the size of the arena: `too_large`. A short JSON text can decode to a much larger value. | caller |
| Steps | the steps of the arena: `cost_limit` | caller |
| Length of a JSON text that is read | less than 2^32 bytes. A source can refuse sooner. | specification |
| Length of an output | none. A sink can refuse. | caller |
| Length of a number in JSON | 2^14 bytes | specification |
| Depth of calls | 32: `too_large` | specification |
| Depth of a value | 64 | specification |
| String, list or wasm argument | less than 2^28 bytes | specification |
| Packages in a build, import height | 4,096 and 65 | specification |
| Params of the wasm signature of a func | 16 | specification |

Output goes to sinks. A check writes one violation at a time, and a sink gets at most 16 KiB of
bytes at a time. The caller can refuse any write, and the func fails there. For one file and value,
every port gives the same results and charges the same steps. No runtime recurses over its input, so
input cannot exhaust a native stack. Native calls nest only where calls of members do, at most 32
deep.

A JSON decode reads its source through a window in the arena, and an encode writes its sink through
one. Neither holds the text, so the arena need only have room for the value, whatever the length of
the text (`json-codec.md`).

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

The runtime side is three steps: load the set, instantiate it with its implementations, which reads
and validates each value once, and call the funcs of an export.

An `Export` is itself an `Implementation`, so one set links to another as host code does.

### Memory of a render

A render reads values where they are (`spec/program.md` Rendering a set): the values of the instance,
each argument in memory, and the results of its host calls. None is copied, and a list, map or object
that has the layout of a param passes to a host call in place.

A render works at the end of its arena, and gives each host call the same arena. A result goes to
the front, where the render reads it until it ends. Then the results are dropped. So whether a render
fits depends on the arena and the render, not on what ran before.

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

A guest is a core module for `wasm32-wasip1` (`spec/abi.md`). It needs no component support. A
func's declaration gives its core signature: a scalar is one wasm value, and a `string`, a trusted
type or a `list` of `u8` is a pointer and a length. Any other type is the pointer and length of an
arena with the value at byte 8, and a result in memory is the address of such a pair. A func has at
most 16 core params.

One call with an argument and a result in memory:

1. The host validates the argument, and copies the value alone into an empty arena.
2. The host calls `cabi_realloc` and copies the bytes into the guest with one `memcpy`.
3. The guest reads views over the bytes in place, and runs the func in an arena of its own, with the
   result at byte 8. A call borrows its arguments, and its result is the caller's until it frees it.
4. The host validates the result in the guest's memory, copies the value alone to the arena of the
   call, and frees the argument and the result with `cabi_realloc(ptr, len, 1, 0)`. A host may instead
   keep either in the guest, to pass to a later call.

The copies are by type, so no other value of an arena crosses. A guest gives the arena that its func
worked in as it is, with whatever else the func left there, so it makes no copy.

A sink or a source in wasm is an fd, one `i32`, which the host opens for the call. The guest writes
with `fd_write` and reads with `fd_read` of `wasi_snapshot_preview1`, so it uses the file API of its
own language. The laze host serves these two for its fds and passes every other fd to the wasm
runtime's WASI. Each value of a sink is written as an argument is, one after another.

A guest exports `laze:guest/info#funcs`, the func hash of each export and import. The host compares
them when it instantiates the guest. It needs no compiler, and a guest built before a func was added
still loads. A value member is a func without params. Calls on one instance run one at a time, and a
call that reaches an instance already in a call fails `busy`. Two guests never share memory, and the
host copies between them.

In Rust, `laze::wasm` holds what hosts and guests share, such as names, core signatures and the checks
of a pair and a region. `laze::wasm::guest` (feature `guest`) is a guest's runtime, and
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
| `json` | `decode` from a source, `decodePointer` of an error, and `encode` to a sink |

A func that names a type takes the schemas it needs as a param, and a `typeRef`: a place in the list
and the index of a type's node in its layout. No instance holds schemas, and each call keeps nothing after it
returns. A `linked` is a schema's `.laze` file as bytes and the places of the schemas it imports. A
call checks each file's header and trusts the rest, as a `.laze` file is trusted.

| Build | Is |
| --- | --- |
| `laze_lib::Lib` | the four interfaces in Rust, natively |
| `liblaze.wasm` | a guest of the world `runtime`: `values` and `json` |
| `liblazec.wasm` | a guest of the world `compiler`: all four |
| `liblaze.a`, `laze.h` | the same funcs in C, and template sets |

The C library is made for a runtime that keeps things, as Swift does. Schemas, the rules of a type, a
template set and an instance are loaded once, each a read-only handle that threads share. A handle
holds what it was made from, so a host frees them in any order. Host code implements an interface with one func, `call`, and an export of an
instance is such an implementation too.

A port binds each interface to its own code or to the module's export, never both, and binding both
fails `duplicate_interface`. A host trusts the module, so it does not validate a value the module
decoded again. The modules are for `wasm32-wasip1`, and with std they import `environ_get`,
`environ_sizes_get`, `clock_time_get` and `proc_exit` besides `fd_read` and `fd_write`, which a WASI
host provides.

## Language ports

A port implements a capability natively or takes it from the core, and never both.

| Capability | Rust | Go | TypeScript | Swift |
| --- | --- | --- | --- | --- |
| Build, compile, generate | native | core, `liblazec.wasm` | core, `liblazec.wasm` | core, C |
| Views, builders | native | native | native | native |
| Validation, rules, rendering | native | native | native | core, C |
| JSON decode | native | native | core, wasm | core, C |
| JSON encode | native | native | native | core, C |
| Wasm host and guest | native | native | none | none |

The suites in `conformance/` define a port. They assert results and steps, and each README names its
Rust runner.

## Decisions

| Topic | Decision | Effect |
| --- | --- | --- |
| Pointers | An offset from byte 0 of the arena. | An arena crosses a wasm call without a change to its bytes. |
| Linking | Units are linked at whole interfaces, with no linker object. | An instance needs its implementations first, so there are no cycles. |
| Values | A value member of an imported interface replaces globals. | A template set reads and validates it once, at instantiate. |
| Memory | One arena for each request: a fixed block with values at the front and working state at the end. | One size to choose. Nested calls need no memory of their own, and nothing moves. |
| Steps | Part of the arena. Text and values cost a step for each 8 bytes in every operation. | One count bounds all that a request runs, however its calls nest. |
| Shared memory | A value whose fields share memory is refused everywhere. | Validation takes one pass, and no operation has a rule of its own. |
| Reading | A render reads values and arguments where they are. | No copy of an argument, and a list crosses to a host call in place. |
| Call contract | A call adds its result to the arena and returns the offset. If it fails, all that it added is dropped. | A call treats its output as a decode and a copy do, and the same way in every language. |
| Code of a sink | It gets the bytes or the value, and no arena. | Only the innermost call changes an arena. What a call can't drop is the length that it started at. |
| Texts | The caller says the most bytes of a text, which the arena keeps free for it. | A text is one string at all times. It is copied once, to the front, and never grows. |
| Results | A result, and all that it points to, is among the values that its call added. | A caller that drops or keeps what a call added has the whole result. A func copies an argument that it returns. |
| Build | It takes decoded documents and does no I/O. | The host finds documents, and the build has no callback and no steps. |
| `.laze` files | One value, a compiled package or a program, and the header says which. | A set cannot be opened as a package, or a package as a set, and a compile's result is a file but for its header. |
| Sinks and sources | A param of a func, written and read while it runs. In wasm, an fd. | A render, a check and a JSON codec stream, and a caller stops any of them by refusing a write. |
| Check | A func of the schema's program for each type with rules. | No walker in any port. A check nests on the machine's frames. |
| Library | `laze:lib` is interfaces, and each call keeps nothing. | A port binds each interface natively or to the core, and `liblaze.wasm` has the ABI of any guest. |
| Interfaces | Stored in `layout.json`, with a hash for each func. | A program without generated code can call by name. |
| Trusted types | A kind, `trusted`. `laze:html` declares `html`, `url` and `resourceUrl`. | Any package can declare its own, such as a SQL query. A wasm module that returns `html.html` is trusted with the page. |
| Wasm ABI | One `cabi_realloc` for each argument in memory, and a typed copy in each direction. A call borrows its arguments, and the caller frees its result. | Each guest has a func that reports its func hashes, and a host can keep a list in the guest for many calls. |
| Versions | A new enum or variant case is major. A rule's expression is minor. | Authors follow this. The tool does not yet check it. |
| Conversion | None yet. A hash difference fails at instantiate. | A host and a guest with a changed type are updated together. |
| Numbers | An integer that does not fit an imported func's param ends the render, and a float is rounded to it. | The error is at the call. |
| Generation | One run of `laze gen` writes a whole build. | Teams share packages, and each program generates its own code. |
