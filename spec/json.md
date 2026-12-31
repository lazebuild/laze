# JSON encoding

How a value of a data type is written as JSON (RFC 8259). A codec is given a type of a compiled
schema (`schema.md` Building), and decodes or encodes one value of the type. It reads kinds and
layout from the layouts (`layout.md`). It reads names and the JSON mapping from each node's `json`
(`layout.md` JSON), which a compiler derives from the type expressions that the nodes point at. It
follows reference nodes, into imports too, because a reference has the JSON mapping of its target. A
schema document is decoded this way, as a value of `schema.json#schema`.

## Kinds

| Kind | Encoding | Decoding also takes |
| --- | --- | --- |
| `bool` | `true` or `false` | |
| `s8` `u8` `s16` `u16` `s32` `u32` | an integer literal: no fraction or exponent | `-0`, as 0 |
| `s64` `u64` | an integer literal when the magnitude is at most 2^53 - 1. Otherwise a string of the decimal integer: `-?(0\|[1-9][0-9]*)`, not `-0`. | either form, at any magnitude in range, and the literal `-0`, as 0 |
| `f32` `f64` | a number (see Floats), or `"NaN"`, `"Infinity"` or `"-Infinity"` | any number, rounded to nearest |
| `char` | a string of one scalar value | |
| `string` | a string | |
| `list` | an array. With `len`, an array of exactly `len` items. | |
| `record` | an object, JSON name to field value (see Records) | |
| `tuple` | an array of exactly its items, in order | |
| `variant` | an object with one member, case JSON name to payload, or to `null` for a case without one | |
| `enum` | the case name as a string | |
| `option` | see Options | |
| `result` | as a `variant` with cases `ok` and `error`: `{"ok": 1}`, `{"error": null}` | |
| `map` | an object (see Maps) | |
| `flags` | an array of the names of the set flags, in declaration order | the names in any order |
| `box` | the payload | |

An integer outside its kind's range, and a float that overflows its kind, fail with `out_of_range`.

A trusted type (`schema.md` Trusted types) has no JSON encoding. Decoding one fails with
`wrong_type`, and encoding one with `unrepresentable`.

### Floats

A finite float is written with the shortest digits that read back as the same value of its kind, in
the format of ECMAScript's `Number::toString`. Negative zero is written as `-0`. If several digit
strings are the shortest, the one nearest the value is written, and of two equally near, the even
one. The choice is the same for `f32` as for `f64`. `"NaN"` decodes as the quiet NaN
`0x7ff8000000000000`, or `0x7fc00000` for an `f32`.

| Value | JSON |
| --- | --- |
| `1.0` | `1` |
| `1.5e-7` | `1.5e-7` |
| `1e21` | `1e+21` |
| `1e20` | `100000000000000000000` |
| `0.1` as `f32` | `0.1` |
| `894558287779710.25` | `894558287779710.2` |
| `32558.3125` as `f32` | `32558.312` |
| NaN, any payload | `"NaN"` |

### Strings

Decoding replaces each RFC 8259 escape with its character, and a `\u` surrogate pair with one
character. A lone surrogate escape and bytes that are not UTF-8 fail with `bad_utf8`. A raw control
character or a bad escape fails with `syntax`. A string that has faults of both codes fails with
`syntax`.

