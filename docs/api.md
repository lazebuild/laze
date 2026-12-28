# API

This document lists the public API of laze, in Rust, and of the ports in Go, TypeScript and Swift.
Part 1 is the inventory of each. Part 2 names each concept in every language, and Part 3 says why some
names differ. Part 4 has two rules every port follows: only allocation can fail, and one naming rule for
fields. Part 5 has the limits of a call and the errors at a limit. The appendix lists every generated
name.

Each name is marked **hand-written** or **generated**. A generated name comes from a file that
`laze gen` writes and marks `Code generated ... DO NOT EDIT`, or from a build script's
`include!` of one. A re-export (`pub use` in Rust) is marked as its source is.

The inventory was built from the code, not from other docs:

| Language | Source | Command |
| --- | --- | --- |
| Rust | rustdoc JSON, format 61 | `cargo +nightly rustdoc -p <crate> --lib -- -Z unstable-options --output-format json`, for `lazebuild`, `lazebuild-cli`, `laze-lib` and `laze-gencheck`, and again for `lazebuild` with `--features guest` |
| Go | `go doc -all` of each public package | |
| TypeScript | the exports of each entry point of `package.json` | |
| Swift | the `public` declarations of `Sources/Laze` | |

## Part 1: Inventory

### Rust

#### Crates

| Crate | Published | For |
| --- | --- | --- |
| `laze` | as `lazebuild` | Laze values: typed views over arena bytes, schemas, their rules, and templates. |
| `laze-cli` | as `lazebuild-cli` | The `laze` tool (`laze gen`, `laze check`, `laze compile`), and a library of what its commands do without argument parsing or file I/O. |
| `laze-lib` | no | The core as `liblaze.a` with the C ABI of `laze.h`, and as `liblaze.wasm` for hosts without a native compiler. |
| `laze-gencheck` | no | Test support: the views `templates/rust` generates for the test corpus, checked against `laze::schemas`, and of the package of a template set, linked to host code and to another set. |

`laze` needs no `std`. It has these features:

- `json`: the JSON codec.
- `cbor`: the CBOR codec. It needs `json`.
- `runtime`: `values` and `templates`'s run side. It needs `json`.
- `compile`: `schemas` and `templates`'s compiler. It needs `runtime` and `json`.
- `guest`: `wasm::guest`.

The default is `compile`, `runtime`, `json` and `cbor`.

#### `laze`

| Module | Feature | For | Hand-written names | Generated names |
| --- | --- | --- | --- | --- |
| `laze` | | The crate root: the linked schema and type every module shares, the limits of a check or a render and what it spent, the heap that memory comes from, and the macros and `hash_eq` that generated code expands to, which the docs hide. | const `COMPILED_HEADER`, `GLOBAL`, `PROGRAM_HEADER`, `RESERVED`; enum `Budget`, `LinkCode`; fn `hash_eq`; macro `view_enum`, `view_struct`; struct `Interface`, `Limits`, `LinkError`, `Linked`, `LoadError`, `Package`, `Schemas`, `Spent`, `Text`, `Type`; type `Heap` | |
| `laze::view` | | Typed values in an arena, read and written in place. A value is allocated, then a field is set to point at it (Part 4). | const `MAX_BYTES`, `MAX_DEPTH`; enum `Code`, `KeyKind`, `KeyRef`, `ValidateError`; fn `validate`; struct `Arena`, `Boxed`, `BoxedMut`, `Builder`, `Case`, `Error`, `Field`, `FixedList`, `FixedListMut`, `Item`, `Iter`, `List`, `ListMut`, `ListRef`, `ListWriter`, `Map`, `MapBuilder`, `MapMut`, `MapRef`, `Opt`, `OptMut`, `Pair`, `PairMut`, `Place`, `Ref`, `Slot`, `Str`, `StrMut`, `StrRef`, `View`, `Writer`, `Whole`; trait `Elem`, `ElemMut`, `Family`, `FamilyElem`, `Key`, `MapKey`, `Part`, `Pointer`, `Reads`, `Scalar`, `Stores`, `Typed`; type `HandleOf`, `MutOf`, `ViewOf` | |
| `laze::link` | | Calling the members of an interface (`spec/interface.md`): an implementation runs them, and `bind` finds them by name once. | const `MAX_HEIGHT`; enum `Arg`, `ArgKind`, `BindCode`, `CallError`, `Limit`; fn `args`, `bind`, `check_used`, `scalar`; struct `BindError`, `Bound`, `Call`, `Refused`; trait `Bits`, `Implementation`, `Sink`, `Source`, `Values` | |
| `laze::html` | | The package `laze:html`: its trusted types, the reports of an HTML render, and the escaping and sanitizing that make their values. | const `BUNDLE`, `NAME`, `PACKAGE`, `SCHEMA_HASH`, `TYPE_FILTER`, `TYPE_HTML`, `TYPE_REPORT`, `TYPE_RESOURCE_URL`, `TYPE_URL`; static `SCHEMAS`; struct `Html`, `HtmlMut`, `HtmlRef`, `ResourceUrl`, `ResourceUrlMut`, `ResourceUrlRef`, `Url`, `UrlMut`, `UrlRef` | |
| `laze::wasm` | | The wasm call ABI (`spec/abi.md`): the names and core signatures of funcs, and the bytes of arguments and results, shared by hosts and guests. | const `MAX_LEN`; enum `ValType`; fn `arg`, `export_name`, `field_name`, `lift`, `lower`, `module_name`, `pair`, `params`, `read_result`, `region`, `result`, `validate_contained` | |
| `laze::wasm::guest` | `guest` | A wasm guest's side of the call ABI, which generated exports and imports call. | const `MAX_BUFFERS`; fn `export`, `realloc`; struct `Import`, `Stderr`, `World` | |
| `laze::wasm::info` | | Views and interface code of `info.json`, the link info `laze:guest/info` of a guest. | | generated |
| `laze::formats` | | Views of laze's own formats: a schema document, its layout, a program, and a compiled schema's `.laze` file. | | |
| `laze::formats::bundle` | | Views of `bundle.json`, the value of a compiled schema's `.laze` file. `Compiled::open` checks a file's header and validates it. | | generated |
| `laze::formats::layout` | | Views of `layout.json`, the layout of a schema with each node's JSON names and options (`NodeJson`). | | 61 names, see the appendix |
| `laze::formats::meta` | | Views of `schema.json`, the schema of schemas. | | 202 names, see the appendix |
| `laze::formats::program` | | Views of `program.json`, a schema's or template set's compiled program. `Program::open` checks a program's `.laze` file's header and validates it. | | 90 names, see the appendix |
| `laze::json` | `json` | The JSON codec (`spec/json.md`). It reads a `laze::Type`'s layout and its JSON names and options in place and builds nothing. `decode` reads bytes in memory and `decode_from` a `link::Source`, to the same value or error. `encode` appends to bytes and `encode_to` writes a `link::Sink`, the same text. | enum `Code`; fn `decode`, `decode_from`, `decode_pointer`, `encode`, `encode_pointer`, `encode_to`; struct `Error` | |
| `laze::cbor` | `cbor` | The CBOR codec (`spec/cbor.md`), with the funcs of `laze::json`. They encode in `Form::Map`, for a reader that may not have the schema. `EncodeOptions` encodes in `Form::Array`, the smallest and the fastest, when both sides have it. A decode takes both. | enum `Code`, `Form`; fn `decode`, `decode_from`, `decode_pointer`, `encode`, `encode_pointer`, `encode_to`; struct `EncodeOptions`, `Error` | |
| `laze::values` | `runtime` | Checks a valid value against the rules of its type and of the values inside it, by running the check funcs of its schemas' programs. | enum `CheckError`; struct `Rules`, `Violation` | |
| `laze::templates` | `runtime` | The template language: compile (with `compile`), which writes each error and warning to a sink of diagnostics, load, link and render. | const `CHUNK`, `MAX_DEPTH`, `MAX_PARAMS`; enum `At`, `CompileError`, `InstanceError`, `Mode`, `RenderError`, `Severity`; fn `compile`; struct `Diagnostic`, `Error`, `Export`, `Func`, `Instance`, `Set` | |
| `laze::schemas` | `compile` | Schema documents (`spec/schema.md`): packages, the build that compiles them, and the compile of one against the schemas it uses. Each writes the error it finds to a sink of diagnostics. | const `LAYOUT_JSON`, `SCHEMA_JSON`, `SCHEMA_PACKAGE`; enum `Code`, `CompileError`; fn `build`, `compile`; struct `Built`, `Compiled`, `Error` | |

