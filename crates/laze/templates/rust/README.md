# Rust views

`laze gen -t templates/rust -o src schema.json` writes a `no_std` module of views over
`laze::view` for each package of the build, `src/<name>.rs` for the package `example:<name>`, for a
crate that depends on `lazebuild` (`default-features = false` is enough). It takes no parameters. An
application that doesn't use every view declares each module with `#[allow(dead_code)]`. A package
that uses others also takes, per use, `-use file`, and `-L name=location`, the Rust path of the used
package's generated module (`crate::api`), for one it does not write. A module it writes is used as
`super::<name>`, so the modules of one build are siblings. `_` goes after a keyword
(`src/type_.rs` for `example:type`). `package.json` is the generator's package.
`main.tmpl` holds the funcs `path` and `main`, which writes the module, `interfaces.tmpl` the code of
its interfaces and `worlds.tmpl` the guest code of its worlds. `defs.tmpl` holds the defines of the
layout's types, and `names.tmpl` those that make a Rust name of a schema's. Other template sets reuse
them to name the same items, as `crates/laze-gencheck/walk.tmpl` does.

The views of a template set's package are its typed API. `implement_<interface>` makes the host
code of an interface its world imports an `Implementation`, which `laze::templates::Instance::new`
links the set to, and `<Interface>Client` calls an export, since a `laze::templates::Export` is an
`Implementation` too. Another set links to an export the same way.

## What it generates

- `BUNDLE`, the schema's `.laze` file (laze `spec/bundle.md`), its document, layout and compiled
  rules in one arena: the file `laze gen` writes beside the module (`views.laze` for `views.rs`,
  since `main.tmpl` reads `input.embed`), read with `include_bytes!`. `SCHEMA_HASH` is the schema's identity.
- `SCHEMAS`, a `static` array of `laze::Linked<'static>`: the schemas the schema imports, directly
  or not, once each, each after those it imports, then the schema. Each import is copied from the
  `SCHEMAS` of a package the schema uses, with its imports' places in this array. The schema is
  `BUNDLE` read in place by `laze::Linked::embed`, which fails the build on a file of another
  version than `laze` reads. Static data, with no init and no `unsafe`. It is
  `#[rustfmt::skip]`, one schema a line.
- `PACKAGE`, a `const laze::Package<'static>`: the schema, the last of `SCHEMAS`.
- Per declared type `t`, `TYPE_T` (`TYPE_GIVEN_NAME` for `givenName`), a
  `const laze::Type<'static>`. It is the `Type` that `laze::json::decode(TYPE_BOOK, text, arena)`,
  `TYPE_BOOK.validate(work, View { mem, off })` and `laze::values::Rules::new(TYPE_BOOK)` take.
  `Rules::new` fails with a `LoadError` if `laze gen` wrote a file it needs with a program of
  another version. Declared names are camelCase, so these never collide.
- Per import, `use <location> as <alias>;`, with `<location>` from `laze gen`'s `-L name=location`, or `super::<name>` for a package the run writes,
  and a `const` assertion that the import's `SCHEMA_HASH` is the one this file was generated
  against: when the import changes, this file fails to build until regenerated.
