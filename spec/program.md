# Program

The `$rules` of a schema compile to a program, and so does a template set. This document specifies
the program, the machine that runs it, what each instruction does and costs, and how expressions
lower to instructions. Every implementation runs the same program with the same results, violations,
steps and bytes (`rules.md` Cost). A runtime needs the program and the layouts that it reads, not a
CEL compiler.

## Program

A program is a value of `program.json#program`: the `program` of a compiled schema, or the value of
a program's `.laze` file (`bundle.md`). A schema's program is derived from the schema and is not
part of the schema's hash (`schema.md` Hash).

A program is trusted, as the schema or templates it comes from are. The compiler makes it valid, and
a runtime runs it without checking its code or indexes. What a runtime does with any other program
is not defined, so a host loads only files whose source it trusts.

The program of a template set has the same form with no `nodes`, and names the schemas it reads in
`links`. The bundle of the set holds only the program.

The `$doc` of each type and field in `program.json` says what it holds. These rules also apply:

- `version` is 1. It changes when a result, a step or a byte could.
- A runtime finds each schema of `links` among the bundles loaded with this one, and fails the load
  if one is missing.
- A node's `names` is the index of the first of its names. The names are in layout order: record
  fields, variant and result cases, flags, enum cases.
- The func of a rule takes `this`, then the arguments that the rule's `args` name. It is compiled
  once for the rule's expression, params and type of `this`, and every check that runs the rule
  calls it, whatever the arguments.
- A string constant is read in place from the bundle's arena.

A func has fewer than 2^16 locals and fewer than 2^16 operands. A program holds at most 2^23 bytes,
which are the size of each element of its lists (`layout.md`) and the bytes of its strings, without
padding. `nodes` are not counted, because the layout bounds them. For the func of a rule, the bytes
of the rule's expression and of its params' names count too, so the limit also bounds the work of
compiling. A schema whose program would pass the limit fails with `too_large` (`schema.md` Errors).

The limit fits about 250,000 names of fields and cases, or about 140,000 elements of a page that
each hold an expression. It keeps each index in an instruction within its bits.

A runtime loads a bundle with the bundles of its transitive imports. It numbers the loaded bundles,
each once. A node of bundle `k` has the global id `base[k] + node`, where `base[k]` is the count of
nodes of the bundles before it. The runtime resolves `links` and `types` to global ids at load.

## Values

The machine holds values in slots of 16 bytes: `kind` (u8), `mark` (u8), `somes` (u16), `a` (u32)
and `b` (u64). The operand stack, the locals and the elements of built lists and maps are slots.

| Kind | Value | `a` | `b` |
| --- | --- | --- | --- |
| 0 | none: a slot not yet set | 0 | 0 |
| 1 | `bool` | 0 | 0 or 1 |
| 2 | `int` | 0 | two's complement |
| 3 | `uint` | 0 | the value |
| 4 | `double` | 0 | IEEE 754 bits, with every NaN `0x7ff8000000000000` |
| 5 | string | byte length | low 32 bits: offset, or up to 4 bytes inline, little-endian. High 32: space. |
| 6 | list in memory | length | low 32: pointer. High 32: the element's global id. |
| 7 | built list | length | its block in scratch |
| 8 | map in memory | entry count | low 32: pointer. High 32: the entry's global id. |
| 9 | built map | entry count | its block in scratch |
| 10 | object | global id | offset |
| 11 | `optional.none()` | 0 | 0 |
| 12 | error | detail | detail (Errors) |

- `somes` counts the `optional.of` around a value: `optional.of(1)` is an `int` with `somes` 1, and
  `optional.of(optional.none())` is a `none` with `somes` 1. A value is optional if its `somes` is
  above 0 or it is a `none`. To wrap or unwrap a value builds nothing. An instruction, a read or a
  value copied in that would take `somes` past 65,535 stops the run with `cost_limit`.
- Bit 0 of `mark` marks a value partway along a chain that passed an optional step (Chains). No
  value outside a chain has it set.
- A string's space is 0 for the value's arena, 1 for scratch, 2 for bytes inline in `b`, and `3 + k`
  for the program arena of loaded bundle `k`. The program of a template set is of no bundle, and its
  space is the one after the last bundle's.
- An error is never optional and never marked. Its `mark` holds its code, and its `somes` holds the
  kind of its detail.

### Reading from memory

A read of a node's value at an offset gives a slot, and builds nothing. It follows aliases, import
stubs, the pointer of a box, and an option. A `none` case ends the read with `none`. A `some` case
adds 1 to `somes`, and the read goes on with the payload. A type that contains itself through boxes
and options may nest any number of them in a value. A read follows them all, in a loop.

The slot then depends on the kind:

- A scalar is its value, with an `f32` widened to `double`.
- A `char` is an inline string. Its value is always a scalar value, because a run reads only values
  that have validated (`layout.md` Validation).
- A `string` is a string in space 0.
- An `enum` is its case's name, the string constant `names + disc` of its node.
- A `list` or `map` is a list or map in memory. For a fixed-length list, the pointer is the list's
  own offset.
- Any other kind is an object of its data node.

A read pays 1 step for each box and option that it follows, before it follows it. A `none` holds
nothing to follow, so it costs nothing. So a read of a value in no box or option is free.

A map's key is never in a box or option, so a read of it is free. A lookup of a key does not read
the key's value. `hasSel` and `in` of a map never read the value, and the other lookups read it once
the key is found. A read for a caller outside the run costs nothing, and has no limit of 65,535
options. Such a caller is a host function that reads an argument, or the caller of the run when it
reads the result. The reads that copy in a host function's result from memory cost nothing either,
so the result costs what it would if the host had built it (Host calls).

### Loads

A select says how to read its field, so a machine need not look the field up in the layout. The
select's `offset` is the field's offset in the record. Bits 0 to 7 of its `load` hold a load,
numbered by `program.json#load`. The bits above hold an index into `types`, or 0 for a load that
takes no type.

| Load | The field's type, with aliases, refinements and import stubs followed | Index |
| --- | --- | --- |
| `none` | not given: the select's `type` is 0 or is no record | 0 |
| `general` | an option, a box, an enum or a list of fixed length | the field's type |
| `bool`, `s8` to `u64`, `f32`, `f64`, `char`, `string` | the type of that name | 0 |
| `list`, `map` | a list of any length, a map | the list's element, the map's entry |
| `object` | any other type | the field's type |

A select of a record's field always has a load. Each load gives the same value as Reading from
memory, at the same cost.

A loop reads each item of its range in the same way, so a machine may find the size and load of an
item once, when the loop starts.

### Built values

A run builds strings in scratch bytes, and lists and maps in scratch slots. A list or map is a
block: a header slot, then the elements of a list or the entries of a map. The header's `a` is the
count in use, and its `b` is the capacity. An entry is a key slot and a value slot.

An append to a list is made in place if the list's length is the count in use of its block, and
either the block has room or it is the last block. The last block grows to twice its capacity, at
least 4. Otherwise the list is copied to a new block, whose capacity is twice the new length and at
least 4. The copy is not counted.

The bytes counted bound the memory that a run takes. A slot is 16 bytes for 8 counted, an entry is
32 for 16, and doubling wastes at most the final size. So a run takes at most about 6 bytes per byte
counted, plus the headers. A runtime may grow its scratch as needed up to that bound. The bytes
limit is at most 2^28, so every built length fits a `u32`.

