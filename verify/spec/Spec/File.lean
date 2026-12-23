import Spec.Node

/-! Reads the nodes of a compiled schema from its `.laze` file. The offsets are those that
`spec/layout.md` Kinds gives for the records of `spec/layout.json`. -/

namespace Spec

def Mem.list (m : Mem) (off size : Nat) (elem : Nat → Option α) : Option (List α) :=
  let ptr := m.uint off 4
  (List.range (m.uint (off + 4) 4)).mapM fun i => elem (ptr + i * size)

def kinds : List Kind :=
  [.bool, .s8, .u8, .s16, .u16, .s32, .u32, .s64, .u64, .f32, .f64, .char, .string, .list, .record,
   .tuple, .variant, .enum, .option, .result, .map, .flags, .box, .rule, .trusted, .sink, .source,
   .interface, .world]

def Mem.kind (m : Mem) (off : Nat) : Option Kind := kinds[m.uint off 1]?

def Mem.shape (m : Mem) (off : Nat) : Option Shape :=
  let u32 i := m.uint (off + 4 + i) 4
  match m.uint off 1 with
  | 0 => some .leaf
  | 1 => some (.labels (u32 0))
  | 2 => some (.elem (u32 0) (u32 4))
  | 3 => do
    let fields ← m.list (off + 4) 8 fun f => some ⟨m.uint f 4, m.uint (f + 4) 4⟩
    let checks ← m.list (off + 12) 12 fun c =>
      do some ⟨m.uint c 4, m.uint (c + 4) 4, m.uint (c + 8) 1, ← m.kind (c + 9)⟩
    some (.record fields checks)
  | 4 => do
    let cases ← m.list (off + 4) 8 fun c =>
      some (if m.uint c 1 = 0 then none else some (m.uint (c + 4) 4))
    some (.variant cases (m.uint (off + 12) 1))
  | 5 => match m.uint (off + 4) 1 with
    | 0 => some (.base (.alias (u32 4)))
    | 1 => some (.base (.refines (u32 4)))
    | 2 => some (.base (.import (u32 4) (u32 8)))
    | _ => none
  | _ => none

def Mem.node (m : Mem) (off : Nat) : Option Node := do
  some { kind := ← m.kind off
         plain := m.uint (off + 1) 1 ≠ 0
         height := m.uint (off + 2) 1
         align := m.uint (off + 3) 1
         size := m.uint (off + 4) 4
         shape := ← m.shape (off + 12) }

/-- The `types` of the layout in a compiled schema's file. -/
def Mem.nodes (file : Mem) : Option (List Node) :=
  file.list (file.uint 12 4 + 8) 40 file.node

end Spec
