import Proofs.Map
import Proofs.Stack

/-! The main loop of a walk checks what the spec does. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.valid (ValidateError Validator)
open view.walk (Part Frame Opened Stack)
open Spec (Schemas Node)

variable {S : Type} {I : view.valid.Claimed S} (M : Lawful I) (list : Slice linked.Linked) (l : Schemas) (m : Slice U8)

/-- No work is left. -/
def Ended (_ : Unit) (s : Spec.Read Unit) (used : Spec.Regions) (v : Validator S) : Prop := s = pure () ∧ Kept M m used v

/-- The walk does `K` when it goes back to the frames `gs`. -/
def Returns (K : Spec.Read Unit) : List Frame → Prop
  | [] => K = pure ()
  | g :: gs => ∀ stack v used, Stacks stack gs → Kept M m used v →
      Upto (view.walk.run_loop Layouts (Visit I) v list g stack) K used (Ended M m)

variable {M list l m} {v : Validator S} {used : Spec.Regions} {K R : Spec.Read Unit}

theorem IsFrame.level_le (wf : l.WellFormed) {f : Frame} (h : IsFrame list l m f R) : f.level.val ≤ 64 := by
  cases h with
  | fields _ node shape _ _ _ _ _ deep =>
    have := record_height wf node shape
    omega
  | elems _ _ _ _ deep => omega
  | entries _ _ _ _ _ _ deep => omega

/-- Nothing is left of a frame without records, elements or entries. -/
theorem IsFrame.none {f : Frame} (h : IsFrame list l m f R) (zero : f.left.val = 0) : R = pure () := by
  cases h with
  | fields => rw [zero]; rfl
  | elems _ _ _ _ _ _ left => omega
  | entries => rw [zero]; rfl

abbrev State (S : Type) := ControlFlow (Validator S × Frame × Stack) (core.result.Result Unit ValidateError × Validator S)

variable {G : State S → Result (core.result.Result Unit ValidateError × Validator S)}

/-- After the frame `f`, where the stack has the frames `gs`. -/
theorem closed_upto (done : ∀ x, G (.done x) = ok x)
    (cont : ∀ x, G (.cont x) = view.walk.run_loop Layouts (Visit I) x.1 list x.2.1 x.2.2) {f : Frame} {gs : List Frame} {stack : Stack}
    (held : Stacks stack gs) (kept : Kept M m used v) (returns : Returns M list m K gs) (zero : f.left.val = 0 → R = pure ())
    (next : f.left.val ≠ 0 → Upto (view.walk.run_loop Layouts (Visit I) v list f stack) (do R; K) used (Ended M m)) :
    Upto (Std.bind (do
      if f.left = 0#u32 then
        let (o, stack1) ← view.walk.Stack.pop stack
        match o with
        | none => ok (ControlFlow.done (core.result.Result.Ok (), v))
        | some g => ok (ControlFlow.cont (v, g, stack1))
      else ok (ControlFlow.cont (v, f, stack))) G) (do R; K) used (Ended M m) := by
  by_cases h : f.left.val = 0
  · rw [ite_eq_left (UScalar.eq_of_val_eq h), zero h, pure_bind]
    cases gs with
    | nil =>
      rw [held.pop_none, bind_ok]
      show Upto (Std.bind (ok _) _) _ _ _
      rw [bind_ok, done]
      exact .ok ⟨returns, kept⟩
    | cons g gs =>
      obtain ⟨stack', e, held⟩ := held.pop
      rw [e, bind_ok]
      show Upto (Std.bind (ok _) _) _ _ _
      rw [bind_ok, cont]
      exact returns stack' v used held kept
  · rw [ite_eq_right fun e => h (congrArg UScalar.val e), bind_ok, cont]
    exact next h

/-- The walk goes on with the frame `f` as the spec does. -/
def Runs (M : Lawful I) (list : Slice linked.Linked) (l : Schemas) (m : Slice U8) (f : Frame) : Prop :=
  ∀ {R K v used gs stack}, IsFrame list l m f R → Stacks stack gs → gs.length < f.level.val → Returns M list m K gs → Kept M m used v →
    Upto (view.walk.run_loop Layouts (Visit I) v list f stack) (do R; K) used (Ended M m)

