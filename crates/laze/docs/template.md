# Templates

A small template language whose expressions are CEL. It looks like Jinja and Go's
`text/template`. Templates are type-checked before they render, so a misspelled field is
an error at compile time, with its source, line and column, not a missing value in the
output.

laze `spec/template.md` is the language: sets and their packages, syntax, the whitespace rule,
expressions, defines, values, imported interfaces, limits, output, errors, formatting and HTML
mode. This guide is the Rust API.

## A template set

A set is a package and sources, compiled in a `Mode`: `Mode::Text` writes text as it is, and
`Mode::Html` escapes each hole for where it sits in the HTML. The package is a laze schema document.
A world of it imports the interfaces whose values and funcs the set reads, and exports the
interfaces whose funcs its defines implement, one define per func, of the func's name. Each such
func ends with the set's sinks: a sink of `u8` in text mode, or in HTML mode a sink of `html.html`
for the output and a sink of `html.report` for the reports. The sources are texts with labels, and
hold only defines.

```json
{
  "$schema": "laze:schema",
  "$package": "example:pages",
  "$use": { "shop": "example:shop", "html": "laze:html" },
  "site": { "$type": "interface", "store": "string" },
  "pages": {
    "$type": "interface",
    "page": {
      "$type": "func",
      "params": {
        "title": "string",
        "order": "shop.order",
        "out": { "$type": "sink", "of": "html.html" },
        "reports": { "$type": "sink", "of": "html.report" }
      }
    }
  },
  "web": { "$type": "world", "imports": ["site"], "exports": ["pages"] }
}
```

```
{% define page %}
<h1>{{ site.store }}: {{ title }}</h1>
{% for item in order.items %}
{{ line(item) }}
{% end %}
{% end %}

{% define line(i: shop.item) %}<p>{{ i.name }}</p>{% end %}
```

`laze gen -t templates/rust` writes the views of the package, `pages.rs`, as of any other. They
hold a trait for each interface, `implement_<interface>` to make host code an `Implementation`, and
a typed client of each. With them:

```rust
use laze::Budget;
use laze::html::Report;
use laze::link::{Arg, Call, CallError, Refused, Text};
use laze::templates::{compile, Instance, Mode, Set};
use laze::view::{self, Arena};

struct Site;

impl pages::Site for Site {
    fn store(&self, mut out: view::MutOf<'_, view::Str<'static>>) -> Result<(), CallError> {
        out.set("Corner shop");
        Ok(())
    }
}

// Once. Instance::new reads each value the set uses, here.
let mut diagnostics = |d: &laze::templates::Diagnostic| {
    eprintln!("{d}"); // each error and warning
    Ok(())
};
let program = compile(Mode::Html, pages::PACKAGE, &[("pages.tmpl", source)], &mut diagnostics)?;
let set = Set::load(&program, &[pages::PACKAGE])?;
let site = pages::implement_site(&Site);
let instance = Instance::new(&set, &[&site])?;
let export = instance.export("pages").unwrap();
let page = export.func("page").unwrap();

// Per request: decode the values, then render a func of the export.
let mut arena = Arena::new();
let off = laze::json::decode(shop::TYPE_ORDER, body, &mut arena)?;
let order = view::View { mem: arena.as_bytes(), off };
let mut html = Vec::new(); // the output, appended as it comes
let mut reports = |v: view::View<'_>| -> Result<(), Refused> {
    eprintln!("{}", Report(v)); // a URL hole's value was replaced
    Ok(())
};
let mut args = [Arg::Text(Text::String("Your order")), Arg::Value(order), Arg::Sink(&mut html), Arg::Values(&mut reports)];
let mut work = Arena::new(); // working memory; keep one per thread
page.render(&mut work, &mut args, Budget::Untrusted)?;
```

An `Export` is an `Implementation` of its interface too. `pages::PagesClient::new(&export)?` calls
it with typed arguments and sinks, `client.page("Your order", shop::Order(order), &mut html,
&mut reports, &mut call)`. Another set whose world imports `pages` links to it the same way, as
its implementation of `pages`. A render of a set renders the sets it links to inside it, in a call
arena the work arena keeps.

## Compiling

`laze compile -t pages -use shop.json -o pages.laze` compiles the set of a directory, its
`package.json` and `*.tmpl` files, to the file `Set::load` takes. An application that only loads
sets needs no feature `compile`. One that compiles them itself calls these:

- `compile(mode, package, sources, diagnostics) -> Result<Vec<u8>, CompileError>` type-checks a
  set in `mode` and returns its program, a `program.json#program` value in a `.laze` file that
  holds only it. `package` is the set's package, from its views or a `schemas::build`. `sources`
  are pairs of a label and a text. It writes each error to `diagnostics`, or each warning of a set
  without errors, and fails with `CompileError::Invalid` if there was an error. The errors are the
  package's error alone, or else each source's first parse error, or else the first error of each
  define. An error in any define's name or params keeps the bodies from being checked. The
  warnings name each param, `let` and loop variable no expression reads, but one named `_`, and
  each define that is not an export and that no other define calls.

