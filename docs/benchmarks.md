# Benchmarks

These are the measurements of laze 0.1, in Rust, Go and TypeScript. Each figure is the best of 3 runs on an
Apple M2 with macOS 27.3 (rustc 1.100, Go 1.27.5, Node 24.19), on 23 December 2026. Other programs ran at the
time, so read a difference of a few percent as noise. JSON and CBOR are of 28 December 2026. The last section
has the commands.

A check, a render, a decode and an encode allocate nothing in Rust and Go once their buffers have grown.

## Rules

Each check validates the bytes of the value and then runs its rules. Steps are what the rules spend of the
limit of the check.

| Workload | Value bytes | Steps | Rust µs | Go µs | TypeScript µs |
| --- | ---: | ---: | ---: | ---: | ---: |
| book, 100 isbns and authors | 3236 | 16 | 2.00 | 4.04 | 5.36 |
| user | 25 | 25 | 0.26 | 0.33 | 1.04 |
| linked shelf, 100 books | 5291 | 832 | 13.8 | 19.5 | 30.0 |
| startsWith && contains | 37 | 11 | 0.17 | 0.26 | 0.56 |
| matches | 50 | 648 | 0.78 | 1.34 | 2.04 |
| all, 1000 elements | 8008 | 5007 | 17.8 | 21.6 | 45.3 |
| in, 1000 elements | 8008 | 5007 | 17.4 | 19.1 | 38.2 |

The `book` of Go and TypeScript is the bookstore's, which Rust's copies.

## Templates

The page has 300 holes: 100 items, each a URL component, an attribute and the content of an element. The mixed
page has 50 users, and writes text that needs escaping into a title, a script, URLs and attributes.

| Page | Output bytes | Rust µs | Go µs | TypeScript µs | Go standard library µs |
| --- | ---: | ---: | ---: | ---: | ---: |
| page, HTML | 14097 | 24.1 | 34.3 | 85.7 | 220, `html/template` |
| page, text | 8897 | 14.2 | 14.9 | 45.4 | 40.3, `text/template` |
| page, HTML, from a list of maps | 14097 | 33.5 | | | |
| mixed page, HTML | 10314 | 19.9 | 24.9 | | 171, `html/template` |
| page that calls host code, HTML | 5917 | 45.1 | | | |

`html/template` makes 3,204 allocations for the page. Rust compiles the set of the page in 15.5 µs, and Go loads the
compiled set in 2.12 µs. With 8 goroutines on the 8 cores, Go renders a page every 6.19 µs.

## JSON

| Workload | Bytes | Rust decode µs | Rust encode µs | Go decode µs | Go encode µs |
| --- | ---: | ---: | ---: | ---: | ---: |
| small record | 57 | 0.20 | 0.13 | 0.26 | 0.14 |
| 40 fields, in order | 773 | 1.92 | 1.07 | 2.33 | 1.22 |
| 40 fields, shuffled | 773 | 2.26 |  | 2.95 |  |
| 10k small records | 605337 | 2,170 | 1,262 | 2,801 | 1,470 |
| 10k strings | 295559 | 870 | 435 | 1,163 | 423 |
| 10k f64 | 184829 | 553 | 312 | 959 | 533 |
| 10k s64 | 112919 | 376 | 197 | 446 | 253 |
| `schema.json#schema` | 17638 | 72.2 | 37.9 | 106 | 58.8 |
| 1495 values of the suite | 53861 | 249 | 144 | 365 | 198 |

This is Go beside `encoding/json/v2`, which decodes to structs and encodes from them:

| Workload | laze decode µs | v2 decode µs | laze encode µs | v2 encode µs |
| --- | ---: | ---: | ---: | ---: |
| small record | 0.26 | 0.30 | 0.14 | 0.21 |
| 40 fields, in order | 2.33 | 3.25 | 1.22 | 1.51 |
| 40 fields, shuffled | 2.95 | 3.14 |  |  |
| 10k small records | 2,801 | 2,994 | 1,470 | 1,794 |
| 10k strings | 1,163 | 1,423 | 423 | 590 |
| 10k f64 | 959 | 956 | 533 | 523 |
| 10k s64 | 446 | 623 | 253 | 536 |

