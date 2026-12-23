import Spec.Valid

/-! In a well formed list of schemas, validation always gives an answer, and a value that it gives is
one that the type has. -/

namespace Spec

variable {l : Schemas} {m : Mem}

/-! ## The nodes of a well formed list -/

theorem guard_eq_some {c : Prop} [Decidable c] {u : Unit} : (guard c : Option Unit) = some u ↔ c := by
  unfold guard; split <;> simp_all [failure]

theorem part_eq_some {p i : Nat} {e : Node} :
    l.part p i = some e ↔ l.node ⟨p, i⟩ = some e ∧ e.kind.hasValues := by
  unfold Schemas.part
  cases h : l.node ⟨p, i⟩ <;> simp [guard, failure]
  rename_i n; constructor
  · intro h; split at h <;> simp_all
  · rintro ⟨rfl, h⟩; simp [h]

theorem Schemas.WellFormed.build (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n) :
    l.build t.place n = some n := by
  unfold Schemas.node at h
  cases hs : l[t.place]? with
  | none => simp [hs] at h
  | some s =>
    obtain ⟨hp, rfl⟩ := Array.getElem?_eq_some_iff.1 hs
    simp [hs] at h
    exact wf.nodes _ hp _ (Array.mem_of_getElem? h)

theorem Schemas.data_node {t t' : Ty} {d : Node} {left : Nat} (h : l.data t left = some (t', d)) :
    l.node t' = some d ∧ ∀ b, d.shape ≠ .base b := by
  induction left generalizing t with
  | zero => cases h
  | succ left ih =>
    simp only [Schemas.data, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
    obtain ⟨n, hn, h⟩ := h
    split at h
    · obtain ⟨_, _, h⟩ := Option.bind_eq_some_iff.1 h
      exact ih h
    · rename_i hb; cases h; exact ⟨hn, hb⟩

theorem Schemas.data_base {t t' : Ty} {n : Node} {b : Base} {left : Nat} (h : l.node t = some n)
    (hb : n.shape = .base b) (ht : l.target t b = some t') : l.data t (left + 1) = l.data t' left := by
  simp [Schemas.data, h, hb, ht]

theorem Schemas.data_self {t : Ty} {n : Node} {left : Nat} (h : l.node t = some n)
    (hb : ∀ b, n.shape ≠ .base b) : l.data t (left + 1) = some (t, n) := by
  simp only [Schemas.data, h, Option.bind_eq_bind, Option.bind_some]

theorem Schemas.WellFormed.data (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n) :
    ∃ t' d, l.data t = some (t', d) ∧ l.node t' = some d ∧ (∀ b, d.shape ≠ .base b) ∧
      d = { n with shape := d.shape } := by
  by_cases hs : ∃ b, n.shape = .base b
  · obtain ⟨b, hs⟩ := hs
    have hb := wf.build h
    have ht : l.target ⟨t.place, 0⟩ b = l.target t b := by cases b <;> rfl
    simp only [Schemas.build, hs, ht, Option.bind_eq_bind, Option.bind_eq_some_iff] at hb
    obtain ⟨t₁, ht₁, ⟨t', d⟩, hd, hb⟩ := hb
    obtain ⟨h₁, h₂⟩ := Schemas.data_node hd
    refine ⟨t', d, (Schemas.data_base h hs ht₁).trans hd, h₁, h₂, ?_⟩
    cases hb; rfl
  · have hs b (hb : n.shape = .base b) := hs ⟨b, hb⟩
    exact ⟨t, n, Schemas.data_self h hs, h, hs, rfl⟩

/-! ## Sizes -/

theorem le_roundUp {n a : Nat} (h : 1 ≤ a) : n ≤ roundUp n a := by
  unfold roundUp
  have := Nat.div_add_mod (n + a - 1) a
  have := Nat.mod_lt (n + a - 1) h
  rw [Nat.mul_comm]; omega

theorem least_le_largest {f : Node → Nat} {parts : List Node} {least : Nat} :
    least ≤ largest f parts least := by
  unfold largest
  induction parts generalizing least with
  | nil => exact Nat.le_refl _
  | cons _ _ ih => exact Nat.le_trans (Nat.le_max_left ..) ih

theorem le_largest {f : Node → Nat} {parts : List Node} {least : Nat} {e : Node} (h : e ∈ parts) :
    f e ≤ largest f parts least := by
  unfold largest
  induction parts generalizing least with
  | nil => cases h
  | cons x xs ih =>
    rcases List.mem_cons.1 h with rfl | h
    · exact Nat.le_trans (Nat.le_max_right ..) (least_le_largest (f := f))
    · exact ih h

theorem le_offsets {parts : List Node} {start : Nat} (h : ∀ e ∈ parts, 1 ≤ e.align) :
    start ≤ (offsets start parts).2 ∧ ∀ e ∈ parts, e.size ≤ (offsets start parts).2 := by
  induction parts generalizing start with
  | nil => exact ⟨Nat.le_refl _, nofun⟩
  | cons x xs ih =>
    have hx := le_roundUp (n := start) (h x (List.mem_cons_self ..))
    obtain ⟨h₁, h₂⟩ := ih (start := roundUp start x.align + x.size) fun e he => h e (List.mem_cons_of_mem _ he)
    simp only [offsets]
    refine ⟨by omega, fun e he => ?_⟩
    rcases List.mem_cons.1 he with rfl | he
    · omega
    · exact h₂ e he

theorem largest_ind {P : Nat → Prop} {f : Node → Nat} {parts : List Node} {least : Nat} (h : P least)
    (hp : ∀ e ∈ parts, P (f e)) : P (largest f parts least) := by
  unfold largest
  induction parts generalizing least with
  | nil => exact h
  | cons e es ih =>
    refine ih ?_ fun e he => hp e (List.mem_cons_of_mem _ he)
    show P (max least (f e))
    rcases Nat.le_total least (f e) with hl | hl
    · rw [Nat.max_eq_right hl]; exact hp e (List.mem_cons_self ..)
    · rw [Nat.max_eq_left hl]; exact h

theorem discSize_eq (n : Nat) : discSize n = 1 ∨ discSize n = 2 ∨ discSize n = 4 := by
  unfold discSize; split
  · simp
  · split <;> simp

theorem flagsSize_eq (n : Nat) : flagsSize n = 1 ∨ flagsSize n = 2 ∨ flagsSize n = 4 := by
  unfold flagsSize; split
  · simp
  · split <;> simp

theorem one_le_discSize (n : Nat) : 1 ≤ discSize n := by have := discSize_eq n; omega

/-! ## Forms -/

/-- The size and the parts of a data node, by its form. -/
def Node.Parts (l : Schemas) (p : Nat) (n : Node) : Form → Prop
  | .bits size => n.size = size ∧ n.align = size ∧ (size = 1 ∨ size = 2 ∨ size = 4 ∨ size = 8)
  | .bool => n.size = 1 ∧ n.align = 1
  | .char => n.size = 4 ∧ n.align = 4
  | .flags count => n.size = flagsSize count ∧ n.align = flagsSize count
  | .text => n.size = 8 ∧ n.align = 4
  | .list i => n.size = 8 ∧ n.align = 4 ∧ ∃ e, l.part p i = some e
  | .box i => n.size = 4 ∧ n.align = 4 ∧ ∃ e, l.part p i = some e
  | .array i len => len ≠ 0 ∧ ∃ e, l.part p i = some e ∧
      n.size = len * e.size ∧ n.height = e.height + 1 ∧ n.align = e.align
  | .map i => n.size = 8 ∧ n.align = 4 ∧ ∃ e k v checks kn, l.part p i = some e ∧
      e.shape = .record [k, v] checks ∧ l.part p k.type = some kn ∧ kn.kind.isKey
  | .fields fields => fields ≠ [] ∧ ∃ parts, fields.mapM (l.part p ·.type) = some parts ∧
      fields.map (·.offset) = (offsets 0 parts).1 ∧
      n.align = largest (·.align) parts 1 ∧ n.size = roundUp (offsets 0 parts).2 n.align ∧
      n.height = largest (·.height) parts 0 + 1
  | .cases payloads size _ => size = discSize payloads.length ∧
      ∃ parts, (payloads.filterMap id).mapM (l.part p) = some parts ∧
      n.align = largest (·.align) parts size ∧
      n.size = roundUp (n.align + largest (·.size) parts 0) n.align

theorem length_offsets {parts : List Node} {start : Nat} : (offsets start parts).1.length = parts.length := by
  induction parts generalizing start with
  | nil => rfl
  | cons _ _ ih => simp [offsets, ih]

theorem length_mapM {f : α → Option β} {xs : List α} {ys : List β} (h : xs.mapM f = some ys) :
    ys.length = xs.length := by
  induction xs generalizing ys with
  | nil => cases h; rfl
  | cons x xs ih =>
    simp only [List.mapM_cons, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.pure_def,
      Option.some.injEq] at h
    obtain ⟨y, -, ys, hys, rfl⟩ := h
    simp [ih hys]

theorem offsets_of_fields {fields : List Field} {offs : List Nat} (h : offs.length = fields.length)
    (e : List.zipWith (fun (f : Field) off => { f with offset := off }) fields offs = fields) :
    fields.map (·.offset) = offs := by
  rw [← e, List.map_zipWith]
  clear e
  induction fields generalizing offs with
  | nil => simp_all
  | cons _ _ ih => cases offs <;> simp_all

theorem Node.parts {p : Nat} {n : Node} (h : l.build p n = some n) (data : ∀ b, n.shape ≠ .base b)
    (values : n.kind.hasValues) : ∃ form, n.form = some form ∧ n.Parts l p form := by
  obtain ⟨kind, plain, height, align, size, shape⟩ := n
  unfold Schemas.build at h
  split at h
  all_goals simp only [] at *
  all_goals subst_vars
  all_goals try simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.pure_def, guard_eq_some,
    Option.some.injEq, ofCases, Node.mk.injEq] at h
  all_goals try cases values
  · exact absurd rfl (data _)
  iterate 2 · obtain ⟨-, -, -, rfl, rfl, -⟩ := h; exact ⟨_, rfl, rfl, rfl⟩
  · obtain ⟨e, he, -, -, -, rfl, rfl, -⟩ := h; exact ⟨_, rfl, rfl, rfl, e, he⟩
  · rename_i i len hl
    obtain ⟨e, he, -, -, rfl, rfl, rfl, -⟩ := h
    have hl : len ≠ 0 := fun h => hl h
    exact ⟨.array i len, by simp [Node.form, hl], hl, e, he, rfl, rfl, rfl⟩
  · obtain ⟨e, he, h⟩ := h
    split at h
    · simp only [Option.bind_eq_some_iff, guard_eq_some] at h
      obtain ⟨kn, hk, _, key, h⟩ := h
      cases h
      exact ⟨_, rfl, rfl, rfl, _, _, _, _, kn, he, rfl, hk, key⟩
    · cases h
  · obtain ⟨e, he, -, -, -, rfl, rfl, -⟩ := h; exact ⟨_, rfl, rfl, rfl, e, he⟩
  · obtain ⟨e, he, -, -, -, rfl, rfl, -⟩ := h
    exact ⟨_, rfl, rfl, [e], by simp [he], rfl, rfl⟩
  iterate 2
    · obtain ⟨_, ne, parts, hp, _, -, -, -, rfl, rfl, rfl, h⟩ := h
      exact ⟨_, rfl, ne, parts, hp, offsets_of_fields (by rw [length_offsets, length_mapM hp])
        (Shape.record.inj h).1, rfl, rfl, rfl⟩
  iterate 2
    · obtain ⟨_, -, parts, hp, -, -, -, rfl, rfl, h⟩ := h
      cases h; exact ⟨_, rfl, rfl, parts, hp, rfl, rfl⟩
  · rename_i count
    obtain ⟨_, -, -, -, -, rfl, rfl, -⟩ := h
    refine ⟨_, rfl, by simp, [], ?_, rfl, ?_⟩
    · have : (List.replicate count (none : Option Nat)).filterMap id = [] := by simp
      rw [this]; rfl
    · rcases discSize_eq count with h | h | h <;> simp [largest, h] <;> rfl
  · obtain ⟨_, -, -, -, -, rfl, rfl, -⟩ := h; exact ⟨_, rfl, rfl, rfl⟩
  · obtain ⟨size, hs, -, -, -, rfl, rfl, -⟩ := h
    cases kind <;> cases hs <;> first | exact ⟨_, rfl, rfl, rfl⟩ | exact ⟨_, rfl, rfl, rfl, by decide⟩
  · cases h

theorem mapM_some {f : α → Option β} {xs : List α} {ys : List β} (h : xs.mapM f = some ys) :
    (∀ x ∈ xs, ∃ y ∈ ys, f x = some y) ∧ ∀ y ∈ ys, ∃ x ∈ xs, f x = some y := by
  induction xs generalizing ys with
  | nil => cases h; exact ⟨nofun, nofun⟩
  | cons x xs ih =>
    simp only [List.mapM_cons, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.pure_def,
      Option.some.injEq] at h
    obtain ⟨y, hy, ys, hys, rfl⟩ := h
    obtain ⟨h₁, h₂⟩ := ih hys
    constructor
    · intro x' hx
      rcases List.mem_cons.1 hx with rfl | hx
      · exact ⟨y, List.mem_cons_self .., hy⟩
      · obtain ⟨y', hy', e⟩ := h₁ x' hx; exact ⟨y', List.mem_cons_of_mem _ hy', e⟩
    · intro y' hy'
      rcases List.mem_cons.1 hy' with rfl | hy'
      · exact ⟨x, List.mem_cons_self .., hy⟩
      · obtain ⟨x', hx', e⟩ := h₂ y' hy'; exact ⟨x', List.mem_cons_of_mem _ hx', e⟩

theorem mapM_get {f : α → Option β} {xs : List α} {ys : List β} (h : xs.mapM f = some ys) {i : Nat} (hi : i < xs.length)
    (hi' : i < ys.length) : f xs[i] = some ys[i] := by
  induction xs generalizing ys i with
  | nil => cases hi
  | cons x xs ih =>
    simp only [List.mapM_cons, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.pure_def, Option.some.injEq] at h
    obtain ⟨y, hy, ys, hys, rfl⟩ := h
    cases i with
    | zero => exact hy
    | succ i => exact ih hys (Nat.lt_of_succ_lt_succ hi) (Nat.lt_of_succ_lt_succ hi')

/-- The data node that a type of a well formed list ends at, and its parts. -/
theorem Schemas.WellFormed.ends (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n)
    (values : n.kind.hasValues) : ∃ t' d form, l.data t = some (t', d) ∧ l.node t' = some d ∧
      d.form = some form ∧ d.Parts l t'.place form ∧
      d.size = n.size ∧ d.align = n.align ∧ d.height = n.height := by
  obtain ⟨t', d, data, hd, base, e⟩ := wf.data h
  obtain ⟨form, hf, hp⟩ := Node.parts (wf.build hd) base (by rw [e]; exact values)
  exact ⟨t', d, form, data, hd, hf, hp, by rw [e], by rw [e], by rw [e]⟩

theorem Schemas.WellFormed.pos (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n)
    (values : n.kind.hasValues) : 1 ≤ n.size ∧ 1 ≤ n.align := by
  obtain ⟨t', d, form, -, -, -, parts, size, align, height⟩ := wf.ends h values
  rw [← size, ← align]
  cases form with
  | bits | bool | char | text => simp only [Node.Parts] at parts; omega
  | list | box | map => obtain ⟨h₁, h₂, -⟩ := parts; omega
  | flags count => simp only [Node.Parts] at parts; have := flagsSize_eq count; omega
  | array i len =>
    obtain ⟨hl, e, he, h₁, h₂, h₃⟩ := parts
    obtain ⟨he, hv⟩ := part_eq_some.1 he
    have := wf.pos he hv
    rw [h₁, h₃]
    exact ⟨Nat.mul_pos (Nat.pos_of_ne_zero hl) this.1, this.2⟩
  | fields fs =>
    obtain ⟨ne, parts, hp, -, ha, hs, hh⟩ := parts
    have ha' : 1 ≤ d.align := ha ▸ least_le_largest
    have pos e (he : e ∈ parts) : 1 ≤ e.size ∧ 1 ≤ e.align := by
      obtain ⟨f, -, hf⟩ := (mapM_some hp).2 e he
      obtain ⟨hf, hv⟩ := part_eq_some.1 hf
      have : e.height ≤ largest (·.height) parts 0 := le_largest he
      exact wf.pos hf hv
    obtain ⟨f, hf⟩ := List.exists_mem_of_ne_nil _ ne
    obtain ⟨e, he, -⟩ := (mapM_some hp).1 f hf
    have h₁ := (le_offsets (start := 0) fun e he => (pos e he).2).2 e he
    have h₂ := (pos e he).1
    have h₃ := le_roundUp (n := (offsets 0 parts).2) ha'
    exact ⟨by omega, ha'⟩
  | cases ps size level =>
    obtain ⟨hd, parts, hp, ha, hs⟩ := parts
    have ha' : 1 ≤ d.align := ha ▸ Nat.le_trans (hd ▸ one_le_discSize _) least_le_largest
    have := le_roundUp (n := d.align + largest (·.size) parts 0) ha'
    exact ⟨by omega, ha'⟩
termination_by n.height
decreasing_by all_goals omega

/-- The parts of a well formed node have sizes, and fit in it. -/
theorem Schemas.WellFormed.fit (wf : l.WellFormed) {p : Nat} {d : Node} {fs : List Field}
    {parts : List Node} (hp : fs.mapM (l.part p ·.type) = some parts)
    (ha : d.align = largest (·.align) parts 1) (hs : d.size = roundUp (offsets 0 parts).2 d.align) :
    (∀ e ∈ parts, 1 ≤ e.align) ∧ (offsets 0 parts).2 ≤ d.size ∧ ∀ e ∈ parts, e.size ≤ d.size := by
  have pos e (he : e ∈ parts) : 1 ≤ e.align := by
    obtain ⟨_, -, h⟩ := (mapM_some hp).2 e he
    exact (wf.pos (part_eq_some.1 h).1 (part_eq_some.1 h).2).2
  have h := le_roundUp (n := (offsets 0 parts).2) (a := d.align) (ha ▸ least_le_largest)
  exact ⟨pos, by omega, fun e he => by have := (le_offsets (start := 0) pos).2 e he; omega⟩

/-! ## Reads that give an answer -/

theorem given_some {a : α} : given (some a) = (pure a : Read α) := rfl

/-- `x` gives an answer from the regions `s`. If it is a value, `post` holds of it. -/
def Runs (x : Read α) (s : Regions) (post : α → Regions → Prop) : Prop :=
  match x s with
  | none => False
  | some (.error _) => True
  | some (.ok (a, s')) => post a s'

variable {s : Regions} {post : α → Regions → Prop}

theorem Runs.pure {a : α} (h : post a s) : Runs (pure a) s post := h

theorem Runs.fail {c o} : Runs (fail c o : Read α) s post := trivial

theorem Runs.given {a : Option α} {x : α} (h : a = some x) (hp : post x s) : Runs (given a) s post := by
  subst h; exact hp

theorem Runs.bind {x : Read α} {f : α → Read β} {post : β → Regions → Prop}
    (h : Runs x s fun a s' => Runs (f a) s' post) : Runs (x >>= f) s post := by
  unfold Runs at h
  revert h
  show _ → match (x s).bind _ with | none => False | some (.error _) => True | some (.ok (a, s')) => post a s'
  rcases x s with _ | (_ | ⟨_, _⟩)
  · exact id
  · exact id
  · exact id

theorem Runs.mono {x : Read α} {post' : α → Regions → Prop} (h : Runs x s post)
    (hp : ∀ a s', post a s' → post' a s') : Runs x s post' := by
  unfold Runs at *
  split <;> simp_all

theorem Runs.ite {c : Prop} [Decidable c] {x y : Read α} (hx : c → Runs x s post)
    (hy : ¬c → Runs y s post) : Runs (if c then x else y) s post := by
  split
  · exact hx ‹_›
  · exact hy ‹_›

theorem Runs.mapM {f : α → Read β} {inv : Regions → Prop} {post : α → β → Prop} {xs : List α} (h : inv s)
    (hf : ∀ x ∈ xs, ∀ s, inv s → Runs (f x) s fun y s' => inv s' ∧ post x y) :
    Runs (xs.mapM f) s fun ys s' => inv s' ∧ ys.length = xs.length ∧ (∀ p ∈ xs.zip ys, post p.1 p.2) ∧
      ∀ y ∈ ys, ∃ x ∈ xs, post x y := by
  induction xs generalizing s with
  | nil => rw [List.mapM_nil]; exact .pure ⟨h, rfl, nofun, nofun⟩
  | cons x xs ih =>
    rw [List.mapM_cons]
    refine .bind ((hf x (List.mem_cons_self ..) s h).mono fun y _ ⟨h, hy⟩ =>
      .bind ((ih h fun x hx => hf x (List.mem_cons_of_mem _ hx)).mono fun ys _ ⟨h, hl, hz, hm⟩ => .pure ?_))
    refine ⟨h, by simp [hl], fun p hp => ?_, fun y' hy' => ?_⟩
    · rcases List.mem_cons.1 hp with rfl | hp
      · exact hy
      · exact hz p hp
    · rcases List.mem_cons.1 hy' with rfl | hy'
      · exact ⟨x, List.mem_cons_self .., hy⟩
      · obtain ⟨x', hx', h⟩ := hm y' hy'; exact ⟨x', List.mem_cons_of_mem _ hx', h⟩

/-- `inv` takes the number of elements that are done. -/
theorem Runs.foldlM {f : β → α → Read β} {inv : Nat → β → Regions → Prop} {xs : List α} {k : Nat} {b : β}
    (h : inv k b s) (hf : ∀ k b, ∀ x ∈ xs, ∀ s, inv k b s → Runs (f b x) s (inv (k + 1))) :
    Runs (xs.foldlM f b) s (inv (k + xs.length)) := by
  induction xs generalizing s b k with
  | nil => exact .pure h
  | cons x xs ih =>
    rw [List.foldlM_cons]
    refine .bind ((hf k b x (List.mem_cons_self ..) s h).mono fun _ _ h => ?_)
    have := ih h fun k b x hx => hf k b x (List.mem_cons_of_mem _ hx)
    rwa [show k + 1 + xs.length = k + (x :: xs).length by simp; omega] at this

/-! ## Bytes that no region has -/

def bare (s : Regions) (i : Nat) : Bool := !s.any fun r => decide (r.1 ≤ i ∧ i < r.1 + r.2)

/-- How many bytes of the arena no region has. Each region claimed makes it less. -/
def room (m : Mem) (s : Regions) : Nat := (List.range m.size).countP (bare s)

theorem countP_lt {p q : α → Bool} {xs : List α} (h : ∀ x ∈ xs, p x → q x) {x : α} (hx : x ∈ xs)
    (hq : q x) (hp : ¬p x) : xs.countP p < xs.countP q := by
  induction xs with
  | nil => cases hx
  | cons y ys ih =>
    have le := List.countP_mono_left fun x hx => h x (List.mem_cons_of_mem y hx)
    have hy := h y (List.mem_cons_self ..)
    simp only [List.countP_cons]
    rcases List.mem_cons.1 hx with rfl | hx
    · simp only [hp, hq]; simp; omega
    · have := ih (fun x hx => h x (List.mem_cons_of_mem y hx)) hx
      split <;> split <;> simp_all <;> omega

theorem Runs.region {off n align : Nat} : Runs (region m off n align) s fun _ s' =>
    room m s' ≤ room m s ∧ (n ≠ 0 → room m s' < room m s) := by
  unfold Runs Spec.region
  dsimp only
  by_cases h₁ : off % align ≠ 0
  · rw [ite_eq_left h₁]; trivial
  rw [ite_eq_right h₁]
  by_cases h₂ : m.size < off + n
  · rw [ite_eq_left h₂]; trivial
  rw [ite_eq_right h₂]
  by_cases h₃ : n = 0
  · rw [ite_eq_left h₃]; exact ⟨Nat.le_refl _, fun h => absurd h₃ h⟩
  rw [ite_eq_right h₃]
  by_cases h₄ : ((0, reserved) :: s).any (shares (off, n))
  · rw [ite_eq_left h₄]; trivial
  rw [ite_eq_right h₄]
  have lt : room m ((off, n) :: s) < room m s := by
    refine countP_lt (x := off) (fun i _ h => ?_) (List.mem_range.2 (by omega)) ?_ ?_
    · simp only [bare, List.any_cons, Bool.not_or, Bool.and_eq_true] at h ⊢; exact h.2
    · simp only [bare, Bool.not_eq_true', List.any_eq_false, decide_eq_true_eq]
      intro r hr c
      exact h₄ (List.any_eq_true.2 ⟨r, List.mem_cons_of_mem _ hr, decide_eq_true ⟨c.2, by simp only; omega⟩⟩)
    · simp [bare]; omega
  exact ⟨Nat.le_of_lt lt, fun _ => lt⟩

theorem uint_lt {off n : Nat} : m.uint off n < 256 ^ n := by
  induction n generalizing off with
  | zero => exact Nat.one_pos
  | succ n ih =>
    have := ih (off := off + 1)
    have := (m.byte off).toNat_lt
    simp only [Mem.uint, Nat.pow_succ]; omega

theorem Runs.items {off size align : Nat} (pos : 1 ≤ size) : Runs (items m off size align) s fun (_, n) s' =>
    room m s' ≤ room m s ∧ (n ≠ 0 → room m s' < room m s) ∧ n * size < maxBytes := by
  unfold Spec.items
  dsimp only
  refine .ite (fun _ => .bind .fail) fun h₁ => .bind (Runs.region.mono fun _ _ h =>
    .pure ⟨h.1, fun hn => h.2 ?_, Nat.lt_of_not_le h₁⟩)
  exact Nat.ne_of_gt (Nat.mul_pos (Nat.pos_of_ne_zero hn) pos)

theorem Runs.deep {n : Node} {off level : Nat} :
    Runs (deep n off level) s fun _ s' => s' = s ∧ level + n.height ≤ maxLevel := by
  unfold Spec.deep
  exact .ite (fun _ => .fail) fun h => .pure ⟨rfl, by omega⟩

theorem Runs.value (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n)
    (values : n.kind.hasValues) (off level : Nat) (s : Regions) :
    Runs (value l m t off level) s fun v s' => room m s' ≤ room m s ∧ Valid l t level v := by
  obtain ⟨t', d, form, data, hd, hf, parts, size, align, height⟩ := wf.ends h values
  have ends : l.Ends t t' d form := ⟨data, hf⟩
  rw [Spec.value]
  refine .bind (.given data ?_)
  dsimp only
  refine .bind (.given hf ?_)
  cases form with
  | bits => exact .pure ⟨Nat.le_refl _, .bits ends uint_lt⟩
  | bool => exact .ite (fun _ => .bind .fail) fun h => .pure ⟨Nat.le_refl _, .bool ends (by omega)⟩
  | char => exact .ite (fun _ => .bind .fail) fun h => .pure ⟨Nat.le_refl _, .char ends (Classical.not_not.1 h)⟩
  | flags => exact .ite (fun _ => .bind .fail) fun h => .pure ⟨Nat.le_refl _, .flags ends uint_lt (by omega)⟩
  | text =>
    refine .bind ((Runs.items (Nat.le_refl 1)).mono fun (ptr, n) s₁ h₁ => .ite (fun _ => .bind .fail) fun h₂ =>
      .pure ⟨h₁.1, .text ends ?_ (Classical.not_not.1 h₂)⟩)
    simpa [Mem.bytes] using h₁.2.2
  | list i =>
    obtain ⟨-, -, e, he⟩ := parts
    obtain ⟨he, hv⟩ := part_eq_some.1 he
    refine .bind (.given he (.bind ((Runs.items (wf.pos he hv).1).mono fun (ptr, len) s₁ h₁ => ?_)))
    have rest := Runs.mapM (xs := List.range len) (inv := fun s' => room m s' ≤ room m s₁)
      (f := fun k => Spec.value l m ⟨t'.place, i⟩ (ptr + k * e.size) (level + 1)) (Nat.le_refl _)
      fun k hk s₂ h₂ => by
        have := h₁.2.1 (by have := List.mem_range.1 hk; omega)
        exact (Runs.value wf he hv _ _ s₂).mono fun _ _ h => ⟨Nat.le_trans h.1 h₂, h.2⟩
    have rest (deep : 0 < len → level + 1 + e.height ≤ maxLevel) :=
      rest.mono (post' := fun vs s' => room m s' ≤ room m s ∧ Valid l t level (.list vs))
        fun vs _ ⟨h, hl, _, hm⟩ => by
          rw [List.length_range] at hl
          refine ⟨Nat.le_trans h h₁.1, .list ends he (hl ▸ h₁.2.2) (fun ne => deep ?_) fun v hv => ?_⟩
          · rw [← hl]; exact List.length_pos_iff.2 ne
          · obtain ⟨_, -, h⟩ := hm v hv; exact h
    refine .ite (fun _ => .bind (Runs.deep.mono fun _ _ h => ?_)) fun hl => ?_
    · rw [h.1]; exact .bind ((rest fun _ => h.2).mono fun _ _ h => .pure h)
    · exact .bind ((rest fun h => absurd h hl).mono fun _ _ h => .pure h)
  | array i len =>
    obtain ⟨hl, e, he, h₁, h₂, -⟩ := parts
    obtain ⟨he, hv⟩ := part_eq_some.1 he
    have : e.size ≤ len * e.size := Nat.le_mul_of_pos_left _ (Nat.pos_of_ne_zero hl)
    refine .bind (.given he (.bind ((Runs.mapM (Nat.le_refl (room m s)) fun k hk s₂ h₂ =>
      (Runs.value wf he hv _ _ s₂).mono fun _ _ h => ⟨Nat.le_trans h.1 h₂, h.2⟩).mono
        fun vs _ ⟨h, hl, _, hm⟩ => .pure ⟨h, ?_⟩)))
    rw [List.length_range] at hl
    subst hl
    exact .array ends fun v hv => by obtain ⟨_, -, h⟩ := hm v hv; exact h
  | map i =>
    obtain ⟨-, -, e, k, v, checks, kn, he, hs, hk, -⟩ := parts
    obtain ⟨he, hv⟩ := part_eq_some.1 he
    obtain ⟨hk, hkv⟩ := part_eq_some.1 hk
    obtain ⟨form, hf, parts⟩ := Node.parts (wf.build he) (by simp [hs]) hv
    have : form = .fields [k, v] := by simpa [Node.form, hs] using hf.symm
    subst this
    obtain ⟨-, ps, hp, -⟩ := parts
    obtain ⟨vn, -, hvn⟩ := (mapM_some hp).1 v (by simp)
    obtain ⟨hvn, hvv⟩ := part_eq_some.1 hvn
    refine .bind (.given he ?_)
    simp only [hs]
    refine .bind ((Runs.items (wf.pos he hv).1).mono fun (ptr, len) s₁ h₁ => ?_)
    let inv (n : Nat) (before : List Value) (s' : Regions) : Prop := room m s' ≤ room m s₁ ∧
      ∃ es : List Entry, before = es.map Entry.value ∧ es.length = n ∧
        (∀ e ∈ es, Valid l ⟨t'.place, k.type⟩ (level + 1) e.1) ∧
        (∀ e ∈ es, Valid l ⟨t'.place, v.type⟩ (level + 1) e.2) ∧ Ascending kn.kind es
    have rest := Runs.foldlM (xs := List.range len) (k := 0) (b := []) (inv := inv)
      (f := fun (before : List Value) (i : Nat) => do
        let key ← Spec.value l m ⟨t'.place, k.type⟩ (ptr + i * e.size) (level + 1)
        if ¬above kn.kind key before then Spec.fail .unsortedMap (ptr + i * e.size)
        return .list [key, ← Spec.value l m ⟨t'.place, v.type⟩ (ptr + i * e.size + v.offset) (level + 1)] :: before)
      ⟨Nat.le_refl _, [], rfl, rfl, nofun, nofun, trivial⟩ fun n b x hx s₂ ⟨h₂, es, hb, hn, ek, ev, asc⟩ => by
        have := h₁.2.1 (by have := List.mem_range.1 hx; omega)
        refine .bind ((Runs.value wf hk hkv _ _ s₂).mono fun key s₃ ⟨h₃, key_valid⟩ => ?_)
        dsimp only
        refine .ite (fun _ => .bind .fail) fun sorted => ?_
        refine .bind ((Runs.value wf hvn hvv _ _ s₃).mono fun val _ ⟨h, val_valid⟩ => .pure ⟨by omega, ?_⟩)
        refine ⟨(key, val) :: es, by rw [hb]; rfl, by simp [hn], ?_, ?_, hb ▸ Classical.not_not.1 sorted, asc⟩
        · exact fun e he => (List.mem_cons.1 he).elim (· ▸ key_valid) (ek e)
        · exact fun e he => (List.mem_cons.1 he).elim (· ▸ val_valid) (ev e)
    have rest (deep : 0 < len → level + 1 + vn.height ≤ maxLevel) :=
      rest.mono (post' := fun vs s' => room m s' ≤ room m s ∧ Valid l t level (.list vs.reverse))
        fun vs _ ⟨h, es, hb, hn, ek, ev, asc⟩ => by
          rw [List.length_range, Nat.zero_add] at hn
          refine ⟨Nat.le_trans h h₁.1, hb ▸ .map ends he hs hk hvn (hn ▸ h₁.2.2) (fun ne => deep ?_) ek ev asc⟩
          rw [← hn]; exact List.length_pos_iff.2 ne
    refine .ite (fun _ => .bind (.given hvn (.bind (Runs.deep.mono fun _ _ h => ?_)))) fun hl => ?_
    · rw [h.1]
      exact .bind (.given hk (.bind ((rest fun _ => h.2).mono fun _ _ h => .pure h)))
    · exact .bind (.given hk (.bind ((rest fun h => absurd h hl).mono fun _ _ h => .pure h)))
  | box i =>
    obtain ⟨-, -, e, he⟩ := parts
    obtain ⟨he, hv⟩ := part_eq_some.1 he
    refine .ite (fun _ => .bind .fail) fun _ => .bind (.given he (.bind (Runs.region.mono fun _ s₁ h₁ => ?_)))
    have := h₁.2 (Nat.ne_of_gt (wf.pos he hv).1)
    refine .bind (Runs.deep.mono fun _ _ h => h.1 ▸ .bind ((Runs.value wf he hv _ _ s₁).mono
      fun _ _ h' => .pure ⟨?_, .box ends he h.2 h'.2⟩))
    have := h'.1
    omega
  | fields fs =>
    obtain ⟨-, ps, hp, -, ha, hs, hh⟩ := parts
    refine .bind ((Runs.mapM (post := fun f v => Valid l ⟨t'.place, f.type⟩ (level + 1) v)
      (Nat.le_refl (room m s)) fun f hf s₂ h₂ => ?_).mono
        fun _ _ ⟨h, hl, hz, _⟩ => .pure ⟨h, .fields ends hl hz⟩)
    obtain ⟨e, he, hfe⟩ := (mapM_some hp).1 f hf
    obtain ⟨hfe, hv⟩ := part_eq_some.1 hfe
    have h₁ := (wf.fit hp ha hs).2.2 e he
    have h₄ : e.height ≤ largest (·.height) ps 0 := le_largest he
    exact (Runs.value wf hfe hv _ _ s₂).mono fun _ _ h => ⟨Nat.le_trans h.1 h₂, h.2⟩
  | cases payloads size add =>
    obtain ⟨hd, ps, hp, ha, hs⟩ := parts
    dsimp only
    split
    · rename_i payload hc
      split
      · rename_i i
        obtain ⟨e, he, hie⟩ := (mapM_some hp).1 i
          (List.mem_filterMap.2 ⟨_, List.mem_of_getElem? hc, rfl⟩)
        obtain ⟨hie, hv⟩ := part_eq_some.1 hie
        have h₁ : 1 ≤ d.align := ha ▸ Nat.le_trans (hd ▸ one_le_discSize _) least_le_largest
        have h₂ := le_roundUp (n := d.align + largest (·.size) ps 0) h₁
        have h₃ : e.size ≤ largest (·.size) ps 0 := le_largest he
        refine .bind (.given hie (.bind (Runs.deep.mono fun _ _ h => ?_)))
        rw [h.1]
        exact .bind ((Runs.value wf hie hv _ _ s).mono fun _ _ h' =>
          .pure ⟨h'.1, .payload ends uint_lt hc hie h.2 h'.2⟩)
      · rename_i none_
        have : payload = none := by cases payload <;> simp_all
        exact .pure ⟨Nat.le_refl _, .case ends uint_lt (this ▸ hc)⟩
    · exact .fail
termination_by (room m s, n.size, n.height)
decreasing_by all_goals simp only [Prod.lex_def, true_and]; omega

/-- In a well formed list of schemas, validation gives a value of the type or an error, for any
bytes. -/
theorem total (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n) (values : n.kind.hasValues)
    (off : Nat) : ∃ r, validate l m t off = some r ∧
      ∀ v used, r = .ok (v, used) → n.height ≤ maxLevel ∧ Valid l t 0 v := by
  have : Runs (arena l m t off) [] fun v _ => n.height ≤ maxLevel ∧ Valid l t 0 v := by
    unfold arena
    dsimp only
    refine .ite (fun _ => .bind .fail) fun _ => .bind (.given h (.bind (Runs.region.mono fun _ _ _ => ?_)))
    exact .bind (Runs.deep.mono fun _ _ h' => (Runs.value wf h values ..).mono fun _ _ hv =>
      ⟨by have := h'.2; omega, hv.2⟩)
  unfold Runs at this
  unfold validate
  split at this
  · cases this
  · exact ⟨_, ‹_›, fun _ _ h => by cases h⟩
  · exact ⟨_, ‹_›, fun _ _ h => by cases h; exact this⟩

end Spec
