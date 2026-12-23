import Spec.Total

/-! The `checks` of a record are enough to validate it: they do what all of its fields do. -/

namespace Spec

variable {l : Schemas} {m : Mem}

/-- Reads only for the errors and the regions. -/
def drop (x : Read α) : Read Unit := do let _ ← x; return

/-- Validates the value of the type `t` at `off`. -/
def check (l : Schemas) (m : Mem) (t : Ty) (off level : Nat) : Read Unit := drop (value l m t off level)

theorem drop_mapM_cons {f : α → Read β} {x : α} {xs : List α} :
    drop ((x :: xs).mapM f) = (do drop (f x); drop (xs.mapM f)) := by
  simp [drop, List.mapM_cons]

theorem drop_mapM_pure {f : α → Read β} {xs : List α} (h : ∀ x ∈ xs, drop (f x) = pure ()) :
    drop (xs.mapM f) = pure () := by
  induction xs with
  | nil => simp [drop]
  | cons x xs ih =>
    rw [drop_mapM_cons, h x (List.mem_cons_self ..), ih fun x hx => h x (List.mem_cons_of_mem _ hx)]; rfl

/-- A read of `f x` that is a loop, for each `x`, is one loop. -/
theorem drop_mapM_flatten {f : α → Read β} {g : γ → Read Unit} {xs : List α} {ys : List (List γ)}
    {h : α → Option (List γ)} (hm : xs.mapM h = some ys) (hf : ∀ x ∈ xs, ∀ y, h x = some y → drop (f x) = y.forM g) :
    drop (xs.mapM f) = ys.flatten.forM g := by
  induction xs generalizing ys with
  | nil => cases hm; simp [drop]
  | cons x xs ih =>
    simp only [List.mapM_cons, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.pure_def,
      Option.some.injEq] at hm
    obtain ⟨y, hy, ys, hys, rfl⟩ := hm
    rw [drop_mapM_cons, hf x (List.mem_cons_self ..) y hy, ih hys fun x hx => hf x (List.mem_cons_of_mem _ hx)]
    simp only [List.flatten_cons, List.forM_eq_forM, List.forM_append]

/-! ## References -/

theorem Schemas.data_succ {t : Ty} {r : Ty × Node} {k : Nat} (h : l.data t k = some r) : l.data t (k + 1) = some r := by
  induction k generalizing t with
  | zero => cases h
  | succ k ih =>
    rw [Schemas.data] at h ⊢
    simp only [Option.bind_eq_bind, Option.bind_eq_some_iff] at h ⊢
    obtain ⟨n, hn, h⟩ := h
    refine ⟨n, hn, ?_⟩
    split at h
    · obtain ⟨t', ht, h⟩ := Option.bind_eq_some_iff.1 h
      exact Option.bind_eq_some_iff.2 ⟨t', ht, ih h⟩
    · exact h

theorem Schemas.data_le {t : Ty} {r : Ty × Node} {k k' : Nat} (h : l.data t k = some r) (hk : k ≤ k') :
    l.data t k' = some r := by
  induction hk with
  | refl => exact h
  | step _ ih => exact Schemas.data_succ ih

