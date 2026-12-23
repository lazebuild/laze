import Proofs.Key
import Spec.Checks

/-! What the spec checks of a value, by its form: its own bytes, then its parts in order. -/

namespace laze
open Spec (Schemas Mem Node Ty Read check drop given_some)

variable {l : Schemas} {m : Mem}

/-- `g` at each of `left` offsets, which are `size` apart, from `off` on. -/
def each (g : Nat → Read Unit) (size : Nat) : Nat → Nat → Read Unit
  | 0, _ => pure ()
  | left + 1, off => do g off; each g size left (off + size)

theorem each_eq {g : Nat → Read Unit} {size len off : Nat} :
    ((List.range len).forM fun k => g (off + k * size)) = each g size len off := by
  induction len generalizing off with
  | zero => rfl
  | succ len ih =>
    rw [List.range_succ_eq_map, List.forM_eq_forM, List.forM_cons, List.forM_map, each, ← ih, Nat.zero_mul, Nat.add_zero]
    simp only [Nat.succ_eq_add_one, Nat.add_mul, Nat.one_mul, List.forM_eq_forM, Nat.add_assoc, Nat.add_comm size]

theorem each_pure {g : Nat → Read Unit} {size len off : Nat} (h : ∀ off, g off = pure ()) : each g size len off = pure () := by
  induction len generalizing off with
  | zero => rfl
  | succ len ih => rw [each, h, pure_bind, ih]

theorem drop_mapM {α β} {f : α → Read β} {xs : List α} : drop (xs.mapM f) = xs.forM fun x => drop (f x) := by
  induction xs with
  | nil => simp [drop]
  | cons x xs ih => rw [Spec.drop_mapM_cons, ih, List.forM_eq_forM, List.forM_cons]

theorem drop_bind {α β} {x : Read α} {f : α → Read β} : drop (x >>= f) = x >>= fun a => drop (f a) := by
  simp only [drop, bind_assoc]

theorem drop_pure {α} {a : α} : drop (pure a : Read α) = pure () := pure_bind ..

theorem drop_fail {α c o} : drop (Spec.fail c o : Read α) = Spec.fail c o := rfl

theorem drop_ite {α} {c : Prop} [Decidable c] {x y : Read α} : drop (if c then x else y) = if c then drop x else drop y := by
  split <;> rfl

theorem bind_unit {α} {x : Read α} : (x >>= fun _ => pure ()) = drop x := rfl

