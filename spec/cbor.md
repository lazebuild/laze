# CBOR encoding

How a value of a data type is written as CBOR (RFC 8949). CBOR is a binary format. Lengths come
before contents, a string is its bytes, and a number has no digits to parse. So a decoder copies
where a text decoder scans. A message is well-formed CBOR without tags, so other CBOR libraries can
read it. Some of them take only text keys, and can't read a `map` with integer or bool keys.

A codec is given a type, as a JSON codec is (`json.md`), and reads the same layout, JSON names and
`$json` options. An *item* is a CBOR data item. Its *head* is its first byte and the 0 to 8 bytes of
the number that follows.

## Forms

A value is written in one of two forms. An encoder writes the map form, unless its caller chooses the array
form.

| Form | A record is | Choose it when |
| --- | --- | --- |
| map | a map from field name to value | the reader may not have the schema |
| array | an array of its field values, in order | both sides have the schema. It is smaller, and faster to write and to read. |

A decoder takes both and needs no option, because the head of each item tells its form. One message
may mix them.

This is `{"id": 7, "name": "pen", "active": true}` as a record of three fields:

| Form | Bytes | Encoding |
| --- | --- | --- |
| map | 22 | `A3 62 6964 07 64 6E616D65 63 70656E 66 616374697665 F5` |
| array | 7 | `83 07 63 70656E F5` |

The array form has no names in it. A reader must have the writer's fields, cases and flags in the
writer's order. It may have more after them, where each field is an `option`. The bytes don't show a
different order, so sides that may differ compare layout hashes (`layout.md` Layout hash).

## Kinds

A `$json` option changes the map form of some kinds (JSON mapping).

| Kind | Map form | Array form | Decoding also takes |
| --- | --- | --- | --- |
| `bool` | `false` or `true` | the same | |
| integer kinds | an integer | the same | a float whose value is an integer |
| `f32`, `f64` | a float of 32 or 64 bits | the same | a float of another width, or an integer (Floats) |
| `char` | a text string of one scalar value | the same | |
| `string` | a text string | the same | |
| `list` of `u8` | a byte string | the same | an array of integers |
| any other `list` | an array | an array | |
| `record` | a map (Records) | an array (Records) | |
| `tuple` | an array of exactly its items, in order | the same | |
| `variant`, `result` | a map with one member, case name to payload, or to `null` for a case without one | the case's index if it has no payload, else an array of the index and the payload | |
| `enum` | the case's name, a text string | the case's index | |
| `flags` | an array of the names of the set flags, in declaration order | an unsigned integer whose bit i is flag i | the names in any order |
| `map` | a map (Maps) | the same | |
| `option` | see Options | see Options | |
| `box` | the payload | the payload | |

The `ok` of a `result` is case 0, and its `error` is case 1. An index is an unsigned integer. A
`list` with `len` has exactly `len` items, or bytes.

An integer outside its kind's range fails with `out_of_range`, and a float with a fraction, a NaN or
an infinity is not an integer. Decoding reads `undefined` as `null`.

A trusted type (`schema.md` Trusted types) has no CBOR encoding. Decoding one fails with
`wrong_type`, and encoding one with `unrepresentable`.

### Floats

Encoding writes a float at the width of its kind, with its bits as they are. Decoding takes:

| Item | Value |
| --- | --- |
| a float of the kind's width | its bits as they are |
| a float of another width | the nearest float of the kind, with the same sign. A NaN is the quiet NaN `0x7ff8000000000000`, or `0x7fc00000` for an `f32`. |
| an integer | the nearest float of the kind |

An item is rounded once, from its exact value, and a tie goes to the even float. A finite number that
rounds to an infinity fails with `out_of_range`.

## Records

In the map form a record is a map with a member for each field, in declaration order. The key is the
field's JSON name (`json.md`), a text string. Decoding takes members in any order.

In the array form it is an array of the values of its fields, in declaration order. It ends after the
last field that is not none, and decoding takes an `option` past its end as none.

