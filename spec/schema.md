# Schema language

A schema is a JSON document that declares named data types, rules, interfaces and worlds. A data
type has a layout (`layout.md`), a JSON encoding (`json.md`) and rules (`rules.md`). An interface is
a group of members through which units of code call each other (`interface.md`). Anything else, such
as an RPC or a JSON Schema, is described by values of a type that some schema declares.

## Documents

```json
{
  "$schema": "laze:schema",
  "$package": "example:library@1.2.0",
  "$use": { "api": "example:api@2.1.0" },
  "shelf": { "$type": "record", "name": "api.stringMax32" }
}
```

| Key | Value |
| --- | --- |
| `$schema` | `laze:schema`, matched exactly |
| `$package` | the schema's package name (Packages) |
| `$use` | optional: alias to the package name of a schema it uses, with or without a version |
| any other key | a declaration: name to type expression or `rule` |

`$schema` names the meta-schema, `schema.json` (see Meta-schema), whose root type is the record
`schema`. `$schema` is that record's `schema` field, which the rule `schema.schema` requires to be
`laze:schema`. Inside a schema, a type expression's `$type` is its kind, a case of the meta-schema's
`type`, or a reference. It is the tag of a tagged variant, so it is the first member of the
expression's object (`json.md` Documents).

### Packages

A schema document is a package, and its package name is its identity. A name is `namespace:name`,
with an optional version `@major.minor.patch`:

| Part | Form |
| --- | --- |
| namespace, name | kebab-case: matches `^[a-z][a-z0-9]*(-[a-z0-9]+)*$` |
| major, minor, patch | a decimal number of at most 9 digits, without leading zeros |

`example:money@2.1.0` and `example:i18n` are names. There are no pre-release labels. A name says
what a document is, not where it is. The host finds the document's bytes (Building), so a schema
means the same on every machine.

Two versions are on one compatibility line when their first nonzero number is the same and in the
same place: `1.x.x`, `0.3.x`, and `0.0.5` alone. A package without a version is a line of its own.
Two lines are two packages to a build, and their types are different types.

The built-in schemas are packages without versions: `laze:schema` (`schema.json`), `laze:layout`
(`layout.json`), `laze:program` (`program.json`), `laze:bundle` (`bundle.json`) and `laze:html`
(`html.json`). Every build has them, and none is loaded. Using `laze:schema` uses the built-in
`schema.json`, so a schema can refer to the meta-schema's types.

## Names

Declarations, record fields, variant cases, enum cases, flags, interface members, func params, rule
params and import aliases have names.

| Rule | Why |
| --- | --- |
| camelCase: matches `^[a-z][a-z0-9]*([A-Z][a-z0-9]+)*[A-Z]?$` | one name per identifier in every target language |
| a declaration name is not a kind name, such as `string`, `rule`, `func`, `interface`, `world` or `trusted` | `string` always means the kind |
| a declaration name is not a core rule name, outside `schema.json` | `required` always means the core rule |
| a rule param is not `this` or a CEL name listed below | params are CEL variables |
| unique within its object or list | |

Field and case names may equal kind or core rule names. A param name may too, unless it is a CEL
name: `record` is allowed, `string` is not.

A name is ASCII letters and digits, and starts with a lowercase letter. Each uppercase letter starts
a word and none follows another, so an acronym is a word: `httpServer`, not `HTTPServer`. A name
never starts with `$`, which marks reserved keys, and never contains `.`, which marks a reference.
Since words are split only at uppercase letters, each target casing maps names one to one:

| Target | Casing | `givenName` | `stringMax32` |
| --- | --- | --- | --- |
| Go types, fields, cases | PascalCase | `GivenName` | `StringMax32` |
| Rust types, cases | PascalCase | `GivenName` | `StringMax32` |
| Rust fields, funcs | snake_case | `given_name` | `string_max32` |
| TypeScript properties, funcs | as written | `givenName` | `stringMax32` |
| TypeScript types | PascalCase | `GivenName` | `StringMax32` |
| WIT | kebab-case | `given-name` | `string-max32` |

JSON keys are names as written.

CEL names: `true` `false` `null` `in` `as` `break` `const` `continue` `else` `for` `function` `if`
`import` `let` `loop` `package` `namespace` `return` `var` `void` `while` `bool` `bytes` `double`
`duration` `dyn` `int` `list` `map` `null_type` `optional` `optional_type` `string` `timestamp`
`type` `uint` `has` `matches` `size`.

## Type expressions

A type expression is a string or an object.

| Form | Meaning |
| --- | --- |
| `"u32"` | a kind with no other keys |
| `"book"` | a type declared in this schema |
| `"api.stringMax32"` | type `stringMax32` of the schema imported as `api` |
| `{"$type": "<kind>", ...}` | a kind, with the keys below |
| `{"$type": "<reference>", ...}` | a reference, with optional `$rules`, `$json` and `$doc`, and no other keys |

A data kind or reference object may carry `$json` where JSON mapping allows it, and `$doc` anywhere
(see Documentation).

