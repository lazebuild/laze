# Interfaces suite

Cases for `spec/interface.md` and the func hashes of `spec/layout.md`. Each file has its cases in
`cases`.

| File | Case | Check |
| --- | --- | --- |
| `hashes.json` | `{"name", "schema", "imports"?, "hashes"}` | the root resolves, with `imports` as `conformance/resolve` gives them, and `hashes` is the hex of the func hash of each member of each of its interfaces, by `interface.member` |
| `bind.json` | `{"name", "imports", "given", "bound"}` | instantiate finds, for each import, the index in its implementation's interface of each member it uses, in order |
| `bind.json` | `{"name", "imports", "given", "error": {"code", "package", "interface", "member"?}}` | instantiate fails with this code, naming this interface and member |
| `calls.json` | `{"name", "steps"?, "size"?, "run", "values"?, "served"?, "left"?}` | `run`, the operations of one request, leaves the arena with `values` and with `left` steps, and the arena of the code that serves its streams with `served` (Calls, below) |

`bind.json` also has `schemas`, documents without imports. An import is `{"schema", "interface",
"members"}`, the index of a document in `schemas`, an interface it declares, and the names of the
members the unit uses. A given implementation is `{"schema", "interface"}`.

`hashes.json` covers a param in place, by an alias, by a refinement and from an import, each shape
of a func and a value, `string` against the trusted types, and a record param renamed, documented
and with a rule (the same hash) or with a new field (another). `bind.json` covers a later version
of the line, two imports and each code.

## Calls

`calls.json` runs code in one arena (`spec/interface.md` Arenas). The arena has `steps` steps, or
2^20, and a block of `size` bytes, or 2^16. `run` is a list of operations. They run in order, the
outer list outside a call. `values` is the text of the arena's bytes from 8 to `len` at the end. A
case without `values` has bytes that the specification leaves to the implementation. There an `add`
with `kept` gives a `string` that still reads as `kept` at the end.

The code of a sink or a source has no use of the arena, and nor has the code that takes a violation.
So the operations of a list that serves a stream, and those of `violations`, run in a second arena
that is made as the first is. `served` is its text at the end. A case may so tell what ran, how
often and in which order.

| Operation | Does |
| --- | --- |
| `{"add": s}` | adds the `string` s |
| `{"call": [...], "depth"?: n}` | calls `run` of the interface `host` of `schema`, whose code runs the operations of `call`. With `depth`, `run` calls `run` again, n calls in all, and the innermost runs `call`. The streams of `run` are below. |
| `{"text": [...], "most"?: n}` | has the arena add as one `string` what the operations write, of at most n bytes, or 64 (`spec/interface.md` Texts) |
| `{"fail": true}` | ends its list with an error of its own, `call_failed`. In a list that serves a stream it refuses the write or the read, so that and the call fail with `refused`. |
| `{"reset": true}` | resets the arena |
| `{"truncate": n}` | truncates the arena to the length n |
| `{"check": true}` | checks the value 1 of the type `one`, which takes 4 steps |
| `{"checkNames": {"arena", "root"}}` | checks the value of the type `names` at `root` in `arena`, the hex of an arena. The type has no rules, so the check only validates it. |
| `{"violations": [...]}` | checks the value 0 of the type `one`, which takes 4 steps too. The code that takes its violation runs the operations. |
| `{"encode": [...]}` | encodes the value 1 of the type `one` as JSON, and runs the operations after each piece that it takes (`spec/json.md` Steps). |
| `{"decode": [...]}` | starts a decode of the type `one`, runs the operations, gives it the text `1` and ends it. If the operations fail, it ends the decode without the text, which fails it, and the operation fails with their error. |
| `{"copy": {"arena", "root"}}` | copies that value |
| `{"take": {"arena", "root"}}` | calls `take` with that value. Its code adds the `string` `ran`. |
| `{"give": {"arena", "root"}}` | calls `give`, whose code adds the bytes of `arena` from 8 on at the end of the values, and returns the value at `root` of the arena of the call |
| `{"echo": s}` | adds the `string` s, and calls `echo` with it, whose code returns its argument |
| `{"stage": true}` | calls `give`, whose code appends an element to a list of `names` that it builds, and returns the element |
| `{"instantiate": [...]}` | instantiates the template set `set`. The code of the value member `site.n` runs the operations, and returns 1. |
| `{"render": func, "output": s}` | renders the func of the interface `page` of an instance of `set`, made before in another arena, to the output s. The functions and sinks of the render are below. |

`run` has four streams, and an operation uses each:

| Operation | Does | Param | Served by |
| --- | --- | --- | --- |
| `{"write": s, "times"?: n}` | writes s, or n times s in one write | `to` | `sink` |
| `{"log": s}` | writes s | `log` | `logs` |
| `{"read": true}` | reads one byte | `from` | `source` |
| `{"put": {"arena", "root"}}` | puts that value of the type `names` | `names` | `puts` |

A `call` or a `text` may have `after`, operations that run once it has succeeded, with the streams that
its code had. A runner leaves these out if its language lets no code keep a stream, as Rust doesn't.

The last column is a field of `call`, a list of operations that runs for each piece of a write, each
read or each value. For a stream without its field, the call passes on the stream of the code that
makes it. In the outer list, a sink takes every write. A list that serves a stream uses the streams
of the code that made the call, as a closure does. In a `text`, `write` writes to that text.

A `render` has such fields too. `sink` serves its sink of output, which also collects `output`, and
`reports` its sink of reports. `part` is the code of `part.body`, where `write` writes to the sink
of output that the function is given. `part.title` adds the `string` `t` and returns it.

An operation with `error` fails with it, and the operations after it run. `error` is the code, or
for a value that is not valid the end of the message, `<code> at offset <offset>`. An operation that
fails without `error` ends its list with that error, as code does that returns the error of what it
calls. In the outer list, that fails the case.

The cases with `steps` give what each operation takes (`spec/interface.md` Steps): the last step that
it needs, and the error with one less.

The file has no case for a truncate to a length above `len`. That is a programmer error, which each
language reports in its own way.

## Runner

Rust runs `hashes.json` and `bind.json` in `crates/laze/tests/interface_suite.rs`. It does not run
`calls.json` yet. Go does, in `calls_test.go` of laze-go.
