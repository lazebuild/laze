# Template language

A template set is text with holes and blocks whose expressions are CEL. A set is parsed and
type-checked once, then rendered over values of declared types as often as the caller wants. A
misspelled field is a compile error with a line and column, not a missing value in the output.
Templates are trusted, because they come from the application. The values that a render writes may
be untrusted, so limits from the caller bound the work of a render, and a set in HTML mode escapes
each value for its place in the page.

A set compiles to a program (`program.md` Templates), which a runtime renders without a compiler.
The Rust crate compiles and renders sets (`laze::templates`). laze-go and laze-es render natively,
and compile through `liblazec.wasm` (`abi.md` liblaze). C and Swift do both through `liblaze.a`.
Every runtime runs the same program, so each writes the same output, pays the same steps and bytes,
and stops at the same point. `conformance/template` and `conformance/program/template.json` test
them.

## Sets

A set is a package and its sources, compiled in a mode. The package is a schema document
(`schema.md`) that declares one world (`schema.md` Interfaces). The world's imports are what the set
reads and calls, and its exports are what it implements. The sources hold the templates. All types
come from the package and the packages it uses, never from the application's code.

A compiled set holds no render state, so renders of one set may run at once.

### Modes

A set compiles in one of two modes. The caller of the compiler chooses the mode, with Rust's
`Mode::Text` and `Mode::Html` or with `laze compile --html`.

- In text mode a set writes text, and each hole writes its value as it is.
- In HTML mode a set writes HTML, and each hole escapes its value for its place in the page (HTML
  mode).

The mode applies to every define of the set, so a page and its `robots.txt` are two sets. A func
that a set exports ends with the sinks of the mode (Exports), so a package compiles in one mode
only.

### Package

```json
{
  "$schema": "laze:schema",
  "$package": "example:pages",
  "$use": { "shop": "example:shop", "html": "laze:html" },
  "data": { "$type": "interface", "site": "shop.site", "tags": "shop.tags" },
  "i18n": {
    "$type": "interface",
    "t": { "$type": "func", "params": { "key": "string" }, "result": "string" }
  },
  "pages": {
    "$type": "interface",
    "order": {
      "$type": "func",
      "params": {
        "o": "shop.order",
        "out": { "$type": "sink", "of": "html.html" },
        "reports": { "$type": "sink", "of": "html.report" }
      }
    }
  },
  "web": { "$type": "world", "imports": ["data", "i18n"], "exports": ["pages"] }
}
```

- A template names an imported interface as the world does: `data` for an interface of the package,
  and `alias.name` for an interface of a package that it uses. A value member is a variable,
  `data.site`. A func member is a function, `i18n.t("order")` (Values, Host functions).
- Each func of an exported interface is implemented by the define of the same name (Defines), and
  ends with the set's sinks (Exports). Two exported interfaces may not have a func of the same name
  (`two exported interfaces have a func f`).
- A type is a declaration of the package, or `alias.name` for a declaration of a package that it
  uses (Types).

The package is built as any other package is (`schema.md` Build). An error about a member of an
interface is at the member, such as `pages.order: message`, or at one of its params,
`pages.order.o: message`.

### Sources

A source is a label and a UTF-8 text. Two sources may not have the same label (`duplicate source`).
Only errors use the label. It may be a path, the name of a string constant or any other text.

A source holds defines, with only whitespace and comments around them (`only a define may be here`).
Every source of a set sees the defines of all of them, and their order does not matter. One source
may hold the whole set:

```
{% define order %}
<h1>{{ data.site.name }}: {{ i18n.t("order") }} {{ o.id }}</h1>
<ul>{% for i in o.items %}{{ row(i) }}{% end %}</ul>
<p>{{ data.tags.join(", ") }}</p>
{% end %}

{% define row(i: shop.item) %}<li>{{ i.qty }} x {{ i.title }}</li>{% end %}
```

The `laze` tool reads a set from a directory. `package.json` is the package's document, and each
`*.tmpl` file is a source labelled with its name.

### Types

A param, value or result of an interface has a laze type, and an expression sees it as that type
(`rules.md` Types). The only trusted types that a template can use are `html`, `url` and
`resourceUrl` of the package `laze:html`
(`a template takes the trusted types of laze:html and no other`). The line of a define writes a type
as `rules.md` Types does, with `name` for a declaration of the package and `alias.name` for a
declaration of a package that it uses:

| Type | |
| --- | --- |
| `bool`, `s8` to `s64`, `u8` to `u64`, `f32`, `f64`, `char`, `string` | |
| `list<T>`, `option<T>` | |
| `map<K, V>` | `K` is `bool`, an integer, `char` or `string` |
| `shop.order`, `html.html` | a declaration |

At most 256 types may nest inside one another, as in an expression (`rules.md` Types). A deeper type
in an interface fails with `its type nests too deeply for a template`, and one on a define's line
with `invalid type "T"`. A define's line has no `any`, and states no result.

A func that a set exports has at most 16 params before its sinks. At most 8 of them are not scalars,
and none is a flags type. A func that a set calls has at most 16 params.

## Syntax

A source is literal text and tags:

| Tag | Meaning |
| --- | --- |
| `{{ e }}` | A hole. It writes the value of `e`. |
| `{% if e %}` … `{% elif e %}` … `{% else %}` … `{% end %}` | Renders the first arm whose `e` is `true`. If there is none, renders the `else` arm, if any. Each `e` is a `bool`. |
| `{% for x in e %}` … `{% end %}` | Renders the body once per element of the list `e`, in order, with `x` bound to the element. |
| `{% for i, x in e %}` … `{% end %}` | As above, with `i` the element's `s64` index from 0. |
| `{% let x = e %}` | Binds `x` to the value of `e` until the end of the enclosing block. |
| `{% define name %}` … `{% end %}` | The body of an export (Defines). |
| `{% define name(a: T, b: U) %}` … `{% end %}` | Declares any other function of the set (Defines). |
| `{# text #}` | A comment. It writes nothing. |

