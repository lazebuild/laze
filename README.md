<div align="center">

<img src="https://laze.build/laze.svg" alt="Laze" width="96">

# Laze

**Bounded, typed values, read and written in place.**

[Website](https://laze.build) · [Get started](#get-started) · [Reference](https://docs.rs/lazebuild) · [Specification](https://github.com/lazebuild/laze/tree/main/spec) · [Examples](https://github.com/lazebuild/laze/tree/main/examples)

</div>

Laze keeps the values of a request in an arena, a buffer with a byte limit. A schema gives their types
and their rules, and generated code reads and writes each field where it is. A value decoded from JSON or
CBOR is checked, rendered as HTML and passed to a Wasm guest as the bytes that it is, without a conversion.

This repository has the specification, the library for Rust and the `laze` tool. Laze is also a library for
[Go](https://github.com/lazebuild/laze-go), [TypeScript](https://github.com/lazebuild/laze-es) and
[Swift](https://github.com/lazebuild/laze-swift).

## Get started

Add the library to your crate, and install the tool:

```sh
cargo add lazebuild@0.1.0-rc.1          # `laze` in Rust code
cargo install lazebuild-cli@0.1.0-rc.1  # the command `laze`
```

Describe your types in `schema.json`:

```json
{
  "$schema": "laze:schema",
  "$package": "example:hello",
  "user": {
    "$type": "record",
    "name": { "$type": "string", "$rules": ["required", "maxLength(32)"] }
  },
  "reply": {
    "$type": "record",
    "greeting": "string"
  },
  "greeter": {
    "$type": "interface",
    "greet": { "$type": "func", "params": { "who": "user" }, "result": "reply" }
  },
  "guest": { "$type": "world", "exports": ["greeter"] }
}
```

Generate their Rust code, the module `src/hello.rs`, with the templates of the version that your crate uses:

```sh
templates=$(cargo metadata --format-version 1 | jq -r '.packages[] |
  select(.name == "lazebuild").manifest_path | sub("Cargo.toml$"; "templates/rust")')
laze gen -t "$templates" -o src schema.json
```

Then decode a user, check it, and encode a reply:

```rust
#[allow(dead_code)]
mod hello;

use std::error::Error;

use hello::{Reply, UserRef, TYPE_REPLY, TYPE_USER};
use laze::values::Rules;
use laze::view::Arena;
use laze::{json, Budget};

fn main() -> Result<(), Box<dyn Error>> {
    let rules = Rules::new(TYPE_USER)?;
    let reply = greet(&rules, br#"{"name": "Ada"}"#)?;
    println!("{reply}"); // {"greeting":"Hello, Ada"}
    Ok(())
}

fn greet(rules: &Rules, request: &[u8]) -> Result<String, Box<dyn Error>> {
    // A server keeps these for each thread, and clears `arena` for each request.
    let mut arena = Arena::new(); // the request and its reply
    let mut work = Arena::new(); // scratch space for the check and the encoder

    // Decode the JSON into the arena.
    let offset = json::decode(TYPE_USER, request, &mut arena)?;
    let user: UserRef = arena.ref_at(offset);

    // Check the rules of the schema.
    let mut broken = None;
    rules.check(&mut work, arena.get(user).0, &mut |violation| {
        broken = Some(format!("{}: {}", violation.path(), violation.message()));
        Ok(())
    }, Budget::Untrusted)?;
    if let Some(message) = broken {
        return Err(message.into());
    }

    // Build the reply. Allocate what a field points to, then set the field.
    let reply = arena.alloc::<Reply>()?;
    let greeting = format!("Hello, {}", arena.get(user).name());
    let greeting = arena.alloc_str(&greeting)?;
    arena.at(reply).set_greeting(greeting);

    let mut text = Vec::new();
    json::encode(&mut work, TYPE_REPLY, arena.get(reply).0, &mut text)?;
    Ok(String::from_utf8(text)?)
}
```

A user without a name fails with `/name: value is required`. While you build a value, only an allocation can
fail, when its arena is full. `Arena::with_max(1 << 20)` holds at most 1 MiB, which bounds what a request
and its reply can take.

## Lists

A list is allocated and then set, as a string is. `Arena::build` makes one of a length that is not known yet:

```rust
let authors = arena.alloc_list::<Author>(2)?;
for (i, name) in (0..).zip(["Pratchett", "Gaiman"]) {
    let name = arena.alloc_str(name)?;
    arena.at(authors.at(i)).set_family_name(name);
}
arena.at(book).set_authors(authors);

for author in arena.get(book).authors() {
    println!("{}", author.family_name());
}
```

[Generated Rust](https://github.com/lazebuild/laze/blob/main/crates/laze/templates/rust/README.md) has every type
of a schema, and how to read and write it.

## CBOR

`laze::cbor` reads and writes a value as CBOR (RFC 8949), a compact binary format with libraries in most
languages. A string comes after its length and is copied whole, and a number is binary, so no digits are parsed.
It has the funcs that `laze::json` has:

```rust
use laze::cbor;

let mut data = Vec::new();
cbor::encode(&mut work, TYPE_REPLY, arena.get(reply).0, &mut data)?;
let offset = cbor::decode(TYPE_REPLY, &data, &mut arena)?;
```

This is the map form. It names each field, so other CBOR libraries can read it. When both sides have the schema,
leave the names out with the array form, which is the smallest and the fastest:

```rust
use laze::cbor::{EncodeOptions, Form};

const COMPACT: EncodeOptions = EncodeOptions::new().form(Form::Array);

COMPACT.encode(&mut work, TYPE_REPLY, arena.get(reply).0, &mut data)?;
```

A decoder takes both forms.

A small record is 39 bytes in the map form and 18 in the array form. On an Apple M2 it decodes in 98 and 65 ns
([benchmarks](https://github.com/lazebuild/laze/blob/main/docs/benchmarks.md)).

## Interfaces

A schema declares funcs too, in interfaces. For `greeter`, the generated code has the trait `Greeter`, which
your code implements, and `GreeterClient`, which calls any implementation of it:

```rust
struct Host;

impl Greeter for Host {
    fn greet(&self, who: User<'_>, out: &mut Arena, result: Ref<Reply<'static>>) -> Result<(), CallError> {
        let greeting = out.alloc_str(&format!("Hello, {}", who.name()))?;
        out.at(result).set_greeting(greeting);
        Ok(())
    }
}
```

```rust
let host = implement_greeter(&Host);
let client = GreeterClient::new(&host)?;
let mut results = Arena::new(); // one for each thread

for user in users {
    results.clear();
    let reply = client.greet(user, &mut Call::new(&mut results))?;
    println!("{}", results.get(reply).greeting());
}
```

Clear the result arena before each call. A call adds its result to the arena, so earlier results stay until you
clear it.

The caller does not know what runs the func. It is host code here, and it may be a template or a Wasm guest.

## Templates

A template is a func of an interface whose code is text with expressions:

```html
{% define home %}
<h1>{{ reply.greeting }}</h1>
{% end %}
```

`laze compile` checks a set of templates against the schema that declares their funcs, and writes them to one
file, which a program loads:

```sh
laze compile --html -t templates -use schema.json -o pages.laze
```

```rust
let set = Set::load(FILE, &[pages::PACKAGE])?;
let instance = Instance::new(&set, &[])?;
let export = instance.export("pages").expect("an export of the set's world");
let pages = PagesClient::new(&export)?;

// The page goes to `page`, so the call needs only scratch space.
pages.home(reply, &mut page, &mut reports, &mut Call::new(&mut work))?; // <h1>Hello, Ada</h1>
```

A set of HTML templates escapes each value for its place in the page. A render that takes too many steps or
too much memory stops at a limit.
[`examples/pages`](https://github.com/lazebuild/laze/tree/main/examples/pages) is the whole program. `laze gen`
runs templates too, so a set of your own can generate any code from a schema.

## Wasm guests

A guest serves the interfaces that a world exports. With the feature `guest`, the generated code has a macro
that exports them:

```rust
hello::export_guest!(Host);
```

A host calls the guest with the same `GreeterClient`. The library has no Wasm engine, so a host brings its own.
[`examples/bookstore`](https://github.com/lazebuild/laze/tree/main/examples/bookstore) has a guest and a host
on wasmtime.

## Documentation

- [docs.rs/lazebuild](https://docs.rs/lazebuild): the library, with an example of each step, schemas that a
  program reads at run time among them
- [Generated Rust](https://github.com/lazebuild/laze/blob/main/crates/laze/templates/rust/README.md): what
  `laze gen` writes for each type
- [The tool](https://github.com/lazebuild/laze/blob/main/crates/laze-cli/README.md): `laze gen`, `laze check`
  and `laze compile`
- [Templates](https://github.com/lazebuild/laze/blob/main/crates/laze/docs/template.md) and
  [their expressions](https://github.com/lazebuild/laze/blob/main/crates/laze/docs/cel.md)

The specification has a file for each part:
[schemas](https://github.com/lazebuild/laze/blob/main/spec/schema.md),
[the layout of a value](https://github.com/lazebuild/laze/blob/main/spec/layout.md),
[JSON](https://github.com/lazebuild/laze/blob/main/spec/json.md),
[CBOR](https://github.com/lazebuild/laze/blob/main/spec/cbor.md),
[rules](https://github.com/lazebuild/laze/blob/main/spec/rules.md),
[templates](https://github.com/lazebuild/laze/blob/main/spec/template.md),
[interfaces](https://github.com/lazebuild/laze/blob/main/spec/interface.md),
[Wasm calls](https://github.com/lazebuild/laze/blob/main/spec/abi.md),
[compiled programs](https://github.com/lazebuild/laze/blob/main/spec/program.md) and
[the `.laze` file](https://github.com/lazebuild/laze/blob/main/spec/bundle.md).

## Contributing

`cargo test --workspace` runs the tests.
[`CONTRIBUTING.md`](https://github.com/lazebuild/laze/blob/main/CONTRIBUTING.md) has the parts of this
repository, the builds of the libraries and of a release, and how to change a built-in schema.

## License

[MIT](https://github.com/lazebuild/laze/blob/main/LICENSE).
[`LICENSE-THIRD-PARTY`](https://github.com/lazebuild/laze/blob/main/LICENSE-THIRD-PARTY) has the licenses of
the parts that come from other projects.
