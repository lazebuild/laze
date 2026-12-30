# Implementing the JSON codec

How a library decodes and encodes laze JSON fast and without allocating. `spec/json.md` says what
the codec does and is normative. This guide says how, for Rust, Go, TypeScript and Zig alike. Where
the two disagree, the spec wins and the guide is fixed. `conformance/json` tests the behaviour both
describe.

Goals, in order: the codec is correct and bounded, it does no work the input doesn't need, and it
allocates nothing outside the arena that it is given. One design serves every language, so the suite
tests one behaviour and the benchmarks compare the same work.

## Shape

- The layout is the source. Sizes and offsets come from each type's layout node. Keys, cases, flags
  and `$json` options come from the node's `json` (`layout.md` JSON), which the compiler writes when
  the schema resolves. Generated code embeds both in its bundle. A codec reads them in place (Names
  and options). It builds nothing, reads no schema document and caches nothing.
- Values are written as bytes at arena offsets, by little-endian stores into byte slices. Decode
  and encode use no `unsafe`, no host structs and no reflection.
- The codec makes one pass over the input. It has no token buffer, no DOM and no second parse,
  except the tagged read-ahead (Variants), which is bounded.
- The codec never holds a text. Decode reads a source through a window, and encode writes a sink in
  pieces. Text in memory is a source, and a text in the arena is a sink. So there is one decode and
  one encode.
- Control flow is a loop over an explicit stack of at most 64 frames. The frames are on the arena's
  top, except that Rust keeps the encoder's in a fixed array. Nothing recurses. Skipping a value and
  computing a pointer are loops with a depth counter, bounded by the same 64.
- Every quantity the input controls has a limit, checked where it grows, and fails with an error
  code. Assertions cover only what the codec itself guarantees.

## Bounds

| Quantity | Limit | Checked | Fails with |
| --- | --- | --- | --- |
| text that is read | 2^32 - 1 bytes. One that is written has no limit. | each read | `too_large` at 2^32 - 1 |
| window of a decode | 2^14 + 1 bytes, or a quarter of the free bytes if that is less | on entry | `too_large` at 0, if it is under the port's least |
| number | 2^14 bytes, so it fits in a whole window with the byte after it | when the window is full | `too_large` at the number |
| key, name of a case or flag | the free bytes | each one, also if it lies whole in the window | `too_large` at the string |
| text of an object up to its tag | the free bytes | when it leaves the window | `too_large` at the `{` |
| piece of an encode | 4 KiB, or a quarter of the free bytes if that is less | on entry | `too_large` at 0, if it is under the port's least |
| levels (`layout.md` Validation), including skipped values | 64 | each value, by its node's `height`, and each skipped `[` or `{` | `depth_limit` |
| string, or list inline bytes | 2^28 - 1 bytes | each append or staged item | `too_large` at the string or item |
| arena: values and working state together | the block, of at most 2^32 - 1 bytes | each allocation and `push` | `too_large` at the value allocating or pushing |
| option and box hops without a token | the node count of the chain's schema, and 2^16 hops in all | each hop | `wrong_type` at the value |
| loop steps | the length of the text | every step consumes a token | - |

The arena doesn't bound the length of a text. A decode of a small value after a gigabyte of spaces
needs no more memory than one without them. So a server that wants a limit on that counts the bytes
in its source, and refuses a read past it.

Where a decode without room stops depends on the size of the arena and on the port. So a suite can
compare the code of that `too_large`, but not its offset.

Sizes and offsets are `u32` everywhere: input positions, arena offsets and top distances, counts,
node and field indices. Only the offset of an error is a `u64`, because a text that is written has
no limit.

## Names and options

A node's `json` holds what a codec needs and the layout node does not:

| Field | On | Holds |
| --- | --- | --- |
| `names` | record | the JSON key of each field, in field order |
| `names` | variant, result, enum | the JSON name of each case, in case order |
| `names` | flags | the name of each flag, in bit order |
| `slots` | a node with names | a hash index from a name to its place in `names`. The rest field and a tagged variant's `fallback` case are left out |
| `classes` | untagged variant | from a JSON class to its case index. `string` is the `s64` or `u64` case when no case of class string exists |
| `rest` | record | index of the rest field, whose `$json` name is `...` |

The key of a field or of a variant case is its `$json` name, else its name. `tag`, `shorthand`,
`untagged`, `entries` and `base64` are the expression's `$json` options as written. `fallback` is
the index of the case that the option names. `layout.md` JSON is the normative text, with the hash
and the build of `slots`.

Each one has a reason:

- `slots` replaces a scan of `names`, which is O(F) compares per member and O(F²) per record, with
  one hash and usually one compare.
- `classes` turns untagged dispatch into one read. Folding the wide-integer fallback into the
  `string` slot also gives the encoder its `unrepresentable` test. A 64-bit payload written as a
  string is unrepresentable when `classes[string]` names another case.
- `rest` stops a scan of `names` per unmatched key.

The encoder needs nothing more, because `names[i]` is the key, case name or flag name it writes.

A codec's type is a linked schema and a node index. Per value the codec loads the layout node, a
fixed 40-byte record, and reads its fields at constant offsets. A node with names or options has one
more pointer, to its `json`, a fixed 68-byte record. The children of a node, which its
`shape` holds, are indices in the same schema. The codec follows a child that is a reference to
its data node, and only an import stub moves to another schema.

A type is two numbers: the place of its schema in the list, and its node index. A frame holds them,
because a spilled frame is bytes and cannot hold a pointer. Each entry of the list has its node
array ready, so the codec reads a node as `list[place].nodes[index]` and keeps nothing for the
schemas that it reaches. To cross an import is to change the place.

A record member is found in two steps. Prediction compares the key with the name of the field after
the last match. On a miss, `find` hashes the key and reads `slots` (`layout.md` Lookup). The
compiler picks the seed that displaces the fewest names, so most names are in their first slot. The
hash takes every byte of the key in 32-bit arithmetic, so every language computes the same slot.

A chain of options and boxes that reads no token, such as `cyc` (`option<box<cyc>>`), is valid
(`schema.md` Structure). Its only JSON value is `null`. The codec bounds the chain at run time
(Bounds).

A per-field `optional` bit and a `required` bitset were rejected. At record close only unseen fields
are visited, and they are few, so the bits would save nothing measurable. Add them only if a
benchmark shows a need.

## Decoder

