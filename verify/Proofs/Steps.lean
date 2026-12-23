import Proofs.Follow

/-! How the validator goes on with a frame, up to a part that it has to open. -/

open Aeneas Aeneas.Std Result

namespace laze
open node (LayoutNode Check)
open view.valid (ValidateError Validator)
open view.walk (Part Frame Opened)
open formats.layout (NodeKind)
open Spec (Schemas Node)

variable {S : Type} {I : view.valid.Claimed S} (M : Lawful I) (list : Slice linked.Linked) (l : Schemas) (m : Slice U8)
  {v : Validator S} {used : Spec.Regions} {N : Nat} {K : Spec.Read Unit}

theorem ok_inj {α} {a b : α} (h : Result.ok a = Result.ok b) : a = b := by simpa using h

/-- `g` is after `f` in the same list, map or records. -/
def After (f g : Frame) : Prop :=
  g.level = f.level ∧ (g.left.val < f.left.val ∨ g.left.val = f.left.val ∧ f.at.val < g.at.val)

theorem After.trans {f g h : Frame} (a : After f g) (b : After g h) : After f h :=
  ⟨b.1.trans a.1, by have := a.2; have := b.2; omega⟩

/-- What is left after a step in the frame `f`: a part, and after it the rest of the frame, or nothing of the frame. -/
def Stepped (f : Frame) (K : Spec.Read Unit) (o : Option Part) (s : Spec.Read Unit) (used : Spec.Regions) (w : Validator S × Frame) : Prop :=
  Kept M m used w.1 ∧ match o with
    | none => w.2.left.val = 0 ∧ s = K
    | some q => After f w.2 ∧ (∃ n, IsPart l m q n) ∧ f.level.val ≤ q.level.val ∧
        ∃ R, (w.2.left.val = 0 ∧ R = pure () ∨ IsFrame list l m w.2 R) ∧ s = (do checkPart l m q; R; K)

variable {M list l m}

theorem Stepped.after {f g : Frame} {o : Option Part} {s : Spec.Read Unit} {w : Validator S × Frame} (a : After f g)
    (h : Stepped M list l m g K o s used w) : Stepped M list l m f K o s used w := by
  refine ⟨h.1, ?_⟩
  cases o with
  | none => exact h.2
  | some q => exact ⟨a.trans h.2.1, h.2.2.1, a.1 ▸ h.2.2.2.1, h.2.2.2.2⟩

