import Proofs.Bitmap
import Proofs.Agree

/-! The validator's claims are the regions of the spec: a bit for each byte that a region has. -/

open Aeneas Aeneas.Std Result ControlFlow

namespace laze

/-- What the validator needs of the arena that it works in. -/
structure Lawful {S : Type} (I : view.valid.Claimed S) where
  Ok : S → Prop
  free : S → Slice U8
  set : S → Slice U8 → S
  bytes m : Ok m → I.bytes m = ok (free m, set m)
  free_set m s : Ok m → s.length = (free m).length → free (set m s) = s ∧ Ok (set m s)
  grow m (n : Usize) : Ok m → I.grow m 0#usize n ⦃ r => ∀ room, r.1 = some room →
    Ok r.2 ∧ n.val ≤ room.val ∧ room.val ≤ (free r.2).length ∧ (free m).length ≤ (free r.2).length ∧
      ∀ k, k < (free m).length → (free r.2).val[k]! = (free m).val[k]! ⦄

/-- Whether a region has the byte at `j`. -/
def taken (used : Spec.Regions) (j : Nat) : Bool := used.any fun r => decide (r.1 ≤ j ∧ j < r.1 + r.2)

variable {S : Type} {I : view.valid.Claimed S} (M : Lawful I)

/-- The validator holds the claims of the regions `used`. -/
structure Holds (v : view.valid.Validator S) (used : Spec.Regions) : Prop where
  ok : M.Ok v.claims.mem
  first : v.claims.«at» = 0#usize
  small : v.mem.length ≤ U32.max
  room : 8 * v.words.val ≤ v.claims.room.val ∧ v.claims.room.val ≤ (M.free v.claims.mem).length
  lo : v.lo.val ≤ v.mem.length / 64
  span : v.used.span.2.val ≤ v.mem.length ∧ v.used.span.2.val ≤ 64 * (v.lo.val + v.words.val)
  none : v.words.val = 0 → v.used.span.2.val = 0
  regions : ∀ r ∈ used, 0 < r.2 ∧ 64 * v.lo.val ≤ r.1 ∧ r.1 + r.2 ≤ v.used.span.2.val
  bits : ∀ j, j < 64 * v.words.val → bitAt (M.free v.claims.mem).val j = taken used (64 * v.lo.val + j)
  size : v.used.size.val = (used.map (·.2)).sum
  bound : (used.map (·.2)).sum + Spec.room (mem v.mem) used ≤ v.mem.length

/-! ## `copy_within` -/

