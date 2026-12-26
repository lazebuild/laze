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
instantiate(unit, implementations) -> instance
instance.export(interface)         -> implementation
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
4. Read each value member that the unit uses once, validate the value, and copy it into an arena
   that the instance owns. If the read fails or the value is not valid, instantiation fails. A
   template set reads its values here. A wasm guest calls the member at this point, as a func
   without params (`abi.md`).

If no import uses an implementation, instantiation fails with `unused_interface`. Each error names
the package and the interface. The two errors of step 2 also name the member.

The **height** of host code is 0. The height of an instance is 1 more than the greatest height of
its implementations. If it would be more than 16, instantiation fails with `instance_height`. The
limit bounds how deep calls between units nest.

## Calling a member

One operation runs a member of any implementation: `call(member, args, call)`. It takes the member's
index in the interface, one argument for each param, and what the call may use.

| Argument | For | Holds |
| --- | --- | --- |
| scalar | a number, `bool`, `char`, enum or flags type | 64 bits: an integer in the low bits, the others ignored, a float's bits, 1 or 0 for a `bool`, a `char`'s scalar value, the index of an enum's case or the bits of flags |
| text | `string` and the trusted types | the bytes, UTF-8. The param's type says which it is. |
| bytes | a `list` of `u8` without `len` | the bytes |
| value | any other data type | a memory and an offset in it |
| sink | a `sink` of `u8` or of a trusted type | where the func writes bytes, in pieces |
| values | a `sink` of any other type | where the func writes values, one at a time |
| source | a `source` | where the func reads bytes, in pieces |

| A call has | |
| --- | --- |
| out | the arena that takes a result in memory (Arenas). The implementation may use its free space while it runs. |
| limits | the steps, bytes, output and depth that a template set may spend (`template.md` Limits). The default is the limits for untrusted values. A template set gives a call that it makes the steps and bytes it has left. |
| spent | the steps and bytes that a template set spent, which it sets, also in a call that fails |

A call returns 64 bits. A scalar result is those bits, as for a scalar argument. A result of any other
type is a value that the implementation adds to `out`, and the bits are its offset there. That includes
a `string`, a trusted type and a `list` of `u8`. A func without a result returns 0. A caller reads a
value member with a call without arguments.

- An implementation that resets `out`, or truncates it below its length at the start of the call, has a
  programming error.
- If a call fails, the caller truncates `out` to its length at the start of the call.
- The implementation validates each argument in memory that it reads. The caller validates a result
  that came from a wasm module, and trusts a result from host code or a template set.
- A call never changes its limits. A template set pays for the arguments that it passes
  (`program.md` Host calls). When it calls another template set, it also pays for what that set
  spent, even if the call fails. What host code and wasm do is not counted.
- A caller that receives a `bool`, a `char` or an enum checks that the bits are a value of the type.

| Error | When |
| --- | --- |
| `call_failed` | The implementation failed, with a message for a person. |
| `too_large` | The out arena has no room for the result. |
| `busy` | The implementation is in another call and does not wait for it. A wasm instance runs one call at a time (`abi.md` Call). |
| `refused` | The caller refused a write or a read (Sinks and sources). |
| `cost_limit`, `memory_limit` | The call went past its steps or its bytes. |

## Arenas

An operation is a decode, a validation, a check, an encode, a copy, a render or a call. Each uses its
arenas in the same way, and the output of a call is `out`:

| Role | What the operation does with the arena |
| --- | --- |
| input | reads values |
| output | adds the result after the values that the arena holds |
| work | uses the free space, and leaves the values and the length as they are |

- The arenas of one operation are different arenas. For the next operation an arena can take another
  role, so a request and its reply can share one.
- An operation never resets an arena. The caller does.
- A caller resets `out` before each call. To use the results of several calls together, it resets `out`
  before the first of them.

## Sinks and sources

A sink is where a func writes while it runs, and a source is where it reads (`schema.md` Sinks and
sources). The caller supplies both: a closure in Rust, an `io.Writer` or `io.Reader` in Go. The
library does no I/O.

- The caller takes all the bytes of a write, or refuses it. It can refuse a read too. After a
  refusal the func returns, and the call fails with `refused`. So a caller can stop a func by
  refusing a write.
- A read returns at least one byte, or none at the end of the source. Bytes in memory are a source
  of one piece.
- Text of a trusted type comes in pieces, and a piece may end inside a character.
- Each write to a sink of values is one whole, valid value of the element type. The caller reads the
  value only during that write.
- A func does not use its sinks and sources after it returns. If it fails, the caller discards what
  it wrote.
- A func may pass its sinks and sources to a func that it calls.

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