Every block closes with `{% end %}`. `elif` and `else` belong to the innermost open `if`. An `elif`
after its `else`, or a second `else`, is an error. A tag name is an identifier, and only the names
above are tags.

`{{`, `{%` and `{#` start a tag wherever they appear in literal text, and there is no escape. Write
a literal `{{` as `{{ "{{" }}`. A comment ends at the first `#}`. A `{{ }}` or `{% %}` tag ends at
the first `}}` or `%}` outside CEL string literals and braces, so `{{ "}}" }}` and
`{{ {"a": {"b": 1}}["a"]["b"] }}` are each one tag. A CEL `//` comment in a tag runs to the end of
its line, or to the tag's `}}` or `%}` if that comes first outside braces. Quotes and braces in the
comment do not count. A tag may span lines, but a string literal in it may only if it is
triple-quoted.

Inside a tag, whitespace is what CEL skips: space, tab, carriage return, newline and form feed. Each
tag has these parts:

- `for`: one name, or two separated by `,`, then `in`, then the list expression.
- `let`: a name, `=` (not `==`), then the expression.
- `define`: a name alone, or a name, `(`, zero or more params separated by `,`, and `)`. A param is
  a name, `:` and a type, which runs to the next `,` or `)` outside angle brackets:
  `list<map<string, s64>>`.
- `if`, `elif` and `{{ }}`: the expression, which is the rest of the tag. It may not be empty.
- `else` and `end`: nothing more.

A byte order mark at the start of a source is ignored, and is not written.

### Whitespace

Literal text is written exactly, with one exception. A line that holds only whitespace and one or
more `{% %}` or `{# #}` tags is removed whole, with its newline. No other syntax trims whitespace. A
line with a `{{ }}` is always kept.

A line ends after a newline (0A) outside any tag, or at the end of the source. So a tag that spans
lines is on one line, CRLF sources work, and a line of tags at the end of a source is removed even
without a newline. Whitespace here is space, tab, carriage return and newline. In the example under
Sources, the body of `row` has no newline, because its tags and text are on one line. The body of
`order` ends with the newline of its last line, the `<p>` line.

### Names and scope

A name that `for`, `let` or a define's param binds, and the name of a define, must be a name that a
CEL expression can refer to. That is an identifier other than the words that CEL's grammar reserves,
such as `in`, `null` and `true`.

- A binding may shadow an outer binding, or an earlier one in its block. The two names of a `for`
  differ (`x is bound twice`).
- A binding may not have the name of an imported interface, or of the alias that the interface is
  under (`i18n names an imported interface`). It may have the name of a define, because CEL keeps
  calls and values apart.
- The body of a define sees the imported interfaces and its params, not the bindings of its caller.
  The params of an export are those of its func.

## Expressions

Expressions are CEL in the environment of `rules.md` Environment, with these differences:

- The variables in scope are the value members of the imported interfaces and the bindings above,
  and nothing else. The name of a type means nothing in an expression, so `shop.order` reads the
  field `order` of a variable `shop`.
- Types are laze types (`rules.md` Types), with the trusted types of `laze:html` in HTML mode.
- The string functions of cel-go's `ext.Strings()` are declared, with its semantics. Indexes count
  code points. The functions are `charAt`, `indexOf`, `lastIndexOf` (one and two arguments),
  `lowerAscii`, `upperAscii`, `replace` (two and three), `split` (one and two), `substring` (one and
  two), `trim`, `join` on `list<string>` (none and one), and `strings.quote`. `format` and `reverse`
  are not declared.
- Expressions call the set's defines and the host functions (Host functions).
- A pattern of `matches` is a string literal. Any other pattern, and a literal that `rules.md`
  Regular expressions refuses, is a compile error at the expression.
- An expression past a limit of `rules.md` Environment is a compile error at the expression. The
  limits include at most 100,000 code points.

Each tag takes values of these types. Any other type is a compile error at the expression, such as
`a condition must be a bool, not s64`.

| Where | Type |
| --- | --- |
| `{{ e }}` in text mode | `string` or `html`, written as they are, or an integer, in decimal |
| `{{ e }}` in HTML mode | by where it sits (HTML mode, Holes) |
| `if`, `elif` | `bool` |
| `for` | `list<T>`. The element is a `T`. |
| `let` | any type |
| an argument of a define or host function | one assignable to its param's (Defines) |

An evaluation error, such as an index out of range, ends the render. The error's place is the start
of the expression. If the expression is in a define that another expression calls, the place is the
innermost expression that failed. The render ends even where CEL would absorb the error:
`f() == "" || true` fails if `f` fails.

### Type names

In an error, a kind, `list<T>`, `map<K, V>` and `option<T>` are written as under Types. A declared
type has the first of these names:

1. `alias.name`, its declaration, or an alias of it, in the schema that declares it, if the set
   names that schema.
2. `alias.name`, a declaration that is an alias of it in another schema of the set.
3. `alias.name`, its declaration in a schema that one of the set's schemas uses, by that `$use`
   entry's alias.
4. its path, for an anonymous type or one whose name in 3 is another type's.

If one step gives several names, the type has the first, ordered by the set's alias, then in step 3
by the alias of the `$use` entry, then by declaration. A name in step 3 is another type's if a
declaration of one of the set's schemas has it, or if it named an earlier type in step 3.

A path is the name of the type that holds this one, by the same steps, and then a step into it:

| In | Step |
| --- | --- |
| a record, variant or result | `.` and the field or case, as `shop.order.total` |
| a list or map | `[]`, for its elements or values, as `shop.order.items[]` |
| an option | `.some` |
| a box | none, since a template sees a box as its payload |

A type held in several places has the path of the first place that a depth-first walk finds. The
walk starts at each declaration of the set's schemas in turn, by alias and then by name, and enters
each type once. It does not enter a tuple, because no expression can select its items.

## Defines

A define is a function of the set. Any expression in the set may call it as `name(x, y)`. The call
returns the output of the define's body, a `string` in text mode and an `html` in HTML mode.