- A record, tuple, variant, result or flags type, declared or reached from a declared type, other
  than a map's entry (a `Pair`), is a call of `laze::view_struct!` and an `impl` block for each of
  its two views. The macro defines the read view `T<'a>(pub View<'a>)`, which is `Copy` and
  implements `Elem`, `Typed` (its node) and `Debug`, the write view `TMut<'a>(pub Place<'a>)`, and
  `impl Family for T<'static>`, which links them. The accessors are plain methods in the `impl`
  blocks.
  - An accessor names its field or case by its index, as in `self.0.read::<view::Field<Self, 1>, _>()`.
    The compiler takes the offset from the layout in the `.laze` file, and so does the macro with the
    size and the alignment. An accessor of another type than the field's does not compile where it is
    used.
  - `Debug` takes the names from the schema, so it shows `profile { givenName: "Ann" }`.
    `laze::Type::debug` shows a value of any type the same way, without generated code.
  - Records and tuples have an accessor per field.
  - Variants have only `case()`, returning `enum TCase` with a Rust variant per case, holding its
    payload. Results have only `get()`, returning `Result`.
  - Flags have a `bool` accessor per flag.
  - Write views have no methods of their own, only one per field, case or flag (`docs/api.md`
    Naming fields). A field stored inline, a record, tuple, variant, result, flags, fixed-length
    list or option, is `x(&mut self)`, returning its write view. Any other field has
    `set_x(v)`, which can't fail: a number, `bool`, `char` or enum takes its value, a string a
    `laze::view::StrRef`, a list a `ListRef`, a map a `MapRef` and a box a `Ref`, each allocated
    first in the same arena. Each case has `set_x`, which selects it and takes its payload the
    same way, or returns the payload's write view. Each flag has `set_x(bool)`.
- An enum is a `pub enum T` with a Rust variant per
  case, `from_disc(d)` and `name()`, the case's schema name, implementing `Elem`, `Typed`,
  `Family`, `Scalar` and `Display` (the name). `laze::view_enum!` defines it from its cases. Its
  write view is `Slot<T>`.
- A refinement, declared or anonymous, is its target's type: `pub type DataType<'a> = Type<'a>;`.
- Other declared types are aliases of laze::view's views (`pub type Tags<'a> =
  List<'a, Str<'a>>`, `pub type Id = u64`). A declared list, option, box or map
  whose alias would refer to itself, which Rust rejects, is instead a read view
  struct with `get()` returning the aliased type, implementing `Typed`, and the aliased type's
  write view.
- Each declared name `T` has `pub type TRef = Ref<T<'static>>`.
- A type's `$doc` is the doc comment of its read view, enum or alias. A record field's, tuple
  item's or payload case's `$doc` is the doc comment of its read accessor, of its setter or write
  view's method, and of its variant of `TCase`. `cargo test` runs a Markdown code block with no
  language as Rust, an indented one too, so fence a sample that isn't Rust and name its language:
  ```` ```json ````.
- Accessors return primitives as Rust values (`u8`..`u64`, `i8`..`i64`, `f32`,
  `f64`, `bool`, `char`), enums as their Rust enum, strings as `Str`, and other
  types as their view: `List`, `FixedList`, `Boxed`, `Opt`, `Map`, or a generated struct.
- A type of an import renders as the import's declaration, `alias::Name<'a>` (`alias::Name` for
  an enum or a primitive). A declaration that refines an import's type with rules or `$json` is
  an alias of that view; its `TYPE_X` alone carries its rules.
- Per interface `x` (laze `spec/interface.md`), from `interfaces.tmpl`:
  - `INTERFACE_X`, a `const laze::Interface<'static>`.
  - `trait X: Sync`, the host code of the interface, with a method per member. A param is a Rust
    value for a number, `bool`, `char` or enum, `u32` for flags, `&str` for a `string`, the
    package's newtype for a trusted type (`laze::html::Html` for `html.html`), `&[u8]` for a `list`
    of `u8`, `&mut dyn laze::link::Sink` for a sink of bytes or text, `&mut dyn laze::link::Values`
    for a sink of values, `&mut dyn laze::link::Source` for a source, and a read view for any other
    type. A scalar result is the method's return value. Any other result is allocated by the call
    in the call's arena, and the method takes that arena, `out`, and the result's handle, `result`.
    The method allocates what the result points to in `out`, then sets it. Clearing `out` there
    panics. `?` turns an allocation's `laze::view::Error` into `CallError::Arena`. A value member is
    a method without params.
  - `implement_x(&host)`, which makes a `laze::link::Implementation` of a host's `X`. It validates
    each argument in memory before the host reads it.
  - `XClient`, a typed client over any `Implementation` of the interface. `XClient::new` binds
    every member once (`laze::link::bind`), and a method per member calls it with a
    `laze::link::Call`, which `Call::new` makes from an arena. Clear the arena before each call. The
    method adds a result in memory to it, and returns the result's handle, a `Ref`. Text is a `Ref`
    of `Str` or of the trusted type, and a `list` of `u8` a `Ref` of `List`. A warm call allocates
    nothing.
  - A param named `out`, `call`, `args`, `member` or `result` takes a `_` after it, and so does a
    client method named `new`. `link` is reserved like `view`, so an import of that alias becomes
    `link_`.
