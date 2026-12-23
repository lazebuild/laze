# Bundle

A schema, a template set and an expression each compile to a `.laze` file, which generated code
embeds. The file is one arena (`layout.md` Arena) that holds one value. A header in the arena's
reserved bytes says which kind of value it is.

## File

| Bytes | Holds |
| --- | --- |
| 0 to 3 | `LAZE`: `4c 41 5a 45` |
| 4 to 5 | the file format version, a little-endian `u16`, 2 |
| 6 to 7 | the kind, a little-endian `u16`: 1 for a compiled schema, 2 for a program |
| 8 on | the value, as its canonical bytes (`layout.md` Canonical bytes): a `bundle.json#compiled` for a compiled schema, and a `program.json#program` for a program |

Validation does not read an arena's reserved bytes, so a file with its header is still an arena. A
reader checks the header, then uses the file in place as an arena. Nothing is copied or zeroed, and
a file offset is an arena offset. The file can be read-only memory, such as bytes embedded in a
binary or a mapped file. The result of a compile is the whole file, header included, so writing it
copies nothing.

The version changes when the hash of `bundle.json`, `layout.json` or `program.json` changes, or when
what a compiler writes as a value of one of them changes.

A reader reads files of one kind. A loader that does not trust a file checks the header first. The
load fails with the code `bad_header` at offset 0 unless the file starts with the 8 header bytes for
that kind: the magic, the version and the kind. The loader then validates the value (`layout.md`
Validation).

Validation does not check that a compiled schema's layout and program are the ones that a compiler
makes. The check of its links does (`schema.md` Links). Generated code embeds a file that the
generator wrote, so it may assert the header and check nothing else.

Canonical bytes start with 8 zero bytes and a file starts with its header, so a file is not hashed.

## Value

`bundle.json` declares the value of a compiled schema, `compiled`. The `$doc` of each of its fields
says what the field holds.

| Kind | Value | Made from |
| --- | --- | --- |
| compiled schema | a `compiled`: the schema's document, its layout, its compiled rules and its hash | its document and the compiled schemas it imports |
| program | a `program.json#program`: the code of a template set or an expression | a template set's interface and sources, or an expression |

A compiled schema's inline part is 20 bytes, at bytes 8 to 27. It is three boxes and a string: the
document at byte 8, the layout at byte 12, the program at byte 16, and the hash at byte 20.

Canonical bytes follow each pointer depth first. So a schema's document has its inline part at
byte 28 and its regions right behind it, each at its own alignment. The layout follows the
document, the program follows the layout, and the hash follows the program. A layout's `expr` is
an offset in the file (`layout.md` Expressions).

A document is at level 2 of a file, in the compiled schema, so it is at most 63 levels deep
(`schema.md` Structure).

A compiler computes the schema's hash (`schema.md` Hash) and writes it in the file. Generated code
that embeds a file checks that this hash is the hash of the schema that the code was generated for,
so it never reads the file of another schema. The layout holds the layout hash of each declared type
(`layout.md` Layout hash) and the func hash of each member of an interface (`layout.md` Func hash).

## Built-in packages

These packages are part of laze and are never fetched. Every build has the first five (`schema.md`
Packages). The hashes are those of laze 0.1. A change to a package changes its hash, the file
version or the program version, so it is a breaking change. The test `built_in_hashes` in
`crates/laze-lib/tests/lib.rs` fails if a hash or a version changes and this table does not.

| Package | Document | Hash |
| --- | --- | --- |
| `laze:schema` | `spec/schema.json` | `sha256:636cf7b1d1e2dcd679745420caf3f18075408c4564101f2e9c7009f2d84e8200` |
| `laze:layout` | `spec/layout.json` | `sha256:09fdb7629918fd36588cd18d6035d619ad2b6f81373b949114abf7796f0291e2` |
| `laze:program` | `spec/program.json` | `sha256:78e7b61885e10b651bb2a7ab5f22057321ac4eb76b7e6300eed87a7430fdc3f8` |
| `laze:bundle` | `spec/bundle.json` | `sha256:bbefa41c8bc13c9d42bae1ffbf455631ef8e9b42151627e317d49d18ec454302` |
| `laze:html` | `spec/html.json` | `sha256:ccbce519c7736f5585a91f9e9b142f484cedf06ac863fc4a34ab9c3bdd4d1a6c` |
| `laze:guest` | `spec/info.json` | `sha256:57653a94b22b66fb6f89708e6287cd2bd73b2809db4428574e8e6c788fb6d08c` |
| `laze:generator` | `crates/laze-cli/src/generator.json` | `sha256:920528d722bde91d23691014af6ec0b676a01cee31ce116a5518497dac393ae5` |
| `laze:lib` | `crates/laze-lib/lib.json` | `sha256:a1ea2ae81bd67f3e4732d2927c3ffc15d78fa02193a8787cc4700fa770eed9ba` |

| Version | Value |
| --- | --- |
| File format (File) | 2 |
| Program (`program.md`) | 1 |
