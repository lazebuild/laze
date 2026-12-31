# CEL

A small CEL implementation that reads laze values in place, with cel-go's semantics for the
subset below. Its cases are conformance: `conformance/program` (Expression cases) holds what an
expression gives over a value, `conformance/resolve/expressions.json` the expressions that do not
compile, and `conformance/template/expressions.json` those only a template set compiles.

## Pipeline

1. **Parse** (`parse.rs`): CEL source to a tree (`ast.rs`) of cel-go's shape, its nodes in
   one list. Macros are expanded into comprehensions exactly as cel-go's parser does, so
   their error semantics follow from `&&` and `||`.
2. **Check** (`check.rs`): types every node with laze types, with `this` bound to a schema
   type. The types live in one table (`infer.rs`) that the checker, lowering, rules and templates
   share.
3. **Lower** (`lower.rs`): a checked expression to a func of instructions (laze
   `spec/program.md`), with each `matches` pattern compiled beside it.
4. **Emit** (`emit.rs`): the funcs, constants and patterns to a `.laze` file that holds
   the program.
5. **Run** (`laze::machine`): runs the program over a value in memory. Strings are
   read in place, never copied, and the lists, maps and strings an expression builds
   live in the free space of a work arena the caller gives.

`rules.rs` does this for a schema's `$rules`. It finds each type's rules, requires each
expression to be `bool`, and puts them in one program. Rules of equal expression, params and
`this` type share a func, whatever their arguments.

The checker gives every operand a type its operation takes, so the machine needs no types at run
time and takes each value's kind as given. Only `==`, `!=` and `in` take values of every kind,
since only they take `any`, and they compare across kinds as cel-go does.

## The subset

The reference environment is cel-go's `cel.NewEnv` with the schema's types,
`cel.OptionalTypes()` and `cel.CrossTypeNumericComparisons(true)`, and nothing else.

**Supported:**

- Literals: `true`, `false`, int (decimal and hex), uint (`u` suffix), double,
  and strings in every CEL form (single, double and triple quotes, raw `r"..."`, all
  escapes).
- Operators: `?:`, `||`, `&&`, `==`, `!=`, `<`, `<=`, `>`, `>=`, `in`, `+`, `-`,
  `*`, `/`, `%`, unary `!` and `-`, selection `a.b`, indexing `a[i]`, calls, list
  literals and map literals. Backquoted field names: `` a.`b-c` ``.
- Optional syntax: `a.?b`, `a[?i]`, `[?x]` and `{?k: v}` entries.
- Macros: `has`, `all`, `exists`, `exists_one`, `map` (two and three argument
  forms), `filter`.
- Functions: `size` (string, list, map; global and method forms), `contains`,
  `startsWith`, `endsWith`, `matches` (global and method forms; see Regular expressions), the
  conversions `int`, `uint`, `double`, `string` between numbers and strings (`double`, `int` and
  `uint` of a string as laze `spec/rules.md` Numbers: no hex or `_` forms, and a NaN, from
  `double("nan")` or arithmetic, is `0x7ff8000000000000`)
  and `bool` from strings, `optional.of`, `optional.none`,
  `optional.ofNonZeroValue`, `hasValue`, `value`, `or`, `orValue`.
- Types: laze's (`spec/rules.md` Types). An expression's types are `bool`, `s8` to `s64`, `u8` to
  `u64`, `f32`, `f64`, `char`, `string`, `list<T>`, `map<K, V>` with `K` a bool, an integer, a
  `char` or a `string`, `option<T>` and the schema's declared types. `any` is the type of a mix of
  classes, such as an element of `[1, 'a']`, and can only be compared.
- Errors are values: division by zero, modulo by zero, integer overflow, an index
  out of range, a missing map key, selecting a variant case that isn't set, failed
  conversions and `value()` of an empty optional. `&&` and `||` absorb errors the
  way CEL specifies. Any other operation, a call or a literal takes the first of its
  operands that is an error, left to right, and does not evaluate the operands after
  it, so their host calls are not made.
- A select or index through an optional gives an optional, wherever in a chain the optional is:
  `o.f` with `o` an optional record, or `m.a.b` with `m.a` an optional map. What isn't there is
  `optional.none()`. cel-go steps through an optional only at the start of a chain, a difference
  laze keeps on purpose. laze `spec/rules.md` Differences from cel-go lists each difference.

**Not supported** (rejected when compiling): `null`, `bytes`, timestamps and durations,
`type()` and type literals, the `dyn()` function, message construction `T{...}`, protobuf,
`bool(true)`, `first`, `last`, `optMap`, `optFlatMap`, `unwrapOpt`, `optional.unwrap`, names in
the root scope such as `.this`, and extension libraries, except the string functions below in an
environment that declares them. Any use of a value of type `any` but a comparison is rejected
too, such as `size(x)`, `x + x` or `m[x]`, and so is a map literal whose keys are not all of one
key type, such as `{1: 'a', 'b': 2}` or `{1.0: 'a'}`.

## Values

