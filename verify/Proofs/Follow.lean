import Proofs.Many

/-! How the validator opens a part: it follows the parts that lead to one part, up to a frame. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.valid (ValidateError Validator)
open view.walk (Part Frame Opened)
open formats.layout (NodeKind)
open Spec (Schemas Node)

variable {S : Type} {I : view.valid.Claimed S} (M : Lawful I) (list : Slice linked.Linked) (l : Schemas) (m : Slice U8)
  {v : Validator S} {used : Spec.Regions} {N : Nat} {K : Spec.Read Unit}

/-- What is left after a part is followed: `K`, and before it the part or the frame that it leads to. -/
def Follows (N level : Nat) (K : Spec.Read Unit) : Opened → Spec.Read Unit → Spec.Regions → Validator S → Prop
  | .Part q => Next M l m N level K (some q)
  | .Frame f => Framed M list l m level K (some f)
  | .None => fun s used v => Kept M m used v ∧ s = K

variable {M list l m}

theorem follow_upto (h : IsSchemas list l) (wf : l.WellFormed) (small : m.length ≤ U32.max) (kept : Kept M m used v) {p : Part} {n : Node}
    (hp : IsPart l m p n) (hN : bound m used n ≤ N) :
    Upto (view.walk.follow Layouts (Visit I) v list p) (do checkPart l m p; K) used (Follows M list l m N p.level.val K) := by
  obtain ⟨x, ex, hx⟩ := h.node hp.node
  obtain ⟨s, es, shape⟩ := hx.shape
  obtain ⟨k, ek, hk⟩ := hx.kind
  rw [view.walk.follow]
  refine .of_eq (bind_of_eq ex) (.of_eq (bind_of_eq es) ?_)
  cases hs : n.shape <;> rw [hs] at shape <;> cases s <;> try exact shape.elim
  · refine .of_eq (bind_of_eq ek) ?_
    have visit := visit_agree (I := I) wf hp.node hp.values (.inl hs) hx hk kept hp.within p.level.val p.dst
    cases k
    all_goals first
      | rw [show isText _ = true from rfl, ite_eq_left rfl] at visit
      | rw [show isText _ = false from rfl, ite_eq_right Bool.false_ne_true] at visit
    all_goals
      refine (Upto.agree visit).bind (by raises) ?_
      rintro _ _ used' v' ⟨_, rfl, -, kept⟩
      goes_on
      exact .ok ⟨kept, rfl⟩
  · have visit := visit_agree (I := I) wf hp.node hp.values (.inr ⟨_, hs⟩) hx hk kept hp.within p.level.val p.dst
    have text : isText k = false := by
      have base b : n.shape ≠ .base b := by rw [hs]; exact nofun
      have := shape_kind (wf.build hp.node) base hp.values
      cases k <;> first | rfl | (rw [← hk, hs] at this; cases this)
    rw [text, ite_eq_right Bool.false_ne_true] at visit
    refine .of_eq (bind_of_eq ek) ((Upto.agree visit).bind (by raises) ?_)
    rintro _ _ used' v' ⟨_, rfl, -, kept⟩
    goes_on
    exact .ok ⟨kept, rfl⟩
  · rename_i i len w
    refine .of_eq (bind_of_eq ek) ?_
    have base b : n.shape ≠ .base b := by rw [hs]; exact nofun
    have kinds := shape_kind (wf.build hp.node) base hp.values
    have many (kind : n.kind = .list ∨ n.kind = .map) := many_upto h wf small kept hp hx hs kind shape (K := K)
    cases k <;> rw [← hk, hs] at kinds <;> simp [kindOf] at kinds
    · refine (many (.inl hk.symm)).bind (by raises) ?_
      rintro (_ | f) s' used' v' h <;> goes_on <;> exact .of_eq (bind_ok _ _) (.ok h)
    · refine (option_upto h wf kept hp hk.symm small hN).bind (by raises) ?_
      rintro (_ | q) s' used' v' h <;> goes_on <;> exact .ok h
    · refine (many (.inr hk.symm)).bind (by raises) ?_
      rintro (_ | f) s' used' v' h <;> goes_on <;> exact .of_eq (bind_ok _ _) (.ok h)
    · refine (boxed_upto h wf kept hp hx hs hk.symm shape hN).bind (by raises) ?_
      rintro (_ | q) s' used' v' h <;> goes_on <;> exact .ok h
  · obtain ⟨o, eo, framed⟩ := record_framed kept hp.node ex hx es hs shape (n := 1#u32) (by show _ + 1 * _ ≤ _; rw [Nat.one_mul]; exact hp.within)
      hp.deep hp.same (Nat.le_refl _) (K := K)
    have check : checkPart l m p = records l (mem m) p.ty.place.val _ n.size (p.level.val + 1) 0 1 p.src.val :=
      (congrFun (record_check wf hp.node hs) p.src.val).trans (bind_pure_unit ..).symm
    refine .of_eq (bind_of_eq eo) ?_
    rw [check]
    cases o <;> exact .of_eq (bind_ok _ _) (.ok framed)
  · refine (variant_upto h wf kept hp hx hs shape small hN).bind (by raises) ?_
    rintro (_ | q) s' used' v' h <;> goes_on <;> exact .ok h
  · obtain ⟨t', d, hd, -⟩ := wf.data hp.node
    obtain ⟨hn, base, same, -⟩ := data_same wf hp.node hd
    obtain ⟨ty, et, rfl⟩ := h.data hd
    have size : d.size = n.size := by rw [same]
    refine .of_eq (bind_of_eq et) (.ok ⟨kept, ⟨d, ⟨hn, by rw [same]; exact hp.values, by rw [size]; exact hp.within,
      by rw [show d.height = n.height by rw [same]]; exact hp.deep, hp.same⟩, Nat.lt_of_lt_of_le ?_ hN⟩, Nat.le_refl _, ?_⟩)
    · unfold bound; rw [hs, size]
      split
      · exact absurd ‹_› (base _)
      · exact Nat.lt_succ_self _
    · rw [checkPart, checkPart, check_data wf hp.node hd]

/-- A part is opened: what is checked at once is as in the spec, and the rest is in a frame. -/
theorem open_upto (h : IsSchemas list l) (wf : l.WellFormed) (small : m.length ≤ U32.max) {level : Nat} :
    {N : Nat} → {v : Validator S} → {used : Spec.Regions} → Kept M m used v → {p : Part} → {n : Node} → IsPart l m p n →
      bound m used n < N → level ≤ p.level.val →
      Upto (view.walk.open Layouts (Visit I) v list p) (do checkPart l m p; K) used (Framed M list l m level K)
  | 0, _, _, _, _, _, _, hN, _ => absurd hN (Nat.not_lt_zero _)
  | N + 1, v, used, kept, p, n, hp, hN, hl => by
    rw [view.walk.open, view.walk.open_loop, loop]
    show Upto (Std.bind (Std.bind (view.walk.follow Layouts (Visit I) v list p) _) _) _ _ _
    rw [Std.bind_assoc]
    refine (follow_upto h wf small kept hp (Nat.le_refl _)).bind (by breaks) ?_
    rintro (q | f | _) s' used' v' h'
    · continues
      obtain ⟨kept', ⟨n', hp', hN'⟩, hl', rfl⟩ := h'
      exact .of_eq (bind_ok _ _) (open_upto h wf small kept' hp' (by omega) (Nat.le_trans hl hl'))
    · continues
      exact .of_eq (bind_ok _ _) (.ok ⟨h'.1, h'.2.imp fun _ h => ⟨h.1, by omega, h.2.2⟩⟩)
    · continues
      exact .of_eq (bind_ok _ _) (.ok h')

end laze