```rust
pub fn decode(a: &mut Arena<'_>, ty: Type<'_>, text: &mut dyn Source) -> Result<u32, Error>

struct Frame {      // 48 bytes
    op: Op,         // u8: List, Tuple (and fixed list), Record, Tagged, Cased, Map, Entries, Flags
    space: Space,   // u8: Arena or Top, where `off` points
    level: u16,     // the container's level (`layout.md` Validation)
    ty: Ty,         // place and node index; Record, Tagged: the record's, or NONE
    off: u32,       // this value's inline part: an arena offset, or a top distance
    at: u32,        // input offset of its '{' or '['
    base: u32,      // top length when it opened; Record, Tagged: after its seen bitset
    count: u32,     // items or members read
    next: u32,      // Record: predicted field; List, Map, fixed list: element size; Cased: 1 once read
    aux: Ty,        // List, Map, fixed list: element type; Tagged: the variant; Cased: the case
    dup: u32,       // Record, Tagged: input offset of the first repeated field's value, or 0
    held: u32,      // Tagged: the bytes of the text before its tag, below `base`
}
```

The decoder keeps nothing between calls. A call's state is the input position, the arena, `depth`
and `fr`, the innermost open frame. A frame exists exactly while its array or object is open, so
`depth == open containers`, at most 64. When a container opens inside another, the parent's frame is
spilled onto the arena's top as 48 bytes, and the child's `base` is taken after the spill. The 48
bytes are twelve little-endian `u32`s. The first packs `op`, `space` and `level`, and `ty` to `held`
follow. Go spills 36 bytes, because it keeps schemas in slots and packs a slot into a node index.
When the child closes, the top is popped to the child's `base`, and the parent is reloaded from the
spill and popped. So a call pays 48 bytes per level of nesting, not a fixed stack zeroed on entry.
The only memory is the caller's arena, so a call allocates nothing.

### The window

The window is the first item on the arena's top, so it is there for the whole call and gone after
it. It never grows. Positions are byte offsets in the text, and one number maps them to the memory.
When the decoder needs more text and the window is full, it moves the bytes that it still needs to
the start of the window, and reads on. Those are the token in progress: a literal, a number, an
escape, or a character that the window cuts.

- A string that is a value goes to the arena's values in the pieces that the window has, so its
  length has no other cost.
- A number is parsed in the window, so it has to be shorter than that. A smaller arena has a smaller
  window, so there a number of less than 2^14 bytes may fail too.
- A key, and the name of a case or a flag, is looked up before anything is placed. If it lies whole
  in the window, without escapes, it is compared there. Otherwise it goes to the arena's values
  until the lookup is done.
- The text of an object whose tag is late is held outside the window (Variants).

The result must not depend on how the source cuts its reads. So where a read could end inside a
token, the decoder reads on before it decides. It also asks for the room that the worst cut would
take, whether or not this read took it. The suites run each case with reads of one byte and in
arenas of many sizes, and compare the value, the code and the offset. Only `too_large` differs, as
what an arena has room for depends on its size.

### Where bytes go

A value's inline part is written at its slot, `(space, off)`:

| Space | Holds | Why |
| --- | --- | --- |
| arena values | the root, a box's payload, strings, closed lists and maps, `base64` lists | final size is known when the slot is made |
| arena top | list, map, entries and rest elements while their container is open | the count isn't known until `]` or `}` |

A list's elements can't be placed in the arena as they arrive, because each element's strings are
allocated between it and the next. So elements are staged and copied once on close, at their
final size, into one allocation.

A `base64` list's string is decoded as it is unescaped, four characters at a time, straight to the
arena's values. A fixed-length list's bytes move to its slot, and the arena is cut back to where
they started. Go still unescapes the whole string there first and decodes it in place, so it needs a
third more room than the bytes until the string ends.

A box allocates its payload cell, zeroed and of the payload's size, in the arena when its value
starts, writes the pointer, and continues with the cell as the slot. Nothing waits for the box to
finish, so a box needs no frame.

An empty string, list, map, entries list or rest field writes `(align, 0)`. The pointer is the
element alignment, 1 for a string, and never 0 (`encoding.md`).

### The arena's top

The arena is double-ended. Values grow up from the bottom to `lo`. Staging is a stack at the top,
pushed and popped at `hi`, which moves down from the end of the buffer. `as_bytes()` is `[..lo]`, so
views, validation and the suite's layouts never see the top. Staging needs no alignment, because the
copy on close writes into an aligned allocation.

```text
0        RESERVED            lo                 hi                  len
| reserved | values ...      | free (stale)      | top: ... staged   |
             grows up →                 ← grows down
```

A top item is addressed by its distance from the end of the buffer, `d = len - start`. Byte `k` of
the item is at `len - d + k`. The buffer is the block that the caller gives. It never grows, so an
allocation or a push that would take `lo` past `hi` fails.

```rust
fn push(&mut self, n: u32, at: u32) -> Result<u32, Error> {
    self.arena.push_top(n).ok_or(Error::new(Code::TooLarge, at)) // lo + n <= hi
}
```

On return the top is as it was on entry. On failure `lo` is too.

Each frame owns the distances `(base, top]`. Its children push past that range and pop before their
parent's next item. For a record holding a list, the top holds, oldest first: the window, the
record's seen bits, its rest entries, the record's spilled frame, then the list's elements. The
stack grows down, so a container's staged items lie last first in memory. A close copies them item
by item from the last, or through the sorted indexes for a map whose keys did not ascend.

| Push | When | Popped |
| --- | --- | --- |
| window | the decode starts | the decode ends |
| text of an object up to its tag, if it doesn't lie whole in the window | a tagged object whose first member isn't the tag opens | the object closes |
| parent frame, 48 bytes, or 36 in Go | a container opens inside another | the container closes, after reloading it |
| seen bitset, `⌈fields/8⌉` bytes, or `⌈(fields+1)/8⌉` for a tagged payload, where bit `fields` is the tag | record or tagged payload opens | record closes |
| rest, map or entries element, then a `u32`, the offset of its value in the text | each member of a map or entries list, and each that matched no name of a record | container closes, after the copy |
| list element | each item | list closes, after the copy |
| `u32` indexes of the entries, to sort | map, entries or rest close, when the keys do not ascend | right after the copy, or for an entries list after the check |

The staged entries of one frame are evenly spaced, by the element's size for a list and 4 bytes more
for the others, whose entries each have an offset after the element. So entry `i` is at distance
`base + (i + 1) * stride`, and an index is all a sort or a copy needs.

The seen set is not a separate `Vec<bool>`. It is on the same stack, so it costs one push and
needs no buffer of its own. Presence is not stored in values. A record drops its seen set on close.

Bytes between `lo` and `hi` after a decode are stale. They are leftover staging, which is
input-derived, and values dropped by `truncate`. Value allocation zeroes what it takes, so values
never see them. Arenas are not shared as raw buffers today, so the codec doesn't zero the free
region. A library that hands out the whole buffer, capacity included, must clear `[lo, len)` first.

