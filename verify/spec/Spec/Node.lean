import Spec.Memory

/-! The nodes of a list of schemas, as `spec/layout.json` declares them, and `spec/layout.md` Kinds
and Nodes: what each node is, given its kind and its parts. -/

namespace Spec

/-- `layout.json#nodeKind`, in order. -/
inductive Kind
  | bool | s8 | u8 | s16 | u16 | s32 | u32 | s64 | u64 | f32 | f64 | char | string | list | record
  | tuple | variant | enum | option | result | map | flags | box | rule | trusted | sink | source
  | interface | world
  deriving DecidableEq, Repr, Inhabited

/-- A type of a list: the place of its schema, and the index of its node. -/
structure Ty where
  place : Nat
  index : Nat
  deriving DecidableEq, Repr

structure Field where
  offset : Nat
  type : Nat
  deriving DecidableEq, Repr

structure Check where
  offset : Nat
  type : Nat
  levels : Nat
  kind : Kind
  deriving DecidableEq, Repr

inductive Base
  | alias (type : Nat)
  | refines (type : Nat)
  | import (source decl : Nat)
  deriving DecidableEq, Repr

inductive Shape
  | leaf
  | labels (count : Nat)
  | elem (type len : Nat)
  | record (fields : List Field) (checks : List Check)
  | variant (cases : List (Option Nat)) (discSize : Nat)
  | base (b : Base)
  deriving DecidableEq, Repr

/-- `layout.json#node`, without `expr` and `json`, which say nothing of a value's bytes. -/
structure Node where
  kind : Kind
  plain : Bool
  height : Nat
  align : Nat
  size : Nat
  shape : Shape
  deriving DecidableEq, Repr

structure Schema where
  nodes : Array Node
  /-- The place in the list of the schema that each `$use` entry names. -/
  imports : Array Nat

abbrev Schemas := Array Schema

def Schemas.node (l : Schemas) (t : Ty) : Option Node := do (← l[t.place]?).nodes[t.index]?

/-- The type that the reference `t` names. -/
def Schemas.target (l : Schemas) (t : Ty) : Base → Option Ty
  | .alias i | .refines i => some { t with index := i }
  | .import source decl => do some ⟨← (← l[t.place]?).imports[source]?, decl⟩

/-- The most nodes that a deref reads. It crosses at most 64 imports and 64 refinements, and a plain
alias may lead to each of them and to the data node. -/
def maxDeref := 2 * (64 + 64) + 2

/-- The type at the end of the references of `t`, and its node, which is a data node. -/
def Schemas.data (l : Schemas) (t : Ty) (left := maxDeref) : Option (Ty × Node) :=
  match left with
  | 0 => none
  | left + 1 => do
    let n ← l.node t
    match n.shape with
    | .base b => l.data (← l.target t b) left
    | _ => some (t, n)

/-! ## Kinds -/

/-- The size of a kind whose values are their bits. Its alignment is the same. -/
def Kind.bits : Kind → Option Nat
  | .bool | .s8 | .u8 => some 1
  | .s16 | .u16 => some 2
  | .s32 | .u32 | .f32 | .char => some 4
  | .s64 | .u64 | .f64 => some 8
  | _ => none

/-- Whether a kind is of a type that has values. -/
def Kind.hasValues : Kind → Bool
  | .rule | .sink | .source | .interface | .world => false
  | _ => true

def Kind.isKey : Kind → Bool
  | .bool | .s8 | .u8 | .s16 | .u16 | .s32 | .u32 | .s64 | .u64 | .char | .string => true
  | _ => false

/-- The inline part of a value, by the table of Kinds. A number is the index of a node. -/
inductive Form
  /-- The value itself, of `size` bytes. -/
  | bits (size : Nat)
  | bool
  | char
  | flags (count : Nat)
  /-- The pointer and the length of UTF-8 text. -/
  | text
  | list (elem : Nat)
  /-- `len` elements, inline. -/
  | array (elem len : Nat)
  /-- A list of entries. -/
  | map (entry : Nat)
  | box (target : Nat)
  /-- The fields of a record or tuple. -/
  | fields (fields : List Field)
  /-- A discriminant of `size` bytes, then the payload of its case. `level` is 1 for a kind that
  adds a level. -/
  | cases (payloads : List (Option Nat)) (size level : Nat)
  deriving DecidableEq, Repr

/-- The form of a data node's values. None for a kind without values. -/
def Node.form (n : Node) : Option Form :=
  match n.shape with
  | .leaf => match n.kind with
    | .bool => some .bool
    | .char => some .char
    | .string | .trusted => some .text
    | kind => kind.bits.map .bits
  | .labels count => match n.kind with
    | .enum => some (.cases (.replicate count none) n.size 0)
    | .flags => some (.flags count)
    | _ => none
  | .elem i len => match n.kind with
    | .list => some (if len = 0 then .list i else .array i len)
    | .map => some (.map i)
    | .box => some (.box i)
    | .option => some (.cases [none, some i] 1 0)
    | _ => none
  | .record fields _ => some (.fields fields)
  | .variant cases size => some (.cases cases size 1)
  | .base _ => none

def discSize (cases : Nat) : Nat := if cases ≤ 2 ^ 8 then 1 else if cases ≤ 2 ^ 16 then 2 else 4

def flagsSize (flags : Nat) : Nat := if flags ≤ 8 then 1 else if flags ≤ 16 then 2 else 4

def largest (f : Node → Nat) (parts : List Node) (least : Nat) : Nat := parts.foldl (max · <| f ·) least

