# Program suite

Cases for `spec/program.md`. Compiled programs run from their bytes, so a runtime's machine is
tested apart from any compiler. The reference compiler writes this suite from the `rules` and
`template` suites and from the schema documents in `schemas`, and rewrites it when the program's
`version` changes. Each `*.json` in this directory is named for the file it comes from, and is

```json
{ "bundles": [ ... ], "cases": [ ... ] }
```

A bundle is `{"hash", "imports", "file"}`: a schema's hash, the indexes of the bundles it imports,
which come before it, and its `.laze` file in hex (`spec/bundle.md`). A runtime loads each bundle
with its imports.

| Case | Check |
| --- | --- |
| `{"bundle", "type", "arena", "root", "violations", "error"?, "steps", "bytes"}` | checking the value of the declaration `type` of `bundle` at `root` in `arena` with the bundle's own program reports `violations`, then `error`, and spends `steps` and, at most in any one rule, `bytes` |
| `{"name", "file", "error"?}` | loading `file`, a compiled schema's `.laze` file in hex, fails with `error`, `{"code": "bad_header"}`, or passes the header check when the case has no `error` |

`violations` and `error` are as the `rules` suite gives them. A check runs with the limits for
untrusted values (`spec/rules.md` Cost).

| File | Covers |
| --- | --- |
| `chains.json`, `drawing.json`, `employee.json`, `maps.json`, `record.json`, `rules.json`, `user.json` | the cases of the `rules` file of the same name |
| `expr-*.json` | one CEL expression over one value (Expression cases) |
| `raw-chains.json`, `raw-record.json` | the rules of `schemas/raw-chains.json` and `schemas/raw-record.json` over values that JSON can't write: chains of hundreds of boxes, and a record with a NaN |
| `file.json` | the header of a compiled schema's `.laze` file: a wrong magic, a wrong version, a file shorter than 8 bytes and a program's file, and a compiled schema whose boxes are null |
| `template.json` | the cases of `conformance/template` whose set compiles, rendered from the set's program |

`template.json` is `{"bundles", "sets", "cases"}`:

- `bundles` holds the bundles of the sets' schemas, each after its imports.
- `sets` holds each set as `{"name", "program", "bundles"}`. `program` is the set's `.laze` file in
  hex, and holds only its program. `bundles` are the indexes of the bundles of its package and the
  packages it uses.
- `cases` holds a case per render, with the fields `set`, `func`, `args`, `answers`, `limits`,
  `output`, `filtered`, `error`, `steps` and `bytes` as `conformance/template` gives them. `limits`
  gives all four limits where the case sets any.

A runtime loads each set with its bundles, and links it to an implementation of each interface
it imports, which gives the case's answer for each member.

## Expression cases

`expr-*.json` and `raw-*.json` come from no file of the `rules` suite, because many of their values
are ones JSON can't write. The reference compiles the bundle of each from the schema document of the
same name in `schemas`, and takes the cases from the file itself. A runtime reads only the file, as
it reads any other here.

A case of `expr-*.json` checks one expression over one value. Its `type` is a declaration `eN` that
refines the type of `this` with one rule, `e`. The rule passes only if the expression gives the
result the case is for:

| Result | Rule | Violations |
| --- | --- | --- |
| `true`, `false` or an error, of a `bool` expression | the expression | none, `e`, `eval_error` |
| an error of any other expression | `size([EXPR]) == 1` | `eval_error` |
| a value that `==` tells from every other | `(EXPR) == literal` | none |
| a NaN or a zero, alone or in a list, a map or an optional | `[EXPR].all(v_, ...)`, which tests a NaN with `x != x` and the sign of a zero with `1.0 / x` | none |
| a record or a variant | `size([EXPR]) == 1`, which says only that it is not an error | none |

A literal has the type of the result, so `1`, `1u` and `1.0` are three results. An optional is told
by `hasValue()` and `value()`, and a list or a map by its size and each element. A type that
contains itself is copied under another name before it is refined, and its rule then also runs on
the values inside, which adds violations at their paths.

| File | Covers |
| --- | --- |
| `expr-employee.json` | records, variants, options of boxes, list macros |
| `expr-user.json` | string sizes, a rule across fields, and optional field selection |
| `expr-drawing.json` | variants, enums, flags and options, and `filter` over a list of variants |
| `expr-record.json` | a field of each kind: selection, `has`, operators, conversions, `double`, `int` and `uint` of strings, macros, and the string functions a rule has |
| `expr-kinds.json` | each kind as `this`: scalars, a wide enum, flags, lists, maps, options, boxes, results |
| `expr-this.json` | a declaration named `this` |
| `expr-optionals.json` | steps through an optional, read from memory or built (`spec/program.md` Chains): a select, `.?`, an index, `[?_]` and `has()` through a present optional and through `optional.none()`, and an optional inside one |
| `expr-hints.json` | operators whose operands are exact, and so hinted (`spec/program.md` Lowering), and whose operands are of type `any`. Each hinted operator at its edges: overflow at both ends, NaN, signed zero, empty and multi-byte strings. |
| `expr-chains.json` | `==` of a value that contains itself through 50, 51 and a few hundred boxes and options, and a read in 60 boxes |
| `expr-maps.json` | maps keyed by `bool`, `char`, `u64` and `string` |

The expressions that do not compile are in `conformance/resolve/expressions.json`, and those that
need a template's string functions, a host function or a limit are in
`conformance/template/expressions.json`.

## Runner

In Rust, `crates/laze/src/machine/suite.rs` runs the cases, and `crates/laze/tests/meta.rs`, `template_bundle.rs` and `template_suite.rs` write the files they come from.