A field is an `option` here if its type is one once references and boxes are followed.

## Options

| Position | none | some(x) |
| --- | --- | --- |
| field of a record in the map form | member omitted. Decoding also takes `null`. | member, x's item |
| field of a record in the array form | `null`, or omitted at the end | x's item |
| elsewhere | `null` | x's item |

`null` always decodes as none, so encoding a some(x) whose item is `null` fails with
`unrepresentable`. A chain of options, boxes and untagged variants has the limit that it has in
`json.md` (Options).

## Maps

A key is a text string for `string` and `char`, a bool for `bool`, and an integer, never a float, for
the integer kinds. Decoding accepts entries in any order and sorts them by key (`schema.md` Data
kinds). Encoding writes them in stored order, which is ascending.

## JSON mapping

In the map form, a value has the shape that `$json` (`schema.md` JSON mapping) gives its JSON:

| Option | Map form |
| --- | --- |
| `name` | the field's key, or the case's name. The members of `...` are written among the record's. |
| `tag`, `fallback` | a map with the case's name at key `tag`, then the members of the payload record |
| `shorthand` | the name alone, a text string, when the tag would be the only member |
| `untagged` | the payload alone, or `null` |
| `entries` | a map with one member for each element, in list order. RFC 8949 gives this order no meaning, so another tool may change it. |
| `base64` | none, since every `list` of `u8` is a byte string |

The array form reads no names, and only the option `untagged`. A tagged variant is written as any
other variant. The field `...` is a field like any other, written even if it is empty. A list with
`entries` is an array of records.

### Untagged variants

An untagged variant is its payload alone in both forms, never an index. The type of the payload's
item tells the case, so the payload itself is in the map form in both. What the payload contains is
in the form of the message.

| Item | Class (`schema.md` Untagged variants) |
| --- | --- |
| `null` | null |
| `false`, `true` | bool |
| an integer or a float | number |
| a text string | string |
| a byte string | string if the case of that class is a `list` of `u8`, else array |
| an array | array |
| a map | object |

If a variant has two cases that are a `list` of `u8`, one has `base64` and is the byte string. The
other is written as an array of integers.

### Values without an encoding

In the map form, encoding fails where decoding the result would give another value:

| Value | Code |
| --- | --- |
| a `...` member whose key is a JSON name of the record, or the variant's `tag` | `duplicate_key` |
| a `fallback` case whose tag field holds another case's JSON name | `unrepresentable` |
| an `entries` list, as a value or a `...` field, with a repeated key: the first entry repeating an earlier one | `duplicate_key` |

The array form holds these values, and decoding takes them, since they are valid.

## Messages

| Rule | |
| --- | --- |
| Value | One item, and nothing after it. |
| Encoding | Each integer and length has the shortest head, and each length is definite. So a value has one encoding in each form, the same in every language. It is not the deterministic encoding of RFC 8949, which shortens floats and sorts keys by their bytes. |
| Decoding | Integers and lengths in heads of any width, and strings, arrays and maps of indefinite length. |
| Other items | Tags, and simple values other than `false`, `true`, `null` and `undefined`, are of no kind and fail with `wrong_type`. Another library's encoder must have its tags turned off. |
| Duplicate keys | An error in every map, for keys of equal value. It is reported when the map closes, so an error in any member comes first, and it comes before a missing field. The member reported is the first whose key repeats an earlier one. |
| Depth | A value is at most 64 levels deep (`layout.md` Validation). Decoding a deeper one fails with `depth_limit` at the region root where validation would fail, and a valid value always encodes. |
| Tag | A tagged variant's map is searched for its tag first. The members before the tag are read past, which checks that they are well formed, that their text is UTF-8, and that they are at most 64 levels deep, each array and map one level more than the value it is in. Then the members decode in order. A repeated tag is read past, or is the field of a `fallback` case, and then fails as a repeated key. |

