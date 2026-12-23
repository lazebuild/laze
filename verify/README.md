# Proofs about the Rust

Three things are proved:

- `validate` is correct. For any bytes it ends without a panic, and gives the answer of the layout
  specification.
- The readers in `crates/laze/src/view/read.rs` read what it accepts as the value of the
  specification. "Not covered" below names the exceptions.
- Generated code that compiles reads each field, case and flag where the specification has it.

The proofs are about the Rust itself, which [Charon and Aeneas][aeneas] translate to Lean.

| Directory | Holds |
| --- | --- |
| `spec` | `spec/layout.md` as a program in Lean, with proofs about it (`spec/README.md`) |
| `roots.rs` | The Rust functions to translate |
| `Laze` | Those functions and all that they call, translated from `crates/laze`. Only `FunsExternal.lean` and `TypesExternal.lean` are written by hand. |
| `Proofs` | The proofs that the two agree |

## What is proved of `validate`

`validate_correct`, in `Proofs/Validate.lean`:

```lean
theorem validate_correct {ty : linked.Type} (schemas : IsSchemas ty.schemas l) (wellFormed : l.WellFormed)
    (node : l.node (tyOf ⟨ty.schema, ty.index⟩) = some n) (values : n.kind.hasValues)
    (arena : Arena.Valid work) (v : view.read.View) :
  ∃ r answer work',
    Spec.validate l (mem v.mem) (tyOf ⟨ty.schema, ty.index⟩) v.off.val = some answer ∧
    view.valid.Type.validate ty work v = ok (r, work') ∧ Answers answer r
```

- `= ok` says that Rust returns. It does not panic, overflow, read out of bounds or loop forever.
- `Answers` says that Rust accepts what the spec accepts, with the same size in bytes. It rejects
  what the spec rejects, with the same code at the same offset.
- If the work arena cannot grow, Rust returns `ValidateError::Arena`. The theorem then says nothing
  of the value.

`apart` and `total` of the spec then hold of what Rust accepts: its regions share no byte, and it is
a value of the type.

## What is proved of the readers

`Reader l E t is`, in `Proofs/Reader.lean`, says two things of a Rust type `E`. It has the size and
the alignment of the schema's type `t`. And where the value of the specification is `x`, `E::of`
returns a view `a` of which `is a x` holds. There is a theorem for each type:

| Type | What `is` says |
| --- | --- |
| Integers, `bool`, `char` | It is the number, the truth value or the character |
| `Str` | `bytes` and `as_str` give the bytes, and `len` and `is_empty` agree with them |
| `List`, `FixedList` | `get` gives each element, an iterator gives all of them in order, and `len` and `is_empty` agree |
| `Boxed`, `Opt`, `Pair` | `get`, `key` and `value` give the parts |
| `Map` | `entries` is the list of its entries, and `len`, `is_empty` and `iter` are those of that list |

The parts of a list or a map have a `Reader` of their own, so the theorems hold of nested types too.
`list_bytes` and `fixed_list_bytes` are about `bytes`, and `flag_eq` is about a flag. `find_eq`, in
`Proofs/Search.lean`, says that the binary search of a map gives the entry of a key, or the index
where it would go.

`validate_reads`, in `Proofs/Validated.lean`, joins the two. If `validate::<T>` returns a view, the
specification accepts the same bytes, and `is` holds of the view and the specification's value.

## What is proved of generated code

Generated code has no sizes or offsets. An accessor names a field or a case by its index, and the
compiler finds the offset in the layout:

```rust
pub fn given_name(self) -> view::Str<'a> {
    self.0.read::<view::Field<Self, 0>, _>()
}
```

It also checks the type. If field 0 is not a string, the code does not compile. `read_field`, in
`Proofs/Generated.lean`, says that an accessor that compiles is correct:

```lean
theorem read_field (wf : l.WellFormed) (h : Says l V t) (has : Has l t w x)
    (r : Sound l (Field I V).validTypedInst R is) (compiles : view.part.offset (Field I V) R = ok o) :
  ∃ xs y a, x = .list xs ∧ xs[I.val]? = some y ∧ view.part.View.read (Field I V) R w = ok a ∧ is a y
```

`Has l t w x` says that the bytes at `w` are the value `x`. The value is then a list of fields, and the
accessor returns a view `a` of the one at `I`. The other theorems are of the same form:

| Theorem | About |
| --- | --- |
| `read_case`, `read_disc` | The payload of a case, and which case a value is |
| `read_label` | A flag |
| `read_whole` | The value inside a named type |
| `sound_u8` to `sound_map` | Each type of the library, where the compiler lets an accessor return it |
| `reader_struct`, `reader_enum` | The views and enums that `view_struct!` and `view_enum!` write |
| `sound_same` | A view of a type that another generated file declares |

## What they take as given

| Given | Why it holds |
| --- | --- |
| `IsSchemas` | The Rust list holds the nodes and imports of the spec's list. Generated code and `schemas::build` make such lists. Call `Package::check` first for a list from elsewhere. |
| `WellFormed` | Each node is the one that the compiler makes, and is less than 256 MB. `spec/check.sh` tests this for the lists in the suites and the built-in packages. |
| `Arena.Valid` | The free part of the arena is in its buffer, which is less than 4 GB. |

The first and the last are not proved of the Rust that makes lists and arenas.

The theorems about generated code take two more:

| Given | Why it holds |
| --- | --- |
| `Written`, and the premises of `reader_enum` and `sound_same` | They say what `view_struct!` and `view_enum!` write. Aeneas can't translate a constant that holds a schema, so they are copied by hand from `crates/laze/src/view/generated.rs`. A change to either macro needs the same change there. |
| `Unique` | Two schemas with the same hash are the same schema. The hash is a SHA-256 of the schema and of all that it imports. |

The proofs also trust:

- Lean, Charon and Aeneas
- `Laze/FunsExternal.lean` and `Laze/TypesExternal.lean`, which define the parts of the Rust
  standard library that Aeneas does not have, as their documentation describes them

They add no axioms. `Proofs/Axioms.lean` fails the build if any theorem here or in `spec` depends on
one that is not Lean's own, or is not complete.

## Check

```sh
cd verify && lake build
```

After a change to the Rust that `roots.rs` calls, translate it again with `verify/extract.sh`. It
needs `charon` and `aeneas` on the path.

## Not covered

- `f32` and `f64`, of which Aeneas has no model
- `Map::get` and `Map::find`, whose key type Charon cannot translate. `find_eq` is about the search
  that both call.
- The readers of a type that is known only at run time
- The names in generated code. Nothing checks that the accessor of field 0 has the name of field 0.
- The arguments and results of interfaces in generated code
- Copies and writes, the JSON and binary codecs, and the ports to other languages

[aeneas]: https://github.com/AeneasVerif/aeneas
