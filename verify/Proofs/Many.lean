import Proofs.Frame

/-! How the validator opens lists, arrays and maps. -/

open Aeneas Aeneas.Std Result

namespace laze
open node (LayoutNode Held)
open view.valid (ValidateError Validator)
open view.walk (Part Frame Opened)
open formats.layout (NodeKind)
open Spec (Schemas Node)

variable {S : Type} {I : view.valid.Claimed S} {M : Lawful I} {list : Slice linked.Linked} {l : Schemas} {m : Slice U8}
  {v : Validator S} {used : Spec.Regions} {K : Spec.Read Unit}

/-- A type is checked as its data node is. -/
theorem check_data (wf : l.WellFormed) {t t' : Spec.Ty} {n d : Node} (h : l.node t = some n) (hd : l.data t = some (t', d))
    {off level : Nat} : Spec.check l (mem m) t off level = Spec.check l (mem m) t' off level := by
  have same := (data_same wf h hd).2.2.2
  unfold Spec.check
  rw [Spec.value, Spec.value, hd, same]

/-- The entries of a map are visited in a frame. -/
theorem entries_upto (kept : Kept M m used v) {p : Part} {n : U32} {e : Node} {k f : Spec.Field} {nk nv : Node} {x : LayoutNode}
    (node : l.node (tyOf p.ty) = some e) (entry : IsEntry l p.ty.place.val e k f nk nv) (hx : Shows x e)
    (within : p.src.val + n.val * e.size ≤ m.length) (deep : 0 < n.val → p.level.val + nv.height ≤ 64) (same : p.dst = p.src)
    {level : Nat} (hl : level < p.level.val) :
    Upto (view.walk.elems (Visit I) v x p n true)
      (do entries l (mem m) p.ty.place.val k f nk.kind e.size p.level.val false n.val p.src.val; K) used
      (Framed M list l m level K) := by
  rw [view.walk.elems]
  by_cases zero : n = 0#u32
  · subst zero
    rw [ite_eq_left rfl]
    show Upto _ (pure () >>= fun _ => K) _ _
    rw [pure_bind]; exact .ok ⟨kept, rfl⟩
  have pos : 0 < n.val := Nat.pos_of_ne_zero fun h => zero (UScalar.eq_of_val_eq h)
  have deep := deep pos
  obtain ⟨s, es, -⟩ := hx.shape
  rw [ite_eq_right zero, ite_eq_left rfl, es, bind_ok, ite_eq_left rfl, lift, bind_ok]
  have cast : (UScalar.cast .U8 p.level).val = p.level.val := by
    rw [UScalar.cast_val_eq]; exact Nat.mod_eq_of_lt (by show _ < 2 ^ 8; omega)
  refine .ok ⟨kept, _, .entries (list := list) (after := false) rfl node entry (by simp) nofun within (by dsimp only; omega) same,
    by dsimp only; omega, by dsimp only; rw [cast]⟩

/-- The offset of the first region root of the elements at `src`. -/
theorem first_eq {x : LayoutNode} {e : Node} (hx : Shows x e) {map : Bool} {k f : Spec.Field} {cs : List Spec.Check}
    (hs : map = true → e.shape = .record [k, f] cs) {src : U32} (within : src.val + f.offset ≤ U32.max) :
    ∃ o, view.walk.first x map src = ok o ∧ o.val = src.val + if map then f.offset else 0 := by
  cases map with
  | false => exact ⟨src, rfl, rfl⟩
  | true =>
    obtain ⟨⟨off, i⟩, ew, ho, -⟩ := hx.field (hs rfl) 1#u32 (by simp)
    have ho : off.val = f.offset := ho
    obtain ⟨o, e, h⟩ := ok_of_spec (U32.add_spec (x := src) (y := off) (by omega))
    exact ⟨o, by rw [view.walk.first, ite_eq_left rfl, ew, bind_ok, e], by rw [h, ho]; rfl⟩