#### `laze-cli`

| Module | For | Hand-written names | Generated names |
| --- | --- | --- | --- |
| `laze_cli` | What the `laze` binary's commands do, without argument parsing or file I/O: checking and compiling a template set, and running a generator over each package of a build. | const `LIMITS`; static `BUILT_IN`; struct `File`, `Generated`, `Generator`, `TemplateSet` | |
| `laze_cli::generator` | Views of `generator.json`, the package `laze:generator` of what a generator reads and gives. | | 44 names, see the appendix |

The binary `laze` (from `src/main.rs`) has the commands `gen`, `check` and `compile`.

#### `laze-lib`

| Module | For | Hand-written names | Generated names |
| --- | --- | --- | --- |
| `laze_lib` | The interfaces of `laze:lib` run in the core, natively, and the built-in packages. | const `BUILT_IN`, `MAX_MESSAGE`; struct `Lib` | macro `export_compiler`, `export_runtime`, the worlds of `laze:lib`, which `src/wasm.rs` exports |
| `laze_lib::c` | The C ABI of `liblaze.a`, declared in `laze.h`: arenas, schemas, values, JSON, CBOR, rules and template sets, each loaded once and kept. | const `LAZE_BUSY`, `LAZE_CBOR_ARRAY`, `LAZE_CBOR_MAP`, `LAZE_COST_LIMIT`, `LAZE_FAILED`, `LAZE_HTML`, `LAZE_LIST_U8`, `LAZE_MEMORY_LIMIT`, `LAZE_OK`, `LAZE_REFUSED`, `LAZE_SCALAR`, `LAZE_SINK`, `LAZE_SOURCE`, `LAZE_STRING`, `LAZE_TEXT`, `LAZE_TOO_LARGE`, `LAZE_VALUE`, `LAZE_VALUES`; fn `laze_arena_alloc`, `laze_arena_bytes`, `laze_arena_clear`, `laze_arena_data`, `laze_arena_free`, `laze_arena_new`, `laze_arena_truncate`, `laze_build`, `laze_built_in`, `laze_cbor_decode`, `laze_cbor_decode_from`, `laze_cbor_encode`, `laze_cbor_encode_to`, `laze_check`, `laze_compile`, `laze_copy`, `laze_decode`, `laze_decode_from`, `laze_encode`, `laze_encode_to`, `laze_error_free`, `laze_export_implementation`, `laze_find`, `laze_find_interface`, `laze_free`, `laze_generate`, `laze_instance_export`, `laze_instance_free`, `laze_instance_new`, `laze_load`, `laze_render`, `laze_rules_free`, `laze_rules_new`, `laze_schemas_at`, `laze_schemas_free`, `laze_schemas_len`, `laze_set_exports`, `laze_set_free`, `laze_set_imports`, `laze_set_new`, `laze_validate`; struct `LazeArg`, `LazeBytes`, `LazeCall`, `LazeCborEncodeOptions`, `LazeError`, `LazeExport`, `LazeImplementation`, `LazeInstance`, `LazeInterfaceRef`, `LazeLimits`, `LazeLinked`, `LazePair`, `LazeRules`, `LazeSchemas`, `LazeSet`, `LazeSource`, `LazeSpent`, `LazeTypeRef`; type `LazeArena`, `LazeCallFn`, `LazeOnDiagnostic`, `LazeOnViolation`, `LazePut`, `LazeRead`, `LazeWrite` | |
| `laze_lib::api` | Views of `lib.json`, the package `laze:lib`: its records, interfaces and worlds. | | 113 names, see the appendix |

`liblaze.wasm` exports the world `runtime` and `liblazec.wasm` the world `compiler` of `laze:lib`
(`spec/abi.md` liblaze). A host calls them through the clients it generates for `laze:lib`.

| Interface | Funcs | `liblaze.wasm` | `liblazec.wasm` |
| --- | --- | --- | --- |
| `values` | `validate`, `check` | yes | yes |
| `json` | `decode`, `decodeFrom`, `encode`, `encodeTo` | yes | yes |
| `cbor` | `decode`, `decodeFrom`, `encode`, `encodeTo` | yes | |
| `schemas` | `build` | | yes |
| `templates` | `compile`, `generate` | | yes |

#### `laze-gencheck`

A test-support crate (`publish = false`) whose generated modules are the views of the test corpus,
not an API. Its names are listed by count.

| Module | For | Hand-written names | Generated names |
| --- | --- | --- | --- |
| `laze_gencheck` | The root: the corpus roots. | struct `Out`, `Root` | static `ROOTS` |
| `laze_gencheck::s0` to `s33`, each with `walk` | Views and walkers of each corpus schema. | | 827 view names and 853 walker names in all |
| `laze_gencheck::linked::{api, library, cycle, branch}` | Views of four schemas, all but the first with imports. | | 19, 24, 6 and 7 names |
| `laze_gencheck::catalog` | Views and interface code of `conformance/gen/catalog.json`. | | generated |
| `laze_gencheck::trusted` | A trusted type and interface code of `conformance/gen/trusted.json`. | | generated |

### Go

The module is `laze.build/laze`. Its public packages are:

