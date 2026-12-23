import Proofs.Read

/-! `mark` sets a range of bits, and tells whether none of them was set. -/

open Aeneas Aeneas.Std Result ControlFlow

namespace laze

def bitAt (b : List U8) (j : Nat) : Bool := b[j / 8]!.val.testBit (j % 8)

theorem mask_testBit (t b k : Nat) (h : b + t ≤ 64) :
    (((2 ^ t - 1) <<< b) % 2 ^ 64).testBit k = decide (b ≤ k ∧ k < b + t) := by
  simp only [Nat.testBit_mod_two_pow, Nat.testBit_shiftLeft, Nat.testBit_two_pow_sub_one]
  by_cases h1 : b ≤ k <;> by_cases h2 : k < b + t <;> simp [h1, h2] <;> omega

theorem and_eq_zero_iff (w m : Nat) :
    w &&& m = 0 ↔ ∀ k, m.testBit k = true → w.testBit k = false := by
  constructor
  · intro h k hm
    have := congrArg (·.testBit k) h
    simpa [Nat.testBit_and, hm] using this
  · intro h
    refine Nat.eq_of_testBit_eq fun k => ?_
    simp only [Nat.testBit_and, Nat.zero_testBit]
    by_cases hm : m.testBit k = true <;> simp [hm, h k]

