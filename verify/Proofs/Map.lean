import Proofs.Entries

/-! How the validator goes on with the entries of a map, up to one whose value it has to open. -/

open Aeneas Aeneas.Std Result

namespace laze
open node (LayoutNode)
open view.valid (ValidateError Validator)
open view.walk (Part Frame Opened)
open formats.layout (NodeKind)
open Spec (Schemas Node)

variable {S : Type} {I : view.valid.Claimed S} {M : Lawful I} {list : Slice linked.Linked} {l : Schemas} {m : Slice U8}
  {v : Validator S} {used : Spec.Regions} {K : Spec.Read Unit}

/-- The first entry of what is left of a map, and the rest. -/
theorem entries_step {place size level left off : Nat} {k f : Spec.Field} {kind : Spec.Kind} {after : Bool} :
    entries l (mem m) place k f kind size level after (left + 1) off = (Spec.check l (mem m) ⟨place, k.type⟩ off level >>= fun _ =>
      (if after ∧ ¬Spec.less kind (keyAt (mem m) kind (off - size)) (keyAt (mem m) kind off) then Spec.fail .unsortedMap off else pure ()) >>= fun _ =>
      Spec.check l (mem m) ⟨place, f.type⟩ (off + f.offset) level >>= fun _ =>
      entries l (mem m) place k f kind size level true left (off + size)) := by
  rw [entries, ← entries_true, entry]
  simp only [bind_assoc]
  congr 1; funext _
  split <;> rfl

/-- What the loop over the entries gives: the state of the validator, and that of the frame. -/
abbrev Looped (S : Type) := core.result.Result (Option Part) ValidateError × Validator S × U32 × U32 × U32 × U32