A schema value is a value of its laze type. An operator, a function or a macro takes a value by
its class, which is CEL's type: every signed integer is of class `int` and computes as an `s64`,
every unsigned one as a `u64`, every float as an `f64`, and `char`, `string` and `enum` are
strings, an `enum` its case name. A box is its payload. A record is an object with a field per
record field. A variant or result is an object with a field per case: `has` tests the case,
selecting another case is an error, and a case without a payload can't be selected. Flags are an
object with a `bool` per flag, and a tuple an object with no fields. Two objects of the same type
are equal when their fields, cases, flags or tuple items are.

A type in an expression is written with at most 4096 types, at most 256 of them inside one another,
so `map<string, s64>` counts 3 and 2.

A map in memory is read in place:

- Iteration (`all`, `exists`, `map`, `filter`) is in memory order, ascending by key.
- A lookup (`m[k]`, `k in m`, `m.k`, `has(m.k)`, `m[?k]`, `m.?k`) converts the key to the map's
  key kind as cel-go's `reflectMapAccessor.Find` does: a double to an int, or to a uint, when
  lossless; an int to a uint when >= 0; a uint to an int when <= 2^63-1. A `char` key matches a
  string of exactly one code point. A key that does not convert is absent, and `m[k]` of an
  absent key is the error `no such key`. A built map looks up the same way (`spec/program.md` Key
  order). Only `k in m` with `k` of type `any` can give a key of another kind.
- Equality is cel-go's `baseMap.Equal`: false unless the other is a map of the same size; then
  false if, for a key of the receiver in order, the other lacks it or the values compare
  `false`; errors are ignored; else true.
- A map of size 0 is a zero value for `optional.ofNonZeroValue`.

A list in memory behaves as a list an expression builds.

## Regular expressions

`matches` is RE2 as Go's `regexp` accepts and matches it (`src/cel/re.rs`): a port of Go 1.27's
`regexp/syntax` parser with `Perl` flags, including its limits (nesting 1000, a compiled size of
128 MiB / 40 instructions, 1000 repetitions) and error text, and of its compiler, run by a Pike VM
for an unanchored boolean match in at most (input length + 1) x program length steps. Unicode
tables are generated from Go's `unicode` package by `tools/unicode`
(`go -C tools/unicode run . > crates/laze/src/cel/re/unicode.rs`), and a test pins their Unicode
version to the spec's. A pattern is a string literal or, in a rule, a param used only as a pattern.
Lowering compiles each literal into the program. Compiling a schema's rules does the same for each
argument of such a param. A program holds each distinct pattern once. Any other pattern does not compile, nor does one that is invalid or
has more than 2^16 instructions, in every environment.

## Names

An expression refers to what its `Env` holds: the types of the linked schemas, their names and the
functions a host declares. A type is read where it is, in its schema's layout and document, so one
costs nothing until an expression uses it. `Env::schema_type` gives the `TypeId` of a schema type,
or `None` for a type of a schema the `Env` does not hold or one past a limit. A `TypeId` is of its
`Env`'s table, which no other `Env` reads. An alias is the type it names, and a type with `$rules`
on a reference is its own.

In an `Env::new(linked)`, a declared type is named by its declared name, `alias.name` for a
declaration of an import, or for an anonymous type the path it's first reached by, depth-first in
sorted declaration order. A path that names an earlier type is replaced by the type's number,
`#<n>`, so names are unique. In an error of a schema's `$rules` every object type is named by its
number, since types of two schemas may share a path.

A program, for an expression, a schema's rules or a template set, takes at most 2^23 bytes (laze
`spec/program.md` Program). A compile stops once it is past that.

## Errors

An expression that does not parse or type-check, or a pattern that does not compile, is a
`cel::Error`: a message and the byte offset in the source where it was found. A failure of no
one place, such as a program past its bytes, is at offset 0.

An evaluation that ends without a value is an `EvalError`: `Limit` past a limit, `Host` for a
host function that failed, and `Variable` for a variable given a value it can't take. An
expression may also evaluate to an error, such as a division by zero. That is its value, a
`ValueRef::Error`, whose message is the text laze `spec/program.md` Errors gives, which is
cel-go's.

## Strings

`Env::declare_strings` declares these functions from cel-go's `ext.Strings()` library, with
its semantics (indexes count code points):
`charAt`, `indexOf`, `lastIndexOf` (one and two argument forms), `lowerAscii`,
`upperAscii`, `replace` (two and three argument forms), `split` (one and two),
`substring` (one and two), `trim`, `join` on `list<string>` (zero and one
argument), and `strings.quote`. The other functions that library declares, `format` and `reverse`, are
rejected. A template set has them, and `$rules` do not.

## Host variables and functions

The crate's tests evaluate one expression with `Env`, which is private to the crate.
`Env::compile_with` checks an expression with named variables of given types in scope instead of
`this`, and `Env::eval_with` binds them to values, given in the same order, and runs the calls of
the functions the test declares. cel-go has no counterpart, so they're tested by unit tests
(`tests/internal/cel_host.rs`). A template set's
host functions are the members of its world's imports instead (`spec/template.md` Host functions).

