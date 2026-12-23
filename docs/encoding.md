# Encoding

How a value is laid out in an arena, and how generated views read it. The layout is the Component
Model's [Canonical ABI](https://github.com/WebAssembly/component-model/blob/main/design/mvp/CanonicalABI.md)
memory layout, with pointers relative to the arena. [`spec/layout.md`](../spec/layout.md) is the
normative version.

## Arena

An arena is a byte array. A value is a fixed-size inline part at some offset, plus the regions its
pointers lead to.

| rule | |
| --- | --- |
| byte order | little-endian |
| pointers | `u32` offsets from byte 0 of the arena |
| bytes 0..8 | reserved, so offset 0 can mean null. The call ABI uses them as a header. |
| alignment | every value is at a multiple of its alignment |
| empty list or string | length 0, pointer equal to the element alignment, never 0 |
| limit | a list or string is at most 2^28 - 1 bytes |

A view is an arena plus an offset. It holds no data. Every read of a field reads the arena, and every
write writes it. Offsets, sizes and strides are constants in generated code.

## Example

```json
{
  "$schema": "laze:schema",
  "$package": "example:shop",
  "item": {
    "$type": "record",
    "count": "u32",
    "name": "string",
    "tags": { "$type": "list", "of": "string" },
    "stock": { "$type": "map", "key": "string", "value": "u32" }
  }
}
```

A value is written in two steps. Allocate what a field points to, then set the field to it. Only
allocating can fail. In Go:

```go
var a laze.Arena
it, err := item.NewItem(&a) // 28 bytes at 8. The other errors are left out below.
it.SetCount(3)
name, err := a.NewString("pen")
it.SetName(name)

tags, err := item.NewStringList(&a, 2)
red, err := a.NewString("red")
tags.Set(0, red)
ink, err := a.NewString("ink")
tags.Set(1, ink)
it.SetTags(tags)

b := item.BuildStringUint32Map(&a)
defer b.Discard()
err = b.Set("bin", 7)
stock, err := b.Finish()
it.SetStock(stock)
```

The arena, 80 bytes:

```
 off  bytes        value
   0  00 00 00 00  reserved
   4  00 00 00 00
   8  03 00 00 00  item.count = 3
  12  24 00 00 00  item.name  ptr = 36
  16  03 00 00 00             len = 3
  20  28 00 00 00  item.tags  ptr = 40
  24  02 00 00 00             len = 2
  28  44 00 00 00  item.stock ptr = 68
  32  01 00 00 00             len = 1
  36  70 65 6e 00  "pen", 1 byte padding
  40  38 00 00 00  tags[0]    ptr = 56
  44  03 00 00 00             len = 3
  48  3b 00 00 00  tags[1]    ptr = 59
  52  03 00 00 00             len = 3
  56  72 65 64 69  "red" "i"
  60  6e 6b 62 69  "nk" "bi"
  64  6e 00 00 00  "n", 3 bytes padding
  68  3e 00 00 00  stock[0].key   ptr = 62
  72  03 00 00 00                 len = 3
  76  07 00 00 00  stock[0].value = 7
```

Regions follow allocation order. `Copy` rewrites a value depth-first into fresh regions, so a
copied value is compact whatever order it was written in.

## Integers

| kind | size | align |
| --- | --- | --- |
| `bool`, `s8`, `u8` | 1 | 1 |
| `s16`, `u16` | 2 | 2 |
| `s32`, `u32`, `f32`, `char` | 4 | 4 |
| `s64`, `u64`, `f64` | 8 | 8 |

A number is stored inline, in its own bytes. `bool` is 0 or 1. `char` is a Unicode scalar value.
Floats are IEEE 754 bits.

`item.count` is the `u32` at offset 0 of `item`:

```go
func (x Item) Count() uint32     { return x.VIEW.U32(0) }
func (x Item) SetCount(v uint32) { x.VIEW.PutU32(0, v) }
```

| | read | write |
| --- | --- | --- |
| Rust | `it.count()` | `m.set_count(3)` |
| Go | `it.Count()` | `it.SetCount(3)` |
| TypeScript, Swift | `it.count` | `it.count = 3` |

