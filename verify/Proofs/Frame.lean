import Proofs.Open

/-! The frames of a walk: what is left of a list, a map or the records that the walk goes back to. -/

open Aeneas Aeneas.Std Result

namespace laze
open node (LayoutNode Record)
open view.valid (ValidateError Validator)
open view.walk (Part Frame Opened)
open formats.layout (NodeKind)
open Spec (Schemas Node)

variable {S : Type} {I : view.valid.Claimed S} (M : Lawful I) (list : Slice linked.Linked) (l : Schemas) (m : Slice U8)

/-- What is checked of a record, from its check `j` on. -/
def record (l : Schemas) (m : Spec.Mem) (place : Nat) (cs : List Spec.Check) (level j off : Nat) : Spec.Read Unit :=
  (cs.drop j).forM fun c => Spec.check l m ⟨place, c.type⟩ (off + c.offset) (level + c.levels)

/-- What is checked of `left` records, from the check `j` of the first on. -/
def records (l : Schemas) (m : Spec.Mem) (place : Nat) (cs : List Spec.Check) (size level j : Nat) : Nat → Nat → Spec.Read Unit
  | 0, _ => pure ()
  | left + 1, off => do record l m place cs level j off; each (record l m place cs level 0) size left (off + size)

/-- The list of `checks` that `x` has starts at `first`. -/
def First (x : LayoutNode) (first : Nat) : Prop := ∃ r, LayoutNode.shape x = ok (.Record r) ∧ r.checks.first.val = first

/-- `f` is a frame in which the checks `R` are left. -/
inductive IsFrame : Frame → Spec.Read Unit → Prop
  | fields {f : Frame} {n : Node} {fs cs j x first} (step : f.step = .Fields) (node : l.node (tyOf f.ty) = some n)
      (shape : n.shape = .record fs cs) (ex : Layouts.node list f.ty = ok x) (start : First x first)
      (at_ : f.at.val = first + j * 12) (hj : j < cs.length) (within : f.src.val + f.left.val * n.size ≤ m.length)
      (deep : f.level.val + n.height ≤ 65) (same : f.dst = f.src) :
      IsFrame f (records l (mem m) f.ty.place.val cs n.size f.level.val j f.left.val f.src.val)
  | elems {f : Frame} {n : Node} (step : f.step = .Elems) (node : l.node (tyOf f.ty) = some n) (values : n.kind.hasValues)
      (within : f.src.val + f.left.val * n.size ≤ m.length) (deep : f.level.val + n.height ≤ 64) (same : f.dst = f.src)
      (left : 0 < f.left.val) :
      IsFrame f (each (fun off => Spec.check l (mem m) (tyOf f.ty) off f.level.val) n.size f.left.val f.src.val)
  | entries {f : Frame} {e k v nk nv} {after : Bool} (step : f.step = .Entries) (node : l.node (tyOf f.ty) = some e)
      (entry : IsEntry l f.ty.place.val e k v nk nv)
      (at_ : 0 < f.at.val ↔ after = true) (prev : after = true → e.size ≤ f.src.val ∧ KeyOk (mem m) nk.kind (f.src.val - e.size))
      (within : f.src.val + f.left.val * e.size ≤ m.length) (deep : f.level.val + nv.height ≤ 64) (same : f.dst = f.src) :
      IsFrame f (entries l (mem m) f.ty.place.val k v nk.kind e.size f.level.val after f.left.val f.src.val)

/-- What is left after a step that may give a frame of a level above `level`: `K`, and before it that frame. -/
def Framed (level : Nat) (K : Spec.Read Unit) (o : Option Frame) (s : Spec.Read Unit) (used : Spec.Regions) (v : Validator S) : Prop :=
  Kept M m used v ∧ match o with
    | none => s = K
    | some f => ∃ R, IsFrame list l m f R ∧ level < f.level.val ∧ s = (do R; K)

variable {M list l m} {v : Validator S} {used : Spec.Regions} {K : Spec.Read Unit}

