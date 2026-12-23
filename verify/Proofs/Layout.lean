import Proofs.Parts

/-! What the nodes of a well formed list of schemas say of the parts of a value: each is inside the
value, and nests as deep as the value's node says. -/

namespace laze
open Spec (Schemas Node Field Check Kind)

variable {l : Schemas}

/-- The kind of a data node says which shape it has. -/
theorem shape_kind {p : Nat} {n : Node} (h : l.build p n = some n) (base : ∀ b, n.shape ≠ .base b) (values : n.kind.hasValues) :
    match n.kind with
    | .list | .map | .box | .option => ∃ i len, n.shape = .elem i len
    | .record | .tuple => ∃ fields checks, n.shape = .record fields checks
    | .variant | .result => ∃ cases size, n.shape = .variant cases size
    | .enum | .flags => ∃ count, n.shape = .labels count
    | _ => n.shape = .leaf := by
  obtain ⟨kind, plain, height, align, size, shape⟩ := n
  unfold Schemas.build at h
  split at h
  all_goals simp only [] at *
  all_goals subst_vars
  all_goals try exact absurd rfl (base _)
  all_goals try exact absurd values (by decide)
  all_goals try exact ⟨_, _, rfl⟩
  all_goals try exact ⟨_, rfl⟩
  all_goals try rfl
  · obtain ⟨n, hn, -⟩ := Option.bind_eq_some_iff.1 h
    cases kind <;> first | rfl | cases hn
  · cases h

/-- A list, a map or a variant adds a level. -/
theorem height_pos {p : Nat} {n : Node} (h : l.build p n = some n) (base : ∀ b, n.shape ≠ .base b)
    (hk : n.kind = .list ∨ n.kind = .map ∨ n.kind = .variant ∨ n.kind = .result) : 1 ≤ n.height := by
  obtain ⟨kind, plain, height, align, size, shape⟩ := n
  unfold Schemas.build at h
  split at h
  all_goals simp only [] at *
  all_goals subst_vars
  all_goals try exact absurd rfl (base _)
  all_goals try exact absurd hk (by decide)
  all_goals try simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.pure_def, Spec.guard_eq_some, Option.some.injEq,
    Spec.ofCases, Node.mk.injEq] at h
  · obtain ⟨_, -, -, -, hh, -⟩ := h; omega
  · obtain ⟨_, -, -, -, hh, -⟩ := h; omega
  · obtain ⟨e, -, h⟩ := h
    split at h
    · simp only [Option.bind_eq_some_iff, Option.some.injEq, Node.mk.injEq] at h
      obtain ⟨_, -, _, -, -, -, hh, -⟩ := h; omega
    · cases h
  · obtain ⟨_, -, _, -, -, -, hh, -⟩ := h; omega
  · obtain ⟨_, -, _, -, -, -, hh, -⟩ := h; omega
  · obtain ⟨_, h, -⟩ := h
    rcases hk with rfl | rfl | rfl | rfl <;> cases h
  · cases h

theorem record_height (wf : l.WellFormed) {t : Spec.Ty} {n : Node} (h : l.node t = some n) {fields : List Field} {checks : List Check}
    (hs : n.shape = .record fields checks) : 1 ≤ n.height := by
  obtain ⟨values, -⟩ := Node.checks_of_build (wf.build h) hs
  obtain ⟨_, hf, parts⟩ := Node.parts (wf.build h) (by simp [hs]) values
  cases Option.some.inj (hf.symm.trans (by simp [Node.form, hs] : n.form = some (.fields fields)))
  obtain ⟨-, ps, -, -, -, -, hh⟩ := parts
  omega