These invariants are asserted:

- On each item start, `top == frame.base + staged(frame)`. On close, `top` returns to
  `frame.base`, less the bitset for a record, and for the root to the window.
- Every byte pushed is zero. Absent options and flags are zeros, and padding is never written.
- `lo <= hi <= len <= 2^32 - 1` and `lo + (len - hi) <= 2^32 - 1`.

### The loop

```rust
fn run(&mut self, ty: Ty) -> Result<u32, Error> {
    let n = self.node(ty);
    let off = self.alloc(n.size(), n.align(), 0)?;
    self.begin(ty, Slot::arena(off))?;
    while self.depth > 0 {
        match self.fr.op {
            Op::List => self.list_step()?,
            Op::Tuple => self.tuple_step()?,
            Op::Record | Op::Tagged => self.record_step()?,
            Op::Map | Op::Entries => self.map_step()?,
            Op::Cased => self.cased_step()?,
            Op::Flags => self.flags_step()?,
        }
    }
    if self.peek().is_some() {
        return Err(Error::new(Code::Syntax, self.pos)); // only whitespace may remain
    }
    Ok(off)
}
```

- `begin(ty, slot)` handles one value. At each node of the option, box and untagged chain it checks
  the value's level plus the node's `height` against 64 (`depth_limit`). It follows the chain:
  - A box allocates its cell.
  - An option that meets `null` consumes it and stops, leaving zeros. Otherwise the option writes
    the `some` discriminant and continues into the payload.
  - An untagged variant writes the case that `classes` gives for the next byte and continues into
    its payload.

  More hops than the chain's schema has nodes is `wrong_type`. Then `begin` writes a scalar, or
  reads `[` or `{`, spills the open frame if any, makes the new one `fr` and returns.
- A step reads `,`, `]`, `}` or a key, then calls `begin` for the next item, or closes the frame:
  copy staged bytes, write `(ptr, len)` at the frame's slot, pop the top to the frame's `base`,
  `depth -= 1`, and reload the parent's spilled frame.
- Every step consumes at least one token, so the loop runs at most `input.len()` times.
- Branches stay in `run` and the `*_step` functions, which decide. Loops stay in leaf helpers
  (`unquote`, `decimal`, `find`, the sort) that take plain values or a node, hold no decoder state
  and are each under 70 lines.

### Records

```rust
// on a layout node:
fn field_named(self, next: u32, key: &[u8]) -> Option<u32> {
    let j = self.json()?;
    if next < self.fields() && self.name_in(j, next) == key && j.rest().get() != Some(next) {
        return Some(next);
    }
    self.find_in(j, key) // the hash index, `slots`
}

// in record_step, after the tag check:
let Some(i) = self.node(fr.ty()).field_named(fr.next, key) else {
    return self.rest_member(key, at);
};
let field = self.schemas.field(fr.ty(), i);
let slot = fr.slot().plus(field.offset);
if self.seen(i) {
    if fr.dup == 0 {
        self.fr.dup = at; // reported at close
    }
    let size = self.node(field.ty).size();
    self.mem(slot)[..size as usize].fill(0);
}
self.fr.next = i + 1;
self.begin(field.ty, slot)
```

- Prediction tries the field after the last match. Encoders write declaration order, so a round
  trip hits every member. A miss costs one byte compare before the lookup.
- `null` for a field whose unboxed type is an option is none, through `begin`'s chain walk. Box
  cells are allocated and their pointers written, and the option is left zero.
- A member that repeats a field is decoded again into the field, and the offset of the first such
  member's value is kept in the frame's `dup`. The field's bytes are zeroed first, as `begin`
  expects, so a repeated value decodes as the first did. A flags value, for one, reads the bits
  already set.
- Close first finishes a rest field (below), which reports the first repeated key of a field or
  of the rest. Without a rest field, `dup` is reported. Then it visits each zero bit of the seen
  bitset, word by word.
  - A field whose unboxed type is an option is made none as for `null`. A non-boxed one is already
    zero, asserted.
  - Anything else is `missing_field` at `frame.at`.
- A key that misses `names` and is not the tag goes to `rest`. Without a rest field the key is
  `unknown_key`. The entry is staged with its header. At close, the steps for the rest field are:
  check or sort its entries as a map or entries list (Maps), report the earlier of their first
  repeat and `dup`, copy them in order into one allocation, write the field, pop.

### Lists, tuples, flags

- An unbounded list stages each element. It first checks `(count + 1) * size ≤ 2^28 - 1`, and
  fails `too_large` at that item. It copies once on `]`.
- In a fixed-length list and a tuple, elements are inline at `slot + i * size` or
  `slot + field.offset`, and nothing is staged. Too many items fail at the extra item and too few
  at the `[`, both with `wrong_length`.
- In flags, each element is a string looked up in `names`, and its bit is set in place. A bit
  already set is `duplicate_flag`, a miss is `unknown_case` and a non-string is `wrong_type`, all
  at the element.

### Maps and entries

- A member key becomes the entry's key field. String keys are written to the arena. A char key must
  be one scalar value. Integer keys parse as `-?(0|[1-9][0-9]*)`, not `-0`. Bool keys are `true` or
  `false`. Bad syntax is `bad_key` and an integer out of the kind's range is `out_of_range`, both at
  the member. The value is decoded at the entry's value offset. Key and value offsets are read from
  the entry node per member. That is two view reads, cheaper than any packing. The schemas the key's
  type reached are released before the value is decoded, so nested maps hold only the schemas of the
  path to the value.
- On `}`:
  1. Check that the staged keys are strictly ascending, in one pass of n - 1 compares. Encoders
     write maps in order, so this is the common case and nothing is sorted.
  2. Otherwise push the entries' indexes and sort them by `(key, index)`, keys compared in the order
     `schema.md` gives. The order is total, so every sort gives the same result. Where an entry keeps
     its key is resolved once, before the sort.
  3. A repeat is two adjacent equal keys. The one reported is the entry, in input order, that
     first repeats an earlier key. That entry has the least later index over all adjacent equal
     pairs, found in O(n).
  4. A map copies its entries in sorted order into one allocation. An entries list or entries rest
     copies in input order, as does a map whose keys ascend, so one copy loop serves lists, maps,
     entries lists and rest fields.
- The sort works on a `u32` slice in place, with no allocation, in O(n log n) at worst, such as
  Rust's `sort_unstable_by`.
- A repeat is found after the object closed, when its text is gone. So each staged entry carries the
  offset of its value, 4 bytes that go when the object closes.