| Package | For | Names |
| --- | --- | --- |
| `laze` | Typed values in an arena, read and written in place. Interfaces, implementations and calls. | const `ArgBox`, `ArgBytes`, `ArgList`, `ArgScalar`, `ArgSink`, `ArgSource`, `ArgText`, `ArgValue`, `ArgValues`, `CompiledHeader`, `CostLimit`, `KeyS16`, `KeyS32`, `KeyS64`, `KeyS8`, `KeyString`, `KeyU16`, `KeyU32`, `KeyU64`, `KeyU8`, `MaxHeight`, `MaxLimitBytes`, `MaxSize`, `MemoryLimit`, `ProgramHeader`, `Reserved`; var `ErrTooLarge`; func `Bind`, `Copy`, `CopyAt`, `Link`, `MakeArena`, `UntrustedLimits`, `Validate`; type `Arena`, `Arg`, `ArgKind`, `BindError`, `Bound`, `Builder`, `Call`, `CallError`, `Implementation`, `Interface`, `Key`, `Limit`, `Limits`, `Linked`, `List`, `Need`, `Spent`, `String`, `Type`, `ValidateError`, `Value`, `Values`, `ValuesFunc`, `View` |
| `lazeguest` | A wasm guest's side of the call ABI (`spec/abi.md`). | const `MaxBuffers`, `SchemaHash`; var `Compiled`, `InterfaceInfo`, `TypeFuncInfo`; func `BuildFuncInfoList`, `Export`, `ImplementInfo`, `NewFuncInfo`, `NewFuncInfoList`, `NewImport`, `NewInfoClient`, `Realloc`; type `FuncInfo`, `FuncInfoList`, `FuncInfoListBuilder`, `Import`, `Info`, `InfoClient`, `Uint8List32`, `World` |
| `lazehtml` | The trusted types of `laze:html`, and its reports. | const `FilterResourceComponent`, `FilterUrl`, `SchemaHash`; var `Compiled`, `TypeFilter`, `TypeHtml`, `TypeReport`, `TypeResourceUrl`, `TypeUrl`; func `EscapeHtml`, `NewReport`, `SanitizeUrl`, `TrustHtml`, `TrustHtmlRef`, `TrustResourceUrl`, `TrustResourceUrlRef`, `TrustUrl`, `TrustUrlRef`; type `Filter`, `Html`, `HtmlRef`, `Report`, `ResourceUrl`, `ResourceUrlRef`, `Url`, `UrlRef` |
| `lazejson` | The JSON codec. | func `Find`, `LineCol`; type `Codec`, `Encoder`, `Error` |
| `lazecbor` | The CBOR codec. | const `Array`, `Map`; type `Codec`, `Error`, `Form` |
| `lazeprogram` | Checking values against their `$rules`, and rendering template sets. | const `Chunk`, `MaxDepth`, `Version`; func `Instantiate`, `LoadSet`, `NewRules`; type `CheckError`, `CheckOptions`, `Export`, `Instance`, `LoadError`, `RenderError`, `RenderOptions`, `Rules`, `Set`, `Violation` |
| `lazeschema` | Building schema documents and compiling template sets, by `liblazec.wasm`. | const `HTML`, `Text`; func `Build`, `CompileSet`, `DocumentOf`, `Parse`; type `Diagnostic`, `Document`, `Error`, `Mode`, `SetError`, `Source` |
| `lazewasm` | A wasm host's side of the call ABI. It imports no engine. | const `F32`, `F64`, `FirstPort`, `I32`, `I64`, `MaxLen`; func `Arg`, `ExportName`, `FieldName`, `Lift`, `Lower`, `ModuleName`, `NewHost`, `Pair`, `Params`, `PutTotal`, `Region`, `Result`; type `Guest`, `Host`, `Ports`, `ValType` |
| `cmd/laze` | The `laze` tool in Go, on `liblazec.wasm`. | (a command) |

These are the methods of the hand-written types:

| Type | Methods |
| --- | --- |
| `laze.Arena` | `Build`, `Bytes`, `Len`, `New`, `NewBytes`, `NewList`, `NewString`, `Reset`, `Truncate` |
| `laze.ArgKind` | `String` |
| `laze.BindError` | `Error` |
| `laze.Builder` | `Append`, `Arena`, `Discard`, `Finish`, `FinishMap` |
| `laze.Call` | `Args`, `Run` |
| `laze.CallError` | `Error`, `Unwrap` |
| `laze.Interface` | `CheckArgs`, `Hash`, `Member`, `MemberName`, `MemberType`, `Members`, `Name`, `Package`, `ParamName`, `ParamType`, `Params` |
| `laze.Limit` | `Error` |
| `laze.Linked` | `Interface`, `LayoutHash`, `Lookup`, `Package` |
| `laze.List` | `Bytes`, `Index`, `Len`, `Offset`, `View` |
| `laze.String` | `Bytes`, `Compare`, `CompareString`, `Len`, `Offset`, `String` |
| `laze.Type` | `ArgKind`, `CheckScalar`, `Deref`, `Elem`, `Kind` |
| `laze.ValidateError` | `Error` |
| `laze.ValuesFunc` | `Put` |
| `laze.View` | `At`, `Bool`, `Clear`, `Deref`, `Elements`, `F32`, `F64`, `Fixed`, `InitOption`, `List`, `PutBool`, `PutBox`, `PutF32`, `PutF64`, `PutList`, `PutStr`, `PutU16`, `PutU32`, `PutU64`, `PutU8`, `Str`, `U16`, `U32`, `U64`, `U8` |
| `lazecbor.Codec` | `MarshalAppend`, `MarshalWrite`, `Unmarshal`, `UnmarshalRead` |
| `lazecbor.Error` | `Error` |
| `lazejson.Codec` | `MarshalAppend`, `MarshalWrite`, `Unmarshal`, `UnmarshalRead` |
| `lazejson.Encoder` | `Append`, `Len` |
| `lazejson.Error` | `Error` |
| `lazeprogram.CheckError` | `Error`, `Unwrap` |
| `lazeprogram.CheckOptions` | `Check` |
| `lazeprogram.Export` | `Call`, `Height`, `Interface`, `Render` |
| `lazeprogram.Instance` | `Export` |
| `lazeprogram.LoadError` | `Error` |
| `lazeprogram.RenderError` | `Error`, `Unwrap` |
| `lazeprogram.RenderOptions` | `Render` |
| `lazeprogram.Rules` | `Check` |
| `lazeprogram.Set` | `Imports` |
| `lazeprogram.Violation` | `AppendPath`, `Path` |
| `lazeschema.Diagnostic` | `String` |
| `lazeschema.Document` | `Package`, `Uses` |
| `lazeschema.Error` | `Error` |
| `lazeschema.SetError` | `Error` |
| `lazewasm.Host` | `Call`, `Export`, `Serve` |
| `lazewasm.Ports` | `Arg`, `Close`, `Open`, `Read`, `Refused`, `Write` |
| `lazewasm.ValType` | `String` |

`lazehtml` is generated, but for `EscapeHtml`, `SanitizeUrl` and the methods `Filter.Message` and
`Report.String`. The names of `lazeguest` with `Info` are generated. `templates/go` writes the code of a
package: its types, its interfaces, and their implementations and clients, for a template set's package
too. `templates/go-wasm` writes a guest's exports and imports.

### TypeScript

The package is `@lazebuild/laze`. Its `package.json` `exports` are:

| Entry point | For | Names |
| --- | --- | --- |
| `@lazebuild/laze` | Typed values in an arena, read and written in place. Interfaces, implementations and calls. What generated code uses. | value `Arena`, `BindError`, `Box`, `Call`, `CallError`, `Client`, `Entry`, `FixedList`, `Interface`, `Limits`, `List`, `ListBuilder`, `MAX_DEPTH`, `MAX_HEIGHT`, `MAX_LIMIT_BYTES`, `MAX_LIST_BYTES`, `MAX_SIZE`, `MapBuilder`, `MapView`, `Option`, `RESERVED`, `Str`, `Struct`, `TooLargeError`, `Trusted`, `ValidateError`, `View`, `argKind`, `at`, `bind`, `bool`, `box`, `caseOf`, `char`, `charOf`, `checkScalar`, `copy`, `copyAt`, `declared`, `decode`, `encode`, `enumOf`, `f32`, `f64`, `fixed`, `flagsOf`, `fromBase64`, `implement`, `lazy`, `link`, `list`, `map`, `option`, `reader`, `returns`, `s16`, `s32`, `s64`, `s8`, `scalarValue`, `string`, `u16`, `u32`, `u64`, `u8`, `validate`, `writer`; type `Arg`, `ArgKind`, `As`, `Bound`, `BoxType`, `Char`, `DeclaredType`, `EntryType`, `EnumType`, `F32`, `F64`, `Field`, `FlagsType`, `Handle`, `Implementation`, `Limit`, `Linked`, `LinkedType`, `ListType`, `MapType`, `Member`, `Need`, `Param`, `Read`, `S16`, `S32`, `S64`, `S8`, `Scalar`, `Sink`, `Source`, `Spent`, `Type`, `U16`, `U32`, `U64`, `U8`, `Value`, `Values`, `Write` |
| `@lazebuild/laze/json` | The JSON codec. Decoding runs in `liblaze.wasm`. | value `Decoder`, `JsonError`, `encode`, `encodeTo`, `find`, `lineCol` |
| `@lazebuild/laze/cbor` | The CBOR codec. Decoding runs in `liblaze.wasm`. | value `CborError`, `Decoder`, `encode`, `encodeTo`; type `EncodeOptions`, `Form` |
| `@lazebuild/laze/program` | Checking values against their `$rules`, and rendering template sets. | value `CHUNK`, `Check`, `CheckError`, `Export`, `Instance`, `LoadError`, `RenderError`, `Rules`, `TemplateSet`, `instantiate`; type `Violation` |
| `@lazebuild/laze/html` | The trusted types of `laze:html`, and its reports. | value `Filter`, `Html`, `HtmlRef`, `Report`, `ResourceUrl`, `ResourceUrlRef`, `Url`, `UrlRef`, `compiled`, `escapeHtml`, `formatReport`, `sanitizeUrl` |
| `@lazebuild/laze/schema` | Building schema documents and compiling template sets, by `liblazec.wasm`. | value `Compiler`, `Document`, `SchemaError`, `SetError`, `documentOf`, `formatDiagnostic`; type `CompiledSet`, `Diagnostic`, `Mode`, `Source` |
| `@lazebuild/laze/liblaze.wasm`, `liblazec.wasm` | The core, for a host that compiles wasm itself. | |

`templates/ts` writes the code of a package.

### Swift

The package is `laze-swift`, with one module, `Laze`. The core runs in `liblaze.a`: JSON, CBOR, validation,
copies, rules, template sets and the compiler. Views, builders and the code of interfaces are Swift. A name that
starts with `_` is for generated code.

| Kind | Names |
| --- | --- |
| class | `Arena`, `Call`, `Instance`, `Linked`, `Rules`, `TemplateSet` |
| struct | `ArenaList`, `ArenaMap`, `ArenaString`, `BindError`, `Bound`, `Box`, `BuildError`, `CBOREncodeOptions`, `CodecError`, `Diagnostic`, `Export`, `FixedList`, `Interface`, `Limits`, `LinkedType`, `LoadError`, `Need`, `Option`, `RawView`, `RenderError`, `SchemaDocument`, `SetError`, `Spent`, `TemplateSource`, `TooLargeError`, `ValidationError`, `Value`, `Violation` |
| enum | `Argument`, `CBORForm`, `CallError`, `CheckError`, `Html`, `InstantiateError`, `Limit`, `Mode` |
| protocol | `Assignable`, `BoxHandle`, `EnumScalar`, `FlagsScalar`, `Implementation`, `Inline`, `IntegerScalar`, `ListHandle`, `MapKey`, `Scalar`, `Storable`, `Trusted`, `Typed`, `Wrapper` |
| typealias | `Sink`, `Source`, `ValueSink` |
| func | `bind`, `build`, `compile` |

`Html.swift` is generated. `templates/swift` writes the code of a package.
## Part 2: One concept, four languages

| Concept | Rust | Go | TypeScript | Swift |
| --- | --- | --- | --- | --- |
| Arena | `view::Arena` | `laze.Arena` | `Arena` | `Arena` |
| Reserved bytes at the start of an arena | `laze::RESERVED` | `laze.Reserved` | `RESERVED` | `Arena.reserved` |
| Allocate a value, a string, a list | `a.alloc`, `alloc_str`, `alloc_list` | `NewX(a)`, `a.NewString`, `NewXList(a, n)` | `a.new(X)`, `newString`, `newList` | `X(in: a)`, `ArenaString(_:in:)`, `ArenaList(count:in:)` |
| Build a list or map of a length not known yet | `a.build`, `a.build_map` | `BuildXList(a)`, `BuildXMap(a)` | `a.buildList`, `a.buildMap` | `ArenaList.Builder(in:)`, `ArenaMap.Builder(in:)` |
| An allocation without room | `view::Error` | `laze.ErrTooLarge` | `TooLargeError` | `TooLargeError` |
| A compiled package | `Package` | `*laze.Linked` | `Linked` | `Linked` |
| A type of a package | `Type` | `laze.Type` | `LinkedType` | `LinkedType` |
| A value and its type | the view of a generated type, or a `Type` and a `View` | `laze.Value` | `Value` | `Value` |
| A generated package | `PACKAGE` | `Compiled` | `compiled` | `compiled` |
| A generated package's types | `TYPE_X` | `TypeX` | the class `X` | `xType` |
| Validate a value | `Type::validate`, `Arena::validate` | `laze.Validate` | `validate` | `Value.validate(work:)` |
| Copy a value | `Arena::copy` | `laze.Copy`, `laze.CopyAt` | `copy`, `copyAt` | `Value.copy(to:)` |
| A value that is not valid | `view::Error` | `laze.ValidateError` | `ValidateError` | `ValidationError` |
| Build a package from documents | `schemas::build` | `lazeschema.Build` | `Compiler.build` | `build(_:with:)` |
| Why a build failed | `schemas::Error` | `lazeschema.Error` | `SchemaError` | `BuildError` |
| Load rules | `Rules::new` | `lazeprogram.NewRules` | `new Rules` | `Rules(_:)` |
| Check a value | `Rules::check`, to a closure | `Rules.Check`, an iterator | `Rules.check`, an iterable `Check` | `Rules.check`, to a closure |
| A broken rule | `values::Violation` | `lazeprogram.Violation` | `Violation` | `Violation` |
| What a run spent | the `Spent` that it returns | `Spent` of the options | `spent` of the `Check`, and the result of `render` | the `Spent` that a check returns, and `spent` of the `Call` |
| Limits of a run | `Budget`, `Limits` | `*laze.Limits`, nil for the default | `Limits`, or undefined | `Limits?` |
| Decode and encode JSON | `json::decode`, `decode_from`, `encode`, `encode_to` | `Codec.Unmarshal`, `UnmarshalRead`, `MarshalAppend`, `MarshalWrite` | `Decoder.decode`, `decodeFrom`, `encode`, `encodeTo` | `Value(json:as:in:)`, `Value(json:as:in:work:)`, `Value.json(work:)`, `json(to:work:)` |
| JSON error | `json::Error` | `lazejson.Error` | `JsonError` | `CodecError` |
| Decode and encode CBOR | `cbor::decode`, `decode_from`, `encode`, `encode_to` | `Codec.Unmarshal`, `UnmarshalRead`, `MarshalAppend`, `MarshalWrite` of `lazecbor` | `Decoder.decode`, `decodeFrom`, `encode`, `encodeTo` of `@lazebuild/laze/cbor` | `Value(cbor:as:in:)`, `Value(cbor:as:in:work:)`, `Value.cbor(options:work:)`, `cbor(to:options:work:)` |
| How an encode writes CBOR | `cbor::EncodeOptions`, `Form` | `Form` of the `lazecbor.Codec` | `EncodeOptions`, `Form` | `CBOREncodeOptions`, `CBORForm` |
| CBOR error | `cbor::Error` | `lazecbor.Error` | `CborError` | `CodecError` |
| Compile a template set | `templates::compile` | `lazeschema.CompileSet` | `Compiler.compileSet` | `compile(_:as:for:)` |
| A loaded template set | `templates::Set` | `lazeprogram.Set`, by `LoadSet` | `TemplateSet` | `TemplateSet` |
| Link a set to the code it imports | `Instance::new` | `lazeprogram.Instantiate` | `instantiate` | `TemplateSet.instantiate` |
| An interface that an instance exports | `templates::Export` | `lazeprogram.Export` | `Export` | `Export` |
| Render with generated code | `XClient` over the export | `XClient` over the export | `XClient` over the export | `XClient` over the export |
| Render by a func's index | `Export::render` | `Export.Render` | `Export.render` | `Export.render` |
| Code that runs an interface | `link::Implementation` | `laze.Implementation` | `Implementation` | `Implementation` |
| Host code of a generated interface | `implement_x` of a trait `X` | `ImplementX` of an interface `X` | `implementX` of an interface `X` | `XImplementation` of a protocol `X` |
| A call | `link::Call` | `laze.Call` | `Call` | `Call` |
| Where a run writes | `link::Sink`, `link::Values` | `io.Writer`, `laze.Values` | `Sink`, `Values` | `Sink`, `ValueSink` |
| Trusted text | `Html::known_to_satisfy_contract` | `lazehtml.TrustHtml` | `Html` | `Html` |
| Text made safe | `HtmlRef::escape`, `UrlRef::sanitize` | `lazehtml.EscapeHtml`, `lazehtml.SanitizeUrl` | `escapeHtml`, `sanitizeUrl` | `Html(escaping:in:)`, `Url(sanitizing:in:)` |
| Guest side of the call ABI | `wasm::guest` | `lazeguest` | | |
| Host side of the call ABI | `wasm` | `lazewasm` | | |
| The core where the language has no compiler | the crate itself | `liblazec.wasm`, as Go code | `liblaze.wasm`, `liblazec.wasm` | `liblaze.a` |