| Kind | Is | Where |
| --- | --- | --- |
| a data kind | a type | anywhere a type is |
| `rule` | a rule (Rule kind) | a declaration |
| `trusted` | a type with the layout of `string` and an identity of its own (Trusted types) | a declaration |
| `sink`, `source` | where a func writes its output, or reads its input (Sinks and sources) | a param of a func |
| `func` | a member that is called (Interfaces) | a member of an interface |
| `interface`, `world` | Interfaces | a declaration |

Each of these is a rule of `schema.json`:

- A declaration that is a `func`, a `sink` or a `source` fails `declType`.
- A field, element, payload, key or value that is not a data type fails `dataType`.
- A result, or the `of` of a sink or a source, that is not a data type fails `valueType`.
- A param that is not a data type, a sink or a source fails `paramType`.
- A member of an interface that is not a func or a data type fails `memberType`.

A trusted type may also be a result, a param, a member or the `of` of a sink or a source (Trusted
types). It is named there, and its declaration is never written in place.

### Data kinds

| `$type` | Other keys |
| --- | --- |
| `bool` `s8` `u8` `s16` `u16` `s32` `u32` `s64` `u64` `f32` `f64` `char` `string` | none |
| `list` | `of`, and optional `len`, a positive integer, for a fixed-length list |
| `record` | one key per field, name to type, with at least one field |
| `tuple` | `items`: a non-empty array of types |
| `variant` | one key per case, name to payload type or `null`, with at least one case |
| `enum` | `cases`: a non-empty array of names |
| `option`, `box` | `of` |
| `result` | optional `ok`, optional `error` |
| `map` | `key` (bool, an integer kind, char or string), `value` |
| `flags` | `flags`: 1 to 32 names |

Any data type object may have `$rules`, `$json` and `$doc`.

A map's entries are in strictly ascending key order, so its keys are unique and each map value has
one encoding. A map with entries out of order or a repeated key is invalid (`layout.md` Validation).

| Key kind | Order |
| --- | --- |
| `bool` | `false` before `true` |
| integer kinds | numeric |
| `char` | by scalar value |
| `string` | by UTF-8 bytes, unsigned. A prefix comes first. |

A map is also a valid Canonical ABI `list<tuple<K, V>>`.

### Rule kind

A `rule` has no layout and is not a type. It appears only as a declaration's value, and is named
only by a `$rules` call (see Rules).

| Key | Value |
| --- | --- |
| `params` | optional: an object, name to one of these primitive kinds: `bool`, an integer or float kind, or `string` |
| `id` | optional: the id violations report. It defaults to the declaration name. |
| `message` | optional: a string |
| `of` | a non-empty array of distinct data kind names. A kind covers every type of it, so `option` covers every `option<T>`. |
| `expression` | the CEL expression for the kinds in `of` |
| `overloads` | instead of `of` and `expression`: a non-empty array of `{"of", "expression"}`, with no kind in two overloads |

`of` may not hold `record`, `tuple`, `variant` or `result`, whose fields an expression could not
type. An inline rule on such a type sees its full type.

```json
"maxLength": {
  "$type": "rule",
  "params": { "n": "u32" },
  "message": "too long",
  "of": ["string", "list", "map"],
  "expression": "uint(size(this)) <= n"
}
```

Each expression is checked once per kind in its `of`, in order, and each overload in order. The
check uses the CEL environment of `rules.md`, and the expression must have type `bool`. An
expression that does not parse, does not type-check or is not `bool` fails `bad_expression` at its
`expression`, whether the rule is called or not.

### Interfaces

An interface is a named group of members. Linking joins units at interfaces (`interface.md`).

```json
"catalog": {
  "$type": "interface",
  "currency": "string",
  "getOrder": {
    "$type": "func",
    "params": { "id": "string" },
    "result": { "$type": "result", "ok": "order", "error": "error" }
  }
},
"server": { "$type": "world", "imports": ["i18n.messages"], "exports": ["catalog"] }
```

| Kind | Keys |
| --- | --- |
| `interface` | one key per member, name to a func or a type, with at least one member, in document order |
| `func` | optional `params`, an object, name to type, in order, with at least one param. Optional `result`, a type. `"func"` is one with neither. |
| `world` | optional `imports` and `exports`, each a non-empty array of interfaces, `name` or `alias.name` |

A member is a **func**, which is called, or a **value**, a type expression that is read once when a
unit is instantiated. A result and a value are a data type or a trusted type, and a param may also
be a sink or a source. A func is never the type of a value, so a field or a param is never a func.

A func's wasm signature has at most 16 params. A sink or a source counts 1, and so does a param that
is a number, `bool`, `char`, enum or flags type once its references are followed. Any other param
counts 2. A func with a higher count fails `too_many_params` at its expression. The check covers
every interface, so any kind of unit can implement it.

A world names the interfaces that a unit imports and exports. Its errors are at the entry. An entry
that names no declaration fails `unknown_type`, or `unknown_import` for an alias that the document
does not use. An entry that names a declaration other than an interface fails `not_interface`. An
interface named twice on one side fails `duplicate_interface`.

An interface and a world have no layout, and are never the type of a value. A reference to one where
a type must be fails `not_data`.

### Trusted types

A `trusted` declaration is a type with the bytes of a `string` and an identity of its own: its
package and its name. It means that its text is safe for some use, which its `$doc` states. The
language itself knows no such use. The package `laze:html` (`bundle.md` Built-in packages) declares
three:

```json
{
  "$schema": "laze:schema",
  "$package": "laze:html",
  "html": { "$type": "trusted", "$doc": "HTML that starts and ends in element content." },
  "url": { "$type": "trusted", "$doc": "A URL that is safe to navigate to." },
  "resourceUrl": { "$type": "trusted", "$doc": "A URL that the application controls." }
}
```

Any package may declare a trusted type, such as a `query` of SQL. The declaration takes `$doc` and
no other key.

A trusted type is named only as a param, a result, a value of an interface, or the `of` of a sink or
a source. A reference to one where a data type must be fails `not_data`. So a trusted type is never
inside another type, and a JSON decode of untrusted input never makes one. Its word in a layout hash
or a func hash holds its package and name (`layout.md` Trusted words), so a `string`, or a trusted
type of another name, never links in its place.

### Sinks and sources

A `sink` is where a func writes its output, in order, and a `source` is where it reads its input.
Each is a param of a func, and the caller supplies it. It is written in place with `of`, its
element:

```json
"order": {
  "$type": "func",
  "params": {
    "order": "shop.order",
    "out": { "$type": "sink", "of": "html.html" },
    "reports": { "$type": "sink", "of": "html.report" }
  }
}
```

| `of`, with its references followed | The func writes or reads |
| --- | --- |
| `u8` | bytes |
| a trusted type | text of that type |
| any other data type | values of that type, one whole value for each write. Only a sink takes one. |

A source of any other `of` fails `source_of` at its `of`. A sink or a source takes `$doc` and no
other key. The func reads and writes only while it runs (`interface.md` Sinks and sources).

### Documentation

`$doc` is text for the people who use a type. `laze gen` writes it as the doc comment of what it
generates.

```json
"book": {
  "$type": "record",
  "$doc": "A book in the catalogue.",
  "title": { "$type": "string", "$doc": "The title as printed.\n\nA subtitle goes in `subtitle`." },
  "subtitle": "string",
  "shelf": { "$type": "shelf", "$doc": "Where the book is kept." }
}
```

| On | Documents |
| --- | --- |
| a declaration | the type |
| the type expression of a record's field, a tuple's item, a variant's case, or a result's `ok` or `error` | that field, item or case, not the type it names |
| any other type expression, such as an `of` | the type generated for it, if one is |

A field whose type expression is itself a record, variant, enum or flags type has one `$doc`, which
documents both the field and that type.

The text is not empty, and its only control character is a newline, which separates lines. A
generator writes the text as it is, so it may hold Markdown. It escapes only what a language can't
hold in a comment, such as `*/` in TypeScript. An enum's cases, a flags type's flags and a variant's
cases without a payload are names with no type expression, so the type's own `$doc` describes them.
A `rule` is not a type and takes no `$doc`.

`$doc` never changes layout, rules, JSON mapping or identity. It is in the schema's `.laze` file, so
a service can show it or write the document back. It is not in the schema's hash, so a change to it
leaves the code of every schema that imports this one as it is.

## Structure

| Rule | |
| --- | --- |
| Order | Record fields and variant cases are ordered by key position in the document. Parsers MUST read objects in document order. |
| Duplicate keys | An error in any object, at any depth. |
| Depth | The document is a value of `schema.json#schema`, and at most 63 levels deep (`layout.md` Validation). A deeper document fails `depth_limit`. Declare an inner type by name to make one less deep. The limit is one below other values', since a `.laze` file holds the document in a compiled schema (`bundle.md`). |
| Strings | A `\u` escape of a lone surrogate is an error, because a lone surrogate has no UTF-8 encoding. |
| Unknown keys | A key not listed for its object is an error, including any `$` key. `$json` outside the positions in JSON mapping is an error. At the root, such a key is a declaration, and fails as its value decodes: `"$json": {}` with `missing_field`, `"$json": "x"` with `pattern`. |
| Cycles | Every cycle passes through a `box`, a `list` without `len` or a `map`. Otherwise the type has infinite size. |
| Inhabited | Every type has a value at most 64 levels deep, where a box counts as a level too. A type without one fails `uninhabited`. `record n { next: box<n> }` has none, because `box` is never null. So a chain of boxes is at most 64 long, however many schemas it crosses (`layout.md` Depth). |
| Size | Every element size is below 2^28 (`layout.md`). |
| Box | `box` is written explicitly, never inferred from a cycle, so adding a field to one type cannot change another's layout. |
| References | A reference resolves to a declaration. In type position it resolves to a data type. In a `$rules` call it resolves to a `rule`. Anything else is an error. |
| Refinements | A type is at most 64 refinements from its data type, however many schemas they cross (Building). So the rules a value runs, and a deref, take bounded work. |
| Imports | Every alias resolves to the schema a build selects for its package (Building). The selected schemas form no cycle. A path from the root passes through at most 65 schemas (Links). A longer path fails `import_depth`. |

## Exports and imports

Every declaration is exported. There are no private names.

```json
"$use": { "api": "example:api@2.1.0" }
```

`alias.name` references declaration `name` of the schema that the build selects for the package that
`$use` names (Building). A reference has the referenced type's identity, layout, rules and JSON
mapping.