One rule holds everywhere. A duplicate is reported when its object closes, after every member and
value of the object decoded, and before a missing field. The reported duplicate is the first member
that repeats an earlier key, in input order, within the object. A streaming decoder with a hash set
notes the first repeat and reports it at close. A sorting one finds the first repeat at close. Both
give the same error.

### Variants

| Mapping | Decode |
| --- | --- |
| default (`{"case": payload}`) | `Cased` frame, below |
| `tag` | `Tagged` frame, below |
| `shorthand` | a string naming a case is that case with an empty payload record: rest fields empty, options none, any other field `missing_field` at the string |
| `fallback` | a tag naming no case selects the fallback case. Its tag field takes the tag text, unescaped straight into the arena. As a shorthand string, the tag field is the string |
| `untagged` | peek the class, take its case from `classes`, then `begin(payload)`. No case for the class is `wrong_type` |
| enum | a string, looked up in `names`. A miss is `unknown_case` at the value |

Cased, member by member:

| Member | Result |
| --- | --- |
| none (`{}`) | `wrong_length` at `{` |
| first | the key is looked up in `names` (`unknown_case` at it). A case without payload takes only `null` (`wrong_type`). Any other case continues with `begin(payload)` |
| a later one, same key | `duplicate_key` at it |
| a later one, other key | `wrong_length` at it |

Tagged:

1. If the first member's key is the tag, its value must be a string (`wrong_type` at it), looked up
   in `names`, else the fallback, else `unknown_case` at it.
2. Otherwise read ahead: scan this object's members, skipping values, until the tag. An object
   without the tag is `missing_field` at `{`. What leaves the window meanwhile is held in the arena,
   from the first member on. If it doesn't fit, the decode fails `too_large` at `{`. Then the
   decoder returns to the first member and reads the held text, and after it the window. An object
   inside the held text whose own tag is late reads the same bytes, so nesting never holds a text
   twice.
3. Push the payload record's bitset with one extra bit. The tag bit is bit `fields`, or for the
   fallback case the tag field's bit. Set it if the tag was consumed in step 1. The fallback case
   opens a plain `Record` frame, because its tag is one of its fields, found through `names`.
4. Decode the members as a record. A member whose key is the tag tests and sets the tag bit. A bit
   already set is noted in `dup`, as for a field. The member's value is skipped, or for the
   fallback decoded as the tag field.
5. A case without a payload has an empty record, with no names and no rest. Any member other than
   the tag is `unknown_key` at it.

Read-ahead runs only on foreign input, since encoders write the tag first. Its cost is bounded:
each tagged object rescans its own members once, so nested tag-last objects cost at most 64 times
the input. Benchmark tag-first against tag-last.

### Skipping

A value is skipped where its class is wrong, in read-ahead, and in a tagged object's repeat check. A
value of the wrong class is skipped before `wrong_type`, so a syntax error inside it wins. Skipping
is a loop with a counter. The counter starts at the level of the value that holds the skipped one,
and the loop fails `depth_limit` at the `[` or `{` that would open level 65. Every byte is validated
as in decoding, strings included. So any value past level 64 fails, skipped or not, and the pointer
rescan never meets more than 64 open containers.

### Strings

One function, the same in every library, reads a string body from the input and appends it unescaped
to the arena's values at `lo`. The codec allocates nothing else while the string is open. This is
the loop for a text that is all in memory. For a source, the loop reads on at the end of the window,
and a character or an escape that the window cuts waits for its rest.

```rust
// Appends the body of the string whose `"` is at `at`; returns the offset after the closing `"`.
fn unquote(text: &[u8], at: u32, dst: &mut impl Sink) -> Result<u32, Error> {
    let (mut i, mut bad) = (at as usize + 1, false);
    loop {
        let run = plain_run(&text[i..]); // bytes not `"`, `\` or < 0x20; SWAR
        let s = &text[i..i + run];
        bad |= !s.is_ascii() && core::str::from_utf8(s).is_err();
        dst.append(s).map_err(|c| Error::new(c, at))?; // too_large past 2^28 - 1
        i += run;
        match text.get(i) {
            Some(b'"') if bad => return Err(Error::new(Code::BadUtf8, at)),
            Some(b'"') => return Ok(i as u32 + 1),
            Some(b'\\') => i = escape(text, i, dst, &mut bad, at)?, // a lone surrogate sets bad
            _ => return Err(Error::new(Code::Syntax, i as u32)), // a raw control, or end of input
        }
    }
}
```

- One pass copies, validates UTF-8 and unescapes. A key whose first `plain_run` ends at `"` is
  its own text. It is compared in place, with no copy.
- `bad_utf8` is held until the closing quote, so a syntax error anywhere in the string wins and
  the code doesn't depend on where scanning starts.
- `plain_run` passes bytes of 0x80 and above too. The bytes that stop a run are all ASCII, so no
  UTF-8 sequence straddles one. A run that is not ASCII, which one word test finds, goes whole to
  the platform's validator (`core::str::from_utf8`, `utf8.Valid`). The validator rejects overlongs,
  surrogates and anything past U+10FFFF, with no per-character branch in the codec.
- Each iteration consumes at least one byte, so the loop is bounded by the input.

### Numbers

- Integers are read by a digit loop over the token with a checked multiply-add, then a range check
  against the kind. The literal `-0` is taken as 0 for every integer kind. `s64` and `u64` also take
  the string form `-?(0|[1-9][0-9]*)`, not `"-0"`. A string that isn't of that form is `wrong_type`.
  A fraction or exponent is `wrong_type`. Too many digits, or a value out of the kind's range, is
  `out_of_range`.
- Floats use the platform's correctly rounded parser, for the kind's width. Parse `f32` directly,
  never through `f64`, which rounds twice. Overflow to ±Inf is `out_of_range`. `"NaN"`, `"Infinity"`
  and `"-Infinity"` are strings, and `"NaN"` writes the canonical quiet NaN.

## Encoder

```rust
pub fn encode<'v, T>(a: &mut Arena<'_>, ty: Type<'_>, v: impl Input<'v, T>, text: &mut dyn Sink) -> Result<(), Error>

struct EncFrame {
    op: EncOp,  // List (and fixed list), Tuple, Record (and tagged), Cased, Map (and entries)
    ty: Ty,     // place and node index; for a tagged variant, its payload record's, or NONE
    off: u32,   // inline part in mem; a list or map's first element
    i: u32,     // items or fields done
    n: u32,     // items or fields in all
    j: u32,     // Record: entries written of rest field `i`
    aux: Ty,    // List, Map: element type; Record: the tagged variant, or NONE
    skip: u32,  // List, Map: element size; Record: the fallback's tag field, or NONE
}
```

