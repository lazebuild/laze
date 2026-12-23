import Proofs.Reader
import Proofs.Validate

/-! A value that validation accepts is read as the value of the spec. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.read (View Elem)
open Spec (Schemas Node Value)

variable {l : Schemas} {t : Spec.Ty} {w : View} {x : Value}

theorem has_valid {n : Node} (node : l.node t = some n) (values : n.kind.hasValues) {used : Spec.Regions}
    (h : Spec.validate l (mem w.mem) t w.off.val = some (.ok (x, used))) : Has l t w x := by
  have h : Gets (Spec.arena l (mem w.mem) t w.off.val) x := ⟨_, _, h⟩
  rw [Spec.arena, node] at h
  obtain ⟨len, h⟩ := h.check
  obtain ⟨_, hn, h⟩ := h.bind
  cases hn.given
  obtain ⟨_, within, h⟩ := h.bind
  obtain ⟨_, -, h⟩ := h.bind
  exact ⟨by rw [u32_max]; have := (not_or.1 len).2; rw [mem_size] at this; unfold Spec.maxArena at this; omega, ⟨n, node, values, within.region⟩, _, h⟩

/-- `validate` gives the answer of the spec, and the view that it returns reads the value of the spec. -/
theorem validate_reads {T : Type} {E : Elem T} {V : view.valid.Typed T} {is : T → Value → Prop} {ty : linked.Type} (type : V.TYPE = ok ty)
    (schemas : IsSchemas ty.schemas l) (wf : l.WellFormed) (r : Reader l E (tyOf ⟨ty.schema, ty.index⟩) is)
    {work : view.arena.Arena} (arena : Arena.Valid work) (v : View) :
    ∃ res answer work', view.valid.validate E V work v = ok (res, work') ∧
      Spec.validate l (mem v.mem) (tyOf ⟨ty.schema, ty.index⟩) v.off.val = some answer ∧
      match answer, res with
      | .ok (x, _), .Ok a => is a x
      | .error c, .Err e => Fails c e
      | .ok _, .Err e => e = .Arena
      | .error _, .Ok _ => False := by
  obtain ⟨n, -, -, node, values, -⟩ := r.node
  obtain ⟨res, answer, work', spec, run, gives⟩ := validate_correct schemas wf node values arena v
  rw [view.valid.validate, type, bind_ok, run, bind_ok]
  cases res with
  | Err e =>
    refine ⟨.Err e, answer, work', ?_, spec, by rcases answer with c | ⟨x, used⟩ <;> exact gives⟩
    show Std.bind (Result.ok (core.ops.control_flow.ControlFlow.Break (core.result.Result.Err e))) _ = _
    rw [bind_ok]
    dsimp only
    rw [core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual]
    simp [core.convert.FromSame.from, bind_ok]
  | Ok size =>
    rcases answer with c | ⟨x, used⟩
    · exact gives.elim
    obtain ⟨a, ea, ha⟩ := r.of (has_valid node values spec)
    refine ⟨.Ok a, .ok (x, used), work', ?_, spec, ha⟩
    show Std.bind (Result.ok (core.ops.control_flow.ControlFlow.Continue size)) _ = _
    rw [bind_ok]
    exact bind_of_eq ea

end laze