## Rules

```json
"title": {
  "$type": "string",
  "$rules": ["required", "maxLength(32)", "pattern(r'^[A-Z]')", "api.slug"]
},
"stringMax32": {
  "$type": "string",
  "$rules": [{ "id": "string.max32", "message": "at most 32 characters", "expression": "size(this) <= 32" }]
}
```

`$rules` is an array. Each entry is a call or an inline rule.

| Entry | Meaning |
| --- | --- |
| `"name"`, `"alias.name"` | a call of a rule without params |
| `"name(a, ...)"` | a call with one argument per param, in declaration order |
| `{"id", "expression", "message"?}` | an inline rule with no params. Its `of` is the type it appears on. |

A call is the decoded JSON string lexed as CEL tokens, with CEL whitespace between tokens. It starts
with a name or `alias.name`. For a rule with params, `(`, one literal per param separated by `,`,
and `)` follow. For a rule without params, nothing follows. `name()` and a wrong argument count are
errors. A regex is clearest as a raw string: `"pattern(r'^\\d+$')"` in JSON is `pattern(r'^\d+$')`
in CEL.

| Param | Argument |
| --- | --- |
| integer kind | an integer literal, optionally negated, with or without `u`, in the kind's range |
| float kind | a double literal, optionally negated, or an integer literal without `u`, optionally negated, whose value is in the range of CEL's `int`, -2^63 to 2^63 - 1 |
| `string` | a CEL string literal: quoted, raw or triple-quoted |
| `bool` | `true` or `false` |

An argument is converted to its param's kind before it is bound, so `maxLength(32)` binds `n` to
`32u`. Any other literal is an error.

A bare name is a core rule or a rule declared in this schema, never both (see Names). In
`schema.json`, whose declarations are the core rules, it is both. `alias.name` is a rule declared in
the imported schema. A name that resolves to anything but a `rule` is an error.

A call uses the overload whose `of` holds the kind of the type that the entry is on, with references
followed to a kind expression. If no overload does, the schema is invalid at that entry.

| Rule | |
| --- | --- |
| Type | Each expression is a CEL expression of type `bool` over the value, bound to `this`. A rule on a record sees the whole record. In a called rule, `this` has the type that the rule's declaration is checked with (`rules.md` Types), so a call fails `bad_expression` only for an argument that is a pattern and does not compile. An inline rule fails at its `expression`. |
| Ids | Inline rules of one `$rules` have distinct ids. A rule may be called more than once. A violation reports the rule's id (`rules.md` Checking). |
| Numbers | `minimum` and `maximum` compare with CEL's cross-type numeric semantics. |
| Order | A refinement has its base's rules first, then its own, each array in order. |

Rules do not change layout. Evaluation is specified in `rules.md`.

| Code | At | When |
| --- | --- | --- |
| `bad_call` | the entry | a call does not lex as above, or is longer than `rules.md` allows |
| `unknown_import` | the entry | `alias.name` names no import |
| `unknown_rule`, `not_rule` | the entry | the name is not declared, or not a `rule` |
| `arg_count` | the entry | the arguments do not match the params |
| `no_overload` | the entry | no overload's `of` holds the kind |
| `bad_arg` | the entry | an argument does not convert to its param's kind |
| `bad_expression` | the `expression`, or a call's entry | an expression does not type-check where it is checked (Rule kind, Type), breaks a limit of `rules.md`, or has a pattern that does not compile (`rules.md` Regular expressions) |

### Core rules

The core rules are the rules that `schema.json` declares (see Meta-schema). They are in scope,
without an alias, in every schema. A schema that uses `laze:schema` can also call them as
`alias.name`.

| Rule | Params | Kinds | Holds when |
| --- | --- | --- | --- |
| `required` | | string, list, map, integers, floats, option | not empty, not zero, or some |
| `minLength` | `n: u32` | string, list, map | `size(this) >= n` |
| `maxLength` | `n: u32` | string, list, map | `size(this) <= n` |
| `pattern` | `re: string` | string | `this.matches(re)`, RE2 syntax |
| `minimum` | `n: f64` | integers, floats | `this >= n` |
| `maximum` | `n: f64` | integers, floats | `this <= n` |

`required` has no overload for `bool`, `char`, `enum`, records, tuples, variants, results, flags or
boxes, because they have no empty value. Use `option` for presence.

## Identity

| Expression | Identity |
| --- | --- |
| declaration `name` of a type, other than a plain alias | a named type, `<package>#<name>` |
| a reference at a use site, `"a.b"` or `{"$type": "a.b"}`, with or without `$json` or `$doc` | the referenced type |
| kind expression without `$rules` | structural: two `{"$type": "list", "of": "string"}` are one type |
| any expression with `$rules` at a use site | a new anonymous refinement of what it refines |

`<package>` is the schema's package name, its `$package`. Two versions on one line are one package
to a build, which selects one of them, so a type keeps its identity across them.

A refinement has its base's layout, rules and JSON mapping, and adds its own rules. A reference
declaration with `$rules` is a new named refinement, with its own identity.

