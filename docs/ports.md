# Writing a port

Advice for the author of a library in another language: how to test it, and how to run checks and renders
fast. The specification in `spec/` says what a port must do, and wins where the two disagree.
`json-codec.md` and `cbor-codec.md` are the same kind of guide for the codecs, and `api.md` has the rules
for names, for writing values and for calls.

## Test it

The suites in `conformance/` define a port. They give the results, the violations and their order, and for a
check or a render the steps and bytes that it spends. The README of each suite describes its cases.
Run all of them from the start, and take the list of failures as the work that is left.

The suites can't cover every invalid value. An example of the Rust library writes values, most of them
corrupted, with what Rust answers for each:

```sh
mkdir -p /tmp/values
cargo run --release -p lazebuild --example spec_values -- /tmp/values 200000
```

`lists.json` holds the compiled schemas, and `values.bin` the values, each with the answer of
`Type::validate` and the copy that `Type::copy` makes. The source,
`crates/laze/examples/spec_values.rs`, has the format. A port that reads them should give the same error at
the same offset, and the same copy. The proofs in `verify/` cover the Rust that gives these answers.

## Run a program fast

`spec/program.md` fixes the steps, the bytes, the violations, their order and paths, and where a limit stops
a run. How a port stores its frames and dispatches instructions is its own choice.

A check is code, so a rule on each element of a list is a loop in the machine. This is a list whose
elements have the rule `this < 1000`:

```
list check      each(check 1, index)  checkEnd
element check   rule(6)  checkEnd
rule            load(0)  const(1000)  lt  ret
```

Followed literally, each element runs 7 instructions and pushes and pops 2 frames. Only `lt` is work that
the author of the rule asked for. The rest is dispatch and frames, so make those cheap.

### Read tables once

Decode what an instruction names when the program loads: a check's func, node and element size, and a
rule's func and constants. Keep them in flat arrays, and the code as 32-bit words. The loop then follows an
index and never parses the file.

### Keep the machine's state in registers

One func with a case for each instruction has more live values than a processor has registers, and
compilers then store them at each instruction. In Go it is faster to give each opcode a small func, and to
call it through a static table:

```go
w := m.words[pc]
sp, pc = handlers[uint8(w)](m, w, sp, pc+1)
```

The two values that change most, the top of the stack and the place in the code, pass in registers. The func
that runs, its code and its locals are fields of the machine. A negative `pc` ends the loop.

Give each comparison, and `+`, `-` and `*`, a handler of its own that tries two integers first. One handler for
every binary operator is slower.

### Charge a step in the loop

Every instruction but a check's costs one step, so this test runs more than any other:

```go
if steps >= limit { stop }
steps++
```

A general `pay(n)` guards the sum from overflow and returns a boolean, and a compiler may keep a branch for
each. Look at the compiled loop, and not only at the source.

### Reuse the frame of an element

`each` runs a check in a new frame, then runs again. The frame of the next element returns to the same
place, so a port need not pop one and push another. At `checkEnd`, look at the instruction that the
frame returns to:

```
checkEnd:
  caller = the frame below
  if the instruction at frame.pc is each, and caller has an element left:
    frame.off, frame.step = the next element
    frame.node, frame.program = those of checks[a]
    frame.read = false
    go to the start of the check's func, with the same stack base
  else:
    pop the frame, and go on in the caller, past the each if there was one
```

Set the node and the program again for each element. A `check` of an option's payload or a box's target takes
the frame, so the last element may have changed them. The stack already has room for the slots of the
func.

### Measure

Measure a loop whose rule is small, such as `this < 1000` on each element of a list. It shows the cost of
dispatch and frames more than a page or a large record does. `benchmarks.md` has the workloads that the
libraries share.