```
{% define order %}...{% end %}
{% define row(i: shop.item) %}...{% end %}
```

- A define that implements a func of an exported interface has the func's name. The package gives
  its params, so its line holds only the name
  (`order is a func of an exported interface, which gives its params`).
- Any other define states its params (`row is not a func of an exported interface: it needs its
  params`).
- Each func of an exported interface has a define (`pages.order: no define for the func order`).
- A define is at the top level of a source, not inside another define.
- No two defines have the same name (`name is defined twice`), and no two params of a define. The
  name of a define is also not a builtin, a macro, or a name that CEL has and laze leaves out:
  `dyn`, `type`, `bytes`, `timestamp`, `duration`, `list`, `null_type`, `optMap`, `optFlatMap` and
  the timestamp accessors such as `getHours`.

Defines may call each other and recurse, as deeply as the depth limit allows (Limits). A define has
no side effects. Each call renders it again, and calls its host functions again.

The arguments of a call are assignable to the types of the params (`rules.md` Types). The compiler
checks them, so a render does not. An argument whose type is or holds `any` is a compile error at
the call: `f's argument a is of type list<any>, which f can't take`. An empty list or map literal
has the type of the param, as in `f([])`. An absent optional is `optional.none()`.

## Exports

A func of an exported interface ends with the set's sinks, and has no result. The sinks may have any
names:

| Mode | Sinks | Error |
| --- | --- | --- |
| text | a sink of `u8`, which takes the output | `a func that a template set exports ends with a sink of u8, and has no result` |
| HTML | a sink of `html.html`, which takes the output, then a sink of `html.report`, which takes the reports (HTML mode, Reports) | `a func that a template set exports ends with a sink of html.html and a sink of html.report, and has no result` |

A render starts at such a func, with one argument for each param (`interface.md` Calling a member).
It writes the output of the func's define to the sink of output, and nothing else. Before that, it
checks the arguments against their types, at the cost that Cost states:
`pages.order's argument o: out_of_bounds at offset 16`.

## Values

A value member of an imported interface is a variable of the set, `data.site`. A runtime reads each
value that the templates use once, when it instantiates the set (`interface.md` Instantiate). If a
value fails or is not valid, instantiation fails and no render starts.

A scalar, a string, a trusted type and bytes pass as an argument directly. An argument of any other
type is a value in memory, and each render validates it (`layout.md` Validation). A host that has
JSON decodes it first (`json.md`).

`n` is the size of a render's values, from which its untrusted limits are computed (Limits). It
counts each argument:

- an object in memory: 8, and its region bytes (`layout.md` Validation), which are its inline part
  and every region that its pointers lead to. The values inside it add nothing more.
- a list or map in memory: 8, and the bytes of its elements and of every region that they lead to
- a string, or a value of a trusted type: 8 and its bytes
- any other value: 8

## Host functions

A func member of an imported interface is a function that expressions call: `i18n.t("order")`. Host
code implements it, or another unit whose world exports the interface (`interface.md` Data model). A
compiled set imports only the interfaces of its world that its templates use.

### Declarations

- A func that a template calls has a result, or has none and ends with the set's sinks (Exports). A
  func that ends with the sinks renders. A call of it returns the output, as a call of a define
  does, and passes only the params before the sinks. A func with neither a result nor the sinks is
  not a function of the set.
- A result of a trusted type makes the function a constructor of that type (HTML mode, Trusted
  types). The host makes the result with one of the type's constructors.
- The name of an interface is a name that a CEL expression can refer to, and not a namespace of
  CEL's libraries: `cel`, `optional`, `strings`, `math`, `lists`, `sets`, `base64`, `regex` or
  `proto`.
- The name of a func is not `in`, `null`, `true` or `false`, or a macro that a call would expand:
  `all`, `exists`, `exists_one`, `filter` or `map` (`CEL can't call f`).
- A function has no overloads, no method form `x.f()` and no type variables.

A declaration that breaks one of these rules is an error of the package (Errors). A call with the
wrong number or types of arguments is a type error at the call.

### Calls

A call of a host function:

1. Evaluates its arguments left to right. The first error is the call's result, without calling
   the host.
2. Pays for the arguments (`program.md` Host calls). If the render can't pay, it stops with
   `cost_limit` without calling the host. An object, list or map in memory passes in place if its
   layout is that of the param, and pays for the bytes that it spans. A list of fixed length in
   memory passes as a list of that length. Any other list or map is written into a call arena, and
   pays for each value in it.
3. Calls the host. An expression calls the host each time it is evaluated, in order, and no result
   is remembered. So a host may record results and replay them in order. Calls are synchronous, and
   host time is not counted.
4. Validates the result against the declared type (`layout.md` Validation), and pays for a copy of
   it in the same walk (`program.md` Host calls). A result that shares a region (`layout.md`
   Writing) fails with `overlap`.

The arguments hold no `any`, as for a call of a define (Defines).

A call that fails, or whose result is not a valid value of the declared type, ends the render at the
call: `page.tmpl:3:12: call_failed: i18n.t: no message cart.items`. No `||`, `&&`, `?:`, `or` or
macro catches the error, and the render makes no further host call. If the param's type can't hold
an integer, a string or a list argument, the render ends with `argument_range` before it calls the
host. An `f64` argument is rounded to an `f32` param.

The value of a call of a func that renders, such as another set's export, is the output that the
func writes to its sink. In a hole that writes the value as it is, the call streams instead
(Output). The reports of the func go to the render's sink of reports. The define calls of another
set nest at most 64 deep, counted apart from those of its caller. If the func writes text that is
not UTF-8, the call fails (`call_failed: i.f: it wrote text that is not UTF-8`).

A host function can't reach the render that called it.

## Limits

A render takes limits from its caller, and stops with an error at the text, tag or expression that
goes past a limit:

| Limit | Counts | At most | Error |
| --- | --- | --- | --- |
| steps | the steps of Cost | | `cost_limit` |
| bytes | the bytes of Cost | 2^28 | `memory_limit` |
| output | bytes written to the sink of output, a streamed call's too. The output of a call that is a value counts where it is written, not where the call writes it. | 2^32 - 1 | `the output is larger than N bytes` |
| depth | how deeply define calls nest. The export counts 1, and each define call counts 1 more. | 256 | `define calls nest more than N deep` |

For values from an untrusted sender the limits are these, where `n` is the size of the render's
values (Values):

- steps: 2^20 + 2^6 x `n`, the steps of a `$rules` check, so a render's work is linear in its
  input
- bytes: 2^20 + 2^4 x `n`, at most 2^28, the bytes of a rule
- output: 2^24 bytes
- depth: 64

A caller asks for these limits with one choice, such as Rust's `Budget::Untrusted`, and never
computes `n`. A bytes limit above 2^28 counts as 2^28. A depth limit above 256 is an error before
rendering, and a panic in Rust. `laze gen`, over trusted templates and input, renders with 2^30
steps, 2^28 bytes, 2^28 bytes of output and depth 64.

The bytes limit bounds two things: the memory of the values that a render builds, and the span of
the values in memory that it validates (Cost). The memory it builds is at most about 6 bytes for
each byte counted (`program.md` Built values), so the largest limit, 2^28, allows about 1.5 GB.

A render runs in the free space of a work arena that its caller supplies, up to the arena's max. If
it needs more, it stops with the arena's `too_large` (`program.md` Cost). This error says nothing
about the template or its values. The caller discards the output so far, and may render again with
more memory.

Compiling has fixed limits:

- A set has at most 1024 sources (`a set has more than 1024 sources`, at no source). Their labels
  and texts hold at most 2^22 bytes together (`a.tmpl: the sources are larger than 4194304 bytes`,
  at the source that goes past the limit). Both are checked before any source is parsed.
- Blocks nest at most 100 deep (`blocks nest more than 100 deep`).
- In HTML mode, `svg`, `math`, `select` and `noscript` elements nest at most 100 deep in all (`svg,
  math, select and noscript elements nest more than 100 deep`), and a tag has at most 100 attributes
  (`a tag has more than 100 attributes`).
- The value that a `let` or `for` binds nests at most 250 deep
  (`this value may nest more than 250 deep`). The compiler bounds the depth by the value's type, or
  by the depth of its expression plus that of the variables it reads.