/-- A part of the frame `f` is opened. Its frame comes first, and then the rest of `f`, which is `g`. -/
theorem part_upto (h : IsSchemas list l) (wf : l.WellFormed) (small : m.length ≤ U32.max) (done : ∀ x, G (.done x) = ok x)
    (cont : ∀ x, G (.cont x) = view.walk.run_loop Layouts (Visit I) x.1 list x.2.1 x.2.2) {f g : Frame} {gs : List Frame} {stack : Stack}
    (deeper : ∀ g : Frame, f.level.val < g.level.val → Runs M list l m g) (later : ∀ g, After f g → Runs M list l m g)
    (held : Stacks stack gs) (len : gs.length < f.level.val) (hf : f.level.val ≤ 64) (returns : Returns M list m K gs) {p : Part} {s : Spec.Read Unit}
    (step : Stepped M list l m f K (some p) s used (v, g))
    {F : core.result.Result (Option Frame) ValidateError × Validator S → Result (State S)}
    (error : ∀ e v, F (.Err e, v) = ok (.done (.Err e, v)))
    (none : ∀ v, F (.Ok none, v) = if g.left = 0#u32 then Std.bind (view.walk.Stack.pop stack) fun (o, stack1) => match o with
        | none => ok (.done (.Ok (), v))
        | some g => ok (.cont (v, g, stack1))
      else ok (.cont (v, g, stack)))
    (some : ∀ v f', F (.Ok (some f'), v) = if g.left > 0#u32 then Std.bind (view.walk.Stack.push stack g) fun stack1 => ok (.cont (v, f', stack1))
      else ok (.cont (v, f', stack))) :
    Upto (Std.bind (Std.bind (view.walk.open Layouts (Visit I) v list p) F) G) s used (Ended M m) := by
  obtain ⟨kept, after, ⟨n, part⟩, level, R, rest, e⟩ := step
  subst e
  have zero (e : g.left.val = 0) : R = pure () := by
    rcases rest with ⟨-, rfl⟩ | frame
    · rfl
    · exact frame.none e
  have frame (e : g.left.val ≠ 0) : IsFrame list l m g R := by
    rcases rest with ⟨e', -⟩ | frame
    · exact absurd e' e
    · exact frame
  have len' : gs.length < g.level.val := by rw [after.1]; exact len
  rw [Std.bind_assoc]
  refine (open_upto h wf small kept part (Nat.lt_succ_self _) level).bind ?_ ?_
  · exact fun e w => ⟨w, by rw [error, bind_ok, done]⟩
  rintro (_ | f') s used v ⟨kept, h'⟩
  · obtain rfl := h'
    rw [none]
    exact closed_upto done cont held kept returns zero fun e => later g after (frame e) held len' returns kept
  · obtain ⟨R', frame', level', rfl⟩ := h'
    rw [some]
    by_cases left : 0 < g.left.val
    · obtain ⟨stack', e, held'⟩ := held.push g (by omega)
      rw [ite_eq_left (show g.left > 0#u32 from left), e, bind_ok, bind_ok, cont]
      refine deeper f' level' frame' held' (by show gs.length + 1 < _; omega) ?_ kept
      exact fun stack v used held kept => later g after (frame (by omega)) held len' returns kept
    · rw [ite_eq_right (show ¬g.left > 0#u32 from left), bind_ok, cont, zero (by omega), pure_bind]
      exact deeper f' level' frame' held (by omega) returns kept

theorem runs (h : IsSchemas list l) (wf : l.WellFormed) (small : m.length ≤ U32.max) (f : Frame) : Runs M list l m f := by
  intro R K v used gs stack frame held len returns kept
  have hf := frame.level_le wf
  have deeper (g : Frame) (hg : f.level.val < g.level.val) : Runs M list l m g := fun frame held len returns kept =>
    have := frame.level_le wf
    runs h wf small g frame held len returns kept
  have later (g : Frame) (after : After f g) : Runs M list l m g := runs h wf small g
  have pop {v used} (kept : Kept M m used v) {f' : Frame} (zero : f'.left.val = 0) {G} (done) (cont) :=
    closed_upto (R := pure ()) (list := list) (I := I) (G := G) done cont held kept returns (fun _ => rfl) fun e => absurd zero e
  rw [view.walk.run_loop, loop]
  show Upto (Std.bind (view.walk.run_loop.body Layouts (Visit I) list v f stack) _) _ _ _
  rw [view.walk.run_loop.body]
  cases frame with
  | fields step node shape ex start at_ hj within deep same =>
    rw [step, Std.bind_assoc]
    refine (fields_upto h wf small kept step node shape ex start at_ hj within deep same).bind (by breaks) ?_
    rintro (_ | p) s' used' ⟨v', f'⟩ stepped <;> continues
    · obtain ⟨kept, zero, rfl⟩ := stepped
      rw [← pure_bind () fun _ => s']
      exact pop kept zero (fun _ => rfl) fun _ => rfl
    · exact part_upto h wf small (fun _ => rfl) (fun _ => rfl) deeper later held len hf returns stepped (by raise)
        (fun _ => bind_ok _ _) fun _ _ => bind_ok _ _
  | entries step node entry at_ prev within deep same =>
    rw [step, Std.bind_assoc]
    refine (entries_step_upto h wf small kept step node entry at_ prev within deep same).bind (by breaks) ?_
    rintro (_ | p) s' used' ⟨v', f'⟩ stepped <;> continues
    · obtain ⟨kept, zero, rfl⟩ := stepped
      rw [← pure_bind () fun _ => s']
      exact pop kept zero (fun _ => rfl) fun _ => rfl
    · exact part_upto h wf small (fun _ => rfl) (fun _ => rfl) deeper later held len hf returns stepped (by raise)
        (fun _ => bind_ok _ _) fun _ _ => bind_ok _ _
  | elems step node values within deep same left =>
    obtain ⟨o, g, e, stepped⟩ := elem_upto (K := K) h small kept step node values within deep same left
    rw [step]
    show Upto (Std.bind (Std.bind (view.walk.elem Layouts list f) _) _) _ _ _
    rw [e, bind_ok]
    cases o with
    | none =>
      obtain ⟨kept, zero, e⟩ := stepped
      rw [e, ← pure_bind () fun _ => K]
      exact pop kept zero (fun _ => rfl) fun _ => rfl
    | some p =>
      exact part_upto h wf small (fun _ => rfl) (fun _ => rfl) deeper later held len hf returns stepped (by raise)
        (fun _ => bind_ok _ _) fun _ _ => bind_ok _ _
termination_by (64 - f.level.val, f.left.val, 2 ^ 32 - f.at.val)
decreasing_by
  · simp only [Prod.lex_def]; omega
  · obtain ⟨same, less⟩ := after
    rw [show g.level.val = f.level.val from congrArg UScalar.val same]
    have : g.at.val < 2 ^ 32 := g.at.hBounds
    refine .right _ ?_
    rcases less with less | ⟨same, less⟩
    · exact .left _ _ less
    · rw [same]; exact .right _ (by show 2 ^ 32 - g.at.val < 2 ^ 32 - f.at.val; omega)

end laze