## Part 3: Rules, and why some names differ

| Rule | Meaning here |
| --- | --- |
| One way | A thing a caller does has one public entry point. |
| One place | A type is defined in the package or module a caller imports it from. No alias or `pub use` gives a second path to it. The one exception in Rust is `Code` and `Error`, which `laze::json` and `laze::cbor` share. |
| Same nouns and verbs | A concept has one name in every language, spelled as each language spells it. A name means one thing. |
| Public only for callers | A name that only another package of the same library uses is internal. |

These names differ on purpose:

| Concept | Why |
| --- | --- |
| JSON verbs | Rust and TypeScript use the spec's verbs, `decode` and `encode`. Go follows `encoding/json`. A conversion in Swift is an initializer, and its reverse a method of the value. |
| Check result | Each language has its own form for results that a caller may stop early: a closure in Rust and Swift, an iterator in Go and TypeScript. |
| A map view | `MapView` in TypeScript, where `Map` is a global. |
| A string, a list, a map and a document | `ArenaString`, `ArenaList`, `ArenaMap` and `SchemaDocument` in Swift. A file that imports SwiftUI and MapKit has a `Text`, `List` and `Map` already, and Swift cannot rename what it imports. |
| The `laze` tool | Rust and Go each have one, so a Go user needs no Rust toolchain. |

## Part 4: Writing values and naming fields

These two rules hold in Rust and in every port.

### Only allocation can fail

A value is written in two steps (`spec/layout.md` Writing):

1. Allocate what a field will point to: a value, a string, a list or a map, or a list or map that a
   builder finishes.
2. Set the field to point at it.

Allocating is the only step that can fail, and it fails at the call, with `too_large` when the
arena has no room. Setting a field writes bytes already allocated, so it can't fail.

```rust
let book = a.alloc::<Book>()?;
let title = a.alloc_str("Dune")?;
let tags = a.alloc_strs(&["new", "sale"])?;
let mut b = a.at(book);
b.set_title(title);
b.set_tags(tags);
b.set_price(9);
```

The same pattern covers lists, maps and nested values. A list's elements are allocated with it,
and each element is set like a field. A builder's `finish` is an allocation, and its list is set
like any other.

```rust
let mut t = a.build::<Str>();
for s in ["a", "b"] {
    let s = t.arena().alloc_str(s)?;
    t.push()?.set(s);
}
let tags = t.finish()?;
a.at(book).set_tags(tags);
```

Reasons:

- **One place to handle an error.** The call that ran out of room fails. An arena has no full state
  to check after building, and a value is never left with a write dropped.
- **No hidden allocation.** Each allocation is a call the caller writes, so it is explicit and its
  error is in the caller's hands.
- **Sharing.** A handle may be set in two fields, and they then share what it points to. A write
  through one is seen through the other. This is how a value is built in memory, and it costs
  nothing. Validation still fails a value that shares with `overlap`, so canonical bytes and the
  values that cross a call never share. `wasm::lower` copies a value that shares, which un-shares
  it, and a host's result in a template render must not share.

A handle (`Ref`, `StrRef`, `ListRef`, `MapRef`) is the offset of what was allocated, and the
arena that allocated it. Setting a field to a handle of another arena is a programmer error, and it
panics. Running out of room is not, and it returns an error:

| Language | Allocation error | Handle of another arena |
| --- | --- | --- |
| Rust | `Result<_, view::Error>`, passed on with `?` | panics. Each arena takes an id from a global counter when it is made, cleared or cloned, and a handle carries it. Setters, `get` and `at` assert it. |
| Go | `(T, error)` | panics. A handle holds the `*Arena`, and a setter compares the pointers. |
| TypeScript | throws | throws. A handle holds its `Arena`, and a setter compares the objects. |
| Swift | `throws` | traps. A handle holds its `Arena` reference, and a setter compares with `===`. |

### One naming rule for fields

A field `x` of a schema has one read and one write in each language. A read returns the field's
value or its read view. A write sets a field that holds a value or a pointer, and a field stored
inline is written through its write view, which the read of the write view returns.

| Language | Read | Write | Inline field on a write view |
| --- | --- | --- | --- |
| Rust | `x()` | `set_x(v)` | `x()` |
| Go | `X()` | `SetX(v)` | `X()` |
| TypeScript | `x` | `x = v` | `x` |
| Swift | `x` | `x = v` | `x` |