/-- Eight bytes as a word have the bits of the bytes. -/
theorem word_testBit (b : List U8) (a : Array U8 8#usize) (p k : Nat) (ha : a.val = (b.drop p).take 8)
    (hlen : p + 8 ≤ b.length) (hk : k < 64) :
    (core.num.U64.from_le_bytes a).val.testBit k = bitAt b (8 * p + k) := by
  unfold bitAt
  simp only [core.num.U64.from_le_bytes, UScalar.val]
  rw [← BitVec.getElem!_eq_testBit_toNat, BitVec.getElem!_cast, BitVec.fromLEBytes_getElem!,
    show (8 * p + k) / 8 = p + k / 8 by omega, show (8 * p + k) % 8 = k % 8 by omega, ha]
  have hk8 : k / 8 < 8 := by omega
  simp_lists

theorem write_bitAt (b : List U8) (y : U64) (p j : Nat) (hlen : p + 8 ≤ b.length) :
    bitAt (b.setSlice! p (y.bv.toLEBytes.map (@UScalar.mk UScalarTy.U8))) j =
      if 8 * p ≤ j ∧ j < 8 * p + 64 then y.val.testBit (j - 8 * p) else bitAt b j := by
  unfold bitAt
  have hl : (y.bv.toLEBytes.map (@UScalar.mk UScalarTy.U8)).length = 8 := by simp
  split
  · have h1 : p ≤ j / 8 := by omega
    have h2 : j / 8 < p + 8 := by omega
    simp_lists
    simp only [UScalar.val]
    have e : j - 8 * p = 8 * (j / 8 - p) + j % 8 := by omega
    have hi : j / 8 - p < y.bv.toLEBytes.length := by simp; omega
    rw [List.Inhabited_getElem_eq_getElem! _ _ hi]
    have h3 := BitVec.toLEBytes_getElem!_testBit y.bv (j / 8 - p) (j % 8) (Nat.mod_lt _ (by omega))
    rw [e]
    conv_rhs => rw [← BitVec.getElem!_eq_testBit_toNat]
    rw [← h3]
  · by_cases hq : j / 8 < p
    · simp_lists
    · rw [List.getElem!_setSlice!_suffix _ _ _ _ (by simp; omega)]

/-- `g` is the bits of `f` with those from `lo` to `hi` set, none of which was if `ok`. -/
def Marked (f : Nat → Bool) (lo hi : Nat) (ok : Bool) (g : Nat → Bool) : Prop :=
  match ok with
  | true => (∀ j, g j = (f j || decide (lo ≤ j ∧ j < hi))) ∧ ∀ j, lo ≤ j → j < hi → f j = false
  | false => ∃ j, lo ≤ j ∧ j < hi ∧ f j = true

theorem view.valid.mark_word_spec (bits : Slice U8) (p : Usize) (mask : U64) (lo hi : Nat)
    (hlen : p.val + 8 ≤ bits.length) (h₁ : 8 * p.val ≤ lo) (h₂ : hi ≤ 8 * p.val + 64)
    (hm : ∀ k, mask.val.testBit k = decide (lo ≤ 8 * p.val + k ∧ 8 * p.val + k < hi)) :
    view.valid.mark_word bits p mask ⦃ r =>
      r.2.length = bits.length ∧ Marked (bitAt bits.val) lo hi r.1 (bitAt r.2.val) ⦄ := by
  unfold view.valid.mark_word
  have := bits.length_ineq
  step*
  have hlen' : p.val + 8 ≤ bits.val.length := hlen
  have ha : (to_slice_mut_back s1).val = (bits.val.drop p.val).take 8 := by
    rw [to_slice_mut_back_post, s1_post, Array.from_slice_val _ _ (by have : word.val.length = _ := word_post1; simp; omega), word_post, i_post, List.slice,
      Nat.add_sub_cancel_left]
  have hw k (hk : k < 64) : w.val.testBit k = bitAt bits.val (8 * p.val + k) := by
    rw [← word_testBit bits.val _ p.val k ha hlen' hk, show w.val = _ from congrArg BitVec.toNat w_post]; rfl
  have out : (index_mut_back word1).val = bits.val.setSlice! p.val (i1.bv.toLEBytes.map (@UScalar.mk UScalarTy.U8)) := by
    rw [word_post2, Slice.setSlice!_val, word1_post, s2_post, Array.val_to_slice, a_post]
  refine ⟨by simp only [Slice.length, out, List.length_setSlice!], ?_⟩
  have hz : (i2 = 0#u64) ↔ ∀ k, mask.val.testBit k = true → w.val.testBit k = false := by
    rw [← and_eq_zero_iff, ← UScalar.val_and, ← i2_post]
    exact ⟨fun h => by rw [h]; rfl, fun h => UScalar.eq_of_val_eq h⟩
  by_cases h : i2 = 0#u64
  · rw [decide_eq_true h]
    have h := hz.1 h
    constructor
    · intro j
      rw [out, write_bitAt _ _ _ _ hlen']
      split
      · rw [i1_post, UScalar.val_or, Nat.testBit_or, hw _ (by omega), hm, Nat.add_sub_cancel' (by omega)]
      · rw [decide_eq_false (by omega), Bool.or_false]
    · intro j h1 h2
      have := h (j - 8 * p.val) (by rw [hm]; exact decide_eq_true (by omega))
      rwa [hw _ (by omega), Nat.add_sub_cancel' (by omega)] at this
  · rw [decide_eq_false h]
    have h := mt hz.2 h
    push Not at h
    obtain ⟨k, h1, h2⟩ := h
    have := of_decide_eq_true (hm k ▸ h1)
    exact ⟨_, this.1, this.2, by rw [← hw k (by omega)]; simpa using h2⟩

theorem Marked.trans {f g h : Nat → Bool} {lo mid hi : Nat} {ok : Bool} (h₁ : lo ≤ mid) (h₂ : mid ≤ hi)
    (hf : Marked f lo mid true g) (hg : Marked g mid hi ok h) : Marked f lo hi ok h := by
  obtain ⟨f₁, f₂⟩ := hf
  cases ok with
  | true =>
    obtain ⟨g₁, g₂⟩ := hg
    refine ⟨fun j => ?_, fun j h1 h2 => ?_⟩
    · rw [g₁, f₁, Bool.or_assoc]; congr 1
      rw [← Bool.decide_or]; exact decide_eq_decide.2 (by omega)
    · by_cases hj : j < mid
      · exact f₂ j h1 hj
      · have := g₂ j (by omega) h2
        rw [f₁] at this; simp only [Bool.or_eq_false_iff] at this; exact this.1
  | false =>
    obtain ⟨j, h1, h2, h3⟩ := hg
    rw [f₁] at h3
    have : ¬(lo ≤ j ∧ j < mid) := by omega
    exact ⟨j, by omega, h2, by simpa [this] using h3⟩

/-- The mask `!0 >> (64 - n) << b`. -/
theorem mask_eq {n b : Nat} {x m : U64} (hb : b + n ≤ 64) (hx : x.val = (~~~ 0#u64).val >>> (64 - n))
    (hm : m.val = x.val <<< b % U64.size) (k : Nat) : m.val.testBit k = decide (b ≤ k ∧ k < b + n) := by
  have e : x.val = 2 ^ n - 1 := by
    rw [hx, show (~~~0#u64).val = 2 ^ 64 - 1 by decide]
    refine Nat.eq_of_testBit_eq fun k => ?_
    simp only [Nat.testBit_shiftRight, Nat.testBit_two_pow_sub_one, decide_eq_decide]; omega
  rw [hm, e, show U64.size = 2 ^ 64 by simp [U64.size, U64.numBits], mask_testBit _ _ _ hb]

theorem view.valid.mark_spec (bits : Slice U8) (start «end» : Usize) (h₁ : start.val < «end».val)
    (h₂ : start.val < 64) (hlen : bits.length = 8 * ((«end».val + 63) / 64)) (hmax : bits.length + 8 ≤ Usize.max) :
    view.valid.mark bits start «end» ⦃ r =>
      r.2.length = bits.length ∧ Marked (bitAt bits.val) start.val «end».val r.1 (bitAt r.2.val) ⦄ := by
  unfold view.valid.mark
  split
  · rename_i h
    have h : «end».val ≤ 64 := by scalar_tac
    simp only [lift, bind_ok]
    step as ⟨n, hn⟩
    step as ⟨i, hi⟩
    step as ⟨x, hx⟩
    step as ⟨m, hm⟩
    have hm := mask_eq (n := n.val) (by omega) (by rw [hx, hi]) hm
    exact view.valid.mark_word_spec _ _ _ _ _ (by show 0 + 8 ≤ _; omega) (Nat.zero_le _) (by show _ ≤ 8 * 0 + 64; omega) fun k => by
      rw [hm]; exact decide_eq_decide.2 (by show _ ↔ _ ≤ 8 * 0 + k ∧ 8 * 0 + k < _; omega)
  · unfold view.valid.mark_loop
    apply loop.spec_decr_nat (measure := fun x => «end».val - x.2.1.val)
      (inv := fun x => x.1.length = bits.length ∧ start.val ≤ x.2.1.val ∧ x.2.1.val ≤ «end».val ∧
        (x.2.1.val < «end».val → x.2.2.val = 8 * (x.2.1.val / 64)) ∧ x.2.2.val ≤ bits.length ∧
        Marked (bitAt bits.val) start.val x.2.1.val true (bitAt x.1.val))
    · rintro ⟨b, i, a⟩ ⟨hl, h3, h4, ha, ha', hb⟩
      simp only at hl h3 h4 ha ha' hb
      simp only [view.valid.mark_loop.body, lift, bind_ok]
      split
      · have hi : i.val < «end».val := by scalar_tac
        have ha := ha hi
        have : «end».val ≤ Usize.max := by scalar_tac
        step as ⟨i1, e1⟩
        step as ⟨i2, e2⟩
        step as ⟨i3, e3⟩
        have en : (core.cmp.impls.OrdUsize.min i2 i3).val = min i2.val i3.val := by
          unfold core.cmp.impls.OrdUsize.min; split <;> scalar_tac
        generalize core.cmp.impls.OrdUsize.min i2 i3 = n at en
        step as ⟨i5, e5⟩
        step as ⟨x, hx⟩
        step as ⟨m, hm⟩
        have hm := mask_eq (n := n.val) (by omega) (by rw [hx, e5]) hm
        apply WP.spec_bind (view.valid.mark_word_spec b a m i.val (i.val + n.val) (by omega) (by omega)
          (by omega) fun k => by rw [hm]; exact decide_eq_decide.2 (by omega))
        rintro ⟨ok, b'⟩ ⟨hl', hb'⟩
        simp only at hl' hb'
        have := hb.trans h3 (by omega) hb'
        cases ok with
        | true =>
          show (do let i8 ← i + n; let at1 ← a + 8#usize; ok (cont (b', i8, at1))) ⦃ _ ⦄
          obtain ⟨i8, e, e8⟩ := ok_of_spec (Usize.add_spec (x := i) (y := n) (by omega))
          rw [e, bind_ok]
          obtain ⟨a', e, ea⟩ := ok_of_spec (Usize.add_spec (x := a) (y := 8#usize) (by simp; omega))
          rw [e, bind_ok, WP.spec_ok]
          have ea : a'.val = a.val + 8 := ea
          exact ⟨hl'.trans hl, by show _ ≤ i8.val; omega, by show i8.val ≤ _; omega,
            fun h => by have h : i8.val < «end».val := h; show a'.val = 8 * (i8.val / 64); omega,
            by show a'.val ≤ _; omega, e8 ▸ this, by show _ - i8.val < _; omega⟩
        | false =>
          show ok (done (false, b')) ⦃ _ ⦄
          simp only [WP.spec_ok]
          obtain ⟨j, h1, h2, h3⟩ := this
          exact ⟨by omega, j, h1, by omega, h3⟩
      · simp only [WP.spec_ok]
        have : i.val = «end».val := by scalar_tac
        exact ⟨hl, this ▸ hb⟩
    · refine ⟨rfl, Nat.le_refl _, Nat.le_of_lt h₁, fun _ => ?_, by simp, fun j => ?_, fun j h h' => absurd h h'.not_ge⟩
      · show 0 = 8 * (start.val / 64); omega
      · rw [decide_eq_false (show ¬(start.val ≤ j ∧ j < start.val) by omega), Bool.or_false]

end laze