TypeScript decodes in Laze's core, which is compiled to Wasm, and encodes in JavaScript:

| Value | JSON bytes | Decode µs | Encode µs |
| --- | ---: | ---: | ---: |
| small | 210 | 2.78 | 0.85 |
| medium | 5189 | 30.3 | 16.5 |
| large, 1000 elements | 158798 | 859 | 524 |
| 1000 strings to escape | 42152 | 155 | 88.2 |
| 3000 numbers | 36683 | 174 | 173 |

## CBOR

These are the values of the JSON section, in the two forms of CBOR (`spec/cbor.md` Forms). The map form names
each field, for a reader that may not have the schema. The array form has no names, for two sides that have the
schema.

The map form:

| Workload | Bytes | Rust decode µs | Rust encode µs | Go decode µs | Go encode µs |
| --- | ---: | ---: | ---: | ---: | ---: |
| small record | 39 | 0.098 | 0.095 | 0.15 | 0.10 |
| 40 fields | 456 | 0.49 | 0.45 | 1.06 | 0.67 |
| 10k small records | 404710 | 761 | 598 | 1,503 | 890 |
| 10k strings | 263507 | 225 | 55.1 | 426 | 161 |
| 10k f64 | 90003 | 9.99 | 5.05 | 10.1 | 9.41 |
| 10k s64 | 60323 | 47.6 | 46.3 | 35.5 | 35.6 |
| `schema.json#schema` | 11421 | 53.0 | 35.0 | 82.3 | 54.1 |
| 1495 values of the suite | 32496 | 164 | 99.5 | 289 | 139 |

The array form, for the values that hold a record. The lists of strings and numbers are the same in both forms.

| Workload | Bytes | Rust decode µs | Rust encode µs | Go decode µs | Go encode µs |
| --- | ---: | ---: | ---: | ---: | ---: |
| small record | 18 | 0.065 | 0.054 | 0.078 | 0.068 |
| 40 fields | 296 | 0.30 | 0.21 | 0.51 | 0.37 |
| 10k small records | 194710 | 503 | 294 | 738 | 557 |
| `schema.json#schema` | 9139 | 35.4 | 21.6 | 58.1 | 36.7 |
| 1495 values of the suite | 15010 | 100 | 62.9 | 170 | 102 |

In Rust, a decode from a source takes up to 16% longer than one from memory, and up to 28% longer for a small
message.

TypeScript, where the values are those of its JSON table:

| Value | Map bytes | Decode µs | Encode µs | Array bytes | Decode µs | Encode µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| small | 164 | 2.70 | 0.75 | 83 | 2.58 | 0.59 |
| medium | 4000 | 19.9 | 13.7 | 1919 | 16.9 | 9.72 |
| large, 1000 elements | 122259 | 531 | 428 | 58902 | 441 | 318 |
| 1000 strings to escape | 38151 | 42.4 | 32.9 | 38148 | 42.1 | 32.7 |
| 3000 numbers | 21509 | 16.7 | 43.6 | 21491 | 16.5 | 39.5 |

## Validation

| Value | Bytes | Rust µs |
| --- | ---: | ---: |
| meta schema | 72195 | 15.3 |
| layout | 27920 | 3.88 |
| linked shelf, 100 books | 5314 | 3.65 |
| small schema | 784 | 0.12 |

## Building schemas

| Document | Bytes | Rust µs | Allocations |
| --- | ---: | ---: | ---: |
| types (book, user, ...) | 1767 | 102 | 875 |
| library.json (shelf) | 1033 | 139 | 803 |

## Commands

| Measures | Command | Repository |
| --- | --- | --- |
| rules, templates, JSON and CBOR, validation | `cargo bench -p lazebuild --bench rules`, or `template`, `json` or `validate` | laze |
| rules, templates | `go test ./lazeprogram -run '^$' -bench . -benchmem` | laze-go |
| JSON, CBOR | `go test ./lazejson ./lazecbor -run '^$' -bench 'JSON\|CBOR' -benchmem` | laze-go |
| rules, templates, JSON and CBOR, views | `npm run bench` | laze-es |