### Key order

Built maps keep their entries in key order, and their `map` and `filter` macros see them in that
order. The keys of a map are all of one kind, `bool`, `int`, `uint` or string (`rules.md` Types),
and order by value: `false` before `true`, numbers numerically, and strings by their bytes.

`sel`, `index`, `hasSel`, `in` and `eq` look a key up in a map. A lookup first converts the key to
the kind of the map's keys, as cel-go's `reflectMapAccessor.Find` does. Then it is a binary search,
since the entries of a map in memory ascend by key too (`layout.md` Validation).

- A signed key converts from an `int`, a `uint` up to 2^63 - 1, or a `double` that is an integer in
  range.
- An unsigned key converts from a `uint`, an `int` of 0 or more, or a `double` that is an integer in
  range.
- A `char` key converts from a string of exactly one scalar value.
- A `string` key converts from a string, and a `bool` key from a `bool`.

A key that does not convert is absent, as is every key of an empty map. The key kind of a built map
is that of its first key.

### Equality

`eq` is cel-go's `types.Equal`. Neither operand is an error.

- Numbers equal across kinds by value, and a NaN equals nothing. `bool` compares by value, and
  strings compare by their bytes. Values of other kinds differ.
- Optionals: while both have `somes` above 0, each loses one, for no step and no frame. Then if
  either still has `somes`, they differ. Two `none` are equal, a `none` and any other value differ,
  and otherwise the values compare.
- Lists of different lengths differ. Else their elements compare in order, and the first pair that
  is not equal makes the lists differ.
- Maps of different sizes differ. Else the key of each entry of the first map, in order, is looked
  up in the second. If the second lacks the key, or the values are not equal, the maps differ.
- Each pair of elements, fields or values is read after its step is paid, the first operand's and
  then the second's. The values of a map are read after the key is found.
- Objects of the same node compare their layouts: record and tuple fields in order, a variant's or
  result's case and then its payload, an option's or box's payload, lists and maps as above,
  scalars by value, with floats by IEEE equality, strings by bytes, enums by case and flags by bits.
  Objects of different nodes differ, and so does every other pair of kinds.

The walk holds a frame for each list, map and object that it is inside, at most 512. If it would
need one more and is inside a list or map, the innermost list or map treats the pair that it is
comparing as equal, and goes on with the next pair. If the walk is inside no list or map, the result
of the comparison is the error `compareDepth`. `ne` is `true` unless `eq` is `true`.

### Errors

An error is a slot, never built. Its text is made only when a template shows the error. A rule
reports `eval_error` instead (`rules.md` Checking).

| Code | Detail | Text |
| --- | --- | --- |
| `divisionByZero`, `modulusByZero` | | `division by zero`, `modulus by zero` |
| `intOverflow`, `uintOverflow` | | `integer overflow`, `unsigned integer overflow` |
| `indexOutOfBounds` | the index | `index out of bounds: i` |
| `noSuchKey` | the key | `no such key: k` |
| `caseUnset` | the case wanted, the node and the case set | `case "a" isn't set, the value is "b"` |
| `noneDereference` | | `optional.none() dereference` |
| `conversion` | the builtin | `type conversion error from 'string' to 'int'` |
| `compareDepth` | | `values nest too deeply to compare` |
| `indexOutOfRange` | the index | `index out of range: i` |
| `substringRange` | the start, and the end in 48 bits, saturated | `invalid substring range. start: S, end: E` |

## Cost

A run counts steps and bytes (`rules.md` Cost) by these charges:

- **R1**: each executed instruction costs 1 step, charged first. The instructions of a check's own
  code (Checks) cost none.
- **R2**: an instruction that inspects or builds string bytes costs 1 step per 64 bytes of its
  string operands, rounded up, before the work. Then it costs 1 step per 64 bytes of the string it
  builds, rounded up, once the length is known and before the string is written. Loads, stores,
  constants, optional wraps, a push of a string onto a list, and a select of an object of the
  select's type inspect no bytes. A select of an object by name, and of a map by a string, pay R2
  over that string (Chains). `eq` of two maps pays R2 once over each string key of the first map,
  before it looks that key up in the second.
- **R3**: an instruction that visits the elements, entries or field pairs of a value costs 1 step
  for each, at the visit. It costs 1 step for each element, entry or part that it builds at once.
  These instructions are equality of lists, maps and objects, `in` of a list, list `+`, `split`,
  `join`, `mapSeal` and the walks of host calls.
- **Reads**: a read from memory costs 1 step per box and option that it follows (Reading from
  memory), at the point where the instruction reads. An instruction that visits elements reads each
  one after the visit's step, and so do a JSON hole and the walk of a host call's arguments. List
  `+` reads its elements once its steps and bytes are paid. `join` reads each element once, after
  the steps for all of them.
- **matches** costs (n + 1) x p steps after R1 for a subject of n bytes and a regex of p
  instructions, in place of R2 (Regular expressions).
- **Bytes**: a built string costs 8 plus its bytes. A built list costs 8, and 8 for each element
  written to it. A built map costs 8, and 16 for each entry. `mapNew` charges the 16 for each
  position that it sets aside, and `mapPut` and `mapPutOpt` for each entry that they add. Constants,
  values read from memory, optionals and objects cost 0. Bytes are charged before they are written,
  and are never given back.

An instruction pays R1, then the charge for its operands, then the charges of its work in order,
then the charge for its result, then the bytes. A charge that would take the steps past their limit
is not paid, and the run stops with `cost_limit`. A charge that would take the bytes past their
limit is not paid, and the run stops with `memory_limit`. A stop ends the run. No instruction sees
it, and no operator absorbs it. A strict instruction with an error operand pays R1 only, and its
result is the first error.

The working memory of a run is the free space of a work arena that its caller supplies. The run
leaves the values in the arena as they were. It grows the free space as needed, up to the arena's
max. If it needs more, it stops with `too_large`, the arena's own error. This stop says nothing
about the program or its values: the same run in an arena with a larger max gives the result that
every runtime gives. The caller runs again with a larger max, or reports the error as its own
failure.

To pick a max, add these. Validation of a value needs at most 2 bits per byte that the value spans.
A run needs about 16 bytes for each slot of its program's stack, and about 6 bytes for each byte of
its bytes limit (Built values).

## Instructions

A func's code is a list of `u32` words. An instruction's first word holds its opcode in bits 0 to 7
and its operand `a` in bits 8 to 31. Some instructions take one or two more words, `w` and `w2`.
Each instruction costs R1 once, whatever its length. A label is the index of an instruction's first
word in its func. Stack effects read `[in] -> [out]`, with the top on the right. To exit to a label
is to leave the value on the stack with its mark cleared, and then to jump.

The checker accepts an operand only if its type suits the instruction (`rules.md` Types). So at run
time an operand is an error, or of a kind for which the instruction's entry here has a result. Only
`eq`, `ne` and `in` take values of every kind, because only they take `any`. An operand of another
kind is a fault of the compiler, and a runtime may stop at it with an assertion failure.

