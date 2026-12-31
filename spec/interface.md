# Interfaces

Units call each other through the interfaces that packages declare (`schema.md` Interfaces). A unit
is code that implements a world: a template set or a wasm module. Host code implements an interface
directly.

## Data model

| Thing | Holds | Made by |
| --- | --- | --- |
| interface | a package name, an interface name, and for each member its name, types and func hash | the compiler, in a package's layout (`layout.md` Interfaces) |
| unit | code, and the interface of each import and each export | a compile of a template set, or a build of a wasm module |
| implementation | one interface, and code that runs its members | host code, or an export of an instance |
| instance | a unit, and one implementation for each import | instantiate |

There are two operations on them:

```
instantiate(arena, unit, implementations) -> instance
instance.export(interface)                -> implementation
```

The implementation that `export` returns is an input of `instantiate`. So host code, template sets
and wasm modules all compose in the same way. An implementation exists before an instance uses it,
so instances form an acyclic graph.

A unit links to whole interfaces, never to a single func. The interface is what a world names and
what a package versions.

## Instantiate

For each import of the unit, in order:

1. Find the one implementation whose interface has the same package name, compatibility line
   (`schema.md` Packages) and interface name. If there is none, instantiation fails with
   `missing_interface`. If there are two, it fails with `duplicate_interface`.
2. For each member that the unit uses, find the member of that name in the implementation's
   interface, and compare the two func hashes (`layout.md` Func hash). If the member is not there,
   instantiation fails with `missing_func`. If the hashes differ, it fails with `incompatible_func`.
3. Keep the index of each member in the implementation's interface. A call then uses the index, not
   the name.
4. Make an empty arena over the free bytes of the given one, with its steps and its depth (Arenas).
   The given arena has no room meanwhile. Call each value member that the unit uses there, once. If a
   call fails, instantiation fails. A unit that uses none runs no code, so it instantiates at any depth.
5. Copy the values to memory of the instance. Then the empty arena ends, and code that kept it finds
   no room there. So an instance leaves nothing in the given arena, and does not depend on it.

If no import uses an implementation, instantiation fails with `unused_interface`. Each error names
the package and the interface. The two errors of step 2 also name the member.

## Calling a member

One operation runs a member of any implementation: `call(arena, member, args)`. It takes an arena
(Arenas), the member's index in the interface, and one argument for each param.

| Argument | For | Holds |
| --- | --- | --- |
| scalar | a number, `bool`, `char`, enum or flags type | 64 bits: an integer in the low bits, the others ignored, a float's bits, 1 or 0 for a `bool`, a `char`'s scalar value, the index of an enum's case or the bits of flags |
| text | `string` and the trusted types | the bytes, UTF-8. The param's type says which it is. |
| bytes | a `list` of `u8` without `len` | the bytes |
| value | any other data type | a memory and where the value is in it |
| sink | a `sink` of `u8` or of a trusted type | where the func writes bytes, in pieces |
| values | a `sink` of any other type | where the func writes values, one at a time |
| source | a `source` | where the func reads bytes, in pieces |

A call returns 64 bits. A scalar result is those bits, as for a scalar argument. A result of any
other type is a value that the implementation adds to the arena, and the bits say where it is. That
includes a `string`, a trusted type and a `list` of `u8`. A func without a result returns 0. A
caller reads a value member with a call without arguments.

An argument is a finished value, so not an element that a builder staged. A result, and all that it
points to, is among the values that the call added to its arena. So a func copies what it returns of
an argument, wherever the argument is.

The call checks the arguments before the code runs, and the result after. It validates a value in
memory (`layout.md` Validation), so one whose fields share memory passes in no call. A copy of it
does, because a copy shares nothing (`layout.md` Writing). The pointer of a list, a map or a box
only says where the value is, so the check starts at what it leads to. A region of a result that the
call did not add is `out_of_bounds`, unless it has no bytes.

| Error | When |
| --- | --- |
| `call_failed` | The implementation failed, or a check of the call did. It has a message for a person. |
| `too_large` | The arena has no room for the call or its result, or calls nest too deep. |
| `busy` | The implementation is in another call and does not wait for it. A wasm instance runs one call at a time (`abi.md` Call). |
| `refused` | The caller refused a write or a read (Sinks and sources). |
| `cost_limit` | The arena has too few steps left. |

