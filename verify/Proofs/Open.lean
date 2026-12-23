import Proofs.Layout
import Proofs.Upto

/-! How the validator opens a part of a value: what it checks at once, and what it leaves for later. -/

open Aeneas Aeneas.Std Result

namespace laze
open node (LayoutNode Held Variant)
open view.valid (ValidateError Validator)
open view.walk (Part Frame Opened)
open formats.layout (NodeKind)
open Spec (Schemas Node)

variable {S : Type} {I : view.valid.Claimed S} (M : Lawful I) (list : Slice linked.Linked) (l : Schemas) (m : Slice U8)

/-- `p` is a part of a value, of the node `n`. -/
structure IsPart (p : Part) (n : Node) : Prop where
  node : l.node (tyOf p.ty) = some n
  values : n.kind.hasValues
  within : p.src.val + n.size ≤ m.length
  deep : p.level.val + n.height ≤ 64
  same : p.dst = p.src

/-- What the spec checks of the part `p`. -/
def checkPart (p : Part) : Spec.Read Unit := Spec.check l (mem m) (tyOf p.ty) p.src.val p.level.val

/-- A bound of the parts that a part of the node `n` leads to without a frame. -/
def bound (used : Spec.Regions) (n : Node) : Nat :=
  Spec.room (mem m) used * 2 ^ 30 + 2 * n.size + match n.shape with | .base _ => 1 | _ => 0

/-- What is left after a step that may give a part: `K`, and before it that part. -/
def Next (N level : Nat) (K : Spec.Read Unit) (o : Option Part) (s : Spec.Read Unit) (used : Spec.Regions) (v : Validator S) : Prop :=
  Kept M m used v ∧ match o with
    | none => s = K
    | some q => (∃ n, IsPart l m q n ∧ bound m used n < N) ∧ level ≤ q.level.val ∧ s = (do checkPart l m q; K)

variable {M list l m} {v : Validator S} {used : Spec.Regions} {K : Spec.Read Unit} {N : Nat}

theorem Shows.height_le {x : LayoutNode} {n : Node} (h : Shows x n) : n.height ≤ 255 := by
  obtain ⟨off, -, hn, -⟩ := h.node
  obtain ⟨k, s, -, -, rfl⟩ := node_parts hn
  exact Nat.le_of_lt_succ Spec.uint_lt

theorem deep_bind {n : Node} {off level : Nat} : (do Spec.deep n off level; K) =
    if Spec.maxLevel < level + n.height then Spec.fail .depthLimit off >>= fun _ : Unit => K else K := by
  unfold Spec.deep; split <;> rfl