A declaration whose expression is a reference with no `$rules`, such as `"b": "a"`,
`"b": {"$type": "a"}` or `"b": {"$type": "a", "$json": {}}`, with or without `$doc`, is a plain
alias. `b` names the referenced type, and no new type exists. `$json` on a reference declaration can
only be `{}` (JSON mapping), so `$json` never makes a new type.

## Example

`example:api@2.1.0`, a shared types library:

```json
{
  "$schema": "laze:schema",
  "$package": "example:api@2.1.0",
  "stringMax32": { "$type": "string", "$rules": ["maxLength(32)"] },
  "resourcePath": {
    "$type": "string",
    "$rules": [{ "id": "resourcePath.segments", "expression": "this.matches('^[^/]+/[^/]+(/[^/]+/[^/]+)*$')" }]
  }
}
```

`example:library@1.2.0`:

```json
{
  "$schema": "laze:schema",
  "$package": "example:library@1.2.0",
  "$use": { "api": "example:api@2.1.0" },
  "shelf": {
    "$type": "record",
    "name": "api.resourcePath",
    "title": "api.stringMax32",
    "parent": { "$type": "api.resourcePath", "$json": { "name": "parentPath" } }
  }
}
```

## Values

A value document is the JSON encoding of a value. `json.md` Kinds gives the encoding of each kind.

`$type` is not special in a value, because a codec always knows the type it decodes. It is a member
like any other. A field or tag whose JSON name is `$type` takes it, or a map or `...` field does.
Otherwise it is an error. A schema document's root has no `$type`.

## JSON mapping

`$json` changes how values of a type are written in JSON. It never changes layout or rules, and at a
use site it never changes identity. Without it, a value has the encoding in `json.md` Kinds. A kind
named in this section is the kind reached by following references and boxes, except for `base64`,
which follows references only.

The value of `$json` is a `variantJson` on a `variant`, a `listJson` on a `list`, and a `fieldJson`
on any other data kind or a reference (see Meta-schema):

| Option | In | Value | Allowed on |
| --- | --- | --- | --- |
| `name` | all | a string, with `...` only on a field | the type expression of a record field or a variant case payload |
| `tag` | `variantJson` | a string other than `...` | a declaration |
| `shorthand` | `variantJson` | bool | a declaration with `tag` |
| `fallback` | `variantJson` | a case of the variant | a declaration with `tag` |
| `untagged` | `variantJson` | bool | a declaration without `tag` |
| `entries` | `listJson` | bool | a declaration without `len` or `base64` |
| `base64` | `listJson` | `std`, `rawStd`, `url` or `rawUrl` | a declaration whose `of` is `u8`, not a `box` of it |

An option is an error anywhere else, including on a nested type expression such as `of`. A bool
option applies when `true`. `false` is the same as absent, and `{}` is the same as no `$json`.
`name` applies to that field or case only.

The rules of `schema.json` check which options go together. The other errors are:

| Code | At | When |
| --- | --- | --- |
| `json_position` | the option | `name` is not on a field or a case payload, `...` is the `name` of a case payload, or another option is not on a declaration |
| `duplicate_json_name` | the field or case | an earlier field or case has the same JSON name (Records) |
| `rest_type` | the `...` field | its type can't collect members (Records) |
| `tag_type` | the case | its payload does not fit the `tag` (Tagged variants) |
| `untagged_type` | the case | its payload has no JSON class, or has the class of an earlier case (Untagged variants) |
| `entries_type` | the `$json` | the element type is not a record of a key and a value (Entries) |
| `base64_type` | the `$json` | the element type is not `u8` (Base64) |

Fields and cases are checked in order, and the JSON names of a variant before its payloads.

From `schema.json`, with most cases of `type` left out:

```json
"type": {
  "$type": "variant",
  "$json": { "tag": "$type", "shorthand": true, "fallback": "reference" },
  "string": "scalar",
  "reference": "reference"
},
"reference": {
  "$type": "record",
  "type": { "$type": "referenceName", "$json": { "name": "$type" } },
  "rules": { "$type": "option", "of": "ruleList", "$json": { "name": "$rules" } },
  "json": { "$type": "option", "of": "fieldJson", "$json": { "name": "$json" } },
  "doc": { "$type": "option", "of": "doc", "$json": { "name": "$doc" } }
}
```

`"string"` and `{"$type": "string"}` decode as case `string` with an empty `scalar`.
`{"$type": "api.x", "$json": {}}` decodes as case `reference` with `type` `api.x`.

### Records

A field's JSON name is its `name` option, else the field name. A case's JSON name is its payload's
`name` option, else the case name. A case without a payload has its case name. JSON names in a
variant are distinct, and so are JSON names in a record.

A field named `...` collects the members that no other field takes, as `...rest` does in a
JavaScript object pattern. Its type is a map with a `string` key or an `entries` list, never an
`option`, and its members are written among the record's own. A record has at most one such field,
because its JSON names are distinct.

Decoding an object:

1. A member whose key is another field's JSON name decodes as that field. For an `option` field,
   `null` is none, and any other value is some, decoded as the payload.
2. Any other member goes to the `...` field, or decoding fails.
3. The `...` field decodes from the object of the members that went to it, in document order, or
   from `{}` if none did.
4. Any other field with no member is none if its type is an `option`, and fails otherwise.

