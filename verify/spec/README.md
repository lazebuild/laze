# Executable spec

`spec/layout.md` in Lean: which bytes are a value of a type, which value they are, and the bytes
that a copy of it has. It runs, so the conformance suites test it. The proof about the Rust
(`verify/README.md`) compares `validate` with it. It needs Lean and nothing else.

| File | `spec/layout.md` |
| --- | --- |
| `Spec/Memory.lean` | Arena |
| `Spec/Node.lean` | Kinds, Nodes. `Schemas.build` is the node that a compiler makes from a kind and its parts, and `WellFormed` says that every node of a list is that one. |
| `Spec/Value.lean` | Validation, Canonical bytes |
| `Spec/File.lean` | Reads the nodes from a `.laze` file. |

The spec reads a record's `fields`, and never its `checks`. They only save an implementation work,
and `checks_enough` proves that they are enough.

## What is proved

In a well formed list of schemas, for any bytes:

| Theorem | File | Says |
| --- | --- | --- |
| `apart` | `Spec/Regions.lean` | The regions of a valid value are in the arena, after the reserved bytes, and share no byte. |
| `total` | `Spec/Total.lean` | Validation always ends, with an error or with a value that the type has. `Spec/Valid.lean` says which values those are. |
| `checks_enough` | `Spec/Checks.lean` | Validating the `checks` of a record in order does what validating all of its fields does: the same first error, or the same regions. |
| `copy_validates` | `Spec/Copy.lean` | A copy of a valid value, put in any arena, is valid and is the same value. The rest of the arena stays as it was. |

`copy_validates` takes as given that the arena is less than 4 GB after the copy. `apart` does not
need the list to be well formed.

## Check

```sh
verify/spec/check.sh
```

This checks the proofs, and that:

- every list of compiled schemas in the suites, and the built-in packages, is well formed
- the spec gives what each case of `conformance/values` says
- the spec and Rust give the same result, size and copy for 200,000 values, most of them corrupted

## Not covered

What says nothing of a value's bytes: node order, `expr`, `json`, `depths`, `interfaces`, and the
layout and func hashes.
