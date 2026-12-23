import Laze.Funs
import Spec.Value

/-! What it means that a step of the validator does what a read of the spec does. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.valid (ValidateError Validator)

/-- The spec's name of a code. `BadHeader` is of a file, and not of a value. -/
def code : view.valid.Code → Option Spec.Code
  | .OutOfBounds => some .outOfBounds
  | .Misaligned => some .misaligned
  | .Overlap => some .overlap
  | .TooLarge => some .tooLarge
  | .BadUtf8 => some .badUtf8
  | .BadBool => some .badBool
  | .BadChar => some .badChar
  | .BadDiscriminant => some .badDiscriminant
  | .BadFlags => some .badFlags
  | .NullBox => some .nullBox
  | .UnsortedMap => some .unsortedMap
  | .DepthLimit => some .depthLimit
  | .BadHeader => none

/-- The error is the one of the spec, unless the work arena is full, which says nothing of the
value. -/
def Fails (c : Spec.Code × Nat) : ValidateError → Prop
  | .Invalid e => code e.code = some c.1 ∧ e.offset.val = c.2
  | .Arena => True

variable {S : Type} {α β γ δ : Type} {used : Spec.Regions}

/-- `y` is the answer `r` of the spec: the same error, or results of which `post` holds. -/
def Gives (post : α → β → Spec.Regions → Validator S → Prop) :
    Except (Spec.Code × Nat) (β × Spec.Regions) → core.result.Result α ValidateError × Validator S → Prop
  | .error c, (.Err e, _) => Fails c e
  | .error _, (.Ok _, _) => False
  | .ok _, (.Err e, _) => e = .Arena
  | .ok (b, used'), (.Ok a, v) => post a b used' v

/-- `x` gives what `s` gives from the regions `used`. Nothing is claimed if the list of schemas is not
well formed, so that `s` gives nothing. -/
def Agree (x : Result (core.result.Result α ValidateError × Validator S)) (s : Spec.Read β) (used : Spec.Regions)
    (post : α → β → Spec.Regions → Validator S → Prop) : Prop :=
  ∀ r, s used = some r → x ⦃ Gives post r ⦄

variable {x y : Result (core.result.Result α ValidateError × Validator S)} {s t : Spec.Read β}
  {post : α → β → Spec.Regions → Validator S → Prop} {v : Validator S}

theorem bind_eq (s : Spec.Read β) (f : β → Spec.Read δ) (used : Spec.Regions) :
    (s >>= f) used = match s used with
      | none => none
      | some (.error e) => some (.error e)
      | some (.ok (b, used')) => f b used' := by
  show (s used).bind _ = _
  rcases s used with _ | (_ | ⟨_, _⟩) <;> rfl

/-- A step that fails. -/
theorem err_eq (c : view.valid.Code) (off : U32) :
    (do let r ← view.valid.err α c off; Result.ok (r, v)) = Result.ok (.Err (.Invalid ⟨c, off⟩), v) := by
  rw [view.valid.err, bind_ok]

namespace Agree

theorem ok {a : α} {b : β} (h : post a b used v) : Agree (ok (.Ok a, v)) (pure b) used post := by
  intro r e; cases e; exact (WP.spec_ok _).2 h

theorem err {c : view.valid.Code} {off : U32} {c' : Spec.Code} {off' : Nat} (h : code c = some c')
    (ho : off.val = off') : Agree (Result.ok (.Err (.Invalid ⟨c, off⟩), v)) (Spec.fail c' off') used post := by
  intro r e; cases e; exact (WP.spec_ok _).2 ⟨h, ho⟩

theorem given {o : Option γ} {f : γ → Spec.Read β} (h : ∀ c, o = some c → Agree x (f c) used post) :
    Agree x (Spec.given o >>= f) used post := by
  cases o with
  | none => intro r e; cases e
  | some c => exact h c rfl

theorem mono {post' : α → β → Spec.Regions → Validator S → Prop} (h : Agree x s used post)
    (hp : ∀ a b used' v', s used = some (.ok (b, used')) → post a b used' v' → post' a b used' v') :
    Agree x s used post' := by
  intro r e
  refine WP.spec_mono (h r e) fun ⟨r', v'⟩ hr => ?_
  rcases r with c | ⟨b, used'⟩ <;> cases r'
  · exact hr
  · exact hr
  · exact hp _ _ _ _ e hr
  · exact hr

theorem ite {c c' : Prop} [Decidable c] [Decidable c'] (hc : c ↔ c') (hx : c → Agree x s used post)
    (hy : ¬c → Agree y t used post) : Agree (if c then x else y) (if c' then s else t) used post := by
  by_cases h : c
  · rw [ite_eq_left h, ite_eq_left (hc.1 h)]; exact hx h
  · rw [ite_eq_right h, ite_eq_right (mt hc.2 h)]; exact hy h

/-- The `?` operator: `f` returns an error as it is. -/
theorem bind {f : core.result.Result α ValidateError × Validator S → Result (core.result.Result γ ValidateError × Validator S)}
    {g : β → Spec.Read δ} {post' : γ → δ → Spec.Regions → Validator S → Prop} (h : Agree x s used post)
    (he : ∀ e v', f (.Err e, v') = Result.ok (.Err e, v'))
    (hk : ∀ a b used' v', s used = some (.ok (b, used')) → post a b used' v' → Agree (f (.Ok a, v')) (g b) used' post') :
    Agree (Std.bind x f) (s >>= g) used post' := by
  intro r e
  rw [bind_eq] at e
  cases hs : s used with
  | none => rw [hs] at e; cases e
  | some r₁ =>
    refine WP.spec_bind (h _ hs) fun ⟨r', v'⟩ hr => ?_
    rw [hs] at e
    cases r' with
    | Ok a =>
      rcases r₁ with c | ⟨b, used'⟩
      · cases hr
      · exact hk _ _ _ _ hs hr _ e
    | Err a =>
      rw [he, WP.spec_ok]
      rcases r₁ with c | ⟨b, used'⟩
      · cases e; exact hr
      · rw [show a = .Arena from hr]
        cases r <;> trivial

end Agree

/-- An error goes through the `?` operator. -/
macro "raise" : tactic => `(tactic| (
  intro _ _
  show Std.bind (Result.ok (core.ops.control_flow.ControlFlow.Break _)) _ = _
  rw [bind_ok]
  show Std.bind (Std.bind (Result.ok _) _) _ = _
  rw [bind_ok, bind_ok]
  rfl))

/-- A value goes on after the `?` operator. -/
macro "go_on" : tactic => `(tactic| (
  show Agree (Std.bind (Result.ok (core.ops.control_flow.ControlFlow.Continue _)) _) _ _ _
  rw [bind_ok]))

end laze