theorem copy_within_eq (s : Slice U8) (first last n : Nat) (dest : Usize) (h₁ : first + n = last)
    (h₂ : last ≤ s.length) (h₃ : dest.val + n ≤ s.length) {R : Type} (B : core.ops.range.RangeBounds R Usize)
    (r : R) {b₁ b₂} (e₁ : B.start_bound r = ok b₁) (e₂ : B.end_bound r = ok b₂) (e₁' : b₁.first = first)
    (e₂' : b₂.last s.val.length = last) :
    core.slice.Slice.copy_within B core.marker.CopyU8 s r dest ⦃ s' => s'.length = s.length ∧
      ∀ k, s'.val[k]! = if dest.val ≤ k ∧ k < dest.val + n then s.val[first + (k - dest.val)]! else s.val[k]! ⦄ := by
  have h₂' : last ≤ s.val.length := h₂
  have h₃' : dest.val + n ≤ s.val.length := h₃
  have hl : (s.val.slice first last).length = n := by simp [List.slice_length]; omega
  rw [core.slice.Slice.copy_within, e₁, bind_ok, e₂, bind_ok]
  rw [e₁', e₂']
  show (if _ then _ else _) ⦃ _ ⦄
  rw [ite_eq_left ⟨by omega, h₂', by omega⟩, WP.spec_ok]
  refine ⟨by simp [Slice.length], fun k => ?_⟩
  simp only [Slice.from_val]
  split
  · rw [List.getElem!_setSlice!_middle _ _ _ _ ⟨by omega, by omega, by omega⟩,
      List.getElem!_slice _ _ _ _ ⟨by omega, by omega⟩]
  · by_cases hk : k < dest.val
    · rw [List.getElem!_setSlice!_prefix _ _ _ _ hk]
    · rw [List.getElem!_setSlice!_suffix _ _ _ _ (by omega)]

/-! ## `cover` -/

/-- The end of `cover`, once the arena has room. -/
def coverTail (I : view.valid.Claimed S) (v : view.valid.Validator S) (m : S)
    (room lo1 words shift old : Usize) :
    Result ((core.result.Result Unit view.valid.ValidateError) × (view.valid.Validator S)) := do
  let words1 ←
    if shift = 0#usize
    then
      do
      let i5 ← 2#usize * old
      let i6 ← room / 8#usize
      let i7 ← lift (core.cmp.impls.OrdUsize.min i5 i6)
      ok (core.cmp.impls.OrdUsize.max words i7)
    else ok words
  let (s, bytes_back) ← I.bytes m
  let i5 ← 8#usize * words1
  let i6 ← v.claims.at + i5
  let (bits, index_mut_back) ←
    core.slice.index.Slice.index_mut
      (core.slice.index.SliceIndexRangeUsizeSlice Std.U8) s
      { start := v.claims.at, «end» := i6 }
  let bits1 ←
    if shift > 0#usize
    then
      do
      let i7 ← 8#usize * old
      let i8 ← 8#usize * shift
      let bits2 ←
        core.slice.Slice.copy_within
          (core.ops.range.RangeTo.Insts.CoreOpsRangeRangeBounds Std.Usize)
          core.marker.CopyU8 bits { «end» := i7 } i8
      let (s1, index_mut_back1) ←
        core.slice.index.Slice.index_mut
          (core.slice.index.SliceIndexRangeToUsizeSlice Std.U8) bits2
          { «end» := i8 }
      let s2 ← core.slice.Slice.fill core.clone.CloneU8 s1 0#u8
      ok (index_mut_back1 s2)
    else ok bits
  let i7 ← shift + old
  let i8 ← 8#usize * i7
  let (s1, index_mut_back1) ←
    core.slice.index.Slice.index_mut
      (core.slice.index.SliceIndexRangeFromUsizeSlice Std.U8) bits1
      { start := i8 }
  let s2 ← core.slice.Slice.fill core.clone.CloneU8 s1 0#u8
  let bits2 := index_mut_back1 s2
  let s3 := index_mut_back bits2
  let t1 := bytes_back s3
  ok (core.result.Result.Ok (),
    { v with claims := { v.claims with mem := t1, room }, lo := lo1, words := words1 })

theorem coverTail_spec (v : view.valid.Validator S) (m : S) (room lo1 words shift old : Usize) (hok : M.Ok m)
    (first : v.claims.«at» = 0#usize) (hs : shift.val + old.val ≤ words.val) (hw : 8 * words.val ≤ room.val)
    (hr : room.val ≤ (M.free m).length) (ho : 2 * old.val ≤ Usize.max) :
    coverTail I v m room lo1 words shift old ⦃ r => ∃ m' w', words.val ≤ w'.val ∧ 8 * w'.val ≤ room.val ∧
      r = (.Ok (), { v with claims := { v.claims with mem := m', room }, lo := lo1, words := w' }) ∧
      M.Ok m' ∧ (M.free m').length = (M.free m).length ∧
      ∀ q, q < 8 * w'.val → (M.free m').val[q]! = if 8 * shift.val ≤ q ∧ q < 8 * (shift.val + old.val)
        then (M.free m).val[q - 8 * shift.val]! else 0#u8 ⦄ := by
  unfold coverTail
  apply WP.spec_bind (Pₘ := fun w : Usize => words.val ≤ w.val ∧ 8 * w.val ≤ room.val)
  · split
    · step*; simp only [core.cmp.impls.OrdUsize.max_val]; scalar_tac
    · step*
  intro words1 ⟨hw1, hw2⟩
  have hf := (M.free m).length_ineq
  have hf' : (M.free m).val.length = (M.free m).length := rfl
  rw [M.bytes m hok, bind_ok, first]
  simp only
  step as ⟨i5, h5⟩
  step as ⟨i6, h6⟩
  step as ⟨bits, back, hb, hbl, hback⟩
  apply WP.spec_bind (Pₘ := fun b1 : Slice U8 => b1.length = bits.length ∧ ∀ k, b1.val[k]! =
      if k < 8 * shift.val then 0#u8
      else if k < 8 * (shift.val + old.val) then bits.val[k - 8 * shift.val]! else bits.val[k]!)
  · split
    · step as ⟨i7, h7⟩
      step as ⟨i8, h8⟩
      apply WP.spec_bind (copy_within_eq bits 0 i7.val i7.val i8 (by omega) (by omega) (by omega) _ _ rfl rfl rfl rfl)
      intro bits2 ⟨hl2, hb2⟩
      step as ⟨s1, back1, hs1, hsl1, hback1⟩
      step as ⟨s2, hsl2, hs2⟩
      simp only [Slice.length] at *
      refine ⟨by rw [hback1, List.length_setSlice!, hl2], fun k => ?_⟩
      rw [hback1]
      by_cases hk : k < 8 * shift.val
      · rw [ite_eq_left hk, List.getElem!_setSlice!_middle _ _ _ _ ⟨by omega, by omega, by omega⟩, hs2,
          List.getElem!_replicate _ (by omega)]
      · rw [ite_eq_right hk, List.getElem!_setSlice!_suffix _ _ _ _ (by omega), hb2, h7, h8, Nat.zero_add, Nat.mul_add]
        simp only [Nat.le_of_not_lt hk, true_and]
    · have : shift.val = 0 := by scalar_tac
      simp only [WP.spec_ok, this, true_and]
      intro k
      simp
  intro bits1 ⟨hl1, hb1⟩
  step as ⟨i7, h7⟩
  step as ⟨i8, h8⟩
  step as ⟨s1, back1, hs1, hsl1, hback1⟩
  step as ⟨s2, hsl2, hs2⟩
  simp only [Slice.length] at *
  have hl3 : (back (back1 s2)).length = (M.free m).length := by
    rw [hback, Slice.setSlice!_length]
  obtain ⟨hfree, hok'⟩ := M.free_set m _ hok hl3
  refine ⟨_, words1, hw1, hw2, rfl, hok', by rw [hfree]; exact hl3, fun q hq => ?_⟩
  rw [hfree, hback, Slice.setSlice!_val, List.getElem!_setSlice!_middle _ _ _ _
    ⟨by omega, by rw [hback1, List.length_setSlice!]; omega, by omega⟩, Nat.sub_zero, hback1]
  by_cases hk : q < i8.val
  · rw [List.getElem!_setSlice!_prefix _ _ _ _ hk, hb1]
    by_cases h8 : q < 8 * shift.val
    · rw [ite_eq_left h8, ite_eq_right (by omega)]
    · rw [ite_eq_right h8, ite_eq_left (by omega), ite_eq_left (by omega), hb,
        List.getElem!_slice _ _ _ _ ⟨by omega, by omega⟩, Nat.zero_add]
  · rw [List.getElem!_setSlice!_middle _ _ _ _ ⟨by omega, by omega, by omega⟩, hs2,
      List.getElem!_replicate _ (by omega), ite_eq_right (by omega)]

/-! ## Regions and words -/

theorem taken_eq_false {used : Spec.Regions} {j : Nat} : taken used j = false ↔ ∀ r ∈ used, ¬(r.1 ≤ j ∧ j < r.1 + r.2) := by
  simp only [taken, List.any_eq_false, decide_eq_true_eq]

theorem div_ceil_eq (x : Usize) : ∃ y, core.num.Usize.div_ceil x 64#usize = ok y ∧ y.val = (x.val + 63) / 64 := by
  obtain ⟨y, e, h⟩ := ok_of_spec (UScalar.div_ceil.spec x 64#usize (by simp))
  exact ⟨y, e, by rw [h]; exact Nat.ceilDiv_eq_add_pred_div ..⟩

/-- `cover` moves the window of claims over the words from `first` to `last`. -/
theorem cover_spec {v : view.valid.Validator S} {used : Spec.Regions} (h : Holds M v used)
    (first last : Usize) (h₁ : first.val < last.val) (h₂ : first.val ≤ v.mem.length / 64)
    (h₃ : last.val ≤ v.mem.length / 64 + 1) :
    view.valid.Validator.cover I v first last ⦃ r => match r.1 with
      | .Err e => e = .Arena
      | .Ok _ => Holds M r.2 used ∧ r.2.mem = v.mem ∧ r.2.used = v.used ∧ r.2.lo.val ≤ first.val ∧
          last.val ≤ r.2.lo.val + r.2.words.val ⦄ := by
  have small := h.small
  have hlo := h.lo
  have hspan := h.span
  have hu : 2 ^ 32 - 1 ≤ Usize.max := by have := u32_max_le; simpa [U32.max, U32.numBits] using this
  have hm : v.mem.length ≤ 2 ^ 32 - 1 := by simpa [U32.max, U32.numBits] using small
  obtain ⟨lo, elo, hlo0, hlo1⟩ : ∃ lo : Usize,
      (if v.words = 0#usize then ok first else ok v.lo : Result Usize) = ok lo ∧
      (v.words.val = 0 → lo = first) ∧ (v.words.val ≠ 0 → lo = v.lo) := by
    by_cases h0 : v.words = 0#usize
    · exact ⟨first, by rw [ite_eq_left h0], fun _ => rfl, fun h => absurd (by rw [h0]; rfl) h⟩
    · exact ⟨v.lo, by rw [ite_eq_right h0], fun h => absurd (UScalar.eq_of_val_eq h) h0, fun _ => rfl⟩
  have hlo' : lo.val ≤ v.mem.length / 64 := by
    by_cases h0 : v.words.val = 0
    · rw [hlo0 h0]; omega
    · rw [hlo1 h0]; omega
  obtain ⟨d, ed, hd⟩ := div_ceil_eq (UScalar.cast .Usize v.used.span.2)
  rw [U32.cast_Usize_val_eq] at hd
  have hold : (core.num.Usize.saturating_sub d lo).val = d.val - lo.val := by
    show (UScalar.saturating_sub d lo).val = _
    rw [UScalar.saturating_sub, UScalar.val, BitVec.toNat_ofNat, Nat.zero_max]
    exact Nat.mod_eq_of_lt (Nat.lt_of_le_of_lt (Nat.sub_le ..) d.hBounds)
  generalize eo : core.num.Usize.saturating_sub d lo = old at hold
  -- What `cover` leaves, given an arena with room for `words`.
  have tail (m : S) (room lo1 words shift : Usize) (hok : M.Ok m) (hr : room.val ≤ (M.free m).length)
      (hw : 8 * words.val ≤ room.val) (keep : ∀ k, k < (M.free v.claims.mem).length →
        (M.free m).val[k]! = (M.free v.claims.mem).val[k]!)
      (hl : (M.free v.claims.mem).length ≤ (M.free m).length)
      (h1 : lo1.val ≤ lo.val) (h2 : lo1.val ≤ first.val) (hs : shift.val = lo.val - lo1.val)
      (h3 : lo.val + old.val ≤ lo1.val + words.val) (h4 : last.val ≤ lo1.val + words.val) :
      coverTail I v m room lo1 words shift old ⦃ r => match r.1 with
        | .Err e => e = .Arena
        | .Ok _ => Holds M r.2 used ∧ r.2.mem = v.mem ∧ r.2.used = v.used ∧ r.2.lo.val ≤ first.val ∧
            last.val ≤ r.2.lo.val + r.2.words.val ⦄ := by
    refine WP.spec_mono (coverTail_spec M v m room lo1 words shift old hok h.first (by omega) hw hr (by omega)) ?_
    rintro _ ⟨m', w', hw1, hw2, rfl, hok', hlen, hfree⟩
    refine ⟨?_, rfl, rfl, h2, by show _ ≤ lo1.val + w'.val; omega⟩
    have old_words : old.val ≤ v.words.val := by
      by_cases h0 : v.words.val = 0
      · have := h.none h0; omega
      · rw [hlo1 h0] at hold; omega
    have within r (hr : r ∈ used) : 0 < r.2 ∧ 64 * lo.val ≤ r.1 ∧ r.1 + r.2 ≤ 64 * (lo.val + old.val) := by
      obtain ⟨r1, r2, r3⟩ := h.regions r hr
      by_cases h0 : v.words.val = 0
      · have := h.none h0; omega
      · rw [hlo1 h0] at hold ⊢; omega
    exact {
      ok := hok'
      first := h.first
      small := small
      room := ⟨hw2, by rw [hlen]; exact hr⟩
      lo := by show lo1.val ≤ v.mem.length / 64; omega
      span := ⟨hspan.1, by show v.used.span.2.val ≤ 64 * (lo1.val + w'.val); omega⟩
      none := fun h0 => by have h0 : w'.val = 0 := h0; show v.used.span.2.val = 0; omega
      regions := fun r hr => ⟨(within r hr).1, by show 64 * lo1.val ≤ _; have := within r hr; omega, (h.regions r hr).2.2⟩
      size := h.size
      bound := h.bound
      bits := fun j hj => by
        have hj : j < 64 * w'.val := hj
        show _ = taken used (64 * lo1.val + j)
        rw [bitAt, hfree _ (by omega)]
        split
        · rename_i hc
          rw [keep _ (by have := h.room; omega), show 64 * lo1.val + j = 64 * lo.val + (j - 64 * shift.val) by omega]
          have h0 : v.words.val ≠ 0 := by omega
          rw [hlo1 h0, ← h.bits _ (by omega), bitAt, show j / 8 - 8 * shift.val = (j - 64 * shift.val) / 8 by omega,
            show j % 8 = (j - 64 * shift.val) % 8 by omega]
        · symm
          rw [show (0#u8).val.testBit (j % 8) = false by simp, taken_eq_false]
          intro r hr
          have := within r hr
          omega }
  rcases v with ⟨vmem, claims, vlo, vwords, ⟨size, s0, s1⟩⟩
  unfold view.valid.Validator.cover
  simp only at *
  rw [elo, bind_ok]
  simp only [lift]
  show Std.bind (ok (UScalar.cast .Usize s1)) _ ⦃ _ ⦄
  rw [bind_ok, ed, bind_ok, bind_ok, eo]
  obtain ⟨i3, e3, h3'⟩ := ok_of_spec (Usize.add_spec (x := lo) (y := old) (by omega))
  rw [e3, bind_ok, bind_ok]
  have hhi := core.cmp.impls.OrdUsize.max_val i3 last
  generalize core.cmp.impls.OrdUsize.max i3 last = hi at hhi ⊢
  apply WP.spec_bind (Pₘ := fun lo1 : Usize => lo1.val ≤ lo.val ∧ lo1.val ≤ first.val)
  · split
    · rename_i hlt
      have hlt : first.val < lo.val := by scalar_tac
      obtain ⟨i5, e5, h5, -⟩ := ok_of_spec (Usize.sub_spec (x := lo) (y := core.cmp.impls.OrdUsize.min lo old)
        (by rw [core.cmp.impls.OrdUsize.min_val]; omega))
      rw [bind_ok, e5, bind_ok, WP.spec_ok, core.cmp.impls.OrdUsize.min_val]
      omega
    · rename_i hlt
      have hlt : ¬first.val < lo.val := by scalar_tac
      rw [WP.spec_ok]; omega
  intro lo1 ⟨h1, h2⟩
  obtain ⟨shift, e, hs, -⟩ := ok_of_spec (Usize.sub_spec (x := lo) (y := lo1) h1)
  rw [e, bind_ok]
  obtain ⟨words, e, hw, -⟩ := ok_of_spec (Usize.sub_spec (x := hi) (y := lo1) (by omega))
  rw [e, bind_ok]
  obtain ⟨i4, e, h4⟩ := ok_of_spec (Usize.mul_spec (x := 8#usize) (y := words) (by simp; omega))
  have h4 : i4.val = 8 * words.val := h4
  rw [e, bind_ok]
  have hfirst : claims.«at» = 0#usize := h.first
  split
  · apply WP.spec_bind (hfirst ▸ M.grow claims.mem i4 h.ok)
    rintro ⟨o, m⟩ hg
    cases o with
    | none => exact (WP.spec_ok _).2 rfl
    | some room =>
      obtain ⟨hok, g1, g2, g3, g4⟩ := hg room rfl
      exact tail m room lo1 words shift hok g2 (by omega) g4 g3 h1 h2 hs (by omega) (by omega)
  · rename_i hroom
    have hroom : i4.val ≤ claims.room.val := by scalar_tac
    exact tail claims.mem claims.room lo1 words shift h.ok h.room.2 (by omega) (fun _ _ => rfl) (Nat.le_refl _)
      h1 h2 hs (by omega) (by omega)

/-! ## `claim` -/

theorem room_cons {m : Spec.Mem} {used : Spec.Regions} {off n : Nat} (free : ∀ j, off ≤ j → j < off + n → taken used j = false)
    (hn : off + n ≤ m.size) : Spec.room m ((off, n) :: used) + n ≤ Spec.room m used := by
  induction n with
  | zero =>
    refine Nat.le_of_eq (List.countP_congr fun i _ => ?_)
    simp only [Spec.bare, List.any_cons, decide_eq_false (show ¬(off ≤ i ∧ i < off + 0) by omega), Bool.false_or]
  | succ n ih =>
    have := ih (fun j h h' => free j h (by omega)) (by omega)
    have : Spec.room m ((off, n + 1) :: used) < Spec.room m ((off, n) :: used) := by
      refine Spec.countP_lt (x := off + n) (fun i _ h => ?_) (List.mem_range.2 (by omega)) ?_ ?_
      · simp only [Spec.bare, List.any_cons, Bool.not_or, Bool.and_eq_true, Bool.not_eq_true', decide_eq_false_iff_not] at h ⊢
        exact ⟨by omega, h.2⟩
      · have := free (off + n) (by omega) (by omega)
        rw [taken] at this
        simp only [Spec.bare, List.any_cons, this, Bool.or_false, Bool.not_eq_true', decide_eq_false_iff_not]
        omega
      · simp [Spec.bare]
    omega

/-- The end of `claim`, once the window covers the words. -/
def claimTail (I : view.valid.Claimed S) (v : view.valid.Validator S) (start «end» first last : Usize) :
    Result ((core.result.Result Bool view.valid.ValidateError) × (view.valid.Validator S)) := do
  let i4 ← first - v.lo
  let i5 ← 8#usize * i4
  let «at» ← v.claims.at + i5
  let (s, bytes_back) ← I.bytes v.claims.mem
  let i6 ← last - first
  let i7 ← 8#usize * i6
  let i8 ← «at» + i7
  let (bits, index_mut_back) ←
    core.slice.index.Slice.index_mut
      (core.slice.index.SliceIndexRangeUsizeSlice Std.U8) s
      { start := «at», «end» := i8 }
  let i9 ← 64#usize * first
  let i10 ← start - i9
  let i11 ← «end» - i9
  let (b, bits1) ← view.valid.mark bits i10 i11
  let s1 := index_mut_back bits1
  let t := bytes_back s1
  ok (core.result.Result.Ok b,
    { v with claims := { v.claims with mem := t } })

/-- What `claim` gives for the `n` bytes at `off`. -/
def Claim (v : view.valid.Validator S) (used : Spec.Regions) (off n : Nat) :
    core.result.Result Bool view.valid.ValidateError × view.valid.Validator S → Prop
  | (.Err e, _) => e = .Arena
  | (.Ok false, _) => ∃ j, off ≤ j ∧ j < off + n ∧ taken used j = true
  | (.Ok true, v') => (∀ j, off ≤ j → j < off + n → taken used j = false) ∧ v'.mem = v.mem ∧ v'.used = v.used ∧
      ∀ u : view.valid.Used, u.size.val = v.used.size.val + n → u.span.2.val = max v.used.span.2.val (off + n) →
        Holds M { v' with used := u } ((off, n) :: used)

theorem claimTail_spec {v : view.valid.Validator S} {used : Spec.Regions} (h : Holds M v used)
    (start «end» first last : Usize) (h₁ : start.val < «end».val) (h₂ : «end».val ≤ v.mem.length)
    (h₃ : first.val = start.val / 64) (h₄ : last.val = («end».val + 63) / 64) (h₅ : v.lo.val ≤ first.val)
    (h₆ : last.val ≤ v.lo.val + v.words.val) :
    claimTail I v start «end» first last ⦃ Claim M v used start.val («end».val - start.val) ⦄ := by
  have small := h.small
  have hu : 2 ^ 32 - 1 ≤ Usize.max := by have := u32_max_le; simpa [U32.max, U32.numBits] using this
  have hm : v.mem.length ≤ 2 ^ 32 - 1 := by simpa [U32.max, U32.numBits] using small
  have hroom := h.room
  have hf' : (M.free v.claims.mem).val.length = (M.free v.claims.mem).length := rfl
  have hf := (M.free v.claims.mem).length_ineq
  unfold claimTail
  rw [h.first, M.bytes _ h.ok]
  step as ⟨i4, e4⟩
  step as ⟨i5, e5⟩
  step as ⟨a, ea⟩
  step as ⟨i6, e6⟩
  step as ⟨i7, e7⟩
  step as ⟨i8, e8⟩
  step as ⟨bits, back, hb, hbl, hback⟩
  step as ⟨i9, e9⟩
  step as ⟨i10, e10⟩
  step as ⟨i11, e11⟩
  apply WP.spec_bind (view.valid.mark_spec bits i10 i11 (by omega) (by omega) (by omega) (by omega))
  rintro ⟨b, bits'⟩ ⟨hl, marked⟩
  have hl : bits'.val.length = bits.val.length := hl
  have hbl : bits.val.length = _ := hbl
  have hlf : (back bits').length = (M.free v.claims.mem).length := by
    rw [Slice.length, hback, Slice.setSlice!_val, List.length_setSlice!]
  obtain ⟨hfree, hok⟩ := M.free_set _ _ h.ok hlf
  -- The bits of the words are those of the free bytes.
  have inside j (h1 : 64 * first.val ≤ j) (h2 : j < 64 * last.val) :
      bitAt bits.val (j - 64 * first.val) = taken used j := by
    have := h.bits (j - 64 * v.lo.val) (by omega)
    rw [show 64 * v.lo.val + (j - 64 * v.lo.val) = j by omega] at this
    rw [← this, bitAt, bitAt, hb, List.getElem!_slice _ _ _ _ ⟨by omega, by omega⟩,
      show a.val + (j - 64 * first.val) / 8 = (j - 64 * v.lo.val) / 8 by omega,
      show (j - 64 * first.val) % 8 = (j - 64 * v.lo.val) % 8 by omega]
  show ok _ ⦃ _ ⦄
  rw [WP.spec_ok]
  cases b with
  | false =>
    obtain ⟨j, h1, h2, h3⟩ := marked
    rw [show j = (j + 64 * first.val) - 64 * first.val by omega, inside _ (by omega) (by omega)] at h3
    exact ⟨_, by omega, by omega, h3⟩
  | true =>
    obtain ⟨marked, unmarked⟩ := marked
    have free j (h1 : start.val ≤ j) (h2 : j < start.val + («end».val - start.val)) : taken used j = false := by
      rw [← inside j (by omega) (by omega)]; exact unmarked _ (by omega) (by omega)
    refine ⟨free, rfl, rfl, fun u hsize hspan => ?_⟩
    have := h.span
    exact {
      ok := hok
      first := h.first
      small := small
      room := ⟨hroom.1, by show _ ≤ (M.free (M.set _ _)).length; rw [hfree, hlf]; exact hroom.2⟩
      lo := h.lo
      span := by
        show u.span.2.val ≤ v.mem.length ∧ u.span.2.val ≤ 64 * (v.lo.val + v.words.val)
        omega
      none := fun h0 => by have h0 : v.words.val = 0 := h0; omega
      regions := fun r hr => by
        show 0 < r.2 ∧ 64 * v.lo.val ≤ r.1 ∧ r.1 + r.2 ≤ u.span.2.val
        rcases List.mem_cons.1 hr with rfl | hr
        · simp only; omega
        · have := h.regions r hr; omega
      size := by show u.size.val = _; rw [hsize, h.size, List.map_cons, List.sum_cons]; omega
      bound := by
        have := room_cons (m := mem v.mem) free (by rw [mem_size]; omega)
        have := h.bound
        rw [List.map_cons, List.sum_cons]; simp only; omega
      bits := fun j hj => by
        have hj : j < 64 * v.words.val := hj
        show bitAt (M.free (M.set _ _)).val j = taken _ (64 * v.lo.val + j)
        rw [hfree, hback, Slice.setSlice!_val, taken, List.any_cons, ← taken]
        by_cases hin : a.val ≤ j / 8 ∧ j / 8 < i8.val
        · rw [bitAt, List.getElem!_setSlice!_middle _ _ _ _ ⟨by omega, by omega, by omega⟩,
            show j / 8 - a.val = (64 * v.lo.val + j - 64 * first.val) / 8 by omega,
            show j % 8 = (64 * v.lo.val + j - 64 * first.val) % 8 by omega, ← bitAt, marked,
            inside _ (by omega) (by omega), Bool.or_comm]
          congr 1
          exact decide_eq_decide.2 (by omega)
        · rw [decide_eq_false (by omega), Bool.false_or, ← h.bits j hj, bitAt, bitAt]
          by_cases hj' : j / 8 < a.val
          · rw [List.getElem!_setSlice!_prefix _ _ _ _ hj']
          · rw [List.getElem!_setSlice!_suffix _ _ _ _ (by omega)] }

theorem wrapping_sub_le {a b : Usize} {k : Nat} (hk : b.val + k ≤ Usize.max)
    (h : (core.num.Usize.wrapping_sub a b).val ≤ k) : b.val ≤ a.val ∧ a.val ≤ b.val + k := by
  rw [core.num.Usize.wrapping_sub_val_eq] at h
  have ha := a.hBounds
  have hb := b.hBounds
  have hs := UScalar.size_def .Usize
  have hm : Usize.max + 1 = 2 ^ UScalarTy.Usize.numBits := by
    have := Nat.one_le_two_pow (n := UScalarTy.Usize.numBits)
    simp only [Usize.max_def, UScalarTy.numBits, Usize.numBits] at this ⊢
    omega
  by_cases hab : b.val ≤ a.val
  · rw [show a.val + (UScalar.size .Usize - b.val) = a.val - b.val + UScalar.size .Usize by omega,
      Nat.add_mod_right, Nat.mod_eq_of_lt (by omega)] at h
    omega
  · rw [Nat.mod_eq_of_lt (by omega)] at h; omega

theorem claim_spec {v : view.valid.Validator S} {used : Spec.Regions} (h : Holds M v used)
    (off n : U32) (h₁ : 8 ≤ off.val) (h₂ : 0 < n.val) (h₃ : off.val + n.val ≤ v.mem.length) :
    view.valid.Validator.claim I v off n ⦃ Claim M v used off.val n.val ⦄ := by
  have small := h.small
  have hu : 2 ^ 32 - 1 ≤ Usize.max := by have := u32_max_le; simpa [U32.max, U32.numBits] using this
  have hm : v.mem.length ≤ 2 ^ 32 - 1 := by simpa [U32.max, U32.numBits] using small
  have hroom := h.room
  have hlo := h.lo
  have hf := (M.free v.claims.mem).length_ineq
  have hf' : (M.free v.claims.mem).val.length = (M.free v.claims.mem).length := rfl
  have r8 : RESERVED.val = 8 := by simp [RESERVED]
  unfold view.valid.Validator.claim
  rw [ite_eq_right (by scalar_tac), ite_eq_right (by scalar_tac)]
  simp only [lift]
  rw [bind_ok, bind_ok, bind_ok]
  obtain ⟨«end», e, hend⟩ := ok_of_spec (Usize.add_spec (x := UScalar.cast .Usize off) (y := UScalar.cast .Usize n)
    (by simp only [U32.cast_Usize_val_eq]; omega))
  rw [e, bind_ok]
  have hstart := U32.cast_Usize_val_eq off
  rw [U32.cast_Usize_val_eq, U32.cast_Usize_val_eq] at hend
  generalize UScalar.cast .Usize off = start at hstart ⊢
  obtain ⟨first, e, hfirst⟩ := ok_of_spec (Usize.div_spec start (y := 64#usize) (by simp))
  have hfirst : first.val = start.val / 64 := hfirst
  rw [e, bind_ok]
  obtain ⟨last, e, hlast⟩ := div_ceil_eq «end»
  rw [e, bind_ok, bind_ok, bind_ok]
  have hn : n.val = «end».val - start.val := by omega
  rw [← hstart, hn]
  split
  · refine WP.spec_bind (cover_spec M h first last (by omega) (by omega) (by omega)) ?_
    rintro ⟨r, v'⟩ hr
    cases r with
    | Err e =>
      show Std.bind (ok (core.ops.control_flow.ControlFlow.Break _)) _ ⦃ _ ⦄
      rw [bind_ok]
      show Std.bind (Std.bind (ok e) _) _ ⦃ _ ⦄
      rw [bind_ok, bind_ok, WP.spec_ok]
      exact hr
    | Ok _ =>
      obtain ⟨h', hmem, hused, h5, h6⟩ := hr
      show Std.bind (ok (core.ops.control_flow.ControlFlow.Continue _)) _ ⦃ _ ⦄
      rw [bind_ok]
      refine WP.spec_mono (claimTail_spec M h' start «end» first last (by omega) (by rw [hmem]; omega) hfirst hlast h5 h6) ?_
      rintro ⟨r, w⟩ hr
      rcases r with (_ | _) | _
      · exact hr
      · exact ⟨hr.1, hr.2.1.trans hmem, hr.2.2.1.trans hused, by rw [← hused]; exact hr.2.2.2⟩
      · exact hr
  · rename_i hc
    simp only [Bool.or_eq_true, decide_eq_true_eq, not_or] at hc
    obtain ⟨h5, h6⟩ := hc
    have h5 : (core.num.Usize.wrapping_sub first v.lo).val < v.words.val := Nat.lt_of_not_le h5
    have h6 : (core.num.Usize.wrapping_sub last v.lo).val ≤ v.words.val := Nat.le_of_not_lt h6
    have h5 := wrapping_sub_le (k := v.words.val) (by omega) (Nat.le_of_lt h5)
    have h6 := wrapping_sub_le (by omega) h6
    exact claimTail_spec M h start «end» first last (by omega) (by omega) hfirst hlast h5.1 h6.2

theorem and_mask {off align : U32} (ha : ∃ k, align.val = 2 ^ k) :
    (off &&& core.num.U32.wrapping_sub align 1#u32).val = off.val % align.val := by
  obtain ⟨k, hk⟩ := ha
  have pos : 1 ≤ align.val := hk ▸ Nat.one_le_two_pow
  have hb := align.hBounds
  have e : (core.num.U32.wrapping_sub align 1#u32).val = align.val - 1 := by
    rw [core.num.U32.wrapping_sub_val_eq, UScalar.size_def]
    show (align.val + (2 ^ 32 - 1)) % 2 ^ 32 = _
    have hb : align.val < 2 ^ 32 := hb
    omega
  rw [UScalar.val_and, e, hk, Nat.and_two_pow_sub_one_eq_mod]

/-- `region` claims what the spec's `region` claims. -/
theorem region_agree {v : view.valid.Validator S} {used : Spec.Regions} (h : Holds M v used)
    (off n align : U32) (ha : ∃ k, align.val = 2 ^ k) :
    Agree (view.valid.Validator.region I v off n align) (Spec.region (mem v.mem) off.val n.val align.val) used
      fun _ _ used' v' => Holds M v' used' ∧ v'.mem = v.mem := by
  have small := h.small
  have hm : v.mem.length ≤ 2 ^ 32 - 1 := by simpa [U32.max, U32.numBits] using small
  have hoff : off.val < 2 ^ 32 := off.hBounds
  have hn : n.val < 2 ^ 32 := n.hBounds
  have r8 : RESERVED.val = 8 := by simp [RESERVED]
  intro r e
  unfold view.valid.Validator.region
  simp only [lift]
  rw [bind_ok, bind_ok]
  unfold Spec.region at e
  by_cases aligned : off.val % align.val ≠ 0
  · rw [ite_eq_left aligned] at e
    cases e
    rw [ite_eq_left (by
      rw [← and_mask ha] at aligned
      exact bne_iff_ne.2 fun h => aligned (by rw [h]; rfl)), err_eq, WP.spec_ok]
    exact ⟨rfl, rfl⟩
  rw [ite_eq_right aligned] at e
  rw [ite_eq_right (by
    rw [← and_mask ha, Classical.not_not] at aligned
    rw [bne_iff_ne, Classical.not_not]; exact UScalar.eq_of_val_eq aligned), bind_ok, bind_ok]
  obtain ⟨i4, e4, h4⟩ := ok_of_spec (U64.add_spec (x := UScalar.cast .U64 off) (y := UScalar.cast .U64 n)
    (by rw [U32.cast_U64_val_eq, U32.cast_U64_val_eq]; scalar_tac))
  rw [U32.cast_U64_val_eq, U32.cast_U64_val_eq] at h4
  rw [e4, bind_ok, bind_ok]
  have hlen : (UScalar.cast .U64 (Slice.len v.mem)).val = v.mem.length := by rw [u64_of_usize]; simp
  have hc : i4 > UScalar.cast .U64 (Slice.len v.mem) ↔ v.mem.length < off.val + n.val := by
    show (UScalar.cast .U64 (Slice.len v.mem)).val < i4.val ↔ _; omega
  by_cases inside : v.mem.length < off.val + n.val
  · rw [ite_eq_left (show (mem v.mem).size < _ from inside)] at e
    cases e
    rw [ite_eq_left (hc.2 inside), err_eq, WP.spec_ok]
    exact ⟨rfl, rfl⟩
  rw [ite_eq_right (show ¬(mem v.mem).size < _ from inside)] at e
  rw [ite_eq_right (mt hc.1 inside)]
  have used_size : v.used.size.val ≤ v.mem.length := by have := h.bound; have := h.size; omega
  by_cases h0 : n.val = 0
  · rw [ite_eq_left h0] at e
    cases e
    have hn0 : n = 0#u32 := UScalar.eq_of_val_eq h0
    have claim : view.valid.Validator.claim I v off n = ok (.Ok true, v) := by
      unfold view.valid.Validator.claim
      split
      · rw [decide_eq_true hn0]
      · rfl
    rw [claim, bind_ok]
    show Std.bind (ok (core.ops.control_flow.ControlFlow.Continue true)) _ ⦃ _ ⦄
    rw [bind_ok]
    show Std.bind (view.valid.Used.add v.used off n) _ ⦃ _ ⦄
    obtain ⟨i, ei, hi⟩ := ok_of_spec (U64.add_spec (x := v.used.size) (y := UScalar.cast .U64 n)
      (by rw [U32.cast_U64_val_eq]; scalar_tac))
    have hi : i = v.used.size := UScalar.eq_of_val_eq (by rw [hi, U32.cast_U64_val_eq]; omega)
    unfold view.valid.Used.add
    rw [lift, bind_ok, ei, bind_ok, ite_eq_right (show ¬n > 0#u32 from Nat.not_lt.2 (Nat.le_of_eq h0)), bind_ok, WP.spec_ok, hi]
    exact ⟨h, rfl⟩
  rw [ite_eq_right h0] at e
  have shared : ((0, Spec.reserved) :: used).any (Spec.shares (off.val, n.val)) = true ↔
      off.val < 8 ∨ ∃ j, off.val ≤ j ∧ j < off.val + n.val ∧ taken used j = true := by
    simp only [List.any_cons, Bool.or_eq_true, decide_eq_true_eq, List.any_eq_true, taken]
    refine or_congr ⟨fun h => by have := h.1; simpa [Spec.reserved] using this, fun h => ⟨by simpa [Spec.reserved] using h, by simp only; omega⟩⟩ ?_
    constructor
    · rintro ⟨r, hr, h1, h2⟩
      have := h.regions r hr
      exact ⟨max off.val r.1, by omega, by simp only at h1 h2; omega, r, hr, by simp only at h1 h2; omega⟩
    · rintro ⟨j, h1, h2, r, hr, h3⟩
      exact ⟨r, hr, by simp only; omega, by simp only; omega⟩
  by_cases h8 : off.val < 8
  · rw [ite_eq_left (shared.2 (.inl h8))] at e
    cases e
    have claim : view.valid.Validator.claim I v off n = ok (.Ok false, v) := by
      unfold view.valid.Validator.claim
      rw [ite_eq_left (by show off.val < RESERVED.val; omega), decide_eq_false fun h => h0 (by rw [h]; rfl)]
    rw [claim, bind_ok]
    show Std.bind (ok (core.ops.control_flow.ControlFlow.Continue false)) _ ⦃ _ ⦄
    rw [bind_ok]
    show (do let r1 ← view.valid.err Unit view.valid.Code.Overlap off; ok (r1, v)) ⦃ _ ⦄
    rw [err_eq, WP.spec_ok]
    exact ⟨rfl, rfl⟩
  refine WP.spec_bind (claim_spec M h off n (by omega) (by omega) (by omega)) ?_
  rintro ⟨b, v'⟩ hb
  rcases b with (_ | _) | err
  · rw [ite_eq_left (shared.2 (.inr hb))] at e
    cases e
    show Std.bind (ok (core.ops.control_flow.ControlFlow.Continue false)) _ ⦃ _ ⦄
    rw [bind_ok]
    show (do let r1 ← view.valid.err Unit view.valid.Code.Overlap off; ok (r1, v')) ⦃ _ ⦄
    rw [err_eq, WP.spec_ok]
    exact ⟨rfl, rfl⟩
  · obtain ⟨free, hmem, hused, holds⟩ := hb
    rw [ite_eq_right (mt shared.1 fun hs => by
      rcases hs with hs | ⟨j, h1, h2, h3⟩
      · exact h8 hs
      · rw [free j h1 h2] at h3; cases h3)] at e
    cases e
    show Std.bind (ok (core.ops.control_flow.ControlFlow.Continue true)) _ ⦃ _ ⦄
    rw [bind_ok]
    show Std.bind (view.valid.Used.add v'.used off n) _ ⦃ _ ⦄
    rw [hused]
    obtain ⟨i, ei, hi⟩ := ok_of_spec (U64.add_spec (x := v.used.size) (y := UScalar.cast .U64 n)
      (by rw [U32.cast_U64_val_eq]; scalar_tac))
    obtain ⟨i5, e5, h5⟩ := ok_of_spec (U32.add_spec (x := off) (y := n) (by omega))
    have add : view.valid.Used.add v.used off n =
        ok ⟨i, core.cmp.impls.OrdU32.min v.used.span.1 off, core.cmp.impls.OrdU32.max v.used.span.2 i5⟩ := by
      unfold view.valid.Used.add
      rw [lift, bind_ok, ei, bind_ok, ite_eq_left (show n > 0#u32 from Nat.pos_of_ne_zero h0)]
      show Std.bind (ok _) _ = _
      rw [bind_ok, e5, bind_ok]
      show Std.bind (ok _) _ = _
      rw [bind_ok]
    rw [add, bind_ok, WP.spec_ok]
    refine ⟨holds _ (by rw [← U32.cast_U64_val_eq n]; exact hi) ?_, hmem⟩
    rw [← h5]
    show (core.cmp.impls.OrdU32.max _ _).val = _
    simp only [core.cmp.impls.OrdU32.max]; split <;> scalar_tac
  · show Std.bind (ok (core.ops.control_flow.ControlFlow.Break _)) _ ⦃ _ ⦄
    rw [bind_ok]
    show Std.bind (Std.bind (ok err) _) _ ⦃ _ ⦄
    rw [bind_ok, bind_ok, WP.spec_ok]
    cases show err = .Arena from hb
    cases r <;> trivial

end laze