theorem target_upto (h : IsSchemas list l) (wf : l.WellFormed) (kept : Kept M m used v) {p : Part} {n : Node}
    (node : l.node (tyOf p.ty) = some n) (values : n.kind.hasValues) (within : p.src.val + n.size ≤ m.length) (same : p.dst = p.src)
    (level : p.level.val ≤ 64) (hN : bound m used n < N) :
    Upto (view.walk.target Layouts (Visit I) v list p) (do Spec.deep n p.src.val p.level.val; checkPart l m p; K) used
      (Next M l m N p.level.val K) := by
  obtain ⟨x, ex, hx⟩ := h.node node
  obtain ⟨height, eh, hh⟩ := hx.height
  have small : height.val ≤ 255 := hh ▸ hx.height_le
  obtain ⟨sum, es, hs⟩ := ok_of_spec (U32.add_spec (x := p.level) (y := height) (by scalar_tac))
  rw [view.walk.target, checks_eq, bind_ok, ite_eq_left rfl, ex, bind_ok, eh, bind_ok, es, bind_ok, deep_bind, view.MAX_DEPTH]
  by_cases hd : Spec.maxLevel < p.level.val + n.height
  · have hd' : 64 < p.level.val + n.height := hd
    rw [ite_eq_left (show 64#u32 < sum by show 64 < sum.val; omega), ite_eq_left hd]
    show Upto (Std.bind (ok (ValidateError.Invalid ⟨.DepthLimit, p.src⟩, v)) _) _ _ _
    rw [bind_ok]; exact .err rfl rfl
  · have hd' : ¬64 < p.level.val + n.height := hd
    rw [ite_eq_right (show ¬64#u32 < sum by show ¬64 < sum.val; omega), ite_eq_right hd, hx.plain, bind_ok]
    by_cases plain : n.plain = true
    · rw [ite_eq_left plain, checkPart, wf.plain node plain, pure_bind]
      exact .ok ⟨kept, rfl⟩
    · rw [ite_eq_right plain]
      exact .ok ⟨kept, ⟨n, ⟨node, values, within, by omega, same⟩, hN⟩, Nat.le_refl _, rfl⟩

/-- A node says of a value what its data node says. -/
theorem data_same (wf : l.WellFormed) {t t' : Spec.Ty} {n d : Node} (h : l.node t = some n) (hd : l.data t = some (t', d)) :
    l.node t' = some d ∧ (∀ b, d.shape ≠ .base b) ∧ d = { n with shape := d.shape } ∧ l.data t' = some (t', d) := by
  obtain ⟨_, _, data, hn, base, e⟩ := wf.data h
  cases hd.symm.trans data
  exact ⟨hn, base, e, Schemas.data_self hn base⟩

theorem payload_upto (h : IsSchemas list l) (wf : l.WellFormed) (kept : Kept M m used v) {p : Part} {x : LayoutNode}
    {d n : Node} (hx : Shows x d) (node : l.node (tyOf p.ty) = some n) (values : n.kind.hasValues)
    (small : m.length ≤ U32.max) (within : p.src.val + d.size ≤ m.length) (inside : d.align + n.size ≤ d.size) (same : p.dst = p.src)
    (level : p.level.val ≤ 64) (hN : bound m used n < N) :
    Upto (view.walk.payload Layouts (Visit I) v list x p) (do
      Spec.deep n (p.src.val + d.align) p.level.val
      Spec.check l (mem m) (tyOf p.ty) (p.src.val + d.align) p.level.val
      K) used (Next M l m N p.level.val K) := by
  obtain ⟨align, ea, ha⟩ := hx.payload_offset
  obtain ⟨src, es, hs⟩ := ok_of_spec (U32.add_spec (x := p.src) (y := align) (by omega))
  rw [view.walk.payload, ea, bind_ok, es, bind_ok, same, es, bind_ok, ← ha, ← hs]
  exact target_upto (p := { p with src, dst := src }) h wf kept node values (by dsimp only; omega) rfl level hN

theorem bound_lt {n n' : Node} (h : n'.size < n.size) : bound m used n' < bound m used n := by
  unfold bound; split <;> split <;> omega

/-- A step that reads a discriminant. -/
theorem disc_upto (kept : Kept M m used v) {size cases off : U32} {sz cs : Nat} (hs : size.val = sz) (hc : cases.val = cs)
    (sizes : sz = 1 ∨ sz = 2 ∨ sz = 4) (within : off.val + sz ≤ m.length) (dst : U32) {f : Nat → Spec.Read Unit} :
    Upto ((Visit I).disc v size cases off dst)
      ((if cs ≤ (mem m).uint off.val sz then Spec.fail .badDiscriminant off.val else pure ((mem m).uint off.val sz)) >>= f) used
      fun a s' used' v' => a.val < cs ∧ s' = f a.val ∧ used' = used ∧ Kept M m used v' := by
  obtain ⟨holds, rfl⟩ := kept
  subst hs hc
  refine (Upto.agree (disc_agree M holds sizes within dst)).mono ?_
  rintro a _ used' v' ⟨b, rfl, e, hb, kept⟩
  split at e
  · cases e
  · cases e; exact ⟨by omega, by rw [hb], rfl, kept⟩

theorem option_upto (h : IsSchemas list l) (wf : l.WellFormed) (kept : Kept M m used v) {p : Part} {n : Node}
    (hp : IsPart l m p n) (kind : n.kind = .option) (small : m.length ≤ U32.max) (hN : bound m used n ≤ N) :
    Upto (view.walk.option Layouts (Visit I) v list p) (do checkPart l m p; K) used (Next M l m N p.level.val K) := by
  obtain ⟨t', d, form, data, hd, hf, parts, size, align, height⟩ := wf.ends hp.node hp.values
  obtain ⟨-, base, e, -⟩ := data_same wf hp.node data
  have hk : d.kind = .option := by rw [e]; exact kind
  obtain ⟨i, len, hs⟩ : ∃ i len, d.shape = .elem i len := by have := shape_kind (wf.build hd) base (by rw [hk]; rfl); rwa [hk] at this
  have hf' : d.form = some (.cases [none, some i] 1 0) := by simp [Node.form, hs, hk]
  cases Option.some.inj (hf.symm.trans hf')
  have within := hp.within
  rw [checkPart, check_cases data hf, bind_assoc, view.walk.option]
  refine (disc_upto kept (size := 1#u32) (cases := 2#u32) (sz := 1) (cs := 2) rfl rfl (.inl rfl)
    (by have := (wf.pos hp.node hp.values).1; omega) p.dst).bind (by raises) ?_
  rintro a _ used' v' ⟨hlt, rfl, rfl, kept'⟩
  goes_on
  by_cases zero : a = 0#u32
  · subst zero
    show Upto (if 0#u32 = 0#u32 then ok (.Ok none, v') else _) (pure () >>= fun _ => K) _ _
    rw [ite_eq_left rfl, pure_bind]; exact .ok ⟨kept', rfl⟩
  obtain rfl : a = 1#u32 := UScalar.eq_of_val_eq (by
    have : a.val ≠ 0 := fun h => zero (UScalar.eq_of_val_eq h)
    show a.val = 1; omega)
  obtain ⟨n', part, inside, -⟩ := case_within parts (i := i) (by simp)
  obtain ⟨hn, values⟩ := Spec.part_eq_some.1 part
  obtain ⟨ty, et, rfl⟩ := h.data data
  obtain ⟨x, ex, hx⟩ := h.node hd
  obtain ⟨s, es, shape⟩ := hx.shape
  rw [hs] at shape
  cases s <;> try exact shape.elim
  rename_i w
  obtain ⟨j, c⟩ := w
  obtain ⟨rfl, -⟩ : j.val = i ∧ c.val = len := shape
  show Upto (if 1#u32 = 0#u32 then _ else Std.bind (linked.data Layouts list p.ty) _) (do
    (do Spec.deep (← Spec.given (l.node ⟨ty.place.val, j.val⟩)) (p.src.val + d.align) (p.level.val + 0)
        Spec.check l (mem m) ⟨ty.place.val, j.val⟩ (p.src.val + d.align) (p.level.val + 0))
    K) _ _
  rw [ite_eq_right (by decide), et, bind_ok, ex, bind_ok, es, bind_ok, hn, Spec.given_some, pure_bind, bind_assoc]
  exact payload_upto (p := { p with ty := { ty with index := j } }) h wf kept' hx hn values small (by dsimp only; omega) inside
    hp.same (by have := hp.deep; dsimp only; omega) (Nat.lt_of_lt_of_le (bound_lt (by have := (wf.pos hp.node hp.values).2; omega)) hN)

theorem variant_upto (h : IsSchemas list l) (wf : l.WellFormed) (kept : Kept M m used v) {p : Part} {n : Node}
    (hp : IsPart l m p n) {x : LayoutNode} (hx : Shows x n) {ps : List (Option Nat)} {size : Nat}
    (hs : n.shape = .variant ps size) {w : Variant} (shape : IsShape x.mem (.variant ps size) (.Variant w))
    (small : m.length ≤ U32.max) (hN : bound m used n ≤ N) :
    Upto (view.walk.variant Layouts (Visit I) v list x w p) (do checkPart l m p; K) used (Next M l m N p.level.val K) := by
  have base b : n.shape ≠ .base b := by rw [hs]; exact nofun
  obtain ⟨form, hf, parts⟩ := Node.parts (wf.build hp.node) base hp.values
  cases Option.some.inj (hf.symm.trans (by simp [Node.form, hs] : n.form = some (.cases ps size 1)))
  have data := Schemas.data_self (left := 257) hp.node base
  have within := hp.within
  obtain ⟨cases, hdisc⟩ := shape
  obtain ⟨sizes, fits⟩ := disc_within parts
  rw [checkPart, check_cases data hf, bind_assoc, view.walk.variant]
  refine (disc_upto kept hdisc cases.len sizes (by omega) p.dst).bind (by raises) ?_
  rintro a _ used' v' ⟨hlt, rfl, rfl, kept'⟩
  obtain ⟨o, c, eo, ec, hc⟩ := cases.at (size := 8#u32) hx.small a hlt
  goes_on
  refine .of_eq (bind_of_eq ((bind_of_eq eo).trans ec)) ?_
  rw [List.getElem?_eq_getElem hlt, Option.join_some, ← hc]
  cases c with
  | none => rw [Option.map_none, pure_bind]; exact .ok ⟨kept', rfl⟩
  | some index =>
    have mem : some index.val ∈ ps := by rw [show some index.val = ps[a.val] from hc]; exact List.getElem_mem hlt
    obtain ⟨n', part, inside, -⟩ := case_within parts mem
    obtain ⟨hn, values⟩ := Spec.part_eq_some.1 part
    have deep := hp.deep
    have kind : n.kind = .variant ∨ n.kind = .result := by
      have := shape_kind (wf.build hp.node) base hp.values
      cases hk : n.kind <;> simp [hk, hs] at this ⊢
    have height := height_pos (wf.build hp.node) base (.inr (.inr kind))
    obtain ⟨level, ev, hl⟩ := ok_of_spec (U32.add_spec (x := p.level) (y := 1#u32) (by show p.level.val + 1 ≤ _; scalar_tac))
    have hl : level.val = p.level.val + 1 := hl
    refine .of_eq (bind_of_eq ev) ?_
    rw [Option.map_some]
    dsimp only
    rw [hn, Spec.given_some, pure_bind, bind_assoc, ← hl]
    refine (payload_upto (p := { p with ty := { p.ty with index }, level }) h wf kept' hx hn values small within inside
      hp.same (by dsimp only; omega) (Nat.lt_of_lt_of_le (bound_lt (by have := (wf.pos hp.node hp.values).2; omega)) hN)).mono ?_
    rintro o s' used'' v'' ⟨kept, h⟩
    refine ⟨kept, ?_⟩
    cases o with
    | none => exact h
    | some q => exact ⟨h.1, by have := h.2.1; dsimp only at this; omega, h.2.2⟩

theorem Runs.ok {α} {x : Spec.Read α} {post : α → Spec.Regions → Prop} {a : α} {used' : Spec.Regions} (h : Spec.Runs x used post)
    (e : x used = some (.ok (a, used'))) : post a used' := by
  unfold Spec.Runs at h; rw [e] at h; exact h

theorem bound_room {n n' : Node} {used' : Spec.Regions} (h : Spec.room (mem m) used' < Spec.room (mem m) used) (hn : n'.size < 2 ^ 28) :
    bound m used' n' < bound m used n := by
  unfold bound; split <;> split <;> omega

theorem boxed_upto (h : IsSchemas list l) (wf : l.WellFormed) (kept : Kept M m used v) {p : Part} {n : Node}
    (hp : IsPart l m p n) {x : LayoutNode} (hx : Shows x n) {i len : Nat} (hs : n.shape = .elem i len) (kind : n.kind = .box)
    {w : Held} (shape : IsShape x.mem (.elem i len) (.Elem w)) (hN : bound m used n ≤ N) :
    Upto (view.walk.boxed Layouts (Visit I) v list x w p) (do checkPart l m p; K) used (Next M l m N p.level.val K) := by
  have base b : n.shape ≠ .base b := by rw [hs]; exact nofun
  obtain ⟨form, hf, parts⟩ := Node.parts (wf.build hp.node) base hp.values
  cases Option.some.inj (hf.symm.trans (by simp [Node.form, hs, kind] : n.form = some (.box i)))
  have data := Schemas.data_self (left := 257) hp.node base
  have within := hp.within
  obtain ⟨size, -, n', part⟩ := parts
  obtain ⟨hn, values⟩ := Spec.part_eq_some.1 part
  obtain ⟨j, c⟩ := w
  obtain ⟨rfl, -⟩ : j.val = i ∧ c.val = len := shape
  obtain ⟨y, ey, hy⟩ := h.node (ty := { p.ty with index := j }) hn
  obtain ⟨holds, hm⟩ := kept
  subst hm
  rw [checkPart, check_box data hf hn, bind_assoc, view.walk.boxed]
  refine .of_eq (bind_of_eq ey) ?_
  refine (Upto.agree (boxed_agree M holds hx hy kind (align_pow wf hn values) (by omega) p.dst)).bind (by raises) ?_
  rintro a _ used' v' ⟨b, rfl, e, ⟨ptr, rfl, rfl, inside⟩, kept'⟩
  goes_on
  have room : Spec.room (mem v.mem) used' < Spec.room (mem v.mem) used := by
    refine Runs.ok (post := fun _ s => Spec.room (mem v.mem) s < Spec.room (mem v.mem) used) ?_ e
    unfold boxed
    exact .ite (fun _ => .bind .fail) fun _ => .bind (Spec.Runs.region.mono fun _ _ h => .pure (h.2 (by have := (wf.pos hn values).1; omega)))
  dsimp only
  rw [bind_assoc]
  exact target_upto (p := { p with ty := { p.ty with index := j }, src := ptr, dst := ptr }) h wf kept' hn values inside rfl
    (by have := hp.deep; dsimp only; omega) (Nat.lt_of_lt_of_le (bound_room room (size_lt wf hn)) hN)

end laze
