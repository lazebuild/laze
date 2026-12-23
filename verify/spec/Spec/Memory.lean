/-! `spec/layout.md` Arena. -/

namespace Spec

/-- The bytes of an arena or of a `.laze` file. -/
structure Mem where
  size : Nat
  byte : Nat → UInt8

def Mem.ofArray (a : Array UInt8) : Mem := ⟨a.size, fun i => a[i]?.getD 0⟩

/-- The unsigned integer in the `n` bytes at `off`, little-endian. -/
def Mem.uint (m : Mem) (off : Nat) : Nat → Nat
  | 0 => 0
  | n + 1 => (m.byte off).toNat + 256 * m.uint (off + 1) n

def Mem.bytes (m : Mem) (off n : Nat) : List UInt8 :=
  (List.range n).map fun i => m.byte (off + i)

/-- Bytes 0 to 7 of an arena, where no value starts. -/
def reserved := 8

/-- A size, and the byte length of a list or string, is below this. -/
def maxBytes := 2 ^ 28

def maxArena := 2 ^ 32 - 1

/-- The least multiple of `align` that is at least `n`. -/
def roundUp (n align : Nat) : Nat := (n + align - 1) / align * align

end Spec