For an operator, `a` is a hint. Bits 0 to 3 give the checked type of the left operand, and bits 4 to
7 that of the right: 1 `bool`, 2 `int`, 3 `uint`, 4 `double`, 5 `string`, 6 list or 7 map. The hint
is 0 for any other type, and for an operand that is not exact (Lowering). A hinted operand is of
that kind or is an error. So a runtime may take a faster path for the kind, with the same result and
cost. If a runtime that reads hints meets an operand of another kind, it stops with an assertion
failure, in every build, and gives no result.

### Control

| Op | Words | Operands | Stack | Does |
| --- | --- | --- | --- | --- |
| `ret` | 1 | | `[v] ->` | ends the func with v |
| `jump` | 1 | a = L | | jumps to L |
| `jumpUnlessTrue` | 1 | a = L | `[v] -> []` | jumps to L unless v is `true` |
| `jumpUnlessFalse` | 1 | a = L | `[v] -> []` | jumps to L unless v is `false` |
| `branch` | 2 | a = Lf, w = Le | `[c] -> []` | `true` goes on, and `false` jumps to Lf. An error stays and jumps to Le. |
| `andLeft` | 1 | a = L | `[v] -> [v]` | jumps to L if v is `false` |
| `orLeft` | 1 | a = L | `[v] -> [v]` | jumps to L if v is `true` |
| `andJoin` | 1 | | `[x y] -> [r]` | `false` if either is `false`. Else the first of x and y that is an error. Else `true`. |
| `orJoin` | 1 | | `[x y] -> [r]` | the same, with `true` and `false` swapped |
| `optOr` | 1 | a = L | `[t] -> [t]` or `[]` | t `none` with `somes` 0: pops it and goes on to the alternative. An error, or an optional with `somes`: jumps to L. |
| `optOrValue` | 1 | a = L | as `optOr` | as `optOr`, but an optional with `somes` loses one before the jump |
| `exitIfError` | 2 | a = n (bits 0 to 22) and none (bit 23), w = L | `[x1..xn v]` | If v is an error, or none is set and v is `none` with `somes` 0 and not marked, pops all n + 1, pushes v and jumps to L. Else does nothing. |

### Locals and constants

| Op | Words | Operands | Stack | Does |
| --- | --- | --- | --- | --- |
| `load` | 1 | a = local | `[] -> [v]` | |
| `store` | 1 | a = local | `[v] -> []` | |
| `const` | 1 | a = constant | `[] -> [v]` | a string constant is read in place |
| `none` | 1 | | `[] -> [none]` | `optional.none()` |

### Chains

A chain is a root and a run of selects and indexes, such as `a.?b[0].c`. Its code is the root, then
each step, then `chainEnd` if the chain can end marked (Lowering). The label that its steps exit to
comes last. Wherever a step is in the chain, it first opens its operand v (`rules.md` Differences
from cel-go). An optional that is not marked loses one `somes` and is marked, and `none` with
`somes` 0 is absent. A step looks up in IfPresent mode if it is `.?` or `[?]` or its operand is
marked, and otherwise in Get mode. `hasSel` looks up in PresenceOnly mode.

| Op | Words | Operands | Stack | Does |
| --- | --- | --- | --- | --- |
| `sel` | 2 | a = select (bits 0 to 22) and opt (bit 23), w = L | `[v] -> [f]` | Found: f, marked if v is marked or opt is set. Absent: exits to L with `none`. An error exits to L. |
| `index` | 2 | a = opt (bit 23), w = L | `[v k] -> [e]` | as `sel`, with the key k |
| `hasSel` | 1 | a = select | `[v] -> [b]` | as `sel` in PresenceOnly mode, giving a `bool` or an error, and never exits |
| `chainEnd` | 1 | | `[v] -> [v]` | a marked v loses its mark and gains one `somes` |
| `noneFalse` | 1 | | `[v] -> [v]` | `none` with `somes` 0 becomes `false` |

`sel` with the select s looks up its operand v, an object or a map with string keys:

1. An error is the result.
2. An object: the field is `s.field`, which `s.offset` and `s.load` read unless the load is `none`.
   By the node's kind:
   - A record gives the field, read from memory.
   - A variant or result gives the payload if the selected case is set. If it is not set, the result
     is the error `caseUnset` in Get mode, and otherwise absent. A case without a payload is never
     selected (`rules.md` Types).
   - Flags give the flag's `bool`.
3. A map: as `index` with the key `consts[s.name]`.

`index` looks up v, a list or a map, with the key k:

1. If k is an error, k is the result. Otherwise, if v is an error, v is the result.
2. A list: k is an `int`. An index in range finds the element, read from memory for a list in
   memory. An index out of range is the error `indexOutOfBounds` in Get mode, and otherwise absent.
3. A map: k is of the map's key type. It is looked up (Key order), with R2 over a string k. A key
   that the map lacks is the error `noSuchKey` in Get mode, and otherwise absent.

The result of `hasSel` depends on its operand:

- A record's field or a flag: `true`.
- A variant or result: whether the case is set.
- A map: whether it has the key, with R2 over the key.
- An error: the error.
- An absent operand: `false`.

### Operators

All operators are strict, and their operand a is the hint.

| Op | Stack | Does | Cost beyond R1 | Bytes |
| --- | --- | --- | --- | --- |
| `eq` | `[x y] -> [b]` | `true`, `false` or `compareDepth` (Equality) | R3 1 per pair of elements, entries or fields visited. R2 over two strings compared, and over each string key of the first of two maps. | 0 |
| `ne` | `[x y] -> [b]` | not `eq`'s `true` | as `eq` | 0 |
| `lt`, `le`, `gt`, `ge` | `[x y] -> [b]` | `bool` with `bool`, numbers across kinds, strings by bytes. `false` if either is a NaN. | strings: R2 over both | 0 |
| `add` | `[x y] -> [r]` | `int` and `uint` checked, `double`, string concatenation, list concatenation, where an empty side gives the other and builds nothing. | strings: R2 over both, then R2 over the result. Lists: R3 1 per element copied. | strings: 8 + the length. Lists: 8 + 8 per element, 0 if a side is empty. |
| `sub`, `mul`, `div`, `mod` | `[x y] -> [r]` | Checked `int` and `uint`, `double`. A zero divisor is `divisionByZero` or `modulusByZero`. The least `int` divided by -1 overflows, as does its remainder. `mod` takes no `double`. | | 0 |
| `neg` | `[x] -> [r]` | checked `int`, `double` | | 0 |
| `not` | `[x] -> [r]` | `bool` | | 0 |
| `in` | `[x c] -> [b]` | A list: whether `eq` of x and an element is `true`, in order. A map: whether it has the key x. | lists: R3 1 per element visited, and each `eq`'s cost. Maps: R2 over a string x. | 0 |

### Iteration

A comprehension uses four locals from r: r the range, r + 1 the position, r + 2 the element, r + 3
the accumulator. A list comparison has its second list at r + 3 and that list's element at r + 4. No
code loads a range, a second list or a position, here or in a template's `for`. So a machine may
store what it likes in those locals.