/-- The check of the depth of the elements at `src`. If it does not fail, the elements are visited by `next`. -/
theorem deep_upto {α : Type} {post : α → Spec.Read Unit → Spec.Regions → Validator S → Prop} {y : LayoutNode} {d e : Node}
    (hy : Shows y d) {map : Bool} (hh : d.height = e.height + map.toNat) {level src len : U32} (hl : level.val ≤ 65) {start : Nat}
    (first : 0 < len.val → ∃ o, view.walk.first y map src = ok o ∧ o.val = src.val + start)
    {next : Result (core.result.Result α ValidateError × Validator S)} {T : Spec.Read Unit}
    (hn : (0 < len.val → level.val + e.height ≤ 64) → Upto next T used post) :
    Upto (if len > 0#u32 then do
        let i1 ← LayoutNode.height y
        let i2 ← level + i1
        let i3 ← lift (UScalar.cast_fromBool .U32 map)
        let i4 ← i2 - i3
        if i4 > view.MAX_DEPTH then do
          let i5 ← view.walk.first y map src
          let (t1, v2) ← (Visit I).depth_limit v i5
          ok (core.result.Result.Err t1, v2)
        else next
      else next) (do (if 0 < len.val then Spec.deep e (src.val + start) level.val else pure ()); T) used post := by
  by_cases pos : 0 < len.val
  · obtain ⟨height, eh, hh'⟩ := hy.height
    have small : height.val ≤ 255 := hh' ▸ hy.height_le
    obtain ⟨sum, es, hs⟩ := ok_of_spec (U32.add_spec (x := level) (y := height) (by scalar_tac))
    have hb : (UScalar.cast_fromBool .U32 map).val = map.toNat := by cases map <;> rfl
    obtain ⟨r, er, hr, -⟩ := ok_of_spec (U32.sub_spec (x := sum) (y := UScalar.cast_fromBool .U32 map) (by rw [hb]; omega))
    obtain ⟨o, eo, ho⟩ := first pos
    rw [ite_eq_left (show len > 0#u32 from pos), ite_eq_left pos, eh, bind_ok, es, bind_ok, lift, bind_ok, er, bind_ok, view.MAX_DEPTH, deep_bind]
    by_cases hd : Spec.maxLevel < level.val + e.height
    · have hd' : 64 < level.val + e.height := hd
      rw [ite_eq_left (show r > 64#u32 by show 64 < r.val; omega), ite_eq_left hd, eo, bind_ok]
      show Upto (Std.bind (ok (ValidateError.Invalid ⟨.DepthLimit, o⟩, v)) _) _ _ _
      rw [bind_ok]; exact .err rfl ho
    · have hd' : ¬64 < level.val + e.height := hd
      rw [ite_eq_right (show ¬r > 64#u32 by show ¬64 < r.val; omega), ite_eq_right hd]
      exact hn fun _ => by omega
  · rw [ite_eq_right (show ¬len > 0#u32 from pos), ite_eq_right pos, pure_bind]
    exact hn fun h => absurd h pos

theorem region_bind {α : Type} {off start level : Nat} {e n : Node} {g : Nat × Nat → Spec.Read α} : (region (mem m) off e n start level >>= g) =
    (Spec.items (mem m) off e.size e.align >>= fun b => do
      (if 0 < b.2 then Spec.deep n (b.1 + start) level else pure ())
      g b) := by
  rw [region, bind_assoc]; congr 1; funext ⟨ptr, len⟩
  by_cases h : 0 < len
  · dsimp only; rw [ite_eq_left h, ite_eq_left h, bind_assoc]; rfl
  · dsimp only; rw [ite_eq_right h, ite_eq_right h]; rfl

theorem many_upto (h : IsSchemas list l) (wf : l.WellFormed) (small : m.length ≤ U32.max) (kept : Kept M m used v) {p : Part} {n : Node}
    (hp : IsPart l m p n) {x : LayoutNode} (hx : Shows x n) {i len : Nat} (hs : n.shape = .elem i len)
    (kind : n.kind = .list ∨ n.kind = .map) {w : Held} (shape : IsShape x.mem (.elem i len) (.Elem w)) :
    Upto (view.walk.many Layouts (Visit I) v list x w p) (do checkPart l m p; K) used (Framed M list l m p.level.val K) := by
  have base b : n.shape ≠ .base b := by rw [hs]; exact nofun
  obtain ⟨form, hf, parts⟩ := Node.parts (wf.build hp.node) base hp.values
  have data := Schemas.data_self (left := 257) hp.node base
  have within := hp.within
  have hp1 := height_pos (wf.build hp.node) base (by rcases kind with h | h <;> simp [h])
  have deep := hp.deep
  obtain ⟨j, c⟩ := w
  obtain ⟨rfl, hc⟩ : j.val = i ∧ c.val = len := shape
  obtain ⟨k, ek, hk⟩ := hx.kind
  obtain ⟨level, el, hl⟩ := ok_of_spec (U32.add_spec (x := p.level) (y := 1#u32) (by show p.level.val + 1 ≤ _; scalar_tac))
  have hl : level.val = p.level.val + 1 := hl
  rw [view.walk.many, ek, bind_ok]
  have part : ∃ e, l.part (tyOf p.ty).place j.val = some e := by
    rcases kind with hk | hk <;> simp [Node.form, hs, hk] at hf
    · split at hf <;> subst hf
      · exact parts.2.2
      · obtain ⟨-, e, he, -⟩ := parts; exact ⟨e, he⟩
    · subst hf; obtain ⟨-, -, e, _, _, _, _, he, -⟩ := parts; exact ⟨e, he⟩
  obtain ⟨e, part⟩ := part
  obtain ⟨he, values⟩ := Spec.part_eq_some.1 part
  obtain ⟨t', d, hd, -⟩ := wf.data he
  obtain ⟨hn', dbase, same, data'⟩ := data_same wf he hd
  obtain ⟨ty, et, rfl⟩ := h.data (ty := { p.ty with index := j }) hd
  obtain ⟨y, ey, hy⟩ := h.node hn'
  rcases kind with kind | kind
  · have hk : k = .List := by rw [kind] at hk; cases k <;> first | rfl | cases hk
    subst hk
    refine .of_eq (bind_of_eq (a := false) (by simp [NodeKind.Insts.CoreCmpPartialEqNodeKind.eq, NodeKind.read_discriminant])) (.of_eq (bind_of_eq et) (.of_eq (bind_of_eq ey) (.of_eq (bind_of_eq el) ?_)))
    rw [ite_eq_right Bool.false_ne_true]
    by_cases fixed : len = 0
    · subst fixed
      rw [ite_eq_right (show ¬c > 0#u32 by show ¬0 < c.val; omega)]
      cases Option.some.inj (hf.symm.trans (by simp [Node.form, hs, kind] : n.form = some (.list j.val)))
      obtain ⟨holds, hm⟩ := kept
      subst hm
      have size : d.size = e.size := by rw [same]
      have align : d.align = e.align := by rw [same]
      have height : d.height = e.height := by rw [same]
      have pointer := pointer_agree M holds hx hy (by rw [kind]; decide) (align ▸ align_pow wf he values)
        (size ▸ size_lt wf he) (off := p.src) (by rw [← parts.1]; exact within) p.dst
      rw [size, align] at pointer
      rw [checkPart, check_list data hf he, bind_assoc, region_bind]
      refine (Upto.agree pointer).bind (by raises) ?_
      rintro a _ used' v' ⟨⟨_, _⟩, rfl, -, ⟨ptr, len, rfl, rfl, rfl, inside⟩, kept⟩
      goes_on
      refine .of_eq (bind_of_eq (a := true) checks_eq) ?_
      rw [ite_eq_left rfl, ← hl]
      refine deep_upto hy (map := false) (e := e) height (by omega) (fun _ => ⟨ptr, rfl, rfl⟩) fun deep => ?_
      simp only [check_data wf he hd]
      rw [← size]
      exact elems_upto (p := ⟨ty, ptr, ptr, level⟩) wf kept hn' (by rw [same]; exact values) dbase ey hy small (by dsimp only; rw [size]; exact inside)
        (by dsimp only; rw [height]; exact deep) rfl (by dsimp only; omega)
    · rw [ite_eq_left (show c > 0#u32 by show 0 < c.val; omega)]
      cases Option.some.inj (hf.symm.trans (by simp [Node.form, hs, kind, fixed] : n.form = some (.array j.val len)))
      obtain ⟨-, e', part', hsize, height, -⟩ := parts
      cases part.symm.trans part'
      rw [checkPart, check_array data hf he, ← hl, ← hc]
      simp only [check_data wf he hd]
      rw [show e.size = d.size by rw [same]]
      exact elems_upto (p := { p with ty, level }) wf kept hn' (by rw [same]; exact values) dbase ey hy small
        (by dsimp only; rw [hc, show d.size = e.size by rw [same], ← hsize]; exact within)
        (fun _ => by dsimp only; rw [show d.height = e.height by rw [same]]; omega) hp.same (by dsimp only; omega)
  · have hk : k = .Map := by rw [kind] at hk; cases k <;> first | rfl | cases hk
    subst hk
    refine .of_eq (bind_of_eq (a := true) (by simp [NodeKind.Insts.CoreCmpPartialEqNodeKind.eq])) (.of_eq (bind_of_eq et) (.of_eq (bind_of_eq ey) (.of_eq (bind_of_eq el) ?_)))
    rw [ite_eq_left rfl]
    cases Option.some.inj (hf.symm.trans (by simp [Node.form, hs, kind] : n.form = some (.map j.val)))
    obtain ⟨e', k, f, nk, nv, part', entry⟩ := map_entry wf parts
    cases part.symm.trans part'
    obtain ⟨cs, es⟩ := entry.shape
    have self := (Schemas.data_self (left := 257) he (by rw [es]; exact nofun)).symm.trans hd
    simp only [Option.some.injEq, Prod.mk.injEq] at self
    obtain ⟨ht, rfl⟩ := self
    obtain ⟨holds, hm⟩ := kept
    subst hm
    have pointer := pointer_agree M holds hx hy (by rw [kind]; decide) (align_pow wf he values)
      (size_lt wf he) (off := p.src) (by rw [← parts.1]; exact within) p.dst
    rw [checkPart, check_map wf data hf he es entry.key.1 entry.key.2 entry.value.1, bind_assoc, region_bind]
    refine (Upto.agree pointer).bind (by raises) ?_
    rintro a _ used' v' ⟨⟨_, _⟩, rfl, -, ⟨ptr, len, rfl, rfl, rfl, inside⟩, kept⟩
    goes_on
    refine .of_eq (bind_of_eq (a := true) checks_eq) ?_
    rw [ite_eq_left rfl, ← hl]
    have place : (tyOf p.ty).place = ty.place.val := congrArg Spec.Ty.place ht
    refine deep_upto hy (map := true) (e := nv) entry.height (by omega) (fun pos => first_eq hy (fun _ => es) ?_) fun deep => ?_
    · have := Nat.mul_le_mul_right e.size pos
      have := entry.inside.2
      omega
    rw [place] at entry ⊢
    exact entries_upto (p := ⟨ty, ptr, ptr, level⟩) kept hn' entry hy inside deep rfl (by dsimp only; omega)

end laze