A rest field is iterated inside its record's frame (`j`), so frames stay one per open container. The
encoder keeps nothing between calls. Go and TypeScript have the frames on the arena's top, 36 bytes
for each level. Rust has the frames in a fixed array on the native stack, 64 of 40 bytes. It
zeroes only the first 8 of them on each call, because zeroing all took a tenth of the encode of a
small value.

- The encoder fills a piece on the arena's top, and writes it to the sink when it is full. A string
  leaves in as many pieces as it takes. The sink may add values to the arena, so the encoder keeps
  nothing in the free bytes across a write. It uses no intermediate string, no `fmt` and no token
  writer that re-validates.
- A record's leaf fields, primitives and enums, are written in its frame step, one after another,
  as a list's leaves are, through any boxes. Only a field that opens a value, or holds an option or
  an untagged variant, ends the step.
- A comma is written before an item or member unless the last byte of the text is `[` or `{`. A
  finished value never ends in either, so this needs no state, and it stays right when none options
  and empty rest fields write nothing. That byte is always in the piece: Rust writes a full piece
  only once more text follows, and Go keeps the last byte back.
- The value is trusted as valid, because it was decoded or validated, so lengths and maps need no
  checks. A valid value is at most 64 levels deep, and each frame is a level, so encoding needs no
  depth check.
- A key is written as `"`, the escaped key, then `":`, through the same escaper as strings. Field
  keys and case names are short and plain, so the escaper's bulk-copy path makes this a memcpy of
  about 2 ns for 8 bytes. So no port keeps a cache of quoted keys.
