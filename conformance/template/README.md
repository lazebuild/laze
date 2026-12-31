# Template suite

Cases for compiling a template set and rendering a func of one of its exports over values decoded
from JSON, and the limits of a render. Each `*.json` in this directory but `escape-corpus.json` has
this form:

```json
{
  "schemas": { "shop": "schemas/shop.json" },
  "sets": { "name": { "mode": "text", "package": { ... }, "sources": { "label": "text" } } },
  "cases": [ ... ]
}
```

`schemas` gives each package the file's sets use a document, by its path relative to this directory.
`sets`
names template sets. A set's `mode` is `text` or `html`, the mode it compiles in (`spec/template.md`
Modes). Its `package` is the document of its package (`spec/template.md` Sets), built with the
file's schemas, and each of its `sources` is a label and a text.

| Case field | Meaning |
| --- | --- |
| `name` | what the case covers |
| `set` | the set to compile, a key of `sets` |
| `func` | the func to render, `interface.member`, of an interface the set's world exports |
| `args` | the func's arguments before its sinks, in order. A scalar, a string or bytes is JSON of its type. A trusted type is a constructor (below). Any other is JSON decoded as the param's type, which the render reads in memory. A runner gives the func's sinks after them: one that takes the output, and in HTML mode one that takes the reports. |
| `answers` | `{"interface.member": value}`: the value of each value member of the imported interfaces, and what every call of a func member returns, JSON of its type, or a constructor for a trusted type |
| `limits` | `{"steps", "bytes", "output", "depth"}`, each optional, replacing the default |
| `filtered` | the reports the render puts to its sink of `html.report`, each written `label:line:col: message` (`spec/html.json`), in order. None if absent. |
| `output` | the text rendered: every byte the render writes to its sink of output, in order |
| `error` | the first error: `label:line:col: message` at a place in a source, `member: message` at a member of the package, or `message` at neither (`spec/template.md` Errors) |
| `steps`, `bytes` | what the render spent (`spec/program.md` Cost), also when it ends in an error. They are on every case whose set compiles and whose arguments decode, and on no other. |

A value of a trusted type of `laze:html` (`html`, `url`, `resourceUrl`) is the constructor that
makes it: `{"known": s}` is `knownToSatisfyContract(s)` of the value's type, `{"escape": s}` is
`Html.escape(s)` and `{"sanitize": s}` is `Url.sanitize(s)`.

A case has `output` or `error`. An argument that fails to decode is the case's error before
rendering: `argument i: code at "pointer"`, with `i` counting from 1. A value member that fails, or
is not valid, is an error of the link, before rendering.

The default limits are those for untrusted values, with `n` the size of the values
(`spec/template.md` Values). The size counts 8 for each value, with the values in a list, map or
optional not in memory each counted as well. It also counts:

- for an object in memory, its region bytes (`spec/layout.md` Validation)
- for a list or map in memory, its elements' bytes and every region they lead to, but not its own
  inline part
- for a string, its bytes

The defaults are 2^20 + 2^6 x `n` steps and 2^20 + 2^4 x `n` bytes (`spec/template.md` Limits), 2^24
bytes of output, and define calls 64 deep. A case's `limits` replace them one by one. A case whose
`limits` give both `steps` and `bytes` needs no `n`, and may hold a value in memory that is not
valid. A render streams, so one that fails may have written part of its output. A case with `error`
doesn't say what.

`interface.json` covers:

- the two forms of a define
- an export and a define it calls, from one source
- a render of a name that is not an export
- an export that another define calls
- arguments of each type that compile, and those refused for a type known only at render or for
  `null`
- one set per message of an interface, each at its place: its schemas, types, names, params,
  sinks, and the types only an object may hold
- one per message of a define's line
- text, a hole, a block and a `{% file %}` tag outside or in a define
- an interface's hash, the same for another key order and other sources, and another for a renamed
  param

`html.json` covers HTML mode:

- hostile values in each context (element content, `title`, `textarea`, quoted attributes, URL
  starts and components, resource URLs, JSON scripts, `svg`, `math`, `select`, `noscript`)
- trusted arguments through each constructor
- values in memory where a trusted type is: a string, a scalar, an object, and an option set or none
- host functions with `html`, `url` and `resource_url` results through each constructor, where their
  type is taken and where it is refused
- filtered values
- one rejected template per compile error message of the scanner
- 100 `svg` elements open and one more, and a tag of 101 attributes
- integration points that `/>` closes inside `svg` and `math`, and a `title` it doesn't
- a loop whose body opens a tag and writes its attributes, and one that may write to the tag it
  starts in
- a loop inside a loop, which a later pass of the outer one meets in another kind of attribute
  value
- the URLs of content htmx swaps in

`schemas.json` covers sets of several schemas:

