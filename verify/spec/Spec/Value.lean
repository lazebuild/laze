import Spec.Node

/-! `spec/layout.md` Validation and Canonical bytes: which bytes are a value, which value they are,
and the bytes that a copy of it has. -/

namespace Spec

inductive Code
  | outOfBounds | misaligned | overlap | tooLarge | badUtf8 | badBool | badChar | badDiscriminant
  | badFlags | nullBox | unsortedMap | depthLimit
  deriving DecidableEq, Repr

inductive Value
  /-- A number, a `bool`, a `char` or flags, as its bits. -/
  | bits (n : Nat)
  | string (bytes : List UInt8)
  /-- The elements of a list, the entries of a map, or the fields of a record or tuple. -/
  | list (items : List Value)
  | box (target : Value)
  /-- A case of a variant, option, result or enum. -/
  | case (index : Nat) (payload : Option Value)
  deriving Repr, Inhabited

/-- Regions of an arena, each an offset and a size. -/
abbrev Regions := List (Nat × Nat)

/-- A read of a value. Its state is the regions so far. It fails with a code and an offset, and is
`none` if the list of schemas is not well formed. -/
abbrev Read := StateT Regions (ExceptT (Code × Nat) Option)

def fail (code : Code) (off : Nat) : Read α := throw (code, off)

/-- What the list of schemas says, which a well formed one always does. -/
def given (a : Option α) : Read α := fun s => a.map fun a => .ok (a, s)

def maxLevel := 64

def signed (size n : Nat) : Int := if n < 2 ^ (8 * size - 1) then n else n - 2 ^ (8 * size)

/-- The order of two keys of a map. -/
def less (kind : Kind) : Value → Value → Bool
  | .bits a, .bits b => match kind with
    | .s8 => signed 1 a < signed 1 b
    | .s16 => signed 2 a < signed 2 b
    | .s32 => signed 4 a < signed 4 b
    | .s64 => signed 8 a < signed 8 b
    | _ => a < b
  | .string a, .string b => a < b
  | _, _ => false

/-- Whether `key` is greater than the key of the entry before it, the first of `before`. -/
def above (kind : Kind) (key : Value) : List Value → Bool
  | .list [prev, _] :: _ => less kind prev key
  | _ => true

section
variable (l : Schemas) (m : Mem)

/-- Whether two regions share a byte. -/
abbrev shares (a b : Nat × Nat) : Prop := a.1 < b.1 + b.2 ∧ b.1 < a.1 + a.2

/-- Claims the region of `n` bytes at `off`. -/
def region (off n align : Nat) : Read Unit := fun used =>
  if off % align ≠ 0 then fail .misaligned off used
  else if m.size < off + n then fail .outOfBounds off used
  else if n = 0 then some (.ok ((), used))
  else if ((0, reserved) :: used).any (shares (off, n)) then fail .overlap off used
  else some (.ok ((), (off, n) :: used))

/-- The pointer and the length of the string, list or map at `off`, by the size and the alignment of
an element. -/
def items (off size align : Nat) : Read (Nat × Nat) := do
  let (ptr, n) := (m.uint off 4, m.uint (off + 4) 4)
  if maxBytes ≤ n * size then fail .tooLarge off
  region m ptr (n * size) align
  return (ptr, n)

/-- Fails if the region root at `off`, whose node is `n`, reaches past the last level. -/
def deep (n : Node) (off level : Nat) : Read Unit := do
  if maxLevel < level + n.height then fail .depthLimit off

/-- The value of the type `t` at `off`, in a value at `level`. -/
def value (t : Ty) (off level : Nat) : Read Value := do
  let (t, n) ← given (l.data t)
  let part (i : Nat) : Ty := { t with index := i }
  match ← given n.form with
  | .bits size => return .bits (m.uint off size)
  | .bool =>
    let b := m.uint off 1
    if 1 < b then fail .badBool off
    return .bits b
  | .char =>
    let c := m.uint off 4
    if ¬c.isValidChar then fail .badChar off
    return .bits c
  | .flags count =>
    let bits := m.uint off n.size
    if 2 ^ count ≤ bits then fail .badFlags off
    return .bits bits
  | .text =>
    let (ptr, n) ← items m off 1 1
    let bytes := m.bytes ptr n
    if ¬(ByteArray.mk bytes.toArray).validateUTF8 then fail .badUtf8 ptr
    return .string bytes
  | .list i =>
    let e ← given (l.node (part i))
    let (ptr, len) ← items m off e.size e.align
    if 0 < len then deep e ptr (level + 1)
    return .list (← (List.range len).mapM fun k => value (part i) (ptr + k * e.size) (level + 1))
  | .array i len =>
    let e ← given (l.node (part i))
    return .list (← (List.range len).mapM fun k => value (part i) (off + k * e.size) (level + 1))
  | .map i =>
    let e ← given (l.node (part i))
    let .record [k, v] _ := e.shape | given none
    let (ptr, len) ← items m off e.size e.align
    if 0 < len then deep (← given (l.node (part v.type))) (ptr + v.offset) (level + 1)
    let kind := (← given (l.node (part k.type))).kind
    let entry (before : List Value) (i : Nat) : Read (List Value) := do
      let off := ptr + i * e.size
      let key ← value (part k.type) off (level + 1)
      if ¬above kind key before then fail .unsortedMap off
      return .list [key, ← value (part v.type) (off + v.offset) (level + 1)] :: before
    return .list (← (List.range len).foldlM entry []).reverse
  | .box i =>
    let ptr := m.uint off 4
    if ptr = 0 then fail .nullBox off
    let e ← given (l.node (part i))
    region m ptr e.size e.align
    deep e ptr level
    return .box (← value (part i) ptr level)
  | .fields fields =>
    return .list (← fields.mapM fun f => value (part f.type) (off + f.offset) (level + 1))
  | .cases payloads size add =>
    let c := m.uint off size
    let some payload := payloads[c]? | fail .badDiscriminant off
    let some i := payload | return .case c none
    deep (← given (l.node (part i))) (off + n.align) (level + add)
    return .case c (some (← value (part i) (off + n.align) (level + add)))