The rule makes a clash impossible, rather than detected. A clash could come from three places,
and each is closed:

- **A write against a read.** In Rust and Go, the setter of `x` is `set_x` (`SetX`), the read of a
  field `setX`. So a read whose first word is `set` takes a trailing `_`: `set_x_()` in Rust,
  `SetX_()` in Go. Schema names have no `_` (`spec/schema.md` Names), so a name with `_` added is
  never another field's read. No schema rule bans names that start with `set`. TypeScript and
  Swift write by assignment, so they have no setter name to clash with.
- **A keyword.** Rust adds `_` after a keyword (`type_`, `self_`), and `_` before a tuple index
  (`_0`). Go's keywords are lowercase, and exported names are not. Go names a tuple index
  `Item0()`, `SetItem0(v)`. TypeScript allows a keyword as a property. Swift writes a keyword in
  backticks (`` x.`self` ``).
- **A checked method.** `go vet` checks the signature of `ReadByte`, `ReadRune`, `UnreadByte`,
  `UnreadRune`, `WriteByte`, `GobDecode` and `GobEncode`, so a Go read of a field of one of those
  names takes the trailing `_` too: `ReadByte_()`. Its write stays `SetReadByte(v)`.
- **A runtime name.** A generated type has no method or property of its own beside its fields,
  except where no field can be: a variant's `case` and a result's `get` in Rust, whose types have
  cases and no fields, and Go's `VALUE()` and a variant's `CASE()`, spelled as no field's read can
  be. The view a type wraps is a name no schema name can spell:

| Language | The type's view | Why no field can clash |
| --- | --- | --- |
| Rust | the tuple field `.0` | a method is never `0` |
| Go | the field `VIEW` | a name has no two uppercase letters in a row, so no read is `VIEW`, `VALUE` or `CASE` |
| TypeScript | `$` and a name (`$view`) | a name never starts with `$` |
| Swift | `_` and a name (`_view`) | a name starts with a lowercase letter |

Reasons:

- **Reads read as the field.** `book.title()` and `book.Title()` are the idiom in Rust and Go:
  the Rust API guidelines and Effective Go both drop `get`. TypeScript and Swift read and write a
  property.
- **One rule, not a list.** A list of reserved names would grow with the runtime, and every
  addition would break a schema somewhere. A spelling no schema name can make never breaks one.
- **A trailing `_`, not a prefix or `r#`.** It is the one escape for keywords and for `set`, and a
  reader sees the field's name first. Rust's `r#type` was rejected because it can't spell `self`,
  and a second escape would be two ways.

### Go: how a generated type holds its view

A generated Go struct is `struct{ VIEW laze.View }`, 16 bytes: the arena and an offset.

```go
type Customer struct{ VIEW laze.View }

func (x Customer) VALUE() laze.Value          { ... }
func (x Customer) Name() laze.String          { return x.VIEW.Str(0) }
func (x Customer) SetName(v laze.String)      { x.VIEW.PutStr(0, v) }
func (x Customer) Orders() OrderList          { return OrderList{L: x.VIEW.List(8)} }
func (x Customer) SetOrders(v OrderList)      { x.VIEW.PutList(8, v.L) }
```

`VALUE()` gives the value with its type, which `laze.Validate`, `laze.Copy`, `lazejson` and
`lazeprogram` take. A value of another package's type is made with `other.Customer{VIEW: v}`.

A pointer field's read returns a handle and its write takes one: `laze.String`, or a generated
`XList`, `XMap` (`struct{ L laze.List }`) or `XBox` (`struct{ VIEW laze.View }`, a view of the
boxed value). A struct, option or fixed list inside a value is a view, written through its read,
and has no write of its own.

Rejected:

| Alternative | Why not |
| --- | --- |
| an exported field `V` | clashes with a field `v`'s read `V()` |
| an exported method `Value()` | clashes with a field `value`'s read `Value()` |
| an embedded `laze.VALUE` holding the type and the view | 32 bytes for every view, where the type is a constant the method can give |
| a type parameter, `laze.Of[CustomerFields]` | methods of a generic type can't differ per instance, so the fields need a second type, and every name reads `laze.Of[...]` |
| a field `View_` | a trailing `_` is the escape for a field's read, so it would read as one. Go names don't take `_` either |

## Part 5: Calls and limits

These rules hold in Rust and in every port, and the names differ only as the languages do.

1. **A call needs only an arena.** Its limits are those for untrusted values (`spec/template.md`
   Limits) unless the caller sets others.
2. **A call never changes its limits.** It reports what it spent beside them, so a caller uses one
   call again and each use has all of the limits. A template set gives each call it makes the steps and
   bytes it has left, and pays what that call spent.
3. **One type says which limit stopped a run.** A check, a render and a call each have an error of
   their own, with its own place, and each holds that type.
4. **The generated client is the way to render.** A dynamic render by a func's name or index is for a
   caller without generated code.
5. **The caller resets the arena before each call.** A call adds its result to the arena, and never
   resets it (`spec/interface.md` Arenas).

| | Rust | Go | TypeScript | Swift |
| --- | --- | --- | --- | --- |
| A call | `Call::new(&mut out)` | `&laze.Call{Out: &out}` | `new Call(out)` | `Call(out: out)` |
| Its limits, by default | `limits: Budget::Untrusted` | `Limits: nil` | `limits` undefined | `limits` nil |
| Its limits, set | `limits: Budget::Fixed(l)` | `Limits: &l` | `limits = l` | `limits = l` |
| What it spent | `spent: Spent` | `Spent Spent` | `spent` | `spent` |
| Reset its arena, before each call | `out.clear()` | `out.Reset()` | `out.reset()` | `out.clear()` |
| Run a member by its index, as a client does | `run(x, member, args)` | `Run(ctx, x, member, args)` | `run(x, member, args)` | `run(x, member, args)` |
| Limits for `n` bytes of values | `Limits::untrusted(n)` | `laze.UntrustedLimits(n)` | `Limits.untrusted(n)` | `Limits.untrusted(n)` |
| Which limit | `link::Limit` | `laze.Limit`, which `errors.As` finds | `limit` of the error | `Limit` |
| The errors that hold it | `CheckError`, `RenderError`, `CallError` | `*CheckError`, `*RenderError`, `*laze.CallError` | `CheckError`, `RenderError`, `CallError` | `CheckError`, `RenderError`, `CallError` |

## Appendix: generated names

Every name below is generated. The lists come from rustdoc JSON. The ports keep the views of `schema.json`, `layout.json` and `program.json` internal, and the views of `html.json` that they publish are in Part 1.

### `laze::formats::layout`

