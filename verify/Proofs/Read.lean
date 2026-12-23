import Laze.Funs
import Spec.File
import Spec.Total

/-! Reads of a slice through a `View`, against those of the spec's `Mem`. Each is an equation that
says what the read returns, so that it can be rewritten. -/

open Aeneas Aeneas.Std Result

namespace laze

/-- The bytes of a Rust slice. -/
def mem (s : Slice U8) : Spec.Mem := ⟨s.length, fun i => .ofNat s.val[i]!.val⟩

theorem ok_of_spec {x : Result α} {p : α → Prop} (h : x ⦃ p ⦄) : ∃ y, x = ok y ∧ p y := by
  cases x with
  | ret y => exact ⟨y, rfl, (WP.spec_ok y).1 h⟩
  | vis e k => exact ((WP.spec_vis e k).1 h).elim
  | div => exact (WP.spec_div.1 h).elim

/-! ## Casts -/

@[simp] theorem u64_of_usize (x : Usize) : (UScalar.cast .U64 x).val = x.val := by
  rw [UScalar.cast_val_eq]
  refine Nat.mod_eq_of_lt (Nat.lt_of_lt_of_le x.hBounds (Nat.pow_le_pow_right (by omega) ?_))
  rcases System.Platform.numBits_eq with h | h <;> simp [UScalarTy.numBits, h]

theorem u32_max_le : U32.max ≤ Usize.max := by scalar_tac

/-! ## Bytes -/

@[simp] theorem mem_size (s : Slice U8) : (mem s).size = s.length := rfl