The messages of the checks, for a func `f` of the interface `i` with a param `a`:

| Message | When |
| --- | --- |
| `i.f takes N arguments, not M` | the count is wrong, with the sinks and sources counted |
| `i.f's argument a is not of its type` | the argument is of another row of the table, such as text for a number |
| `i.f's argument a is not a value of its type`, `the result is not a value of its type` | a scalar is not, such as a `bool` of 2 |
| `i.f's argument a: code at offset N`, `the result is not valid: code at offset N` | a value in memory is not valid. A text that is not UTF-8 is `bad_utf8` at the offset where it starts, which is 0 for one that a wasm guest gives. |

## Arenas

An arena is a block of memory of a fixed size, the steps it was made with, and five numbers. It is
all the memory that an operation takes. It never grows, and the block never moves.

A wasm guest is the one exception. Its memory and its work are not the host's arena. The wasm
runtime that runs the guest bounds both (`abi.md` Call).

The arena has the steps because memory alone does not bound a request: a small rule or template can
loop for a very long time in a few bytes. All that a request runs shares the one count, such as a
render that calls host code that renders again, and code that is called can't add to it.

| Number | Is |
| --- | --- |
| `base` | the end of the values that the code that runs can't drop |
| `len` | the end of the values. A new value goes here. |
| `end` | the start of the working state, which fills the rest of the block. The bytes from `len` to `end` are free. |
| `steps` | the work that is left (Steps) |
| `depth` | how many calls the code that runs is in |

An empty arena has `base` and `len` 8, because bytes 0 to 7 hold no value (`layout.md` Arena). Its
`end` is the size of the block, and its `depth` is 0.

Code gives back what it no longer needs in two ways. A truncate sets `len` back to an earlier
length, or to `base` if that is higher. A length above `len` is a programmer error. A reset
truncates to `base`, and sets `end` back to where it was when the code started. Outside a call, it
also gives back the steps that the arena was made with. In a call it gives none, so the code never
has more steps than its caller has left.

An operation is a decode, a validation, a copy, a check, an encode, a render, a call or an
instantiate. It takes one arena:

- It adds its result at `len`. The values that it reads may be in the same arena or in another.
- It works at the end, and sets `end` back when it returns or fails.
- If it fails, it truncates to the `len` that it started at. It does not give steps back.
- If it needs more bytes than are free, it fails with `too_large`. It may succeed in a larger arena.
- If it needs more steps than are left, it takes them all and fails with `cost_limit`.

A decode and an encode call no code. The caller gives a decode its text and takes that of an encode,
a piece at a time (`json.md` Steps), and runs between two pieces. The operation keeps its state in
the arena meanwhile, and sets `end` back when it ends. So between two pieces:

- The caller may add values. It does not truncate below the `len` that the operation started at, and
  does not reset.
- What the caller starts at the end, such as another operation, it ends before the next piece.

Any other operation may call code. A func and the code that writes a text (Texts) work in the same
arena, and each is a call:

- A call has a `base` of its own, which is the `len` that it starts at. The block ends at `end` for
  it, and `depth` is 1 more. When the code returns, its caller goes on with its own three.
- Code can drop only what it added itself. What a call added is its caller's if it succeeds. If it
  fails, the caller's truncate drops it.
- Calls nest at most 32 deep, and one more fails with `too_large` before its code runs. The call
  that a program makes counts too. This bounds the stack of the thread, which the block does not. An
  arena that the code makes itself counts from 0, so such code bounds its own depth.

The code of a sink or a source gets bytes or a value, and no arena. So does the code that takes the
violations of a check. While it runs, the arena of the operation is full: nothing can be added,
dropped or called there, and its values can be read. If the code needs memory, it has its language's
or another arena. So an operation finds its arena as it left it, and a write is no call.

The bytes that an operation needs differ between implementations, and each documents its own. The
steps do not.

## Steps

Steps bound the time of a request, as the block bounds its memory. An operation takes a step for each
8 bytes that it reads or writes, so text and values have one price everywhere. A program also takes
one for each instruction (`program.md` Cost). Every implementation counts the same steps, so a run
that takes too many stops at the same place on each.

The bytes of a value are those of its regions (`layout.md` Validation), without the free bytes
between them. A string, list, map or box that is a whole value has no inline part: its bytes start at
what its pointer leads to. A number, `bool`, `char`, enum or flags value that is a whole value has no
bytes.

