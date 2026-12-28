# Implementing the CBOR codec

How a library decodes and encodes laze CBOR fast and without allocating. `spec/cbor.md` says what the
codec does, and wins where the two disagree. `conformance/cbor` tests it. `json-codec.md` describes the
design that both codecs share: the layout as the source, the stack of open containers, the arena's top,
and the way names are found. This guide has only what is different.

## The two forms

An encoder writes the map form by default, and its options choose the array form. A decoder has no
option for it. Say in its documentation when to choose each:

| Form | Choose it when | Small record of 4 fields | Decode, encode |
| --- | --- | --- | --- |
| map | the reader may not have the schema | 39 bytes | 98 ns, 95 ns |
| array | both sides have the schema | 18 bytes | 65 ns, 54 ns |

The times are of Rust, from `benchmarks.md`.

Give the options as an object or a struct, not as a param for each, so that a new option breaks no
caller. In a library whose codec is an object that the caller keeps, they are its fields.

## Shared with the JSON codec

The two decoders build a value in the same way, so they share the code that does not read input: the
frames and their spill, slots, the seen bits of a record, staged items, the sort of a map, the rest
field, boxes, and the fields that no member gave. The two encoders share the frames, the walk through
boxes and options, and the check of an entries list. Input from memory and from a source, output to a
buffer and to a sink, and the errors are the same too.

## Read a head

A head is read whole, once, and its number is a `u64`. One read of up to 9 bytes gives both:

```
first = in[pos]
low   = first & 31
n     = low                              if low < 24, the common case
        1, 2, 4 or 8 bytes, big-endian   if low is 24 to 27
        indefinite                       if low is 31 and the major type is 2 to 5, or a break
        syntax                           otherwise
```

- Compare `n` as 64 bits before it becomes an index, a length or a count. A count over 2^32 - 2 is more
  than any input holds, so take it as 2^32 - 2, and use 2^32 - 1 for an indefinite one.
- A negative integer is `-1 - n`. Check the range on `n`, and treat `n = 2^64 - 1` apart.
- The type is decided from the head. The contents of an item of the wrong type are never read.

## Open an item

A frame has the items or members that are left, or that the length is indefinite. Each step takes one, or
reads the break. Neither the count nor a missing item is judged before that, so both kinds of length take
one path.

| Item | Where its contents go |
| --- | --- |
| list of scalars | at the end of the arena's values, in blocks of at most 4 KiB as they are read. Nothing else allocates while the list is open, so the blocks are one region. |
| list of `u8` as a byte string | copied to the end of the arena's values |
| list of strings | the pointer and length of each on the arena's top, in one loop without a frame, copied once at the end |
| any other list | on the arena's top, copied once on close |
| list with `len`, tuple | in the slot |
| record as an array | in the slot, field after field. It needs no lookup and no seen bits. The fields past its end are none, or missing. |
| record as a map | in the slot, through the lookup of the JSON codec |
| map, entries, rest members | on the arena's top, with the position of each value. If the keys don't ascend, a map is sorted on close, and an entries list is only checked for a repeated key. |

So a length that a head gives never makes the decoder take memory, and the same input leaves the same
arena from memory and from a source.

A list of numbers has a loop for its kind, which reads items for as long as each is written as that kind
is. Any other item, such as an integer in a list of floats, goes through the code that takes all of them.

Fields and items that are scalars are decoded in the loop of their container. Only an item that opens
another container ends the step.

A repeated member is decoded over the first. Don't clear the field before it, because an input can
repeat a large field for 3 bytes each time. The record fails when it closes, so what the slot holds is
never seen. Clear flags when their array opens, because a repeated flag is found by its bit.

Each of those can be an empty record, whose close visits all its fields. So the time of a decode
grows at most with the length of the input times the number of fields of the widest record, and a max
on the arena does not bound it. Say so in the documentation of the decoder.

## Strings

The length is known, so a string is compared with the room that is left, checked as UTF-8 and copied
once. From a source it is copied to the arena as it arrives and checked when it is whole, so the window
holds only heads, keys, the text of a `char`, and the map of a tagged variant while its tag is searched
for.

A key of definite length is compared in place. A key in chunks is joined at the end of the arena's
values, and dropped after the lookup.

Most strings are short, and a loop over a short length is slow. So check and copy a block of 64 bytes
where the input and the arena have as many. The check reads the block in words and masks what is past the
string, so it is fast without vectors too, as in Wasm.

## Read past an item

Only the members before a tag, and the value of a repeated tag, are read past. It is a loop over the
number of items left at each level, at most 64 of them. A map of `n` members has `2n` items, which can
pass 2^64. A tag leaves one more item due at its own level, so a run of tags doesn't nest.

The map of each tagged variant is read ahead once, and at most 32 of them nest, since each is two
levels. So a byte is read past at most 32 times before it is decoded.

## Encode

- A map's head has its count, so the encoder counts a record's members first: the fields that are not
  none, and the rest members. The count reports no error. It gives a bit for each field that has a
  member, 64 fields at a time, and the loop that writes visits only those. In the array form the
  encoder looks for the last field that is not none, from the end.
- A head is a compare and one store when the number is below 24.
- A list of scalars is written in one loop, and a list of `u8` in one copy. Floats have one size, so a
  list of them is made in blocks of 64 and each block written at once.
- The payload of an untagged variant is opened in the map form, whatever the form of the message. Its
  frame records the form, and what it contains goes back to that of the message.
- Floats are copied as bits, because a language may change a NaN when it converts one.

## Errors

A failed call computes its pointer from the message and the offset, as the JSON codec does. The scan
keeps the number of items left at each level, and the start of the last key. An error in a key has the
offset of the key, so the scan stops before it and gives the map's pointer.

## In the core's Wasm module

`liblaze.wasm` has one CBOR decoder, which reads a source, and `decode` gives it the bytes as one. A
second one, for bytes in memory, would add 30 KB. With only one, a decode of a large message takes 2 to
7% longer, and a decode of a small one 0.3 µs longer. The funcs that are inlined for speed are inlined
only outside Wasm.
