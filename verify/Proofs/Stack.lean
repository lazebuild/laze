import Proofs.Read

/-! The stack of a walk: the frames that it goes back to. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.walk (Frame Stack)

theorem index_eq {n : Usize} {a : Array Frame n} {i : Usize} {f : Frame} (h : a.val[i.val]? = some f) : Array.index_usize a i = ok f := by
  obtain ⟨hi, h⟩ := List.getElem?_eq_some_iff.1 h
  obtain ⟨x, e, hx⟩ := ok_of_spec (Array.index_usize_spec a i hi)
  rw [e, hx, h]

theorem update_eq {n : Usize} {a : Array Frame n} {i : Usize} (f : Frame) (h : i.val < n.val) :
    ∃ b, Array.update a i f = ok b ∧ ∀ j : Nat, b.val[j]? = if j = i.val then some f else a.val[j]? := by
  obtain ⟨b, e, hb⟩ := ok_of_spec (Array.update_spec a i f (by simpa using h))
  refine ⟨b, e, fun j => ?_⟩
  rw [hb, Array.set_val_eq, List.getElem?_set]
  have := a.property
  split <;> split <;> first | rfl | omega | (split <;> first | rfl | omega)

/-- The frame at the index `i` of a stack, from the bottom. -/
def slot (s : Stack) (i : Nat) : Option Frame :=
  if i < 8 then s.near.val[i]? else s.far.bind (·.val[i - 8]?)

/-- `s` has the frames `gs`, with the top first. -/
def Stacks (s : Stack) (gs : List Frame) : Prop :=
  s.len.val = gs.length ∧ ∀ i, i < gs.length → slot s i = gs.reverse[i]?

theorem top {s : Stack} {gs : List Frame} {f : Frame} (len : s.len.val = gs.length + 1) (top : slot s gs.length = some f)
    (rest : ∀ i, i < gs.length → slot s i = gs.reverse[i]?) : Stacks s (f :: gs) := by
  refine ⟨len, fun i hi => ?_⟩
  rw [List.reverse_cons]
  by_cases h : i < gs.length
  · rw [rest i h, List.getElem?_append_left (by simpa using h)]
  · obtain rfl : i = gs.length := by simp at hi; omega
    rw [top, List.getElem?_append_right (by simp), List.length_reverse, Nat.sub_self]; rfl