- types of three schemas, one of which the others import
- a type of a shared import that the set does not name
- two aliases of one schema
- the name an error gives an object type: by the schema that declares it, by an alias in another
  schema of the set, by the alias of an import, and by its path
- an alias that no schema has, which is refused

`deep.json` covers:

- a list and a map in memory whose elements are in 61 boxes, as an export's argument, and empty
- a param of a list whose type contains itself, which is refused

`escape.json` covers:

- each escaper and constructor of `spec/template.md` Escapers over every ASCII byte alone and
  between letters, characters of 2 to 4 bytes, U+FFFD, U+2028 and U+2029, the empty string, `%`
  escapes good and bad, scheme cases and non-ASCII lookalikes, and `int` and `uint` extremes
- each scanner state and attribute kind of HTML mode with a hole of each type it takes
- JSON scripts over controls, 2^53 bounds, `-0`, NaN, maps with bool and int keys, nested lists and
  optionals, objects and trusted values
- a hole in each attribute that takes none

`oracle/gen_escape.py` writes the file. Each expected output comes from escapers written from the
spec's text, apart from the reference (Oracle, below).

`render.json` covers:

- an export over JSON values, and its arguments
- the values of imported interfaces, and a value member with no answer
- an absent option, and a value member of an option, set and unset
- values and arguments that fail to decode
- a missing export, and too few arguments
- the steps, output and depth limits, at each and one past, from an export and from a define it calls
- a bytes limit above 2^28, which counts as 2^28
- arguments that count toward the bytes limit together, at it and a byte past it
- the worked example of `spec/template.md` Cost
- a define's output that counts once where it is written, one only compared, and one past 16 KiB
  that streams to the sink
- a list in memory as an argument, which costs a step and is not entered, a fixed-length list in an
  object, and a box in an object
- cost stops on literal text and an end tag
- a func of more than 64 words with many selects, in text and HTML mode
- an argument of a host function whose type is known only at render, which is refused
- a host function's objects, alone and in a list, read, compared and passed to another host function
- a host function's flags, read, compared and passed to another host function
- an argument at the most its host function's param holds, and past it
- a host function's empty string
- an object as a map literal's key

`expressions.json` covers one CEL expression per define. A define renders `true` if the expression
gives the result its case is for, and else `false` (`conformance/program` Expression cases):

- the string functions that only a template has, at their edges and over a value of each kind:
  `charAt`, `indexOf`, `lastIndexOf`, `lowerAscii`, `upperAscii`, `replace`, `split`, `substring`,
  `trim`, `join` and `strings.quote`
- the errors of those functions, each with cel-go's message, and the uses of them that do not
  compile
- host functions: a call type-checked, an argument of type `any`, a variable and a macro variable
  that shadow a function, a list and a map as an argument and as a result, a string in 60 boxes as a
  result, and a call with no answer
- the steps that exactly pay for a read in 60 boxes, for a `join` and for a call, and one step fewer
- a map literal at the 24 bytes it needs and a byte under, and a `matches` that 20 steps can't pay
- a step limit that stops a call before the host is called, and one step more, which calls it

`escape-corpus.json` is a corpus of generated values. The reference writes it from a fixed seed and
checks that it holds what the reference renders. It has this form:

```json
{ "schemas": { "shop": "schemas/shop.json" }, "sets": { ... }, "groups": [ ... ] }
```

Its sets are as above, and each group is `{"set", "param", "type", "constructor"?, "inputs"}`. Each
input renders the func `page.main` of the group's set with the one argument `param`. Where `type` is
a trusted type, the argument is made by `constructor` from the input (`known`, `escape` or
`sanitize`, as above). Where `type` is a scalar or `string`, it is the input itself, and else the
input decoded as that declaration. Each input is `[value, output]`, or `[value, output, true]`
when an HTML-mode filter replaced the value, and the render uses the default limits.

## Oracle

`oracle/oracle.py` holds the escapers of `spec/template.md`, written from its text alone and not
from any runtime. `oracle/gen_escape.py` writes `escape.json` from them, with every field but
`steps` and `bytes`, which the Rust suite runner adds. To change `escape.json`, change the
generator. Then run these commands from this repository:

```sh
python3 -B conformance/template/oracle/oracle.py
python3 -B conformance/template/oracle/gen_escape.py
LAZE_UPDATE=1 cargo test -p lazebuild --test template_suite
```

The first command checks the oracle's own cases. The result must equal the checked-in
`escape.json` byte for byte apart from the change made, and every runtime must then pass it.
Python 3 with only its standard library runs both scripts.

## Runner

Rust runs it in `crates/laze/tests/template_suite.rs`, and `crates/laze/tests/escape_corpus.rs` for `escape-corpus.json`.
