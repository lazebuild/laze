import Proofs.Elem
import Proofs.Run

/-! A walk of a value checks what the spec does. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.valid (ValidateError Validator)
open view.walk (Part Frame)
open Spec (Schemas Node)

variable {S : Type} {I : view.valid.Claimed S} {M : Lawful I} {l : Schemas} {m : Slice U8} {v : Validator S} {used : Spec.Regions}

/-- The node of a type. -/
theorem type_node {ty : linked.Type} (h : IsSchemas ty.schemas l) {n : Node} (node : l.node (tyOf ⟨ty.schema, ty.index⟩) = some n) :
    ∃ x, linked.Type.layout_node ty = ok x ∧ Shows x n := h.node node

/-- What a read checks does not depend on what it gives. -/
theorem agree_drop {α β : Type} {x : Result (core.result.Result α ValidateError × Validator S)} {s : Spec.Read β}
    {P : Spec.Regions → Validator S → Prop} (h : Agree x (Spec.drop s) used fun _ _ used' v => P used' v) :
    Agree x s used fun _ _ used' v => P used' v := by
  intro r e
  have e' : Spec.drop s used = _ := bind_eq s (fun _ => pure ()) used
  rw [e] at e'
  rcases r with c | ⟨b, used'⟩
  · exact WP.spec_mono (h _ e') fun ⟨r', v⟩ hr => by cases r' <;> exact hr
  · exact WP.spec_mono (h _ e') fun ⟨r', v⟩ hr => by cases r' <;> exact hr

/-- A walk checks what the spec does of the value at `off`. -/
theorem walk_agree {ty : linked.Type} (h : IsSchemas ty.schemas l) (wf : l.WellFormed) (small : m.length ≤ U32.max) (kept : Kept M m used v)
    {n : Node} (node : l.node (tyOf ⟨ty.schema, ty.index⟩) = some n) (values : n.kind.hasValues) {off : U32} (within : off.val + n.size ≤ m.length) :
    Agree (view.walk.walk (Visit I) v ty off off)
      (do Spec.deep n off.val 0; Spec.value l (mem m) (tyOf ⟨ty.schema, ty.index⟩) off.val 0) used fun _ _ used' v => Kept M m used' v := by
  let part : Part := ⟨⟨ty.schema, ty.index⟩, off, off, 0#u32⟩
  refine agree_drop (Upto.done ?_)
  rw [show Spec.drop _ = (do Spec.deep n off.val 0; checkPart l m part; pure ()) by simp [Spec.drop, checkPart, Spec.check, part], deep_bind]
  obtain ⟨w, e, hw⟩ := type_node h node
  obtain ⟨y, ey, hy⟩ := hw.height
  have hc : y > 64#u32 ↔ Spec.maxLevel < 0 + n.height := by
    show 64 < y.val ↔ 64 < 0 + n.height
    rw [hy, Nat.zero_add]
  rw [view.walk.walk, checks_eq, bind_ok, ite_eq_left rfl, e, bind_ok, ey, bind_ok, view.MAX_DEPTH]
  by_cases deep : y > 64#u32
  · rw [ite_eq_left deep, ite_eq_left (hc.1 deep)]
    show Upto (Std.bind (ok (ValidateError.Invalid ⟨.DepthLimit, off⟩, v)) _) _ _ _
    rw [bind_ok]; exact .err rfl rfl
  · rw [ite_eq_right deep, ite_eq_right (mt hc.2 deep), linked.Type.ty, bind_ok]
    have low : ¬ 64 < 0 + n.height := mt hc.2 deep
    have isPart : IsPart l m part n := ⟨node, values, within, by show 0 + n.height ≤ 64; omega, rfl⟩
    refine (open_upto h wf small kept isPart (Nat.lt_succ_self _) (Nat.zero_le _)).bind (by raises) ?_
    rintro (_ | f) s' used' v' ⟨kept, h'⟩ <;> goes_on
    · exact .ok ⟨h', kept⟩
    · obtain ⟨R, frame, level, rfl⟩ := h'
      exact runs (gs := []) h wf small f frame ⟨rfl, fun _ hi => absurd hi (Nat.not_lt_zero _)⟩ level rfl kept

end laze
