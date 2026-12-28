# Layout

How a value of a data type is laid out in memory, and the layout document that records the layout
for a schema. The layout is the memory layout of the Component Model's [Canonical
ABI](https://github.com/WebAssembly/component-model/blob/main/design/mvp/CanonicalABI.md), with
pointers relative to the arena and two additions: `box` and `map`.

## Arena

An arena is a byte array. A value is an inline part at some offset, plus the regions its pointers
lead to.

| Rule | |
| --- | --- |
| byte order | little-endian |
| pointer | a `u32` offset from byte 0 of the arena |
| bytes 0 to 7 | reserved. No value starts there, so pointer 0 is null. A `.laze` file keeps its header there (`bundle.md`). |
| alignment | every value starts at a multiple of its alignment |
| empty string | length 0, pointer 1 |
| empty list or map | length 0, pointer equal to the element's alignment |
| bound | a size, and the byte length of a list or string, is below 2^28 |
| arena | at most 2^32 - 1 bytes. An allocation that would pass the limit fails `too_large`. |
| moving | a value moved `d` bytes on, with the regions it points to, has `d` added to each pointer of a non-empty string, list or map, and of a box. An empty one keeps its pointer. |

### Writing

A value is written in two steps. First its parts are allocated: its inline part, and each string,
list, map and box target that it points to. A builder allocates its list or map when it finishes
(Building). Then each field is set to point at its part.

Only an allocation can fail, with `too_large` when the arena has no room, because only an allocation
takes bytes of the arena. An allocation that fails takes no bytes. Setting a field writes in place
and cannot fail, so no write to a value is ever dropped.

A pointer may be set to a region that another pointer already leads to. The two pointers then share
the region, and a write through one is seen through the other. Sharing is a property of memory only:

| Where | Sharing |
| --- | --- |
| an arena | allowed, within one arena. A pointer never leads to another arena. |
| canonical bytes | none. A copy allocates a region for each pointer, so it un-shares the value. |
| validation | fails `overlap` at the second pointer to a shared byte (Validation) |
| a call | the value is copied first (`abi.md` Contained value) |

### Building

A list or map whose length is not known when it starts is built on the arena's top region. The top
region is a stack of scratch bytes at the end of the arena's buffer, which grows down while the
values grow up. Values and the top region share the arena's limit. A builder stages each element on
the top region. When it finishes, it copies the elements into the values in one allocation, so each
element is copied once.

| Step | |
| --- | --- |
| start | The builder notes the top region's length, its base. |
| append | Pushes a zero element on the top region and returns it. What the element points to, such as a string's bytes, is allocated in the values while it is staged. |
| finish | Allocates one region of the values for the staged elements, at the element's alignment, copies them into it in the order they were staged, and pops the top region to the base. It gives the region and the element count, which a list or map field is then set to. With no element staged, the list is empty. |
| finish a map | As finish, with the entries in strictly ascending key order. The entries are sorted by key, stably, and of entries with equal keys only the last staged is kept, whole. An earlier entry is not copied, and what it points to stays in the values, pointed to by nothing. |

To finish a map, a builder copies entries that are already in strictly ascending key order as they
are. It sorts any others through a permutation of their indexes, which it pushes on the top region.
The sort takes O(n log n) time and allocates nothing.

Builders nest last in, first out. A builder that starts after another, such as one for a list in a
staged element, finishes before the other appends again or finishes. A builder that is abandoned
pops what it staged. What its elements allocated stays in the values, and nothing points to it. A
decode of JSON or CBOR (`json.md`, `cbor.md`) stages on the top region too, and nests with builders
in the same way.

A staged element is not part of a value until its builder finishes and a field is set to the list.
Validation does not reach staged elements.

An append fails `too_large` and stages nothing if the arena has no room for the element, or if the
staged elements would take 2^28 bytes or more. A finish fails `too_large` and takes no bytes of the
values if the arena has no room for the copy. A builder that failed can still be abandoned.

## Kinds

| Kind | Size | Align | Inline part |
| --- | --- | --- | --- |
| `bool`, `s8`, `u8` | 1 | 1 | the value. `bool` is 0 or 1. |
| `s16`, `u16` | 2 | 2 | the value |
| `s32`, `u32`, `f32`, `char` | 4 | 4 | the value. `char` is a Unicode scalar value, and a float is its IEEE 754 bits. |
| `s64`, `u64`, `f64` | 8 | 8 | the value |
| `string` | 8 | 4 | pointer, then byte length. The pointer leads to that many UTF-8 bytes, alignment 1. |
| `list` | 8 | 4 | pointer, then element count. The pointer leads to the elements back to back, at the element's alignment. |
| `list` with `len` n | n × element size | element align | the n elements, inline |
| `map` | 8 | 4 | a `list` of its entry tuple `(key, value)`, in strictly ascending key order |
| `box` | 4 | 4 | a pointer to one value, never 0 |
| `record`, `tuple` | see Records | | the fields in order |
| `variant`, `option`, `result`, `enum` | see Cases | | a discriminant, then the payload |
| `flags` | 1 for up to 8 flags, 2 for up to 16, else 4 | equal to size | flag i is bit i |

A rule declaration has size 0 and alignment 1, and holds no value.

### Records

A record's or tuple's fields are inline in order. Each field starts at the end of the previous one
rounded up to its own alignment. The first starts at 0. The alignment is the largest field
alignment. The size is the end of the last field rounded up to the alignment.

### Cases

A `variant` has one case per declared case, an `option` has two (`none`, `some`), a `result` has
two (`ok`, `error`), and an `enum` has one per name. A case may have no payload.

| Part | Value |
| --- | --- |
| discriminant | the case index, as an unsigned integer of 1 byte for up to 256 cases, 2 for up to 65536, else 4 |
| payload align | the largest alignment of the payloads, or 1 |
| align | the larger of the discriminant size and the payload align |
| payload offset | the align |
| size | payload offset plus the largest payload size, rounded up to the align |

## Canonical bytes

A value's canonical bytes are the bytes that an empty arena holds after the value is copied into it.
Two equal values have the same canonical bytes. Schema hashes (`schema.md` Hash), bundles
(`bundle.md`) and `expr` offsets are defined on them, so the order below is frozen.

1. The arena starts as 8 zero bytes.
2. Allocating `n` bytes at align `a` appends zero bytes up to a multiple of `a`, then `n` bytes, and
   returns their offset.
3. The value's inline part is allocated first, at offset 8.
4. Then its pointers are followed depth first. Each pointer's region is allocated, and the
   pointers in that region are followed, before the next pointer. Within a value, pointers are
   taken in field order, element order, or the present case's payload.

| Pointer | Region |
| --- | --- |
| a string of length n > 0 | n bytes at alignment 1 |
| a list or map of n > 0 elements | n elements, at the element's size and alignment, then each element's pointers in index order |
| a box | the target's inline part |

Every byte that holds no part of the value is 0: padding, the bytes past a case's payload, and the
bytes of an absent payload. A value built in place, such as with a builder, need not be in this
order. Copying it gives its canonical bytes.

### Contained values

A value is contained in an arena when the arena holds the value and nothing else, so the arena's
bytes can stand for the value. Its inline part is at offset 8, and every byte of the arena that it
does not use is 0, the reserved bytes included. Its regions may be in any order. A value's canonical
bytes are contained.

A value that is built first in an empty arena is contained, and so is one that is decoded into an
empty arena. A value is no longer contained if the arena also has bytes that no region uses:
a second value, a string that a field was set to and then replaced, or what an abandoned builder
allocated. A value that shares a region (Writing) fails validation with `overlap`, so it is not
contained either.

Validation marks each byte that a region uses, so it can also tell whether a value is contained: the
value is at offset 8, and every unmarked byte is 0. A call across wasm memories sends a contained
value as its arena, and copies any other value first (`abi.md` Contained value).

## Validation

Validation checks that the bytes at an offset of an arena are a value of a type. It does not check
`$rules`. It fails with the first of these codes that it finds, in the order given below the table.

| Code | At | When |
| --- | --- | --- |
| `out_of_bounds` | 0 | the arena is shorter than 8 bytes or longer than 2^32 - 1 |
| `out_of_bounds` | the region | a region ends past the arena |
| `misaligned` | the region | a region does not start at a multiple of its alignment |
| `overlap` | the region | a region shares a byte with another, or with bytes 0 to 7 |
| `too_large` | the value | a string or list of 2^28 bytes or more |
| `bad_utf8` | the string's bytes | a string that is not UTF-8 |
| `bad_bool`, `bad_char` | the value | a `bool` that is not 0 or 1, or a `char` that is not a Unicode scalar value |
| `bad_discriminant` | the value | a discriminant not below the case count |
| `bad_flags` | the value | a bit set at index n or above, where n is the flag count |
| `null_box` | the box | a `box` pointer of 0 |
| `unsorted_map` | the entry | a map entry whose key is not greater than the one before |
| `depth_limit` | the region root it is in | a value more than 64 levels deep |

Validation checks the arena's length, then the root's region, then each part of the value in the
order of canonical bytes (Canonical bytes): fields, elements and the present case's payload in
order, with each pointer's region and the parts in it before the next part. Within one part:

| Part | Order |
| --- | --- |
| a region | `misaligned`, `out_of_bounds`, `overlap` |
| a string | `too_large`, its region, `bad_utf8` |
| a list or map | `too_large`, its region, `depth_limit` of its first element, its elements |
| a box | `null_box`, its region, `depth_limit` of its target, its target |
| a variant, option or result | `bad_discriminant`, `depth_limit` of the payload, the payload |
| a map entry | its key, `unsorted_map`, its value |

The root's `depth_limit` comes after its region. The region of an empty string, list or map has no
bytes, yet its pointer must be aligned and at most the arena's length.

A region is the bytes that a pointer leads to, or the root's inline part.

A value's level is the number of records, tuples, lists, maps, variants, results and flags values
that it is in, itself included, so a root of one of these kinds is at level 1. An option, box,
alias, refinement, string, enum or other scalar adds no level. Neither does a map's entry tuple,
because its key and value are in the map.

A region root is one of these:

- the root
- a box's target
- a list's first element, or the value of a map's first entry
- the payload of a variant, an option or a result

Every value is reached from its nearest region root without following a pointer or a payload. A
node's `height` is the most levels that a value of the node spans that way (Nodes). So a region root
in a value at level L, with L 0 for the root, reaches past level 64 exactly when L plus the `height`
of the region root's node exceeds 64. Validation fails at the first such region root. An empty list
or map at level 64 is valid. The limit is fixed, so every implementation accepts the same values,
and decoding fails as validation does (`json.md` Errors, `cbor.md` Errors).

Validation takes a work arena, which is not the arena that holds the value. It marks each byte of
the regions that it has claimed in the work arena's free space, which is the bytes between the work
arena's values and its top region. The marks take at most 2 bits for each byte that the value's
regions span. Validation leaves the work arena's values and top region as they were.

If the work arena would pass its limit, validation stops with the work arena's `too_large`, which an
implementation reports apart from the codes above. That stop says nothing about the value, which can
be validated with a larger work arena.

A reader may read bytes that were not validated. It computes each offset and each region's size,
such as a pointer plus an index times an element's size, without wrapping, so a bad pointer or
length never leads to other bytes. An offset or size past 2^32 - 1 is an error, and so is a read
past the end of the arena. The implementation decides how the error shows, such as a panic.

## Layout document

A schema's layout is a value of `layout.json#layout`, kept with the schema's document in its bundle
(`bundle.md`). It is a function of that document and of the hashes and layouts of its imports. Every
tool computes the same canonical bytes for it.

The `$doc` of each field in `layout.json` says what the field holds. The sections below say how to
compute the fields.

### Nodes

A node has the parts of its type in `shape`. The `shape` of a reference node is `base`. Any other
node is a data node, and its `kind` gives its `shape`:

| `kind` | `shape` |
| --- | --- |
| `list`, `map`, `option`, `box`, `sink`, `source` | `elem` |
| `record`, `tuple` | `record` |
| `variant`, `result` | `variant` |
| `enum`, `flags` | `labels` |
| any other | `leaf` |

An import stub is a reference node for references `<alias>.<name>`. Its `size`, `align`, `plain` and
`height` come from its import's layout.

The `checks` of a record or a tuple are an entry for each field that is not `plain`, in order. The
entry's node is the field's node followed through `alias` and `refines` to a data node or a stub.
Its `kind` is that node's `kind`, which for a stub is the kind that its chain ends at. If the node
is a data node of a record or tuple with at most 16 `checks`, those `checks` take the place of the
entry, each with the field's offset added to its offset and 1 added to its `levels`. A stub always
has an entry of its own. So a schema's layout has at most 16 `checks` for each field that it
declares.

Validation visits a record's `checks` in order, and nothing of a `plain` value. An entry whose kind
is `string`, `bool` or `char` needs nothing more of its node, so a reader can check it without
reading the node.

To deref a node is to follow `base` until a data node. A deref crosses at most 64 imports and 64
refinements (`schema.md` Structure).

A rule, an interface or a world is a declaration but not a type, and its node has the kind `rule`,
`interface` or `world`. The node's `size` and `height` are 0, its `align` is 1, its `plain` is
false, its `expr` is 0 and it has no `json`. The node of a sink or a source has the kind `sink` or
`source`. It is otherwise the same, except that its `shape` is `elem`, with the node of its `of`. A
trusted type's node has the layout of a `string`.

### Interfaces

`interfaces` holds a record for each interface, and `worlds` one for each world, both in
declaration order. A member's `type`, and the `type` of each of its params, is the node of that
type expression (Node order). A member's `hash` is its func hash (Func hash).

A world's entry names an interface by two indexes. The first is the package that declares the
interface: 0 for the world's own, and otherwise 1 plus the index of the `$use` entry in `imports`.
The second is the index of the interface in that package's `interfaces`.

### Depth

A type's depth is how many levels deep its least value is, where a box counts as a level too
(`schema.md` Structure, Inhabited). It is at most 64.

| Node | Depth |
| --- | --- |
| a primitive or an enum, an `option` | 0 |
| a list without `len`, a `map`, a `flags` type, a `variant` or `result` with a case without a payload | 1 |
| any other `variant` or `result` | 1 more than its least payload's |
| a `box`, a list with `len` | 1 more than its element's |
| a `record`, a `tuple` | 1 more than its greatest field's |
| a reference node | its target's. A stub's comes from `depths` of its import's layout. |

A type that has no finite value has no depth. One walk computes every depth. It takes the nodes of
depth 0, then those of depth 1, and so on to 64, and counts each node that it takes towards the
nodes that hold it. A node that the walk never takes fails `uninhabited`.

### Node order

1. Declarations, in `declarations` order (ascending name bytes), take nodes 0 to n - 1. Every
   declaration takes one. A name's node is the index of its entry.
2. Anonymous types follow, depth first, parent before children. The walk takes each declaration in
   order. Within an expression it takes `of`. For a map it takes the entry tuple, then `key`, then
   `value`. It takes `items`, record fields and variant cases in order, and `ok`, then `error`. In
   an interface it takes each member in order: each param of a func, then its result, or the value's
   type. It does not walk a case without a payload, an absent `result` arm or rule params.
3. Leaves follow, in order of first use in the same walk.

An anonymous type is one of two kinds of expression inside another expression: a kind expression,
other than a primitive kind without `$rules`, or a reference with `$rules`. A map's entry tuple is
anonymous too.

Inside an expression, a reference without `$rules` takes no node. It names the declaration's node,
even if the declaration is an alias, or the stub for `<alias>.<name>`.

A leaf is a primitive kind without `$rules`, one node per kind, or an import stub, one per
`(from, decl)`. A sink and a source are anonymous, and so is the `of` of either unless it is a leaf
or a reference.

Structurally equal anonymous expressions are separate nodes, so a node is not a type identity.

### Expressions

`expr` is the offset of a `type` value in the compiled schema's `.laze` file, where the document
follows the compiled schema's inline part as canonical bytes (`bundle.md` Value). A reader uses
`expr` as it is. From it a reader gets names, `$json` and `$rules`.

| Node | `expr` |
| --- | --- |
| declaration | the declaration's value |
| anonymous type | its expression |
| map entry tuple | the map's expression |
| primitive leaf | its first use, which gives the kind only |
| import stub | its first use, a reference expression. The import's declaration has the type's expression. |

A data node's `fields[i]` is field i of its `recordType`, or item i of its `tupleType`. Its
`cases[i]` is case i of its `variantType`. A field's `$json` is on the field's type expression,
inside the record's expression.

### JSON

A node's `json` holds what a codec of JSON or CBOR needs beyond the node itself: its JSON names
(`json.md`), a hash index over them and its `$json` options (`schema.md` JSON mapping). A node
without names or options has no `json`. A reference node has none either, because its JSON mapping
is its target's, and a reader derefs through the layout.

#### Names

| Kind | `names[i]` | Indexed in `slots` |
| --- | --- | --- |
| `record` | the JSON name of field `i`: its `name` option, else its name | every field but `rest` |
| `variant` | the JSON name of case `i` | every case but `fallback` |
| `result` | `ok`, `error` | both |
| `enum` | case `i` | every case |
| `flags` | flag `i` | every flag |
| any other | empty | empty |

The rest field, whose name is `...`, and the fallback case keep their place in `names`, so an
index into `names` is always a field, case or flag index. They are left out of `slots`, so no key
finds them.

`classes[c]` is the first case whose payload has JSON class `c` (`schema.md` Untagged variants). If
no case has the string class, the entry for that class is the first case whose payload is an `s64`
or `u64`. An entry without such a case is none.

A node has at most 2^16 names (`schema.md` Errors).

#### Hash

The hash of a key, its UTF-8 bytes, is a `u32`. All arithmetic is on 32 bits and wraps.
`le32(key, i)` is the four bytes from `i`, little-endian, and `rotl` rotates left.

```
hash(key, seed):
  n = len(key)
  h = seed ^ n
  for i = 0; i + 4 <= n; i += 4:
    h = (rotl(h, 5) ^ le32(key, i)) * 0x9E3779B1
  if n & 3 != 0:
    if n < 4: w = key[0] | key[n >> 1] << 8 | key[n - 1] << 16
    else:     w = le32(key, n - 4)
    h = (rotl(h, 5) ^ w) * 0x9E3779B1
  return h
```

Every byte of the key is read. The tail is one more word: the last four bytes of the key, which
overlap the word before, or all of a key shorter than four bytes.

#### Building the index

For a node with `n` indexed names:

1. If `n` is 0, `slots` is empty and `seed`, `shift` and `probes` are 0.
2. The slot count is the smallest power of two that is at least `2n`, so at least 2. `shift` is
   32 minus its log2.
3. For a seed, a name's home is the slot `hash(name, seed) >> shift`. Take the names in order of
   home, and names with one home in index order. Put each name in the first empty slot from its home
   on, wrapping at the end. The slot holds 1 plus the name's index. A name's displacement is how
   many slots past its home it is.
4. `seed` is the one from 0 to 63 whose displacements have the least sum, the lowest on a tie.
5. `probes` is 1 plus the longest run of full slots, counting a run that wraps.

Half the slots stay empty, so every run ends and every lookup stops within `probes` slots.

The sum of a seed's displacements does not depend on the order in which names are placed. It follows
from how many names have each home, in one pass over the slots. In the order of step 3, each name
goes after the one before it, unless it wraps. So each seed takes time linear in the names and
slots, whichever names collide.

#### Lookup

`find` serves records, variants, results, enums and flags alike. A node whose `json` is none has no
names, and finds nothing.

```
find(json, key) -> index or none:
  if json.slots is empty: return none
  mask = len(json.slots) - 1
  j = hash(key, json.seed) >> json.shift
  repeat json.probes times:
    s = json.slots[j]
    if s == 0: return none
    if json.names[s - 1] == key: return s - 1
    j = (j + 1) & mask
  unreachable
```

A record decoder may first compare the key with the field after the last one matched, `next`, and
take it without a hash when they are equal and `next` is not `rest`. The result is the same.

A node is a fixed-size record, and so is its `json`. An implementation can therefore take the node
array once per schema and read fixed fields at constant offsets, and follow `json` only for a node
with names or options.

## Layout hash

A type's layout hash says whether the bytes of a value can be read as another type. Two types with
the same layout hash have the same layout and the same names, in the same order, all the way down. A
service compares the hashes of one type in two versions of a schema, or of two types in two schemas.
If they are equal, it uses the value where it is. If they differ, it converts the value.

| The hash covers | It leaves out |
| --- | --- |
| kinds, and so sizes, alignments and offsets | `$rules`, `$json` and `$doc` |
| the names of fields, cases and flags, and their order | the names of declarations, and the schema each is in |
| a fixed list's length | whether a type is declared or written in place |
| every type the type reaches | types it does not reach |

The names of a cycle's declarations still count in one way: the one that sorts first is number 0 of
the cycle (Computing). So a cycle's hashes can change though its layout does not, when a declaration
of the cycle is renamed or a type written in place becomes a declaration. A service then converts a
value that it could have read as it is. Equal hashes always mean equal layouts.

Names are covered because layout alone does not tell `first` from `last` when both are strings and
are swapped.

Equal hashes say nothing about rules. Bytes from elsewhere are still validated (Validation), and
checked against the rules of the type they are read as. The hash only tests equality: adding a case
to an enum changes the hash, though every old value is still valid.

A schema's own hash (`schema.md` Hash) is the schema's identity. It changes when a rule changes, and
a layout hash does not.

### Computing

References are followed to the data node they end at, so plain aliases, refinements and import stubs
are not types of their own here. A map's entry tuple is not one either.

Types that reach each other form a cycle, and so does one that reaches itself. Each cycle is hashed
once, after the types outside it that it reaches. Every other type is hashed alone. Either way, the
text to hash is the line `layout 1`, then one line per type, each ended by a newline. A type's line
is its kind and these words, separated by spaces:

| Kind | Words |
| --- | --- |
| a number, `bool`, `char` or `string` | none |
| a trusted type | its package and name (Trusted words) |
| `list` | the length, if it is fixed, then the element |
| `option`, `box` | the element |
| `map` | the key, then the value |
| `tuple` | each item |
| `record` | `name:type` for each field |
| `variant`, `result` | `name:type` for each case, or `name` for one without a payload |
| `enum`, `flags` | each name |

A type in a line is written as the first of these that applies:

1. A number, `bool`, `char` or `string`: its kind. A trusted type: its word (Trusted words).
2. A type of the same cycle: `@` and its number.
3. Any other type: the lowercase hex of its layout hash.

The numbers of a cycle start with 0 for its declaration whose name sorts first, by bytes. Every
cycle has a declaration, since types written in place only nest. An alias or a refinement that names
a type of the cycle is not a declaration of the cycle. The other types are numbered in the order in
which the lines first write them, and the lines are in number order.

The layout hash of a type hashed alone is the sha256 of its text. That of type `n` of a cycle is the
sha256 of the line `<hex> n`, ended by a newline, where `<hex>` is the lowercase hex sha256 of the
cycle's text.

Imports have no cycles, so a cycle of types is in one schema and is numbered by the names there. The
hash of an imported type is therefore the one in its own schema's `hashes`, and a tool reads it
there.

For example:

```json
"item": {
  "$type": "record",
  "title": "string",
  "qty": "u32",
  "parent": { "$type": "option", "of": { "$type": "box", "of": "item" } }
},
"order": { "$type": "record", "id": "u64", "items": { "$type": "list", "of": "item" } }
```

`item` is in a cycle with its option and box, so the text is:

```text
layout 1
record title:string qty:u32 parent:@1
option @2
box @0
```

Its sha256 is `e1ef065eec4a2a0fc2530d5328b2c784a841f258fc542fb526dcf0ee16bf353e`, and the layout
hash of `item` is the sha256 of that, ` 0` and a newline:
`bebe37c5cf5b8b9007c50a640cee10ab9fd2b8317dfa7f026c9c2143885dfc0a`. The text of `order` is below,
with the hash of its list, and the sha256 of it is
`eceac2fa1572dd3489dab4151ea909d31572a39377f1c3e8c2c35d48fd20dbab`:

```text
layout 1
record id:u64 items:fff49bd67b804128522d28f2eff133ce356695075aac07de09685ebe5403a711
```

### Trusted words

A trusted type's word is `trusted`, a space, the package of the schema that declares it, `#` and its
name. The package is written as its name and its compatibility line (`schema.md` Packages), not its
version: `laze:html` for a package without a version, `example:sql@2` for any `2.x.y`,
`example:sql@0.3` for any `0.3.y`, and `example:sql@0.0.5` for `0.0.5`. So the versions of one line,
which a build selects among, write one word, and a schema compiled against one of them links to any
other. The word of the type `query` of `example:sql@2.4.1` is `trusted example:sql@2#query`.

A trusted type is a declaration that no type reaches, so it is hashed alone. Its layout hash is the
sha256 of `layout 1` and its word, each ended by a newline.

## Func hash

A member's func hash says whether two sides can exchange bytes for it: they can exactly when its
hashes are equal. It is the sha256 of two lines, each ended by a newline. The first line is
`func 1`. The second is in the table. Each type in it is written as in a line of a layout hash
(Computing): the kind of a number, `bool`, `char` or `string`, the word of a trusted type, and
otherwise the lowercase hex of the type's layout hash. A type written in place has a layout hash as
a declared type does. A sink is written `sink` and its `of`, and a source `source` and its `of`.

| Member | Second line |
| --- | --- |
| a func | `params`, each param's type in order, then `result` and its type if it has one |
| a value | `value` and its type |

So `(A) -> B` and `(A, B)` have different hashes, and so do a value and a func without params. The
hash does not cover the names of the member and its params, `$doc`, `$rules` or `$json`. A new
member leaves the hashes of the other members as they are.

For example, a func with the params `name`, a `string`, `times`, a `u32`, and `out`, a sink of
`html.html` of `laze:html`, has the text below, and the func hash
`c97ec1c08220d6716a143f30753836127101ab4a0867c3fb422e2a0c4159dda1`:

```text
func 1
params string u32 sink trusted laze:html#html
```

## Example

```json
{
  "$schema": "laze:schema",
  "$package": "example:shop",
  "$use": { "api": "example:api" },
  "item": {
    "$type": "record",
    "id": "api.id",
    "name": "title",
    "stock": { "$type": "map", "key": "string", "value": "u32" },
    "note": { "$type": "option", "of": "string" },
    "next": { "$type": "option", "of": { "$type": "box", "of": "item" } }
  },
  "label": "title",
  "title": { "$type": "string", "$rules": ["maxLength(64)"] }
}
```

`api.json` declares `"id": "string"`.

| Node | From | Kind | Size | Align | Other |
| --- | --- | --- | --- | --- | --- |
| 0 | `item` | `record` | 44 | 4 | `record`: `fields` and `checks` 8 at 0, 2 at 8, 3 at 16, 5 at 24, 6 at 36; `checks` kinds `string`, `string`, `map`, `option`, `option`; `height` 2 |
| 1 | `label` | `string` | 8 | 4 | `base`: `alias` 2 |
| 2 | `title` | `string` | 8 | 4 | |
| 3 | `item.stock` | `map` | 8 | 4 | `elem`: `type` 4; `height` 1 |
| 4 | its entry | `tuple` | 12 | 4 | `record`: `fields` 9 at 0, 10 at 8; `checks` 9 at 0, kind `string`; `height` 1 |
| 5 | `item.note` | `option` | 12 | 4 | `elem`: `type` 9 |
| 6 | `item.next` | `option` | 8 | 4 | `elem`: `type` 7 |
| 7 | its `of` | `box` | 4 | 4 | `elem`: `type` 0 |
| 8 | `api.id` | `string` | 8 | 4 | `base`: `import` from 0, decl 0 |
| 9 | `string` | `string` | 8 | 4 | `expr` the map's `key` |
| 10 | `u32` | `u32` | 4 | 4 | `plain` |

`item.name` names `title`'s node, 2, though `label` aliases it. Node 8 is the first leaf because
`id` is `item`'s first field.