In Rust, `it` is the read view `a.get(r)` and `m` the write view `a.at(r)`, for an `ItemRef` `r`.

## Strings

A string is 8 bytes inline: a `u32` pointer and a `u32` byte length, align 4. The pointer leads to
that many UTF-8 bytes, align 1, with no terminator.

`item.name` at offset 4 is `(36, 3)`, and bytes 36..39 are `pen`. Setting a string writes the pair of
one that is already in the arena, so it copies no text and can't fail.

```go
func (x Item) Name() laze.String     { return x.VIEW.Str(4) }
func (x Item) SetName(v laze.String) { x.VIEW.PutStr(4, v) }
```

| | allocate | read | write |
| --- | --- | --- | --- |
| Rust | `a.alloc_str("pen")?` | `it.name().as_str()`, borrowed from the arena | `m.set_name(s)` |
| Go | `a.NewString("pen")` | `it.Name().String()`, or `Bytes()` without copying | `it.SetName(s)` |
| TypeScript | `a.newString("pen")` | `it.name`, decoded to a JS string | `it.name = s` |
| Swift | `try Text("pen", in: a)` | `it.name`, a `Text` over the arena | `it.name = s` |

Two fields may be set to one string, list or map, and they then share it. Validation refuses a value that
shares, and a copy gives each field bytes of its own.

## Lists

A `list<T>` is the same 8-byte pair: a pointer and an element count. The pointer leads to `count`
elements of `T`'s inline size, back to back, aligned to `T`. Element `i` is at
`ptr + i * size(T)`.

`item.tags` at offset 12 is `(40, 2)`. A string's inline size is 8, so `tags[1]` is at
`40 + 1 * 8 = 48`, which is the string `(59, 3)`, `ink`.

```go
func (x StringList) Len() uint32                 { return x.L.Len() }
func (x StringList) At(i uint32) laze.String     { return x.L.Index(i, 8).Str(0) }
func (x StringList) Set(i uint32, v laze.String) { x.L.Index(i, 8).PutStr(0, v) }
```

