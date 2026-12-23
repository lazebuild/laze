import Proofs.Gets
import Proofs.Steps

/-! How the validator goes on with the entries of a map. -/

open Aeneas Aeneas.Std Result

namespace laze
open node (LayoutNode)
open view.valid (ValidateError Validator)
open view.walk (Part Frame Opened)
open formats.layout (NodeKind)
open Spec (Schemas Node)

variable {S : Type} {I : view.valid.Claimed S} {M : Lawful I} {list : Slice linked.Linked} {l : Schemas} {m : Slice U8}
  {v : Validator S} {used : Spec.Regions} {K : Spec.Read Unit}

/-- The bytes of a key are good once it is checked. -/
theorem key_ok (wf : l.WellFormed) {t : Spec.Ty} {n : Node} (node : l.node t = some n) (key : n.kind.isKey) {off level : Nat}
    {used' : Spec.Regions} {u : Unit} (h : Spec.check l (mem m) t off level used = some (.ok (u, used'))) (within : off + n.size ≤ m.length) :
    KeyOk (mem m) n.kind off := by
  obtain ⟨t', d, hd, -⟩ := wf.data node
  obtain ⟨hn, base, eq, data⟩ := data_same wf node hd
  have size := (key_height wf node key).2
  have dk : d.kind = n.kind := by rw [eq]
  have leaf := (key_leaf (wf.build hn) base (by rw [dk]; exact key)).1
  rw [check_data wf node hd] at h
  by_cases text : n.kind = .string
  · rw [text, ite_eq_left rfl] at size
    rw [check_text data leaf (.inl (dk.trans text))] at h
    rw [text]
    obtain ⟨_, hr, -⟩ := Gets.bind ⟨_, _, h⟩
    exact ⟨by show off + 8 ≤ m.length; omega, by simpa using hr.items.2⟩
  · rw [ite_eq_right text] at size
    obtain ⟨form, hf, parts⟩ := Node.parts (wf.build hn) base (by rw [dk]; revert key; cases n.kind <;> decide)
    rw [check_leaf data (.inl leaf) ⟨by rw [dk]; exact text, by rw [dk]; intro h; rw [h] at key; cases key⟩ hf parts] at h
    unfold laze.leaf at h
    rw [dk] at h
    cases hk : n.kind <;> rw [hk] at key h size <;> cases key
    all_goals try exact ⟨rfl, by rw [← size]; exact within⟩
    · refine ⟨by rw [size] at within; exact within, ?_⟩
      dsimp only at h
      split at h
      · cases h
      · omega
    · exact absurd hk text

/-- A key is visited as the spec checks it. -/
theorem key_agree (h : IsSchemas list l) (wf : l.WellFormed) (kept : Kept M m used v) {ty : linked.Ty} {n : Node}
    (node : l.node (tyOf ty) = some n) (key : n.kind.isKey) {x : LayoutNode} (hx : Shows x n) {src : U32}
    (within : src.val + n.size ≤ m.length) (level : Nat) :
    Agree (view.walk.key (Visit I) v x src src) (Spec.check l (mem m) (tyOf ty) src.val level) used
      fun _ _ used' v' => Kept M m used' v' ∧ KeyOk (mem m) n.kind src.val := by
  refine Agree.mono (post := fun _ _ used' v' => Kept M m used' v') ?_ fun _ _ _ _ e kept => ⟨kept, key_ok wf node key e within⟩
  obtain ⟨t', d, hd, -⟩ := wf.data node
  obtain ⟨hn, base, eq, -⟩ := data_same wf node hd
  obtain ⟨ty', -, rfl⟩ := h.data hd
  obtain ⟨y, -, hy⟩ := h.node hn
  obtain ⟨k, ek, hk⟩ := hx.kind
  have dk : d.kind = n.kind := by rw [eq]
  have leaf := (key_leaf (wf.build hn) base (by rw [dk]; exact key)).1
  have visit := visit_agree (I := I) wf hn (by rw [dk]; revert key; cases n.kind <;> decide) (.inl leaf) hy (hk.trans dk.symm) kept
    (src := src) (by rw [show d.size = n.size by rw [eq]]; exact within) level src
  rw [← check_data wf node hd] at visit
  have plain (p : n.plain = true) : Agree (ok (.Ok (), v)) (Spec.check l (mem m) (tyOf ty) src.val level) used
      fun _ _ used' v' => Kept M m used' v' := by rw [wf.plain node p]; exact .ok kept
  rw [view.walk.key, ek, bind_ok]
  rw [← hk] at key
  cases k <;> cases key
  all_goals first
    | exact visit
    | (show Agree (Std.bind (Visit I).CHECKS _) _ _ _
       rw [checks_eq, bind_ok, ite_eq_left rfl, hx.plain, bind_ok]
       by_cases p : n.plain = true
       · rw [ite_eq_left p]; exact plain p
       · rw [ite_eq_right p]; exact visit)

end laze