variable {t t' : Ty} {d : Node} {off level : Nat}

theorem check_text (h : l.data t = some (t', d)) (hs : d.shape = .leaf) (hk : d.kind = .string ∨ d.kind = .trusted) :
    check l m t off level = text m off := by
  have hf : d.form = some .text := by rcases hk with hk | hk <;> simp [Node.form, hs, hk]
  unfold check
  rw [Spec.value, h]
  simp only [given_some, pure_bind, hf, drop, bind_assoc, text]
  congr 1; funext ⟨ptr, n⟩
  dsimp only
  split <;> rfl

theorem check_leaf (h : l.data t = some (t', d)) (hs : d.shape = .leaf ∨ ∃ c, d.shape = .labels c)
    (hk : d.kind ≠ .string ∧ d.kind ≠ .trusted) {form : Spec.Form} (hf : d.form = some form) (hv : d.Parts l t'.place form) :
    check l m t off level = leaf m d off := by
  unfold check
  rw [Spec.value, h]
  simp only [given_some, pure_bind, hf]
  obtain ⟨kind, plain, height, align, size, shape⟩ := d
  dsimp only at hs hk hv ⊢
  rcases hs with rfl | ⟨count, rfl⟩ <;> cases kind <;> simp only [Node.form, Spec.Kind.bits, Option.map_some, Option.map_none,
    Option.some.injEq, reduceCtorEq] at hf <;> subst hf
  all_goals try exact absurd rfl hk.1
  all_goals try exact absurd rfl hk.2
  all_goals simp only [drop_ite, drop_pure, drop_fail, fail_bind, leaf, shapeLen]
  all_goals try rfl
  rw [List.getElem?_replicate]
  by_cases hc : count ≤ m.uint off size
  · simp [hc, Nat.not_lt.2 hc, drop_fail]
  · simp [hc, Nat.lt_of_not_le hc, drop_pure]

/-- What is checked of a list or a map: its region and, if it has elements, their first region root,
which is `start` into the region and at `level`. -/
def region (m : Mem) (off : Nat) (e : Node) (n : Node) (start level : Nat) : Read (Nat × Nat) := do
  let (ptr, len) ← Spec.items m off e.size e.align
  if 0 < len then Spec.deep n (ptr + start) level
  return (ptr, len)

theorem check_list (h : l.data t = some (t', d)) {i : Nat} (hf : d.form = some (.list i)) {e : Node}
    (he : l.node ⟨t'.place, i⟩ = some e) :
    check l m t off level = (do
      let (ptr, len) ← region m off e e 0 (level + 1)
      each (check l m ⟨t'.place, i⟩ · (level + 1)) e.size len ptr) := by
  unfold check
  rw [Spec.value, h]
  simp only [given_some, pure_bind, hf, he, bind_assoc, region]
  rw [drop_bind]
  congr 1; funext ⟨ptr, len⟩
  simp only [drop_ite, drop_bind, drop_pure, bind_unit, drop_mapM, ite_bind, bind_assoc, pure_bind, Nat.add_zero]
  rw [each_eq (g := fun off => drop (Spec.value l m ⟨t'.place, i⟩ off (level + 1)))]

theorem check_array (h : l.data t = some (t', d)) {i len : Nat} (hf : d.form = some (.array i len)) {e : Node}
    (he : l.node ⟨t'.place, i⟩ = some e) :
    check l m t off level = each (check l m ⟨t'.place, i⟩ · (level + 1)) e.size len off := by
  unfold check
  rw [Spec.value, h]
  simp only [given_some, pure_bind, hf, he]
  rw [← each_eq, drop_bind]
  simp only [drop_pure, bind_unit, drop_mapM]

theorem check_box (h : l.data t = some (t', d)) {i : Nat} (hf : d.form = some (.box i)) {e : Node}
    (he : l.node ⟨t'.place, i⟩ = some e) :
    check l m t off level = (do
      let ptr ← boxed m off e.size e.align
      Spec.deep e ptr level
      check l m ⟨t'.place, i⟩ ptr level) := by
  unfold check
  rw [Spec.value, h]
  simp only [given_some, pure_bind, hf, he, boxed, drop_ite, drop_bind, drop_pure, drop_fail, bind_unit, fail_bind, ite_bind, bind_assoc]

theorem check_cases (h : l.data t = some (t', d)) {ps : List (Option Nat)} {size add : Nat} (hf : d.form = some (.cases ps size add)) :
    check l m t off level = (do
      let c ← (if ps.length ≤ m.uint off size then Spec.fail .badDiscriminant off else pure (m.uint off size) : Read Nat)
      match (ps[c]?).join with
      | none => pure ()
      | some i => do
        Spec.deep (← Spec.given (l.node ⟨t'.place, i⟩)) (off + d.align) (level + add)
        check l m ⟨t'.place, i⟩ (off + d.align) (level + add)) := by
  unfold check
  rw [Spec.value, h]
  simp only [given_some, pure_bind, hf]
  by_cases hc : ps.length ≤ m.uint off size
  · rw [ite_eq_left hc, List.getElem?_eq_none hc]; rfl
  · rw [ite_eq_right hc, pure_bind, List.getElem?_eq_getElem (Nat.lt_of_not_le hc)]
    cases ps[m.uint off size]'(Nat.lt_of_not_le hc) with
    | none => rfl
    | some i => simp only [Option.join_some, drop_bind, drop_pure, bind_unit]

/-! ## Maps -/

/-- What is checked of an entry of a map. `after` is whether there is one before it. -/
def entry (l : Schemas) (m : Mem) (place : Nat) (k v : Spec.Field) (kind : Spec.Kind) (size level : Nat) (after : Bool) (off : Nat) :
    Read Unit := do
  check l m ⟨place, k.type⟩ off level
  if after ∧ ¬Spec.less kind (keyAt m kind (off - size)) (keyAt m kind off) then Spec.fail .unsortedMap off
  check l m ⟨place, v.type⟩ (off + v.offset) level

/-- What is checked of `left` entries. -/
def entries (l : Schemas) (m : Mem) (place : Nat) (k v : Spec.Field) (kind : Spec.Kind) (size level : Nat) (after : Bool) :
    Nat → Nat → Read Unit
  | 0, _ => pure ()
  | left + 1, off => do
    entry l m place k v kind size level after off
    each (entry l m place k v kind size level true) size left (off + size)

theorem entries_true {place : Nat} {k v : Spec.Field} {kind : Spec.Kind} {size left : Nat} :
    entries l m place k v kind size level true left off = each (entry l m place k v kind size level true) size left off := by
  cases left <;> rfl

/-- A key is a leaf, of the size of its kind. -/
theorem key_leaf {p : Nat} {n : Node} (h : l.build p n = some n) (base : ∀ b, n.shape ≠ .base b) (hk : n.kind.isKey) :
    n.shape = .leaf ∧ n.height = 0 ∧ n.size = if n.kind = .string then 8 else n.kind.bits.getD 0 := by
  obtain ⟨kind, plain, height, align, size, shape⟩ := n
  unfold Schemas.build at h
  split at h
  all_goals simp only [] at *
  all_goals subst_vars
  all_goals try exact absurd rfl (base _)
  all_goals try exact absurd hk (by decide)
  all_goals simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.pure_def, Option.some.injEq, Node.mk.injEq,
    reduceCtorEq] at h
  · obtain ⟨-, -, rfl, -, rfl, -⟩ := h; exact ⟨rfl, rfl, rfl⟩
  · obtain ⟨n, hn, -, -, rfl, -, rfl, -⟩ := h
    refine ⟨rfl, rfl, ?_⟩
    rw [ite_eq_right (by rintro rfl; cases hn), hn]; rfl

theorem value_key (wf : l.WellFormed) {n : Node} (h : l.node t = some n) (hk : n.kind.isKey) :
    Spec.value l m t off level = (do check l m t off level; pure (keyAt m n.kind off)) := by
  obtain ⟨t', d, data, hd, base, e⟩ := wf.data h
  have kind : d.kind = n.kind := by rw [e]
  rw [← kind] at hk ⊢
  obtain ⟨leaf, -, -⟩ := key_leaf (wf.build hd) base hk
  unfold check
  rw [Spec.value, data]
  simp only [given_some, pure_bind, Node.form, leaf]
  cases hd : d.kind <;> rw [hd] at hk <;> try exact absurd hk (by decide)
  all_goals simp only [Spec.Kind.bits, Option.map_some, given_some, pure_bind, keyAt, Option.getD_some, drop_ite, drop_bind,
    drop_pure, drop_fail, ite_bind, fail_bind, bind_assoc, items_bind]

/-- The first of `before` has the key of the entry before the one at `off`, if there is one. -/
def Before (m : Mem) (kind : Spec.Kind) (size : Nat) (after : Bool) (off : Nat) (before : List Spec.Value) : Prop :=
  if after then ∃ x rest, before = .list [keyAt m kind (off - size), x] :: rest else before = []

theorem check_entries (wf : l.WellFormed) {place : Nat} {k v : Spec.Field} {n : Node} (h : l.node ⟨place, k.type⟩ = some n)
    (hk : n.kind.isKey) {size len ptr : Nat} {after : Bool} {before : List Spec.Value} (hb : Before m n.kind size after ptr before) :
    drop ((List.range len).foldlM (fun before i => do
      let key ← Spec.value l m ⟨place, k.type⟩ (ptr + i * size) level
      if ¬Spec.above n.kind key before then Spec.fail .unsortedMap (ptr + i * size)
      return .list [key, ← Spec.value l m ⟨place, v.type⟩ (ptr + i * size + v.offset) level] :: before) before) =
      entries l m place k v n.kind size level after len ptr := by
  induction len generalizing ptr after before with
  | zero => rfl
  | succ len ih =>
    have above : (Spec.above n.kind (keyAt m n.kind ptr) before = true) ↔
        ¬(after = true ∧ ¬Spec.less n.kind (keyAt m n.kind (ptr - size)) (keyAt m n.kind ptr) = true) := by
      cases after
      · rw [show before = [] from hb]; simp [Spec.above]
      · obtain ⟨x, rest, rfl⟩ := hb; simp [Spec.above]
    rw [List.range_succ_eq_map, List.foldlM_cons, drop_bind, entries, entry, ← entries_true]
    simp only [List.foldlM_map, Nat.zero_mul, Nat.add_zero, value_key wf h hk, bind_assoc, pure_bind]
    congr 1; funext _
    by_cases ha : Spec.above n.kind (keyAt m n.kind ptr) before = true
    · rw [ite_eq_right (not_not.2 ha), ite_eq_right (above.1 ha), bind_assoc, check, drop, bind_assoc]
      congr 1; funext x
      rw [pure_bind, pure_bind, ← ih (after := true) ⟨x, before, by rw [Nat.add_sub_cancel]⟩]
      simp only [value_key wf h hk, bind_assoc, pure_bind, Nat.succ_eq_add_one, Nat.add_mul, Nat.one_mul, Nat.add_assoc,
        Nat.add_comm size]
    · rw [ite_eq_left ha, ite_eq_left (not_not.1 (mt above.2 ha))]; rfl

theorem check_map (wf : l.WellFormed) (h : l.data t = some (t', d)) {i : Nat} (hf : d.form = some (.map i)) {e nk nv : Node}
    {k v : Spec.Field} {cs : List Spec.Check} (he : l.node ⟨t'.place, i⟩ = some e) (hs : e.shape = .record [k, v] cs)
    (hk : l.node ⟨t'.place, k.type⟩ = some nk) (key : nk.kind.isKey) (hv : l.node ⟨t'.place, v.type⟩ = some nv) :
    check l m t off level = (do
      let (ptr, len) ← region m off e nv v.offset (level + 1)
      entries l m t'.place k v nk.kind e.size (level + 1) false len ptr) := by
  unfold check
  rw [Spec.value, h]
  simp only [given_some, pure_bind, hf, he, bind_assoc, region, hs, hk, hv]
  rw [drop_bind]
  congr 1; funext ⟨ptr, len⟩
  simp only [drop_ite, drop_bind, drop_pure, bind_unit, ite_bind, bind_assoc, pure_bind]
  rw [← check_entries wf hk key (after := false) (before := []) rfl]

end laze
