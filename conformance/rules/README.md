# Rules suite

Cases for `spec/rules.md`: the violations a check of a value reports, and its error. Each file is
`{"cases": [...]}`.

| Case | Check |
| --- | --- |
| `{"name", "schema", "imports"?, "type", "input", "pad"?, "violations", "error"?, "steps", "bytes"}` | `schema` resolves, with the text of each package it uses in `imports`. `input`, JSON text, decodes as its declaration `type`. Checking the value reports `violations`, each `{"path", "rule", "message"}`, in Check order, then `error`, `{"code", "path"}`, if present. The check spends `steps` and, at most in any one rule, `bytes` (`spec/rules.md` Cost). |

A check runs with the limits for untrusted values (`spec/rules.md` Cost). `steps` and `bytes` count
the program the reference compiler emits (`spec/program.md`), and change with its `version`.

`pad`, `[before, after]`, puts `before` zero bytes in the arena ahead of the decoded value and
`after` behind it.

| File | Covers |
| --- | --- |
| `rules.json` | paths through each Paths row, and through a boxed element of an `entries` list. The options and boxes of a chain, each with its own rules. The elements of a list of options of another package's list, each with a violation. Messages and `eval_error`. List indexing, `==` and `in`. `double`, `int` and `uint` of strings. `size` in code points. A check at its steps budget and one step past it, with the violation found before `cost_limit`, and the same with its value between other bytes of its arena. A violation whose path takes the last step of the budget, and one whose path is a byte too long, which is not reported. A string built by doubling, which passes a rule's bytes cap, `memory_limit`. A declared rule called with distinct arguments, among them patterns, and a class of several ranges that rejects each ASCII character outside them. |
| `chains.json` | a string in 60 boxes, with the rules of the outermost box |
| `drawing.json` | rules on a record, on a variant in its list and on the records in a case's list, over an enum, flags, an option and `has` of a case |
| `employee.json` | rules with messages on a record and on its fields, reached again through an option of a box of the same type, and a list macro |
| `maps.json` | `maxLength`, `pattern` and `required` called on the fields of a record of maps. A number from a list of mixed kinds looked up in a map of `u64`, of `s64` and in a new map: it converts without loss to the kind of the keys, or is in no entry. |
| `record.json` | a rule on a record with a field of each kind, on a record that reaches itself through an option of a box, and on a variant's case |
| `user.json` | string sizes, and a rule across fields |
| `meta.json` | `schema.json`'s rules on documents of 2^16 fields, cases or declarations, which a check runs within its steps, and on a rule's `of` and `overloads` that repeat a kind. |

## Runner

Rust runs it in `crates/laze/tests/rules_suite.rs`.
