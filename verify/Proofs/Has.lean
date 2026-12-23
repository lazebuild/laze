import Proofs.Entries

/-! What the spec reads at a view, by the form of the value: its bits, or its parts and where they are. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.read (View)
open Spec (Schemas Node Value Read)

/-- The value at `w` is `x`, as the spec reads the type `t`. -/
structure Has (l : Schemas) (t : Spec.Ty) (w : View) (x : Value) : Prop where
  small : w.mem.length ≤ U32.max
  within : ∃ n, l.node t = some n ∧ n.kind.hasValues ∧ w.off.val + n.size ≤ w.mem.length
  value : ∃ level, Gets (Spec.value l (mem w.mem) t w.off.val level) x

/-- `xs` are the elements of the type `t` from `ptr` on. -/
structure Elems (l : Schemas) (t : Spec.Ty) (m : Slice U8) (ptr : Nat) (xs : List Value) : Prop where
  small : m.length ≤ U32.max
  within : ∃ e, l.node t = some e ∧ e.kind.hasValues ∧ ptr + xs.length * e.size ≤ m.length ∧
    ∀ i (hi : i < xs.length), ∃ level, Gets (Spec.value l (mem m) t (ptr + i * e.size) level) xs[i]

set_option hygiene false in
/-- Goes to what the spec reads of the form that `ends` gives. -/
local macro "read_form" : tactic => `(tactic| (
  obtain ⟨level, h⟩ := h.value
  rw [Spec.value, ends.1] at h
  simp only [Spec.given_some, pure_bind, ends.2] at h))

namespace Has
variable {l : Schemas} {t t' : Spec.Ty} {d : Node} {w : View} {x : Value}

theorem parts (h : Has l t w x) (wf : l.WellFormed) {form : Spec.Form} (ends : l.Ends t t' d form) :
    d.Parts l t'.place form ∧ w.off.val + d.size ≤ w.mem.length := by
  obtain ⟨n, hn, values, within⟩ := h.within
  obtain ⟨parts, size⟩ := ends.parts wf hn values
  exact ⟨parts, by rw [size]; exact within⟩

theorem bits (h : Has l t w x) {size : Nat} (ends : l.Ends t t' d (.bits size)) : x = .bits ((mem w.mem).uint w.off.val size) := by
  read_form
  exact h.pure

theorem bool (h : Has l t w x) (ends : l.Ends t t' d .bool) :
    x = .bits ((mem w.mem).uint w.off.val 1) ∧ (mem w.mem).uint w.off.val 1 ≤ 1 := by
  read_form
  obtain ⟨hb, h⟩ := h.check
  exact ⟨h.pure, by omega⟩

theorem char (h : Has l t w x) (ends : l.Ends t t' d .char) :
    x = .bits ((mem w.mem).uint w.off.val 4) ∧ ((mem w.mem).uint w.off.val 4).isValidChar := by
  read_form
  obtain ⟨hc, h⟩ := h.check
  exact ⟨h.pure, not_not.1 hc⟩

theorem flags (h : Has l t w x) {count : Nat} (ends : l.Ends t t' d (.flags count)) :
    x = .bits ((mem w.mem).uint w.off.val d.size) ∧ (mem w.mem).uint w.off.val d.size < 2 ^ count := by
  read_form
  obtain ⟨hb, h⟩ := h.check
  exact ⟨h.pure, by omega⟩

theorem text (h : Has l t w x) (ends : l.Ends t t' d .text) :
    let ptr := (mem w.mem).uint w.off.val 4; let n := (mem w.mem).uint (w.off.val + 4) 4
    x = .string ((mem w.mem).bytes ptr n) ∧ ptr + n ≤ w.mem.length ∧
      (ByteArray.mk ((mem w.mem).bytes ptr n).toArray).validateUTF8 := by
  read_form
  obtain ⟨r, hr, h⟩ := h.bind
  obtain ⟨rfl, within⟩ := hr.items
  obtain ⟨hu, h⟩ := h.check
  exact ⟨h.pure, by simpa using within, not_not.1 hu⟩

theorem list (h : Has l t w x) (wf : l.WellFormed) {i : Nat} (ends : l.Ends t t' d (.list i)) :
    ∃ xs, x = .list xs ∧ xs.length = (mem w.mem).uint (w.off.val + 4) 4 ∧
      Elems l ⟨t'.place, i⟩ w.mem ((mem w.mem).uint w.off.val 4) xs := by
  obtain ⟨-, -, e, he⟩ := (h.parts wf ends).1
  obtain ⟨he, values⟩ := Spec.part_eq_some.1 he
  have small := h.small
  read_form
  simp only [Spec.given_some, pure_bind, he] at h
  obtain ⟨r, hr, h⟩ := h.bind
  obtain ⟨rfl, within⟩ := hr.items
  have rest {s : Read Value} (hs : s = (do
      let xs ← (List.range ((mem w.mem).uint (w.off.val + 4) 4)).mapM fun k =>
        Spec.value l (mem w.mem) ⟨t'.place, i⟩ ((mem w.mem).uint w.off.val 4 + k * e.size) (level + 1)
      return .list xs)) (h : Gets s x) : ∃ xs, x = .list xs ∧ xs.length = (mem w.mem).uint (w.off.val + 4) 4 ∧
      Elems l ⟨t'.place, i⟩ w.mem ((mem w.mem).uint w.off.val 4) xs := by
    subst hs
    obtain ⟨xs, hx, h⟩ := h.bind
    obtain ⟨len, get⟩ := hx.range
    exact ⟨xs, h.pure, len, small, e, he, values, by rw [len]; exact within, fun i hi => ⟨_, get i hi⟩⟩
  dsimp only at h
  split at h
  · obtain ⟨_, -, h⟩ := h.bind; exact rest rfl h
  · exact rest rfl h

/-- The entries of a map are a list of the entry type, whose keys ascend. -/
theorem map (h : Has l t w x) (wf : l.WellFormed) {i : Nat} (ends : l.Ends t t' d (.map i)) :
    ∃ e k v nk nv, l.node ⟨t'.place, i⟩ = some e ∧ IsEntry l t'.place e k v nk nv ∧ ∃ es : List Spec.Entry,
      x = .list (es.map Spec.Entry.value).reverse ∧ es.length = (mem w.mem).uint (w.off.val + 4) 4 ∧ Spec.Ascending nk.kind es ∧
        Elems l ⟨t'.place, i⟩ w.mem ((mem w.mem).uint w.off.val 4) (es.map Spec.Entry.value).reverse := by
  obtain ⟨e, k, v, nk, nv, part, entry⟩ := map_entry wf (h.parts wf ends).1
  obtain ⟨he, values⟩ := Spec.part_eq_some.1 part
  obtain ⟨cs, shape⟩ := entry.shape
  have small := h.small
  read_form
  simp only [Spec.given_some, pure_bind, he, shape, entry.key.1, entry.value.1] at h
  refine ⟨e, k, v, nk, nv, he, entry, ?_⟩
  obtain ⟨r, hr, h⟩ := h.bind
  obtain ⟨rfl, within⟩ := hr.items
  have value (off : Nat) : Spec.value l (mem w.mem) ⟨t'.place, i⟩ off level = (do
      let a ← Spec.value l (mem w.mem) ⟨t'.place, k.type⟩ off (level + 1)
      let b ← Spec.value l (mem w.mem) ⟨t'.place, v.type⟩ (off + v.offset) (level + 1)
      return .list [a, b]) := by
    have data : l.data ⟨t'.place, i⟩ = some (⟨t'.place, i⟩, e) := Schemas.data_self (left := 257) he (by simp [shape])
    rw [Spec.value, data]
    simp only [Spec.given_some, pure_bind, show e.form = some (.fields [k, v]) by simp [Node.form, shape], List.mapM_cons, List.mapM_nil,
      bind_assoc, entry.start, Nat.add_zero]
  have rest {s : Read Value} (hs : s = (do
      let ys ← (List.range ((mem w.mem).uint (w.off.val + 4) 4)).foldlM (fun before i => do
        let off := (mem w.mem).uint w.off.val 4 + i * e.size
        let key ← Spec.value l (mem w.mem) ⟨t'.place, k.type⟩ off (level + 1)
        if ¬Spec.above nk.kind key before then Spec.fail .unsortedMap off
        return .list [key, ← Spec.value l (mem w.mem) ⟨t'.place, v.type⟩ (off + v.offset) (level + 1)] :: before) []
      return .list ys.reverse)) (h : Gets s x) : ∃ es : List Spec.Entry, x = .list (es.map Spec.Entry.value).reverse ∧
      es.length = (mem w.mem).uint (w.off.val + 4) 4 ∧ Spec.Ascending nk.kind es ∧
        Elems l ⟨t'.place, i⟩ w.mem ((mem w.mem).uint w.off.val 4) (es.map Spec.Entry.value).reverse := by
    subst hs
    obtain ⟨ys, hy, h⟩ := h.bind
    obtain ⟨es, rfl, len, asc, get⟩ := hy.entries (kind := nk.kind)
      (P := fun j => Gets (Spec.value l (mem w.mem) ⟨t'.place, i⟩ ((mem w.mem).uint w.off.val 4 + j * e.size) level)) fun before j r h => by
        obtain ⟨en, hr, above, h⟩ := h.entry
        exact ⟨en, hr, not_not.1 above, by rw [value]; exact h⟩
    refine ⟨es, h.pure, len, asc, small, e, he, values, ?_, fun i hi => ⟨level, get i hi⟩⟩
    rw [List.length_reverse, List.length_map, len]; exact within
  dsimp only at h
  split at h
  · obtain ⟨_, -, h⟩ := h.bind; exact rest rfl h
  · exact rest rfl h

theorem array (h : Has l t w x) (wf : l.WellFormed) {i len : Nat} (ends : l.Ends t t' d (.array i len)) :
    ∃ xs, x = .list xs ∧ xs.length = len ∧ Elems l ⟨t'.place, i⟩ w.mem w.off.val xs := by
  obtain ⟨⟨-, e, he, size, -, -⟩, within⟩ := h.parts wf ends
  obtain ⟨he, values⟩ := Spec.part_eq_some.1 he
  have small := h.small
  read_form
  simp only [Spec.given_some, pure_bind, he] at h
  obtain ⟨xs, hx, h⟩ := h.bind
  obtain ⟨len', get⟩ := hx.range
  exact ⟨xs, h.pure, len', small, e, he, values, by rw [len', ← size]; exact within, fun i hi => ⟨_, get i hi⟩⟩

theorem box (h : Has l t w x) (wf : l.WellFormed) {i : Nat} (ends : l.Ends t t' d (.box i)) :
    ∃ y, x = .box y ∧ ∀ w' : View, w'.mem = w.mem → w'.off.val = (mem w.mem).uint w.off.val 4 → Has l ⟨t'.place, i⟩ w' y := by
  obtain ⟨-, -, e, he⟩ := (h.parts wf ends).1
  obtain ⟨he, values⟩ := Spec.part_eq_some.1 he
  have small := h.small
  read_form
  simp only [Spec.given_some, pure_bind, he] at h
  obtain ⟨-, h⟩ := h.check
  obtain ⟨_, hr, h⟩ := h.bind
  obtain ⟨_, -, h⟩ := h.bind
  obtain ⟨y, hy, h⟩ := h.bind
  refine ⟨y, h.pure, fun w' hm ho => ⟨by rw [hm]; exact small, ⟨e, he, values, by rw [hm, ho]; exact hr.region⟩, level, ?_⟩⟩
  rw [hm, ho]; exact hy

theorem fields (h : Has l t w x) (wf : l.WellFormed) {fs : List Spec.Field} (ends : l.Ends t t' d (.fields fs)) :
    ∃ xs, x = .list xs ∧ xs.length = fs.length ∧ ∀ i (hi : i < fs.length) (hi' : i < xs.length) (w' : View), w'.mem = w.mem →
      w'.off.val = w.off.val + fs[i].offset → Has l ⟨t'.place, fs[i].type⟩ w' xs[i] := by
  obtain ⟨parts, within⟩ := h.parts wf ends
  have small := h.small
  read_form
  obtain ⟨xs, hx, h⟩ := h.bind
  obtain ⟨len, get⟩ := hx.mapM
  refine ⟨xs, h.pure, len, fun i hi hi' w' hm ho => ?_⟩
  obtain ⟨e, he, inside, -⟩ := fields_within wf parts (List.getElem_mem hi)
  obtain ⟨he, values⟩ := Spec.part_eq_some.1 he
  exact ⟨by rw [hm]; exact small, ⟨e, he, values, by rw [hm, ho]; omega⟩, _, by rw [hm, ho]; exact get i hi hi'⟩

theorem cases (h : Has l t w x) (wf : l.WellFormed) {ps : List (Option Nat)} {size add : Nat} (ends : l.Ends t t' d (.cases ps size add)) :
    ∃ y, x = .case ((mem w.mem).uint w.off.val size) y ∧ match ps[(mem w.mem).uint w.off.val size]?, y with
      | some none, none => True
      | some (some i), some y => ∀ w' : View, w'.mem = w.mem → w'.off.val = w.off.val + d.align → Has l ⟨t'.place, i⟩ w' y
      | _, _ => False := by
  obtain ⟨parts, within⟩ := h.parts wf ends
  have small := h.small
  read_form
  cases hp : ps[(mem w.mem).uint w.off.val size]? with
  | none => rw [hp] at h; exact h.fail.elim
  | some p =>
    rw [hp] at h
    cases p with
    | none => exact ⟨none, h.pure, trivial⟩
    | some i =>
      obtain ⟨e, he, inside, -⟩ := case_within parts (List.mem_of_getElem? hp)
      obtain ⟨he, values⟩ := Spec.part_eq_some.1 he
      dsimp only at h
      rw [he] at h
      obtain ⟨_, -, h⟩ := h.bind
      obtain ⟨_, -, h⟩ := h.bind
      obtain ⟨y, hy, h⟩ := h.bind
      refine ⟨some y, h.pure, fun w' hm ho => ⟨by rw [hm]; exact small, ⟨e, he, values, by rw [hm, ho]; omega⟩, level + add, ?_⟩⟩
      rw [hm, ho]; exact hy

end Has
end laze
