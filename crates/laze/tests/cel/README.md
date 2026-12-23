# CEL cases

The crate's own cases for its CEL compiler and machine: whether an expression compiles, and what it
evaluates to over a value. They are not conformance: no public API evaluates one expression, and
`conformance/rules` and `conformance/template` hold what a check and a render give. Each `*.json`
in this directory is

```json
{ "schema": "schemas/record.json", "cases": [ ... ] }
```

`schema` is a path, relative to this directory, to a schema document that imports nothing. `type`
in a case names one of its declarations. A value is `arena`, a whole arena in hex from byte 0, and
`root`, the offset of its inline part.

| Case | Check |
| --- | --- |
| `{"type", "expr", "strings"?, "compiles": false}` | `expr`, with `this` of `type`, fails to compile |
| `{"type", "expr", "strings"?, "compiles": true, "values"?}` | `expr` compiles. Evaluated over each of `values`, `{"arena", "root", "limits"?, "result" or "stop", "steps", "bytes"}`, it gives `result`, or stops with `stop`, `cost_limit` or `memory_limit`, having spent `steps` and `bytes` |
| `{"type", "arena", "root", "violations", "steps", "bytes"}` | the rules of `type` compile. Checking the value reports `violations`, each `{"path", "rule", "message"}`, in Check order, and spends `steps` and, at most in any one rule, `bytes`. Only for a value that JSON can't write, which `conformance/rules` can't hold. |

A value is evaluated as a check runs a rule (`spec/program.md` Checks). `this` is read in
place, and pays as any read does (`spec/program.md` Reading from memory). `limits`, `{"steps"?,
"bytes"?}`, sets the limits the evaluation starts with. Steps are unlimited and bytes are 2^28
where `limits` leaves them out. `steps` and `bytes` are what the evaluation spent (`spec/rules.md`
Cost), also when it ends in an error or a stop. They count the program the reference compiler emits
(`spec/program.md`), and change with its `version`.

A case with `imports` declares host functions as a template set declares its imports
(`spec/template.md` Host functions). `imports` maps each interface to its funcs, each `{"params":
[{"name", "type"}, ...], "result"}`, and func `f` of interface `i` is the function `i.f`. Each type
is `host.name`, where the alias `host` names the file's `schema`. So `name` is one of the schema's
declarations, and the function takes and returns values of that declaration. A declaration that
fails counts as a compile failure. `this` is bound as a variable of `type`, a reference to memory
(`spec/program.md` Host calls).

Each value adds `calls`, the host's script. The script lists the calls the evaluation makes, in
order. Each call is `{"function", "args": [r, ...]}` and the answer: `"result": r`, or a host
error, `"error": message`. A value expects `result`, `stop`, or `host_error`, `{"function",
"offset", "message"}`. A `host_error` means that the evaluation ended at the call of `function` at
byte `offset` of `expr`. `offset` is the first byte of the call's expression, which for a dotted
name is the first byte of its first part. A runner fails a value whose calls differ from the script
in function, arguments, order or number.

A scripted result is a `bool`, a number, a string, or an `optional` of one. It may also be
`{"at": n}`: the value of the function's result type at byte `n` of the value's arena, a value in
memory, validated there (`spec/program.md` Host calls). With `"type": t`, the result is the value of
the declaration `t` there.

With `"strings": true` the environment also declares the string functions that templates use, with
cel-go's semantics and with indexes that count code points: `charAt`, `indexOf`, `lastIndexOf`,
`lowerAscii`, `upperAscii`, `replace`, `split`, `substring`, `trim`, `join` on `list<string>` and
`strings.quote`.

A result is an object with one key:

| Result | Value |
| --- | --- |
| `{"bool": b}` | `b` |
| `{"int": "-1"}`, `{"uint": "1"}` | decimal |
| `{"double": "7ff8000000000000"}` | the 16 hex digits of its bits |
| `{"string": s}` | `s` |
| `{"list": [r, ...]}` | the elements |
| `{"map": [[k, v], ...]}` | the entries, in any order |
| `{"optional": r}` | `optional.of(r)`, or `optional.none()` if `r` is `null` |
| `{"object": "name"}` | a value of the declared type `name`: a declaration's name or, for an inline type, the declaration and field path joined by `.` (`k.r`) |
| `{"error": true}` | an error |

| File | Covers |
| --- | --- |
| `employee.json` | records, variants, options of boxes, list macros, and rules with messages |
| `user.json` | string sizes, a rule across fields, and optional field selection |
| `drawing.json` | variants, enums, flags and options in rules, and `filter` over a list of variants |
| `record.json` | a field of each kind: selection, `has`, operators, conversions, `double`, `int` and `uint` of strings, macros, string functions, length and nesting limits |
| `kinds.json` | each kind as `this`: scalars, a wide enum, flags, lists, maps, options, boxes, results. Also a new list, a new map and `matches` at a limit that can't pay for them. |
| `this.json` | a declaration named `this` |
| `optionals.json` | steps through an optional, read from memory or built, as `spec/program.md` Chains takes them. A select, `.?`, an index, `[?_]` and `has()` through a present optional give `optional.of(...)`, and the rest of the chain looks up if present, wherever in the chain the optional is (`spec/rules.md` Differences from cel-go). Through `optional.none()` they give `optional.none()`, or `false` for `has()`. An optional inside one is absent. A select on an optional of an optional does not compile. |
| `hints.json` | operators whose operands are exact, and so hinted (`spec/program.md` Lowering), and whose operands are of type `any`, which are not. A use of an `any` other than a comparison does not compile. Each hinted operator at its edges: overflow at both ends, NaN, signed zero, empty and multi-byte strings. |
| `chains.json` | a type that contains itself through boxes and options. A field of it does not compile. Its rules, and `==` of its value in 50, 51 and a few hundred of each, follow them all, and so does `join` of strings in boxes. A read in 60 boxes is free. The step limit that exactly pays for the reads, and one that stops inside them. |
| `maps.json` | maps keyed by `bool`, `char`, `u64` and `string`. `maxLength`, `pattern` and `required`. Map literals whose keys are not all of one key type, and lookups with a key of type `any`, which do not compile. |
| `host.json` | host functions: declaration clashes and invalid names, variables and macro variables that shadow a function, calls type-checked, an argument of type `any`, which does not compile, a list and a map in memory whose elements are in 61 boxes, as an argument and as a result of each type, and empty, arguments first, each call made in order with nothing remembered, a result of the wrong type, a host error no expression catches, the steps of a call, a call stopped before the host is called, a list and a map in memory as a result, each validated once, a list whose string is far from it, which pays for the span validated, and a string in memory in 60 boxes as a result, whose boxes cost nothing |

## Runner

`crates/laze/tests/internal/cel_suite.rs` runs them.
