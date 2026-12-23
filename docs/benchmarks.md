# Benchmarks

These are the measurements of laze 0.1, in Rust, Go and TypeScript. Each figure is the best of 3 runs on an
Apple M2 with macOS 27.3 (rustc 1.100, Go 1.27.5, Node 24.19), on 23 December 2026. Other programs ran at the
time, so read a difference of a few percent as noise. The last section has the commands.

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
| small record | 57 | 0.22 | 0.22 | 0.27 | 0.14 |
| 40 fields, in order | 773 | 2.11 | 2.15 | 2.47 | 1.29 |
| 40 fields, shuffled | 773 | 2.47 |  | 3.00 |  |
| 10k small records | 605337 | 2,342 | 2,060 | 2,954 | 1,577 |
| 10k strings | 295559 | 1,043 | 407 | 1,292 | 428 |
| 10k f64 | 184829 | 573 | 1,488 | 997 | 541 |
| 10k s64 | 112919 | 418 | 189 | 464 | 256 |
| `schema.json#schema` | 17638 | 75.1 | 42.9 | 120 | 64.9 |
| 1495 values of the suite | 53861 | 259 | 152 | 376 | 208 |

This is Go beside `encoding/json/v2`, which decodes to structs and encodes from them:

| Workload | laze decode µs | v2 decode µs | laze encode µs | v2 encode µs |
| --- | ---: | ---: | ---: | ---: |
| small record | 0.27 | 0.30 | 0.14 | 0.21 |
| 40 fields, in order | 2.47 | 3.30 | 1.29 | 1.53 |
| 40 fields, shuffled | 3.00 | 3.20 |  |  |
| 10k small records | 2,954 | 2,993 | 1,577 | 1,818 |
| 10k strings | 1,292 | 1,448 | 428 | 602 |
| 10k f64 | 997 | 976 | 541 | 532 |
| 10k s64 | 464 | 633 | 256 | 544 |

TypeScript decodes in Laze's core, which is compiled to Wasm, and encodes in JavaScript:

| Value | JSON bytes | Decode µs | Encode µs |
| --- | ---: | ---: | ---: |
| small | 210 | 2.74 | 1.00 |
| medium | 5189 | 32.8 | 20.7 |
| large, 1000 elements | 158798 | 934 | 675 |
| 1000 strings to escape | 42152 | 171 | 96.7 |
| 3000 numbers | 36683 | 198 | 193 |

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
| rules, templates, JSON, validation | `cargo bench -p lazebuild --bench rules`, or `template`, `json` or `validate` | laze |
| rules, templates | `go test ./lazeprogram -run '^$' -bench . -benchmem` | laze-go |
| JSON | `go test ./lazejson -run '^$' -bench JSON -benchmem` | laze-go |
| rules, templates, JSON, views | `npm run bench` | laze-es |