| Operation | Takes |
| --- | --- |
| a validation | 1 step for each 8 bytes of the value, and 1 for each 1,024 bytes that it spans, each rounded up |
| a copy | 1 step for each 8 bytes of the value, rounded up |
| a decode or an encode | 1 step for each 8 bytes of the JSON text and of the value, added and rounded up once |
| a call | the validation of each argument and of the result, and what the code takes |
| a put to a sink of values | the validation of the value |
| a check | the validation of the value, and what the rules take (`rules.md` Cost) |
| a render | what its call takes, where the code is that of the template (`template.md` Cost) |
| an instantiate | what the call of each value member takes |

- A value spans the bytes from the start of its lowest region to the end of its highest. Regions of no
  bytes don't count. This bounds the marks of a validation.
- A validation pays once, at its end. One that finds an error pays for the regions that it claimed
  before the error, in the order that `layout.md` Validation gives. If it can't pay, it fails with
  `cost_limit`, whether the value is valid or not.
- A decode and an encode pay as they go, so they do no more work than the steps allow, but for a fixed
  number of bytes. How many steps one that fails takes is up to the implementation. So is its error,
  if the steps left are fewer than what the whole text and value take: it may be `cost_limit`, or the
  error that it has with more steps.
- What code does itself takes no steps: a call but for its checks, a value that it adds, a text, a
  truncate, a write and a read.

For requests from untrusted senders, 2^20 steps and 2^6 more for each byte of the block keep the work
linear in the largest request that fits.

## Sinks and sources

A sink is where a func writes while it runs, and a source is where it reads (`schema.md` Sinks and
sources). The caller supplies both: a closure in Rust, an `io.Writer` or `io.Reader` in Go. The
library does no I/O.

- The caller gets a write in pieces of 1 to 2^14 bytes. It takes all the bytes of a piece, or refuses
  it. It can refuse a read too.
- A write or a read that the caller fails is the last. It fails each call that the sink or the source
  was given to, whatever the func returns. The error is `refused`, with that of the caller in it. A
  `too_large` or `cost_limit` stays as it is.
- A call that failed so gets nothing more through what it was given. Every later write and read fails
  with the same error and does not reach the caller, also one to another sink. So does one in a call
  that it makes later and passes a sink or a source on to, and that call fails too. The sinks and the
  sources that it supplies to a later call still work.
- A read returns at least one byte, or none at the end of the source.
- Text of a trusted type comes in pieces, and a piece may end inside a character.
- Each write to a sink of values is one whole value of the element type. The side that writes checks
  it first, as a call checks an argument. If it is not valid, the caller does not get it. The write
  fails with `call_failed` and `a value that is not valid: code at offset N`. So does the call that
  was given the sink, whatever its code returns, but no call further out. That call too gets nothing
  more. The caller reads the value only during that write.
- A func may pass its sinks and sources to a func that it calls. A write then goes through each call
  that has the sink. After the func returns, a write or a read fails. If it failed, the caller
  discards what it wrote.

### Texts

An arena gives a sink that adds all that is written to it as one `string`, a text. A caller uses it
to have a whole text as a value, or to send nothing before the func succeeds.

The caller says the most bytes that the text may have. They are not free until the text ends, so the
text has room for them whatever else its code adds, and it never moves while it is written. If they
are not free at the start, the text fails with `too_large` before its code runs. A write past them
fails with `too_large`, and so does the text.

The code that writes the text can't drop it, and a write goes to the text of its own sink, however
texts nest. Other values that the code adds stay. The `string` is added right after them when the
code returns. A text that is not UTF-8 fails with `bad_utf8`.

## Trusted types

A text argument or result of a trusted type carries the trust of the side that made it. In generated
code, each trusted type is a type of its own in the host language. Only two things make a value of
it: a constructor whose name an audit can search for, and generated code that returns one. So a
`string` never reaches a place that takes `html.html` of `laze:html`.

A unit that returns `html.html` is trusted with the page. A template set escapes every value that it
writes. A wasm module may not.

A dynamic call passes the text of a trusted type as plain text, and the param's type says that it is
trusted. So code that calls a member through `call` vouches for the text that it passes, as the
caller of a constructor does.
