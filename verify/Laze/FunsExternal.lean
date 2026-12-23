module
public import Aeneas
public import Laze.Types
@[expose] public section
open Aeneas Aeneas.Std Result laze

/-! The functions of the Rust standard library that Aeneas does not have, each as its documentation
describes it. The proofs trust these definitions. -/

@[rust_fun "core::char::methods::{char}::from_u32"]
def core.char.methods.Char.from_u32 (x : U32) : Result (Option Char) :=
  ok (if x.val.isValidChar then some (Char.ofNat x.val) else none)

@[rust_fun "core::clone::impls::{core::clone::Clone<char>}::clone"]
def Char.Insts.CoreCloneClone.clone (x : Char) : Result Char := ok x

@[rust_fun "core::num::{u32}::saturating_mul"]
def core.num.U32.saturating_mul (x y : U32) : Result U32 :=
  ok (if h : x.val * y.val ≤ U32.max then UScalar.ofNatCore (x.val * y.val) (by scalar_tac) else core.num.U32.MAX)

@[rust_fun "core::str::error::{core::fmt::Debug<core::str::error::Utf8Error>}::fmt"]
def core.str.error.Utf8Error.Insts.CoreFmtDebug.fmt (_ : core.str.error.Utf8Error) (f : core.fmt.Formatter) :
    Result (core.result.Result Unit core.fmt.Error × core.fmt.Formatter) := ok (.Ok (), f)

@[rust_fun
  "core::marker::{core::clone::Clone<core::marker::PhantomData<@T>>}::clone"]
def core.marker.PhantomData.Insts.CoreCloneClone.clone {T : Type _} (x : core.marker.PhantomData T) :
    Result (core.marker.PhantomData T) := ok x

@[rust_fun
  "core::ops::range::{core::ops::range::RangeBounds<core::ops::range::RangeTo<@T>, @T>}::end_bound"]
def core.ops.range.RangeTo.Insts.CoreOpsRangeRangeBounds.end_bound {T : Type _}
    (r : core.ops.range.RangeTo T) : Result (core.ops.range.Bound T) := ok (.Excluded r.end)

@[rust_fun
  "core::ops::range::{core::ops::range::RangeBounds<core::ops::range::RangeTo<@T>, @T>}::start_bound"]
def core.ops.range.RangeTo.Insts.CoreOpsRangeRangeBounds.start_bound {T : Type _}
    (_ : core.ops.range.RangeTo T) : Result (core.ops.range.Bound T) := ok .Unbounded

@[rust_fun
  "core::ops::range::{core::ops::range::RangeBounds<core::ops::range::Range<@T>, @T>}::end_bound"]
def core.ops.range.Range.Insts.CoreOpsRangeRangeBounds.end_bound {T : Type _}
    (r : core.ops.range.Range T) : Result (core.ops.range.Bound T) := ok (.Excluded r.end)

@[rust_fun
  "core::ops::range::{core::ops::range::RangeBounds<core::ops::range::Range<@T>, @T>}::start_bound"]
def core.ops.range.Range.Insts.CoreOpsRangeRangeBounds.start_bound {T : Type _}
    (r : core.ops.range.Range T) : Result (core.ops.range.Bound T) := ok (.Included r.start)

@[rust_fun "core::result::{core::result::Result<@T, @E>}::is_err"]
def core.result.Result.is_err {T : Type _} {E : Type _} : core.result.Result T E → Result Bool
  | .Ok _ => ok false
  | .Err _ => ok true

@[rust_fun "core::slice::ascii::{[u8]}::is_ascii"]
def core.slice.ascii.SliceU8.is_ascii (s : Slice U8) : Result Bool :=
  ok (s.val.all fun b => b.val < 128)

/-- The order of the first two elements that differ, or that of the lengths. -/
def List.lexicographic {T : Type _} (cmp : T → T → Result Ordering) : List T → List T → Result Ordering
  | [], [] => ok .eq
  | [], _ :: _ => ok .lt
  | _ :: _, [] => ok .gt
  | x :: xs, y :: ys => do
    let o ← cmp x y
    if o = .eq then List.lexicographic cmp xs ys else ok o

@[rust_fun "core::slice::cmp::{core::cmp::Ord<[@T]>}::cmp"]
def Slice.Insts.CoreCmpOrd.cmp {T : Type _} (cmpOrdInst : core.cmp.Ord T) (a b : Slice T) :
    Result Ordering := List.lexicographic cmpOrdInst.cmp a.val b.val

@[rust_fun "core::slice::{[@T]}::first_chunk"]
def core.slice.Slice.first_chunk {T : Type _} (N : Usize) (s : Slice T) : Result (Option (Array T N)) :=
  ok (if h : N.val ≤ s.val.length then some (Array.from (s.val.take N.val) (by simp [h])) else none)

/-- The first index of a range that starts with this bound. -/
def laze.core.ops.range.Bound.first : core.ops.range.Bound Usize → Nat
  | .Included i => i.val
  | .Excluded i => i.val + 1
  | .Unbounded => 0

/-- The index after the last one of a range of `len` elements that ends with this bound. -/
def laze.core.ops.range.Bound.last (len : Nat) : core.ops.range.Bound Usize → Nat
  | .Included i => i.val + 1
  | .Excluded i => i.val
  | .Unbounded => len

@[rust_fun "core::slice::{[@T]}::copy_within"]
def core.slice.Slice.copy_within {T : Type _} {R : Type _}
    (opsrangeRangeBoundsRUsizeInst : core.ops.range.RangeBounds R Usize)
    (_ : core.marker.Copy T) (s : Slice T) (src : R) (dest : Usize) : Result (Slice T) := do
  let start ← opsrangeRangeBoundsRUsizeInst.start_bound src
  let stop ← opsrangeRangeBoundsRUsizeInst.end_bound src
  let (first, last) := (start.first, stop.last s.val.length)
  if first ≤ last ∧ last ≤ s.val.length ∧ dest.val + (last - first) ≤ s.val.length then
    ok (.from (s.val.setSlice! dest.val (s.val.slice first last)) (by simp))
  else fail .panic

@[rust_fun "core::str::{str}::as_bytes"]
def core.str.Str.as_bytes (s : Str) : Result (Slice U8) := ok s

@[rust_fun "core::str::converts::from_utf8"]
def core.str.converts.from_utf8 (s : Slice U8) : Result (core.result.Result Str core.str.error.Utf8Error) :=
  ok (if (ByteArray.mk (s.val.map fun b => UInt8.ofNat b.val).toArray).validateUTF8 then .Ok s else .Err ())

/-- Whether there is no memory for `n` more elements. Nothing is known of it. -/
opaque alloc.vec.Vec.exhausted {T : Type _} (v : alloc.vec.Vec T) (n : Usize) : Bool

@[rust_fun "alloc::vec::{alloc::vec::Vec<@T>}::try_reserve_exact"]
def alloc.vec.Vec.try_reserve_exact {T : Type _} (_ : Type _) (v : alloc.vec.Vec T) (n : Usize) :
    Result ((core.result.Result Unit alloc.collections.TryReserveError) × (alloc.vec.Vec T)) :=
  ok (if alloc.vec.Vec.exhausted v n then .Err () else .Ok (), v)