| Op | Words | Operands | Stack | Does |
| --- | --- | --- | --- | --- |
| `iterInit` | 2 | a = r, w = L | `[range] -> []` | A list or map: stores it at r and 0 at r + 1. An error stays and jumps to L. |
| `iterNext` | 2 | a = r (bits 0 to 22) and pair (bit 23), w = L | | At the end of the range, jumps to L. Else stores at r + 2 the element at the position, for a map its key. With pair, also stores at r + 4 the element of the list at r + 3. Then moves on. A map in memory goes in memory order, and a built map in key order. |
| `iterList` | 2 | a = r, w = L | `[x l] -> [x]` | If l is a list and x is not an error, stores l at r and 0 at r + 1. Else jumps to L, both kept. |
| `iterLists` | 3 | a = r (bits 0 to 22) and ne (bit 23), w = Lg, w2 = Le | `[x y] -> []` | Two lists of different lengths: replaced by `false`, or `true` with ne, and jumps to Le. Two lists: x at r, 0 at r + 1, y at r + 3. Else jumps to Lg, both kept. |
| `allJoin` | 2 | a = r, w = L | `[p] -> []` | The accumulator becomes `andJoin` of it and p. Jumps to L unless the accumulator is `false`. |
| `existsJoin` | 2 | a = r, w = L | `[p] -> []` | The accumulator becomes `orJoin` of it and p. Jumps to L unless the accumulator is `true`. |
| `pushAcc` | 2 | a = r, w = L | `[e] -> []` | An error accumulator stays. An error e becomes the accumulator. Else e is pushed onto the accumulator, 8 bytes. Jumps to L. |

### Building

| Op | Words | Operands | Stack | Does | Bytes |
| --- | --- | --- | --- | --- | --- |
| `listNew` | 1 | | `[] -> [l]` | an empty built list | 8 |
| `listPush` | 1 | | `[l e] -> [l]` | An error l stays, an error e becomes the result. Else pushes e. | 8 when pushed |
| `listPushOpt` | 1 | | `[l e] -> [l]` | `[?e]`: as `listPush`, but a `none` with `somes` 0 pushes nothing, and an optional is pushed less one `somes` | 8 when pushed |
| `mapNew` | 1 | a = n | `[] -> [m]` | a built map with n positions, all unset | 8 + 16n |
| `mapPut` | 1 | | `[m k v] -> [m]` | The first error of m, k and v. Else adds the entry. | 16 when added |
| `mapPutOpt` | 1 | | `[m k v] -> [m]` | `?k: v`: as `mapPut`, but a `none` v with `somes` 0 adds a removal of k, and an optional v adds its value less one `somes` | 16 when added |
| `mapPutAt` | 2 | a = position, w = constant | `[m v] -> [m]` | An error m stays, an error v becomes the result. Else sets the position to the key `consts[w]` and v. A later set of the position replaces it. | 0 |
| `mapSeal` | 1 | | `[m] -> [m]` | An error stays. Else sorts the added entries by key, stably, keeps the last entry of each key, then drops removals. Costs R3 1 per entry and R2 over the bytes of all string keys. | 0 |

### Calls

| Op | Words | Operands | Stack | Does |
| --- | --- | --- | --- | --- |
| `call` | 1 | a = builtin (bits 0 to 7) and source (bits 8 to 11) | the builtin's arguments `-> [r]` | Strict, Builtins. A source above 0 is the kind a conversion is from, numbered as a hint is, and a runtime that reads it stops with an assertion failure at an operand of another kind, as for a hint. |
| `matches` | 1 | a = regex (bits 0 to 22) and param (bit 23) | `[s] -> [b]` | An error stays. A string is matched (Regular expressions) by the regex a, or with param by the regex whose index is the `uint` in local a. |
| `callHost` | 2 | a = function (bits 0 to 22) and stream (bit 23), w = source offset, or in a template the call's position | the arguments `-> [r]` | an embedder's host function (Host calls). Stream is set only in a template (Templates). |
| `callDefine` | 2 | a = the define's func (bits 0 to 22) and stream (bit 23), w = the call's position | the arguments `-> [r]` | a template's define, run on the same machine above the caller's operands and spending from the same counts (Templates) |

### Checks

These instructions run only in a check's func (Checks), and cost no step (Cost). The current value
is the value of the innermost frame.

| Op | Words | Operands | Stack | Does |
| --- | --- | --- | --- | --- |
| `rule` | 1 | a = rule | `[] -> []` | Runs `rules[a]` on the current value. If local 0 does not hold the value yet, reads it there from memory (Reading from memory), which pays as any read does. Then runs the rule's func on the same machine above the caller's operands, with the value and the constants of the rule's `args` as its params, and a frame of its own. When its `ret` gives r, the values built since the rule began are dropped, and the bytes count starts again at 0. If r is not `true`, the check reports a violation of the rule, of an evaluation error if r is an error, after charging its path. |
| `check` | 2 | a = check, w = place | `[] -> []` | Runs the check `checks[a]` on a value inside the current value, with a new frame, then goes on. Bits 0 to 1 of w give the value, and bits 2 to 31 an index j: 0 is field j of a record, 1 is item j of a tuple, 2 is an option's payload, and 3 is a box's target. An option that is not set runs nothing. A payload or target takes the current frame in place of a new one: the frame takes its node and offset, and the check's `checkEnd` goes on in the frame's caller. So `check` of one is the last before `checkEnd`. |
| `checkCase` | 1 + n | a = n (bits 0 to 22) and flat (bit 23), then a word for each case | `[] -> []` | The current value is a variant or result. If its case i is below n and word i is above 0, runs the check `checks[w - 1]` on the case's payload, as `check` does for a field. Else runs nothing. |
| `each` | 2 | a = check, w = step | `[] -> []` | The current value is a list or map. At the end of its elements or entries, goes on. Else runs the check `checks[a]` on the next one, with a new frame, then runs `each` again. The step w is 0 for an index, 1 for a key and 2 for none. A map's entry is checked as the record of its key and value. |
| `checkEnd` | 1 | | `[] ->` | Ends a check's func: goes on in the caller of its frame, or ends the check at the root's |

### Builtins

Each builtin is strict: an error argument is the result, for R1 only. The length of a string counts
UTF-8 bytes. An index argument or result counts code points, as in cel-go's `ext.Strings`. "R2 in"
is R2 over all the string arguments, and "R2 out" is R2 over the string built.

| Builtin | Arguments | Does | Cost beyond R1 | Bytes |
| --- | --- | --- | --- | --- |
| `size` | 1 | A string's code points, a list's or map's count. | a string: R2 in | 0 |
| `contains`, `startsWith`, `endsWith` | 2 | a search that is linear in the worst case | R2 in | 0 |
| `toInt`, `toUint`, `toDouble`, `toBool` | 1 | cel-go's conversions. Strings convert as `rules.md` Numbers says, else `conversion`. Out of range is `intOverflow` or `uintOverflow`. A value of the kind is itself. | from a string: R2 in | 0 |
| `toString` | 1 | An `int` or `uint` in decimal, a `double` as cel-go formats it, `true` or `false`. A string is itself. | when built: R2 out | when built: 8 + the length |
| `optOf` | 1 | adds one `somes` | | 0 |
| `optOfNonZero` | 1 | `none` for `false`, 0, an empty string, list or map. Else adds one `somes`. | | 0 |
| `hasValue` | 1 | Whether an optional has `somes`. | | 0 |
| `value` | 1 | An optional less one `somes`. `none` is `noneDereference`. | | 0 |
| `charAt` | 2 | `indexOutOfRange` | R2 in, R2 out | 8 + the length |
| `indexOf`, `lastIndexOf` | 2 | a linear search, then a count of code points | R2 in | 0 |
| `indexOfFrom`, `lastIndexOfFrom` | 3 | the same from a code point, with the error `indexOutOfRange` | R2 in | 0 |
| `lowerAscii`, `upperAscii` | 1 | | R2 in, R2 out | 8 + the length |
| `trim` | 1 | removes Unicode `White_Space` from both ends | R2 in, R2 out | 8 + the length |
| `replace`, `replaceN` | 3, 4 | the matches are counted first, so the length is known before R2 out | R2 in, R2 out | 8 + the length |
| `split`, `splitN` | 2, 3 | the parts are counted first | R2 in, then R3 1 per part, and R2 over all the parts' bytes | 8 + 16 per part + the parts' bytes |
| `substring`, `substringRange` | 2, 3 | `substringRange`, `indexOutOfRange` | R2 in, R2 out | 8 + the length |
| `join`, `joinSep` | 1, 2 | A list of strings. | R3 1 per element, R2 over the elements' and separators' bytes, R2 out | 8 + the length |
| `quote` | 1 | `strings.quote` | R2 in, R2 out | 8 + the length |

