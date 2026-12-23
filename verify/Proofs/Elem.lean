import Proofs.Arena
import Proofs.Nodes

/-! What the views compute: the sizes of their parts, and where an element of a list is. -/

open Aeneas Aeneas.Std Result

namespace laze

theorem max_eq (a b : U32) : ∃ r, view.read.max a b = ok r ∧ r.val = max a.val b.val := by
  rw [view.read.max]
  by_cases h : a > b
  · have : b.val < a.val := h
    exact ⟨a, ite_eq_left h, by omega⟩
  · have : ¬b.val < a.val := h
    exact ⟨b, ite_eq_right h, by omega⟩

theorem align_to_eq {n a : U32} (ha : ∃ k, a.val = 2 ^ k) (h : n.val + a.val ≤ U32.max) :
    ∃ r, view.read.align_to n a = ok r ∧ r.val = Spec.roundUp n.val a.val := by
  obtain ⟨k, ha⟩ := ha
  have pos : 1 ≤ a.val := ha ▸ Nat.one_le_two_pow
  obtain ⟨x, ex, hx⟩ := ok_of_spec (U32.add_spec (x := n) (y := a) h)
  obtain ⟨y, ey, hy, -⟩ := ok_of_spec (U32.sub_spec (x := x) (y := 1#u32) (by show 1 ≤ x.val; omega))
  obtain ⟨z, ez, hz, -⟩ := ok_of_spec (U32.sub_spec (x := a) (y := 1#u32) pos)
  have hy : y.val = n.val + a.val - 1 := by rw [hy, hx]; rfl
  have hz : z.val = 2 ^ k - 1 := by rw [hz, ha]; rfl
  refine ⟨y &&& ~~~z, by rw [view.read.align_to, ex, bind_ok, ey, bind_ok, ez, bind_ok, lift, bind_ok], ?_⟩
  rw [Spec.roundUp, ← hy, ha, ← Nat.shiftRight_eq_div_pow, ← Nat.shiftLeft_eq]
  apply Nat.eq_of_testBit_eq
  intro i
  have hyb : y.val < 2 ^ 32 := y.hBounds
  show (y.bv &&& ~~~z.bv).toNat.testBit i = _
  have hz' : z.bv.toNat = 2 ^ k - 1 := hz
  rw [Nat.testBit_shiftLeft, Nat.testBit_shiftRight, BitVec.testBit_toNat, BitVec.getLsbD_and, BitVec.getLsbD_not, ← BitVec.testBit_toNat,
    ← BitVec.testBit_toNat, hz', Nat.testBit_two_pow_sub_one]
  show (y.val.testBit i && _) = _
  by_cases h : k ≤ i
  · rw [show k + (i - k) = i by omega]
    by_cases hi : i < 32
    · simp [h, hi, show ¬i < k by omega]
    · simp [h, hi, Nat.testBit_lt_two_pow (Nat.lt_of_lt_of_le hyb (Nat.pow_le_pow_right (by decide) (by omega : 32 ≤ i)))]
  · simp [h, show i < k by omega]

/-- Element `i` of a list is `i` sizes after its pointer. -/
theorem list_get {T : Type} {E : view.read.Elem T} {w : view.read.View} {ptr len size i : U32} (ep : view.read.View.u32 w 0#u32 = ok ptr)
    (en : view.read.View.u32 w 4#u32 = ok len) (es : E.SIZE = ok size) (hi : i.val < len.val) (h : ptr.val + i.val * size.val ≤ U32.max) :
    ∃ off : U32, off.val = ptr.val + i.val * size.val ∧ view.read.List.get E (w, ()) i = E.of { w with off } := by
  obtain ⟨a, ea, ha⟩ := ok_of_spec (U64.mul_spec (x := UScalar.cast .U64 i) (y := UScalar.cast .U64 size)
    (by rw [U32.cast_U64_val_eq, U32.cast_U64_val_eq]; scalar_tac))
  obtain ⟨b, eb, hb⟩ := ok_of_spec (U64.add_spec (x := UScalar.cast .U64 ptr) (y := a)
    (by rw [ha, U32.cast_U64_val_eq, U32.cast_U64_val_eq, U32.cast_U64_val_eq]; scalar_tac))
  rw [ha, U32.cast_U64_val_eq, U32.cast_U64_val_eq, U32.cast_U64_val_eq] at hb
  have max : (UScalar.cast .U64 core.num.U32.MAX).val = U32.max := by rw [U32.cast_U64_val_eq]; simp [U32.max, U32.rMax, U32.numBits]
  have min : (core.cmp.impls.OrdU64.min b (UScalar.cast .U64 core.num.U32.MAX)).val = b.val := by
    rw [core.cmp.impls.OrdU64.min_val]; omega
  refine ⟨UScalar.cast .U32 (core.cmp.impls.OrdU64.min b (UScalar.cast .U64 core.num.U32.MAX)), by rw [u32_of_u64 (by omega), min, hb], ?_⟩
  show Std.bind (view.read.List.len E (w, ())) _ = _
  rw [show view.read.List.len E (w, ()) = ok len from en, bind_ok, massert, ite_eq_left (show i < len from hi), bind_ok, ep, bind_ok,
    lift, bind_ok, lift, bind_ok, es, bind_ok, lift, bind_ok, ea, bind_ok, eb, bind_ok, lift, bind_ok, lift, bind_ok, lift, bind_ok]

end laze