Decoding validates as it writes, so the value that it returns is valid (`layout.md` Validation),
with every map sorted. It does not check `$rules`. It takes memory as it reads items, and not by the
length that a head gives. Encoding takes a valid value and does not validate it.

## Errors

A decoding error is a code, an offset in the message, and the RFC 6901 pointer of the item at fault. An
item of an array adds its index to a pointer, and a member of a map its key: the text, the decimal
integer, or `true` or `false`.

| Code | Decoding | Encoding |
| --- | --- | --- |
| `syntax` | an item that is not well formed or is cut short, no item where one is due, or bytes after the value | |
| `bad_utf8` | a text string, or a chunk of one, that is not UTF-8 | |
| `too_large` | an input over 2^32 - 1 bytes. A string or list over 2^28 - 1 bytes, or an arena that would pass its max, counting what decoding stages. | |
| `depth_limit` | a value more than 64 levels deep | |
| `wrong_type` | an item of a type that the kind does not take, or that no untagged case has. An index alone for a case with a payload, or an array for a case without one. | |
| `wrong_length` | a tuple, a list with `len`, or a variant's map or array with the wrong number of items, a record's array with more items than fields, or a `char` value that is not one scalar value | |
| `out_of_range` | an integer or float outside its kind, or an integer key | |
| `duplicate_key` | a repeated key | see Values without an encoding |
| `duplicate_flag` | a repeated flag name | |
| `unknown_key` | a member that no field takes, in a record without a `...` field | |
| `unknown_case` | a name or an index of no case, or a name or a bit of no flag | |
| `missing_field` | a field that is not an `option` and has no member or item, or a map without its tag | |
| `bad_key` | a key that is not an item of its kind. The keys of a record, a variant and an `entries` list are text strings, and a `char` key is one scalar value. | |
| `unrepresentable` | | a value with no encoding |

### Order

Decoding reports the first error in input order. A count is not judged when its head is read. One
item too many fails at that item, and too few fail at the array or map when it ends. So a definite
and an indefinite length fail alike. At one item, the first of these is the error:

1. The item is one too many, or its member is at fault. The item is not read.
2. `syntax` of its head, which is read whole.
3. `depth_limit`.
4. `wrong_type`, or `bad_key` for a key, which the head alone decides. What is in the item is not read.
5. An error in what it holds.

A string fails with `too_large` before `syntax`, `syntax` before `bad_utf8`, and `bad_utf8` before
what its kind asks. It is too large if its head, or the heads of its chunks so far, give more than
2^28 - 1 bytes, or more than the arena has room for if the string is part of the value. A field's
key, a case's name and a tag are not. Chunks are judged one after another.

The index of a variant's array is judged before the number of items, so an array for a case without
a payload is `wrong_type`.

Encoding reports the first error in the order that it writes. An error of a value comes before one in
what it holds, so a repeated key of an `entries` list comes before an error in an entry.

### Place

| Error | Offset | Pointer |
| --- | --- | --- |
| most errors | the item's head | the item's |
| a chunk of a string | the string's head | the string's |
| no item where one is due, or a break there | that place, which can be the input's length | that of the item due, or the map's for a key |
| bytes after the value | the first of them | `""` |
| a key: `bad_key`, or one that is malformed, not UTF-8, too large or out of range | the key's head | the map's |
| a member: `unknown_key`, `duplicate_key`, `unknown_case` of a key, or a second member of a variant's map | where its value starts | the member's |
| too few items, `missing_field` | the head of the array or map | its own |
| an array for a case without a payload | the array's head | its own |
| `too_large` of a list or map | the item or member that would pass the limit | the item's or member's |

An encoding error has the pointer of the value that has no encoding.

An arena that would pass its max fails at the item that needs the room, or at the list or map when it
closes. How much decoding stages is up to the implementation, but is the same from memory and from a
source. An item in what is read past, whose key is not a text, integer or bool, has the pointer of
the map, and a tag adds nothing to a pointer.