theorem size_lt (wf : l.WellFormed) {t : Spec.Ty} {n : Node} (h : l.node t = some n) : n.size < 2 ^ 28 := by
  simp only [Schemas.node, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
  obtain ⟨s, hs, hn⟩ := h
  obtain ⟨hp, rfl⟩ := Array.getElem?_eq_some_iff.1 hs
  exact wf.sizes _ hp n (Array.mem_of_getElem? hn)

/-- The discriminant is inside the value. -/
theorem disc_within {d : Node} {p : Nat} {ps : List (Option Nat)} {size add : Nat} (h : d.Parts l p (.cases ps size add)) :
    (size = 1 ∨ size = 2 ∨ size = 4) ∧ size ≤ d.size := by
  obtain ⟨hd, parts, -, ha, hz⟩ := h
  have least : size ≤ d.align := ha ▸ Spec.least_le_largest
  have := Spec.le_roundUp (n := d.align + Spec.largest (·.size) parts 0) (a := d.align) (Nat.le_trans (hd ▸ Spec.one_le_discSize _) least)
  exact ⟨hd ▸ Spec.discSize_eq _, by omega⟩

/-- The payload of a case is inside the value. -/
theorem case_within {d : Node} {p : Nat} {ps : List (Option Nat)} {size add : Nat} (h : d.Parts l p (.cases ps size add)) {i : Nat}
    (hi : some i ∈ ps) : ∃ e, l.part p i = some e ∧ d.align + e.size ≤ d.size ∧ e.align ≤ d.align := by
  obtain ⟨hd, parts, hp, ha, hs⟩ := h
  obtain ⟨e, he, part⟩ := (Spec.mapM_some hp).1 i (List.mem_filterMap.2 ⟨_, hi, rfl⟩)
  have hz : e.size ≤ Spec.largest (·.size) parts 0 := Spec.le_largest he
  have hl : e.align ≤ Spec.largest (·.align) parts size := Spec.le_largest he
  have pos : 1 ≤ d.align := ha ▸ Nat.le_trans (hd ▸ Spec.one_le_discSize _) Spec.least_le_largest
  have := Spec.le_roundUp (n := d.align + Spec.largest (·.size) parts 0) pos
  exact ⟨e, part, by omega, by omega⟩

theorem field_within {parts : List Node} {start : Nat} (h : ∀ e ∈ parts, 1 ≤ e.align) {i : Nat} (hi : i < parts.length)
    (ho : i < (Spec.offsets start parts).1.length) :
    (Spec.offsets start parts).1[i] + parts[i].size ≤ (Spec.offsets start parts).2 := by
  induction parts generalizing start i with
  | nil => cases hi
  | cons e es ih =>
    cases i with
    | zero => exact (Spec.le_offsets fun e he => h e (List.mem_cons_of_mem _ he)).1
    | succ i => exact ih (fun e he => h e (List.mem_cons_of_mem _ he)) (Nat.lt_of_succ_lt_succ hi) (Nat.lt_of_succ_lt_succ ho)

/-- The fields of a record are inside the value. -/
theorem fields_within (wf : l.WellFormed) {d : Node} {p : Nat} {fs : List Field} (h : d.Parts l p (.fields fs)) {f : Field} (hf : f ∈ fs) :
    ∃ e, l.part p f.type = some e ∧ f.offset + e.size ≤ d.size ∧ e.height < d.height := by
  obtain ⟨-, parts, hp, ho, ha, hs, hh⟩ := h
  obtain ⟨pos, fit, -⟩ := wf.fit hp ha hs
  obtain ⟨i, hi, rfl⟩ := List.getElem_of_mem hf
  have hl := Spec.length_mapM hp
  have hi' : i < parts.length := hl ▸ hi
  have ho' : i < (Spec.offsets 0 parts).1.length := Spec.length_offsets ▸ hi'
  have part := Spec.mapM_get hp hi hi'
  have he : fs[i].offset = (Spec.offsets 0 parts).1[i] := by
    simp only [← ho, List.getElem_map]
  have := field_within pos hi' ho'
  have hle : parts[i].height ≤ Spec.largest (·.height) parts 0 := Spec.le_largest (List.getElem_mem hi')
  exact ⟨_, part, by omega, by omega⟩

/-- The alignment of a type with values is a power of 2. -/
theorem align_pow (wf : l.WellFormed) {t : Spec.Ty} {n : Node} (h : l.node t = some n) (values : n.kind.hasValues) :
    ∃ k, n.align = 2 ^ k := by
  obtain ⟨t', d, form, -, hd, -, parts, size, align, height⟩ := wf.ends h values
  have small {a : Nat} (h : a = 1 ∨ a = 2 ∨ a = 4 ∨ a = 8) : ∃ k, a = 2 ^ k := by
    rcases h with h | h | h | h
    · exact ⟨0, h⟩
    · exact ⟨1, h⟩
    · exact ⟨2, h⟩
    · exact ⟨3, h⟩
  rw [← align]
  cases form with
  | bits | bool | char | text | list | map | box => simp only [Spec.Node.Parts] at parts; exact small (by omega)
  | flags count => simp only [Spec.Node.Parts] at parts; have := Spec.flagsSize_eq count; exact small (by omega)
  | array i len =>
    obtain ⟨hl, e, he, h₁, h₂, h₃⟩ := parts
    obtain ⟨he, hv⟩ := Spec.part_eq_some.1 he
    have : e.size ≤ len * e.size := Nat.le_mul_of_pos_left _ (Nat.pos_of_ne_zero hl)
    rw [h₃]; exact align_pow wf he hv
  | fields fs =>
    obtain ⟨-, parts, hp, -, ha, hs, hh⟩ := parts
    rw [ha]
    refine Spec.largest_ind (P := fun a => ∃ k, a = 2 ^ k) ⟨0, rfl⟩ fun e he => ?_
    obtain ⟨f, -, hf⟩ := (Spec.mapM_some hp).2 e he
    obtain ⟨hf, hv⟩ := Spec.part_eq_some.1 hf
    have : e.height ≤ Spec.largest (·.height) parts 0 := Spec.le_largest he
    have := (wf.fit hp ha hs).2.2 e he
    exact align_pow wf hf hv
  | cases ps sz add =>
    have within := fun i hi => case_within (i := i) parts hi
    obtain ⟨hd, parts, hp, ha, hs⟩ := parts
    rw [ha]
    refine Spec.largest_ind (P := fun a => ∃ k, a = 2 ^ k) (by have := Spec.discSize_eq ps.length; exact small (by omega)) fun e he => ?_
    obtain ⟨i, hi, part⟩ := (Spec.mapM_some hp).2 e he
    obtain ⟨_, hi, rfl⟩ := List.mem_filterMap.1 hi
    obtain ⟨e', part', le, -⟩ := within i hi
    cases part.symm.trans part'
    obtain ⟨he, hv⟩ := Spec.part_eq_some.1 part
    have := (wf.pos he hv).2
    have pos : 1 ≤ d.align := ha ▸ Nat.le_trans (hd ▸ Spec.one_le_discSize _) Spec.least_le_largest
    exact align_pow wf he hv
termination_by (n.size, n.height)
decreasing_by all_goals simp only [Prod.lex_def]; omega

/-- What the walk of a record needs of each of its `checks`. -/
theorem check_node (wf : l.WellFormed) {t : Spec.Ty} {n : Node} (h : l.node t = some n) {fields : List Field} {checks : List Check}
    (hs : n.shape = .record fields checks) {c : Check} (hc : c ∈ checks) :
    ∃ e, l.node ⟨t.place, c.type⟩ = some e ∧ e.kind = c.kind ∧ e.kind.hasValues ∧ c.levels + e.height < n.height ∧
      c.offset + e.size ≤ n.size := by
  obtain ⟨values, css, hm, rfl⟩ := Spec.Node.checks_of_build (wf.build h) hs
  obtain ⟨_, hf, parts⟩ := Node.parts (wf.build h) (by simp [hs]) values
  cases Option.some.inj (hf.symm.trans (by simp [Node.form, hs] : n.form = some (.fields fields)))
  obtain ⟨cs, hcs, hc⟩ := List.mem_flatten.1 hc
  obtain ⟨f, hf, hcs⟩ := (Spec.mapM_some hm).2 cs hcs
  obtain ⟨e, part, within, lower⟩ := fields_within wf parts hf
  obtain ⟨he, hv⟩ := Spec.part_eq_some.1 part
  simp only [Schemas.checks, Option.bind_eq_bind, Option.bind_eq_some_iff] at hcs
  obtain ⟨⟨j, e'⟩, stub, hcs⟩ := hcs
  obtain ⟨he', hd⟩ := Schemas.stub_data stub
  obtain ⟨t₁, d₁, data₁, -, -, e₁⟩ := wf.data he
  obtain ⟨t₂, d₂, data₂, -, -, e₂⟩ := wf.data he'
  obtain ⟨_, h'⟩ := hd _ _ data₂
  cases Schemas.data_unique data₁ h'
  have same : e' = { e with shape := e'.shape } := by
    rw [e₁] at e₂
    obtain ⟨⟩ := e
    obtain ⟨⟩ := e'
    simp only [Node.mk.injEq] at e₂ ⊢
    simp only [e₂, true_and]
  split at hcs
  · cases hcs; cases hc
  have one (h : c = ⟨f.offset, j, 0, e'.kind⟩) : ∃ e, l.node ⟨t.place, c.type⟩ = some e ∧ e.kind = c.kind ∧ e.kind.hasValues ∧
      c.levels + e.height < n.height ∧ c.offset + e.size ≤ n.size := by
    subst h
    exact ⟨e', he', rfl, by rw [same]; exact hv, by rw [same]; simpa using lower, by rw [same]; exact within⟩
  split at hcs
  · split at hcs
    · rename_i fields' checks' hs' _
      cases hcs
      obtain ⟨c', hc', rfl⟩ := List.mem_map.1 hc
      have lower' : e'.height < n.height := by rw [same]; exact lower
      have within' : f.offset + e'.size ≤ n.size := by rw [same]; exact within
      obtain ⟨x, hx, kind, values, levels, size⟩ := check_node wf he' hs' hc'
      exact ⟨x, hx, kind, values, by dsimp only; omega, by dsimp only; omega⟩
    · cases hcs; exact one (List.mem_singleton.1 hc)
  · cases hcs; exact one (List.mem_singleton.1 hc)
termination_by n.height

theorem key_height (wf : l.WellFormed) {t : Spec.Ty} {n : Node} (h : l.node t = some n) (hk : n.kind.isKey) :
    n.height = 0 ∧ n.size = if n.kind = .string then 8 else n.kind.bits.getD 0 := by
  obtain ⟨t', d, -, hd, base, e⟩ := wf.data h
  have := key_leaf (wf.build hd) base (by rw [e]; exact hk)
  rw [e] at this
  exact this.2

/-- What a map says of its entries: a key at the start, and a value. -/
structure IsEntry (l : Schemas) (p : Nat) (e : Node) (k v : Field) (nk nv : Node) : Prop where
  shape : ∃ cs, e.shape = .record [k, v] cs
  key : l.node ⟨p, k.type⟩ = some nk ∧ nk.kind.isKey
  value : l.node ⟨p, v.type⟩ = some nv ∧ nv.kind.hasValues
  start : k.offset = 0
  inside : nk.size ≤ e.size ∧ v.offset + nv.size ≤ e.size
  height : e.height = nv.height + 1

theorem map_entry (wf : l.WellFormed) {d : Node} {p i : Nat} (h : d.Parts l p (.map i)) :
    ∃ e k v nk nv, l.part p i = some e ∧ IsEntry l p e k v nk nv := by
  obtain ⟨-, -, e, k, v, cs, nk, he, hs, hk, key⟩ := h
  obtain ⟨hn, values⟩ := Spec.part_eq_some.1 he
  obtain ⟨form, hf, parts⟩ := Node.parts (wf.build hn) (by simp [hs]) values
  cases Option.some.inj (hf.symm.trans (by simp [Node.form, hs] : e.form = some (.fields [k, v])))
  obtain ⟨nk', hk', kin, -⟩ := fields_within wf parts (f := k) (by simp)
  obtain ⟨nv, hv, vin, -⟩ := fields_within wf parts (f := v) (by simp)
  cases hk.symm.trans hk'
  obtain ⟨-, ps, hp, ho, ha, hz, hh⟩ := parts
  simp only [List.mapM_cons, List.mapM_nil, hk, hv, Option.pure_def, Option.bind_eq_bind, Option.bind_some, Option.some.injEq] at hp
  subst hp
  have kh := (key_height wf (Spec.part_eq_some.1 hk).1 key).1
  simp only [Spec.offsets, List.map_cons, List.cons.injEq] at ho
  have start : k.offset = 0 := by
    rw [ho.1, Spec.roundUp, Nat.zero_add]
    have := (wf.pos (Spec.part_eq_some.1 hk).1 (Spec.part_eq_some.1 hk).2).2
    rw [Nat.div_eq_of_lt (by omega), Nat.zero_mul]
  refine ⟨e, k, v, nk, nv, he, ⟨cs, hs⟩, ⟨(Spec.part_eq_some.1 hk).1, key⟩, Spec.part_eq_some.1 hv, start, ⟨by omega, vin⟩, ?_⟩
  rw [hh]
  simp [Spec.largest, kh]

end laze