| Kind | Generated names |
| --- | --- |
| const (22) | `BUNDLE`, `PACKAGE`, `SCHEMA_HASH`, `TYPE_ALPHABET`, `TYPE_INTERFACE_DECL`, `TYPE_LAYOUT`, `TYPE_MEMBER`, `TYPE_MEMBER_KIND`, `TYPE_MEMBER_PARAM`, `TYPE_NODE`, `TYPE_NODE_BASE`, `TYPE_NODE_CHECK`, `TYPE_NODE_ELEM`, `TYPE_NODE_FIELD`, `TYPE_NODE_IMPORT`, `TYPE_NODE_JSON`, `TYPE_NODE_KIND`, `TYPE_NODE_RECORD`, `TYPE_NODE_SHAPE`, `TYPE_NODE_VARIANT`, `TYPE_WORLD_DECL`, `TYPE_WORLD_ENTRY` |
| enum (5) | `Alphabet`, `MemberKind`, `NodeBaseCase`, `NodeKind`, `NodeShapeCase` |
| static (1) | `SCHEMAS` |
| struct (32) | `InterfaceDecl`, `InterfaceDeclMut`, `Layout`, `LayoutMut`, `Member`, `MemberMut`, `MemberParam`, `MemberParamMut`, `Node`, `NodeBase`, `NodeBaseMut`, `NodeCheck`, `NodeCheckMut`, `NodeElem`, `NodeElemMut`, `NodeField`, `NodeFieldMut`, `NodeImport`, `NodeImportMut`, `NodeJson`, `NodeJsonMut`, `NodeMut`, `NodeRecord`, `NodeRecordMut`, `NodeShape`, `NodeShapeMut`, `NodeVariant`, `NodeVariantMut`, `WorldDecl`, `WorldDeclMut`, `WorldEntry`, `WorldEntryMut` |
| type alias (19) | `AlphabetRef`, `InterfaceDeclRef`, `LayoutRef`, `MemberKindRef`, `MemberParamRef`, `MemberRef`, `NodeBaseRef`, `NodeCheckRef`, `NodeElemRef`, `NodeFieldRef`, `NodeImportRef`, `NodeJsonRef`, `NodeKindRef`, `NodeRecordRef`, `NodeRef`, `NodeShapeRef`, `NodeVariantRef`, `WorldDeclRef`, `WorldEntryRef` |

### `laze::formats::meta`

| Kind | Generated names |
| --- | --- |
| const (59) | `BUNDLE`, `PACKAGE`, `SCHEMA_HASH`, `TYPE_BASE64`, `TYPE_DATA_TYPE`, `TYPE_DECLARATIONS`, `TYPE_DECL_NAME`, `TYPE_DECL_TYPE`, `TYPE_DOC`, `TYPE_ENUM_TYPE`, `TYPE_FIELD_JSON`, `TYPE_FLAGS_TYPE`, `TYPE_FUNC_PARAM`, `TYPE_FUNC_PARAMS`, `TYPE_FUNC_TYPE`, `TYPE_INLINE_RULE`, `TYPE_INTERFACE_MEMBER`, `TYPE_INTERFACE_MEMBERS`, `TYPE_INTERFACE_TYPE`, `TYPE_JSON_FIELD_NAME`, `TYPE_JSON_NAME`, `TYPE_KIND`, `TYPE_LIST_JSON`, `TYPE_LIST_TYPE`, `TYPE_MAP_TYPE`, `TYPE_MEMBER_TYPE`, `TYPE_NAME`, `TYPE_NAME_LIST`, `TYPE_OF_TYPE`, `TYPE_OVERLOAD`, `TYPE_OVERLOADS`, `TYPE_PACKAGE`, `TYPE_PARAM_KIND`, `TYPE_PARAM_NAME`, `TYPE_RECORD_FIELD`, `TYPE_RECORD_FIELDS`, `TYPE_RECORD_TYPE`, `TYPE_REFERENCE`, `TYPE_REFERENCE_NAME`, `TYPE_RESULT_TYPE`, `TYPE_RULE_ENTRY`, `TYPE_RULE_KINDS`, `TYPE_RULE_LIST`, `TYPE_RULE_PARAM`, `TYPE_RULE_PARAMS`, `TYPE_RULE_TYPE`, `TYPE_SCALAR`, `TYPE_SCHEMA`, `TYPE_TRUSTED_TYPE`, `TYPE_TUPLE_TYPE`, `TYPE_TYPE`, `TYPE_USES`, `TYPE_VALUE_TYPE`, `TYPE_VARIANT_CASE`, `TYPE_VARIANT_CASES`, `TYPE_VARIANT_JSON`, `TYPE_VARIANT_TYPE`, `TYPE_WORLD_NAMES`, `TYPE_WORLD_TYPE` |
| enum (5) | `Base64`, `Kind`, `ParamKind`, `RuleEntryCase`, `TypeCase` |
| static (1) | `SCHEMAS` |
| struct (58) | `EnumType`, `EnumTypeMut`, `FieldJson`, `FieldJsonMut`, `FlagsType`, `FlagsTypeMut`, `FuncParam`, `FuncParamMut`, `FuncType`, `FuncTypeMut`, `InlineRule`, `InlineRuleMut`, `InterfaceMember`, `InterfaceMemberMut`, `InterfaceType`, `InterfaceTypeMut`, `ListJson`, `ListJsonMut`, `ListType`, `ListTypeMut`, `MapType`, `MapTypeMut`, `OfType`, `OfTypeMut`, `Overload`, `OverloadMut`, `RecordField`, `RecordFieldMut`, `RecordType`, `RecordTypeMut`, `Reference`, `ReferenceMut`, `ResultType`, `ResultTypeMut`, `RuleEntry`, `RuleEntryMut`, `RuleParam`, `RuleParamMut`, `RuleType`, `RuleTypeMut`, `Scalar`, `ScalarMut`, `Schema`, `SchemaMut`, `TrustedType`, `TrustedTypeMut`, `TupleType`, `TupleTypeMut`, `Type`, `TypeMut`, `VariantCase`, `VariantCaseMut`, `VariantJson`, `VariantJsonMut`, `VariantType`, `VariantTypeMut`, `WorldType`, `WorldTypeMut` |
| type alias (80) | `Base64Ref`, `DataType`, `DataTypeRef`, `DeclName`, `DeclNameRef`, `DeclType`, `DeclTypeRef`, `Declarations`, `DeclarationsRef`, `Doc`, `DocRef`, `EnumTypeRef`, `FieldJsonRef`, `FlagsTypeRef`, `FuncParamRef`, `FuncParams`, `FuncParamsRef`, `FuncTypeRef`, `InlineRuleRef`, `InterfaceMemberRef`, `InterfaceMembers`, `InterfaceMembersRef`, `InterfaceTypeRef`, `JsonFieldName`, `JsonFieldNameRef`, `JsonName`, `JsonNameRef`, `KindRef`, `ListJsonRef`, `ListTypeRef`, `MapTypeRef`, `MemberType`, `MemberTypeRef`, `Name`, `NameList`, `NameListRef`, `NameRef`, `OfTypeRef`, `OverloadRef`, `Overloads`, `OverloadsRef`, `Package`, `PackageRef`, `ParamKindRef`, `ParamName`, `ParamNameRef`, `RecordFieldRef`, `RecordFields`, `RecordFieldsRef`, `RecordTypeRef`, `ReferenceName`, `ReferenceNameRef`, `ReferenceRef`, `ResultTypeRef`, `RuleEntryRef`, `RuleKinds`, `RuleKindsRef`, `RuleList`, `RuleListRef`, `RuleParamRef`, `RuleParams`, `RuleParamsRef`, `RuleTypeRef`, `ScalarRef`, `SchemaRef`, `TrustedTypeRef`, `TupleTypeRef`, `TypeRef`, `Uses`, `UsesRef`, `ValueType`, `ValueTypeRef`, `VariantCaseRef`, `VariantCases`, `VariantCasesRef`, `VariantJsonRef`, `VariantTypeRef`, `WorldNames`, `WorldNamesRef`, `WorldTypeRef` |