- Strings are copied in bulk, one run of plain bytes at a time. A 256-entry table marks the bytes
  that need escaping (`"`, `\`, below 0x20). Arena strings are UTF-8 already, so nothing is
  transcoded.
- An integer is a sign and up to 20 digits, written into a `[u8; 21]` on the stack. `s64` and `u64`
  beyond 2^53 - 1 are quoted.
- Floats test for NaN and ±Inf first, and write them as quoted names. Any other float is its
  shortest round-trip digits rearranged to ES `Number::toString`, built in a small buffer on the
  stack.
- Options, boxes and untagged variants are followed in one loop. A none, or an untagged case without
  a payload, inside a some is `unrepresentable`. Each hop crosses to another cell of `mem`, so the
  hops are at most `mem.len()`, which is asserted.
- Maps walk stored order, which is ascending.
- A list whose element is a leaf, a primitive kind or an enum, is written in one loop, with no
  frame step per element.
- Entries lists, as values or rest fields, are checked for a repeat before any member is written.
  The check is the ascending pass, else the entries' indexes sorted by `(key, index)` in the free
  space of the arena. An arena without the 4 bytes for each entry fails `too_large`. The sort is
  done before the next write, so it never meets what a sink adds. The reported entry is the first to
  repeat an earlier key, as in decoding. Then each entry, in list order, is checked for a name or
  tag collision.
- A tagged variant runs the fallback check, then the shorthand check, both before `{`. A shorthand
  case whose payload would write no member is written as `"name"` and never opens an object, so it
  is within the depth limit wherever a string is. A payload writes no member when every field is a
  none option or an empty rest field, the fallback's tag field aside.

Unrepresentable values (json.md tables) are found before the value's bytes are written:

| Case | Test | Code |
| --- | --- | --- |
| some(x) where x is `null` | x's unboxed type is an option holding none, or an untagged case without payload | `unrepresentable` |
| rest key equal to a name or the tag | `find(key)` is some, or key == tag | `duplicate_key` |
| root member `$type` | depth 1, the root takes one, key == `$type` | `unrepresentable` |
| fallback tag field naming another case | `find(tagText)` is some, tested before `{` | `unrepresentable` |
| untagged 64-bit payload as a string | `classes[string]` is some and not this case | `unrepresentable` |
| untagged float payload NaN or ±Inf | its JSON is a string, which decodes as another case or not at all | `unrepresentable` |
| a value of a trusted type | its kind | `unrepresentable` |
| entries key repeated | the check above | `duplicate_key` |

A member-level error writes the member's key and `:` first, so its offset is where the value starts.
For a repeated entry the key written is the repeating entry's, where the next member would go. A
pointer doesn't depend on a member's position, so nothing before it is needed. TypeScript differs:
it stops before the key and takes the pointer from its frames, so the offset is only how much text
came before the failure.

## Errors

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Error { pub code: Code, pub offset: u64 }   // Code: u8 enum of json.md's codes

// RFC 6901, on demand
pub fn decode_pointer(a: &mut Arena<'_>, text: &mut dyn Source, offset: u64) ->
Result<Ref<Str<'static>>, Error>
pub fn encode_pointer<'v, T>(a: &mut Arena<'_>, ty: Type<'_>, v: impl Input<'v, T>, offset: u64) ->
Result<Ref<Str<'static>>, Error>
```

- A call that succeeds keeps no path, so there is no push or pop per member. The pointer is
  computed only on request, from the text and the offset, with no schema. `Display` prints the code
  and offset.
- Failing writes `{code, offset}` and returns. Frames are abandoned as they are. There is no
  unwinding, no per-branch bookkeeping and no allocation.
- Decode records where the arena's values and top end on entry. It restores the top on return, and
  the values too on failure, so a failed decode leaves the arena as it was.
- An encode that fails leaves the start of the text in its sink, and the caller drops it. A caller
  that must send nothing before the encode succeeds writes to a text in the arena: `alloc_text` in
  Rust, `NewText` in Go and `newText` in TypeScript.
- `decode_pointer` takes the text again, since the decode did not keep it. `encode_pointer` encodes
  the value again up to the offset, which gives the same text. Both feed the text to one scan that
  keeps only the pointer, as the last value of the arena. So neither holds a text, and neither uses
  the heap. A request body that can't be read twice leaves the caller with the offset alone.

The offset is a byte in the text of the value at fault, in the input or in this call's output:

| Code | Offset |
| --- | --- |
| `syntax` | the first bad byte, the start of a bad literal, or the end of the text |
| `bad_utf8`, `bad_base64`, `wrong_type`, `out_of_range`, `wrong_length` (char), `too_large` (string) | the value |
| `too_large` (staged item or member) | the item or member whose staging exceeds the limit |
| `too_large` (arena on close) | the `{` or `[` |
| `too_large` (number) | the number |
| `too_large` (text over 2^32 - 1 bytes) | 2^32 - 1 |
| `depth_limit` | the region root past the limit (`layout.md` Validation), or a skipped `[` or `{` that would open level 65 |
| `unknown_key`, `duplicate_key`, `bad_key`, `out_of_range` (key), `unknown_case` (cased, tag), `wrong_length` (cased) | the member's value |
| `unknown_case` (enum, flag, shorthand), `duplicate_flag` | the string |
| `missing_field`, missing tag, too few items, `wrong_length` (`{}` as cased) | the `{` or `[` |
| `wrong_length` (too many items) | the extra item |
| `unrepresentable` | the value, or the member's value |

The scan follows the structural tokens of the text up to the offset with a stack of 64 entries, one
per open container, each holding the length of its pointer and an array's next index. One pending
segment names the value about to be read:

| Token | Effect |
| --- | --- |
| `[` | push (pending, index 0), then pending = `/0` |
| `{` | push (pending), then pending = none |
| key string | add it to the arena after the pointer, unescaped and then escaped for the pointer |
| `:` | pending = that key |
| `,` in an array | index += 1, then pending = `/index` |
| `,` in an object | pending = none |
| a scalar ends | pending = none. At the end of the prefix, only if the scalar is complete, which a number ending `-`, `+`, `.`, `e` or `E` is not |
| `]` or `}` | pop, then pending = none |

So `[,"a"]` is `/0`, `["a",]` is `/1`, and `["a" "b"]` and `{"a" 1}` are `""`.
`[1.` and `[1` (end of input) are `/0` and `""`. A bad escape inside a key points at its object, and
one inside a value at its member. The text up to an error is valid JSON so far and at most 64 deep.
So the scan fails only if the arena has no room for the pointer or the source refuses a read.

## Reuse and zero allocation

| Buffer | Where | Size |
| --- | --- | --- |
| window of a decode | the arena's top | at most 2^14 + 1 bytes |
| piece of an encode | the arena's top | at most 4 KiB |
| indexes for the entries sort | the arena's top | 4 bytes per entry |
| decoder frames | the open one local, its parents on the arena's top | 48 bytes per level, or 36 in Go |
| encoder frames | the arena's top, or the native stack in Rust | 36 bytes per level, or 2.5 KiB in Rust |

The arena is one block that the caller makes, and resets between requests. Rust allocates nothing
outside it, on success and on every error, pointers included. Go allocates only the `*Error` of a
call that fails. Per-language notes has what TypeScript does.

The arena's peak for a decode is its values plus the top's peak. The top holds the window, the
staged bytes of the open containers, 4 bytes per staged entry and per permutation entry, one bitset
per open record, a frame per level, and the text before a late tag. The staged bytes of a list are
the bytes that its elements get on close, so for a moment the arena has them twice. The peak of an
encode is a piece, the frames, and the indexes of an entries list whose keys do not ascend. Neither
grows with the text.

This is the least arena for three bodies, in bytes. A record has an id, two strings and a list of
three short strings. The value to encode is in another arena. The bodies of the ports differ by a
few bytes:

| Body | Text | Value | Decode, Rust and Go | Encode, Rust / Go / TypeScript |
| --- | --- | --- | --- | --- |
| 1,000 records | 89,671 | 91,968 | 136,384 | 28 / 268 / 179 |
| 100,000 records | 9,566,671 | 9,595,968 | 12.4 million | 28 / 268 / 179 |
| one string | 4,194,308 | 4,194,320 | 4.21 million | 28 / 268 / 104 |

## Assertions

| Where | Assert |
| --- | --- |
| `conformance/names` | `hash(key, seed)` is the suite's, and each node's `json` is the one the suite gives |
| `begin` | slot + size ≤ space length |
| each item | `top == base + staged`, and `depth == frames in use` |
| close | top back at `base`, staged bytes == count × stride, and a parent spilled below unless root |
| record close | an unseen non-boxed option field is still zero |
| `run` end | `depth == 0`, only the window on the top, and the root written |
| decode result (tests) | the arena value validates: the codec's output is valid (`encoding.md`) |
| encoder end | `depth == 0`, and output ends on the root's last byte |

Pair them. The names suite checks what the compiler derives. In tests, the validator checks what the
decoder writes, and the decoder reads back what the encoder writes.

## Cost sketch

These are costs per value on a 3.5 GHz core with warm caches, for an 8-byte key and a short scalar,
about 20 bytes of JSON:

| Work | Decode | Encode |
| --- | --- | --- |
| tokenise about 20 B (byte loop / SWAR) | 10 to 15 ns / 4 to 6 ns | - |
| key: prediction hit / miss | 2 ns / one hash, one slot and one compare, about 11 ns | memcpy, about 2 ns |
| seen bit | 1 ns | - |
| integer / float | 3 ns / 20 to 40 ns | 5 ns / 30 to 60 ns |
| store / load inline bytes | 1 ns | 1 ns |
| list close, per element | memcpy at about 20 GB/s, under 1 ns | - |
| map close, ascending / shuffled | about 5 ns / about 5 ns × log₂ n per entry | - |
| total, record member, ordered | about 20 to 25 ns, or 0.8 to 1 GB/s | about 10 ns, or about 2 GB/s |

- The tokenizer is the cost. Lookups are cheap once prediction hits, so the next win after
  prediction is a faster string scan, not a faster lookup.
- A shuffled map of 1k entries sorts at about 50 ns per entry against about 25 ns to decode it,
  which is about 3× the ascending time. Laze encoders never produce one. The benchmark settles the
  figure.
- Go's own tokenizer decodes `smalls.json` about 29% faster than through `jsontext`, whose token
  reads alone ran at about 360 MB/s on an Apple M2. Every workload is as fast as `encoding/json/v2`
  with structs, or faster (`benchmarks.md`).
- In memory, a frame on the arena's top costs a call only the levels that it reaches. There is no
  per-member state.
- The window costs a decode little. Against the decoders of bytes in place that it replaced, a
  decode takes 2 to 4% longer in Go on bodies of 800 bytes and more, and between 8% less and 4% more
  in Rust. Each call also has a fixed cost, 18 ns in Rust and 38 ns in Go, which shows only on tiny
  texts.

The benchmarks hold the libraries to these targets: decode of at least 400 MB/s in Rust and
200 MB/s in Go, encode of at least 1 GB/s in Rust and 700 MB/s in Go, and 0 allocs/op.

## Testing

**Conformance.** `conformance/json` gives the format (`{type, input | inputHex, output | error}`,
`encodeAs` for values no input decodes to, `arena` and `root` for a value as bytes) and the runner
rules. A library passes on the suite alone. No codec behaviour is tested only in one language.
The suite must cover:

- every kind and `$json` option
- every error code at every position the Errors table lists
- syntax errors at each pointer rule (`[,"a"]`, `["a",]`, `["a" "b"]`, `{"a" 1}`)
- members in declaration order, reversed and shuffled
- keys with escapes that equal a name (`"\u0061"` for `a`), and the empty key
- records of 63, 64, 65 and 130 fields (bitset widths)
- depth 63, 64, 65, for decoded and skipped values (a wrong-type value nested 70 deep, a tag-last
  object whose skipped member nests 70 deep), and a shorthand string at depth 64
- tag first, last, missing, repeated, repeated in the fallback
- shorthand and fallback with rest fields
- untagged per class, a string as the 64-bit case, NaN and ±Inf payloads
- option and box chains, `box<option<T>>` absent and `null`, `cyc`
- maps ascending, descending, shuffled, duplicated after unescaping, with several repeated keys (the
  first repeat in input order is reported)
- integer keys bad and out of range
- integers at each kind's edges, the literal `-0` for every kind, `"-0"`, 2^53 ± 1 in both forms
- floats at f32 rounding edges
- bad UTF-8 and surrogates in keys and values, and a syntax error after them in the same string
- the decoded arena per kind, and the root aligned after existing bytes
- an option chain 4000 deep, as bytes

**Zero allocation.** In Rust, a test binary with a counting `#[global_allocator]` decodes and
encodes every suite case in one arena, which must allocate nothing, error cases, pointers and `big`
included. In Go, `testing.AllocsPerRun` is 0 over the cases that succeed.

**Bounds.** A library runs every case with reads of one byte and with whole reads, in a large arena
and in small ones, and compares the results. It also finds the least arena for bodies like those of
Reuse and zero allocation. That catches a text that is held after all.

**Round trip.** Decode, encode, then decode is the identity over the values corpus
(`conformance/bench/json/values.json`). Encode output is byte-identical across libraries.

**Benchmarks.** Each library runs the shared inputs in `conformance/bench/json/` and reports ns/op,
MB/s and allocs/op. Its README gives the format and the measurement, and `workloads.json` lists the
inputs checked in:

| Workload | Measures |
| --- | --- |
| small record, 4 fields | per-call overhead |
| 40 fields, in order / shuffled (decode only) | prediction hit against index lookup |
| 10k small records | staging and close copy |
| 10k strings: ASCII, non-ASCII, escapes | string scan and UTF-8 |
| 10k `f64`, 10k `s64` | float and integer paths, 64-bit strings |
| `schema.json#schema` | a real document |
| values corpus | every kind |

These are not yet checked in: a `map<string, u32>` of 1k entries ascending and shuffled (ascending
check against sort), tagged variants with the tag first and last (read-ahead), and nesting to depth
64 (frame spill).

The baselines are for context only, and are dev-dependencies: Rust `serde_json` into derived
structs, Go `encoding/json/v2` into structs, and TypeScript `JSON.parse`.

## Per-language notes

### Rust

```rust
pub fn decode(a: &mut Arena<'_>, ty: Type<'_>, text: &mut dyn Source) -> Result<u32, Error>;
pub fn encode<'v, T>(a: &mut Arena<'_>, ty: Type<'_>, v: impl Input<'v, T>, text: &mut dyn Sink) -> Result<(), Error>;
```

`&mut &text[..]` is a source of text in memory. It costs about what a decoder of bytes in place did
(Cost sketch), so there is no second function for it. The source is a `dyn`, since a decode calls it
once per window.

```rust
let off = json::decode(&mut a, library::TYPE_SHELF, &mut &input[..])?;
let shelf: library::ShelfRef = a.ref_at(off);
let text = a.alloc_text(|a, text| json::encode(a, library::TYPE_SHELF, shelf, text))?;
```

- The codec is `no_std` with `alloc`. `Error`, `Code` and the two funcs for a pointer are public
  too. No other state outlives a call.
- A decode needs 128 free bytes, for a window of 32. That holds any escape, and any number that the
  encoder writes. An encode needs 4, and then writes a byte at a time.
- `Type<'a>` is `laze::Type`, a `Copy` value of a list of schemas, the place of one in it, and a
  node index. Generated code has one per declaration, such as `library::TYPE_SHELF`. `laze` has no
  `unsafe`.
- A schema's node array is a `&[[u8; 80]]` in its entry of the list, `Linked::nodes`.
  `Linked::embed` takes it with `as_chunks` at compile time, and a build when it makes the entry.
- `Arena` is one `&mut [u8]` that the caller gives, with `lo` and `hi` as `u32` at its end. It needs
  no `unsafe`, because `split_at_mut` gives the free bytes and the top as two slices. So a string
  goes from the window to the values, and a sort reads entries while it swaps words.
- A frame spills as a `[u8; 48]`, twelve little-endian `u32`s, written and read through
  `as_chunks::<4>`. `Run::node` is `#[inline(always)]`, because the compiler put it out of line
  once `Run` held the open frame, which cost about 8% on 10k small records.
- The tokenizer is the library's own, over `&[u8]` with a `u32` position. A number token is
  ASCII, so `core::str::from_utf8` on it is cheap and safe, then `parse::<f64>()` or
  `parse::<f32>()`.
- `parse` takes up to 12 µs for a number of over 19 digits near halfway between two floats, so
  1 MiB of them took almost half a second. `json/float.rs` gives it only the first 18 digits, and
  those plus one. If the two floats differ, the other digits decide which is nearer, in two integers
  of 4096 bits on the stack.
- The shortest digits of a float are the library's own (`json/float.rs`), a port of the method of
  Go's `internal/strconv`, which <https://research.swtch.com/fp> explains. The numbers that read back
  as the float are an interval, scaled by a power of ten to a width of 1 to 10. Its number that ends
  in 0 is the shortest. Without one, the number nearest to the float is, and the even one on a tie.
  This takes two or three multiplications by a power of ten, for `f32` as for `f64`.
- The powers are a table of 617 entries, 9,872 bytes, which the compiler computes from their
  definition. The 17 digits are split eight at a time with 64-bit arithmetic. The ES rearrangement is
  built in a `[u8; 40]` and put at once.
- `core::fmt` does not write floats here. A list of floats took five times as many instructions to
  encode with its `{:e}`, which also rounds a tie up where ECMAScript takes the even digit. Its code
  and tables in `liblaze.wasm` were larger than these.
- `Keys::sort` sorts the permutation item, a `&mut [[u8; 4]]` of entry indexes, with
  `sort_unstable_by` by key and then index. The entries it compares lie past it in the top, split
  off with `split_at_mut`.

### Go (1.27+)

```go
func Decode(a *laze.Arena, t laze.Type, r io.Reader) (laze.Value, error)
func Unmarshal[T laze.Generated[T]](a *laze.Arena, r io.Reader) (T, error)
func Marshal[T laze.Typed[T]](w io.Writer, a *laze.Arena, v T) error
func MarshalHTML[T laze.Typed[T]](w io.Writer, a *laze.Arena, v T) error

type Error struct {
	Code   string
	Offset int64
}

func Pointer(text []byte, off int) string
```

```go
shelf, err := lazejson.Unmarshal[library.Shelf](a, r)
err = lazejson.Marshal(w, a, shelf)
text, err := a.NewText(func(w io.Writer) error { return lazejson.Marshal(w, a, shelf) })
```

`Decode` takes any type and returns a `laze.Value`. `Unmarshal` is `Decode` for a generated struct,
option or fixed list, which it returns.

There is no codec object, since the arena has all that a call works with. A type reached through
links has its target's JSON mapping, so `library.TypeBook`, declared as `"api.book"`, is written as
`api.TypeBook` is. `MarshalHTML` writes strings through the script escapes, for a page.

A failure of the JSON is an `*Error`, `wrong_type at byte 12`. `Pointer` gives its RFC 6901 pointer
to a caller that has the text. An error from the reader or writer is returned as it is, and a short
write with no error is `io.ErrShortWrite`. `errors.AsType[*Error]` tells the two apart. A reader
that gives no bytes and no error 100 times in a row fails with `io.ErrNoProgress`.

The codec takes the bytes of a schema's layout nodes once per call and reads each node in place, as
a `*[80]byte`, and its `json` as a `*[68]byte`. So there is no hidden cache and nothing built at
init.

- The window has no least size, so a tiny arena decodes what it has room for. A look ahead that goes
  past the window doubles its room on the arena's top, and leaves half of what is free for the
  strings that it reads.
- A reader may add values to the arena during a read. A string that is being read then moves past
  them.
- A piece keeps 64 bytes of room for what is written between two checks, which is a number and its
  punctuation. So an encode needs 260 free bytes. Strings are cut to what the piece has room for.

The tokenizer is the library's own, as in Rust, over `in []byte` with a `uint32` position, and
gives Rust's codes and offsets byte for byte. `peek` skips whitespace and returns the next byte,
or 0 at the end. No value or separator starts with NUL, so both fail as `syntax` at the position.

| Do | Don't |
| --- | --- |
| `number` checks the grammar, and an integer literal's digits fold into a `uint64`, unchecked up to 19 | `strconv.ParseInt` (allocates on error) |
| `jsonnum.ParseFloat`, `math.IsInf` for overflow | inspect `*strconv.NumError` |
| a string whole in the window, without escapes: `plainRun` to its `"`, `utf8.Valid`, then used in place or copied once | `bytes.IndexByte` + `utf8.Valid` + unescape (three passes) |
| any other string: `unquote` straight to the arena's values, a run at a time | `jsontext` (its errors allocate, and its offsets need moving to match Errors) |
| skip with `skip`'s loop: a depth counter from the frame's level and a 64-bit object mask | recursion |

- `ParseFloat` rounds to `f32` directly at `bits` 32. Parsing as `f64` and converting rounds
  twice.
- For a tagged variant, `findTag` reads ahead from the `{` with the counting skip, returns the tag's
  value offset and puts the position back. If the tag was first, the payload record opens after it.
  Otherwise the record opens from the `{` and skips the tag member when it meets it. So the text
  that is held goes up to the end of the tag's value.
- The arena is the `[]byte` that the caller gives, with `lo` and `hi` as `uint32`. A frame and a
  staged item are at offsets of that block. One slice serves values and top, so no split is needed.
- Encoding appends to the piece, a `[]byte` of fixed capacity: strings as Rust writes them,
  `strconv.AppendFloat`, and `strconv.AppendInt` and `AppendUint`. For strings, `plainRun` copies
  and the rest is escaped, with lowercase `\u00xx`. That is about 11% faster on `strs.json` than
  `jsontext.AppendQuote`, which checks UTF-8 the caller already guarantees and rewrites invalid
  bytes as U+FFFD. Floats are `jsontext.AppendFloat`'s ES formatting inlined: 'e' below 1e-6 and at
  or above 1e21, else 'f', shortest digits, `e-0X` trimmed to `e-X`. The inlined code writes the
  even digit string on a tie as V8 and Rust do, matches Rust on every `f64s.json` value, and saves
  two calls per float. It runs after the NaN and Inf branch. The encoder has about 2.5× the
  throughput of `jsontext.Encoder`, which re-scans every value and adds a newline.
- Allocation is all on error paths. `jsonnum.ParseFloat` gives `strconv` at most 19 digits, so a
  long float doesn't allocate either.
- The entries sort works on the permutation item's bytes, 4 per index, because Go can't view
  `[]byte` as `[]uint32` without `unsafe`.

### TypeScript

```ts
class Decoder {
  static load(module?: WebAssembly.Module): Promise<Decoder>;
  decode<T>(arena: Arena, type: DeclaredType<T>, text: string | Uint8Array | Source): Read<T>;
}
function encode(arena: Arena, value: Value, sink: Sink): void;
```

The encoder is native. `Decoder.decode` runs in `liblaze.wasm`, which is Rust's decoder, and copies
the value into the caller's arena. It reads a string and bytes in pieces, as it reads a `Source`.

- The arena bounds the value, but the value is also in the module's memory while it is copied, and
  the module keeps that memory for the next call. The released module also doubles its window to
  hold a long string or number, so a string of 4 MiB takes 13 MiB of module memory. A module built
  from this Rust decoder would hold only the value.
- A `Source` is a function that returns bytes, so it can't wait for them. The body of a request on
  Node's main thread or on Workers is read first, up to a limit, and then decoded.
- The error of a decode has a pointer if the text was a string or bytes, and an empty one for a
  `Source`.

The encoder:

- It reads the value and each bundle through a `DataView`. The piece, the frames and the indexes of
  the entries sort are on the arena's top. A piece has at least 24 bytes, the longest number.
- It makes an encoder object and a view of each piece, which are on the JavaScript heap.
- 64-bit integers are two u32 halves, not a `BigInt`, divided into decimal digits in place.
- `String(x)` writes an `f64`, as it is `Number::toString` exactly. JavaScript has no shortest digits
  for an `f32`, so the encoder tries `toPrecision` from 1 digit to 9 until `Math.fround` reads the
  value back, and settles a tie to the even digit.

A native decoder would:

- Take a `Uint8Array`, and never use `JSON.parse` or `TextDecoder`. Keys compare as bytes against the
  layout's names.
- Accumulate 64-bit integers into two u32 halves with a checked multiply-add by 10, and write them
  with two `setUint32`.
- Parse floats with `Number()` on the token's text. `Math.fround` of a double rounds an `f32` twice,
  and the suite's f32 edge cases decide whether that needs its own parser.

### Zig

Zig follows Rust. The arena is a `[]u8` that the caller gives, with `lo` and `hi`, so no call needs
an allocator.