partial_fixpoint

/-- The value of the type `t` at `off` of an arena. -/
def arena (t : Ty) (off : Nat) : Read Value := do
  if m.size < reserved ∨ maxArena < m.size then fail .outOfBounds 0
  let n ← given (l.node t)
  region m off n.size n.align
  deep n off 0
  value l m t off 0

/-- What validation gives for the bytes at `off`: the value and its regions, or a code and an
offset. -/
def validate (t : Ty) (off : Nat) : Option (Except (Code × Nat) (Value × Regions)) :=
  arena l m t off []

end

/-! ## Canonical bytes -/

/-- A write of a value. Its state is the arena. It is `none` if the value is not of the type. -/
abbrev Write := StateT (Array UInt8) Option

/-- Allocates `n` zero bytes. -/
def alloc (n align : Nat) : Write Nat := do
  let off := roundUp (← get).size align
  modify fun a => a ++ Array.replicate (off + n - a.size) 0
  return off

def store (off : Nat) : List UInt8 → Write Unit
  | [] => return
  | b :: rest => do
    modify fun a => a.set! off b
    store (off + 1) rest

/-- The `n` low bytes of `x`, little-endian. -/
def littleEndian : (n x : Nat) → List UInt8
  | 0, _ => []
  | n + 1, x => .ofNat x :: littleEndian n (x / 256)

def put (off n x : Nat) : Write Unit := store off (littleEndian n x)

/-- Writes the pointer and the length of a string, list or map of `n` elements at `off`, and gives
the offset of the elements. -/
def putItems (off n size align : Nat) : Write Nat := do
  let ptr ← if n = 0 then pure align else alloc (n * size) align
  put off 4 ptr
  put (off + 4) 4 n
  return ptr

/-- Writes `v`, of the type `t`, at `off`, and what its pointers lead to after the arena's last
region. -/
def write (l : Schemas) (t : Ty) (v : Value) (off : Nat) : Write Unit := do
  let (t, n) ← l.data t
  let part (i : Nat) : Ty := { t with index := i }
  let elements (i size : Nat) (vs : List Value) (off : Nat) : Write Unit :=
    ((List.range vs.length).zip vs).forM fun (k, v) => write l (part i) v (off + k * size)
  match ← n.form, v with
  | .bits _, .bits x | .bool, .bits x | .char, .bits x | .flags _, .bits x => put off n.size x
  | .text, .string bytes =>
    store (← putItems off bytes.length 1 1) bytes
  | .list i, .list vs | .map i, .list vs =>
    let e ← l.node (part i)
    elements i e.size vs (← putItems off vs.length e.size e.align)
  | .array i _, .list vs =>
    let e ← l.node (part i)
    elements i e.size vs off
  | .box i, .box v =>
    let e ← l.node (part i)
    let ptr ← alloc e.size e.align
    put off 4 ptr
    write l (part i) v ptr
  | .fields fields, .list vs =>
    (fields.zip vs).forM fun (f, v) => write l (part f.type) v (off + f.offset)
  | .cases payloads size _, .case c payload =>
    put off size c
    match payloads[c]?, payload with
    | some (some i), some v => write l (part i) v (off + n.align)
    | some none, none => return
    | _, _ => failure
  | _, _ => failure
partial_fixpoint

/-- The arena after a copy of `v` into the arena `before`, and the offset of the copy. -/
def copy (l : Schemas) (t : Ty) (v : Value) (before : Array UInt8) : Option (Nat × Array UInt8) :=
  (do let n ← l.node t
      let off ← alloc n.size n.align
      write l t v off
      return off : Write Nat) before

end Spec
