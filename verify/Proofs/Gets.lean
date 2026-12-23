import Proofs.Visit
import Spec.Copy

/-! What a read of the spec gives, whatever regions were claimed before it. -/

open Aeneas Aeneas.Std Result

namespace laze
open Spec (Value Read)

/-- `s` gives `a` from some regions. -/
def Gets {α : Type} (s : Read α) (a : α) : Prop := ∃ used used', s used = some (.ok (a, used'))

namespace Gets
variable {α β : Type} {a : α} {b : β}

theorem bind {s : Read α} {f : α → Read β} (h : Gets (s >>= f) b) : ∃ a, Gets s a ∧ Gets (f a) b := by
  obtain ⟨used, used', h⟩ := h
  rw [bind_eq] at h
  cases hs : s used with
  | none => rw [hs] at h; cases h
  | some r =>
    rw [hs] at h
    rcases r with c | ⟨a, used₁⟩
    · cases h
    · exact ⟨a, ⟨_, _, hs⟩, ⟨_, _, h⟩⟩

theorem pure {b : α} (h : Gets (Pure.pure a : Read α) b) : b = a := by obtain ⟨_, _, h⟩ := h; cases h; rfl

theorem given {o : Option α} (h : Gets (Spec.given o) a) : o = some a := by
  obtain ⟨_, _, h⟩ := h
  cases o with
  | none => cases h
  | some a' => cases h; rfl

theorem fail {c off} (h : Gets (Spec.fail c off : Read α) a) : False := by obtain ⟨_, _, h⟩ := h; cases h

/-- A check that did not fail. -/
theorem check {c : Prop} [Decidable c] {code off} {f : β → Read α} {s : Read α} (h : Gets (if c then Spec.fail code off >>= f else s) a) :
    ¬c ∧ Gets s a := by
  split at h
  · exact (fail h).elim
  · exact ⟨‹_›, h⟩

theorem mapM {f : α → Read β} {xs : List α} {ys : List β} (h : Gets (xs.mapM f) ys) :
    ys.length = xs.length ∧ ∀ i (hi : i < xs.length) (hi' : i < ys.length), Gets (f xs[i]) ys[i] := by
  induction xs generalizing ys with
  | nil => cases pure h; exact ⟨rfl, fun _ hi => nomatch hi⟩
  | cons x xs ih =>
    rw [List.mapM_cons] at h
    obtain ⟨y, hy, h⟩ := h.bind
    obtain ⟨ys', hys, h⟩ := h.bind
    cases pure h
    obtain ⟨len, get⟩ := ih hys
    refine ⟨by simp [len], fun i hi hi' => ?_⟩
    cases i with
    | zero => exact hy
    | succ i => exact get i (Nat.lt_of_succ_lt_succ hi) (Nat.lt_of_succ_lt_succ hi')

theorem range {f : Nat → Read β} {n : Nat} {ys : List β} (h : Gets ((List.range n).mapM f) ys) :
    ys.length = n ∧ ∀ i (hi : i < ys.length), Gets (f i) ys[i] := by
  obtain ⟨len, get⟩ := h.mapM
  rw [List.length_range] at len
  refine ⟨len, fun i hi => ?_⟩
  have := get i (by rw [List.length_range, ← len]; exact hi) hi
  rwa [List.getElem_range] at this

theorem region {m : Spec.Mem} {off n align : Nat} {u : Unit} (h : Gets (Spec.region m off n align) u) : off + n ≤ m.size := by
  obtain ⟨_, _, h⟩ := h; exact (region_within h).1

theorem items {m : Spec.Mem} {off size align : Nat} {r : Nat × Nat} (h : Gets (Spec.items m off size align) r) :
    r = (m.uint off 4, m.uint (off + 4) 4) ∧ m.uint off 4 + m.uint (off + 4) 4 * size ≤ m.size := by
  rw [items_eq] at h
  split at h
  · exact (fail h).elim
  · obtain ⟨_, hr, h⟩ := h.bind; exact ⟨h.pure, hr.region⟩

/-- A key and a value, with a check between them. -/
theorem entry {key val : Read Value} {c : Value → Prop} [DecidablePred c] {code off} {before r : List Value}
    (h : Gets (do
      let k ← key
      if c k then Spec.fail code off
      return .list [k, ← val] :: before) r) :
    ∃ e : Spec.Entry, r = e.value :: before ∧ ¬c e.1 ∧ Gets (do let k ← key; let v ← val; return .list [k, v]) e.value := by
  obtain ⟨used, used', h⟩ := h
  rw [bind_eq] at h
  cases hk : key used with
  | none => rw [hk] at h; cases h
  | some r₁ =>
    rcases r₁ with e | ⟨k, used₁⟩ <;> rw [hk] at h
    · cases h
    dsimp only at h
    by_cases hc : c k
    · rw [ite_eq_left hc] at h; cases h
    · rw [ite_eq_right hc, bind_eq] at h
      cases hv : val used₁ with
      | none => rw [hv] at h; cases h
      | some r₂ =>
        rcases r₂ with e | ⟨v, used₂⟩ <;> rw [hv] at h
        · cases h
        · cases h
          refine ⟨(k, v), rfl, hc, used, used', ?_⟩
          rw [bind_eq, hk]; dsimp only; rw [bind_eq, hv]; rfl

/-- The entries of a map, the last one first. -/
theorem entries {kind : Spec.Kind} {step : List Value → Nat → Read (List Value)} {P : Nat → Value → Prop}
    (hs : ∀ before i r, Gets (step before i) r → ∃ e : Spec.Entry, r = e.value :: before ∧ Spec.above kind e.1 before ∧ P i e.value)
    {n : Nat} {ys : List Value} (h : Gets ((List.range n).foldlM step []) ys) :
    ∃ es : List Spec.Entry, ys = es.map Spec.Entry.value ∧ es.length = n ∧ Spec.Ascending kind es ∧
      ∀ i (hi : i < ys.reverse.length), P i ys.reverse[i] := by
  induction n generalizing ys with
  | zero => cases h.pure; exact ⟨[], rfl, rfl, trivial, nofun⟩
  | succ n ih =>
    rw [List.range_succ, List.foldlM_append] at h
    obtain ⟨before, hb, h⟩ := h.bind
    obtain ⟨es, rfl, len, asc, get⟩ := ih hb
    rw [List.foldlM_cons] at h
    obtain ⟨r, hr, h⟩ := h.bind
    cases h.pure
    obtain ⟨e, rfl, above, last⟩ := hs _ _ _ hr
    refine ⟨e :: es, rfl, by simp [len], ⟨above, asc⟩, fun i hi => ?_⟩
    simp only [List.reverse_cons]
    by_cases h : i < n
    · rw [List.getElem_append_left (by simpa [len] using h)]; exact get i (by simpa [len] using h)
    · obtain rfl : i = n := by simp [len] at hi; omega
      rw [List.getElem_append_right (by simp [len])]; simpa using last

end Gets

end laze