theorem Stacks.push {s : Stack} {gs : List Frame} (h : Stacks s gs) (f : Frame) (room : gs.length < 64) :
    ∃ s', Stack.push s f = ok s' ∧ Stacks s' (f :: gs) := by
  obtain ⟨len, get⟩ := h
  have near : view.walk.NEAR = 8#usize := by rw [view.walk.NEAR]
  obtain ⟨n, en, hn⟩ := ok_of_spec (Usize.add_spec (x := s.len) (y := 1#usize) (by show s.len.val + 1 ≤ _; scalar_tac))
  have hn : n.val = s.len.val + 1 := hn
  rw [Stack.push, near]
  by_cases few : s.len.val < 8
  · obtain ⟨b, eb, hb⟩ := update_eq (a := s.near) (i := s.len) f few
    rw [ite_eq_left (show s.len < 8#usize from few), eb, bind_ok, bind_ok]
    refine ⟨_, by show Std.bind (s.len + 1#usize) _ = _; rw [en, bind_ok], top (by show n.val = _; omega) ?_ fun i hi => ?_⟩
    · unfold slot; rw [ite_eq_left (by omega)]
      dsimp only; rw [hb, ite_eq_left len.symm]
    · rw [← get i hi]; unfold slot
      split
      · dsimp only; rw [hb, ite_eq_right (by omega)]
      · rfl
  · obtain ⟨k, ek, hk, -⟩ := ok_of_spec (Usize.sub_spec (x := s.len) (y := 8#usize) (by show 8 ≤ _; omega))
    have hk : k.val = s.len.val - 8 := hk
    have far : ∃ far : Array Frame 56#usize, (if Option.isNone s.far then ok (some (Array.repeat 56#usize view.walk.EMPTY)) else ok s.far) = ok (some far) ∧
        ∀ i, 8 ≤ i → i < gs.length → slot s i = far.val[i - 8]? := by
      cases hf : s.far with
      | none =>
        refine ⟨Array.repeat 56#usize view.walk.EMPTY, ite_eq_left (c := Option.isNone none = true) rfl, fun i hi hl => ?_⟩
        have := get i hl
        unfold slot at this
        rw [ite_eq_right (by omega), hf, List.getElem?_eq_getElem (by simpa using hl)] at this
        cases this
      | some far =>
        refine ⟨far, ite_eq_right (c := Option.isNone (some far) = true) (by simp), fun i hi _ => ?_⟩
        unfold slot; rw [ite_eq_right (by omega), hf]; rfl
    obtain ⟨far, ef, hfar⟩ := far
    obtain ⟨b, eb, hb⟩ := update_eq (a := far) (i := k) f (by show k.val < 56; omega)
    rw [ite_eq_right (show ¬s.len < 8#usize from few)]
    refine ⟨{ near := s.near, far := some b, len := n }, ?_, top (by show n.val = _; omega) ?_ fun i hi => ?_⟩
    · show Std.bind (Std.bind (if Option.isNone s.far then ok (some (Array.repeat 56#usize view.walk.EMPTY)) else ok s.far) _) _ = _
      rw [ef, bind_ok]
      show Std.bind (Std.bind (s.len - 8#usize) _) _ = _
      rw [ek, bind_ok, eb, bind_ok, bind_ok]
      show Std.bind (s.len + 1#usize) _ = _
      rw [en, bind_ok]
    · unfold slot; rw [ite_eq_right (by omega)]
      show b.val[gs.length - 8]? = _
      rw [hb, ite_eq_left (by omega)]
    · by_cases low : i < 8
      · rw [← get i hi]; unfold slot; rw [ite_eq_left low, ite_eq_left low]
      · rw [← get i hi, hfar i (by omega) hi]; unfold slot; rw [ite_eq_right low]
        show b.val[i - 8]? = _
        rw [hb, ite_eq_right (by omega)]

theorem Stacks.pop_none {s : Stack} (h : Stacks s []) : Stack.pop s = ok (none, s) := by
  have : s.len = 0#usize := UScalar.eq_of_val_eq h.1
  rw [Stack.pop, ite_eq_left this]

theorem Stacks.pop {s : Stack} {g : Frame} {gs : List Frame} (h : Stacks s (g :: gs)) :
    ∃ s', Stack.pop s = ok (some g, s') ∧ Stacks s' gs := by
  obtain ⟨len, get⟩ := h
  have near : view.walk.NEAR = 8#usize := by rw [view.walk.NEAR]
  have len : s.len.val = gs.length + 1 := len
  obtain ⟨n, en, hn, -⟩ := ok_of_spec (Usize.sub_spec (x := s.len) (y := 1#usize) (by show 1 ≤ _; omega))
  have hn : n.val = s.len.val - 1 := hn
  have top := get gs.length (by simp)
  rw [List.reverse_cons, List.getElem?_append_right (by simp), List.length_reverse, Nat.sub_self] at top
  have rest : Stacks { s with len := n } gs := by
    refine ⟨by show n.val = _; omega, fun i hi => (get i (by simp; omega)).trans ?_⟩
    rw [List.reverse_cons, List.getElem?_append_left (by simpa using hi)]
  refine ⟨_, ?_, rest⟩
  rw [Stack.pop, ite_eq_right (fun h => by rw [h] at len; exact absurd len (by simp)), en, bind_ok, near]
  unfold slot at top
  by_cases few : gs.length < 8
  · rw [ite_eq_left few] at top
    rw [ite_eq_left (show n < 8#usize by show n.val < 8; omega), index_eq (f := g) (by rw [show n.val = gs.length by omega]; exact top), bind_ok]
  · rw [ite_eq_right few] at top
    rw [ite_eq_right (show ¬n < 8#usize by show ¬n.val < 8; omega)]
    cases hf : s.far with
    | none => rw [hf] at top; cases top
    | some far =>
      rw [hf] at top
      obtain ⟨k, ek, hk, -⟩ := ok_of_spec (Usize.sub_spec (x := n) (y := 8#usize) (by show 8 ≤ _; omega))
      have hk : k.val = n.val - 8 := hk
      dsimp only
      rw [ek, bind_ok, index_eq (f := g) (by rw [show k.val = gs.length - 8 by omega]; exact top), bind_ok]

end laze