/-- The offset of each part of a record, the first of which is at or after `start`, and the end of
the last one. -/
def offsets (start : Nat) : List Node → List Nat × Nat
  | [] => ([], start)
  | n :: rest =>
    let off := roundUp start n.align
    let (offs, last) := offsets (off + n.size) rest
    (off :: offs, last)

/-- The most `checks` of a record that take the place of its entry in another's. -/
def maxInline := 16

/-- The end of the aliases and refinements of `t`: a data node or an import stub. -/
def Schemas.stub (l : Schemas) (t : Ty) (left := maxDeref) : Option (Nat × Node) :=
  match left with
  | 0 => none
  | left + 1 => do
    let n ← l.node t
    match n.shape with
    | .base (.alias i) | .base (.refines i) => l.stub { t with index := i } left
    | _ => some (t.index, n)

/-- The entries of `checks` for the field `f`. -/
def Schemas.checks (l : Schemas) (place : Nat) (f : Field) : Option (List Check) := do
  let (type, n) ← l.stub ⟨place, f.type⟩
  if n.plain then return []
  if let .record _ checks := n.shape then
    if checks.length ≤ maxInline then
      return checks.map fun c => { c with offset := f.offset + c.offset, levels := c.levels + 1 }
  return [⟨f.offset, type, 0, n.kind⟩]

/-- The data node with cases of these payloads. -/
def ofCases (kind : Kind) (height : Nat) (cases : Nat) (payloads : List Node) (shape : Shape) : Node :=
  let align := largest (·.align) payloads (discSize cases)
  { kind, height, align, shape, plain := false
    size := roundUp (align + largest (·.size) payloads 0) align }

/-- The node of a part of a type, which must have values. -/
def Schemas.part (l : Schemas) (place i : Nat) : Option Node := do
  let n ← l.node ⟨place, i⟩
  guard n.kind.hasValues
  return n

/-- The node that a compiler makes for `n`, from its kind and the types in its shape. None if there
is no such type. -/
def Schemas.build (l : Schemas) (place : Nat) (n : Node) : Option Node := do
  let part := l.part place
  match n.kind, n.shape with
  | _, .base b =>
    let (_, d) ← l.data (← l.target ⟨place, 0⟩ b) (maxDeref - 1)
    return { d with shape := n.shape }
  | .string, .leaf | .trusted, .leaf => return ⟨n.kind, false, 0, 4, 8, .leaf⟩
  | .rule, .leaf | .interface, .leaf | .world, .leaf => return ⟨n.kind, false, 0, 1, 0, .leaf⟩
  | .sink, .elem i _ | .source, .elem i _ =>
    let _ ← part i
    return ⟨n.kind, false, 0, 1, 0, .elem i 0⟩
  | .list, .elem i 0 =>
    let _ ← part i
    return ⟨.list, false, 1, 4, 8, .elem i 0⟩
  | .list, .elem i len =>
    let e ← part i
    return ⟨.list, e.plain, e.height + 1, e.align, len * e.size, .elem i len⟩
  | .map, .elem i _ =>
    let { kind := .tuple, shape := .record [k, _] _, .. } ← part i | none
    guard (← part k.type).kind.isKey
    return ⟨.map, false, 1, 4, 8, .elem i 0⟩
  | .box, .elem i _ =>
    let _ ← part i
    return ⟨.box, false, 0, 4, 4, .elem i 0⟩
  | .option, .elem i _ => return ofCases .option 0 2 [← part i] (.elem i 0)
  | .record, .record fields _ | .tuple, .record fields _ =>
    guard (fields ≠ [])
    let parts ← fields.mapM (part ·.type)
    let (offs, last) := offsets 0 parts
    let fields := List.zipWith (fun f off => { f with offset := off }) fields offs
    let checks := (← fields.mapM (l.checks place)).flatten
    let align := largest (·.align) parts 1
    return ⟨n.kind, checks = [], largest (·.height) parts 0 + 1, align, roundUp last align, .record fields checks⟩
  | .variant, .variant cases _ | .result, .variant cases _ =>
    guard (cases ≠ [] ∧ (n.kind = .result → cases.length = 2))
    let payloads ← (cases.filterMap id).mapM part
    return ofCases n.kind 1 cases.length payloads (.variant cases (discSize cases.length))
  | .enum, .labels count =>
    guard (0 < count)
    return ⟨.enum, false, 0, discSize count, discSize count, .labels count⟩
  | .flags, .labels count =>
    guard (0 < count ∧ count ≤ 32)
    return ⟨.flags, false, 1, flagsSize count, flagsSize count, .labels count⟩
  | kind, .leaf =>
    let size ← kind.bits
    return ⟨kind, kind ≠ .bool ∧ kind ≠ .char, 0, size, size, .leaf⟩
  | _, _ => none

/-- What a proof about a list of schemas takes as given. -/
structure Schemas.WellFormed (l : Schemas) : Prop where
  /-- Each node is the one that a compiler makes. -/
  nodes : ∀ (p : Nat) (h : p < l.size), ∀ n ∈ l[p].nodes, l.build p n = some n
  sizes : ∀ (p : Nat) (h : p < l.size), ∀ n ∈ l[p].nodes, n.size < maxBytes

instance (l : Schemas) : Decidable l.WellFormed :=
  decidable_of_iff (_ ∧ _) ⟨fun ⟨a, b⟩ => ⟨a, b⟩, fun ⟨a, b⟩ => ⟨a, b⟩⟩

end Spec
