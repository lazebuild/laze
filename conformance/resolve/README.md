# Resolve suite

Cases for `spec/schema.md`: whether a schema document resolves, or compiles once against given
schemas, and the error it fails with. Each file is `{"cases": [...]}`.

| Case | Check |
| --- | --- |
| `{"name", "package"?, "schema", "imports"?, "ok": true, "file"}` | a build of the root `schema` succeeds (`spec/schema.md` Build). `file` is the hex of the root's `.laze` file (`spec/bundle.md`). |
| `{"name", "package"?, "schema", "imports"?, "error": {"package", "code", "pointer"}}` | the build fails with this code, at this RFC 6901 pointer in the document of `package` |
| `{"name", "package"?, "schema", "given", "ok": true}` | checking `schema` and compiling it against `given` gives a `.laze` file |
| `{"name", "package"?, "schema", "given", "error": {"package", "code", "pointer"}}` | the check or the compile fails with this code, at this RFC 6901 pointer in the document of `package` |

`package` is the root's name, `example:case` when the case has none. A root that does not decode
fails with its JSON error under that name. `schema` and each document in `imports` and `given` are
JSON text, keyed by the name a `$use` asks for. A runner is a host (`spec/schema.md` Build): it
decodes `schema`, then the document of each name in a `$use` that no document it has holds, from
`imports`, and gives them to one build with `schema` as its root. A document that `imports` lacks,
or that does not decode, is one the runner has no document of, which fails `load` at its entry.

A case with `given` is checked and compiled once (`spec/schema.md` Compiling one schema). One build
of the documents of `given` has a root for each package its `$use` entries name, and the compile is
given the schema it selects for each. A build has the built-in packages, so `laze:schema` is never
loaded. A case with `given` needs a compile of one schema, which only the Rust crate offers, and a
port skips it.

| File | Covers |
| --- | --- |
| `types.json` | declarations and type expressions: names, keys, kinds, lengths, cycles, `too_large`, uninhabited. Trusted types outside a call, interfaces as types, the 16 values of a func's params (`too_many_params`), and world entries. The order of the steps that find a type error, where an earlier declaration fails a later step. |
| `identity.json` | plain aliases, `$json: {}` included, against named refinements. Alias loops, and a chain that leads into one. Using `laze:schema`. The package an error names, which is the document's `$package`. The pointer of a broken rule of `schema.json` on a reference written as a string and as an object, which is at its `$type`. |
| `rules.json` | rule declarations and calls type-checked (`bad_expression`), a call compiled with `this` of its kind's type, the CEL subset, the 100-step limit, maps as `map(K, V)`, `pattern` arguments, a param used as a pattern and as a value, integer arguments of a double param at the ends of `int`'s range and past them |
| `json.json` | each `$json` option in each position |
| `docs.json` | `$doc` on a declaration, a field, a reference and a plain alias, which stays one. A `$doc` that is empty, on a declaration reached by reference too, with a control character, and on a rule. |
| `imports.json` | the order of load, document and type errors across imports. A `$package` and a `$use` value with a space, a newline or another control character. A bad `$use` name, which fails before any package loads. A used document of another package, and one that does not decode (`load`). An `import_cycle`. Paths through 65 and 66 schemas (`import_depth`), which is a type error of the schema at the start of the path. A rule that selects through an import's import. A shared import. An import of two equal documents. A chain of 64 and of 65 boxes across two schemas. `laze:schema` used, and an empty root document. |
| `compile.json` | a compile's own results: a `.laze` file, a document error from the check under the name it was checked as, `meta_package` for a document of `laze:schema` other than the built-in, `import_depth` and a type error from the compile, and a `$use` without a version compiled against the version given. |
| `versions.json` | the selection of one version per line (`spec/schema.md` Build): versions of one line and of two, `0.x` lines, a `$use` without a version, an unversioned package, a cycle that the selection makes, a document of another version than its name (`load`), `package_changed`, and a name a document holds, which is not loaded again. |
| `limits.json` | 4096 and 4097 schemas, the built-in packages among them (`too_many_schemas`). Patterns of 2^16 and 2^16 + 1 instructions, as a literal and as a param. Non-constant patterns. Each expression limit at and past it, and the length limit of a rule call. A type of 256 and of 257 types inside one another, and of 4096 types and of more. A nested record of 16 and of 17 `checks`, and 26 levels of records of two records each. Types whose least value is 64 and 65 levels deep (`uninhabited`). A document at and past its depth limit of 63 levels. 85 calls of one rule of 99,009 bytes, with distinct arguments, which compile it once. A program past 2^23 bytes, by distinct patterns. |
| `expressions.json` | expressions that do not compile, one per case, as the rule `size([(EXPR)]) == 1` of a declaration `e`. Each fails with `bad_expression` at the rule's expression: syntax errors, operands and arguments of the wrong type, names that are not declared, a use of an `any` other than a comparison, a field of a type that contains itself, map literals with keys of two types, and the string functions that only a template has. A case is named for the file of `conformance/program` its type comes from. |

## Runner

Rust runs it in `crates/laze/tests/internal/resolve_suite.rs`.