- A define holds at most 65535 values at once: its params, one for each `let` and three or four for
  each `for` around a node, and those that its expressions work with
  (`define f holds more than 65535 values at once`, at the define's name).
- A set compiles to a program of at most 2^23 bytes (`the template set compiles to more than a
  program holds`, at no source, `program.md` Templates).

So the value of a JSON hole nests at most 498 lists and maps deep: a variable at most 249 deep
inside an expression at most 249 deep. Nothing in a render recurses, so a render can't overflow a
runtime's stack.

### Cost

A render runs its set's program (`program.md` Templates). It pays rules R1 to R3 and bytes as any
run does (`program.md` Cost), and the charges of the template instructions below. Steps and bytes
count over the whole render and are never reset. A render starts in this order:

1. The func is found, and its count of arguments checked. Nothing is charged.
2. Each argument in memory is validated (`layout.md` Validation), as for a check.
3. `n` is summed (Values), and the limits are fixed.

   Steps 2 and 3 walk the arguments in order. They keep a count of bytes that is not part of what
   the render spends: 8 for each argument, before it is validated, the bytes of a string, and the
   span of a value in memory, once it is validated. The span is the bytes from the start of the
   value's lowest region of a byte or more to the end of its highest (`layout.md` Validation). It
   bounds the work of validating the value. If the count passes 2^28, or the caller's bytes limit if
   that is less, the render stops with `memory_limit`.
4. The arguments are bound, in order, under those limits. Each pays 1 step and 8 bytes. A string
   or a trusted text then pays R2 and its bytes. A value in memory is a reference, and pays nothing
   for the values in it.
5. The depth is checked. The func's define counts 1, so a depth limit of 0 stops every render with
   `define calls nest more than 0 deep`, after the arguments have paid.

A failure in these steps is an error before rendering, in no source. A stop in step 4 has the
message `cost_limit` or `memory_limit` alone. With the untrusted limits, binding pays at most `n`
steps and `n` bytes, so it fits unless `n` is past 2^28.

Then the export runs. Each template instruction costs:

| Instruction | Steps | Bytes |
| --- | --- | --- |
| literal text | R1, and R2 over its bytes | as Output writes |
| a hole of a string or an integer | R1, and R2 over a string | as Output writes |
| a JSON hole | R1, then per value of the walk 1 step, and R2 over a string, a map's string key, or an object's inline part and regions | as Output writes |
| `if` and `elif` conditions, `let`, reading a param or a value member, a `jump` | R1 | |
| a `for` | R1 to start, R1 to jump to its test, and R1 per test: once per iteration and once at the end | |
| a define call | R1 | |
| a define's end | R1 | 8, for a call whose output is a value |

A call whose output is a value charges the output to bytes as it writes it (Output). So the value
costs 8 and its bytes, and no steps beyond the instructions that wrote it. A streamed call writes to
the sink, and its output costs no bytes. The hole of a streamed call pays R1. `program.md` Host
calls states the cost of a host call.

In this example of a text-mode set, `items` is a param of the type `list<string>`, given n strings
of b bytes each in memory:

```
{% for x in items %}<li>{{ x }}</li>
{% end %}
```

```
0  load 0               1
1  forInit 1            1
2  jump 7               1
3  text #0  "<li>"      2                per iteration
4  load 3               1                per iteration
5  emit verbatim        1 + ceil(b/64)   per iteration
6  text #1  "</li>\n"   2                per iteration
7  forNext 1, 3         1                per iteration, and once more at the end
9  end                  1
```

These instructions take 3 + n(7 + ceil(b/64)) + 2 steps. Binding `items`, a reference, takes 1 step
more, and the 8 bytes that the render spends. The output is n(10 + b) bytes.

Two more examples follow. Each is the body of an export of an HTML-mode set, and each is a case of
`conformance/template/html.json`:

- `<p>{{ s }}</p>`, with `s` a param given the 32 bytes `<b> is 32 bytes with one escape.`. Binding
  `s` pays 1 step and R2, which is 1, and 8 and 32 bytes. Then `<p>` pays 2 steps, reading `s` 1,
  `</p>` 2 and the end 1. The hole pays 1 and R2 over the 32 bytes of `s`, though it writes 38. The
  total is 10 steps and 40 bytes.
- `{{ a() }}{{ a() }}`, beside `{% define a() %}<a href="{{ site.s }}">x</a>{% end %}`, with
  `site.s` a value of the 12 bytes `javascript:x`. Each hole streams its call. The call pays 1. Then
  the define runs: `<a href="` pays 2, reading `site.s` 1, its hole 2, `">x</a>` 2 and its end 1. It
  writes 34 bytes to the sink, which cost no bytes. The hole of the call pays 1. So each of the two
  holes pays 10, and the export's end pays 1. The total is 21 steps and 0 bytes. Each hole puts a
  report.

## Output

A render does no I/O. It writes its output, in order, to the sink of output that its caller supplies
(`interface.md` Sinks and sources), in pieces of at most 16 KiB. A piece may end inside a UTF-8
character. In HTML mode the render also puts each report, a value of `html.report`, to the sink of
reports (HTML mode, Reports), and goes on. If a sink refuses a piece or a report, the render ends
there. It reports the refusal, such as Rust's `RenderError::Refused`, and no error of its own.

The output that a render has written but not yet passed to the sink is pending. Literal text, a
hole, each write of a JSON hole and the end of the render pass pending bytes on in pieces once there
are 16 KiB of them. The end of the render also passes on the rest. So the pending bytes are never
more than 16 KiB and one write. Before a streamed call of a func that renders, all pending bytes are
passed on, so the func's writes follow them. Reports are in order among themselves. But a render
puts a report as soon as its hole is written, so a report may arrive before output that precedes its
hole.

A hole **streams** a call if its expression is a call of a define or of a func that renders, and the
hole writes the value as it is. Any such hole does so in text mode, and one in element content in
HTML mode. The callee then writes to the output as it renders. The export that a render starts at
streams too. The output of any other call is a value, which the expression may compare, concatenate,
pass on or write twice. That output is held until the call ends, and is charged to bytes as it is
written.

Each write is checked before it is made. If a write of L bytes would take the output past its limit,
the render stops, and none of the L bytes are written. Literal text and a hole of a string or an
integer are each one write. A JSON hole writes each value of its walk in turn, with a check for
each. So a value whose lists share one list many times stops at the first part past a limit. A
schema object is one write, measured before it is written (`program.md` Templates). In a call whose
output is a value, each write is checked against the bytes limit in the same way.

A render that fails has already passed on what it rendered before the error. A caller that must not
show part of a page keeps the output until the render succeeds. `laze gen` writes its file under a
temporary name, and renames it once the run succeeds.

## Errors

An error is one of:

- `label:line:col: message`, at a place in a source. `line` counts from 1, and a newline starts the
  next line. `col` counts bytes from the start of the line, from 1.
- `label: message`, in a source but at no place in it, such as `a.tmpl: duplicate source`.
- `member: message`, at a member of an interface of the set's package, or at a param of a member,
  such as `pages.order.o: param o is never used`.
- `message`, at none of these places, such as an error of the package's build.

A render past its steps or bytes fails with `cost_limit` or `memory_limit`, and a render past the
max of its work arena with `too_large`. The message is the code alone. The message of a failed call
is `code: name: message`, where the code is `call_failed` or `busy` (`interface.md` Calling a
member) or `argument_range`. Any other evaluation error has the message that cel-go has for it.

### Parsing

| Message | At |
| --- | --- |
| `a set has more than 1024 sources` (Limits) | no source |
| `the sources are larger than 4194304 bytes` (Limits) | the source that goes past, as `label: message` |
| `duplicate source` | the second source of a label, as `label: message` |
| `unclosed {{`, `unclosed {%`, `unclosed {#` | the tag's start |
| `unterminated string` | the string's quote |
| `unknown tag "x"` | the tag |
| `expected a tag name`, `expected a condition`, `expected a list`, `expected a value`, `expected an expression`, `expected a variable`, `expected a name`, `expected a param name`, `expected a type`, `expected "in"`, `expected "="`, `expected ":"`, `expected "("`, `expected ")"`, `unexpected "x"` | the byte where it was expected |
| `elif outside an if, or after its else`, `else outside an if, or after its else`, `end without a block to close` | the tag |
| `define is only allowed at the top level` | the tag |
| `only a define may be here` | outside every define, the first byte that isn't whitespace, or the `{{ }}`, `if`, `for` or `let` tag |
| `blocks nest more than 100 deep` | the tag |
| `block has no end` | the innermost open block's tag |

### Compiling

A compile runs these steps in order, and reports the errors of the first step that has any:

1. The package by itself: its one world and the members of its interfaces. The step reports one
   error.
2. Parsing. The step reports an error of the set's size alone (Limits), or the first error of each
   source.
3. The names and params of the defines, and the funcs of exports without a define. The step reports
   the first error of each define, and each func without a define.
4. The bodies of the defines. The step reports the first error of each define.
5. Lowering to the set's program. The step reports one error.

| Message | At |
| --- | --- |
| `P declares N worlds, and a template set's package declares one` | no source |
| `its type nests too deeply for a template`, `a func that a template calls has at most 16 params`, `a func that a template set exports has at most 16 params, and 8 that are not scalars`, `p is flags, which a template set's export can't take`, `a template set exports funcs, not values`, `a func that a template set exports ends with a sink of u8, and has no result` (text mode), `a func that a template set exports ends with a sink of html.html and a sink of html.report, and has no result` (HTML mode), `a template takes the trusted types of laze:html and no other`, `a template set takes no sink or source but its own`, `two exported interfaces have a func f`, `CEL can't call f` | the member |
| `invalid type "T"`, `no type x`, `no package shop`, `shop has no type x` (Types) | the type on a define's line |
| `pages.order: no define for the func order` | the member |
| `i18n names an imported interface` | the name |
| `f is a func of an exported interface, which gives its params`, `f is not a func of an exported interface: it needs its params` | the define's name |
| `syntax error: ...`, `type error: ...` | the expression's byte CEL names |
| `{{ }} needs a string, an integer or html, not T`, `a condition must be a bool, not T`, `a for loop's range must be a list, not T` | the expression |
| `f's argument a is of type T, which f can't take` | the argument |
| `CEL can't refer to x`, `x is bound twice`, `duplicate param x`, `f is defined twice` | the name |
| `function "f" is a builtin` | the define's name |
| `this value may nest more than 250 deep` | the expression |
| `define f holds more than 65535 values at once` (Limits) | the define's name |
| `the template set compiles to more than a program holds` (Limits) | no source |
| HTML mode's messages (HTML mode) | the byte the scanner can't take, or the hole or block |

The name and params of an export are in the package, so an error about one of them is at the member,
such as `pages.order.o`, and not at the define.

### Rendering

| Message | At |
| --- | --- |
| `pages.f takes N arguments, not M`, with its sinks counted, `pages.f's argument a is not of its type`, `pages.f's argument a is not a value of its type` | no source |
| `pages.f's argument a: code at offset N`, a value in memory that is not valid (`layout.md` Validation) | no source |
| `cost_limit`, `memory_limit`, `too_large` | the text, tag or expression, or the `for`'s list. No source for an argument's binding, or for a set whose program alone needs more memory than the work arena's max. |
| `call_failed: i.f: message`, `busy: i.f: message`, `argument_range: i.f: argument N: message` | the call |
| `the output is larger than N bytes`, of a streamed call of a func that renders | the call |
| an evaluation error | the expression, or inside a define the innermost expression |
| `the output is larger than N bytes` | the text or expression past it |
| `define calls nest more than N deep` | the call. No source for the export (Cost). |
| `JSON has no NaN or infinity`, `can't write JSON: code` | the JSON hole |

An error in writing the output somewhere is the caller's, such as `laze gen`'s
`can't write the output: ...`.

## HTML mode

A set in HTML mode writes HTML that is safe against injection from the values it writes. The
guarantee holds for the whole set. Its exports end with a sink of `html.html`, so its package does
not compile in text mode. To change those sinks to `u8` is to give up the guarantee.

The compiler runs a scanner over the literal text of each define, in order, after the whitespace
rule has removed lines. The scanner decides from the place of each hole how the hole writes, so a
render does not look at the context. An error is at the byte of literal text that the scanner can't
accept, or at the hole or block.

### Trusted types

The package `laze:html` declares three trusted types. A value of one is a string that someone
vouched for:

| Type | Contract |
| --- | --- |
| `html` | A fragment whose holes were escaped, starting and ending in element content. |
| `url` | A URL safe to navigate to. |
| `resourceUrl` | A URL the application controls and may load as code. |

No overload of a function or operator takes a trusted type. So string functions, `+`, `size` and
conversions don't apply to one, and no expression turns a string into one. `any` is not assignable
to a trusted type, so `[1, s][1]` can't stand for one. Trusted values pass through `? :`, `==`,
list, map and optional construction, `let`, `for` and the arguments of defines.

Only three things make a trusted value, and an application audits these:

- A call of a define, or of a func that renders, in HTML mode.
- A host function whose result is `html`, `url` or `resourceUrl`. The function is a constructor of
  that type.
- The host's constructors, for an argument of an export or the result of a host function:

| Constructor | Makes |
| --- | --- |
| `Html.escape(s)` | `html`: `s` escaped as element content escapes a string (Escapers) |
| `Url.sanitize(s)` | `url`: `s` if the scheme filter passes it, else `about:invalid#laze` |
| `Html`, `Url`, `ResourceUrl` `.knownToSatisfyContract(s)` | `s` as it is, of that type |

Each runtime names them in its own style, such as Rust's
`laze::html::Html::known_to_satisfy_contract`.

A trusted type is text. A schema never declares one inside a list, a map or an option. Only an
expression builds a list, map or option of trusted values.

### Scanner states

A hole or a block may sit only where the scanner is in one of these states:

| State | Where |
| --- | --- |
| element content | between tags |
| `title` or `textarea` content | up to `</title` or `</textarea`. Inside `svg`, `math`, `select` or `noscript`, also the elements that take only text (Literal text) |
| a start tag | after whitespace, between attributes |
| an attribute value | inside a `"` or `'` quoted value |
| a JSON script | the body of a `script` whose type is JSON, before its one hole |

Everything else lies within one piece of literal text, which is the text between two tags or holes:
a tag name, an attribute name, an unquoted value, an end tag, a comment, the doctype, and the bodies
of `style`, `iframe` and any `script` but a JSON script. So `<a href={{ u }}>`, `<h{{ n }}>` and
`<script>var u = "{{ x }}"</script>` are errors.

The body of each define starts and ends in element content. Each `if` arm, the empty `else` of an
`if` without one, and a `for` body end in the state they start in. That means the same open tag, an
attribute value of the same name, quote and kind, and the same open `svg`, `math`, `select` and
`noscript` elements. So `<input {% if d %}disabled {% end %}>` and
`<p class="a {% if c %}b{% end %}">` work.

After the closing quote of an attribute value, a hole, a block or the end of a block arm needs a
space before it. So `<input class="x"{% if c %} required{% end %}>` and
`<input {% if c %}x="1"{% end %}>` are errors.

After an `if`, the open tag has every attribute that any arm wrote. Each pass of a `for` starts
where the pass before it ended, so the scanner scans the body from what is known at both its start
and its end:

- A body that writes an attribute to the tag that it starts in is a `duplicate attribute` error,
  because each pass would repeat the attribute. A body that closes the tag and opens another may
  write attributes to the new tag.
- Every hole and block in the body is checked for each pass, also those of a loop inside it. So
  `<meta {% for x in l %}content="{% for y in l %}{{ s }}{% end %}"><meta http-equiv="refresh" {% end %}>`
  is an error: on the second pass the hole is in the `content` of a `meta` with `http-equiv`.
- A body that closes `<script type="application/json" ` and opens `<script type="importmap" ` leaves
  a script that is not a JSON script.

### Literal text

The author wrote the literal text, so it is written as it is. It follows these rules:

- In element content a `<` starts a tag (`<` and a letter), an end tag (`</` and a letter), a
  comment or `<!DOCTYPE html>`. Any other `<` is an error asking for `&lt;`. NUL, `<?` and
  `<![CDATA[` are errors. A doctype is `<!DOCTYPE`, whitespace, `html`, optional whitespace and
  `>`, in any ASCII case.
- Whitespace is the bytes 09, 0A, 0C, 0D and 20. A tag name ends at whitespace, `/` or `>`, and
  names compare ignoring ASCII case. Inside a tag, `=` needs an attribute name before it in the
  same text, and an attribute may not appear twice in a tag. In a `meta`, `http-equiv` comes before
  `content`. An end tag holds only its name and whitespace before `>`.
- A comment runs from `<!--` to `-->` or `--!>`, or is `<!-->` or `<!--->`. It is written as it is
  and holds no hole.
- `style`, `iframe` and `script` bodies are literal and end at the first `</style`, `</iframe` or
  `</script`, ignoring ASCII case. A `script` body, a JSON script's literal JSON too, may not
  contain `<!--`. `/>` doesn't end an HTML element, so `<script/>` opens a body.
- `xmp`, `noembed`, `noframes`, `plaintext`, `listing`, `frameset` and `frame` are errors.
- The scanner tracks `svg`, `math`, `select` and `noscript` elements as they open and close. An end
  tag of one must close the innermost that is open, so `<svg><math></svg>` and a lone `</svg>` are
  errors. `<svg/>` and `<math/>` open nothing, because a browser closes them at once. At most 100
  are open at once. Inside them `script`, `style`, `iframe` and `template` start tags are errors.
  Inside a `template` a browser ignores the end tags of the elements around it.
- Inside those four elements a browser may read `title`, `textarea`, `desc`, `foreignObject`, `mi`,
  `mo`, `mn`, `ms`, `mtext` and `annotation-xml` as markup or as text. So their content holds no `<`
  but that of their end tag. If the innermost of the four is `svg` or `math`, `/>` closes all of
  these but `title` and `textarea` at once, so `<svg><desc/><rect/></svg>` works. A browser that has
  left the `svg` for HTML reads `<title/>` and `<textarea/>` as the start of their text, so
  `<svg><title/><rect/></svg>` is an error.
- With scripting on, a `noscript` body is text up to the first `</noscript`. So inside a `noscript`
  no other `</noscript` may appear, no piece of literal text may end in the start of one, and
  `noscript` doesn't nest.
- At the start of a `template`'s content, a `<col>` makes a browser ignore every later start tag but
  `col` and `template` until `</template>`. The browser would then read the body of a `title`,
  `textarea` or raw element as markup. So a `<col>` there is an error. Write `<colgroup>` before it.
  Text, end tags and the start tags that a browser takes as in a head (`base`, `basefont`,
  `bgsound`, `link`, `meta`, `script`, `style`, `title`) do not end the start. The scanner assumes
  that it is at the start after `</template>`, after an `html` hole, and at the start of a define's
  body.
- Literal `on*` handlers and `javascript:` URLs are allowed, because the author wrote them.

### Holes

The type of a hole and its place determine how it writes. `text` is a string or an integer:

| Where | `text` | `html` | `url` | `resourceUrl` |
| --- | --- | --- | --- | --- |
| element content | escaped | as it is | escaped | escaped |
| element content inside `svg`, `math`, `select` or `noscript` | escaped | error | escaped | escaped |
| `title` and `textarea` content | escaped | error | escaped | escaped |
| a plain attribute value | escaped | error | escaped | escaped |
| the start of a URL attribute value | scheme filter, then normalised | error | normalised | normalised |
| later in a URL attribute value | component | error | error | error |
| the start of a resource URL attribute value | error | error | error | normalised |
| later in a resource URL attribute value, after a start that fixes the origin | resource component | error | error | error |
| a JSON script | JSON | JSON | JSON | JSON |
| anywhere else | error | error | error | error |

An integer is its decimal text. Any other type is an error everywhere but a JSON script, such as
`{{ }} in element content needs a string, an integer, html, url or resourceUrl, not bool`.

### Escapers

Every escaper works on the UTF-8 bytes of a value. Letters and digits are ASCII letters and digits,
and only ASCII letters compare without case. No runtime folds other characters, so `httpſ:` and
`ｍａｉｌｔｏ:` are not schemes. `conformance/template/escape.json` tests each escaper with every ASCII
byte, and `escape-corpus.json` with a corpus of generated values.

- **Escaped** writes `&` `<` `>` `"` `'` as `&amp;` `&lt;` `&gt;` `&#34;` `&#39;`, and NUL and ESC
  (1B) as U+FFFD.
- **The scheme filter** looks at the value up to the first of `:`, `/`, `?` and `#`. If that is a
  `:`, the text before it must be `http`, `https`, `mailto` or `tel`, in any ASCII case, with
  nothing trimmed, so ` javascript:` and `java\tscript:` fail. A value that fails is written
  `about:invalid#laze` and reported.
- **Normalised** copies letters, digits, `-._~!#$*+,/:;=?@[]` and `%` followed by two hex digits
  of either case, writes `&` as `&amp;`, and writes every other byte as `%` and two lowercase hex
  digits.
- **Component** copies letters, digits and `-._~`, and writes every other byte as `%` and two
  lowercase hex digits, so `/search?q={{ q }}` takes any string.
- **Resource component** copies a value of `[A-Za-z0-9._~-]*` that doesn't start with `.`. Any
  other value is written `laze-invalid` and reported.

### URL values

A hole can't make a scheme together with the literal text of a URL value. These rules hold in the
value before its first literal `/`, `?` or `#`:

- A `:` after a hole is an error, so `{{ s }}://{{ h }}/` is an error.
- A literal scheme other than `http`, `https`, `mailto` and `tel`, compared ignoring ASCII case,
  forbids holes, so `javascript:{{ s }}` is an error.
- `&` must be written `&amp;`, so a character reference can't hide a `:`.

A hole at the start of the value is the URL. A hole after literal text or another hole is a
component. A resource URL with a component hole needs literal text before its first hole that fixes
the origin, ignoring tab, newline and carriage return. That text is one of these:

- a path from the root whose second character isn't `/`, `\` or `&` (`/x`, not `/` or `//x`)
- `http://` or `https://` in any ASCII case, a host of letters, digits, `.`, `-`, `:`, `[` and `]`,
  and a `/`

A URL value holds no block.

### Attributes

An attribute's kind comes from its lowercased name after stripping `data-`, or else one `ns:`
prefix with a nonempty `ns`:

| Kind | Names |
| --- | --- |
| no hole | `style`, `srcdoc`, `srcset`, `imagesrcset`, `ping`, `integrity`, `sandbox`, `allow`, `csp`, `http-equiv`, `charset`, `is`, `attributename`, `bind`, `script`, `hx-sse`, `hx-ws`. `type` on `script`, `link`, `object`, `embed`. `rel` and `as` on `link`. `content` on a `meta` with an earlier `http-equiv`. A name with a character outside `[a-z0-9-]`, such as `@click` or `:href`. Names starting `on`, `xmlns`, `x-`, `v-`, `ng-`, `ng:`, `wire:`, `hx-on`, `hx-vals`, `hx-vars`, `hx-headers`, `hx-request`, `hx-trigger`, before or after the prefix is stripped. Every attribute of `animate`, `set`, `animatemotion` and `animatetransform`. |
| resource URL | `script` `src` and `href`. `link href`, unless an earlier literal `rel` holds only tokens that load nothing (below). `iframe`, `frame` and `embed` `src`. `object` `data` and `codebase`. `base href`. `hx-get`, `hx-post`, `hx-put`, `hx-patch`, `hx-delete`, `sse-connect`, `ws-connect`. Every URL attribute on or inside `svg` or `math`. |
| URL | `href`, `src`, `action`, `formaction`, `cite`, `poster`, `background`, `data`, `manifest`, `icon`, `longdesc`, `usemap`, `profile`, `classid`, and any name containing `src`, `uri` or `url` |
| plain | the rest |

A framework runs the value of many of the attributes in the first row as script: Alpine, Vue,
AngularJS, Livewire, htmx, Knockout (`data-bind`) and hyperscript (`script`, `data-script`, `_`).
htmx also loads the URLs of `hx-get` and the attributes like it into the page as HTML that may hold
scripts, so they are resource URLs. This list does not cover every framework. If an application uses
another framework that runs an attribute, a hole in that attribute is escaped as text, and that does
not make it safe.

A hole in an attribute of the first row is an error, such as `{{ }} can't be in attribute onclick of
<a>`. `link href` is a URL when an earlier literal `rel`, split at whitespace, holds only
`alternate`, `author`, `bookmark`, `canonical`, `help`, `license`, `me`, `next`, `prev` and
`search`, on every path through the blocks before it.

### JSON scripts

A `script` is a JSON script when the value of its literal `type` attribute is `application/json` or
`application/ld+json`, with leading and trailing whitespace removed and ASCII case ignored, as the
browser reads it. A script of any other type (`module`, `text/javascript`, an empty type,
`importmap`, `speculationrules`, `application/json; charset=utf-8`, an unknown type) or of none has
no hole. A `type` written in a block makes a JSON script only if every path writes such a type. The
end of a `for` body is one of those paths.

The body of a JSON script is literal JSON, or one hole with only JSON whitespace (09, 0A, 0D and 20,
not form feed) around it, then `</script>`. It holds no block and no other literal text. The hole
accepts a value of any type and writes it as compact JSON:

- `bool` and `string` as JSON writes them, escaping `"`, `\` and the controls below U+0020
  (`\b` `\f` `\n` `\r` `\t`, else `\u00xx`).
- an integer as a number up to 2^53 - 1 in magnitude, else as a string of its decimal digits, as
  `json.md` writes `s64` and `u64`.
- a float as `json.md` Floats writes it, with `-0` for negative zero. NaN and the infinities end
  the render (`JSON has no NaN or infinity`).
- a list as an array.
- a map as an object, in its order, with each key's text as the member name (`1`, `true`). Its
  keys are of one key type (`rules.md` Types), so no two have the same name.
- an optional as `null` or its value.
- `html`, `url` and `resourceUrl` as strings.
- a schema object as the JSON codec writes it (`json.md`), where an `f64` NaN is `"NaN"`. A list or
  map in memory is written item by item, as above.

In that JSON, `<`, `>`, `&`, U+2028 and U+2029 are written `\u003c`, `\u003e`, `\u0026`, `\u2028`
and `\u2029`. They can only be in a string, where the escape means the same character. So the value
can't end the script or open a comment, and `JSON.parse` of the body gives the same JSON.

### Reports

A filter that replaces a value doesn't stop the render. The render puts a report to its sink of
reports, so the application can log it. A report is a value of `html.report` (`html.json`). It holds
the label, line and column of the hole, as in the place of an error, and the filter. The message of
each filter is:

| Filter | Message |
| --- | --- |
| `url` | `a URL with a scheme other than http, https, mailto or tel, written as about:invalid#laze` |
| `resourceComponent` | `a resource URL component other than [A-Za-z0-9._~-]* without a leading dot, written as laze-invalid` |

A report is displayed as an error is, `label:line:col: message`. A hole reports each time that it
writes, so a define called twice reports twice. `Url.sanitize` reports nothing.