theorem span_eq {mem : Slice U8} {fs : List Spec.Field} {cs : List Spec.Check} {r : Record}
    (small : mem.length ≤ U32.max) (shape : IsShape mem (.record fs cs) (.Record r)) :
    ∃ last, view.walk.span (Visit I) r = ok (r.checks.first, last) ∧ last.val = r.checks.first.val + cs.length * 12 := by
  obtain ⟨-, len, within, -⟩ := shape
  obtain ⟨n, en, hn⟩ := ok_of_spec (U32.mul_spec (x := r.checks.len) (y := 12#u32) (by show r.checks.len.val * 12 ≤ _; rw [len]; omega))
  have hn : n.val = r.checks.len.val * 12 := hn
  obtain ⟨last, es, hs⟩ := ok_of_spec (U32.add_spec (x := r.checks.first) (y := n) (by rw [hn, len]; omega))
  refine ⟨last, ?_, by rw [hs, hn, len]⟩
  rw [view.walk.span, checks_eq, bind_ok, ite_eq_left rfl, node.Check.SIZE]
  show Std.bind (ok _) _ = _
  rw [bind_ok]
  show Std.bind (r.checks.len * 12#u32) _ = _
  rw [en, bind_ok]
  show Std.bind (r.checks.first + n) _ = _
  rw [es, bind_ok]

theorem record_eq {x : LayoutNode} {fs : List Spec.Field} {cs : List Spec.Check} {r : Record}
    (small : x.mem.length ≤ U32.max) (ex : LayoutNode.shape x = ok (.Record r)) (shape : IsShape x.mem (.record fs cs) (.Record r))
    {p : Part} (level : p.level.val ≤ 64) (n : U32) : ∃ o, view.walk.record (Visit I) r p n = ok o ∧
      if cs = [] then o = none else ∃ f first, o = some f ∧ f.step = .Fields ∧ f.ty = p.ty ∧ f.src = p.src ∧ f.dst = p.dst ∧
        f.left = n ∧ f.level.val = p.level.val + 1 ∧ First x first ∧ f.at.val = first := by
  obtain ⟨last, es, hl⟩ := span_eq (I := I) small shape
  rw [view.walk.record, es, bind_ok]
  show ∃ o, core.bool.Bool.then _ (r.checks.first != last) _ = ok o ∧ _
  by_cases hc : cs = []
  · subst hc
    have : r.checks.first = last := UScalar.eq_of_val_eq (by rw [hl]; rfl)
    rw [this, bne_self_eq_false]
    exact ⟨none, rfl, by rw [ite_eq_left rfl]⟩
  · have : r.checks.first ≠ last := fun h => by
      have : 0 < cs.length := List.length_pos_iff.2 hc
      rw [← h] at hl; omega
    have cast : (UScalar.cast .U8 p.level).val = p.level.val := by
      rw [UScalar.cast_val_eq]; exact Nat.mod_eq_of_lt (by show _ < 2 ^ 8; omega)
    obtain ⟨lv, el, hv⟩ := ok_of_spec (U8.add_spec (x := UScalar.cast .U8 p.level) (y := 1#u8) (by rw [cast]; show p.level.val + 1 ≤ _; scalar_tac))
    rw [bne_iff_ne.2 this]
    show ∃ o, Std.bind _ _ = ok o ∧ _
    refine ⟨_, bind_of_eq (a := ⟨p.ty, .Fields, lv, p.src, p.dst, n, r.checks.first⟩) ?_, ?_⟩
    · show Std.bind (lift (UScalar.cast .U8 p.level)) _ = _
      rw [lift, bind_ok, el, bind_ok]
    · rw [ite_eq_right hc]
      exact ⟨_, _, rfl, rfl, rfl, rfl, rfl, rfl, by rw [hv, cast]; rfl, ⟨r, ex, rfl⟩, rfl⟩

def isText : NodeKind → Bool
  | .String | .Trusted => true
  | _ => false

theorem text_eq (k : NodeKind) : linked.NodeKind.is_text k = ok (isText k) := by cases k <;> rfl

theorem isText_iff {k : NodeKind} : isText k = true ↔ kindOf k = .string ∨ kindOf k = .trusted := by
  cases k <;> simp [isText, kindOf]

theorem flags_le {p : Nat} {n : Node} (h : l.build p n = some n) {count : Nat} (hs : n.shape = .labels count) (hk : n.kind = .flags) :
    count ≤ 32 := by
  obtain ⟨kind, plain, height, align, size, shape⟩ := n
  cases hs; cases hk
  simp only [Schemas.build, Option.bind_eq_bind, Option.bind_eq_some_iff, Spec.guard_eq_some] at h
  obtain ⟨_, h, -⟩ := h; exact h.2

/-- A leaf is visited by its kind. -/
theorem visit_agree (wf : l.WellFormed) {t : Spec.Ty} {n : Node} (node : l.node t = some n) (values : n.kind.hasValues)
    (hs : n.shape = .leaf ∨ ∃ c, n.shape = .labels c) {x : LayoutNode} (hx : Shows x n) {k : NodeKind} (hk : kindOf k = n.kind)
    (kept : Kept M m used v) {src : U32}
    (within : src.val + n.size ≤ m.length) (level : Nat) (dst : U32) :
    Agree (if isText k then (Visit I).string v src dst else (Visit I).leaf v k x src dst) (Spec.check l (mem m) t src.val level) used
      fun _ _ used' v' => Kept M m used' v' := by
  have base b : n.shape ≠ .base b := by rcases hs with h | ⟨_, h⟩ <;> rw [h] <;> exact nofun
  have data := Schemas.data_self (left := 257) node base
  obtain ⟨form, hf, parts⟩ := Node.parts (wf.build node) base values
  obtain ⟨holds, rfl⟩ := kept
  cases text : isText k with
  | true =>
    have kind := isText_iff.1 text
    rw [hk] at kind
    have leaf : n.shape = .leaf := by
      have := shape_kind (wf.build node) base values
      rcases kind with h | h <;> rw [h] at this <;> exact this
    cases Option.some.inj (hf.symm.trans (by rcases kind with h | h <;> simp [Node.form, leaf, h] : n.form = some .text))
    rw [ite_eq_left rfl, check_text data leaf kind]
    exact string_agree M holds (by rw [← parts.1]; exact within) dst
  | false =>
    have kind : n.kind ≠ .string ∧ n.kind ≠ .trusted := not_or.1 fun h =>
      Bool.noConfusion (text.symm.trans (isText_iff.2 (by rw [hk]; exact h)))
    rw [ite_eq_right Bool.false_ne_true, check_leaf data hs kind hf parts]
    refine leaf_agree M holds hx hk src within ?_ dst
    have := shape_kind (wf.build node) base values
    split
    · rename_i h; rw [h] at this; simp [Node.form, this, h] at hf; subst hf; exact parts.1
    · rename_i h; rw [h] at this; simp [Node.form, this, h] at hf; subst hf; exact parts.1
    · rename_i h; rw [h] at this; obtain ⟨c, this⟩ := this; simp [Node.form, this, h] at hf; subst hf; rw [parts.1]; exact Spec.discSize_eq _
    · rename_i h; rw [h] at this; obtain ⟨c, this⟩ := this; simp [Node.form, this, h] at hf; subst hf
      rw [parts.1, this]; exact ⟨Spec.flagsSize_eq _, flags_le (wf.build node) this h⟩
    · trivial

/-- The next index of a loop. -/
theorem next_some {i n : U32} (h : i.val < n.val) : ∃ i' : U32,
    core.iter.range.IteratorRange.next core.iter.range.StepU32 ⟨i, n⟩ = ok (some i, ⟨i', n⟩) ∧ i'.val = i.val + 1 := by
  unfold core.iter.range.IteratorRange.next
  show ∃ i', Std.bind (ok (decide (i.val < n.val))) _ = _ ∧ _
  rw [bind_ok, decide_eq_true h, ite_eq_left rfl]
  show ∃ i', Std.bind (ok i) _ = _ ∧ _
  rw [bind_ok]
  show ∃ i', Std.bind (core.iter.range.UScalarStep.forward_checked i 1#usize) _ = _ ∧ _
  have : i.val + (1#usize).val ≤ UScalar.max .U32 := by
    rw [UScalar.max_UScalarTy_U32_eq]; show i.val + 1 ≤ _; scalar_tac
  rw [core.iter.range.UScalarStep.forward_checked, dite_eq_left this, bind_ok]
  exact ⟨_, rfl, by simp⟩

theorem next_none {i n : U32} (h : ¬i.val < n.val) :
    core.iter.range.IteratorRange.next core.iter.range.StepU32 ⟨i, n⟩ = ok (none, ⟨i, n⟩) := by
  unfold core.iter.range.IteratorRange.next
  show Std.bind (ok (decide (i.val < n.val))) _ = _
  rw [bind_ok, decide_eq_false h]; rfl

/-- The leaves at the end of a loop over them. -/
theorem leaves_loop_upto {kind : NodeKind} {x : LayoutNode} {p : Part} {size n : U32} {text : Bool} {g : Nat → Spec.Read Unit}
    (small : m.length ≤ U32.max) (within : p.src.val + n.val * size.val ≤ m.length) (same : p.dst = p.src)
    (visit : ∀ (src : U32) (v : Validator S) used, Kept M m used v → src.val + size.val ≤ m.length →
      Agree (if text then (Visit I).string v src src else (Visit I).leaf v kind x src src) (g src.val) used
        fun _ _ used' v' => Kept M m used' v')
    (left : Nat) {i : U32} (hi : i.val + left = n.val) {v : Validator S} {used : Spec.Regions} (kept : Kept M m used v) :
    Upto (view.walk.leaves_loop (Visit I) ⟨i, n⟩ v kind x.mem x.fixed p size text)
      (do each g size.val left (p.src.val + i.val * size.val); K) used fun _ s used v => s = K ∧ Kept M m used v := by
  induction left generalizing i v used with
  | zero =>
    rw [view.walk.leaves_loop, loop]
    show Upto (Std.bind (view.walk.leaves_loop.body _ _ _ _ _ _ _ _ _) _) _ _ _
    rw [view.walk.leaves_loop.body, next_none (by omega), bind_ok]
    show Upto (Std.bind (ok _) _) (pure () >>= fun _ => K) _ _
    rw [bind_ok, pure_bind]
    exact .ok ⟨rfl, kept⟩
  | succ left ih =>
    obtain ⟨i', e, hi'⟩ := next_some (i := i) (n := n) (by omega)
    have hle : (i.val + 1) * size.val ≤ n.val * size.val := Nat.mul_le_mul_right _ (by omega)
    rw [Nat.succ_mul] at hle
    obtain ⟨o, eo, ho⟩ := ok_of_spec (U32.mul_spec (x := i) (y := size) (by omega))
    obtain ⟨src, es, hs⟩ := ok_of_spec (U32.add_spec (x := p.src) (y := o) (by omega))
    rw [view.walk.leaves_loop, loop]
    show Upto (Std.bind (view.walk.leaves_loop.body _ _ _ _ _ _ _ _ _) _) _ _ _
    rw [view.walk.leaves_loop.body, e, bind_ok]
    show Upto (Std.bind (Std.bind (i * size) _) _) _ _ _
    rw [eo, bind_ok, same, es, bind_ok, bind_ok, each, bind_assoc, ← ho, ← hs]
    have step := visit src v used kept (by omega)
    cases text
    all_goals
      simp only [Bool.false_eq_true, ite_false, ite_true] at step ⊢
      show Upto (Std.bind (Std.bind _ _) _) _ _ _
      rw [Std.bind_assoc]
      refine (Upto.agree step).bind (by breaks) ?_
      rintro _ _ used' v' ⟨_, rfl, -, kept'⟩
      continues
      rw [bind_ok]
      have := ih (i := i') (by omega) kept'
      rw [view.walk.leaves_loop, hi', Nat.succ_mul, ← ho, ← Nat.add_assoc, ← hs] at this
      exact this

theorem each_succ {g : Nat → Spec.Read Unit} {size left off : Nat} : each g size (left + 1) off = (do g off; each g size left (off + size)) := rfl

/-- A record is checked by its checks. -/
theorem record_check (wf : l.WellFormed) {t : Spec.Ty} {n : Node} (node : l.node t = some n) {fs : List Spec.Field}
    {cs : List Spec.Check} (hs : n.shape = .record fs cs) {level : Nat} :
    (fun off => Spec.check l (mem m) t off level) = record l (mem m) t.place cs (level + 1) 0 :=
  funext fun off => Spec.checks_enough wf (Schemas.data_self (left := 257) node (by rw [hs]; exact nofun)) hs off level

theorem each_records {place size level off : Nat} {cs : List Spec.Check} : {left : Nat} →
    each (record l (mem m) place cs level 0) size left off = records l (mem m) place cs size level 0 left off
  | 0 => rfl
  | _ + 1 => rfl

/-- The frame of `n` records at `p`. -/
theorem record_framed (kept : Kept M m used v) {p : Part} {n : U32} {e : Node} {x : LayoutNode}
    (node : l.node (tyOf p.ty) = some e) (ex : Layouts.node list p.ty = ok x) (hx : Shows x e) {r : Record}
    (es : LayoutNode.shape x = ok (.Record r)) {fs : List Spec.Field} {cs : List Spec.Check} (hs : e.shape = .record fs cs)
    (shape : IsShape x.mem (.record fs cs) (.Record r)) (within : p.src.val + n.val * e.size ≤ m.length)
    (deep : p.level.val + e.height ≤ 64) (same : p.dst = p.src) {level : Nat} (hl : level ≤ p.level.val) :
    ∃ o, view.walk.record (Visit I) r p n = ok o ∧
      Framed M list l m level K o (do records l (mem m) p.ty.place.val cs e.size (p.level.val + 1) 0 n.val p.src.val; K) used v := by
  obtain ⟨o, eo, ho⟩ := record_eq (I := I) hx.small es shape (p := p) (by omega) n
  refine ⟨o, eo, kept, ?_⟩
  split at ho
  · rename_i hc
    subst ho hc
    dsimp only
    rw [← each_records, each_pure (g := record l (mem m) p.ty.place.val [] (p.level.val + 1) 0) (fun _ => rfl), pure_bind]
  · rename_i hc
    obtain ⟨f, first, rfl, step, ty, src, dst, left, lv, start, at_⟩ := ho
    refine ⟨_, .fields (list := list) step (by rw [ty]; exact node) hs (by rw [ty]; exact ex) start (by omega)
      (List.length_pos_iff.2 hc) (by rw [src, left]; exact within) (by omega) (by rw [src, dst]; exact same), by omega, ?_⟩
    rw [ty, left, src, lv]

/-- The elements of a list or an array are visited at once if they are leaves, or in a frame. -/
theorem elems_upto (wf : l.WellFormed) (kept : Kept M m used v) {p : Part} {n : U32} {e : Node} {x : LayoutNode}
    (node : l.node (tyOf p.ty) = some e) (values : e.kind.hasValues) (base : ∀ b, e.shape ≠ .base b)
    (ex : Layouts.node list p.ty = ok x) (hx : Shows x e) (small : m.length ≤ U32.max) (within : p.src.val + n.val * e.size ≤ m.length)
    (deep : 0 < n.val → p.level.val + e.height ≤ 64) (same : p.dst = p.src) {level : Nat} (hl : level < p.level.val) :
    Upto (view.walk.elems (Visit I) v x p n false)
      (do each (fun off => Spec.check l (mem m) (tyOf p.ty) off p.level.val) e.size n.val p.src.val; K) used
      (Framed M list l m level K) := by
  rw [view.walk.elems]
  by_cases zero : n = 0#u32
  · subst zero
    rw [ite_eq_left rfl]
    show Upto _ (pure () >>= fun _ => K) _ _
    rw [pure_bind]; exact .ok ⟨kept, rfl⟩
  have pos : 0 < n.val := Nat.pos_of_ne_zero fun h => zero (UScalar.eq_of_val_eq h)
  have deep := deep pos
  rw [ite_eq_right zero, ite_eq_right Bool.false_ne_true, checks_eq, bind_ok, ite_eq_left rfl]
  refine .of_eq (bind_of_eq hx.plain) ?_
  by_cases plain : e.plain = true
  · rw [ite_eq_left plain, each_pure (fun off => wf.plain node plain off _), pure_bind]
    exact .ok ⟨kept, rfl⟩
  obtain ⟨s, es, shape⟩ := hx.shape
  rw [ite_eq_right plain]
  refine .of_eq (bind_of_eq es) ?_
  rw [ite_eq_right Bool.false_ne_true]
  have cast : (UScalar.cast .U8 p.level).val = p.level.val := by
    rw [UScalar.cast_val_eq]; exact Nat.mod_eq_of_lt (by show _ < 2 ^ 8; omega)
  have frame : Framed M list l m level K (some ⟨p.ty, .Elems, UScalar.cast .U8 p.level, p.src, p.dst, n, 0#u32⟩)
      (do each (fun off => Spec.check l (mem m) (tyOf p.ty) off p.level.val) e.size n.val p.src.val; K) used v :=
    ⟨kept, _, .elems (list := list) rfl node values within (by dsimp only; omega) same pos, by dsimp only; omega, by dsimp only; rw [cast]⟩
  have leaves (hs : e.shape = .leaf ∨ ∃ c, e.shape = .labels c) : Upto (Std.bind (LayoutNode.kind x) fun nk =>
        Std.bind (view.walk.leaves (Visit I) v nk x p n) fun (r, v1) =>
          Std.bind (core.result.Result.map
            (view.walk.elems.closure.Insts.CoreOpsFunctionFnOnceTupleTupleOptionFrame (Visit I)) r ()) fun r1 => ok (r1, v1))
      (do each (fun off => Spec.check l (mem m) (tyOf p.ty) off p.level.val) e.size n.val p.src.val; K) used (Framed M list l m level K) := by
    obtain ⟨k, ek, hk⟩ := hx.kind
    obtain ⟨size, ez, hz⟩ := hx.size
    rw [ek, bind_ok, view.walk.leaves, ez, bind_ok, text_eq, bind_ok]
    have := leaves_loop_upto (K := K) (I := I) (M := M) (kind := k) (x := x) (p := p) (size := size) (n := n) (text := isText k)
      (g := fun off => Spec.check l (mem m) (tyOf p.ty) off p.level.val) small (by rw [hz]; exact within) same
      (fun src v used kept h => visit_agree wf node values hs hx hk kept (by rw [← hz]; exact h) _ _) n.val (i := 0#u32) (by show 0 + _ = _; omega) kept
    rw [show (0#u32).val = 0 from rfl, Nat.zero_mul, Nat.add_zero, hz] at this
    refine this.bind (fun e w => ⟨w, bind_ok _ _⟩) ?_
    rintro _ s' used' v' ⟨rfl, kept⟩
    exact .of_eq (y := ok (.Ok none, v')) (by show Std.bind (Std.bind (ok none) _) _ = _; rw [bind_ok, bind_ok]) (.ok ⟨kept, rfl⟩)
  cases hs : e.shape <;> rw [hs] at shape <;> cases s <;> try exact shape.elim
  · exact leaves (.inl hs)
  · exact leaves (.inr ⟨_, hs⟩)
  · exact .of_eq (bind_ok _ _) (.ok frame)
  · rename_i fs cs nr
    obtain ⟨o, eo, framed⟩ := record_framed kept node ex hx es hs shape within deep same (Nat.le_of_lt hl) (K := K)
    rw [record_check wf node hs, each_records]
    exact .of_eq (bind_of_eq eo) (.ok framed)
  · exact .of_eq (bind_ok _ _) (.ok frame)
  · exact absurd hs (base _)

end laze