Encoding writes the fields in order. A field is a member, omitted when it is an `option` holding
none. The `...` field is encoded as an object, and its members are written in its place, in that
object's order. A `...` member whose key is a JSON name of the record fails encoding, because
decoding would give the member to that field.

```json
"schema": {
  "$type": "record",
  "schema": { "$type": "string", "$json": { "name": "$schema" } },
  "declarations": { "$type": "declarations", "$json": { "name": "..." } }
}
```

### Tagged variants

With `tag` `t`, every case other than the `fallback` has no payload or a record payload with no
field whose JSON name is `t`. The `fallback` case's payload is a record with a field of kind
`string` whose JSON name is `t`.

Decoding:

1. With `shorthand`, a JSON string `s` decodes as the object `{t: s}`.
2. The value is an object whose first member is `t`, with a string `c` as its value, or decoding
   fails.
3. If `c` is the JSON name of a case other than the `fallback`, the value is of that case. Its
   payload decodes from the object without `t`. A case without a payload requires no other members.
4. Otherwise, with `fallback` `f`, the case is `f`, and its payload decodes from the whole object,
   so its field named `t` holds `c`. Without `fallback`, decoding fails.

Encoding a case other than the `fallback` writes `t` and the case's JSON name first, then the
payload's members. A payload member whose key is `t` fails encoding. The `fallback` case writes its
payload's object, with `t` moved first. If `t`'s value is the JSON name of another case, encoding
fails. With `shorthand`, an object whose only member is `t` is written as that member's string.

### Untagged variants

With `untagged`, each case's payload has a JSON class:

| Payload | Class |
| --- | --- |
| none | `null` |
| `bool` | `true` or `false` |
| integer and float kinds | number |
| `char`, `string`, `enum`, `list` with `base64` | string |
| `list` without `entries` or `base64` | array |
| `record`, `map`, `list` with `entries` | object |

Any other payload is a schema error, and so are two cases of one class. Decoding takes the case
whose class is the class of the JSON value. If the value is a string and no case has the string
class, decoding takes the `s64` or `u64` case. It then decodes the value as the case's payload. A
value with no such case fails. Encoding writes the payload, or `null` for a case without one. An
`s64` or `u64` that would be written as a string has no encoding if the variant also has a case of
class string.

### Entries

With `entries`, the list's element type is a record of exactly two fields whose JSON names are
their names, the first of kind `string`. The list is an object. Decoding makes one element per
member, in document order. The first field is the key, and the second decodes from the value, with
`null` as none if the second field is an `option`. Encoding writes one member per element, in list
order. A repeated key fails encoding.

### Base64

With `base64`, the list is a string of its bytes in base64 (RFC 4648). Its elements are the bytes in
place, so the option is not allowed on a list of a `box` of `u8`. `std` and `rawStd` use the
standard alphabet, and `url` and `rawUrl` use the URL-safe one. The string is padded with `=`,
except with the `raw` options. Decoding accepts only what encoding writes. A byte outside the
alphabet, missing or extra padding, or nonzero bits after the last byte fails. A list with `len`
decodes exactly `len` bytes.

```json
"bytes": { "$type": "record", "bytes": { "$type": "byteString", "$json": { "name": "$bytes" } } },
"byteString": { "$type": "list", "of": "u8", "$json": { "base64": "rawStd" } }
```

A `bytes` value is `{"$bytes": "aGVsbG8"}`.

## Building

A build compiles the packages of one or more root documents. It takes the root documents and the
documents they use, selects one version on each compatibility line, and compiles the selected
packages, each after the schemas it uses. A compiled schema holds only its own schema's types and
links the compiled schemas it uses.

| Part | Holds |
| --- | --- |
| bundle | the document decoded as `schema.json#schema`, its layout (`layout.md` Layout document), its program and its hash, in one arena (`bundle.md`) |
| hash | the schema's hash |
| imports | per `$use` entry, in alias order, the compiled schema the build selected. Two aliases of one package and line are one schema. |

A type is a compiled schema and a node index into its layout. Looking up a name is a binary search
of `declarations`, and the entry's index is its node. A rule declaration is not a type.

### Build

A build takes documents, each decoded as a value of `schema.json#schema`, and does no I/O. The host
finds the documents first. It decodes the roots, then the document of each name in a `$use` for
which it has none. It loads no built-in package.

A document is the package that its `$package` names. Two documents of one package count as one if
their canonical bytes are equal (`layout.md`). Each built-in package counts as a document of its
package.

Several roots build together. Versions are selected once for all of them, so two roots that use one
package get one schema of it.

1. Load. Take each root in order, then visit each `$use` entry of each document, depth first and in
   alias order. A name with a version takes the document of that package. A name without a version
   takes the document of the package of that name without a version if there is one, else the
   highest version of that name among the documents. A `$use` that takes no document fails `load` at
   its entry. A package of two documents that differ fails `package_changed` at the entry that first
   takes it, and for a root at its root. A document's first error (Errors) fails the build. The
   build fails `too_many_schemas` at the entry that would reach a 4097th package, the roots and the
   built-in packages included. A root of the package and line of an earlier root fails `root_line`
   at its root.
2. Select. Keep each root. For each other package and compatibility line, keep the highest version
   that the walk reached. A `$use` of a root's package and line is that root.