/-- A check of a record is done at once if it needs no more than its bytes, and else it leads to a part. -/
theorem check_upto (h : IsSchemas list l) (wf : l.WellFormed) (small : m.length ≤ U32.max) (kept : Kept M m used v) {r : Part} {n : Node}
    {place : U32} {c : Spec.Check} {w : Check} (hc : IsCheck c w)
    (check : ∃ e, l.node ⟨place.val, c.type⟩ = some e ∧ e.kind = c.kind ∧ e.kind.hasValues ∧ c.levels + e.height < n.height ∧
      c.offset + e.size ≤ n.size)
    (within : r.src.val + n.size ≤ m.length) (deep : r.level.val + n.height ≤ 65) (same : r.dst = r.src) :
    Upto (view.walk.check Layouts (Visit I) v list w place r)
      (do Spec.check l (mem m) ⟨place.val, c.type⟩ (r.src.val + c.offset) (r.level.val + c.levels); K) used
      fun o s used v => ∃ N, Next M l m N r.level.val K o s used v := by
  obtain ⟨off, i, levels, k⟩ := w
  obtain ⟨ho, hi, hl, hk⟩ := hc
  dsimp only at ho hi hl hk
  obtain ⟨e, he, kind, values, height, size⟩ := check
  obtain ⟨src, es, hs⟩ := ok_of_spec (U32.add_spec (x := r.src) (y := off) (by omega))
  obtain ⟨level, ev, hv⟩ := ok_of_spec (U32.add_spec (x := r.level) (y := levels) (by scalar_tac))
  rw [← kind] at hk
  rw [view.walk.check]
  dsimp only
  rw [es, bind_ok, same, es, bind_ok, ev, bind_ok, ← hi, ← ho, ← hl, ← hs, ← hv]
  rw [← hi] at he
  let q : Part := { ty := ⟨place, i⟩, src, dst := src, level }
  have part : IsPart l m q e := ⟨he, values, by show src.val + _ ≤ _; omega, by show level.val + _ ≤ _; omega, rfl⟩
  have opened : Upto (ok (.Ok (some q), v)) (do checkPart l m q; K) used fun o s used v => ∃ N, Next M l m N r.level.val K o s used v :=
    .ok ⟨_, kept, ⟨e, part, Nat.lt_succ_self _⟩, by show _ ≤ level.val; omega, rfl⟩
  obtain ⟨t', d, hd, -⟩ := wf.data he
  obtain ⟨hn, base, eq, -⟩ := data_same wf he hd
  obtain ⟨ty, et, rfl⟩ := h.data (ty := ⟨place, i⟩) hd
  obtain ⟨y, ey, hy⟩ := h.node hn
  have dk : kindOf k = d.kind := by rw [eq]; exact hk
  have shape := shape_kind (wf.build hn) base (by rw [eq]; exact values)
  have visit (hs) := visit_agree (I := I) wf hn (by rw [eq]; exact values) hs hy dk kept (src := src)
    (by rw [show d.size = e.size by rw [eq]]; omega) level.val src
  rw [← check_data wf he hd] at visit
  obtain ⟨x, ex, hx⟩ := h.node (ty := ⟨place, i⟩) he
  cases k <;> try exact opened
  case Option =>
    refine (option_upto h wf kept part hk.symm small (Nat.le_refl _)).mono fun o s used' v' h => ⟨bound m used e, h.1, ?_⟩
    cases o with
    | none => exact h.2
    | some q' => exact ⟨h.2.1, Nat.le_trans (by show _ ≤ level.val; omega) h.2.2.1, h.2.2.2⟩
  all_goals
    rw [← dk] at shape
    first
    | refine (Upto.agree (y := (Visit I).string v src src) (visit (.inl shape))).bind (by raises) ?_
    | refine .of_eq (bind_of_eq ex) ((Upto.agree (y := (Visit I).leaf v .Bool x src src) (visit (.inl shape))).bind (by raises) ?_)
    | refine .of_eq (bind_of_eq ex) ((Upto.agree (y := (Visit I).leaf v .Char x src src) (visit (.inl shape))).bind (by raises) ?_)
    | refine .of_eq (bind_of_eq et) (.of_eq (bind_of_eq ey)
        ((Upto.agree (y := (Visit I).leaf v .Enum y src src) (visit (.inr shape))).bind (by raises) ?_))
    rintro _ _ used' v' ⟨_, rfl, -, kept⟩
    goes_on
    exact .ok ⟨0, kept, rfl⟩

/-- The first check of what is left of the records, and the rest. -/
theorem records_step {place size level j left off : Nat} {cs : List Spec.Check} (hj : j < cs.length) :
    records l (mem m) place cs size level j (left + 1) off = (do
      Spec.check l (mem m) ⟨place, cs[j].type⟩ (off + cs[j].offset) (level + cs[j].levels)
      if j + 1 = cs.length then records l (mem m) place cs size level 0 left (off + size)
      else records l (mem m) place cs size level (j + 1) (left + 1) off) := by
  have first : record l (mem m) place cs level j off = (do
      Spec.check l (mem m) ⟨place, cs[j].type⟩ (off + cs[j].offset) (level + cs[j].levels)
      record l (mem m) place cs level (j + 1) off) := by
    rw [record, List.drop_eq_getElem_cons hj]; rfl
  rw [records, first, bind_assoc]
  congr 1; funext _
  split
  · rename_i e
    rw [each_records, record, List.drop_eq_nil_of_le (by omega)]; exact pure_bind ..
  · rfl

