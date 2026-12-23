import Proofs.Agree

/-! What it means that a step of the walk does the first part of the spec's work. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.valid (ValidateError Validator)

variable {S W W' α β γ : Type}

/-- `x` does the work of `s` up to a point: it fails as `s` does, or some work is left, which gives the
answer that `s` gives. Of the work left, `post` holds. -/
def Upto (x : Result (core.result.Result α ValidateError × W)) (s : Spec.Read Unit) (used : Spec.Regions)
    (post : α → Spec.Read Unit → Spec.Regions → W → Prop) : Prop :=
  ∀ r, s used = some r → x ⦃ fun out => match out with
    | (.Err e, _) => e = .Arena ∨ ∃ c, r = .error c ∧ Fails c e
    | (.Ok a, w) => ∃ s' used', s' used' = some r ∧ post a s' used' w ⦄

variable {x : Result (core.result.Result α ValidateError × W)} {s : Spec.Read Unit} {used : Spec.Regions}
  {post : α → Spec.Read Unit → Spec.Regions → W → Prop}

namespace Upto

theorem ok {a : α} {w : W} (h : post a s used w) : Upto (ok (.Ok a, w)) s used post :=
  fun _ e => (WP.spec_ok _).2 ⟨s, used, e, h⟩

theorem err {c : view.valid.Code} {off : U32} {w : W} {c' : Spec.Code} {off' : Nat} {f : β → Spec.Read Unit} (h : code c = some c')
    (ho : off.val = off') : Upto (Result.ok (.Err (.Invalid ⟨c, off⟩), w)) (Spec.fail c' off' >>= f) used post := by
  intro r e; cases e; exact (WP.spec_ok _).2 (.inr ⟨_, rfl, h, ho⟩)

theorem mono {post' : α → Spec.Read Unit → Spec.Regions → W → Prop} (h : Upto x s used post)
    (hp : ∀ a s' used' w, post a s' used' w → post' a s' used' w) : Upto x s used post' := by
  intro r e
  refine WP.spec_mono (h r e) fun ⟨r', w⟩ hr => ?_
  cases r' with
  | Err => exact hr
  | Ok a => obtain ⟨s', used', e, hr⟩ := hr; exact ⟨s', used', e, hp _ _ _ _ hr⟩

theorem of_eq {y : Result (core.result.Result α ValidateError × W)} (e : x = y) (h : Upto y s used post) : Upto x s used post := e ▸ h

/-- A step that does a read of the spec leaves what comes after the read. -/
theorem agree {y : Result (core.result.Result α ValidateError × Validator S)} {t : Spec.Read β} {f : β → Spec.Read Unit}
    {post : α → β → Spec.Regions → Validator S → Prop} (h : Agree y t used post) :
    Upto y (t >>= f) used fun a s' used' v => ∃ b, s' = f b ∧ t used = some (.ok (b, used')) ∧ post a b used' v := by
  intro r e
  rw [bind_eq] at e
  cases ht : t used with
  | none => rw [ht] at e; cases e
  | some r₁ =>
    rw [ht] at e
    refine WP.spec_mono (h _ ht) fun ⟨r', v⟩ hr => ?_
    rcases r₁ with c | ⟨b, used'⟩ <;> cases r'
    · exact hr.elim
    · cases e; exact .inr ⟨c, rfl, hr⟩
    · exact ⟨f b, used', e, b, rfl, rfl, hr⟩
    · exact .inl hr

/-- The `?` operator: `f` returns an error as it is. -/
theorem bind {f : core.result.Result α ValidateError × W → Result (core.result.Result γ ValidateError × W')}
    {post' : γ → Spec.Read Unit → Spec.Regions → W' → Prop} (h : Upto x s used post)
    (he : ∀ e w, ∃ w', f (.Err e, w) = Result.ok (.Err e, w'))
    (hk : ∀ a s' used' w, post a s' used' w → Upto (f (.Ok a, w)) s' used' post') : Upto (Std.bind x f) s used post' := by
  intro r e
  refine WP.spec_bind (h r e) fun ⟨r', w⟩ hr => ?_
  cases r' with
  | Err e =>
    obtain ⟨w', he⟩ := he e w
    rw [he, WP.spec_ok]; exact hr
  | Ok a => obtain ⟨s', used', e, hr⟩ := hr; exact hk _ _ _ _ hr r e

/-- If no work is left, `x` gives what `s` gives. -/
theorem done {x : Result (core.result.Result α ValidateError × Validator S)} {P : Spec.Regions → Validator S → Prop}
    (h : Upto x s used fun _ s' used' v => s' = pure () ∧ P used' v) : Agree x s used fun _ _ used' v => P used' v := by
  intro r e
  refine WP.spec_mono (h r e) fun ⟨r', v⟩ hr => ?_
  cases r' with
  | Err e =>
    rcases hr with rfl | ⟨c, rfl, hr⟩
    · rcases r with c | ⟨b, used'⟩ <;> trivial
    · exact hr
  | Ok a => obtain ⟨_, used', e, rfl, hr⟩ := hr; cases e; exact hr

end Upto

/-- An error goes through the `?` operator. -/
macro "raises" : tactic => `(tactic| (
  intro _ _
  apply Exists.intro
  show Std.bind (Result.ok (core.ops.control_flow.ControlFlow.Break _)) _ = _
  rw [bind_ok]
  show Std.bind (Std.bind (Result.ok _) _) _ = _
  rw [bind_ok, bind_ok]
  rfl))

/-- An error in the body of a loop ends the loop. -/
macro "breaks" : tactic => `(tactic| (
  intro _ _
  apply Exists.intro
  show Std.bind (Std.bind (Result.ok (core.ops.control_flow.ControlFlow.Break _)) _) _ = _
  rw [bind_ok]
  show Std.bind (Std.bind (Std.bind (Result.ok _) _) _) _ = _
  rw [bind_ok, bind_ok, bind_ok]
  rfl))

/-- A value goes on after the `?` operator. -/
macro "goes_on" : tactic => `(tactic| (
  show Upto (Std.bind (Result.ok (core.ops.control_flow.ControlFlow.Continue _)) _) _ _ _
  rw [bind_ok]))

/-- A value goes on in the body of a loop. -/
macro "continues" : tactic => `(tactic| (
  show Upto (Std.bind (Std.bind (Result.ok (core.ops.control_flow.ControlFlow.Continue _)) _) _) _ _ _
  rw [bind_ok]))

end laze
