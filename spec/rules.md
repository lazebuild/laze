# Rules

How `$rules` (`schema.md` Rules) are checked against a value: the CEL environment, the cost of a
check, and the violations that a check reports. Values are untrusted and schemas are trusted. The
size of a schema's expressions is bounded when the schema compiles, and the work of a check is
bounded by a budget that is linear in the value's size.

## Environment

Expressions are CEL with optional types and cross-type numeric comparisons. They may use the
following, and nothing else type-checks:

- Literals: `true`, `false`, ints, uints, doubles and strings, in every CEL form. There is no
  `null`: an absent value is `optional.none()`.
- Operators: `?:`, `||`, `&&`, `!`, `==`, `!=`, `<`, `<=`, `>`, `>=`, `in`, `+`, `-`, `*`, `/`,
  `%`, selection `a.b`, indexing `a[i]`, and list and map literals.
- Optional syntax: `a.?b`, `a[?i]`, `[?x]` and `{?k: v}`.
- Macros: `has`, `all`, `exists`, `exists_one`, `map` of two and of three arguments, and `filter`.
- `size` of a string, list or map, and `contains`, `startsWith`, `endsWith` and `matches`
  (Regular expressions), each as a function and a method where cel-go declares both.
- `int`, `uint`, `double` and `string` of a signed, unsigned, float or string value (Numbers), which
  give an `s64`, a `u64`, an `f64` and a `string`.
- `bool` of a string.
- `optional.of`, `optional.ofNonZeroValue`, `optional.none`, `hasValue`, `value`, `or` and
  `orValue`.
- `this`, the rule's params, and the variables of macros. A name in the root scope, such as `.this`,
  is not one of them.

So `null`, `bytes`, timestamps, durations, `type()`, type literals, `dyn()`, `bool(true)`, `first`,
`last`, `optMap`, `optFlatMap`, `unwrapOpt` and `optional.unwrap` don't type-check. Nor does a call
that may select an overload outside these, such as `size(x)` or `x + x` with `x` of type `any`.

### Types

An expression's type is a laze type (`schema.md`). A field has the type that its schema declares, so
a field of `s32` is an `s32`. Two more types exist only in expressions: `any`, and `?`, a part that
is not yet known. A type is written as laze writes it: a kind such as `s64`, `list<T>`, `map<K, V>`,
`option<T>`, or a declaration's name. A box is read as its payload.

Values fall in classes, which are CEL's types:

| Class | Laze types |
| --- | --- |
| `bool` | `bool` |
| signed | `s8`, `s16`, `s32`, `s64` |
| unsigned | `u8`, `u16`, `u32`, `u64` |
| float | `f32`, `f64` |
| `string` | `char`, `string`, `enum` |
| list | `list<T>`, fixed-length or not |
| map | `map<K, V>` |
| option | `option<T>` |
| each declared record, tuple, variant, result, flags and trusted type | itself |

An operator, a function or a macro accepts a value by its class, and gives the widest type of a
class: `s64`, `u64` or `f64`. So `a.qty + 1` is an `s64` for a field `qty` of `s32`. It computes and
overflows as an `s64` does. A literal `1` is an `s64`, `1u` a `u64`, `1.0` an `f64` and `'a'` a
`string`.

A list literal's element type joins its elements' types, and a map literal's key and value types
join the same way. Types of one class join to the widest type of that class, so `[a.qty, a.count]`
of an `s32` and an `s16` is a `list<s64>`. One declared type joins to itself. Types of different
classes join to `any`, so `[1, 1u]` is a `list<any>`. A value of type `any` can only be compared,
with `==`, `!=` and `in`, and is assignable to no other type. A map's key has a key kind
(`schema.md` Data kinds): a bool, an integer, a `char` or a `string`. So `{1: 'a', 'b': 2}` is an
error (`a map's key is a bool, an integer, a char or a string, not any`), and so is `{1.0: 'a'}`.

An empty `[]` or `{}` has the type that its context needs: that of a param, of the other side of
`==` or `+`, or of an element of the list that it is in. Without a context, such as alone in a
`let`, it is an error (`the type of [] is not known`).

A value is assignable to a param or a variable whose type is of the value's class. An integer keeps
its value there, even if the type is narrower and can't hold it. Only a call of a host function
checks the range (`template.md` Host functions). A list, map or option is assignable if its parts
are. A declared type is assignable only to itself.

Selecting a case of a variant or a result gives the case's payload, or an error if the value is of
another case. A case without a payload can't be selected (`circle has no payload`). `has(v.circle)`
tests for it. Selecting a flag gives a `bool`. Selecting `m.f` from a map looks up the key `'f'`, so
the map's key is of class `string`.