theorem Schemas.data_unique {t : Ty} {r r' : Ty × Node} {k k' : Nat} (h : l.data t k = some r)
    (h' : l.data t k' = some r') : r = r' :=
  Option.some.inj ((Schemas.data_le h (Nat.le_max_left k k')).symm.trans (Schemas.data_le h' (Nat.le_max_right k k')))

theorem Schemas.stub_data {p i j k : Nat} {e : Node} (h : l.stub ⟨p, i⟩ k = some (j, e)) :
    l.node ⟨p, j⟩ = some e ∧ ∀ k r, l.data ⟨p, j⟩ k = some r → ∃ k', l.data ⟨p, i⟩ k' = some r := by
  induction k generalizing i with
  | zero => cases h
  | succ k ih =>
    simp only [Schemas.stub, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
    obtain ⟨n, hn, h⟩ := h
    split at h
    iterate 2
      · obtain ⟨he, hd⟩ := ih h
        refine ⟨he, fun k r hr => ?_⟩
        obtain ⟨k', hr⟩ := hd k r hr
        exact ⟨k' + 1, (Schemas.data_base hn ‹_› rfl).trans hr⟩
    · cases h; exact ⟨hn, fun k r hr => ⟨k, hr⟩⟩

/-- A type and the end of its aliases and refinements have the same values. -/
theorem Schemas.WellFormed.stub (wf : l.WellFormed) {p i j k : Nat} {n e : Node} (h : l.node ⟨p, i⟩ = some n)
    (hs : l.stub ⟨p, i⟩ k = some (j, e)) : l.node ⟨p, j⟩ = some e ∧ e.plain = n.plain ∧ e.height = n.height ∧
      ∀ off level, value l m ⟨p, i⟩ off level = value l m ⟨p, j⟩ off level := by
  obtain ⟨he, hd⟩ := Schemas.stub_data hs
  obtain ⟨t₁, d₁, data₁, -, -, e₁⟩ := wf.data h
  obtain ⟨t₂, d₂, data₂, -, -, e₂⟩ := wf.data he
  obtain ⟨_, h'⟩ := hd _ _ data₂
  cases Schemas.data_unique data₁ h'
  refine ⟨he, ?_, ?_, fun off level => ?_⟩
  · rw [show e.plain = d₁.plain by rw [e₂], show n.plain = d₁.plain by rw [e₁]]
  · rw [show e.height = d₁.height by rw [e₂], show n.height = d₁.height by rw [e₁]]
  · rw [value, value, data₁, data₂]

/-! ## What `build` says of `plain` and `checks` -/

theorem Node.checks_of_build {p : Nat} {n : Node} {fields : List Field} {checks : List Check}
    (h : l.build p n = some n) (hs : n.shape = .record fields checks) :
    n.kind.hasValues ∧ ∃ css, fields.mapM (l.checks p) = some css ∧ checks = css.flatten := by
  obtain ⟨kind, plain, height, align, size, shape⟩ := n
  cases hs
  unfold Schemas.build at h
  split at h
  all_goals simp only [] at *
  all_goals try cases ‹Shape.record _ _ = _›
  all_goals subst_vars
  all_goals simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.pure_def, guard_eq_some,
    Option.some.injEq, Node.mk.injEq, Shape.record.injEq, reduceCtorEq] at h
  all_goals
    obtain ⟨_, -, _, -, css, hc, -, -, -, -, -, hf, rfl⟩ := h
    exact ⟨rfl, css, hf ▸ hc, rfl⟩

theorem Node.form_of_plain {p : Nat} {n : Node} (h : l.build p n = some n) (data : ∀ b, n.shape ≠ .base b)
    (plain : n.plain) : (∃ size, n.form = some (.bits size)) ∨
      (∃ i len e, n.form = some (.array i len) ∧ l.part p i = some e ∧ e.plain ∧ e.height < n.height) ∨
      ∃ fields, n.shape = .record fields [] := by
  obtain ⟨kind, plain', height, align, size, shape⟩ := n
  unfold Schemas.build at h
  split at h
  all_goals simp only [] at *
  all_goals subst_vars
  all_goals simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.pure_def, guard_eq_some,
    Option.some.injEq, ofCases, Node.mk.injEq, reduceCtorEq, Bool.false_eq_true, false_and, and_false, exists_false] at h
  · exact absurd rfl (data _)
  · obtain ⟨e, he, -, hp, hh, -⟩ := h
    rename_i i len hl
    have hl : len ≠ 0 := fun h => hl h
    exact .inr (.inl ⟨i, len, e, by simp [Node.form, hl], he, hp, by omega⟩)
  · obtain ⟨e, -, h⟩ := h
    split at h
    · simp only [Option.bind_eq_some_iff] at h
      obtain ⟨_, -, _, -, h⟩ := h
      cases h
    · cases h
  iterate 2
    · obtain ⟨_, -, _, -, css, -, -, hc, -, -, -, h⟩ := h
      exact .inr (.inr ⟨_, by rw [← h, of_decide_eq_true hc]⟩)
  · obtain ⟨size, hs, -, hp, -⟩ := h
    refine .inl ⟨size, ?_⟩
    have hp := of_decide_eq_true hp
    unfold Node.form
    split <;> simp_all

/-! ## The theorem -/

theorem value_fields {t t' : Ty} {n : Node} {fields : List Field} (h : l.Ends t t' n (.fields fields)) {off level : Nat} :
    check l m t off level = drop (fields.mapM fun f => value l m ⟨t'.place, f.type⟩ (off + f.offset) (level + 1)) := by
  unfold check
  rw [value, h.1]
  simp only [given_some, pure_bind, h.2, drop, bind_assoc]

mutual

/-- A plain value is valid, whatever its bytes, and it has no regions of its own. -/
theorem Schemas.WellFormed.plain (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n)
    (plain : n.plain) (off level : Nat) : check l m t off level = pure () := by
  obtain ⟨t', d, data, hd, base, e⟩ := wf.data h
  have ⟨hp, hh⟩ : d.plain = n.plain ∧ d.height = n.height := by rw [e]; exact ⟨rfl, rfl⟩
  rcases Node.form_of_plain (wf.build hd) base (hp ▸ plain) with ⟨size, hf⟩ | ⟨i, len, e, hf, he, hp, lower⟩ | ⟨fields, hs⟩
  · unfold check
    rw [value, data]
    simp only [given_some, pure_bind, hf, drop]
  · obtain ⟨he, -⟩ := part_eq_some.1 he
    unfold check
    rw [value, data]
    simp only [given_some, pure_bind, hf, he, drop, bind_assoc]
    exact drop_mapM_pure fun k _ => wf.plain he hp (off + k * e.size) (level + 1)
  · rw [value_fields (fields := fields) ⟨data, by simp [Node.form, hs]⟩, wf.checks hd hs]; rfl
termination_by (n.height, 1)
decreasing_by all_goals simp only [Prod.lex_def]; omega

theorem Schemas.WellFormed.checks (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n)
    {fields : List Field} {checks : List Check} (hs : n.shape = .record fields checks) {off level : Nat} :
    drop (fields.mapM fun f => value l m ⟨t.place, f.type⟩ (off + f.offset) level) =
      checks.forM fun c => check l m ⟨t.place, c.type⟩ (off + c.offset) (level + c.levels) := by
  obtain ⟨values, css, hm, rfl⟩ := Node.checks_of_build (wf.build h) hs
  obtain ⟨_, hf, parts⟩ := Node.parts (wf.build h) (by simp [hs]) values
  cases Option.some.inj (hf.symm.trans (by simp [Node.form, hs] : n.form = some (.fields fields)))
  obtain ⟨-, ps, hps, -, -, -, hh⟩ := parts
  refine drop_mapM_flatten hm fun f hf cs hc => ?_
  obtain ⟨e, he, part⟩ := (mapM_some hps).1 f hf
  obtain ⟨hfe, -⟩ := part_eq_some.1 part
  have lower : e.height < n.height := by
    have : e.height ≤ largest (·.height) ps 0 := le_largest he
    omega
  simp only [Schemas.checks, Option.bind_eq_bind, Option.bind_eq_some_iff] at hc
  obtain ⟨⟨j, e'⟩, stub, hc⟩ := hc
  obtain ⟨he', hp, hh', same⟩ := wf.stub (m := m) hfe stub
  split at hc
  · cases hc
    exact wf.plain hfe (hp ▸ ‹_›) _ _
  have one : [Check.mk f.offset j 0 e'.kind].forM (fun c => check l m ⟨t.place, c.type⟩ (off + c.offset) (level + c.levels)) =
      drop (value l m ⟨t.place, f.type⟩ (off + f.offset) level) := by
    simp only [List.forM_eq_forM, List.forM_cons, List.forM_nil, bind_pure_unit, check, same, Nat.add_zero]
  split at hc
  · split at hc
    · rename_i fields' checks' hs' _
      cases hc
      have hs' : e'.shape = .record fields' checks' := hs'
      have ends : l.Ends ⟨t.place, j⟩ ⟨t.place, j⟩ e' (.fields fields') :=
        ⟨Schemas.data_self he' (by simp [hs']), by simp [Node.form, hs']⟩
      rw [same]
      refine (value_fields ends).trans ((wf.checks he' hs').trans ?_)
      simp only [List.forM_eq_forM, List.forM_map, Nat.add_assoc, Nat.add_comm 1]
    · cases hc; exact one.symm
  · cases hc; exact one.symm
termination_by (n.height, 0)
decreasing_by all_goals simp only [Prod.lex_def]; omega

end

/-- Validation of a record does what its `checks` do, in order: the same error, at the same offset,
or the same regions. -/
theorem checks_enough (wf : l.WellFormed) {t t' : Ty} {n : Node} {fields : List Field} {checks : List Check}
    (h : l.data t = some (t', n)) (hs : n.shape = .record fields checks) (off level : Nat) :
    check l m t off level =
      checks.forM fun c => check l m ⟨t'.place, c.type⟩ (off + c.offset) (level + 1 + c.levels) :=
  (value_fields ⟨h, by simp [Node.form, hs]⟩).trans (wf.checks (Schemas.data_node h).1 hs)

end Spec
