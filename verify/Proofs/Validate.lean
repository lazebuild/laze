import Proofs.Walk

/-! `validate` gives what the spec gives. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.valid (ValidateError Validator)

variable {S : Type} {I : view.valid.Claimed S} {M : Lawful I} {l : Spec.Schemas}

/-- The validator before it takes a region. -/
def fresh (m : Slice U8) (claims : view.valid.Claims S) : Validator S := ⟨m, claims, 0#usize, 0#usize, view.valid.Used.NONE⟩

theorem fresh_kept {m : Slice U8} {claims : view.valid.Claims S} (small : m.length ≤ U32.max) (ok : M.Ok claims.mem)
    (first : claims.at = 0#usize) (room : claims.room.val ≤ (M.free claims.mem).length) : Kept M m [] (fresh m claims) := by
  have used : (fresh m claims).used = ⟨0#u64, (core.num.U32.MAX, 0#u32)⟩ := by rw [fresh, view.valid.Used.NONE]
  refine ⟨⟨ok, first, small, ⟨Nat.zero_le _, room⟩, Nat.zero_le _, ?_, fun _ => by rw [used]; rfl, fun _ h => (nomatch h),
    fun j hj => absurd hj (Nat.not_lt_zero _), by rw [used]; rfl, ?_⟩, rfl⟩
  · rw [used]; exact ⟨Nat.zero_le _, Nat.zero_le _⟩
  · show 0 + (List.range m.length).countP _ ≤ m.length
    have := List.countP_le_length (p := Spec.bare []) (l := List.range m.length)
    rw [List.length_range] at this; omega

/-- An offset can reach every byte of the arena, and the reserved bytes are there. -/
theorem check_len_eq (m : Slice U8) (claims : view.valid.Claims S) : view.valid.Validator.check_len I (fresh m claims) =
    if m.length < Spec.reserved ∨ Spec.maxArena < m.length then ok (.Err (.Invalid ⟨.OutOfBounds, 0#u32⟩)) else ok (.Ok ()) := by
  have r8 : (UScalar.cast .Usize RESERVED).val = 8 := by rw [U32.cast_Usize_val_eq]; simp [RESERVED]
  have max : (UScalar.cast .U64 core.num.U32.MAX).val = 2 ^ 32 - 1 := by rw [U32.cast_U64_val_eq]; simp [U32.rMax]
  have len : (UScalar.cast .U64 (Slice.len m)).val = m.length := by rw [u64_of_usize]; simp
  have low : Slice.len m < UScalar.cast .Usize RESERVED ↔ m.length < Spec.reserved := by
    show (Slice.len m).val < (UScalar.cast .Usize RESERVED).val ↔ m.length < 8
    rw [r8]; simp
  have high : UScalar.cast .U64 (Slice.len m) > UScalar.cast .U64 core.num.U32.MAX ↔ Spec.maxArena < m.length := by
    show (UScalar.cast .U64 core.num.U32.MAX).val < (UScalar.cast .U64 (Slice.len m)).val ↔ 2 ^ 32 - 1 < m.length
    rw [max, len]
  rw [view.valid.Validator.check_len]
  show Std.bind (lift _) _ = _
  rw [lift, bind_ok, view.valid.err]
  show (if Slice.len m < _ then _ else Std.bind (lift _) fun i3 => Std.bind (lift _) _) = _
  rw [lift, bind_ok, lift, bind_ok]
  by_cases h : m.length < Spec.reserved
  · rw [ite_eq_left (low.2 h), ite_eq_left (.inl h)]
  · rw [ite_eq_right (mt low.1 h)]
    by_cases h' : Spec.maxArena < m.length
    · exact (ite_eq_left (high.2 h')).trans (ite_eq_left (.inr h')).symm
    · exact (ite_eq_right (mt high.1 h')).trans (ite_eq_right (not_or.2 ⟨h, h'⟩)).symm

/-- A value is validated as the arena of the spec is. -/
theorem value_agree {ty : linked.Type} (h : IsSchemas ty.schemas l) (wf : l.WellFormed) {n : Spec.Node}
    (node : l.node (tyOf ⟨ty.schema, ty.index⟩) = some n) (values : n.kind.hasValues) {m : Slice U8} {claims : view.valid.Claims S}
    (ok : M.Ok claims.mem) (first : claims.at = 0#usize) (room : claims.room.val ≤ (M.free claims.mem).length) (off : U32) :
    Agree (view.valid.Validator.value I (fresh m claims) ty off) (Spec.arena l (mem m) (tyOf ⟨ty.schema, ty.index⟩) off.val) []
      fun _ _ used v => Kept M m used v := by
  obtain ⟨w, e, hw⟩ := type_node h node
  obtain ⟨size, es, hs⟩ := hw.size
  obtain ⟨align, ea, ha⟩ := hw.align
  rw [view.valid.Validator.value, check_len_eq, Spec.arena, node]
  by_cases len : m.length < Spec.reserved ∨ Spec.maxArena < m.length
  · rw [ite_eq_left len, ite_eq_left (show (mem m).size < _ ∨ _ < (mem m).size from len), bind_ok]
    show Agree (Std.bind (Result.ok (core.ops.control_flow.ControlFlow.Break _)) _) (Spec.fail .outOfBounds 0) _ _
    rw [bind_ok]
    show Agree (Std.bind (Std.bind (Result.ok _) _) _) _ _ _
    rw [bind_ok, bind_ok]
    exact .err rfl rfl
  · have small : m.length ≤ U32.max := by unfold Spec.maxArena at len; rw [u32_max]; omega
    rw [ite_eq_right len, ite_eq_right (show ¬((mem m).size < _ ∨ _ < (mem m).size) from len), bind_ok]
    go_on
    rw [e, bind_ok, es, bind_ok, ea, bind_ok]
    have pow : ∃ k, align.val = 2 ^ k := by rw [ha]; exact align_pow wf node values
    have kept := fresh_kept (M := M) small ok first room
    have region := region_agree M kept.1 off size align pow
    rw [ha, hs] at region
    refine .given fun _ hn => ?_
    cases hn
    refine .bind region (by raise) ?_
    intro _ _ used v taken kept
    go_on
    exact walk_agree h wf small ⟨kept.1, kept.2⟩ node values (region_within taken).1

/-- `r` is the answer of the spec: the same error, or the bytes that the value takes. A full work arena says nothing
of the value. -/
def Answers : Except (Spec.Code × Nat) (Spec.Value × Spec.Regions) → core.result.Result U64 ValidateError → Prop
  | .ok (_, used), .Ok size => size.val = (used.map (·.2)).sum
  | .error c, .Err e => Fails c e
  | .ok _, .Err e => e = .Arena
  | .error _, .Ok _ => False

/-- `validate` ends without a panic, and gives the answer of the spec. -/
theorem validate_correct {ty : linked.Type} (schemas : IsSchemas ty.schemas l) (wellFormed : l.WellFormed) {n : Spec.Node}
    (node : l.node (tyOf ⟨ty.schema, ty.index⟩) = some n) (values : n.kind.hasValues) {work : view.arena.Arena} (arena : Arena.Valid work)
    (v : view.read.View) : ∃ r answer work', Spec.validate l (mem v.mem) (tyOf ⟨ty.schema, ty.index⟩) v.off.val = some answer ∧
      view.valid.Type.validate ty work v = ok (r, work') ∧ Answers answer r := by
  obtain ⟨answer, spec, -⟩ := Spec.total (m := mem v.mem) wellFormed node values v.off.val
  obtain ⟨len, el, hl⟩ := ok_of_spec (U32.sub_spec (x := work.hi) (y := work.lo) arena.1)
  have room : (UScalar.cast .Usize len).val ≤ (Arena.free work).length := by
    rw [U32.cast_Usize_val_eq, Arena.free_length arena, hl.1]
  have agree := value_agree (M := Arena.lawful) (claims := ⟨work, 0#usize, UScalar.cast .Usize len⟩) schemas wellFormed node values
    arena rfl room (m := v.mem) v.off answer spec
  obtain ⟨⟨r, c⟩, value, gives⟩ := ok_of_spec agree
  have run : view.valid.Type.validate ty work v = Std.bind (core.result.Result.map
      view.valid.Type.validate.closure.Insts.CoreOpsFunctionFnOnceTupleTupleU64 r c.used.size) fun r => ok (r, c.claims.mem) := by
    rw [view.valid.Type.validate, view.arena.Arena.claims, view.arena.Arena.free_len, el, bind_ok, bind_ok]
    show Std.bind (ok _) _ = _
    rw [bind_ok]
    show Std.bind (view.valid.Validator.new _ v.mem _) _ = _
    rw [view.valid.Validator.new, bind_ok]
    exact bind_of_eq value
  cases r with
  | Ok u =>
    refine ⟨.Ok c.used.size, answer, c.claims.mem, spec, ?_, ?_⟩
    · rw [run]; show Std.bind (Std.bind (ok _) _) _ = _; rw [bind_ok, bind_ok]
    · rcases answer with e | ⟨value, used⟩
      · exact gives
      · exact gives.1.size
  | Err e =>
    refine ⟨.Err e, answer, c.claims.mem, spec, by rw [run, core.result.Result.map_Err, bind_ok], ?_⟩
    rcases answer with e | ⟨value, used⟩ <;> exact gives

end laze
