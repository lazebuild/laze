import Proofs.Claims

/-! `Arena` as the validator's work arena: its free part, and how it grows. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.arena (Arena)

/-- The free part is within the buffer, which is no longer than an offset can be. -/
def Arena.Valid (a : Arena) : Prop :=
  a.lo.val ≤ a.hi.val ∧ a.hi.val ≤ a.buf.length ∧ a.buf.length ≤ U32.max

def Arena.free (a : Arena) : Slice U8 :=
  .from (a.buf.val.slice a.lo.val a.hi.val) (by
    have := a.buf.slice.length_ineq
    simp only [List.slice_length]; scalar_tac)

def Arena.setFree (a : Arena) (s : Slice U8) : Arena :=
  { a with buf := ⟨a.buf.slice.setSlice! a.lo.val s.val⟩ }

theorem Arena.free_val (a : Arena) : (Arena.free a).val = a.buf.val.slice a.lo.val a.hi.val := Slice.from_val ..

theorem Arena.free_length {a : Arena} (h : Arena.Valid a) : (Arena.free a).length = a.hi.val - a.lo.val := by
  obtain ⟨h1, h2, -⟩ := h
  have h2 : a.hi.val ≤ a.buf.val.length := h2
  rw [Slice.length, Arena.free_val, List.slice_length]; omega

theorem Arena.bytes_eq {a : Arena} (h : Arena.Valid a) :
    view.arena.Arena.Insts.LazeViewValidClaimed.bytes a = ok (Arena.free a, Arena.setFree a) := by
  unfold view.arena.Arena.Insts.LazeViewValidClaimed.bytes view.arena.Arena.free_mut
  simp only [lift, bind_ok, alloc.vec.Vec.index_mut, core.slice.index.SliceIndexRangeUsizeSlice.index_mut, U32.cast_Usize_val_eq]
  rw [ite_eq_left ⟨by show (UScalar.cast .Usize a.lo).val ≤ (UScalar.cast .Usize a.hi).val; simpa only [U32.cast_Usize_val_eq] using h.1,
    h.2.1⟩]
  show Std.bind (Std.bind (ok _) _) _ = _
  rw [bind_ok]
  show Std.bind (ok _) _ = _
  rw [bind_ok]
  rfl

theorem Arena.free_set {a : Arena} {s : Slice U8} (h : Arena.Valid a) (hs : s.length = (Arena.free a).length) :
    Arena.free (Arena.setFree a s) = s ∧ Arena.Valid (Arena.setFree a s) := by
  rw [Arena.free_length h] at hs
  obtain ⟨h1, h2, h3⟩ := h
  have hs : s.val.length = _ := hs
  have h2' : a.hi.val ≤ a.buf.val.length := h2
  have hl : (Arena.setFree a s).buf.length = a.buf.length := Slice.setSlice!_length ..
  refine ⟨Slice.ext _ _ ?_, h1, by rw [hl]; exact h2, by rw [hl]; exact h3⟩
  rw [Arena.free_val, show (Arena.setFree a s).buf.val = a.buf.val.setSlice! a.lo.val s.val from Slice.setSlice!_val ..]
  show List.slice a.lo.val a.hi.val _ = _
  refine List.ext_getElem! (by rw [List.slice_length, List.length_setSlice!]; omega) fun k => ?_
  by_cases hk : k < s.val.length
  · rw [List.getElem!_slice _ _ _ _ ⟨by rw [List.length_setSlice!]; omega, by omega⟩,
      List.getElem!_setSlice!_middle _ _ _ _ ⟨by omega, by omega, by omega⟩]
    congr 1; omega
  · rw [List.getElem!_length_le _ _ (by rw [List.slice_length, List.length_setSlice!]; omega),
      List.getElem!_length_le _ _ (by omega)]

theorem u32_max : U32.max = 2 ^ 32 - 1 := by simp [U32.max, U32.numBits]

theorem u32_of_usize {x : Usize} (h : x.val ≤ U32.max) : (UScalar.cast .U32 x).val = x.val := by
  rw [UScalar.cast_val_eq]
  exact Nat.mod_eq_of_lt (by rw [u32_max] at h; show _ < 2 ^ 32; omega)

theorem u32_of_u64 {x : U64} (h : x.val ≤ U32.max) : (UScalar.cast .U32 x).val = x.val := by
  rw [UScalar.cast_val_eq]
  exact Nat.mod_eq_of_lt (by rw [u32_max] at h; show _ < 2 ^ 32; omega)