- Per world `w` (laze `spec/abi.md`), from `worlds.tmpl`, the macro `export_w!(host)`, which a wasm
  guest calls once. `host` implements the trait of each interface that the world exports. The macro
  writes an export per member over `laze::wasm::guest::export`, `cabi_realloc` over
  `laze::wasm::guest::realloc`, and the link info, `laze:guest/info#funcs`. For each interface `x` that the world imports, it
  writes the core imports and `static IMPORT_X: laze::wasm::guest::Import`, an `Implementation`
  that an `XClient` calls. The macro names the views by `$crate`, so they must be at the root of
  their crate, and the guest depends on `laze` with the feature `guest`.
- `Arena::validate::<T>(off, work)` and `laze::view::validate::<T>(work, View { mem, off })` check the
  bytes of a generated view's `T::TYPE`, returning a `Ref` or the view. Other types validate through
  their `TYPE_T`. `work` is the work `laze::view::Arena` the check marks bytes in, which the caller
  keeps for the next call.

## Names

Schema names are camelCase, so each maps to one Rust name.

- **Words.** A name splits into lowercase words at each uppercase letter
  (`givenName` is `given`, `name`). A path also splits at `.` and `[]`, and `[]`
  is the word `item`.
- **Types** are `PascalCase` (`getBookRequest` is `GetBookRequest`), with `_`
  between words that would run two numbers together (`a1.0` is `A1_0`).
  - A declared type is named by its name.
  - An anonymous struct is named by its path, such as `employee.manager`
    (`EmployeeManager`) or `server.pairs[]` (`ServerPairsItem`), or by the path
    plus `value` when the path is a declared name, as for a record inside a
    declared option.
  - `_` goes after `Self`, `Option`, `Result`, `Some`, `None`, `Ok` and `Err` (`None_`), so a
    glob import of the module doesn't hide the prelude's. A type may have the name of one of
    `laze::view` (`Error`, `View`), which the module writes as `view::Error`.
- **Methods** are `snake_case` (`given_name`). `_` goes before a tuple field's
  index (`_0`), and after a keyword (`type_`) or a name whose first word is `set` (`set_x_`).
- **Setters** are `set_` and the words (`set_given_name`, `set_0`, and `set_set_x` for `setX`).
- **Enum variants**, of an enum or a `TCase`, are `PascalCase` (`notFound` is
  `NotFound`), with `_` after `Self`.
- **Imports** are named by their alias: `r#` before a Rust keyword (`r#ref`), and `_` after
  `self`, `super`, `crate`, a primitive type name and `view` (`str_`). Generated code
  names the runtime `::laze`, so an alias `laze` shadows nothing.
- **Methods never clash.** A schema name has no `_`, so a name with a `_` added is never another
  field's. A read that starts with `set` ends in `_`, so it is never a setter. A record or flags
  view has no other method, and a variant or result view has no field method, so `case` and `get`
  are free.
- **Type collisions.** When two types make the same Rust name, the module does not build, and
  rustc names the item defined twice: an anonymous struct's path name against a declared name, or
  against `TMut`, `TCase` and `TRef`.

## Formatting

The output is what `rustfmt --edition 2024` leaves alone, except an import whose `-L` location
ends in its alias: rustfmt shortens `use crate::api as api;` to `use crate::api;`. An item with a
line longer than 100 columns, such as an accessor of a deeply nested type, is marked
`#[rustfmt::skip]`. An `impl` whose names set off a clippy lint allows that lint, and so does a
method or a case whose type is complex.