`contains`, `startsWith`, `endsWith`, `indexOf`, `lastIndexOf`, `replace` and `split` use a search
that is linear in the bytes of their operands in the worst case, such as Two-Way or KMP.

## Host calls

`callHost` calls a function that the embedder declares, such as a template's host functions. A rule
calls none.

The **span** of a value in memory is the bytes from the start of its lowest region of a byte or more
to the end of its highest. It bounds the work to validate the value or to copy it.

1. The arguments are on the stack, evaluated left to right. An error argument is the result, and the
   host is not called.
2. The checker made sure that each argument is assignable to the type of its param (`rules.md`
   Types), so the call does not check types. A list or map in memory has the type that its schema
   gives it, however many boxes its elements are in and whether or not it is empty.
3. A walk of the arguments, in order, charges for them. It visits each value before the values in
   it, elements in order and a key before its value. A value costs 1 step, then R2 over a string, or
   over the span of an object.

   A list or map in memory passes as it is if its elements are of the type of the param's elements.
   After its 1 step it pays R2 over the span of its elements and the regions they lead to, and the
   walk does not enter it. The walk enters every other list and map, in memory or built, because
   each of its elements is converted.

   The walk takes a frame for each list, map or optional that it is inside, at most 512. If a charge
   can't be paid, the run stops with `cost_limit` and the host is not called.
4. The host is called. A host error stops the run with `host_error` at the call's source offset. In
   a render the code is that of the failed call (`template.md` Errors), here and in step 5. The run
   spends nothing for any part of a result that the host gave before the error.
5. The result is one value of the declared type: a scalar, a string, or an object, list or map in
   memory, and any of them in an optional. It pays 1 step and 8 bytes, and the same again for each
   optional that it is in. Then its type is checked. Then a string pays R2 and its bytes.

   An object, list or map in memory is a schema value. The host gives it as the value of a schema
   type at an offset in the memory that the run reads, as liblaze's `LAZE_VALUE` does. It is
   validated once, there (`layout.md` Validation), with the elements of a list or map one level
   deeper than it. It pays R2 once over its span, which includes its inline part and the boxes and
   options that it is read through. Then it pays bytes once, for its inline part and regions: an
   object's own bytes, the elements of a list or map, and the regions they lead to. Its elements pay
   no step or 8 bytes of their own. An option in memory that is set is an optional, and pays as one.
   A box is not a value of its own, and pays nothing.

   A value that is of the wrong type or is not valid stops the run with `host_error`. A charge that
   can't be paid stops it with `cost_limit` or `memory_limit`. A string in memory is never of a
   trusted type, so no list or map in memory is of a type that holds one, such as `list<html>`.

The arguments of a render are checked and bound as `template.md` Cost states.

## Templates

A template set (`template.md`) compiles to a program whose funcs are its defines. A define's func
writes its output with the instructions below and ends in `end`, never `ret`. The program of a
schema has none of these instructions, and its `imports`, `values`, `hosts`, `exports` and `sources`
are empty.

- An instance of a set reads each value once, at instantiation, in the order of `values`. The
  instruction `value` loads one of them.
- A define that is not an export has a func and no entry in `exports`. `callDefine` calls it.
- The types of a host function's params and result are those of its interface member, which a
  runtime reads at load. A result of `html`, `url` or `resourceUrl` makes the function a
  constructor.

A position is a byte offset in the set's sources laid end to end in label order. Each source has one
extra position after its last byte, its end. If a render stops at an instruction, its position is
that of the last span at or before the instruction's pc. If it stops at a call, its position is the
call's w. The source of a position is the last source whose first position is at or before it. The
line is the last line whose offset is at or before it, counted from 1. The column counts the bytes
after the start of that line, from 1. A runtime finds them by binary search, and only when a render
stops.

A func's `spans` cover each piece of literal text, the first instruction of each expression, and
each block tag. A loop's `forInit`, `jump` and `forNext` are at its list expression. The `jump` at
the end of an `if` arm is at the tag of the next arm. A define's `end` is at its `{% end %}`.

If the program of a set would pass the limit of a program (Program), the set fails to compile with
`the template set compiles to more than a program holds`. Every expression is checked before any is
lowered, so an error in the types of an expression comes before this error. The defines are lowered
in the order of their funcs, so an error in a pattern comes first if the pattern is lowered first.
The limit on the sources (`template.md` Limits) keeps every position in a `u32`.

### Rendering a set

A render reads values in several memories: the values of the instance, each argument that is text,
bytes or a value in memory, and the render's results. A list, map or object is read in its memory
and never copied. The one exception is a host function's result in memory. It is validated where the
host wrote it. Then the bytes of the host's arena are moved to the end of the results, and each
pointer in them is moved as far. The results only grow during a render, and start empty at the next.

What a render holds at once is at most the max of the work arena. That includes its own memory, its
results, and for the call that it is making, the arguments written for the call and the arena that
the callee writes in. If the callee is a set, it renders in what its caller leaves of the max, so
the renders of a chain of sets share one max. A render that needs more stops with `too_large`. A
render pauses at each host call until its result is in place, so the results are never written while
they are read.

The program of a set is loaded with every schema of the set, in any order. `links` names only the
schemas whose types the program reads, but the values of a render may be of any schema of the set. A
value in memory of any other schema is refused as it is copied in (`template.md` Errors). A scalar
or string that the caller has read out of memory is a plain value, of no schema.

A render binds its arguments as `template.md` Cost states, then runs the func of the export with
them as the func's first locals. The render keeps an output stack: the pending bytes of the output,
and above them the output of each open call whose output is a value, in the order the calls opened.
`template.md` Output has the rules for its writes to the sink. A call has stream set where
`template.md` Output streams it. Such a call is the whole expression of a hole, and an `emit` with
the escaper `verbatim` follows it.