In a rule declaration's expression, each part of the type of `this` that the declaration's `of`
doesn't fix is `?`. So the expression type-checks once for every type that `this` may have:

| Kind in `of` | Type of `this` |
| --- | --- |
| a primitive | that kind |
| `list` | `list<?>` |
| `map` | `map<?, ?>` |
| `option` | `option<?>` |
| `box`, `flags` | `?` |

A `?` part can't be used where a type is needed. So `size(this)` type-checks for a `list<?>`, and
`this[0] + 1` does not. Each param is bound by name with its type.

| Limit | |
| --- | --- |
| Length | at most 100,000 code points |
| Nesting | at most 250 levels of nested subexpressions |
| Nodes | at most 100,000 before and after each macro expands, counting the nodes parsed so far |
| Types | the type of a subexpression is written with at most 4096 types, at most 256 of them inside one another. `map<string, s64>` is 3 types, 2 inside one another. |

An expression past a limit fails `bad_expression` at its `expression`, or at a call's entry. A
`$rules` call (`schema.md` Rules) has the same length limit, and fails `bad_call` past it. So the
length limit also bounds a pattern of `matches`, whether the pattern is written in an expression or
is a call's argument. An error's message writes at most 1024 bytes of types, then `...` for the
rest.

### Lists

A list stored in the value and a list that an expression builds behave the same, as cel-go's lists
do:

- `l[i]` takes a signed integer. An index out of range is an error.
- `a == b` is false if the sizes differ. Otherwise it is false at the first index whose elements
  compare false, with errors ignored. Otherwise it is true.
- `x in l` compares `x == e` for each element `e` in order, with `x` as the receiver.

### Numbers

| Call | Takes | Else |
| --- | --- | --- |
| `double(s)` | `[+-]?([0-9]+(\.[0-9]*)?\|\.[0-9]+)([eE][+-]?[0-9]+)?`, rounded to nearest, ties to even. Also `[+-]?inf`, `[+-]?infinity` and `nan`, in any letter case | an error, also when the value rounds past the largest finite `f64` |
| `int(s)` | `[+-]?[0-9]+` in range | an error |
| `uint(s)` | `[0-9]+` in range | an error |

A NaN is `0x7ff8000000000000`, as JSON decodes `"NaN"` (`json.md` Floats).

### Sizes

Layout and storage count a string in UTF-8 bytes (`layout.md` Arena). CEL `size` counts a string's
code points, a list's elements and a map's entries, and so do `minLength` and `maxLength`.

### Differences from cel-go

An expression that laze and cel-go v0.33 both accept has the same result in both, with these
exceptions:

- A select or index through an optional keeps the optional, wherever in a chain the optional is,
  and whatever its type. With `m` as `{'a': optional.of({'b': 1})}`, `m.a.b` is `optional.of(1)`,
  `m.a.c` is `optional.none()` and `has(m.a.b)` is `true`. cel-go opens only an optional of type
  `optional_type` that the first step of a chain selects from. Its `m.a.b` and
  `[optional.of({'b': 1}), ''][0].b` are the error `no such key`, and its `has(m.a.b)` is `false`.
- `double(s)` takes no hex floats and no `_` separators, and every NaN has the same bits (Numbers).
- A map's macros see its entries in key order (`program.md` Key order). cel-go's order is not
  defined, so its `map` and `filter` over a map may list the keys in another order.
  `{'b': 1, 'a': 2}.map(k, k)` is always `['a', 'b']`.
- Types are laze types, so `null` and `dyn` don't exist, and a mixed list such as `[1, 'a']` is a
  `list<any>` whose elements can only be compared (Types).

### Regular expressions

`matches` is RE2 as Go's `regexp` package accepts and matches it (`regexp/syntax` with `Perl`
flags):

- A match is unanchored.
- `\d`, `\s`, `\w`, `\b` and POSIX classes are ASCII.
- `\pX` and `\p{Name}` are Unicode 17.0.0 general categories and scripts.
- `(?i)` folds by Unicode simple case folding.

A pattern is a string literal or a param of the rule. A param that is a pattern is used nowhere else
in the expression. Any other pattern fails `bad_expression` at the expression.