/-- After the key of an entry, its value is a part, unless every value is plain. -/
theorem value_upto (wf : l.WellFormed) (small : m.length ≤ U32.max) (kept : Kept M m used v) {f : Frame} {e nk nv : Node}
    {k d : Spec.Field} {off i size : U32} {plain : Bool} (step : f.step = .Entries)
    (node : l.node (tyOf f.ty) = some e) (entry : IsEntry l f.ty.place.val e k d nk nv) (ho : off.val = d.offset) (hi : i.val = d.type)
    (hsize : size.val = e.size) (hp : plain = nv.plain) (key : KeyOk (mem m) nk.kind f.src.val) (left : 0 < f.left.val)
    (within : f.src.val + f.left.val * e.size ≤ m.length) (deep : f.level.val + nv.height ≤ 64)
    {G : ControlFlow (Validator S × U32 × U32 × U32 × U32) (Looped S) → Result (Looped S)}
    (done : ∀ x, G (.done x) = ok x)
    (next : ∀ src' left' : U32, src'.val = f.src.val + e.size → f.left.val = left'.val + 1 →
      Upto (G (.cont (v, src', src', left', 1#u32)))
        (do entries l (mem m) f.ty.place.val k d nk.kind e.size f.level.val true left'.val src'.val; K) used
        fun o s used w => Stepped M list l m { f with src := src', dst := src', left := left', «at» := 1#u32 } K o s used
          (w.1, { f with src := w.2.1, dst := w.2.2.1, left := w.2.2.2.1, «at» := w.2.2.2.2 })) :
    Upto (Std.bind (do
        let i11 ← f.src + size
        let i12 ← f.src + size
        let i13 ← f.left - 1#u32
        if plain then ok (ControlFlow.cont (v, i11, i12, i13, 1#u32))
        else do
          let i15 ← f.src + off
          let i16 ← f.src + off
          let i17 ← lift (UScalar.cast .U32 f.level)
          ok (ControlFlow.done (core.result.Result.Ok (some (⟨⟨f.ty.place, i⟩, i15, i16, i17⟩ : Part)), v, i11, i12, i13, 1#u32))) G)
      (do
        Spec.check l (mem m) ⟨f.ty.place.val, d.type⟩ (f.src.val + d.offset) f.level.val
        entries l (mem m) f.ty.place.val k d nk.kind e.size f.level.val true (f.left.val - 1) (f.src.val + e.size)
        K) used
      fun o s used w => Stepped M list l m f K o s used
        (w.1, { f with src := w.2.1, dst := w.2.2.1, left := w.2.2.2.1, «at» := w.2.2.2.2 }) := by
  have one := Nat.mul_le_mul_right e.size left
  obtain ⟨src', es, hs⟩ := ok_of_spec (U32.add_spec (x := f.src) (y := size) (by omega))
  obtain ⟨left', el, hl, -⟩ := ok_of_spec (U32.sub_spec (x := f.left) (y := 1#u32) (by show 1 ≤ _; omega))
  have hl : left'.val = f.left.val - 1 := hl
  have inside := entry.inside.2
  obtain ⟨at_, ea, ha⟩ := ok_of_spec (U32.add_spec (x := f.src) (y := off) (by omega))
  have cast : (UScalar.cast .U32 f.level).val = f.level.val := by rw [U8.cast_U32_val_eq]
  have within' : src'.val + left'.val * e.size ≤ m.length := by
    rw [show f.left.val = left'.val + 1 by omega, Nat.succ_mul] at within; omega
  have hsrc : src'.val = f.src.val + e.size := by omega
  rw [es, bind_ok, bind_ok, el, bind_ok, ← hl, ← hsrc]
  let g : Frame := { f with src := src', dst := src', left := left', «at» := 1#u32 }
  have after : After f g := ⟨rfl, .inl (by show left'.val < _; omega)⟩
  by_cases p : plain = true
  · rw [ite_eq_left p, bind_ok, wf.plain entry.value.1 (hp ▸ p), pure_bind]
    exact (next src' left' hsrc (by omega)).mono fun o s used w h => Stepped.after (g := g) after h
  · rw [ite_eq_right p, ea, bind_ok, bind_ok, lift, bind_ok, bind_ok, done, ← hi, ← ho]
    have frame : IsFrame list l m g (entries l (mem m) f.ty.place.val k d nk.kind e.size f.level.val true left'.val src'.val) :=
      .entries (f := g) (after := true) step node entry ⟨fun _ => rfl, fun _ => Nat.one_pos⟩
        (fun _ => ⟨by show _ ≤ src'.val; omega, by show KeyOk _ _ (src'.val - _); rw [hsrc, Nat.add_sub_cancel]; exact key⟩) within' deep rfl
    have value := entry.value
    rw [← hi] at value
    refine .ok ⟨kept, after, ⟨nv, value.1, value.2, by show at_.val + _ ≤ _; omega, by show (UScalar.cast .U32 f.level).val + _ ≤ _; omega, rfl⟩,
      by show _ ≤ (UScalar.cast .U32 f.level).val; omega, _, .inr frame, ?_⟩
    rw [checkPart, cast, ha]

theorem entries_loop_upto (h : IsSchemas list l) (wf : l.WellFormed) (small : m.length ≤ U32.max) {e nk nv : Node} {xk : LayoutNode}
    {k d : Spec.Field} {off o₁ i j size : U32} {plain : Bool} (ho : off.val = k.offset) (h₁ : o₁.val = d.offset)
    (hi : i.val = d.type) (hj : j.val = k.type) (hx : Shows xk nk) (hsize : size.val = e.size) (hp : plain = nv.plain)
    (f : Frame) {after : Bool} {v : Validator S} {used : Spec.Regions} (kept : Kept M m used v) (step : f.step = .Entries)
    (node : l.node (tyOf f.ty) = some e) (entry : IsEntry l f.ty.place.val e k d nk nv) (at_ : 0 < f.at.val ↔ after = true)
    (prev : after = true → e.size ≤ f.src.val ∧ KeyOk (mem m) nk.kind (f.src.val - e.size))
    (within : f.src.val + f.left.val * e.size ≤ m.length) (deep : f.level.val + nv.height ≤ 64) (same : f.dst = f.src) :
    Upto (view.walk.entries_loop (Visit I) v f.level f.src f.dst f.left f.at size off o₁ xk.mem xk.fixed f.ty.place i plain)
      (do entries l (mem m) f.ty.place.val k d nk.kind e.size f.level.val after f.left.val f.src.val; K) used
      fun o s used w => Stepped M list l m f K o s used (w.1, { f with src := w.2.1, dst := w.2.2.1, left := w.2.2.2.1, «at» := w.2.2.2.2 }) := by
  rw [view.walk.entries_loop, loop]
  show Upto (Std.bind (view.walk.entries_loop.body (Visit I) f.level size off o₁ xk.mem xk.fixed f.ty.place i plain v
    f.src f.dst f.left f.at) _) _ _ _
  rw [view.walk.entries_loop.body]
  by_cases zero : 0 < f.left.val
  · have start := entry.start
    have one := Nat.mul_le_mul_right e.size zero
    have inside := entry.inside.1
    obtain ⟨src, es, hs⟩ := ok_of_spec (U32.add_spec (x := f.src) (y := off) (by omega))
    obtain rfl : src = f.src := UScalar.eq_of_val_eq (by omega)
    have key := entry.key
    rw [← hj] at key
    obtain ⟨a, ha⟩ : ∃ a, f.left.val = a + 1 := ⟨f.left.val - 1, by omega⟩
    rw [ite_eq_left (show f.left > 0#u32 from zero), same]
    rw [es, bind_ok, bind_ok,
      Std.bind_assoc, ha, entries_step, bind_assoc, ← hj]
    refine (Upto.agree (key_agree h wf kept (ty := ⟨f.ty.place, j⟩) (src := f.src) key.1 key.2 hx (by omega) f.level.val)).bind (by breaks) ?_
    rintro _ _ used' v' ⟨_, rfl, -, kept', ok_⟩
    continues
    have tail {v used} (kept : Kept M m used v)
        {G : ControlFlow (Validator S × U32 × U32 × U32 × U32) (Looped S) → Result (Looped S)} (done : ∀ x, G (.done x) = ok x)
        (cont : ∀ x, G (.cont x) = view.walk.entries_loop (Visit I) x.1 f.level x.2.1 x.2.2.1 x.2.2.2.1 x.2.2.2.2 size off o₁
          xk.mem xk.fixed f.ty.place i plain) :=
      value_upto (K := K) wf small kept step node entry h₁ hi hsize hp ok_ zero within deep done fun src' left' hs hl => by
        rw [cont]
        exact entries_loop_upto h wf small ho h₁ hi hj hx hsize hp { f with src := src', dst := src', left := left', «at» := 1#u32 } kept step node
          entry (after := true) ⟨fun _ => rfl, fun _ => Nat.one_pos⟩
          (fun _ => ⟨by show _ ≤ src'.val; omega, by show KeyOk _ _ (src'.val - _); rw [hs, Nat.add_sub_cancel]; exact ok_⟩)
          (by show src'.val + left'.val * _ ≤ _; rw [hl, Nat.succ_mul] at within; omega) deep rfl
    rw [show f.left.val - 1 = a by omega] at tail
    by_cases first : 0 < f.at.val
    · have after := at_.1 first
      subst after
      obtain ⟨le, prev⟩ := prev rfl
      obtain ⟨p, ep, hp', -⟩ := ok_of_spec (U32.sub_spec (x := f.src) (y := size) (by omega))
      have hp' : p.val = f.src.val - e.size := by rw [← hsize]; exact hp'
      show Upto (Std.bind (if f.at > 0#u32 then Std.bind (f.src - size) _ else _) _) _ _ _
      rw [ite_eq_left (show f.at > 0#u32 from first), ep, bind_ok, Std.bind_assoc, bind_assoc, ← hp']
      obtain ⟨holds, hm⟩ := kept'
      have order := order_agree M holds hx (prev := p) (off := f.src) (by rw [hm, hp']; exact prev) (by rw [hm]; exact ok_)
      rw [hm] at order
      simp only [true_and]
      refine (Upto.agree order).bind (by breaks) ?_
      rintro _ _ used'' v'' ⟨_, rfl, -, kept''⟩
      continues
      rw [bind_assoc]
      refine tail kept'' ?_ ?_ <;> exact fun _ => rfl
    · have after : ¬(after = true) := fun h => first (at_.2 h)
      show Upto (Std.bind (if f.at > 0#u32 then _ else _) _) _ _ _
      rw [ite_eq_right (show ¬f.at > 0#u32 from first), ite_eq_right (fun h => after h.1), pure_bind]
      rw [bind_assoc]
      refine tail kept' ?_ ?_ <;> exact fun _ => rfl
  · have zero : f.left.val = 0 := by omega
    rw [ite_eq_right (show ¬f.left > 0#u32 by show ¬0 < f.left.val; omega), bind_ok, zero]
    show Upto (ok _) (pure () >>= fun _ => K) _ _
    rw [pure_bind]
    exact .ok ⟨kept, zero, rfl⟩
termination_by f.left.val

theorem entries_step_upto (h : IsSchemas list l) (wf : l.WellFormed) (small : m.length ≤ U32.max) (kept : Kept M m used v) {f : Frame}
    {e nk nv : Node} {k d : Spec.Field} {after : Bool} (step : f.step = .Entries) (node : l.node (tyOf f.ty) = some e)
    (entry : IsEntry l f.ty.place.val e k d nk nv) (at_ : 0 < f.at.val ↔ after = true)
    (prev : after = true → e.size ≤ f.src.val ∧ KeyOk (mem m) nk.kind (f.src.val - e.size))
    (within : f.src.val + f.left.val * e.size ≤ m.length) (deep : f.level.val + nv.height ≤ 64) (same : f.dst = f.src) :
    Upto (view.walk.entries Layouts (Visit I) v list f)
      (do entries l (mem m) f.ty.place.val k d nk.kind e.size f.level.val after f.left.val f.src.val; K) used (Stepped M list l m f K) := by
  obtain ⟨x, ex, hx⟩ := h.node node
  obtain ⟨size, ez, hz⟩ := hx.size
  obtain ⟨cs, shape⟩ := entry.shape
  obtain ⟨w₀, e₀, h₀⟩ := hx.field shape 0#u32 (by simp)
  obtain ⟨w₁, e₁, h₁⟩ := hx.field shape 1#u32 (by simp)
  obtain ⟨o₀, j⟩ := w₀
  obtain ⟨o₁, i⟩ := w₁
  obtain ⟨h₀, hj⟩ : o₀.val = k.offset ∧ j.val = k.type := h₀
  obtain ⟨h₁, hi⟩ : o₁.val = d.offset ∧ i.val = d.type := h₁
  have key := entry.key.1
  have value := entry.value.1
  rw [← hj] at key
  rw [← hi] at value
  obtain ⟨xk, ek, hk⟩ := h.node (ty := ⟨f.ty.place, j⟩) key
  obtain ⟨xv, ev, hv⟩ := h.node (ty := ⟨f.ty.place, i⟩) value
  rw [view.walk.entries, ex, bind_ok, ez, bind_ok, e₀, bind_ok, e₁, bind_ok]
  refine .of_eq (bind_of_eq ek) (.of_eq (bind_of_eq checks_eq) ?_)
  rw [ite_eq_left rfl]
  refine .of_eq (bind_of_eq ((bind_of_eq ev).trans hv.plain)) ?_
  exact (entries_loop_upto h wf small h₀ h₁ hi hj hk hz rfl f kept step node entry at_ prev within deep same).bind
    (fun e w => ⟨_, rfl⟩) fun o s used w h => .ok h

end laze