| # | Op | Words | Operands | Stack | Does | Cost beyond R1 |
| --- | --- | --- | --- | --- | --- | --- |
| 54 | `text` | 1 | a = constant, a string | `[] -> []` | writes the string | R2 over it |
| 55 | `emit` | 1 | a = escaper | `[v] -> []` | An error v stops the render with it. Through `json`, writes any v as JSON (below). Else writes a string, or an `int`'s or `uint`'s decimal text, through escaper a. | a string: R2 over it |
| 56 | `test` | 1 | a = L | `[c] -> []` | `true` goes on, `false` jumps to L. An error stops the render with it. | |
| 57 | `bind` | 1 | a = local | `[v] -> []` | Stores v. An error v stops the render with it. | |
| 58 | `value` | 1 | a = value | `[] -> [v]` | the instance's value a | |
| 59 | `forInit` | 1 | a = r | `[l] -> []` | A list: stores it at r and 0 at r + 1. An error stops the render with it. | |
| 60 | `forNext` | 2 | a = r (bits 0 to 22) and index (bit 23), w = L | | While the position at r + 1 is under the list's length: stores the element at r + 2, and with index the position as an `int` at r + 3, then moves on and jumps to L. Else goes on. | |
| 61 | `end` | 1 | | | Ends the func. A define called with stream gives the empty string, since its output was written as it rendered. Any other define that an expression called gives its output as a string, its result. The caller goes on. The export that the render started at ends the render, writing the rest of its output. | 8 bytes for a result |

The escapers of `program.json#escaper` are those of `template.md` Escapers: 0 `text` writes Escaped,
1 `verbatim` the bytes as they are, 2 `url` the scheme filter then Normalised, 3 `normalise`
Normalised, 4 `component` Component, 5 `resourceComponent` Resource component, 6 `json` JSON. When
`url` or `resourceComponent` replaces a value, it puts a report to the render's sink of reports
(`template.md` Reports). A report costs nothing, because a runtime builds the report of each hole
once, at load.

Every write pays for its L bytes before it writes them. While the output of a call is held as a
value, the L bytes are charged to bytes, which may stop the render with `memory_limit`. Anywhere
else, a write that would take the output past its limit stops the render with
`the output is larger than N bytes`. A string, or the text of a number, is one write.

A JSON hole walks its value, each value before the values in it, inside at most 498 lists and maps
(`template.md` Limits). At each value, the hole does these in order:

1. Pays 1 step.
2. Stops with the value's own error, if it has one.
3. Pays R2 over a string, or over an object's inline part and regions.
4. Writes the value, after `template.md` JSON scripts and its five escapes, as one write.

A value's own errors are:

- NaN or infinity (`JSON has no NaN or infinity`)
- an object the codec can't write (`can't write JSON: code`)
- an error value, with its own text

A list or map is written as its opening bracket, then each item, a map's key before its value, then
its closing bracket. The commas and colons between the items are writes of their own. A string key
pays R2 over it.

The JSON codec writes an object as one value, in two runs. The first run measures the text of the
object without holding it, and gives the codec's error or the length L of the text. To find a
repeated key, it sorts the offsets of an entries list whose keys are out of order, 4 bytes each, in
scratch that is not charged. The second run writes the text straight to the output, once the object
has paid R2 and L is within the limit. So a codec error comes before the object pays R2, and a
runtime never holds the text of an object that the limit refuses.

`callDefine` with a = the define's func and w = the call's position:

1. An error argument is the result, and the define does not run.
2. If as many define calls are open as the depth limit, with the export counted as 1, the render
   stops with `define calls nest more than N deep`.
3. The define's func runs with the arguments as its first locals. With stream, it writes where its
   caller writes. Else its output is held above its caller's, and at its `end` that output is the
   result.

The compiler made sure that each argument is of its param's type (`template.md` Defines), so a call
checks none.

`callHost` of a function that renders (`template.md` Host functions) passes the sinks after the
arguments. If stream is set and no call's output is held, the pending output is written to the
render's sink. Then the function writes to that sink, within what is left of the output limit, and
the call gives the empty string. Otherwise the function writes into a call arena, and its bytes are
charged to bytes. What it wrote must be UTF-8. The call gives it as a string, or as `html` in HTML
mode. In HTML mode the function puts its reports to the render's sink of reports.

## Checks

A check of a value of a type (`rules.md` Checking) runs funcs of the programs of the type's schema
and of the schemas it imports. The func of a check runs the rules of its type, then calls the checks
of the values inside the value, on the same machine.

A node has a check if both of these hold:

- A value of its type may break a rule: the type, a type that it refines or a type inside it has
  rules.
- The node is a data node or has rules of its own.

`nodes[i].check` names the func of the check. An alias, an import, or a refinement with no rules of
its own has no check, and the check of its base runs for it. `checks` names, for each check that
code calls, the node that the check is of.

A check:

1. Validates the value (`layout.md` Validation), which gives `n`, the byte length of its regions. If
   the value is not valid, the check fails with that error and runs no rule.
2. Sets the limits: those of the caller, or else 2^20 + 2^6 x n steps for the whole check, and
   2^20 + 2^4 x n bytes per rule, at most 2^28 (`rules.md` Cost).
3. Finds the check of the type's node, or of the first node of its base chain that has one. The base
   chain follows `base` through aliases, refinements and imports. If no node has one, the type has
   no rules, and the check ends.
4. Runs that check with a frame for the value: the value's data node, its offset, and no step.

A check's func is compiled for its node. Its code is, in order:

- `rule` of each rule of the base chain, from the data node's end of the chain back to the node.
  A rule of another schema's node is compiled into this program too.
- The checks of the values inside the value, in Check order: `check` of each field, tuple item,
  option payload and box target whose type may break a rule, `checkCase` of a variant or result,
  and `each` of a list or map.
- `checkEnd`.

A frame is a value's data node, its offset, its step, and where its caller goes on. A check's func
has one local, local 0, which holds the value once its first `rule` has read it.

The root takes a frame, and so does each field, item, case payload, element and entry that a check
runs on. An option's payload and a box's target add no level, so they reuse the frame of their
option or box. If local 0 of that frame holds the value already, it is not read again: the value of
the payload is the option's value less one `somes`, and the value of the target is the box's value.
So a chain of options and boxes is read once.

A value nests at most 64 levels (`layout.md` Validation), and only a map's entry takes a frame
without a level of its own. So a check holds at most 2 x 64 + 1 frames. A `rule` takes one more
while its func runs.

A violation's path is the steps of the frames, from the root's (`rules.md` Paths):

| Step | Token |
| --- | --- |
| `check` of a record field | its JSON name. None for the `...` field. |
| `check` of a tuple item | its index |
| `check` of an option's payload or a box's target | none |
| `checkCase` | the case's JSON name, or none with flat |
| `each` of a list | the element's index, or none for a `base64` list |
| `each` of a map, or of an `entries` list | the key's member key. The key and value of the entry below it add none. |

A check's own code costs no step. It pays for the rules it runs, the values it reads and the paths
of its violations. Each rule starts its bytes at 0, with the values built before it dropped. A
violation costs 1 step per byte of its path, before escaping (`rules.md` Cost), charged after the
rule's func has returned. Then the violation is reported, and the caller may end the check there. A
stop ends the check with `cost_limit` or `memory_limit` (Cost) at the path of the innermost frame,
or with the work arena's `too_large`. The violations found before the stop have been reported.

Steps add up over the whole check. A check reports its steps, and the most bytes that any one rule
built.

## Regular expressions

A regex is the program that Go's `regexp/syntax` compiles from the simplified pattern. Its
instructions are pairs of words in `code`, so p, its instruction count, is half the length of
`code`. Instruction 0 fails.

| Word | Holds |
| --- | --- |
| 0 | Bits 0 to 2: the op, 0 fail, 1 match, 2 alternate, 3 empty width, 4 no-op, 5 rune. Bits 4 to 9: an empty width's conditions, as Go's `EmptyOp` (begin line, end line, begin text, end text, word boundary, no word boundary). Bits 16 to 31: the next instruction. |
| 1 | an alternate's other next instruction, or a rune's offset in `ranges`, else 0 |

At a rune's offset, `ranges` holds these words in order:

1. A count c.
2. If c is above 1, four words whose bits 0 to 127 are set for the ASCII scalar values in the set.
3. c pairs of the least and the greatest scalar value of a range. The ranges ascend and do not
   touch.

A literal rune is one pair. A rune folded by case lists each rune of its case folding orbit, so a
runtime needs no case folding tables. Captures are no-ops. `start` is the first instruction.

`matches` runs the program as a Pike VM over the subject's scalar values. The match is unanchored,
and is `true` when any thread reaches a match. For word boundaries, the word characters are ASCII
letters, digits and `_`.

A match reaches each instruction at most once per position, so its work is at most (n + 1) x p for a
subject of n bytes. It costs that many steps, because a unit of the work takes about as long as an
instruction of a run. The cost is the worst case, the same for every pattern of p instructions, even
if a runtime does less work. While no thread is alive and the program reads a rune before anything
else, a runtime may skip to the next rune of that rune's set.

## Lowering

This section is informative, except for the rule that places `exitIfError`, because the cost of a
program depends on it. A compiler may emit any code that has the results and costs given here. The
reference compiler emits these shapes.

- A literal is `const`, `optional.none()` is `none`, and a name is `load` of its local. `this` is
  local 0, a rule's params are the locals after it, and a comprehension takes the next four free
  locals.
- `s.matches(p)` is `<s> matches`, with a the regex of a literal p, or with param set and a the
  local of a rule's param p.
- A call or operator is its operands in order, then `call` or the operator. A conversion of an exact
  operand (below) to the type that it already has emits nothing. A conversion of an operand that is
  not exact has the operand's checked type as its source. As in cel-go, the checker's type picks the
  conversion, so its source is never `any`.
- The value of an exact operand is, in every run, of its checked type or an error. An operand is
  exact unless its type is or holds `any` (`rules.md` Types). The hint of an operator gives the
  class of each exact operand, and 0 for any other.

  The `eq` of a lowered `in` hints `x` and the element type of `c`. The `eq` of a lowered list
  comparison hints the element type of each list.
- An `int` literal of 0 or more is written as a `uint` beside an exact `uint` operand of `<`, `<=`,
  `>` or `>=`, so that the hint names one kind. The result and the cost are the same. No other
  operator takes the two kinds.
- `a && b` is `<a> andLeft E <b> andJoin E:`, and `a || b` the dual. Every `andLeft` of a chain of
  `&&` jumps to the end of the outermost one.
- `c ? a : b` is `<c> branch F, E <a> jump E F: <b> E:`.
- `t.or(x)` is `<t> optOr E <x> E:`, and `t.orValue(x)` uses `optOrValue`.
- A list literal is `listNew` then each element and `listPush`, or `listPushOpt` for `?e`.
- For a map literal whose keys are all literals, with no `?` entry, the compiler sorts and merges
  the keys into positions. The code is `mapNew n`, then in source order each value and a `mapPutAt`
  of its position, so the last value of a key is kept. Any other map literal is `mapNew 0`, then
  each key and value and `mapPut`, or `mapPutOpt` for `?k: v`, then `mapSeal`.
- The root of a chain is its own code. A step `.f` is `sel s, E`, `.?f` is `sel s opt, E`, and `[i]`
  is `<i> index E`. An operand may be an optional unless it is exact and of an object, list or map
  type. When the operand of `[i]` is not a step, `[i]` comes after `exitIfError 0 none, E` if the
  operand may be an optional, or else after `exitIfError 0, E` if it can be an error. So a root that
  is an error or `optional.none()` leaves before `i` runs, as in cel-go. In a chain, `(c ? x : y)`
  is `<c> branch F, E <x> jump J F: <y> J:`. A chain can end marked if it has a `.?` or `[?]` step,
  or a step whose operand may be an optional. Such a chain ends with `chainEnd`. `has(e.f)` is `e`'s
  chain without `chainEnd`, `hasSel s E:`, then `noneFalse` if the chain can end marked.
- `exitIfError k, L` follows every operand of a strict operation but the last. A strict operation is
  an operator, a `call`, a `callHost`, a `callDefine`, a list literal with its elements, a map
  literal with its keys and values, a lowered `in` with its `x`, or a lowered list comparison with
  its `a`. k is the count of values below the operand that the operation would consume, and L is the
  end of the operation. `exitIfError` is not emitted after an operand that can't be an error: a
  `const`, a `none`, or a `load` of a param, a comprehension's variable or a loop's local. It also
  follows every `listPushOpt` and `mapPutOpt` but the last of a literal.

The macros, with r the comprehension's first local:

```
all, exists                  map, filter                       exists_one
<range> iterInit r, D        <range> iterInit r, D             <range> iterInit r, D
const true|false             listNew                           const 0
store r+3                    store r+3                         store r+3
L: iterNext r, X             L: iterNext r, X                  L: iterNext r, X
<p>                          [<p> branch L, N]                 <p>
allJoin|existsJoin r, L      load r+3                          branch L, N
X: load r+3                  exitIfError 0, N                  load r+3; const 1; add; store r+3
D:                           store r+3                         jump L
                             <f>                               N: store r+3; jump L
                             pushAcc r, L                      X: load r+3; const 1; eq
                             N: store r+3; jump L              D:
                             X: load r+3
                             D:
```

`filter` and the three-argument `map` have the bracketed predicate. The transform of `filter` is
`load r+2`.

If c is checked as a list, `x in c` is a loop of 5 instructions per element. For a c that is not a
list when the code runs, it goes on to `in`:

```
<x> <c> iterList r, G
store r+3
L: iterNext r, N
load r+3; load r+2; eq; jumpUnlessTrue L
const true; jump E
N: const false; jump E
G: in
E:
```

If a and b are both checked as lists, `a == b` is a similar loop. `!=` sets ne and swaps the two
constants:

```
<a> <b> iterLists r, G, E
L: iterNext r pair, Y
load r+2; load r+4; eq; jumpUnlessFalse L
const false; jump E
Y: const true; jump E
G: eq
E:
```

The locals of a define's func are its params, then each `let` and `for` at the next free local,
freed at the end of its block. A `for` takes three locals from r, or four with an index. An
expression in a template is lowered as above, inline in its func, and goes on to the next statement
in place of `ret`. The template's variables are locals, and `value` reads its values.

| Source | Code |
| --- | --- |
| literal text | `text k` |
| `{{ e }}` | `<e> emit esc` |
| `{% if c %}A{% end %}` | `<c> test E A E:` |
| `{% if c %}A{% elif d %}B{% else %}C{% end %}` | `<c> test L1 A jump E L1: <d> test L2 B jump E L2: C E:`, a `jump E` after every arm but the last |
| `{% let x = e %}` | `<e> bind r` |
| `{% for x in l %}B{% end %}`, with `for i, x` setting the index bit | `<l> forInit r jump T B': B T: forNext r, B'` |
| the end of a define | `end` |

So a `for` costs 3 steps of its own and 1 per iteration, on top of its list and its body.

## Examples

Each example gives the reference compiler's code for an expression, and the steps and bytes of a run
of it on one value. Operands are written as in the tables. The tests of the reference implementation
check each example.

The values are of this schema:

```json
{
  "text": "string",
  "bytes": { "$type": "list", "of": "u8" },
  "names": { "$type": "list", "of": "string" },
  "person": { "$type": "record", "name": "string", "nick": { "$type": "option", "of": "string" } }
}
```

**1.** `this.startsWith('publishers/') && this.contains('/books/')` on the `text`
`"publishers/1/books/2"` (20 bytes): 11 steps, 0 bytes.

```
0 load 0                     1
1 const 0                    1
2 call startsWith            1 + ceil(31 / 64) = 2
3 andLeft 8                  1
4 load 0                     1
5 const 1                    1
6 call contains              1 + ceil(27 / 64) = 2
7 andJoin                    1
8 ret                        1
```

**2.** `this.all(x, x > 0u)` on the `bytes` `[1, 2, 3]`: 4 steps to start, 5 per element, and 3 to
end, 7 + 5n = 22 steps, 0 bytes.

```
0 load 0
1 iterInit 1, 13
3 const 0                    true
4 store 4
5 iterNext 1, 12             once per element, and once at the end
7 load 3
8 const 1                    0u
9 gt 0x33
10 allJoin 1, 5
12 load 4
13 ret
```

**3.** `this.map(s, s + s)` on the `names` `["abc", "de"]`: 27 steps, 50 bytes. Each element takes
8 instructions and `add`'s R2: 1 over the 2b bytes read and 1 over the 2b bytes built, for strings
of b bytes up to 32. That is 4 + 2 x 10 + 3 steps. The bytes are 8 for the list, 8 + 2b for each
string and 8 for each push: 8 + 22 + 20.

```
0 load 0
1 iterInit 1, 19
3 listNew
4 store 4
5 iterNext 1, 18
7 load 4
8 exitIfError 0, 16
10 store 4
11 load 3
12 load 3
13 add 0x55
14 pushAcc 1, 5
16 store 4
17 jump 5
18 load 4
19 ret
```

**4.** `this.split(',')` on the `text` `"a,bb,"`: 9 steps, 59 bytes. `call split` costs 1, 1 for the
6 bytes of its arguments, 3 for its parts, `"a"`, `"bb"` and `""`, and 1 for their 3 bytes. Its
bytes are 8 + 16 x 3 + 3.

```
0 load 0
1 const 0
2 call split
3 ret
```

**5.** `this.join('-')` on the `names` `["abc", "de"]`: 8 steps, 14 bytes. `call joinSep` costs 1,
2 for the elements, 1 for the 6 bytes of the elements and separator, and 1 for the 6 bytes built.

```
0 load 0
1 const 0
2 call joinSep
3 ret
```

**6.** `this.matches('^a+b$')` on the `text` `"aaab"`: 38 steps, 0 bytes. The regex has 7
instructions, so `matches` costs R1 and 5 x 7, 36 in all.

```
0 load 0
1 matches 0
2 ret
```

**7.** `3u in this` on the `bytes` `[1, 2, 3]`: 22 steps, 0 bytes. 4 instructions to start, 5 for
each element up to the one found, then `const`, `jump` and `ret`.

```
0 const 2                    3u
1 load 0
2 iterList 1, 15
4 store 4
5 iterNext 1, 13
7 load 4
8 load 3
9 eq 0x33
10 jumpUnlessTrue 5
11 const 0                   true
12 jump 16
13 const 1                   false
14 jump 16
15 in 0x63
16 ret
```

**8.** `this == [1u, 2u, 3u]` on the `bytes` `[1, 2, 3]`: 28 steps, 32 bytes. The literal takes 7
instructions and 8 + 3 x 8 bytes. `iterLists` takes 1, each element 5, the end of the range 1,
then `const`, `jump` and `ret`: 1 + 7 + 1 + 15 + 1 + 3.

```
0 load 0
1 listNew
2 const 2
3 listPush
4 const 3
5 listPush
6 const 4
7 listPush
8 iterLists 1, 21, 22
11 iterNext 1 pair, 19
13 load 3
14 load 5
15 eq 0x33
16 jumpUnlessFalse 11
17 const 0                   false
18 jump 22
19 const 1                   true
20 jump 22
21 eq 0x66
22 ret
```

**9.** `{'b': this, 'a': 1}` on the `text` `"x"`: 6 steps, 40 bytes. The keys are constants, so they
are sorted as the code compiles: `'a'` takes position 0 and `'b'` position 1. `mapNew 2` costs
8 + 2 x 16 bytes, and nothing is sorted at run time.

```
0 mapNew 2
1 load 0
2 mapPutAt 1, 0              'b'
4 const 2                    1
5 mapPutAt 0, 1              'a'
7 ret
```

**10.** `{this: 1, 'a': 2}` on the `text` `"x"`: 12 steps, 40 bytes. A key is not a constant, so the
entries are added, 16 bytes each after `mapNew`'s 8, and `mapSeal` sorts them: 1 step, 1 per entry,
and 1 for the 2 bytes of the string keys.

```
0 mapNew 0
1 load 0
2 const 0                    1
3 mapPut
4 const 1                    'a'
5 const 2                    2
6 mapPut
7 mapSeal
8 ret
```

**11.** `this.nick.orValue(this.name)` on the `person` `{"name": "Ann"}`: 6 steps, 0 bytes. `this`
is exact of an object type, so the chain has no `chainEnd`. `nick` is `none`, so `optOrValue` pops
it and the alternative runs.

```
0 load 0
1 sel 0, 3
3 optOrValue 7
4 load 0
5 sel 1, 7
7 ret
```

**12.** `this.name + '!' == 'Ann!'` on the `person` `{"name": "Ann"}`: 12 steps, 12 bytes. A select
may be an error, and so may `+`, so each is followed by `exitIfError`. `add` costs 1, 1 for the 4
bytes read and 1 for the 4 built, and 8 + 4 bytes. `eq` costs 1, and 1 for the 8 bytes compared.

```
0 load 0
1 sel 0, 3
3 exitIfError 0, 7
5 const 0                    '!'
6 add 0x55
7 exitIfError 0, 11
9 const 1                    'Ann!'
10 eq 0x55
11 ret
```

**13.** `this.filter(x, x != 2u)` on the `bytes` `[1, 2, 3]`: 32 steps, 24 bytes. An element that
the predicate keeps takes 10 instructions. An element that it drops takes 5, because `branch` jumps
back to the loop: 4 + 10 + 5 + 10 + 3. The bytes are the list and two elements.

```
0 load 0
1 iterInit 1, 22
3 listNew
4 store 4
5 iterNext 1, 21
7 load 3
8 const 0                    2u
9 ne 0x33
10 branch 5, 19
12 load 4
13 exitIfError 0, 19
15 store 4
16 load 3
17 pushAcc 1, 5
19 store 4
20 jump 5
21 load 4
22 ret
```