### `laze::formats::program`

| Kind | Generated names |
| --- | --- |
| const (26) | `BUNDLE`, `PACKAGE`, `SCHEMA_HASH`, `TYPE_BUILTIN`, `TYPE_CEL`, `TYPE_CEL_MAP`, `TYPE_CEL_OBJECT`, `TYPE_CONSTANT`, `TYPE_ERROR`, `TYPE_ESCAPER`, `TYPE_EXPORT`, `TYPE_FUNCTION`, `TYPE_HOST`, `TYPE_IMPORT`, `TYPE_LOAD`, `TYPE_NODE`, `TYPE_NODE_RULE`, `TYPE_OPCODE`, `TYPE_PARAM`, `TYPE_PROGRAM`, `TYPE_REGEX`, `TYPE_SELECT`, `TYPE_SIZES`, `TYPE_SOURCE`, `TYPE_TYPE_REF`, `TYPE_VALUE` |
| enum (7) | `Builtin`, `CelCase`, `ConstantCase`, `Error`, `Escaper`, `Load`, `Opcode` |
| static (1) | `SCHEMAS` |
| struct (36) | `Cel`, `CelMap`, `CelMapMut`, `CelMut`, `CelObject`, `CelObjectMut`, `Constant`, `ConstantMut`, `Export`, `ExportMut`, `Function`, `FunctionMut`, `Host`, `HostMut`, `Import`, `ImportMut`, `Node`, `NodeMut`, `NodeRule`, `NodeRuleMut`, `Param`, `ParamMut`, `Program`, `ProgramMut`, `Regex`, `RegexMut`, `Select`, `SelectMut`, `Sizes`, `SizesMut`, `Source`, `SourceMut`, `TypeRef`, `TypeRefMut`, `Value`, `ValueMut` |
| type alias (23) | `BuiltinRef`, `CelMapRef`, `CelObjectRef`, `CelRef`, `ConstantRef`, `ErrorRef`, `EscaperRef`, `ExportRef`, `FunctionRef`, `HostRef`, `ImportRef`, `LoadRef`, `NodeRef`, `NodeRuleRef`, `OpcodeRef`, `ParamRef`, `ProgramRef`, `RegexRef`, `SelectRef`, `SizesRef`, `SourceRef`, `TypeRefRef`, `ValueRef` |

### `laze_lib::api`

| Kind | Generated names |
| --- | --- |
| const (28) | `BUNDLE`, `INTERFACE_CBOR`, `INTERFACE_JSON`, `INTERFACE_SCHEMAS`, `INTERFACE_TEMPLATES`, `INTERFACE_VALUES`, `PACKAGE`, `SCHEMA_HASH`, `TYPE_CBOR_ENCODE_OPTIONS`, `TYPE_CODEC_ERROR`, `TYPE_DECODED`, `TYPE_DECODE_RESULT`, `TYPE_DIAGNOSTIC`, `TYPE_ENCODE_RESULT`, `TYPE_ENCODE_TO_RESULT`, `TYPE_FORM`, `TYPE_GENERATED`, `TYPE_LAYOUT_ERROR`, `TYPE_LINK`, `TYPE_LINKED`, `TYPE_MODE`, `TYPE_PARAM`, `TYPE_RESOLVE_ERROR`, `TYPE_SEVERITY`, `TYPE_SOURCE_FILE`, `TYPE_TEMPLATE_ERROR`, `TYPE_TYPE_REF`, `TYPE_VIOLATION` |
| enum (3) | `Form`, `Mode`, `Severity` |
| fn (5) | `implement_cbor`, `implement_json`, `implement_schemas`, `implement_templates`, `implement_values` |
| macro (2) | `export_compiler`, `export_runtime` |
| static (1) | `SCHEMAS` |
| struct (49) | `CborClient`, `CborEncodeOptions`, `CborEncodeOptionsMut`, `CodecError`, `CodecErrorMut`, `DecodeResult`, `DecodeResultMut`, `Decoded`, `DecodedMut`, `Diagnostic`, `DiagnosticMut`, `EncodeResult`, `EncodeResultMut`, `EncodeToResult`, `EncodeToResultMut`, `Generated`, `GeneratedMut`, `JsonClient`, `LayoutError`, `LayoutErrorMut`, `Link`, `LinkMut`, `Linked`, `LinkedMut`, `Param`, `ParamMut`, `ResolveError`, `ResolveErrorMut`, `SchemasBuildResult`, `SchemasBuildResultMut`, `SchemasClient`, `SourceFile`, `SourceFileMut`, `TemplateError`, `TemplateErrorMut`, `TemplatesClient`, `TemplatesCompileResult`, `TemplatesCompileResultMut`, `TemplatesGenerateResult`, `TemplatesGenerateResultMut`, `TypeRef`, `TypeRefMut`, `ValuesCheckResult`, `ValuesCheckResultMut`, `ValuesClient`, `ValuesValidateResult`, `ValuesValidateResultMut`, `Violation`, `ViolationMut` |
| trait (5) | `Cbor`, `Json`, `Schemas`, `Templates`, `Values` |
| type alias (20) | `CborEncodeOptionsRef`, `CodecErrorRef`, `DecodeResultRef`, `DecodedRef`, `DiagnosticRef`, `EncodeResultRef`, `EncodeToResultRef`, `FormRef`, `GeneratedRef`, `LayoutErrorRef`, `LinkRef`, `LinkedRef`, `ModeRef`, `ParamRef`, `ResolveErrorRef`, `SeverityRef`, `SourceFileRef`, `TemplateErrorRef`, `TypeRefRef`, `ViolationRef` |

### `laze_cli::generator`

| Kind | Generated names |
| --- | --- |
| const (16) | `BUNDLE`, `INTERFACE_GENERATOR`, `INTERFACE_INPUT`, `PACKAGE`, `SCHEMA_HASH`, `TYPE_EMBED`, `TYPE_IMPORTED`, `TYPE_LINK`, `TYPE_LINKS`, `TYPE_NODE`, `TYPE_NODES`, `TYPE_SCHEMAS`, `TYPE_WASM_FUNC`, `TYPE_WASM_INTERFACE`, `TYPE_WASM_WORLD`, `TYPE_WORLDS` |
| fn (2) | `implement_generator`, `implement_input` |
| static (1) | `SCHEMAS` |
| struct (16) | `Embed`, `EmbedMut`, `GeneratorClient`, `Imported`, `ImportedMut`, `InputClient`, `Link`, `LinkMut`, `Node`, `NodeMut`, `WasmFunc`, `WasmFuncMut`, `WasmInterface`, `WasmInterfaceMut`, `WasmWorld`, `WasmWorldMut` |
| trait (2) | `Generator`, `Input` |
| type alias (15) | `EmbedRef`, `ImportedRef`, `LinkRef`, `Links`, `LinksRef`, `NodeRef`, `Nodes`, `NodesRef`, `Schemas`, `SchemasRef`, `WasmFuncRef`, `WasmInterfaceRef`, `WasmWorldRef`, `Worlds`, `WorldsRef` |