/-- Where the records go on after the check `j`: at the next one, or at the first of the next record. -/
theorem fields_next {n : Node} {cs : List Spec.Check} {first last size src left at_ : U32} {place level j : Nat}
    (hlast : last.val = first.val + cs.length * 12) (hsize : size.val = n.size) (small : m.length ≤ U32.max) (pos : 0 < left.val)
    (hat : at_.val = first.val + j * 12) (hj : j < cs.length) (within : src.val + left.val * n.size ≤ m.length) :
    ∃ (i src' left' at' : U32) (j' : Nat), at_ + 12#u32 = ok i ∧
      (if i = last then do
        let i8 ← src + size
        let i9 ← src + size
        let i10 ← left - 1#u32
        ok (i8, i9, i10, first)
      else ok (src, src, left, i)) = ok (src', src', left', at') ∧
      at'.val = first.val + j' * 12 ∧ j' < cs.length ∧ src'.val + left'.val * n.size ≤ m.length ∧
      (left'.val < left.val ∨ left'.val = left.val ∧ at_.val < at'.val) ∧
      records l (mem m) place cs n.size level j left.val src.val = (do
        Spec.check l (mem m) ⟨place, cs[j].type⟩ (src.val + cs[j].offset) (level + cs[j].levels)
        records l (mem m) place cs n.size level j' left'.val src'.val) := by
  obtain ⟨i, ei, hi⟩ := ok_of_spec (U32.add_spec (x := at_) (y := 12#u32) (by show at_.val + 12 ≤ _; scalar_tac))
  have hi : i.val = at_.val + 12 := hi
  obtain ⟨k, hk⟩ : ∃ k, left.val = k + 1 := ⟨left.val - 1, by omega⟩
  rw [hk, Nat.succ_mul] at within
  rw [hk, records_step hj]
  by_cases last : j + 1 = cs.length
  · obtain ⟨src', es, hs⟩ := ok_of_spec (U32.add_spec (x := src) (y := size) (by omega))
    obtain ⟨left', el, hl, -⟩ := ok_of_spec (U32.sub_spec (x := left) (y := 1#u32) (by show 1 ≤ _; omega))
    have hl : left'.val = left.val - 1 := hl
    obtain rfl : k = left'.val := by omega
    refine ⟨i, src', left', first, 0, ei, ?_, by omega, by omega, by omega, .inl (by omega), ?_⟩
    · rw [ite_eq_left (UScalar.eq_of_val_eq (by omega)), es, bind_ok, bind_ok, el, bind_ok]
    · rw [hs, hsize]; simp only [ite_eq_left last]
  · refine ⟨i, src, left, i, j + 1, ei, ?_, by omega, by omega, by rw [hk, Nat.succ_mul]; exact within, .inr ⟨hk, by omega⟩, ?_⟩
    · rw [ite_eq_right fun h => by have := congrArg UScalar.val h; omega]
    · rw [hk]; simp only [ite_eq_right last]

theorem fields_loop_upto (h : IsSchemas list l) (wf : l.WellFormed) (small : m.length ≤ U32.max) {n : Node} {fs : List Spec.Field}
    {cs : List Spec.Check} {x : LayoutNode} {first last size : U32} (shape : n.shape = .record fs cs) (start : First x first.val)
    (reads : ∀ i (_ : i < cs.length) (o : U32), o.val = first.val + i * 12 → ∃ w,
      Check.read x.mem o = ok w ∧ IsCheck cs[i] w)
    (hlast : last.val = first.val + cs.length * 12) (hsize : size.val = n.size)
    (f : Frame) {j : Nat} {v : Validator S} {used : Spec.Regions} (kept : Kept M m used v) (step : f.step = .Fields)
    (node : l.node (tyOf f.ty) = some n) (ex : Layouts.node list f.ty = ok x)
    (at_ : f.at.val = first.val + j * 12) (hj : j < cs.length) (within : f.src.val + f.left.val * n.size ≤ m.length)
    (deep : f.level.val + n.height ≤ 65) (same : f.dst = f.src) :
    Upto (view.walk.fields_loop Layouts (Visit I) v list f.ty f.level f.src f.dst f.left f.at x.mem size first last)
      (do records l (mem m) f.ty.place.val cs n.size f.level.val j f.left.val f.src.val; K) used
      fun o s used w => Stepped M list l m f K o s used
        (w.1, { f with ty := w.2.1, src := w.2.2.1, dst := w.2.2.2.1, left := w.2.2.2.2.1, «at» := w.2.2.2.2.2 }) := by
  rw [view.walk.fields_loop, loop]
  show Upto (Std.bind (view.walk.fields_loop.body Layouts (Visit I) list f.ty f.level x.mem size first last v f.src f.dst f.left f.at) _) _ _ _
  rw [view.walk.fields_loop.body]
  by_cases zero : 0 < f.left.val
  · obtain ⟨i, src, left, at', j', ei, enext, hat, hj', within', less, eq⟩ := fields_next (l := l) (place := f.ty.place.val)
      (level := f.level.val) hlast hsize small zero at_ hj within
    obtain ⟨w, ew, hw⟩ := reads j hj f.at at_
    have cast : (UScalar.cast .U32 f.level).val = f.level.val := by rw [U8.cast_U32_val_eq]
    rw [ite_eq_left (show f.left > 0#u32 from zero), same, checks_eq, bind_ok, ite_eq_left rfl, bind_ok, Check.SIZE, ei, bind_ok, enext, bind_ok]
    show Upto (Std.bind (Std.bind (Check.read x.mem f.at) _) _) _ _ _
    rw [ew, bind_ok, lift, bind_ok, eq, bind_assoc, Std.bind_assoc]
    refine (check_upto h wf small kept (r := ⟨f.ty, f.src, f.src, UScalar.cast .U32 f.level⟩) hw
      (check_node wf node shape (List.getElem_mem hj)) ?_ ?_ rfl).bind (by breaks) ?_
    · show f.src.val + _ ≤ _
      have := Nat.mul_le_mul_right n.size zero
      omega
    · show (UScalar.cast .U32 f.level).val + _ ≤ _; omega
    let g : Frame := { f with src, dst := src, left, «at» := at' }
    have after : After f g := ⟨rfl, less⟩
    rintro (_ | q) s' used' v' ⟨N, kept', h'⟩
    · continues
      obtain rfl := h'
      have := fields_loop_upto h wf small shape start reads hlast hsize g kept' step node ex hat hj' within' deep rfl
      exact .of_eq (bind_ok _ _) (this.mono fun o s used w h => h.after after)
    · continues
      obtain ⟨⟨n', part, -⟩, level, rfl⟩ := h'
      refine .of_eq (bind_ok _ _) (.ok ⟨kept', after, ⟨n', part⟩, by rw [← cast]; exact level, _, .inr ?_, rfl⟩)
      exact .fields (f := g) step node shape ex start hat hj' within' deep rfl
  · have zero : f.left.val = 0 := by omega
    rw [ite_eq_right (show ¬f.left > 0#u32 by show ¬0 < f.left.val; omega), bind_ok, zero]
    show Upto (ok _) (pure () >>= fun _ => K) _ _
    rw [pure_bind]
    exact .ok ⟨kept, zero, rfl⟩
termination_by (f.left.val, cs.length - j)
decreasing_by
  simp only [Prod.lex_def]
  omega

theorem fields_upto (h : IsSchemas list l) (wf : l.WellFormed) (small : m.length ≤ U32.max) (kept : Kept M m used v) {f : Frame}
    {n : Node} {fs : List Spec.Field} {cs : List Spec.Check} {j first : Nat} {x : LayoutNode} (step : f.step = .Fields)
    (node : l.node (tyOf f.ty) = some n) (shape : n.shape = .record fs cs) (ex : Layouts.node list f.ty = ok x) (start : First x first)
    (at_ : f.at.val = first + j * 12) (hj : j < cs.length) (within : f.src.val + f.left.val * n.size ≤ m.length)
    (deep : f.level.val + n.height ≤ 65) (same : f.dst = f.src) :
    Upto (view.walk.fields Layouts (Visit I) v list f)
      (do records l (mem m) f.ty.place.val cs n.size f.level.val j f.left.val f.src.val; K) used (Stepped M list l m f K) := by
  obtain ⟨x', ex', hx⟩ := h.node node
  obtain rfl : x = x' := ok_inj (ex.symm.trans ex')
  obtain ⟨s, es, hs⟩ := hx.shape
  rw [shape] at hs
  cases s <;> try exact hs.elim
  rename_i r
  obtain ⟨size, ez, hz⟩ := hx.size
  obtain ⟨last, espan, hlast⟩ := span_eq (I := I) hx.small hs
  obtain ⟨r', er, rfl⟩ := start
  cases ok_inj (es.symm.trans er)
  rw [view.walk.fields, ex, bind_ok, es, bind_ok]
  refine .of_eq (bind_of_eq ez) (.of_eq (bind_of_eq espan) ?_)
  exact (fields_loop_upto h wf small shape ⟨r, es, rfl⟩ hs.2.item hlast hz f kept step node ex at_ hj within deep same).bind
    (fun e w => ⟨_, rfl⟩) fun o s used w h => .ok h

theorem elem_upto (h : IsSchemas list l) (small : m.length ≤ U32.max) (kept : Kept M m used v) {f : Frame} {n : Node} (step : f.step = .Elems)
    (node : l.node (tyOf f.ty) = some n) (values : n.kind.hasValues) (within : f.src.val + f.left.val * n.size ≤ m.length)
    (deep : f.level.val + n.height ≤ 64) (same : f.dst = f.src) (left : 0 < f.left.val) :
    ∃ o g, view.walk.elem Layouts list f = ok (o, g) ∧ Stepped M list l m f K o
      (do each (fun off => Spec.check l (mem m) (tyOf f.ty) off f.level.val) n.size f.left.val f.src.val; K) used (v, g) := by
  obtain ⟨x, ex, hx⟩ := h.node node
  obtain ⟨size, ez, hz⟩ := hx.size
  have one := Nat.mul_le_mul_right n.size left
  obtain ⟨src, es, hs⟩ := ok_of_spec (U32.add_spec (x := f.src) (y := size) (by omega))
  obtain ⟨k, ek, hk, -⟩ := ok_of_spec (U32.sub_spec (x := f.left) (y := 1#u32) (by show 1 ≤ _; omega))
  have hk : k.val = f.left.val - 1 := hk
  have hk' : f.left.val = k.val + 1 := by omega
  have cast : (UScalar.cast .U32 f.level).val = f.level.val := by rw [U8.cast_U32_val_eq]
  refine ⟨some ⟨f.ty, f.src, f.dst, UScalar.cast .U32 f.level⟩, { f with src, dst := src, left := k }, ?_, kept, ⟨rfl, .inl (by show k.val < _; omega)⟩,
    ⟨n, node, values, by show f.src.val + _ ≤ _; omega, by show (UScalar.cast .U32 f.level).val + _ ≤ _; omega, same⟩, by show _ ≤ (UScalar.cast .U32 f.level).val; omega,
    each (fun off => Spec.check l (mem m) (tyOf f.ty) off f.level.val) n.size k.val src.val, ?_, ?_⟩
  · rw [view.walk.elem, lift, bind_ok, ex, bind_ok, ez, bind_ok, es, bind_ok, same, es, bind_ok, ek, bind_ok]
  · by_cases zero : k.val = 0
    · exact .inl ⟨zero, by rw [zero]; rfl⟩
    · refine .inr (.elems (f := { f with src, dst := src, left := k }) step node values ?_ deep rfl (Nat.pos_of_ne_zero zero))
      show src.val + k.val * n.size ≤ _
      rw [hk', Nat.succ_mul] at within; omega
  · rw [hk', each_succ, bind_assoc, checkPart, cast, hs, hz]

end laze