theorem usize_of_u64 {x : U64} (h : x.val ≤ U32.max) : (UScalar.cast .Usize x).val = x.val := by
  rw [UScalar.cast_val_eq]
  refine Nat.mod_eq_of_lt (Nat.lt_of_lt_of_le (m := 2 ^ 32) (by rw [u32_max] at h; omega) (Nat.pow_le_pow_right (by omega) ?_))
  rcases System.Platform.numBits_eq with h | h <;> simp [UScalarTy.numBits, h]

theorem Arena.top_len_spec {a : Arena} (h : Arena.Valid a) :
    ∃ t, view.arena.Arena.top_len a = ok t ∧ t.val = a.buf.length - a.hi.val := by
  have hl : (UScalar.cast .U32 (alloc.vec.Vec.len a.buf)).val = a.buf.length := u32_of_usize (by simpa using h.2.2)
  unfold view.arena.Arena.top_len
  simp only [lift, bind_ok]
  obtain ⟨t, e, ht, -⟩ := ok_of_spec (U32.sub_spec (x := UScalar.cast .U32 (alloc.vec.Vec.len a.buf)) (y := a.hi)
    (by rw [hl]; exact h.2.1))
  exact ⟨t, e, by rw [ht, hl]⟩

/-- The arena holds the free bytes that it had, and at least `n`. -/
def Arena.Grown (a : Arena) (n : Nat) (a' : Arena) : Prop :=
  Arena.Valid a' ∧ n ≤ (Arena.free a').length ∧ (Arena.free a).length ≤ (Arena.free a').length ∧
    ∀ k, k < (Arena.free a).length → (Arena.free a').val[k]! = (Arena.free a).val[k]!

theorem Arena.grow_spec {a : Arena} (h : Arena.Valid a) (n : U64) (hn : (Arena.free a).length < n.val) :
    view.arena.Arena.grow a n ⦃ r => r.1 = true → Arena.Grown a n.val r.2 ⦄ := by
  rw [Arena.free_length h] at hn
  have h' := h
  obtain ⟨h1, h2, h3⟩ := h'
  rw [u32_max] at h3
  obtain ⟨t, et, ht⟩ := Arena.top_len_spec h
  have hmax : a.max.val < 2 ^ 32 := a.max.hBounds
  unfold view.arena.Arena.grow view.arena.Arena.room
  rw [et, bind_ok]
  obtain ⟨i1, e, hi1⟩ := ok_of_spec (U32.add_spec (x := a.lo) (y := t) (by rw [u32_max]; omega))
  rw [e, bind_ok, bind_ok]
  have hroom : (core.num.U32.saturating_sub a.max i1).val = a.max.val - i1.val := by
    show (UScalar.saturating_sub a.max i1).val = _
    rw [UScalar.saturating_sub, UScalar.val, BitVec.toNat_ofNat, Nat.zero_max]
    exact Nat.mod_eq_of_lt (Nat.lt_of_le_of_lt (Nat.sub_le ..) a.max.hBounds)
  rw [show core.convert.IntoFrom.into core.convert.FromU64U32 _ = ok (core.convert.num.FromU64U32.from _) from rfl, bind_ok]
  have hinto := core.convert.num.FromU64U32.from_val_eq (core.num.U32.saturating_sub a.max i1)
  rw [hroom] at hinto
  generalize core.convert.num.FromU64U32.from _ = i at hinto
  split
  · rw [WP.spec_ok]; intro h; cases h
  rename_i hroom
  have hroom : n.val ≤ i.val := by scalar_tac
  have big : 2 ^ 32 * 8 ≤ U64.max := by simp [U64.max, U64.numBits]
  have wide : 2 ^ 32 - 1 ≤ Usize.max := by have := u32_max_le; rwa [u32_max] at this
  simp only [lift]
  rw [bind_ok, bind_ok, bind_ok, bind_ok]
  have hlen : (UScalar.cast .U64 (alloc.vec.Vec.len a.buf)).val = a.buf.length := by rw [u64_of_usize]; simp
  generalize UScalar.cast .U64 (alloc.vec.Vec.len a.buf) = len at hlen ⊢
  have htop := U32.cast_U64_val_eq t
  generalize UScalar.cast .U64 t = top at htop ⊢
  obtain ⟨i5, e, h5⟩ := ok_of_spec (U64.add_spec (x := UScalar.cast .U64 a.lo) (y := top) (by rw [U32.cast_U64_val_eq]; omega))
  rw [e, bind_ok]
  rw [U32.cast_U64_val_eq] at h5
  obtain ⟨need, e, hneed⟩ := ok_of_spec (U64.add_spec (x := i5) (y := n) (by omega))
  rw [e, bind_ok, massert, ite_eq_left (show need > len from (by omega : len.val < need.val)), bind_ok]
  obtain ⟨i6, e, h6⟩ := ok_of_spec (U64.mul_spec (x := 2#u64) (y := len) (by simp; omega))
  rw [e, bind_ok, bind_ok, bind_ok, bind_ok, bind_ok, bind_ok]
  -- The new length is what is needed, or more, up to the limit.
  obtain ⟨new, enew, new1, new2⟩ : ∃ new, core.cmp.impls.OrdU64.max need (core.cmp.impls.OrdU64.min
      (core.cmp.impls.OrdU64.min i6 (UScalar.cast .U64 a.max)) (IScalar.hcast .U64 core.num.Isize.MAX)) = new ∧
      need.val ≤ new.val ∧ new.val ≤ a.max.val := by
    refine ⟨_, rfl, ?_⟩
    have := U32.cast_U64_val_eq a.max
    simp only [core.cmp.impls.OrdU64.max, core.cmp.impls.OrdU64.min]
    split <;> split <;> split <;> scalar_tac
  rw [enew]
  obtain ⟨i11, e, h11, -⟩ := ok_of_spec (U64.sub_spec (x := new) (y := len) (by omega))
  rw [e, bind_ok, bind_ok, alloc.vec.Vec.try_reserve_exact, bind_ok]
  show Std.bind (core.result.Result.is_err _) _ ⦃ _ ⦄
  split
  · show Std.bind (ok true) _ ⦃ _ ⦄
    rw [bind_ok]
    refine (WP.spec_ok _).2 fun h => by cases h
  show Std.bind (ok false) _ ⦃ _ ⦄
  rw [bind_ok, ite_eq_right (by simp), bind_ok]
  have hnew : (UScalar.cast .Usize new).val = new.val := usize_of_u64 (by rw [u32_max]; omega)
  refine WP.spec_bind (alloc.vec.Vec.resize_spec _ _ _ _ rfl) fun v1 hv1 => ?_
  rw [hnew] at hv1
  have hl1 : v1.slice.val.length = new.val := by
    show v1.val.length = _; rw [hv1, List.resize_length]
  show Std.bind (ok (v1.slice, _)) _ ⦃ _ ⦄
  rw [bind_ok]
  show Std.bind (ok _) _ ⦃ _ ⦄
  rw [bind_ok, bind_ok]
  obtain ⟨i16, e, h16, -⟩ := ok_of_spec (U64.sub_spec (x := new) (y := top) (by omega))
  rw [e, bind_ok, bind_ok]
  have h17 : (UScalar.cast .Usize i16).val = i16.val := usize_of_u64 (by rw [u32_max]; omega)
  have h18 : (UScalar.cast .U32 i16).val = i16.val := u32_of_u64 (by rw [u32_max]; omega)
  have h15 : (UScalar.cast .Usize len).val = len.val := usize_of_u64 (by rw [u32_max]; omega)
  refine WP.spec_bind (copy_within_eq v1.slice a.hi.val len.val t.val (UScalar.cast .Usize i16) (by omega)
    (by rw [Slice.length, hl1]; omega) (by rw [Slice.length, hl1]; omega) _ _ rfl rfl (U32.cast_Usize_val_eq a.hi) h15) ?_
  intro s1 ⟨hs1, hcopy⟩
  have hs1 : s1.val.length = new.val := hs1.trans hl1
  show Std.bind (ok _) _ ⦃ _ ⦄
  rw [bind_ok, WP.spec_ok]
  intro _
  let a' : Arena := { a with buf := ⟨s1⟩, hi := UScalar.cast .U32 i16 }
  have hl' : a'.buf.length = new.val := hs1
  have hhi : a'.hi.val = i16.val := h18
  have valid : Arena.Valid a' := ⟨by rw [hhi]; show a.lo.val ≤ _; omega, by rw [hhi, hl']; omega, by rw [hl', u32_max]; omega⟩
  have hf := Arena.free_length valid
  have hlo : a'.lo.val = a.lo.val := rfl
  rw [hhi, hlo] at hf
  refine ⟨valid, by show _ ≤ (Arena.free a').length; omega, by show _ ≤ (Arena.free a').length; rw [Arena.free_length h]; omega,
    fun k hk => ?_⟩
  rw [Arena.free_length h] at hk
  have h2 : a.hi.val ≤ a.buf.val.length := h2
  show (Arena.free a').val[k]! = _
  rw [Arena.free_val, Arena.free_val, hhi, hlo, List.getElem!_slice _ _ _ _ ⟨by show _ ≤ s1.val.length; omega, by omega⟩,
    List.getElem!_slice _ _ _ _ ⟨h2, by omega⟩]
  show s1.val[a.lo.val + k]! = _
  rw [hcopy, ite_eq_right (by omega)]
  show v1.val[a.lo.val + k]! = _
  rw [hv1, List.resize, ite_eq_left (Nat.zero_le _), List.take_of_length_le (by show a.buf.length ≤ _; omega)]
  exact List.getElem!_append_left _ _ _ (by omega)

/-- `Arena` keeps what the validator writes to its free part. -/
def Arena.lawful : Lawful view.arena.Arena.Insts.LazeViewValidClaimed where
  Ok := Arena.Valid
  free := Arena.free
  set := Arena.setFree
  bytes _ h := Arena.bytes_eq h
  free_set _ _ h hs := Arena.free_set h hs
  grow a n h := by
    have grown (r : Bool × Arena) (hr : r.1 = true → Arena.Grown a n.val r.2) :
        (do let o ← core.bool.Bool.then view.valid.ClaimedArena.grow.closure.Insts.CoreOpsFunctionFnOnceTupleUsize
                r.1 (r.2, 0#usize)
            ok (o, r.2)) ⦃ r => ∀ room, r.1 = some room →
          Arena.Valid r.2 ∧ n.val ≤ room.val ∧ room.val ≤ (Arena.free r.2).length ∧
            (Arena.free a).length ≤ (Arena.free r.2).length ∧
            ∀ k, k < (Arena.free a).length → (Arena.free r.2).val[k]! = (Arena.free a).val[k]! ⦄ := by
      obtain ⟨b, a'⟩ := r
      cases b with
      | false =>
        unfold core.bool.Bool.then
        rw [ite_eq_right (by simp), bind_ok, WP.spec_ok]; intro _ h; cases h
      | true =>
        obtain ⟨valid, h1, h2, h3⟩ := hr rfl
        have hf : (Arena.free a').length = a'.hi.val - a'.lo.val := Arena.free_length valid
        have h1 : n.val ≤ (Arena.free a').length := h1
        obtain ⟨i, e, hi, -⟩ := ok_of_spec (U32.sub_spec (x := a'.hi) (y := a'.lo) valid.1)
        obtain ⟨j, e', hj, -⟩ := ok_of_spec (Usize.sub_spec (x := UScalar.cast .Usize i) (y := 0#usize) (by simp))
        have hj : j.val = i.val - 0 := by rw [← U32.cast_Usize_val_eq i]; exact hj
        show Std.bind (Std.bind (Std.bind (Std.bind (a'.hi - a'.lo) _) _) _) _ ⦃ _ ⦄
        rw [e, bind_ok, bind_ok]
        show Std.bind (Std.bind (UScalar.cast .Usize i - 0#usize) _) _ ⦃ _ ⦄
        rw [e', bind_ok, bind_ok, WP.spec_ok]
        intro room e
        cases e
        exact ⟨valid, by omega, by show j.val ≤ (Arena.free a').length; omega, h2, h3⟩
    show view.arena.Arena.Insts.LazeViewValidClaimed.grow a 0#usize n ⦃ _ ⦄
    unfold view.arena.Arena.Insts.LazeViewValidClaimed.grow view.arena.Arena.grow_free view.arena.Arena.free_len
    obtain ⟨i, e, hi⟩ := ok_of_spec (Usize.add_spec (x := 0#usize) (y := n) (by simp; scalar_tac))
    have hi : i = n := UScalar.eq_of_val_eq (by rw [hi]; exact Nat.zero_add _)
    subst hi
    obtain ⟨j, e', hj, -⟩ := ok_of_spec (U32.sub_spec (x := a.hi) (y := a.lo) h.1)
    rw [e, bind_ok, e', bind_ok, bind_ok]
    have hf := Arena.free_length h
    refine WP.spec_bind (Pₘ := fun r => r.1 = true → Arena.Grown a i.val r.2) ?_ grown
    have hj' := U32.cast_Usize_val_eq j
    split
    · rename_i hle
      have hle : i.val ≤ (UScalar.cast .Usize j).val := hle
      exact (WP.spec_ok _).2 fun _ => ⟨h, by simp only; omega, Nat.le_refl _, fun _ _ => rfl⟩
    · rename_i hle
      have hle : ¬i.val ≤ (UScalar.cast .Usize j).val := hle
      rw [lift, bind_ok]
      have := Arena.grow_spec h (UScalar.cast .U64 i) (by rw [u64_of_usize]; omega)
      rwa [u64_of_usize] at this

end laze