`NewStringList(a, n)` allocates `n` zero elements at once, for a length known up front. A list of a
length not known yet is built with a builder ([`spec/layout.md`, Building](../spec/layout.md#building)).
The builder stages each element on the arena's top region and copies them into the list once, on
finish.

```rust
let mut b = a.build::<Str>();
for s in ["pen", "ink"] {
    let s = b.arena().alloc_str(s)?;
    b.push()?.set(s);
}
let tags = b.finish()?;
a.at(item).set_tags(tags);
```

```go
b := item.BuildStringList(&a)
defer b.Discard()
for _, s := range []string{"pen", "ink"} {
	v, err := a.NewString(s)
	if err != nil {
		return err
	}
	if err := b.Append(v); err != nil {
		return err
	}
}
tags, err := b.Finish()
it.SetTags(tags)
```

```ts
using b = arena.buildList(string);
for (const s of ["pen", "ink"]) b.push(arena.newString(s));
it.tags = b.finish();
```

```swift
var b = List<Text>.Builder(in: arena)
for s in ["pen", "ink"] { try b.append(Text(s, in: arena)) }
it.tags = try b.finish()
```

A build given up part way leaves the arena's values as they were. In Go, `Discard` gives the build up. It
does nothing after `Finish`, so it can be deferred. In Rust and Swift, dropping the builder gives the
build up. In TypeScript, `using` gives it up at the end of the block.

| | length | element | iterate |
| --- | --- | --- | --- |
| Rust | `it.tags().len()` | `it.tags().get(1)` | `for s in it.tags().iter()` |
| Go | `it.Tags().Len()` | `it.Tags().At(1)` | `for i, s := range it.Tags().All()` |
| TypeScript | `it.tags.length` | `it.tags.at(1)` | `for (const s of it.tags)` |
| Swift | `it.tags.count` | `it.tags[1]` | `for s in it.tags` |

A fixed-length list, `{"$type": "list", "of": T, "len": n}`, has no pointer. Its `n` elements are
inline.

## Records

A record's fields are inline, in declaration order. Each field sits at the next multiple of its
alignment. The record's alignment is its largest field alignment, and its size is rounded up to
that.

| field | kind | size | align | offset |
| --- | --- | --- | --- | --- |
| `count` | `u32` | 4 | 4 | 0 |
| `name` | `string` | 8 | 4 | 4 |
| `tags` | `list<string>` | 8 | 4 | 12 |
| `stock` | `map<string, u32>` | 8 | 4 | 20 |

So `item` is 28 bytes, align 4. A `u8` before a `u64` would leave 7 bytes of padding. Field order is
part of the layout, so reordering fields changes every offset after the first moved field.

## Maps

A `map<K, V>` is a list of `(K, V)` tuples, encoded exactly as `list<tuple<K, V>>`. A tuple is a
record with positional fields. Entries are in strictly ascending key order: `bool` false before
true, integers numeric, `char` by scalar value, `string` by UTF-8 bytes unsigned with a prefix
first. Lookup is a binary search in place.

The entry `(string, u32)` has `key` at 0 (8 bytes) and `value` at 8, so it is 12 bytes, align 4.
`item.stock` is `(68, 1)`, which is one entry at 68. Its key is `(62, 3)`, `bin`, and its value is
7.

```go
func (x StringUint32Map) At(i uint32) StringUint32Entry {
	return StringUint32Entry{VIEW: x.L.Index(i, 12)}
}

func (x StringUint32Entry) Key() laze.String { return x.VIEW.Str(0) }
func (x StringUint32Entry) Value() uint32    { return x.VIEW.U32(8) }
```

| | key | value | lookup |
| --- | --- | --- | --- |
| Rust | `it.stock().entries().get(0).key()` | `it.stock().entries().get(0).value()` | `it.stock().get("bin")` |
| Go | `it.Stock().At(0).Key()` | `it.Stock().At(0).Value()` | `it.Stock().Get("bin")` |
| TypeScript | `it.stock.at(0).key` | `it.stock.at(0).value` | `it.stock.get("bin")` |
| Swift | `it.stock[0].key` | `it.stock[0].value` | `it.stock["bin"]` |

A map is built with a builder, or comes sorted from the codec or a copy. Finish sorts the entries by key
and keeps the last of a repeated key whole. The calls differ by language:

- Rust: `a.build_map()`, then `insert(k)` for each entry, which returns the value's write view, and
  `finish()`.
- Go: `BuildStringUint32Map(a)`, then `Set(k, v)` for a value that is a scalar or a handle, or
  `Insert(k)` for one that is a view, and `Finish()`.
- TypeScript: `arena.buildMap(string, u32)`, then `set(k, v)`, or `insert(k)`, which returns the value
  to fill in, and `finish()`.
- Swift: `Map<Text, UInt32>.Builder(in: arena)`, then `insert(k, v)`, or `insert(k)`, which returns the value
  to fill in, and `finish()`.

## Other kinds

| kind | inline part |
| --- | --- |
| `tuple` | a record with fields `0`, `1` and so on |
| `variant`, `enum` | a discriminant of 1, 2 or 4 bytes, by case count, then the largest payload at the payload offset |
| `option<T>` | a variant with cases `none` and `some(T)` |
| `result<T, E>` | a variant with cases `ok(T)` and `error(E)` |
| `flags` | a bit set of 1, 2 or 4 bytes. Flag `i` is bit `i`. |
| `box<T>` | a `u32` pointer to one `T`, never 0 |

## Reading untrusted bytes

Every view access is bounds-checked against the arena, so bad bytes panic in Go and Rust, or throw a
`RangeError` in TypeScript or trap in Swift, and never read outside it. Validation checks a value once at a boundary,
without following pointers recursively:

- every region is in bounds and aligned
- no two regions share a byte, so the value is a tree
- strings are UTF-8, `char`s are scalar values, `bool`s are 0 or 1
- discriminants are below the case count, and flags have no unknown bits
- map keys are strictly ascending
- values nest at most 64 levels deep

The codes and offsets are in [`spec/layout.md`, Validation](../spec/layout.md#validation).

```go
var work laze.Arena
if _, err := laze.Validate(&work, it.VALUE()); err != nil { … }
```