3. Order. Walk the selected packages from each root in order, each `$use` entry in alias order. An
   entry that leads back to a package still being walked fails `import_cycle`. Else an entry that
   names a higher version than the root it takes fails `root_line`. A package that the selection
   left unreachable is not compiled.
4. Compile each selected package after the schemas it uses. A built-in package is not compiled.

There are no version ranges and no lock file. Every document that the walk reached counts when
versions are selected, even one that only a dropped version uses.

The build returns its schemas as a list (Links): each package it compiled and each built-in package
they use, in the order of step 3, so each comes after those it imports. A compiled schema holds its
document, so a host finds a root in the list by its package name.

A host knows why it has no document of a name: it did not find one, or the document did not decode.
The host puts the reason in the message of the `load` error.

### Compiling one schema

A schema is compiled alone, against the compiled schemas it uses, in two steps: a check of the
document, then a compile of the checked document. Neither does I/O or calls back to the host. A
build runs both for each package it compiles.

The check takes a decoded document. It checks the rules of `schema.json` (Meta-schema),
`meta_package` and the rule declarations, in that order, and returns the checked document or its
first error (Errors). It also returns the schema's package name and, once the document passes the
rules of `schema.json`, its `$use` entries in alias order.

The compile takes a checked document and, for each `$use` entry, the compiled schema that the build
selected, linked to its own imports. It trusts these schemas (Links). Each is of the package and
line that the entry names, with an equal or higher version. A host that gives any other has a bug.
The compile returns the bundle and its hash, or the check's error, or a type error.

### Hash

A schema's hash covers its document, every schema it uses, transitively, and `schema.json`. It is
`sha256:` and the lowercase hex sha256 of these lines, each ended by a newline:

1. `sha256:` and the lowercase hex sha256 of `schema.json`'s document.
2. The same of the schema's own document.
3. The hash of the schema each `$use` entry selects, in alias order.

A document's sha256 is of its canonical bytes (`layout.md`), without its `$doc`s. So it covers
`$package` and `$use`, which a layout hash (`layout.md` Layout hash) does not. A schema's hash needs
only the hashes of the schemas it uses, not their documents, and it changes with any document below
it. Two documents that differ only in their `$doc`s have one hash, though a build that is given both
fails `package_changed`. Spellings that decode differently hash differently: `"$rules": []` and no
`$rules`, or `"$json": {}` and no `$json`. A change to the core rules or to the layout algorithm
ships as a new `schema.json`, so every hash changes with it.

### Links

A reference `<alias>.<name>` is an import stub (`layout.md` Nodes): the `$use` entry and the index
of `name` in that schema's `declarations`. The layout records each import's hash, so the stub names
an exact declaration. A deref goes from the stub to the import's declaration node, and continues
there.

A schema with no imports has import height 1. Any other schema has 1 + the largest height of its
imports, and its layout records it (`layout.md` Layout document). A compile whose height would be 66
fails `import_depth` at the document's first `$use` entry, in alias order, whose schema has height
65. So a path through the imports passes through at most 65 schemas, and a deref crosses at most 64
imports.

A host holds compiled schemas as a list. Each schema comes after its imports, and names them by
their places in the list. Readers trust the compiled schemas that a build made or that generated
code holds. A host that takes `.laze` files it did not make checks each schema once, after the
schemas it imports and before it reads any of it. The check trusts the checked schemas that it is
given as imports. It fails with the first of these codes that the schema meets:

| Code | Means |
| --- | --- |
| `imports` | the layout's `imports` has a different length than the schema's imports, or an import is not before the schema in its list |
| `hash` | an import's hash differs from the layout's `imports` entry |
| `package` | an import is not of the package and line its `$use` entry names, with an equal or higher version |
| `file` | the document, written as JSON (`json.md`) and compiled against the imports, does not give a bundle with the same bytes as the file, and the schema's hash |

So a file that loads (`bundle.md`) and passes the check is one that a compiler wrote, and a reader
may trust it. A host gives the checked schema to every later compile and check that imports it. The
imports of a checked schema form no cycle, since each is before it in its list.

### Errors

An error is a code, the package name of the document at fault and the RFC 6901 pointer of the value
at fault in it. An implementation may add a message for a person to read, such as why an expression
does not compile. The text of the message is not part of this spec.

A build returns the first error in this order:

1. Load and document errors, in load order (Build). A document more than 63 levels deep fails
   `depth_limit` (Structure). Its other errors come after, in this order:
   1. The first violation of a rule of `schema.json`, in Check order (`rules.md` Checking). Its code
      is the rule's id, and its pointer is the violation's path. A check that stops fails
      `too_large` at the path where it stopped.
   2. `meta_package`: a document other than the built-in `schema.json` has the package
      `laze:schema`.
   3. The rule declarations in name order, each overload and kind in order: `bad_expression` at an
      expression that does not compile (Rule kind).

   `load`, `package_changed` and `too_many_schemas` come at the `$use` entry that meets them, and
   for a root at the document's root. `root_line` comes at a root.
2. `import_cycle` at the `$use` entry that closes a cycle of the selected packages, and `root_line`
   at an entry that names a higher version than the root it takes, in order.