@[simp] theorem mem_byte (s : Slice U8) (i : Nat) : ((mem s).byte i).toNat = s.val[i]!.val := by
  simp only [mem, UInt8.toNat_ofNat']
  exact Nat.mod_eq_of_lt (by scalar_tac)

theorem uint_one (s : Slice U8) (i : Nat) : (mem s).uint i 1 = s.val[i]!.val := by simp [Spec.Mem.uint]

/-- The number with these bytes, little-endian. -/
def little : List U8 → Nat
  | [] => 0
  | b :: bs => b.val + 256 * little bs

theorem little_slice (s : Slice U8) (i n : Nat) (h : i + n ≤ s.length) :
    little ((s.val.drop i).take n) = (mem s).uint i n := by
  induction n generalizing i with
  | zero => simp [little, Spec.Mem.uint]
  | succ n ih =>
    have hi : i < s.val.length := by simp only [Slice.length] at h; omega
    rw [List.drop_eq_getElem_cons hi, List.take_succ_cons, little, ih (i + 1) (by omega), Spec.Mem.uint,
      mem_byte, getElem!_pos s.val i hi]

theorem fromLEBytes_toNat (bs : List Byte) :
    (BitVec.fromLEBytes bs).toNat = bs.foldr (fun b n => b.toNat + 256 * n) 0 := by
  induction bs with
  | nil => rfl
  | cons b bs ih =>
    have hb : b.toNat < 2 ^ 8 := b.isLt
    have hn := (BitVec.fromLEBytes bs).isLt
    rw [List.foldr_cons, ← ih, BitVec.fromLEBytes, BitVec.toNat_or, BitVec.toNat_shiftLeft, BitVec.toNat_setWidth,
      BitVec.toNat_setWidth, List.length_cons, Nat.mul_succ, Nat.pow_add] at *
    rw [Nat.mod_eq_of_lt (b := 2 ^ (8 * bs.length) * 2 ^ 8) (by nlinarith [Nat.one_le_two_pow (n := 8 * bs.length)]),
      Nat.mod_eq_of_lt (a := BitVec.toNat _) (by omega), Nat.shiftLeft_eq, Nat.mod_eq_of_lt (by omega),
      Nat.or_comm, ← Nat.shiftLeft_eq, ← Nat.shiftLeft_add_eq_or_of_lt hb, Nat.shiftLeft_eq]
    omega

theorem little_eq (bs : List U8) : (BitVec.fromLEBytes (bs.map U8.bv)).toNat = little bs := by
  rw [fromLEBytes_toNat]
  induction bs with
  | nil => rfl
  | cons b bs ih => rw [List.map_cons, List.foldr_cons, ih]; rfl

/-! ## Reads of a `View` -/

/-- The integers at `i`. -/
def u32At (s : Slice U8) (i : Nat) : U32 := ⟨.ofNat _ ((mem s).uint i 4)⟩
def u16At (s : Slice U8) (i : Nat) : U16 := ⟨.ofNat _ ((mem s).uint i 2)⟩
def u64At (s : Slice U8) (i : Nat) : U64 := ⟨.ofNat _ ((mem s).uint i 8)⟩

@[simp] theorem u32At_val (s : Slice U8) (i : Nat) : (u32At s i).val = (mem s).uint i 4 :=
  Nat.mod_eq_of_lt Spec.uint_lt

@[simp] theorem u16At_val (s : Slice U8) (i : Nat) : (u16At s i).val = (mem s).uint i 2 :=
  Nat.mod_eq_of_lt Spec.uint_lt

@[simp] theorem u64At_val (s : Slice U8) (i : Nat) : (u64At s i).val = (mem s).uint i 8 :=
  Nat.mod_eq_of_lt Spec.uint_lt

theorem index_at {b : Slice U8} {i : Usize} (h : i.val < b.length) : Slice.index_usize b i = ok b.val[i.val]! := by
  obtain ⟨x, e, hx⟩ := ok_of_spec (Slice.index_usize_spec b i h)
  rw [e, hx, getElem!_pos b.val i.val h]

/-- The first `N` bytes from `i` on. -/
theorem chunk_eq (N : Usize) {b : Slice U8} {i : Usize} (h : i.val + N.val ≤ b.length) :
    ∃ s t a, core.slice.Slice.split_at b i = ok (s, t) ∧ core.slice.Slice.first_chunk N t = ok (some a) ∧
      a.val = (b.val.drop i.val).take N.val := by
  obtain ⟨⟨s, t⟩, e, -, -, -, ht⟩ := ok_of_spec (core.slice.Slice.split_at.spec b i (by show i.val ≤ _; omega))
  have hl : N.val ≤ t.val.length := by rw [ht, List.length_drop]; exact Nat.le_sub_of_add_le' h
  exact ⟨s, t, _, e, by rw [core.slice.Slice.first_chunk, dite_eq_left hl], by rw [Array.from_val, ht]⟩

theorem u32_at {b : Slice U8} {i : Usize} (h : i.val + 4 ≤ b.length) : linked.u32_at b i = ok (u32At b i.val) := by
  obtain ⟨s, t, a, e, e', ha⟩ := chunk_eq 4#usize (b := b) (i := i) (by simpa using h)
  rw [linked.u32_at, e, bind_ok]
  show Std.bind (core.slice.Slice.first_chunk 4#usize t) _ = _
  rw [e', bind_ok]
  show Std.bind (ok a) _ = _
  rw [bind_ok]
  congr 1
  apply UScalar.eq_of_val_eq
  rw [u32At_val, ← little_slice _ _ _ h, core.num.U32.from_le_bytes, UScalar.val, BitVec.toNat_cast, little_eq, ha]
  rfl

namespace view.read.View

theorem index_eq (v : view.read.View) (n : U32) (h : v.off.val + n.val ≤ Usize.max) :
    ∃ i, view.read.View.index v n = ok i ∧ i.val = v.off.val + n.val := by
  have e : (core.num.Usize.saturating_add (UScalar.cast .Usize v.off) (UScalar.cast .Usize n)).val =
      v.off.val + n.val := by
    simp only [core.num.Usize.saturating_add, UScalar.saturating_add, U32.cast_Usize_val_eq]
    rw [UScalar.val, BitVec.toNat_ofNat, Nat.min_eq_right (UScalar.max_USize_eq ▸ h)]
    exact Nat.mod_eq_of_lt (by scalar_tac)
  exact ⟨_, by simp only [view.read.View.index, lift, bind_ok], e⟩

theorem u8_eq (v : view.read.View) (n : U32) (h : v.off.val + n.val < v.mem.length) :
    view.read.View.u8 v n = ok v.mem.val[v.off.val + n.val]! := by
  obtain ⟨i, e, hi⟩ := index_eq v n (by have := v.mem.length_ineq; simp only [Slice.length] at h; omega)
  obtain ⟨b, e', hb⟩ := ok_of_spec (Slice.index_usize_spec v.mem i (by omega))
  rw [view.read.View.u8, e, bind_ok, e', hb, ← hi, getElem!_pos v.mem.val i.val]

theorem array_eq (N : Usize) (v : view.read.View) (n : U32) (h : v.off.val + n.val + N.val ≤ v.mem.length) :
    ∃ a, view.read.View.array N v n = ok a ∧ a.val = (v.mem.val.drop (v.off.val + n.val)).take N.val := by
  obtain ⟨i, e, hi⟩ := index_eq v n (by have := v.mem.length_ineq; simp only [Slice.length] at h; omega)
  apply ok_of_spec
  rw [view.read.View.array, e, bind_ok]
  have := v.mem.length_ineq
  step*
  · show N.val ≤ s.length; omega
  · cases r <;> simp_all
  · subst r_post; simp_all [List.slice]

theorem u32_eq (v : view.read.View) (n : U32) (h : v.off.val + n.val + 4 ≤ v.mem.length) :
    view.read.View.u32 v n = ok (u32At v.mem (v.off.val + n.val)) := by
  obtain ⟨a, e, ha⟩ := array_eq 4#usize v n (by simpa using h)
  rw [view.read.View.u32, e, bind_ok]
  congr 1
  apply UScalar.eq_of_val_eq
  rw [u32At_val, ← little_slice _ _ _ h, core.num.U32.from_le_bytes, UScalar.val, BitVec.toNat_cast, little_eq, ha]
  rfl

theorem u16_eq (v : view.read.View) (n : U32) (h : v.off.val + n.val + 2 ≤ v.mem.length) :
    view.read.View.u16 v n = ok (u16At v.mem (v.off.val + n.val)) := by
  obtain ⟨a, e, ha⟩ := array_eq 2#usize v n (by simpa using h)
  rw [view.read.View.u16, e, bind_ok]
  congr 1
  apply UScalar.eq_of_val_eq
  rw [u16At_val, ← little_slice _ _ _ h, core.num.U16.from_le_bytes, UScalar.val, BitVec.toNat_cast, little_eq, ha]
  rfl

theorem u64_eq (v : view.read.View) (n : U32) (h : v.off.val + n.val + 8 ≤ v.mem.length) :
    view.read.View.u64 v n = ok (u64At v.mem (v.off.val + n.val)) := by
  obtain ⟨a, e, ha⟩ := array_eq 8#usize v n (by simpa using h)
  rw [view.read.View.u64, e, bind_ok]
  congr 1
  apply UScalar.eq_of_val_eq
  rw [u64At_val, ← little_slice _ _ _ h, core.num.U64.from_le_bytes, UScalar.val, BitVec.toNat_cast, little_eq, ha]
  rfl

theorem at_eq (v : view.read.View) (n : U32) (h : v.off.val + n.val ≤ U32.max) :
    ∃ v', view.read.View.at v n = ok v' ∧ v'.mem = v.mem ∧ v'.off.val = v.off.val + n.val := by
  refine ⟨{ v with off := core.num.U32.saturating_add v.off n }, by rw [view.read.View.at, lift, bind_ok], rfl, ?_⟩
  show (UScalar.saturating_add v.off n).val = _
  rw [UScalar.saturating_add, UScalar.val, BitVec.toNat_ofNat, Nat.min_eq_right (by simpa using h)]
  exact Nat.mod_eq_of_lt (by scalar_tac)

/-- The integer of a discriminant, an enum or flags. -/
theorem uint_eq (v : view.read.View) (size : U32) (hs : size.val = 1 ∨ size.val = 2 ∨ size.val = 4)
    (h : v.off.val + size.val ≤ v.mem.length) :
    ∃ x, view.read.View.uint v 0#u32 size = ok x ∧ x.val = (laze.mem v.mem).uint v.off.val size.val := by
  unfold view.read.View.uint
  rcases hs with hs | hs | hs
  · obtain rfl : size = 1#u32 := UScalar.eq_of_val_eq hs
    refine ⟨_, by simp only [u8_eq v 0#u32 (by simpa using h), bind_ok]; rfl, ?_⟩
    simp [uint_one]
  · obtain rfl : size = 2#u32 := UScalar.eq_of_val_eq hs
    refine ⟨_, by simp only [u16_eq v 0#u32 (by simpa using h), bind_ok]; rfl, ?_⟩
    simp
  · obtain rfl : size = 4#u32 := UScalar.eq_of_val_eq hs
    refine ⟨_, by simp only [u32_eq v 0#u32 (by simpa using h), bind_ok]; rfl, ?_⟩
    simp

/-- A discriminant is a `u32`. -/
theorem disc_eq (v : view.read.View) (size : U32) (hs : size.val = 1 ∨ size.val = 2 ∨ size.val = 4)
    (h : v.off.val + size.val ≤ v.mem.length) :
    ∃ x, view.read.View.uint v 0#u32 size = ok x ∧ (UScalar.cast .U32 x).val = (laze.mem v.mem).uint v.off.val size.val := by
  obtain ⟨x, e, hx⟩ := uint_eq v size hs h
  refine ⟨x, e, ?_⟩
  have hp : 256 ^ size.val ≤ 2 ^ 32 := by rcases hs with h | h | h <;> rw [h] <;> decide
  rw [UScalar.cast_val_eq, hx]
  exact Nat.mod_eq_of_lt (Nat.lt_of_lt_of_le Spec.uint_lt hp)

end view.read.View
end laze