## Rendering

- `Set::load(program, packages)` binds a program to every package of its set, in any order. It
  fails with a `laze::LoadError` if the bytes are not a program of this version, a package's own
  program is not, or a package the program links is not given. It trusts the program to be what
  `compile` gave. One changed since may panic, not stop, or render anything, so load only programs
  you compiled or whose source you trust. `Set::imports` are the interfaces its world imports and
  uses, and `Set::exports` those it exports.
- `Instance::new(&set, implementations)` links the set to an `Implementation` of each interface it
  imports, in any order, and reads each value member the set uses once, which it validates. It
  fails with an `InstanceError`: an interface without an implementation, or a value that fails or
  is not valid.
- `Instance::export(name)` is the `Export` of the interface `name` the world exports.
- `Export::func(name)` is the `Func` of the interface named `name`.
- `Func::render(&mut work, args, budget) -> Result<Spent, RenderError>` renders the func
  with an `Arg` for each of its params, its sinks last, at most
  `MAX_PARAMS` before them, in
  the free space of the work arena `work`, and leaves the values it holds as they were. It gives
  the steps and bytes it spent, and so does each `RenderError` but `Arena` and `Refused`. A warm
  render allocates nothing. A render that needs more than the work arena's max fails with
  `RenderError::Arena`, code `too_large`, which is not a verdict on the values. It may have written
  output already, which the caller discards before it renders again in an arena with a larger max.
  The work arena must not hold an argument's memory.
- Calls of host code cost what docs/cel.md says, from the render's steps and bytes. Calls of
  defines cost only the work they do. Only define calls count toward `Limits::depth`, the func a
  render starts at among them.
- `Arg::Value(View { mem, off })` is a value read in place. Every render validates its bytes first,
  whatever its `Budget`, each time it is given. Each time, the bytes it spans, from its lowest
  region to the end of its highest, count toward the bytes limit. `laze::json::decode_pointer` gives the
  JSON Pointer of a decode error.
- A value of a trusted type of `laze:html` is a `laze::html::Html`, `Url` or `ResourceUrl`. A
  dynamic call gives its text as `Arg::Text`, and the param's type gives it its trust. Host code
  allocates one through `HtmlRef::escape`, `UrlRef::sanitize` or `known_to_satisfy_contract` (the
  spec's HTML mode, Trusted types), and sets a field to it.

**Threads.** A loaded `Set` and an `Instance` hold no render state and are `Send` and `Sync`, so
several threads may render one set at once, each in a work arena of its own. Each render keeps its
own state: the values it binds, its working memory and what it spent.

## Limits

`laze::Limits { steps, bytes, output, depth }` are the spec's limits (Limits), passed per render
as `laze::Budget::Fixed(limits)`, as a check takes them. `Budget::Untrusted` gives the spec's defaults for values from an
untrusted sender, `Limits::untrusted(n)`, with `n` the size of the render's values (the
spec's Values): 8 for each value, and an object's region bytes, a list's or map's in memory
elements and the regions they lead to, and a string's bytes. The spec's Cost says what
counts as steps and bytes, and how the bytes limit bounds a render's memory. A `bytes` limit
above 2^28 counts as 2^28. `depth` is at most `templates::MAX_DEPTH` (256), and `render`
panics past it.

## Errors

`render` fails with a `RenderError`. `Limit { limit, at, spent }` is a render past a limit, whose
`link::Limit` says which. `Arena` is a work arena whose max is too small, `Refused` is a sink that
refused a write or a report, and `Failed { error, spent }` is any other. Every other error of compiling and
rendering is a `templates::Error { at, message }`. `at` tells where it is, and the error displays
it before the message:

| `At` | Display |
| --- | --- |
| `Package(member)`, a member of an interface of the set's package, or a param of one | `pages.page.title: message` |
| `Source(label)`, a source as a whole | `pages.tmpl: message` |
| `Place { label, line, col }` | `pages.tmpl:3:7: message` |
| `None`, such as an argument a render was not given | `message` |

## Output

A render writes its output to its sink of output, a `link::Sink` such as a `Vec<u8>` or a closure,
in writes of at most `templates::CHUNK` (16 KiB) bytes. Where the output is cut has no meaning. In
HTML mode, a value a URL filter replaced puts a `laze::html::Report` to the sink of reports, with
its hole's place and the `Filter`, and the render goes on. A sink that returns `Err(Refused)` stops
the render, which returns `RenderError::Refused`. Escaping writes into the work arena, with no
string per hole.

The output is in order, and so are the reports. A report comes as soon as its hole is written, which
may be before output that precedes the hole, since output is held until a write is full. Its
`label`, `line` and `col` say which hole it is of.

A hole whose expression is a call of a define, or of a func that renders such as another set's
export, writes the callee's output straight to the sink, without holding it. A call anywhere else
is a value.