3. Type and value errors, schema by schema in post-order. Within a schema, `import_depth` (Links)
   comes first. Then each step covers every type before the next step, in node order (`layout.md`
   Node order):
   1. Each type expression by itself, as the walk that numbers the nodes meets it: the position of
      its `$json` options, the count of its names, then the declaration it names. More than 2^16
      names, or members of an interface, fail `too_large`. An enum's case or a flag that repeats an
      earlier one fails `duplicate_name` at the repeat.
   2. `reference_loop` at the first node whose chain of references runs into a loop. The node may
      lead into the loop and not be on it. `refinement_depth` at the first node with more than 64
      refinements on its chain, its own included. Of the two, the error is the one whose node is
      first in node order.
   3. Each node's `$rules` entries (Rules), with `duplicate_rule_id` at an inline rule whose id an
      earlier one of its `$rules` has. Then, for a map, `map_key` at its `key` if the kind that its
      references end at is not bool, an integer kind, char or string.
   4. Cycles and Size, walking depth first from each node through the nodes it holds inline: `cycle`
      at a node met again on its own path, `too_large` at a node that finishes with a size of 2^28
      or more. A node holds inline a reference's target, a fixed list's element, a record's or
      tuple's fields, and a variant's, option's or result's payloads.
   5. `uninhabited` at the first type without a value (Structure, Inhabited).
   6. Each func, in declaration and member order: `source_of` at the `of` of its first source that
      does not read bytes or a trusted type (Sinks and sources), then `too_many_params` at the func
      (Interfaces).
   7. The entries of each world, in declaration order, its imports then its exports (Interfaces).
   8. The `$json` of each type expression against the types that it names (JSON mapping).
   9. The rules of the nodes, in node order, and each node's rules in Order (Rules). Each rule is
      compiled once, where it is first met. A rule that does not compile fails `bad_expression`. A
      node whose code takes the schema's program past 2^23 bytes (`program.md` Program) fails
      `too_large` at its type expression. Of the two, the first met wins. An expression is parsed
      and checked first, then its code is lowered in order (`program.md` Lowering), which compiles
      each pattern where it is met. A call's arguments that are patterns compile after its rule's
      code, in order.
   10. `too_large` at the first record, variant, result, enum or flags type expression, in node
       order, whose names take the program past 2^23 bytes, whether or not the schema has rules. The
       program holds its rules, then each such type's names, unshared. A refinement uses its base's
       names.
   11. `too_large` at the document when the schema's `.laze` file (`bundle.md`), with its layout and
       program, takes more than 2^32 - 1 bytes.

## Meta-schema

`schema.json`, with `$schema` and `$package` `laze:schema`, is written in this language and
validates itself. It uses no other package. It declares the core rules and the data types of a
schema document. It holds only what a schema author writes. A schema's layout is a value of
`layout.json`, a separate built-in document (`layout.md`).

| Part | Declarations |
| --- | --- |
| documents | `schema` (the root), `uses`, `package`, `declarations`, `name`, `declName`, `nameList` |
| type expressions | `type`, `dataType`. The payload records `scalar` (the 13 primitive kinds), `listType`, `recordType`, `tupleType`, `variantType`, `enumType`, `ofType` (`option` and `box`), `resultType`, `mapType`, `flagsType`. `reference`, `referenceName`. `doc`. The entry lists `recordFields`, `recordField`, `variantCases`, `variantCase`. |
| JSON mapping | `fieldJson`, `variantJson`, `listJson`, `base64`, `jsonName`, `jsonFieldName` |
| rules | `ruleList`, `ruleEntry`, `inlineRule`, `ruleType`, `ruleParams`, `ruleParam`, `paramName`, `paramKind`, `ruleKinds`, `kind`, `overloads`, `overload` |
| core rules | `required`, `minLength`, `maxLength`, `pattern`, `minimum`, `maximum` |

Decoding a document as a value of `schema.json#schema` checks each object's keys, and which `$json`
options each kind takes. The rules of `schema.json` check counts, the Names table, package names,
the forms of `rule` and `$json`, and that a `rule` is never a data type. A build runs these rules on
each document, so they are the definition of these checks. The cost of each rule is linear in the
value it is on, so the steps that `interface.md` Arenas gives for a request are enough.

`schema.json` does not express these checks, which only this document defines:

- Structure's Order, Duplicate keys, Depth and Strings rules, which the JSON reader enforces. So
  the names of a record's fields, a variant's cases and a rule's params are distinct.
- Distinct names in an enum's `cases` and a flags type's `flags`, and distinct ids of the inline
  rules of one `$rules`.
- Resolving references, aliases and imports, and the depth of refinements.
- Selection, import cycles and height.
- A document other than the built-in with the package `laze:schema`.
- Cycles, Inhabited and Size.
- What a source reads, the count of a func's params and the entries of a world.
- Layout.
- Identity.
- The kind of a `map` key, which may be given by reference.
- The `$rules` call syntax and argument conversion.
- Overload selection.
- CEL type checking.
- The position of each `$json` option.
- Distinct JSON names in a record or variant.
- The payload shapes `tag`, `untagged`, `entries`, `base64` and `...` require, whether given
  inline or by reference.
