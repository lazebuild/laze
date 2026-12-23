import Proofs.Validated

/-! Generated code: `crates/laze/src/view/part.rs`. The compiler takes the offset of each part that an accessor reads from
the layout, and checks that the view of the accessor is of the type of the part. -/

open Aeneas Aeneas.Std Result

namespace laze
open formats.layout (NodeKind)
open view.read (View Elem)
open view.valid (Typed)
open view.part (Reads Part)
open Spec (Schemas Node Value Form)

variable {l : Schemas} {t t' : Spec.Ty} {n d : Node} {w : View} {x : Value} {N T : Type} {V : Typed N}

/-! ## Types -/

/-- `V` is of the type `t` of the schemas `l`, which has values. -/
structure Says (l : Schemas) (V : Typed N) (t : Spec.Ty) : Prop where
  type : ∃ ty, V.TYPE = ok ty ∧ IsSchemas ty.schemas l ∧ tyOf ⟨ty.schema, ty.index⟩ = t
  node : ∃ n, l.node t = some n ∧ n.kind.hasValues

theorem Says.layout (h : Says l V t) : ∃ ty x n, V.TYPE = ok ty ∧ IsSchemas ty.schemas l ∧ tyOf ⟨ty.schema, ty.index⟩ = t ∧
    linked.Type.layout_node ty = ok x ∧ Shows x n ∧ l.node t = some n ∧ n.kind.hasValues := by
  obtain ⟨⟨ty, e, schemas, rfl⟩, n, hn, values⟩ := h
  obtain ⟨x, ex, hx⟩ := type_node schemas hn
  exact ⟨ty, x, n, e, schemas, rfl, ex, hx, hn, values⟩

theorem hcast_u8 {ty : IScalarTy} (h : 8 ≤ ty.numBits) {x : IScalar ty} {n : Nat} (hn : x.val = n) (lt : n < 256) :
    (IScalar.hcast .U8 x).val = n := by
  show (x.bv.signExtend 8).toNat = n
  have narrow : (x.bv.signExtend 8).toInt = Int.bmod n 256 := by
    rw [BitVec.toInt_signExtend, show x.bv.toInt = n from hn, Nat.min_eq_left h]
  rw [BitVec.toInt_eq_toNat_bmod] at narrow
  have small : (x.bv.signExtend 8).toNat < 256 := (x.bv.signExtend 8).isLt
  have := congrArg (· % (256 : Int)) narrow
  simp only [Nat.reducePow, Int.bmod_def] at this
  omega

/-- Two kinds of the same discriminant are the same. -/
theorem disc_inj {a b : NodeKind} (h : IScalar.hcast .U8 (NodeKind.read_discriminant a) = IScalar.hcast .U8 (NodeKind.read_discriminant b)) :
    kindOf a = kindOf b := by
  have bits : 8 ≤ IScalarTy.Isize.numBits := by simp
  have disc (k : NodeKind) : Spec.kinds[(IScalar.hcast .U8 (NodeKind.read_discriminant k)).val]? = some (kindOf k) := by
    cases k <;> (rw [hcast_u8 bits (by simp [NodeKind.read_discriminant]; rfl) (by decide)]; rfl)
  exact Option.some.inj ((disc a).symm.trans ((congrArg (fun i : U8 => Spec.kinds[i.val]?) h).trans (disc b)))

/-- A check of the kind that the compiler does. -/
theorem Says.is (h : Says l V t) {k : NodeKind} (e : (do let ty ← V.TYPE; linked.Type.is ty k) = ok true) :
    ∃ n, l.node t = some n ∧ n.kind.hasValues ∧ n.kind = kindOf k := by
  obtain ⟨ty, x, n, et, -, -, ex, hx, hn, values⟩ := h.layout
  obtain ⟨nk, ek, hk⟩ := hx.kind
  replace e : Std.bind V.TYPE _ = _ := e
  rw [et, bind_ok, linked.Type.is, ex, bind_ok, ek, bind_ok] at e
  replace e : Std.bind (lift _) _ = _ := e
  rw [lift, bind_ok] at e
  replace e : Std.bind (lift _) _ = _ := e
  rw [lift, bind_ok] at e
  exact ⟨n, hn, values, hk.symm.trans (disc_inj (of_decide_eq_true (ok_inj e)))⟩

theorem ok_of_bind {α β : Type} {x : Result α} {f : α → Result β} {b : β} (h : Std.bind x f = ok b) : ∃ a, x = ok a ∧ f a = ok b := by
  refine Result.cases (motive := fun x => Std.bind x f = ok b → ∃ a, x = ok a ∧ f a = ok b) x (fun a h => ?_) (fun _ _ h => ?_) (fun h => ?_) h
  · exact ⟨a, rfl, (bind_ok ..).symm.trans h⟩
  · rw [bind_vis] at h; exact absurd h vis_not_ok
  · rw [bind_div] at h; exact absurd h div_not_ok

theorem of_massert {c : Prop} [Decidable c] {u : Unit} (h : massert c = ok u) : c := by
  by_contra hc; rw [massert, ite_eq_right hc] at h; exact absurd h fail_not_ok

theorem and_of_ite {c : Prop} [Decidable c] {rest : Result Bool} (h : (if c then rest else ok false) = ok true) : c ∧ rest = ok true := by
  by_cases hc : c
  · exact ⟨hc, by rwa [ite_eq_left hc] at h⟩
  · rw [ite_eq_right hc] at h; exact absurd (ok_inj h) (by decide)

/-- What is left of a check after that of the kind. -/
theorem Says.guard (h : Says l V t) {k : NodeKind} {rest : Result Bool}
    (e : (do let ty ← V.TYPE; let b ← linked.Type.is ty k; if b then rest else ok false) = ok true) :
    (∃ n, l.node t = some n ∧ n.kind.hasValues ∧ n.kind = kindOf k) ∧ rest = ok true := by
  obtain ⟨ty, et, e⟩ := ok_of_bind e
  obtain ⟨b, eb, e⟩ := ok_of_bind e
  cases b with
  | false => exact absurd (ok_inj e) (by decide)
  | true => exact ⟨h.is ((bind_of_eq et).trans eb), e⟩

/-- The shape that the compiler reads. -/
theorem Says.shape (h : Says l V t) : ∃ ty x n s, V.TYPE = ok ty ∧ linked.Type.file ty = ok x.mem ∧ linked.Type.shape ty = ok s ∧ Shows x n ∧
    l.node t = some n ∧ n.kind.hasValues ∧ IsShape x.mem n.shape s := by
  obtain ⟨ty, x, n, et, -, -, ex, hx, hn, values⟩ := h.layout
  obtain ⟨s, es, hs⟩ := hx.shape
  exact ⟨ty, x, n, s, et, by rw [linked.Type.file, ex, bind_ok], by rw [linked.Type.shape, ex, bind_ok, es], hx, hn, values, hs⟩

theorem Says.record (h : Says l V t) {r : node.Record} (e : view.part.record V = ok r) : ∃ ty x n fs cs, V.TYPE = ok ty ∧
    linked.Type.file ty = ok x.mem ∧ Shows x n ∧ l.node t = some n ∧ n.kind.hasValues ∧ n.shape = .record fs cs ∧
    Lists IsField (node.Field.read x.mem) x.mem 8 fs r.fields := by
  obtain ⟨ty, x, n, s, et, ef, es, hx, hn, values, shape⟩ := h.shape
  rw [view.part.record, et, bind_ok, es, bind_ok] at e
  cases s <;> first | exact absurd e fail_not_ok | obtain rfl := ok_inj e
  cases hs : n.shape <;> rw [hs] at shape <;> try exact shape.elim
  exact ⟨ty, x, n, _, _, et, ef, hx, hn, values, hs, shape.1⟩

theorem Says.held (h : Says l V t) {r : node.Held} (e : view.part.held V = ok r) :
    ∃ n, l.node t = some n ∧ n.kind.hasValues ∧ n.shape = .elem r.ty.val r.len.val := by
  obtain ⟨ty, x, n, s, et, -, es, hx, hn, values, shape⟩ := h.shape
  rw [view.part.held, et, bind_ok, es, bind_ok] at e
  cases s <;> first | exact absurd e fail_not_ok | obtain rfl := ok_inj e
  cases hs : n.shape <;> rw [hs] at shape <;> try exact shape.elim
  exact ⟨n, hn, values, by rw [hs, shape.1, shape.2]⟩

theorem Says.labels (h : Says l V t) {count : U32} (e : (do let ty ← V.TYPE; linked.Type.labels ty) = ok count) :
    ∃ n, l.node t = some n ∧ n.shape = .labels count.val := by
  obtain ⟨ty, x, n, s, et, -, es, hx, hn, values, shape⟩ := h.shape
  replace e : Std.bind V.TYPE _ = _ := e
  rw [et, bind_ok, linked.Type.labels, es, bind_ok] at e
  cases s <;> first | exact absurd e fail_not_ok | obtain rfl := ok_inj e
  cases hs : n.shape <;> rw [hs] at shape <;> try exact shape.elim
  exact ⟨n, hn, by rw [hs, shape]⟩

theorem Says.variant (h : Says l V t) {r : node.Variant} (e : view.part.variant V = ok r) : ∃ ty x n cases, V.TYPE = ok ty ∧
    linked.Type.file ty = ok x.mem ∧ Shows x n ∧ l.node t = some n ∧ n.kind.hasValues ∧ n.shape = .variant cases r.disc_size.val ∧
    Lists IsCase (readCase x.mem) x.mem 8 cases r.cases := by
  obtain ⟨ty, x, n, s, et, ef, es, hx, hn, values, shape⟩ := h.shape
  rw [view.part.variant, et, bind_ok, es, bind_ok] at e
  cases s <;> first | exact absurd e fail_not_ok | obtain rfl := ok_inj e
  cases hs : n.shape <;> rw [hs] at shape <;> try exact shape.elim
  exact ⟨ty, x, n, _, et, ef, hx, hn, values, by rw [hs, shape.2], shape.1⟩

/-! ## References -/

/-- The reference that the compiler reads. A reference of a well formed schema has a target. -/
theorem reference_eq {list : Slice linked.Linked} (h : IsSchemas list l) {schema index : U32} (hn : l.node ⟨schema.val, index.val⟩ = some n)
    (target : ∀ b, n.shape = .base b → ∃ t', l.target ⟨schema.val, index.val⟩ b = some t') :
    ∃ o, linked.Type.reference ⟨list, schema, index⟩ = ok o ∧ match n.shape with
      | .base b => ∃ s i : U32, o = some (s, i) ∧ l.target ⟨schema.val, index.val⟩ b = some ⟨s.val, i.val⟩
      | _ => o = none := by
  obtain ⟨x, o, ex, eo, ho⟩ := h.base (ty := ⟨schema, index⟩) hn
  have ex : linked.Type.layout_node ⟨list, schema, index⟩ = ok x := ex
  rw [linked.Type.reference, ex, bind_ok, eo, bind_ok]
  cases o with
  | none =>
    refine ⟨none, rfl, ?_⟩
    cases hs : n.shape <;> first | rfl | (rw [hs] at ho; exact ho.elim)
  | some b =>
    cases hs : n.shape <;> rw [hs] at ho <;> try cases ho
    rename_i b'
    obtain ⟨t', ht⟩ := target _ hs
    cases b' <;> cases b <;> try exact ho.elim
    · exact ⟨_, rfl, _, _, rfl, by rw [Spec.Schemas.target, show _ = _ from ho]⟩
    · exact ⟨_, rfl, _, _, rfl, by rw [Spec.Schemas.target, show _ = _ from ho]⟩
    · obtain ⟨hs, hd⟩ := ho
      subst hs hd
      have ht' := ht
      simp only [Spec.Schemas.target, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at ht'
      obtain ⟨s, h₁, q, h₂, rfl⟩ := ht'
      obtain ⟨y, ey, rfl⟩ := h.import_eq h₁ h₂
      replace ey : SharedMSliceLinked.Insts.LazeLinkedLayouts.import list schema _ = _ := ey
      rw [SharedMSliceLinked.Insts.LazeLinkedLayouts.import, lift, bind_ok, lift, bind_ok] at ey
      obtain ⟨s, es, ey⟩ := ok_of_bind ey
      refine ⟨_, ?_, y, _, rfl, ht⟩
      show Std.bind (lift _) _ = _
      rw [lift, bind_ok, lift, bind_ok, es, bind_ok]; exact bind_of_eq ey

/-- The compiler follows the references of a type to the data node that the spec does. -/
theorem follow_loop_eq {ty : linked.Type} (et : V.TYPE = ok ty) (h : IsSchemas ty.schemas l) (left : Nat) {i j k : U32} (hk : k.val + 1 = left)
    (hd : l.data ⟨i.val, j.val⟩ left = some (t', d)) : ∃ i' j' : U32, view.part.follow_loop V j i k = ok (i', j') ∧ t' = ⟨i'.val, j'.val⟩ := by
  induction left generalizing i j k with
  | zero => cases hd
  | succ left ih =>
    simp only [Spec.Schemas.data, Option.bind_eq_bind, Option.bind_eq_some_iff] at hd
    obtain ⟨n, hn, hd⟩ := hd
    obtain ⟨o, eo, ho⟩ := reference_eq h hn fun b hb => by
      rw [hb] at hd; obtain ⟨t', ht, -⟩ := Option.bind_eq_some_iff.1 hd; exact ⟨t', ht⟩
    have step : view.part.step V i j = ok o := by rw [view.part.step, et, bind_ok]; exact eo
    rw [view.part.follow_loop, loop]
    show ∃ i' j' : U32, Std.bind (view.part.follow_loop.body V j i k) _ = _ ∧ _
    rw [view.part.follow_loop.body, step, bind_ok]
    split at hd
    · rename_i b hb
      rw [hb] at ho
      obtain ⟨t₁, ht, hd⟩ := Option.bind_eq_some_iff.1 hd
      obtain ⟨i₁, j₁, rfl, ht'⟩ := ho
      cases ht.symm.trans ht'
      have pos : 0 < left := by cases left with
        | zero => cases hd
        | succ => omega
      obtain ⟨k₁, ek, hk₁, -⟩ := ok_of_spec (U32.sub_spec (x := k) (y := 1#u32) (by show 1 ≤ k.val; omega))
      have hk₁ : k₁.val = k.val - 1 := hk₁
      obtain ⟨i', j', e, rfl⟩ := ih (k := k₁) (by omega) hd
      refine ⟨i', j', ?_, rfl⟩
      show Std.bind (Std.bind (massert (k > 0#u32)) _) _ = _
      rw [massert, ite_eq_left (show k > 0#u32 from (show 0 < k.val by omega)), bind_ok, ek, bind_ok]
      show Std.bind (ok _) _ = _
      rw [bind_ok]; exact e
    · rename_i hb
      have : o = none := by cases hs : n.shape <;> rw [hs] at ho <;> first | exact absurd hs (hb _) | exact ho
      subst this
      cases hd
      exact ⟨i, j, bind_ok .., rfl⟩

/-- The type of the part `i`: that of its data node. -/
theorem Says.target (h : Says l V t) (wf : l.WellFormed) {i : U32} {e : Node} (part : l.part t.place i.val = some e) {N' : Type} {V' : Typed N'}
    (type : V'.TYPE = view.part.target V i) : ∃ t' d, l.data ⟨t.place, i.val⟩ = some (t', d) ∧ Says l V' t' := by
  obtain ⟨⟨ty, et, schemas, rfl⟩, -⟩ := h
  obtain ⟨he, values⟩ := Spec.part_eq_some.1 part
  obtain ⟨t', d, hd, hn, -, same⟩ := wf.data he
  obtain ⟨i', j', e, rfl⟩ := follow_loop_eq (V := V) et schemas 258 (i := ty.schema) (k := 257#u32) rfl hd
  refine ⟨_, d, hd, ⟨⟨{ ty with schema := i', index := j' }, ?_, schemas, rfl⟩, d, hn, by rw [same]; exact values⟩⟩
  rw [type, view.part.target, et, bind_ok, view.part.follow, IsSchemas.max_references, bind_ok, e, bind_ok]; rfl

/-- What reads the data node of a type reads the type. -/
theorem Reader.of_data {E : Elem T} {is : T → Value → Prop} (wf : l.WellFormed) (hd : l.data t = some (t', d)) (hn : l.node t = some n)
    (r : Reader l E t' is) : Reader l E t is := by
  obtain ⟨hd', -, same, data⟩ := data_same wf hn hd
  obtain ⟨n', size, align, hn', values, es, hs, ea, ha⟩ := r.node
  cases hd'.symm.trans hn'
  have hsize : d.size = n.size := by rw [same]
  have hkind : d.kind = n.kind := by rw [same]
  have halign : d.align = n.align := by rw [same]
  refine ⟨⟨n, size, align, hn, hkind ▸ values, es, hsize ▸ hs, ea, halign ▸ ha⟩, fun {w _} h => r.of ⟨h.small, ?_, ?_⟩⟩
  · obtain ⟨m, hm, -, within⟩ := h.within
    cases hn.symm.trans hm
    exact ⟨d, hd', values, by omega⟩
  · obtain ⟨level, value⟩ := h.value
    refine ⟨level, ?_⟩
    rw [Spec.value, data]; rwa [Spec.value, hd] at value

/-! ## Forms -/

/-- The form of a data node, and its parts. -/
theorem forms_of (wf : l.WellFormed) (hn : l.node t = some n) (values : n.kind.hasValues) (base : ∀ b, n.shape ≠ .base b) {form : Form}
    (hf : n.form = some form) : Forms l t t.place form ∧ n.Parts l t.place form := by
  obtain ⟨form', hf', parts⟩ := Node.parts (wf.build hn) base values
  cases hf.symm.trans hf'
  exact ⟨⟨n, n, t.index, hn, values, Schemas.data_self hn base, hf⟩, parts⟩

/-- The form of a type of a kind that has no parts. The type may be a reference. -/
theorem forms_leaf (wf : l.WellFormed) (hn : l.node t = some n) (values : n.kind.hasValues) {form : Form}
    (hf : ({ n with shape := .leaf } : Node).form = some form) : ∃ place, Forms l t place form := by
  obtain ⟨t', d, hd, hn', base, same⟩ := wf.data hn
  have kind : d.kind = n.kind := by rw [same]
  have shape := shape_kind (wf.build hn') base (kind ▸ values)
  have leaf : d.shape = .leaf := by
    rw [kind] at shape
    cases hk : n.kind <;> rw [hk] at shape <;> first | exact shape | (simp [Node.form, hk, Spec.Kind.bits] at hf)
  exact ⟨t'.place, n, d, t'.index, hn, values, hd, by rw [same, leaf]; exact hf⟩

/-! ## Views

A view that code reads a part with must be of the part's type: `Reads` says whether it is, and the code does not compile
where it is not. -/

/-- Where `R` says that its view is of the type of `V`, there is such a type, and the view reads its values. `is` says what a
program gets of a value. -/
def Sound (l : Schemas) (V : Typed N) (R : Reads T N) (is : T → Value → Prop) : Prop :=
  R.READS = ok true → (∃ ty, V.TYPE = ok ty) ∧ ∀ t, Says l V t → Reader l R.readElemInst t is

/-- A view of a kind that has no parts. -/
theorem sound_leaf (wf : l.WellFormed) {R : Reads T N} {is : T → Value → Prop} {k : NodeKind} {form : Form}
    (reads : R.READS = do let ty ← V.TYPE; linked.Type.is ty k)
    (hf : ∀ n : Node, n.kind = kindOf k → ({ n with shape := .leaf } : Node).form = some form)
    (reader : ∀ {t place}, Forms l t place form → Reader l R.readElemInst t is) : Sound l V R is := fun e => by
  replace e := reads.symm.trans e
  refine ⟨(ok_of_bind e).imp fun _ h => h.1, fun t h => ?_⟩
  obtain ⟨n, hn, values, hk⟩ := h.is e
  obtain ⟨place, forms⟩ := forms_leaf wf hn values (hf n hk)
  exact reader forms

theorem sound_u8 (wf : l.WellFormed) : Sound l V (U8.Insts.LazeViewPartReads V) fun a x => x = .bits a.val :=
  sound_leaf wf (k := .U8) (form := .bits 1) (by simp only [U8.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_u8 wf)

theorem sound_u16 (wf : l.WellFormed) : Sound l V (U16.Insts.LazeViewPartReads V) fun a x => x = .bits a.val :=
  sound_leaf wf (k := .U16) (form := .bits 2) (by simp only [U16.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_u16 wf)

theorem sound_u32 (wf : l.WellFormed) : Sound l V (U32.Insts.LazeViewPartReads V) fun a x => x = .bits a.val :=
  sound_leaf wf (k := .U32) (form := .bits 4) (by simp only [U32.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_u32 wf)

theorem sound_u64 (wf : l.WellFormed) : Sound l V (U64.Insts.LazeViewPartReads V) fun a x => x = .bits a.val :=
  sound_leaf wf (k := .U64) (form := .bits 8) (by simp only [U64.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_u64 wf)

theorem sound_s8 (wf : l.WellFormed) : Sound l V (I8.Insts.LazeViewPartReads V) fun a x => IsSigned 1 a.val x :=
  sound_leaf wf (k := .S8) (form := .bits 1) (by simp only [I8.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_s8 wf)

theorem sound_s16 (wf : l.WellFormed) : Sound l V (I16.Insts.LazeViewPartReads V) fun a x => IsSigned 2 a.val x :=
  sound_leaf wf (k := .S16) (form := .bits 2) (by simp only [I16.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_s16 wf)

theorem sound_s32 (wf : l.WellFormed) : Sound l V (I32.Insts.LazeViewPartReads V) fun a x => IsSigned 4 a.val x :=
  sound_leaf wf (k := .S32) (form := .bits 4) (by simp only [I32.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_s32 wf)

theorem sound_s64 (wf : l.WellFormed) : Sound l V (I64.Insts.LazeViewPartReads V) fun a x => IsSigned 8 a.val x :=
  sound_leaf wf (k := .S64) (form := .bits 8) (by simp only [I64.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_s64 wf)

theorem sound_bool (wf : l.WellFormed) : Sound l V (Bool.Insts.LazeViewPartReads V) fun a x => x = .bits a.toNat :=
  sound_leaf wf (k := .Bool) (by simp only [Bool.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_bool wf)

theorem sound_char (wf : l.WellFormed) : Sound l V (Char.Insts.LazeViewPartReads V) fun a x => x = .bits a.toNat :=
  sound_leaf wf (k := .Char) (by simp only [Char.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_char wf)

theorem sound_str (wf : l.WellFormed) : Sound l V (view.read.Str.Insts.LazeViewPartReads V) IsStr :=
  sound_leaf wf (k := .String) (by simp only [view.read.Str.Insts.LazeViewPartReads.READS]) (fun n h => by simp only [Node.form, h]; rfl) (reader_str wf)

/-- What a list, map, option or box holds. -/
abbrev Item (V : Typed N) := view.part.Item.Insts.LazeViewValidTyped V

/-- A view that is sound for what a type holds reads it. -/
theorem Sound.item {R : Reads T (view.part.Item N)} {is : T → Value → Prop} (r : Sound l (Item V) R is) (e : R.READS = ok true)
    (h : Says l V t) (wf : l.WellFormed) (hn : l.node t = some n) : ∃ i, view.part.held V = ok i ∧ n.shape = .elem i.ty.val i.len.val ∧
      ∀ m, l.part t.place i.ty.val = some m → Reader l R.readElemInst ⟨t.place, i.ty.val⟩ is := by
  obtain ⟨⟨ty, et⟩, reader⟩ := r e
  replace et : view.part.Item.Insts.LazeViewValidTyped.TYPE V = _ := et
  rw [view.part.Item.Insts.LazeViewValidTyped.TYPE] at et
  obtain ⟨i, held, -⟩ := ok_of_bind et
  obtain ⟨n', hn', -, hs⟩ := h.held held
  cases hn.symm.trans hn'
  refine ⟨i, held, hs, fun m part => ?_⟩
  obtain ⟨t', d, hd, h'⟩ := h.target wf part (V' := Item V) (by
    show view.part.Item.Insts.LazeViewValidTyped.TYPE V = _
    rw [view.part.Item.Insts.LazeViewValidTyped.TYPE, held, bind_ok])
  exact (reader _ h').of_data wf hd (Spec.part_eq_some.1 part).1

theorem sound_list (wf : l.WellFormed) {R : Reads T (view.part.Item N)} {is : T → Value → Prop} (r : Sound l (Item V) R is) :
    Sound l V (view.read.List.Insts.LazeViewPartReads V R) (IsList R.readElemInst is) := fun e => by
  replace e : view.read.List.Insts.LazeViewPartReads.READS V R = _ := e
  rw [view.read.List.Insts.LazeViewPartReads.READS] at e
  refine ⟨(ok_of_bind e).imp fun _ h => h.1, fun t h => ?_⟩
  obtain ⟨⟨n, hn, values, hk⟩, e⟩ := h.guard e
  obtain ⟨i, held, e⟩ := ok_of_bind e
  obtain ⟨zero, e⟩ := and_of_ite e
  obtain ⟨i', held', hs, reader⟩ := r.item e h wf hn
  cases ok_inj (held.symm.trans held')
  obtain ⟨forms, -, -, m, part⟩ := forms_of wf hn values (by rw [hs]; exact nofun) (form := .list i.ty.val) (by simp [Node.form, hs, hk, kindOf, zero])
  exact reader_list wf forms (reader m part)

theorem sound_fixed_list (wf : l.WellFormed) {L : U32} {R : Reads T (view.part.Item N)} {is : T → Value → Prop} (r : Sound l (Item V) R is) :
    Sound l V (view.read.FixedList.Insts.LazeViewPartReads L V R) (IsFixedList R.readElemInst is) := fun e => by
  replace e : view.read.FixedList.Insts.LazeViewPartReads.READS L V R = _ := e
  rw [view.read.FixedList.Insts.LazeViewPartReads.READS] at e
  refine ⟨(ok_of_bind e).imp fun _ h => h.1, fun t h => ?_⟩
  obtain ⟨⟨n, hn, values, hk⟩, e⟩ := h.guard e
  obtain ⟨pos, e⟩ := and_of_ite e
  obtain ⟨i, held, e⟩ := ok_of_bind e
  obtain ⟨same, e'⟩ := and_of_ite e
  subst same
  replace e := e'
  obtain ⟨i', held', hs, reader⟩ := r.item e h wf hn
  cases ok_inj (held.symm.trans held')
  have pos : i.len.val ≠ 0 := by have : 0 < i.len.val := pos; omega
  obtain ⟨forms, -, m, part, -⟩ := forms_of wf hn values (by rw [hs]; exact nofun) (form := .array i.ty.val i.len.val) (by
    simp [Node.form, hs, hk, kindOf, pos])
  exact reader_fixed_list wf forms (reader m part)

theorem sound_box (wf : l.WellFormed) {R : Reads T (view.part.Item N)} {is : T → Value → Prop} (r : Sound l (Item V) R is) :
    Sound l V (view.read.Boxed.Insts.LazeViewPartReads V R) (IsBox R.readElemInst is) := fun e => by
  replace e : view.read.Boxed.Insts.LazeViewPartReads.READS V R = _ := e
  rw [view.read.Boxed.Insts.LazeViewPartReads.READS] at e
  refine ⟨(ok_of_bind e).imp fun _ h => h.1, fun t h => ?_⟩
  obtain ⟨⟨n, hn, values, hk⟩, e⟩ := h.guard e
  obtain ⟨i, -, hs, reader⟩ := r.item e h wf hn
  obtain ⟨forms, -, -, m, part⟩ := forms_of wf hn values (by rw [hs]; exact nofun) (form := .box i.ty.val) (by simp [Node.form, hs, hk, kindOf])
  exact reader_box wf forms (reader m part)

theorem sound_option (wf : l.WellFormed) {R : Reads T (view.part.Item N)} {is : T → Value → Prop} (r : Sound l (Item V) R is) :
    Sound l V (view.read.Opt.Insts.LazeViewPartReads V R) (IsOption R.readElemInst is) := fun e => by
  replace e : view.read.Opt.Insts.LazeViewPartReads.READS V R = _ := e
  rw [view.read.Opt.Insts.LazeViewPartReads.READS] at e
  refine ⟨(ok_of_bind e).imp fun _ h => h.1, fun t h => ?_⟩
  obtain ⟨⟨n, hn, values, hk⟩, e⟩ := h.guard e
  obtain ⟨i, -, hs, reader⟩ := r.item e h wf hn
  obtain ⟨forms, parts⟩ := forms_of wf hn values (by rw [hs]; exact nofun) (form := .cases [none, some i.ty.val] 1 0) (by simp [Node.form, hs, hk, kindOf])
  obtain ⟨m, part, -⟩ := case_within parts (i := i.ty.val) (by simp)
  exact reader_option wf forms (reader m part)

/-! ## Parts -/

/-- Field `I` of a record or tuple. -/
abbrev Field (I : U32) (V : Typed N) := view.part.Field.Insts.LazeViewPartPart I V

/-- The payload of case `I` of a variant or result. -/
abbrev Case (I : U32) (V : Typed N) := view.part.Case.Insts.LazeViewPartPart I V

theorem item_lt {x : node.Items} {i size o : U32} (e : node.Items.at x i size = ok o) : i.val < x.len.val := by
  rw [node.Items.at] at e
  obtain ⟨_, e, -⟩ := ok_of_bind e
  exact of_massert e

/-- The compiler finds the offset of a field in the layout, and a view that is sound for the field reads it. -/
theorem Sound.field {I : U32} {R : Reads T (view.part.Field N I)} {is : T → Value → Prop} (r : Sound l (Field I V).validTypedInst R is)
    (e : R.READS = ok true) (h : Says l V t) (wf : l.WellFormed) (hn : l.node t = some n) : ∃ fs cs o, ∃ hi : I.val < fs.length,
      n.shape = .record fs cs ∧ (Field I V).OFFSET = ok o ∧ o.val = fs[I.val].offset ∧
      Reader l R.readElemInst ⟨t.place, fs[I.val].type⟩ is := by
  obtain ⟨⟨ty', et'⟩, reader⟩ := r e
  replace et' : view.part.Field.Insts.LazeViewValidTyped.TYPE I V = _ := et'
  rw [view.part.Field.Insts.LazeViewValidTyped.TYPE] at et'
  obtain ⟨r, er, et'⟩ := ok_of_bind et'
  obtain ⟨ty, x, n', fs, cs, et, ef, hx, hn', values, hs, fields⟩ := h.record er
  cases hn.symm.trans hn'
  rw [et, bind_ok, ef, bind_ok] at et'
  obtain ⟨f, field, -⟩ := ok_of_bind et'
  have hi : I.val < fs.length := by
    rw [node.Record.field] at field
    obtain ⟨_, e, -⟩ := ok_of_bind field
    rw [← fields.len]; exact item_lt e
  obtain ⟨o, f', eo, ef', offset, index⟩ := fields.at (size := 8#u32) hx.small I hi
  have field' : node.Record.field r x.mem I = ok f' := by rw [node.Record.field, node.Field.SIZE, eo, bind_ok, ef']
  cases ok_inj (field.symm.trans field')
  obtain ⟨-, parts⟩ := forms_of wf hn values (by rw [hs]; exact nofun) (form := .fields fs) (by simp [Node.form, hs])
  obtain ⟨m, part, -⟩ := fields_within wf parts (List.getElem_mem hi)
  rw [← index] at part
  obtain ⟨t', d, hd, h'⟩ := h.target wf part (V' := (Field I V).validTypedInst) (by
    show view.part.Field.Insts.LazeViewValidTyped.TYPE I V = _
    rw [view.part.Field.Insts.LazeViewValidTyped.TYPE, er, bind_ok, et, bind_ok, ef, bind_ok, field, bind_ok])
  refine ⟨fs, cs, f.offset, hi, hs, ?_, offset, index ▸ (reader _ h').of_data wf hd (Spec.part_eq_some.1 part).1⟩
  show view.part.Field.Insts.LazeViewPartPart.OFFSET I V = _
  rw [view.part.Field.Insts.LazeViewPartPart.OFFSET, er, bind_ok, et, bind_ok, ef, bind_ok, field, bind_ok]

/-- The compiler finds the offset of a payload in the layout, and a view that is sound for the payload reads it. -/
theorem Sound.case {I : U32} {R : Reads T (view.part.Case N I)} {is : T → Value → Prop} (r : Sound l (Case I V).validTypedInst R is)
    (e : R.READS = ok true) (h : Says l V t) (wf : l.WellFormed) (hn : l.node t = some n) : ∃ cases size i o,
      n.shape = .variant cases size ∧ cases[I.val]? = some (some i) ∧ (Case I V).OFFSET = ok o ∧ o.val = n.align ∧
      Reader l R.readElemInst ⟨t.place, i⟩ is := by
  obtain ⟨⟨ty', et'⟩, reader⟩ := r e
  replace et' : view.part.Case.Insts.LazeViewValidTyped.TYPE I V = _ := et'
  rw [view.part.Case.Insts.LazeViewValidTyped.TYPE] at et'
  obtain ⟨i, payload, et'⟩ := ok_of_bind et'
  have payload' := payload
  rw [view.part.payload] at payload
  obtain ⟨v, ev, payload⟩ := ok_of_bind payload
  obtain ⟨ty, x, n', cs, et, ef, hx, hn', values, hs, cases⟩ := h.variant ev
  cases hn.symm.trans hn'
  rw [et, bind_ok, ef, bind_ok] at payload
  obtain ⟨o, case, payload⟩ := ok_of_bind payload
  cases o with
  | none => exact absurd payload fail_not_ok
  | some i' =>
    obtain rfl : i' = i := ok_inj payload
    have hi : I.val < cs.length := by
      rw [node.Variant.case] at case
      obtain ⟨_, e, -⟩ := ok_of_bind case
      rw [← cases.len]; exact item_lt e
    obtain ⟨o, c, eo, ec, hc⟩ := cases.at (size := 8#u32) hx.small I hi
    have case' : node.Variant.case v x.mem I = ok c := (bind_of_eq eo).trans ec
    cases ok_inj (case.symm.trans case')
    have some : cs[I.val]? = some (some i'.val) := by rw [List.getElem?_eq_getElem hi]; exact congrArg _ hc.symm
    obtain ⟨-, parts⟩ := forms_of wf hn values (by rw [hs]; exact nofun) (form := .cases cs v.disc_size.val 1) (by simp [Node.form, hs])
    obtain ⟨m, part, -⟩ := case_within parts (List.mem_of_getElem? some)
    obtain ⟨t', d, hd, h'⟩ := h.target wf part (V' := (Case I V).validTypedInst) (by
      show view.part.Case.Insts.LazeViewValidTyped.TYPE I V = _
      rw [view.part.Case.Insts.LazeViewValidTyped.TYPE, payload', bind_ok])
    obtain ⟨ty₁, x₁, n₁, et₁, -, -, ex₁, hx₁, hn₁, -⟩ := h.layout
    cases ok_inj (et.symm.trans et₁)
    cases hn.symm.trans hn₁
    obtain ⟨align, ea, ha⟩ := hx₁.align
    refine ⟨cs, _, _, align, hs, some, ?_, ha, (reader _ h').of_data wf hd (Spec.part_eq_some.1 part).1⟩
    show view.part.Case.Insts.LazeViewPartPart.OFFSET I V = _
    rw [view.part.Case.Insts.LazeViewPartPart.OFFSET, et, bind_ok, linked.Type.align, ex₁, bind_ok, ea]

variable {K W : Type} {isK : K → Value → Prop} {isW : W → Value → Prop}

/-- What a view of a tuple of two reads: a tuple of two, by a view of each field. -/
theorem pair_fields (wf : l.WellFormed) {RK : Reads K (view.part.Field N 0#u32)} {RW : Reads W (view.part.Field N 1#u32)}
    (rk : Sound l (Field 0#u32 V).validTypedInst RK isK) (rw : Sound l (Field 1#u32 V).validTypedInst RW isW)
    (e : view.read.Pair.Insts.LazeViewPartReads.READS V RK RW = ok true) (h : Says l V t) : ∃ n k v cs, l.node t = some n ∧
      n.kind.hasValues ∧ n.shape = .record [k, v] cs ∧ Reader l RK.readElemInst ⟨t.place, k.type⟩ isK ∧
      Reader l RW.readElemInst ⟨t.place, v.type⟩ isW := by
  rw [view.read.Pair.Insts.LazeViewPartReads.READS] at e
  obtain ⟨⟨n, hn, values, hk⟩, e⟩ := h.guard e
  obtain ⟨r, er, e⟩ := ok_of_bind e
  obtain ⟨two, e⟩ := and_of_ite e
  obtain ⟨b, ek, e⟩ := ok_of_bind e
  obtain ⟨hb, ew⟩ := and_of_ite e
  subst hb
  obtain ⟨ty, x, n', fs, cs, -, -, -, hn', -, hs, fields⟩ := h.record er
  cases hn.symm.trans hn'
  have len : fs.length = 2 := by rw [← fields.len, two]; rfl
  obtain ⟨fs₀, _, _, h₀, hs₀, -, -, r₀⟩ := rk.field ek h wf hn
  obtain ⟨fs₁, _, _, h₁, hs₁, -, -, r₁⟩ := rw.field ew h wf hn
  cases hs.symm.trans hs₀
  cases hs.symm.trans hs₁
  match fs, len with
  | [k, v], _ => exact ⟨n, k, v, cs, hn, values, hs, r₀, r₁⟩

theorem sound_pair (wf : l.WellFormed) {RK : Reads K (view.part.Field N 0#u32)} {RW : Reads W (view.part.Field N 1#u32)}
    (rk : Sound l (Field 0#u32 V).validTypedInst RK isK) (rw : Sound l (Field 1#u32 V).validTypedInst RW isW) :
    Sound l V (view.read.Pair.Insts.LazeViewPartReads V RK RW) (IsPair RK.readElemInst RW.readElemInst isK isW) := fun e => by
  have e' := e
  replace e' : view.read.Pair.Insts.LazeViewPartReads.READS V RK RW = _ := e'
  rw [view.read.Pair.Insts.LazeViewPartReads.READS] at e'
  refine ⟨(ok_of_bind e').imp fun _ h => h.1, fun t h => ?_⟩
  obtain ⟨n, k, v, cs, hn, values, hs, r₀, r₁⟩ := pair_fields wf rk rw e h
  exact reader_pair wf (forms_of wf hn values (by rw [hs]; exact nofun) (by simp [Node.form, hs])).1 r₀ r₁

theorem sound_map (wf : l.WellFormed) {RK : Reads K (view.part.Field (view.part.Item N) 0#u32)}
    {RW : Reads W (view.part.Field (view.part.Item N) 1#u32)} (rk : Sound l (Field 0#u32 (Item V)).validTypedInst RK isK)
    (rw : Sound l (Field 1#u32 (Item V)).validTypedInst RW isW) :
    Sound l V (view.read.Map.Insts.LazeViewPartReads V RK.readElemInst RW.readElemInst (view.read.Pair.Insts.LazeViewPartReads (Item V) RK RW))
      (IsMap RK.readElemInst RW.readElemInst isK isW) := fun e => by
  replace e : view.read.Map.Insts.LazeViewPartReads.READS V RK.readElemInst RW.readElemInst (view.read.Pair.Insts.LazeViewPartReads (Item V) RK RW) = _ := e
  rw [view.read.Map.Insts.LazeViewPartReads.READS] at e
  refine ⟨(ok_of_bind e).imp fun _ h => h.1, fun t h => ?_⟩
  obtain ⟨⟨n, hn, values, hk⟩, e⟩ := h.guard e
  obtain ⟨i, held, hs, -⟩ := (sound_pair wf rk rw).item e h wf hn
  obtain ⟨forms, parts⟩ := forms_of wf hn values (by rw [hs]; exact nofun) (form := .map i.ty.val) (by simp [Node.form, hs, hk, kindOf])
  obtain ⟨m, _, _, _, _, part, entry⟩ := map_entry wf parts
  obtain ⟨cs, es⟩ := entry.shape
  obtain ⟨hm, -⟩ := Spec.part_eq_some.1 part
  obtain ⟨t', d, hd, h'⟩ := h.target wf part (V' := Item V) (by
    show view.part.Item.Insts.LazeViewValidTyped.TYPE V = _
    rw [view.part.Item.Insts.LazeViewValidTyped.TYPE, held, bind_ok])
  cases hd.symm.trans (Schemas.data_self hm (by rw [es]; exact nofun))
  obtain ⟨m', k, v, cs, hm', values', es, r₀, r₁⟩ := pair_fields wf rk rw e h'
  exact reader_map wf forms (forms_of wf hm' values' (by rw [es]; exact nofun) (by simp [Node.form, es])).1 r₀ r₁

/-! ## Generated types

`view_struct!` and `view_enum!`, in `crates/laze/src/view/generated.rs`, write the view of a type of a generated file. Aeneas
translates no constant that holds a schema, and so none of these views. What the macros write is given here instead. -/

/-- What both macros write of the view `E` of the type of `V`: its size and alignment are those of the type. -/
structure Written (V : Typed N) (E : Elem N) : Prop where
  size : ∃ ty size, V.TYPE = ok ty ∧ linked.Type.size ty = ok size ∧ E.SIZE = ok size
  align : E.ALIGN = do let ty ← V.TYPE; linked.Type.align ty

theorem Written.node {E : Elem N} (written : Written V E) (h : Says l V t) : ∃ n size align, l.node t = some n ∧
    n.kind.hasValues = true ∧ E.SIZE = ok size ∧ size.val = n.size ∧ E.ALIGN = ok align ∧ align.val = n.align := by
  obtain ⟨ty, x, n, et, -, rfl, ex, hx, hn, values⟩ := h.layout
  obtain ⟨ty', size, et', es, e⟩ := written.size
  cases ok_inj (et.symm.trans et')
  obtain ⟨size', es', hs⟩ := hx.size
  obtain ⟨align, ea, ha⟩ := hx.align
  rw [linked.Type.size, ex, bind_ok, es'] at es
  cases ok_inj es
  exact ⟨n, _, align, hn, values, e, hs, by rw [written.align, et, bind_ok, linked.Type.align, ex, bind_ok, ea], ha⟩

/-- The view that `view_struct!` writes is a view of the value. What its accessors read is below. -/
theorem reader_struct {V : Typed View} {E : Elem View} (written : Written V E) (h : Says l V t) (of : ∀ w, E.of w = ok w) :
    Reader l E t (Has l t) :=
  ⟨written.node h, fun {w _} h => ⟨w, of w, h⟩⟩

/-- The Rust enum that `view_enum!` writes is the case of the value. The macro checks the kind of the type, and that the enum
has as many cases. `disc` is the discriminant of a case. -/
theorem reader_enum {E : Elem N} (wf : l.WellFormed) (written : Written V E) (h : Says l V t) {from_disc : U32 → Result (Option N)}
    {disc : N → Nat} {count : U32} {message : Str} (kind : (do let ty ← V.TYPE; linked.Type.is ty .Enum) = ok true)
    (labels : (do let ty ← V.TYPE; linked.Type.labels ty) = ok count)
    (cases : ∀ d : U32, d.val < count.val → ∃ a, from_disc d = ok (some a) ∧ disc a = d.val)
    (of : ∀ w, E.of w = do
      let size ← E.SIZE; let d ← View.uint w 0#u32 size; let d ← lift (UScalar.cast .U32 d)
      let a ← from_disc d; core.option.Option.expect a message) :
    Reader l E t fun a x => x = .case (disc a) none := by
  refine ⟨written.node h, fun {w x} has => ?_⟩
  obtain ⟨n, hn, values, hk⟩ := h.is kind
  obtain ⟨n', hn', hs⟩ := h.labels labels
  cases hn.symm.trans hn'
  have ends : l.Ends t ⟨t.place, t.index⟩ n (.cases (.replicate count.val none) n.size 0) :=
    ⟨Schemas.data_self hn (by rw [hs]; exact nofun), by simp [Node.form, hs, hk, kindOf]⟩
  obtain ⟨parts, within⟩ := has.parts wf ends
  obtain ⟨y, rfl, case⟩ := has.cases wf ends
  obtain ⟨sizes, -⟩ := disc_within parts
  obtain ⟨n', size, -, hn', -, es, hs', -⟩ := written.node h
  cases hn.symm.trans hn'
  rw [← hs'] at sizes within case
  obtain ⟨u, eu, hu⟩ := view.read.View.disc_eq w size sizes within
  have lt : (mem w.mem).uint w.off.val size.val < count.val := by
    by_contra ge
    rw [List.getElem?_eq_none (by simpa using ge)] at case; exact case
  obtain ⟨a, ea, ha⟩ := cases (UScalar.cast .U32 u) (by rw [hu]; exact lt)
  rw [List.getElem?_replicate, ite_eq_left lt] at case
  cases y with
  | some y => exact case.elim
  | none => exact ⟨a, by rw [of, es, bind_ok, eu, bind_ok, lift, bind_ok, ea, bind_ok]; rfl, by rw [ha, hu, hs']⟩

/-! ## The same type in two files

A field may be of a type that another file declares, and then the view is that of the other file. The compiler compares the
index of the type and the hash of its schema. -/

theorem hash_loop_eq {a b : Slice U8} (len : a.val.length = b.val.length) (left : Nat) {i : Usize} (hi : i.val + left = a.val.length)
    (h : linked.hash_eq_loop a b i = ok true) : a.val.drop i.val = b.val.drop i.val := by
  induction left generalizing i with
  | zero => rw [List.drop_eq_nil_of_le (by omega), List.drop_eq_nil_of_le (by omega)]
  | succ left ih =>
    rw [linked.hash_eq_loop, loop] at h
    replace h : Std.bind (linked.hash_eq_loop.body a b i) _ = _ := h
    have ha : i.val < a.val.length := by omega
    have hb : i.val < b.val.length := by omega
    rw [linked.hash_eq_loop.body] at h
    rw [ite_eq_left (show i < Slice.len a from (show i.val < _ by simpa using ha)), index_at ha, index_at hb] at h
    obtain ⟨c, hc, h⟩ := ok_of_bind h
    rw [bind_ok, bind_ok] at hc
    by_cases same : a.val[i.val]! = b.val[i.val]!
    · obtain ⟨j, ej, hj⟩ := ok_of_spec (Usize.add_spec (x := i) (y := 1#usize) (by have := a.length_ineq; show i.val + 1 ≤ _; have : a.length = a.val.length := rfl; omega))
      have hj : j.val = i.val + 1 := hj
      rw [ite_eq_right (by rw [same]; simp), ej, bind_ok] at hc
      cases ok_inj hc
      have := ih (i := j) (by omega) h
      rw [hj] at this
      rw [List.drop_eq_getElem_cons ha, List.drop_eq_getElem_cons hb, this, ← getElem!_pos a.val i.val ha, ← getElem!_pos b.val i.val hb, same]
    · rw [ite_eq_left (by simpa using same)] at hc
      cases ok_inj hc
      exact absurd (ok_inj h) (by decide)

theorem hash_eq_of {a b : Slice U8} (h : linked.hash_eq a b = ok true) : a = b := by
  have e : linked.hash_eq a b = if (Slice.len a != Slice.len b) = true then ok false else linked.hash_eq_loop a b 0#usize :=
    (bind_ok ..).trans (bind_ok ..)
  rw [e] at h
  by_cases len : Slice.len a = Slice.len b
  · rw [ite_eq_right (by rw [len]; simp)] at h
    have len : a.val.length = b.val.length := by simpa using congrArg UScalar.val len
    have := hash_loop_eq len a.val.length (i := 0#usize) (by simp) h
    exact Slice.ext a b (by simpa using this)
  · rw [ite_eq_left (by simpa using len)] at h
    exact absurd (ok_inj h) (by decide)

/-- What the compiler finds of two types that it takes for the same: the index, and the hash of the schema. -/
theorem is_same_eq {ty ty' : linked.Type} (h : linked.Type.is_same ty ty' = ok true) : ty.index = ty'.index ∧ ∃ x y,
    Slice.index_usize ty.schemas (UScalar.cast .Usize ty.schema) = ok x ∧
    Slice.index_usize ty'.schemas (UScalar.cast .Usize ty'.schema) = ok y ∧ x.hash = y.hash := by
  rw [linked.Type.is_same] at h
  obtain ⟨index, h⟩ := and_of_ite h
  rw [lift, bind_ok] at h
  obtain ⟨x, ex, h⟩ := ok_of_bind h
  rw [lift, bind_ok] at h
  obtain ⟨y, ey, h⟩ := ok_of_bind h
  exact ⟨index, x, y, ex, ey, hash_eq_of h⟩

/-- The type `t'` of `l'` is the type `t` of `l`: it has the same size, alignment and values. -/
structure Same (l : Schemas) (t : Spec.Ty) (l' : Schemas) (t' : Spec.Ty) : Prop where
  node : ∀ n, l.node t = some n → ∃ n', l'.node t' = some n' ∧ n'.size = n.size ∧ n'.align = n.align
  value : ∀ w x, Has l t w x → Has l' t' w x

/-- A schema of `list` and one of `list'` that have the same hash have the same types. -/
def Unique (list list' : Slice linked.Linked) (l l' : Schemas) : Prop := ∀ (p q : U32) x y,
  Slice.index_usize list (UScalar.cast .Usize p) = ok x → Slice.index_usize list' (UScalar.cast .Usize q) = ok y → x.hash = y.hash →
    ∀ i, Same l ⟨p.val, i⟩ l' ⟨q.val, i⟩

/-- A view of a generated type reads each type that the compiler takes for its own. Both macros write `reads`. -/
theorem sound_same {G : Type} {V' : Typed G} {l' : Schemas} {R : Reads G N} {is : G → Value → Prop}
    (reads : R.READS = do let ty ← V.TYPE; let ty' ← V'.TYPE; linked.Type.is_same ty ty') (own : Says l' V' t')
    (unique : ∀ ty ty', V.TYPE = ok ty → V'.TYPE = ok ty' → Unique ty.schemas ty'.schemas l l')
    (r : Reader l' R.readElemInst t' is) : Sound l V R is := fun e => by
  replace e := reads.symm.trans e
  refine ⟨(ok_of_bind e).imp fun _ h => h.1, fun t h => ?_⟩
  obtain ⟨ty, et, e⟩ := ok_of_bind e
  obtain ⟨ty', et', e⟩ := ok_of_bind e
  obtain ⟨index, x, y, ex, ey, hash⟩ := is_same_eq e
  obtain ⟨⟨ty₁, et₁, -, rfl⟩, n, hn, values⟩ := h
  obtain ⟨⟨ty₂, et₂, -, rfl⟩, -⟩ := own
  cases ok_inj (et.symm.trans et₁)
  cases ok_inj (et'.symm.trans et₂)
  have same : Same l (tyOf ⟨ty.schema, ty.index⟩) l' (tyOf ⟨ty'.schema, ty'.index⟩) := by
    rw [← index]; exact unique ty ty' et et' ty.schema ty'.schema x y ex ey hash ty.index.val
  obtain ⟨n', size, align, hn', -, es, hs, ea, ha⟩ := r.node
  obtain ⟨n₁, hn₁, hsize, halign⟩ := same.node n hn
  cases hn'.symm.trans hn₁
  exact ⟨⟨n, size, align, hn, values, es, hs.trans hsize, ea, ha.trans halign⟩, fun h => r.of (same.value _ _ h)⟩

/-! ## Accessors

An accessor of generated code reads a part of a value with `View::read`. The compiler works out its offset, and where it
can't the code does not compile. So each theorem takes as given that the offset is some number, and shows what the
accessor reads. -/

/-- A part that is `n` bytes into a value. -/
theorem Reader.at {E : Elem T} {is : T → Value → Prop} (r : Reader l E t is) {n : U32} (small : w.mem.length ≤ U32.max)
    (within : w.off.val + n.val ≤ w.mem.length) (has : ∀ w' : View, w'.mem = w.mem → w'.off.val = w.off.val + n.val → Has l t w' x) :
    ∃ a, Std.bind (View.at w n) E.of = ok a ∧ is a x := by
  obtain ⟨w', ew, hm, hw⟩ := view.read.View.at_eq w n (by omega)
  obtain ⟨a, ea, ha⟩ := r.of (has w' hm hw)
  exact ⟨a, (bind_of_eq ew).trans ea, ha⟩

theorem reads_of {P : Type} {p : view.part.Part P} {R : Reads T P} {o : U32} (h : view.part.offset p R = ok o) : R.READS = ok true := by
  rw [view.part.offset] at h
  obtain ⟨b, e, h⟩ := ok_of_bind h
  obtain ⟨_, h, -⟩ := ok_of_bind h
  exact e.trans (congrArg ok (of_massert h))

/-- An accessor that compiles reads the field that the spec does. -/
theorem read_field (wf : l.WellFormed) (h : Says l V t) (has : Has l t w x) {I : U32} {R : Reads T (view.part.Field N I)}
    {is : T → Value → Prop} (r : Sound l (Field I V).validTypedInst R is) {o : U32} (compiles : view.part.offset (Field I V) R = ok o) :
    ∃ xs y a, x = .list xs ∧ xs[I.val]? = some y ∧ view.part.View.read (Field I V) R w = ok a ∧ is a y := by
  obtain ⟨n, hn, values⟩ := h.node
  have e := reads_of compiles
  obtain ⟨fs, cs, o', hi, hs, eo, offset, reader⟩ := r.field e h wf hn
  have ends : l.Ends t ⟨t.place, t.index⟩ n (.fields fs) :=
    ⟨Schemas.data_self hn (by rw [hs]; exact nofun), by simp [Node.form, hs]⟩
  obtain ⟨parts, within⟩ := has.parts wf ends
  obtain ⟨xs, rfl, len, fields⟩ := has.fields wf ends
  obtain ⟨_, -, inside, -⟩ := fields_within wf parts (List.getElem_mem hi)
  obtain ⟨a, ea, ha⟩ := reader.at (n := o') has.small (by omega) fun w' hm hw => fields I.val hi (len ▸ hi) w' hm (by rw [hw, offset])
  refine ⟨xs, _, a, rfl, List.getElem?_eq_getElem (len ▸ hi), ?_, ha⟩
  rw [view.part.View.read, view.part.offset, e, bind_ok, massert, ite_eq_left rfl, bind_ok, eo, bind_ok]; exact ea

/-- An accessor of the payload of a case that compiles reads it, where the value is that case. -/
theorem read_case (wf : l.WellFormed) (h : Says l V t) (has : Has l t w x) {I : U32} {R : Reads T (view.part.Case N I)}
    {is : T → Value → Prop} (r : Sound l (Case I V).validTypedInst R is) {o : U32} (compiles : view.part.offset (Case I V) R = ok o) :
    ∃ c y, x = .case c y ∧ (c = I.val → ∃ z a, y = some z ∧ view.part.View.read (Case I V) R w = ok a ∧ is a z) := by
  obtain ⟨n, hn, values⟩ := h.node
  have e := reads_of compiles
  obtain ⟨cases, size, i, o', hs, some, eo, offset, reader⟩ := r.case e h wf hn
  have ends : l.Ends t ⟨t.place, t.index⟩ n (.cases cases size 1) :=
    ⟨Schemas.data_self hn (by rw [hs]; exact nofun), by simp [Node.form, hs]⟩
  obtain ⟨parts, within⟩ := has.parts wf ends
  obtain ⟨y, rfl, case⟩ := has.cases wf ends
  refine ⟨_, y, rfl, fun hc => ?_⟩
  rw [hc, some] at case
  cases y with
  | none => exact case.elim
  | some z =>
  obtain ⟨_, -, inside, -⟩ := case_within parts (List.mem_of_getElem? some)
  obtain ⟨a, ea, ha⟩ := reader.at (n := o') has.small (by omega) fun w' hm hw => case w' hm (by rw [hw, offset])
  refine ⟨z, a, rfl, ?_, ha⟩
  rw [view.part.View.read, view.part.offset, e, bind_ok, massert, ite_eq_left rfl, bind_ok, eo, bind_ok]; exact ea

/-- An accessor of all of a value, which a type around another has. -/
theorem read_whole (h : Says l V t) (has : Has l t w x) {R : Reads T (view.part.Whole N)} {is : T → Value → Prop}
    (r : Sound l (view.part.Whole.Insts.LazeViewPartPart V).validTypedInst R is) {o : U32}
    (compiles : view.part.offset (view.part.Whole.Insts.LazeViewPartPart V) R = ok o) :
    ∃ a, view.part.View.read (view.part.Whole.Insts.LazeViewPartPart V) R w = ok a ∧ is a x := by
  have e := reads_of compiles
  have h' : Says l (view.part.Whole.Insts.LazeViewPartPart V).validTypedInst t := by
    refine ⟨?_, h.node⟩
    show ∃ ty, view.part.Whole.Insts.LazeViewValidTyped.TYPE V = _ ∧ _
    rw [view.part.Whole.Insts.LazeViewValidTyped.TYPE]; exact h.type
  obtain ⟨_, _, _, within⟩ := has.within
  obtain ⟨a, ea, ha⟩ := ((r e).2 _ h').at (n := 0#u32) (x := x) has.small (by show w.off.val + 0 ≤ _; omega) fun w' hm hw => by
    obtain rfl : w' = w := by
      obtain ⟨m, off⟩ := w'; cases hm; congr 1; exact UScalar.eq_of_val_eq hw
    exact has
  refine ⟨a, ?_, ha⟩
  rw [view.part.View.read, view.part.offset, e, bind_ok, massert, ite_eq_left rfl, bind_ok]
  show Std.bind (ok _) _ = _
  rw [bind_ok, view.part.Whole.Insts.LazeViewPartPart.OFFSET]; exact ea

/-- Code that asks which case a value is gets the case of the spec. -/
theorem read_disc (wf : l.WellFormed) (h : Says l V t) (has : Has l t w x) {v : node.Variant} (compiles : view.part.variant V = ok v) :
    ∃ c y, x = .case c.val y ∧ view.part.View.case V w = ok c := by
  obtain ⟨_, _, n, cases, -, -, -, hn, values, hs, -⟩ := h.variant compiles
  have ends : l.Ends t ⟨t.place, t.index⟩ n (.cases cases v.disc_size.val 1) :=
    ⟨Schemas.data_self hn (by rw [hs]; exact nofun), by simp [Node.form, hs]⟩
  obtain ⟨parts, within⟩ := has.parts wf ends
  obtain ⟨y, rfl, -⟩ := has.cases wf ends
  obtain ⟨sizes, room⟩ := disc_within parts
  obtain ⟨u, eu, hu⟩ := view.read.View.disc_eq w v.disc_size sizes (by omega)
  exact ⟨UScalar.cast .U32 u, y, by rw [hu], by rw [view.part.View.case, compiles, bind_ok, eu, bind_ok]⟩

/-- A flag that compiles is the bit of the spec. -/
theorem read_label (wf : l.WellFormed) (h : Says l V t) (has : Has l t w x) {I i : U32} (compiles : view.part.flag V I = ok i) :
    ∃ bits, x = .bits bits ∧ view.part.View.label I V w = ok (bits.testBit I.val) := by
  have e := compiles
  rw [view.part.flag] at e
  obtain ⟨ty, et, e⟩ := ok_of_bind e
  obtain ⟨b, eb, e⟩ := ok_of_bind e
  obtain ⟨_, flags, e⟩ := ok_of_bind e
  obtain ⟨count, labels, e⟩ := ok_of_bind e
  obtain ⟨_, lt, e⟩ := ok_of_bind e
  have same := ok_inj e
  obtain ⟨n, hn, values, hk⟩ := h.is ((bind_of_eq et).trans (eb.trans (congrArg ok (of_massert flags))))
  obtain ⟨n', hn', hs⟩ := h.labels ((bind_of_eq et).trans labels)
  cases hn.symm.trans hn'
  obtain ⟨forms, -⟩ := forms_of wf hn values (by rw [hs]; exact nofun) (form := .flags count.val) (by simp [Node.form, hs, hk, kindOf])
  obtain ⟨bits, rfl, flag⟩ := flag_eq wf forms has
  refine ⟨bits, rfl, ?_⟩
  rw [view.part.View.label, compiles, bind_ok, ← same]; exact flag I (of_massert lt)

end laze
