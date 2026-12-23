import Spec.Value

/-! The regions of a valid value are in the arena, after the reserved bytes, and share no byte. -/

namespace Spec
open Lean.Order

def Apart (m : Mem) (s : Regions) : Prop :=
  (∀ r ∈ s, reserved ≤ r.1 ∧ r.1 + r.2 ≤ m.size) ∧
  s.Pairwise fun a b => a.1 + a.2 ≤ b.1 ∨ b.1 + b.2 ≤ a.1

/-- `x` leaves regions apart. -/
def Keeps (m : Mem) (x : Read α) : Prop :=
  ∀ s a s', Apart m s → x s = some (.ok (a, s')) → Apart m s'

variable {m : Mem}

theorem Keeps.pure (a : α) : Keeps m (pure a) := by
  intro s b s' h e; cases e; exact h

theorem Keeps.fail (c o) : Keeps m (fail c o : Read α) := by
  intro s b s' h e; cases e

theorem Keeps.given (a : Option α) : Keeps m (given a) := by
  intro s b s' h e; cases a <;> cases e; exact h

theorem Keeps.bind {x : Read α} {f : α → Read β} (hx : Keeps m x) (hf : ∀ a, Keeps m (f a)) :
    Keeps m (x >>= f) := by
  intro s b s' h e
  have e : (match x s with
    | some (.ok (a, s)) => f a s
    | some (.error e) => some (.error e)
    | none => none) = some (.ok (b, s')) := by
    rw [← e]; show _ = (x s).bind _; rcases x s with _ | (_ | ⟨_, _⟩) <;> rfl
  split at e
  · exact hf _ _ _ _ (hx _ _ _ h ‹_›) e
  · cases e
  · cases e

theorem Keeps.mapM {f : α → Read β} (hf : ∀ a, Keeps m (f a)) (xs : List α) : Keeps m (xs.mapM f) := by
  induction xs with
  | nil => rw [List.mapM_nil]; exact .pure _
  | cons x xs ih => rw [List.mapM_cons]; exact .bind (hf x) fun _ => .bind ih fun _ => .pure _

theorem Keeps.foldlM {f : β → α → Read β} (hf : ∀ b a, Keeps m (f b a)) (xs : List α) (b : β) :
    Keeps m (xs.foldlM f b) := by
  induction xs generalizing b with
  | nil => exact .pure _
  | cons x xs ih => rw [List.foldlM_cons]; exact .bind (hf b x) ih

theorem Keeps.region (off n align : Nat) : Keeps m (region m off n align) := by
  intro s a s' h e
  unfold Spec.region at e
  split at e; · cases e
  split at e; · cases e
  split at e; · cases e; exact h
  split at e; · cases e
  rename_i inside some_ alone
  cases e
  have alone r (hr : r ∈ (0, reserved) :: s) : ¬shares (off, n) r := fun c => alone (List.any_eq_true.2 ⟨r, hr, decide_eq_true c⟩)
  refine ⟨?_, .cons ?_ h.2⟩
  · intro r hr
    rcases List.mem_cons.1 hr with rfl | hr
    · have := alone _ (List.mem_cons_self ..)
      simp only [shares, reserved] at this ⊢; omega
    · exact h.1 r hr
  · intro r hr
    have := alone r (List.mem_cons_of_mem _ hr)
    simp only [shares] at this; omega

theorem Keeps.ite {c : Prop} [Decidable c] {x y : Read α} (hx : Keeps m x) (hy : Keeps m y) :
    Keeps m (if c then x else y) := by split <;> assumption

theorem Keeps.admissible : admissible fun f : Ty → Nat → Nat → Read Value => ∀ t off level, Keeps m (f t off level) := by
  refine admissible_pi_apply _ fun t => admissible_pi_apply _ fun off => admissible_pi_apply _ fun level => ?_
  refine admissible_pi_apply (β := fun _ => Option (Except (Code × Nat) (Value × Regions)))
    (fun s r => ∀ a s', Apart m s → r = some (.ok (a, s')) → Apart m s') fun s => ?_
  exact admissible_flatOrder _ nofun

/-- Splits a read into its steps. -/
macro "keeps" : tactic => `(tactic| repeat' first
  | with_reducible first
    | exact .pure _
    | exact .fail _ _
    | exact .given _
    | exact .region ..
    | exact ‹∀ _ _ _, Keeps _ _› _ _ _
    | exact ‹∀ _ _, Keeps _ _› _ _
    | exact ‹∀ _, Keeps _ _› _
    | refine .mapM (fun _ => ?_) _
    | refine .foldlM (fun _ _ => ?_) _ _
    | refine .bind ?_ (fun _ => ?_)
    | refine .ite ?_ ?_
  | dsimp only
  | split)

theorem Keeps.items (off size align : Nat) : Keeps m (items m off size align) := by
  unfold Spec.items; keeps

theorem Keeps.deep (n : Node) (off level : Nat) : Keeps m (deep n off level) := by
  unfold Spec.deep; keeps

theorem Keeps.value (l : Schemas) (t : Ty) (off level : Nat) : Keeps m (value l m t off level) := by
  refine value.fixpoint_induct l m (fun f => ∀ t off level, Keeps m (f t off level)) .admissible ?_ t off level
  intro f ih t off level
  have items := @Keeps.items m
  have deep := @Keeps.deep m
  have ih t off level : Keeps m (f t off level) := ih t off level
  keeps

theorem Keeps.arena (l : Schemas) (t : Ty) (off : Nat) : Keeps m (arena l m t off) := by
  have deep := @Keeps.deep m
  have value := Keeps.value (m := m) l
  unfold Spec.arena
  keeps

/-- The regions of a valid value are in the arena, after the reserved bytes, and share no byte. -/
theorem apart {l : Schemas} {t : Ty} {off : Nat} {v : Value} {used : Regions}
    (h : validate l m t off = some (.ok (v, used))) : Apart m used :=
  Keeps.arena l t off [] _ _ ⟨nofun, .nil⟩ h

end Spec