A pattern does not compile if Go's `regexp.Compile` rejects it, or if its program has more than 2^16
instructions (`len(prog.Inst)` of `regexp/syntax`'s `Compile` of the simplified pattern). A literal
compiles where its expression is checked, and one that does not compile fails `bad_expression` at
the expression. A param's argument compiles where the rule is called, and fails `bad_expression` at
the call. The patterns of a rule's declaration also fail `bad_expression` if they alone take more
bytes than a program holds (`program.md` Program).

## Checking

A check takes a value of a type and returns the value's violations in Check order, or an error
with the violations found before the error. In both cases it also returns what it spent (Cost).

| Rule | |
| --- | --- |
| Check order | A value's rules are checked before the values inside it, depth first: its rules in Order (`schema.md` Rules), then record and tuple fields and the set case in order, list elements and map entries in index order, and an option's or box's payload. |
| Violation | A rule whose expression evaluates to `false` is a violation. A rule whose expression evaluates to an error is a violation too, with the message `eval_error`. |
| Report | A violation reports the rule's id, its message and the value's path. The message is the rule's `message`, or the rule's id when the rule has none. Error text from evaluation is implementation-defined and not reported. |
| Stop | A check past a limit of Cost stops with `cost_limit` or `memory_limit` at the path of the value being checked, with the violations found before it. A check past the max of its work arena stops with the arena's `too_large` (`program.md` Cost), which says nothing about the value. |

### Paths

A path is the RFC 6901 pointer (`json.md` Errors) of the value in the JSON that encoding the
checked value writes (`json.md`). The root is `""`. Each value inside another adds a step:

| Value | Step |
| --- | --- |
| record field | its JSON name, whether or not its member is written. None for the `...` field. |
| list element | its index. In an `entries` list, its key's member key. In a `base64` list, none. |
| tuple item | its index |
| map entry's key or value | the key's member key (`json.md` Maps) |
| `entries` element's fields | none |
| variant or result payload | the case's JSON name. None with `tag`, `shorthand`, `fallback` or `untagged`. |
| option or box payload | none |

## Cost

A schema's rules compile to a program (`program.json`) that the schema's `.laze` file holds, so
every implementation runs the same instructions. The code that runs each rule, and that reaches the
values inside a value, is in the program too (`program.md` Checks) and costs no steps of its own. A
check counts two things as it runs: steps, the work done, and bytes, the storage built. `n` is the
byte length of the value's regions (`layout.md` Validation): its inline part and every region its
pointers lead to, without padding or the arena's other bytes.

| Count | Limit | Past it |
| --- | --- | --- |
| steps | 2^20 + 2^6 x n for the whole check | `cost_limit` |
| bytes | 2^20 + 2^4 x n for each rule, at most 2^28. The count starts at 0 for each rule. | `memory_limit` |

These are the limits for a value from an untrusted sender. A caller may give a check other limits,
and a bytes limit above 2^28 counts as 2^28.

A charge that would take a count past its limit is not paid. The check stops with that limit's error
(Checking) at the path of the value whose rule was being evaluated or reported. The check stops even
where the expression would absorb an error, as `||` and `&&` do.

| Charge | Steps |
| --- | --- |
| an instruction executed, charged first | 1 |
| an instruction that inspects or builds string bytes, other than `matches` | 1 per 64 bytes of its string operands, rounded up, before the work. Then 1 per 64 bytes of the strings it builds, rounded up, before they are written. |
| an instruction that visits elements, entries or field pairs: `==` and `!=` of lists, maps and objects, `in` of a list, list `+`, `split`, `join`, and ordering the entries of a map literal at run time (`program.md` Lowering says which) | 1 per element, entry or pair visited, and 1 per element, entry or part built |
| `matches` of `n` bytes by a program of `p` instructions | (n + 1) x p |
| reading a value that is in boxes and options | 1 per box or option |
| a violation | 1 per byte of its path, charged before it is reported |

A path's bytes are counted before `~` and `/` are escaped: 1 for the `/` of each step that adds a
token, and the UTF-8 bytes of the token, which is a name, a key's text or an index's digits. An
implementation has these lengths without reading the names and keys.

A violation is charged whether or not the caller reads its path, so a check costs the same however
it is reported. If the charge passes the limit, the check stops at that path and does not report the
violation. So the paths that a check reports hold at most 2 bytes for each step it spends. A long
key above many values that break a rule stops the check.

Loads, stores, constants, optional wraps and a select of a field whose object type is known inspect
no bytes. A select of a field by name, or of a map's string key, inspects that string, and `==` of
two maps inspects each string key of the first. An operator or function call whose operand is an
error pays only its first step, and its result is the leftmost error. `&&`, `||` and the other
operations that can absorb an error take an error operand as `program.md` Instructions says. For
example, `false && e` is `false` for an error `e`.

| Built | Bytes |
| --- | --- |
| a string | 8, plus its bytes |
| a list | 8, plus 8 per element |
| a map | 8, plus 16 per entry |

Constants, references into the value, optionals and objects count no bytes. Bytes are charged
before they are written and are never given back.

A check reports the steps it spent and the most bytes any one rule built, also when it stops.
Every implementation gives the same counts for the same schema and value. `program.md` gives each
instruction's charges and the algorithms whose work the counts assume, such as a linear string
search and a binary search for a map's key. Templates count steps and bytes as rules do, with
charges of their own (`template.md` Cost).