Encoding escapes `"` and `\`, writes `\b` `\f` `\n` `\r` `\t` for those characters and `\u00xx` in
lowercase hex for the other controls below U+0020, and writes every other character as UTF-8.

## Options

| Position | none | some(x) |
| --- | --- | --- |
| record field with a JSON name | member omitted. Decoding also takes `null`. | member, x's JSON |
| elsewhere: list item, tuple item, payload, map value, entries value | `null` | x's JSON |

`null` always decodes as none, so a some(x) whose JSON is `null` cannot be written, and encoding it
fails with `unrepresentable`. Such an x is the inner none of an `option<option<T>>`, with references
and boxes followed, or an untagged variant's case without a payload.

Options, boxes and untagged variants read no token of their own. If a chain of them returns to a
node that it has passed, decoding would never read a token, so it fails with `wrong_type`. A decoder
detects such a chain only by its length: a chain longer than its schema's node count fails. So a
chain through every node of its schema decodes.

## Maps

| Key kind | Member key |
| --- | --- |
| `string` | the key |
| `char` | the key, one scalar value |
| `bool` | `true` or `false` |
| integer kinds | decimal text: no `+`, no leading zero, no `-0` |

Decoding accepts members in any order and sorts the entries by key (`schema.md` Data kinds).
Encoding writes the entries in stored order, which is ascending.

## Documents

| Rule | |
| --- | --- |
| Value | One JSON value, with whitespace around it and nothing else. |
| Duplicate keys | An error in every object, keys compared after unescaping. Map, `...` and `entries` members included. It is reported when the object closes, so an error at any of its members or in any of its values comes first, and it comes before a missing field. The member reported is the first, in input order, whose key repeats an earlier one in the object. A variant's one-member object fails at its second member, with `duplicate_key` if that repeats the case's key. |
| Depth | A value is at most 64 levels deep (`layout.md` Validation). Decoding a deeper one fails `depth_limit` at the region root where validation would fail, and a valid value always encodes. JSON that decoding reads past, such as an unknown member or a value of the wrong type, counts each array and object as one level more than the value it is in, and fails `depth_limit` at one past level 64. A tagged variant's members, its tag included, are in its payload. |
| Order | Record members and map entries decode in any order. Only the tag of a tagged variant has a place: first (Tag). Encoding writes a tag, and then record fields in declaration order. |
| Tag | The first member of a tagged variant's object is its tag, as encoding writes it. So a decoder knows the case before it reads a member of the payload, and never reads a member twice. An object that starts with another member, or has none, fails with `missing_field`. It is read to its end first, as JSON only, as skipped JSON is, so a `syntax`, `bad_utf8` or `depth_limit` error in it comes before that. A later member with the tag's key repeats a key. |

## Decoding and encoding

Decoding and encoding work in one arena, and call no code (`interface.md` Arenas). The caller has
the text, and gives or takes it a piece at a time (Steps). Neither holds the text in the arena, so
the arena does not bound its length. A text that is read has at most 2^32 - 1 bytes, and one that is
written has no limit. For a lower bound, the caller counts the bytes of the pieces, and stops.

Decoding adds the value to the arena. Until it ends, the arena also holds:

- at most a fixed number of bytes of the text
- the items of each open list and map
- a state for each of those items and for each open array and object, whose size depends only on the
  type
- each key, and each string that is not a `string` of the value, such as the name of a case, until
  it is matched

A `string` goes into the value as it is read, so it needs no room but its own length. A number of up
to 2^14 bytes is held whole, and a longer one fails with `too_large` in any arena.

Decoding validates as it writes, so the value that it returns is valid (`layout.md` Validation),
with every map sorted. Decoding does not check `$rules`. It allocates each string, list, map and box
once, at its final size.

Encoding adds nothing to the arena. Until it ends, the arena holds:

- at most a fixed number of bytes of the text, so a long string leaves in pieces
- a state of a fixed size for each open array and object
- 4 bytes for each entry of an `entries` list whose keys do not ascend, while encoding looks for a
  repeated key

If encoding fails, the caller has the start of the text, and discards it. To send nothing before the
encode succeeds, the caller has the arena hold the text first (`interface.md` Texts).

Encoding takes a valid value and does not validate it. A string that is not UTF-8 is the caller's
error, and is written as it is.

### Steps

A decode is a start, a step for each piece of the text, and an end:

- The start takes the arena and the type.
- A step takes the next piece, of any length, and reads all of it. It returns nothing, or the error
  that the decode fails with. It never waits for more of the text. A caller whose text comes later,
  as from a read that it awaits, gives each piece when it has it.
- The end says that the text has no more bytes. It returns the value, or the error.

A piece may end anywhere: in a number, a literal, a string, an escape or a character. What a piece
ends in is read on from there in the next step, not again from its start. So the work of a decode is
linear in the length of the text, however it is cut, also into single bytes. Only the sort of a map
whose members do not ascend takes more, O(n log n) for its n entries (Maps).

The value, and the code and offset of an error, do not depend on how the text is cut. Neither does
what an arena has room for. So a key or a name needs its room in the arena also where one piece has
all of it.

An encode is a start, which takes the arena and the value, and steps. Each step returns the next
piece of the text, of 1 byte or more and at most a fixed number, or the end of the text, or the
error that the encode fails with. A piece is good until the next step. The pieces before an error
are the start of the text, and the offset of the error is their length.

A decode or an encode that failed is over, and every later step returns the same error. So does the
end of a decode. Once a decode fails, the arena's values are as they were at its start, without what
the caller added between its pieces. A decode that ended takes no more text, and a step after its
end is a programmer error. To give a decode up, the caller ends it. An encode that is given up keeps
its state in the arena until the arena is reset.

A decode and an encode take steps from the arena for the text and the value together
(`interface.md` Steps). So the decode of a text that an encode wrote takes what the encode did. In
an arena with too few, either fails with `cost_limit`, which has no offset and no pointer. An encode
pays for a piece before it gives it.

A library may have a loop that gives a decode what a source reads, or that writes each piece of an
encode to a sink. The loop is a caller, and no part of the decode or the encode.

## JSON mapping

`$json` (`schema.md` JSON mapping) changes the shapes above:

| Option | Encoding |
| --- | --- |
| `name` | the field's member key, or the case's name in place of its case name. For `...`, a map with `string` keys or an `entries` list, whose members are written among the record's. |
| `tag`, `shorthand`, `fallback` | an object whose first member has the key `tag` and the case's JSON name, and then the payload record's members. A string when that member is the only one. |
| `untagged` | the payload alone, or `null` |
| `entries` | an object, one member per element, in list order |
| `base64` | a string, the bytes in base64 (`schema.md` Base64) |

Encoding fails where decoding the result would give another value:

| Value | Code |
| --- | --- |
| a `...` member whose key is a JSON name of the record, or the variant's `tag` | `duplicate_key` |
| a `fallback` case whose tag field holds another case's JSON name | `unrepresentable` |
| an untagged `s64` or `u64` payload written as a string, where the variant has a case of class string | `unrepresentable` |
| an untagged `f32` or `f64` payload that is NaN or infinite | `unrepresentable` |
| an `entries` list, as a value or a `...` field, with a repeated key: the first entry repeating an earlier one | `duplicate_key` |

## Errors

An error is a code and the RFC 6901 pointer of the JSON value at fault. The root is `""`. A member's
pointer ends in its key, JSON-unescaped and then RFC 6901-escaped: key `a/b~c` is `/a~1b~0c`. Where
a member is at fault (`unknown_key`, `duplicate_key`, `bad_key`, a variant's case), the pointer is
the member's. Where an object or array is at fault (`missing_field`, a missing tag, too few items),
the pointer is that of the object or array. An encoding error has the pointer of the value being
written.

Decoding does not hold the text that the pointer comes from. So its error has the byte offset in the
text where the value at fault starts, for `syntax` where the text stops being JSON, and for a text
that is too long where its limit is, 2^32 - 1. The text up to the offset gives the pointer, and a
library finds it for a caller that still has the text or can read it again.

| Code | Decoding | Encoding |
| --- | --- | --- |
| `syntax` | not RFC 8259 JSON, or text after the value | |
| `bad_utf8` | a string that is not UTF-8, or a lone surrogate escape | |
| `too_large` | a text over 2^32 - 1 bytes, a string or list over 2^28 - 1 bytes, or a number over 2^14 bytes. An arena without room (Decoding and encoding), where the offset depends on the implementation. | an arena without room, where the pointer depends on the implementation |
| `depth_limit` | a value more than 64 levels deep (Documents) | |
| `wrong_type` | a JSON value of the wrong class for the kind, or one with no untagged case of its class | |
| `wrong_length` | a tuple, fixed-length list or variant object with the wrong item count, a `char` that is not one scalar, or a fixed-length `base64` list of another length | |
| `out_of_range` | an integer or float outside its kind | |
| `duplicate_key` | a repeated object key | see JSON mapping |
| `duplicate_flag` | a repeated flag name | |
| `unknown_key` | a member that no field takes, in a record without a `...` field | |
| `unknown_case` | a variant, enum or tag case, or a flag, not of the type | |
| `missing_field` | a field that is not an `option` and has no member, or a tagged variant's object whose first member is not its tag | |
| `bad_key` | a map key that is not its key kind's text. An integer key out of range is `out_of_range`. | |
| `bad_base64` | a `base64` list's string that encoding would not write | |
| `unrepresentable` | | a value with no JSON encoding (see Kinds, Options, JSON mapping) |
