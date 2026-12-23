import Proofs.Visit

/-! The keys of a map: how the validator reads and orders them, against the spec. -/

open Aeneas Aeneas.Std Result

namespace laze
open node (LayoutNode)
open view.valid (ValidateError Validator)
open formats.layout (NodeKind)

/-! ## Reads from a slice -/

theorem u16_at {b : Slice U8} (h : 2 ≤ b.length) :
    view.key.KeyKind.read.closure.Insts.CoreOpsFunctionFnTupleU16.call b () = ok (u16At b 0) := by
  rw [view.key.KeyKind.read.closure.Insts.CoreOpsFunctionFnTupleU16.call, index_at (i := 0#usize) (by show 0 < _; omega), bind_ok,
    index_at (i := 1#usize) (by show 1 < _; omega), bind_ok]
  congr 1
  apply UScalar.eq_of_val_eq
  rw [u16At_val, core.num.U16.from_le_bytes, UScalar.val, BitVec.toNat_cast, little_eq]
  simp [little, Spec.Mem.uint, Array.make]

theorem u64_at {b : Slice U8} (h : 8 ≤ b.length) :
    view.key.KeyKind.read.closure_1.Insts.CoreOpsFunctionFnTupleU64.call b () = ok (u64At b 0) := by
  rw [view.key.KeyKind.read.closure_1.Insts.CoreOpsFunctionFnTupleU64.call, core.slice.Slice.first_chunk, bind_ok]
  have h : (8#usize).val ≤ b.val.length := h
  rw [dite_eq_left h]
  show Std.bind (ok _) _ = _
  rw [bind_ok]
  congr 1
  apply UScalar.eq_of_val_eq
  rw [u64At_val, ← little_slice b 0 8 (by simpa using h), core.num.U64.from_le_bytes, UScalar.val, BitVec.toNat_cast, little_eq]
  simp

theorem signed_eq {size n : Nat} (hs : 1 ≤ size) (h : n < 2 ^ (8 * size)) :
    Int.bmod n (2 ^ (8 * size)) = Spec.signed size n := by
  have : 2 ^ (8 * size) = 2 * 2 ^ (8 * size - 1) := by rw [← Nat.pow_succ']; congr 1; omega
  unfold Spec.signed Int.bmod
  rw [Int.emod_eq_of_lt (by omega) (by exact_mod_cast h)]
  have cast : ((2 ^ (8 * size) : Nat) : Int) = 2 ^ (8 * size) := by push_cast; rfl
  dsimp only
  rw [← cast]
  split <;> split <;> omega

/-- The key of `kind` at `off`. -/
def keyAt (m : Spec.Mem) (kind : Spec.Kind) (off : Nat) : Spec.Value :=
  match kind with
  | .string => .string (m.bytes (m.uint off 4) (m.uint (off + 4) 4))
  | kind => .bits (m.uint off (kind.bits.getD 0))

/-- A key of `kind` is at `off`, and its bytes are checked. -/
def KeyOk (m : Spec.Mem) (kind : Spec.Kind) (off : Nat) : Prop :=
  match kind with
  | .string => off + 8 ≤ m.size ∧ m.uint off 4 + m.uint (off + 4) 4 ≤ m.size
  | .bool => off + 1 ≤ m.size ∧ m.uint off 1 ≤ 1
  | kind => kind.isKey ∧ off + kind.bits.getD 0 ≤ m.size

/-- `r` is the key `x` of `kind`. -/
def IsKey : Spec.Kind → view.key.KeyRef → Spec.Value → Prop
  | .bool, .Bool b, .bits n => b.toNat = n
  | .s8, .Int x, .bits n => n < 256 ^ 1 ∧ x.val = Spec.signed 1 n
  | .s16, .Int x, .bits n => n < 256 ^ 2 ∧ x.val = Spec.signed 2 n
  | .s32, .Int x, .bits n => n < 256 ^ 4 ∧ x.val = Spec.signed 4 n
  | .s64, .Int x, .bits n => n < 256 ^ 8 ∧ x.val = Spec.signed 8 n
  | .u8, .Uint x, .bits n | .u16, .Uint x, .bits n | .u32, .Uint x, .bits n | .u64, .Uint x, .bits n => x.val = n
  | .char, .Char x, .bits n => x.val = n
  | .string, .Str b, .string s => b.val.map (fun b => UInt8.ofNat b.val) = s
  | _, _, _ => False

theorem hcast_val {ty : UScalarTy} {ty' : IScalarTy} {size : Nat} {x : UScalar ty} (hs : 1 ≤ size) (h : x.val < 2 ^ (8 * size))
    (ht : ty'.numBits = 8 * size) : (UScalar.hcast ty' x).val = Spec.signed size x.val := by
  rw [UScalar.hcast_val_eq, ht, signed_eq hs h]

theorem cast_i64 {ty : IScalarTy} (h : ty.numBits ≤ 64) {x : IScalar ty} : (IScalar.cast .I64 x).val = x.val := by
  rw [IScalar.cast_val_eq, Nat.min_eq_right (show ty.numBits ≤ IScalarTy.I64.numBits from h)]
  have := x.hBounds
  have pos : 1 ≤ ty.numBits := by have := System.Platform.numBits_pos; cases ty <;> simp; omega
  have : 2 ^ ty.numBits = 2 * 2 ^ (ty.numBits - 1) := by rw [← Nat.pow_succ']; congr 1; omega
  have cast : ((2 ^ (ty.numBits - 1) : Nat) : Int) = 2 ^ (ty.numBits - 1) := by push_cast; rfl
  exact Int.bmod_eq_of_le (by omega) (by omega)

theorem read_eq {m s : Slice U8} {off : Nat} (hs : s.val = m.val.drop off) {k : NodeKind} (hk : KeyOk (mem m) (kindOf k) off) :
    ∃ kk r, view.key.KeyKind.of k = ok kk ∧ view.key.KeyKind.read kk m s = ok r ∧ IsKey (kindOf k) r (keyAt (mem m) (kindOf k) off) := by
  have ls : s.length = m.length - off := by
    show s.val.length = _; rw [hs, List.length_drop]
  have get (i n : Nat) (h : off + i + n ≤ m.length) : (mem s).uint i n = (mem m).uint (off + i) n := by
    refine uint_congr fun k hk => ?_
    simp only [mem, hs]
    rw [getElem!_pos _ _ (by rw [List.length_drop]; have : m.val.length = m.length := rfl; omega),
      getElem!_pos _ _ (by have : m.val.length = m.length := rfl; omega), List.getElem_drop]
    simp only [Nat.add_assoc]
  have byte (h : off + 1 ≤ m.length) : ∃ x, Slice.index_usize s 0#usize = ok x ∧ x.val = (mem m).uint off 1 :=
    ⟨_, index_at (i := 0#usize) (by show 0 < _; omega), (uint_one s 0).symm.trans (get 0 1 h)⟩
  have half (h : off + 2 ≤ m.length) :
      ∃ x, view.key.KeyKind.read.closure.Insts.CoreOpsFunctionFnTupleU16.call s () = ok x ∧ x.val = (mem m).uint off 2 :=
    ⟨_, u16_at (by omega), (u16At_val s 0).trans (get 0 2 h)⟩
  have word (i : Usize) (h : off + i.val + 4 ≤ m.length) : ∃ x, linked.u32_at s i = ok x ∧ x.val = (mem m).uint (off + i.val) 4 :=
    ⟨_, u32_at (by omega), (u32At_val s _).trans (get _ 4 h)⟩
  have long (h : off + 8 ≤ m.length) :
      ∃ x, view.key.KeyKind.read.closure_1.Insts.CoreOpsFunctionFnTupleU64.call s () = ok x ∧ x.val = (mem m).uint off 8 :=
    ⟨_, u64_at (by omega), (u64At_val s 0).trans (get 0 8 h)⟩
  cases k <;> simp only [kindOf] at hk ⊢ <;> simp only [KeyOk, Spec.Kind.isKey, Spec.Kind.bits, Option.getD_some, mem_size, false_and, Bool.false_eq_true, true_and] at hk
  · obtain ⟨x, e, hx⟩ := byte hk.1
    refine ⟨_, .Bool (x != 0#u8), rfl, by rw [view.key.KeyKind.read, e, bind_ok], ?_⟩
    show (x != 0#u8).toNat = (mem m).uint off 1
    rw [← hx] at hk ⊢
    by_cases h : x = 0#u8
    · subst h; rfl
    · have : x.val ≠ 0 := fun h' => h (UScalar.eq_of_val_eq h')
      rw [bne_iff_ne.2 h, Bool.toNat_true]; omega
  · obtain ⟨x, e, hx⟩ := byte hk
    exact ⟨_, .Int (IScalar.cast .I64 (UScalar.hcast .I8 x)), rfl, by rw [view.key.KeyKind.read, e, bind_ok, lift, bind_ok, lift, bind_ok],
      Spec.uint_lt (n := 1), (cast_i64 (by decide)).trans ((hcast_val (size := 1) (by decide) (by rw [hx]; exact Spec.uint_lt) rfl).trans (congrArg (Spec.signed _) hx))⟩
  · obtain ⟨x, e, hx⟩ := byte hk
    exact ⟨_, .Uint (UScalar.cast .U64 x), rfl, by rw [view.key.KeyKind.read, e, bind_ok, lift, bind_ok],
      (UScalar.cast_val_eq ..).trans ((Nat.mod_eq_of_lt (by show _ < 2 ^ 64; scalar_tac)).trans hx)⟩
  · obtain ⟨x, e, hx⟩ := half hk
    exact ⟨_, .Int (IScalar.cast .I64 (UScalar.hcast .I16 x)), rfl, by rw [view.key.KeyKind.read, e, bind_ok, lift, bind_ok, lift, bind_ok],
      Spec.uint_lt (n := 2), (cast_i64 (by decide)).trans ((hcast_val (size := 2) (by decide) (by rw [hx]; exact Spec.uint_lt) rfl).trans (congrArg (Spec.signed _) hx))⟩
  · obtain ⟨x, e, hx⟩ := half hk
    exact ⟨_, .Uint (UScalar.cast .U64 x), rfl, by rw [view.key.KeyKind.read, e, bind_ok, lift, bind_ok],
      (UScalar.cast_val_eq ..).trans ((Nat.mod_eq_of_lt (by show _ < 2 ^ 64; scalar_tac)).trans hx)⟩
  · obtain ⟨x, e, hx⟩ := word 0#usize hk
    exact ⟨_, .Int (IScalar.cast .I64 (UScalar.hcast .I32 x)), rfl, by rw [view.key.KeyKind.read, e, bind_ok, lift, bind_ok, lift, bind_ok],
      Spec.uint_lt (n := 4), (cast_i64 (by decide)).trans ((hcast_val (size := 4) (by decide) (by rw [hx]; exact Spec.uint_lt) rfl).trans (congrArg (Spec.signed _) hx))⟩
  · obtain ⟨x, e, hx⟩ := word 0#usize hk
    exact ⟨_, .Uint (UScalar.cast .U64 x), rfl, by rw [view.key.KeyKind.read, e, bind_ok, lift, bind_ok],
      (U32.cast_U64_val_eq x).trans hx⟩
  · obtain ⟨x, e, hx⟩ := long hk
    exact ⟨_, .Int (UScalar.hcast .I64 x), rfl, by rw [view.key.KeyKind.read, e, bind_ok, lift, bind_ok],
      Spec.uint_lt (n := 8), (hcast_val (size := 8) (by decide) (by rw [hx]; exact Spec.uint_lt) rfl).trans (congrArg (Spec.signed _) hx)⟩
  · obtain ⟨x, e, hx⟩ := long hk
    exact ⟨_, .Uint x, rfl, by rw [view.key.KeyKind.read, e, bind_ok], hx⟩
  · obtain ⟨x, e, hx⟩ := word 0#usize hk
    exact ⟨_, .Char x, rfl, by rw [view.key.KeyKind.read, e, bind_ok], hx⟩
  · obtain ⟨p, ep, hp⟩ := word 0#usize (by show off + 0 + 4 ≤ _; omega)
    obtain ⟨n, en, hn⟩ := word 4#usize (by show off + 4 + 4 ≤ _; omega)
    have hp : p.val = (mem m).uint off 4 := hp
    have hn : n.val = (mem m).uint (off + 4) 4 := hn
    obtain ⟨t, b, et, eb, hb⟩ := slice_eq (m := m) (ptr := p) (n := n) (by omega)
    refine ⟨_, .Str b, rfl, by rw [view.key.KeyKind.read, ep, bind_ok, lift, bind_ok, et, bind_ok, en, bind_ok, lift, bind_ok, eb, bind_ok], ?_⟩
    show b.val.map _ = _
    rw [← hp, ← hn]; exact hb

theorem lexicographic_eq (a b : List U8) : ∃ o, List.lexicographic core.cmp.OrdU8.cmp a b = ok o ∧
    (o = .lt ↔ a.map (fun b => UInt8.ofNat b.val) < b.map (fun b => UInt8.ofNat b.val)) ∧
    (o = .eq ↔ a.map (fun b => UInt8.ofNat b.val) = b.map (fun b => UInt8.ofNat b.val)) ∧
    (o = .gt ↔ b.map (fun b => UInt8.ofNat b.val) < a.map (fun b => UInt8.ofNat b.val)) := by
  induction a generalizing b with
  | nil => cases b <;> exact ⟨_, rfl, by simp⟩
  | cons x xs ih =>
    cases b with
    | nil => exact ⟨_, rfl, by simp⟩
    | cons y ys =>
      obtain ⟨o, e, lt, eq, gt⟩ := ih ys
      have cmp : core.cmp.OrdU8.cmp x y = ok (compare x.val y.val) := rfl
      have val (x : U8) : (UInt8.ofNat x.val).toNat = x.val := by
        rw [UInt8.toNat_ofNat']; exact Nat.mod_eq_of_lt (by scalar_tac)
      rw [List.lexicographic, cmp, bind_ok, e]
      simp only [List.map_cons, List.cons_lt_cons_iff, List.cons.injEq, UInt8.lt_iff_toNat_lt, ← UInt8.toNat_inj, val]
      rcases Nat.lt_trichotomy x.val y.val with h | h | h
      · exact ⟨_, ite_eq_right (by rw [Nat.compare_eq_lt.2 h]; decide), by simp [Nat.compare_eq_lt.2 h, h]; omega⟩
      · exact ⟨o, ite_eq_left (Nat.compare_eq_eq.2 h), by simp [h, lt], by simp [h, eq], by simp [h, gt]⟩
      · exact ⟨_, ite_eq_right (by rw [Nat.compare_eq_gt.2 h]; decide), by simp [Nat.compare_eq_gt.2 h, h]; omega⟩

theorem signed_inj {size a b : Nat} (ha : a < 256 ^ size) (hb : b < 256 ^ size) : Spec.signed size a = Spec.signed size b ↔ a = b := by
  refine ⟨fun h => ?_, fun h => h ▸ rfl⟩
  rw [show 256 = 2 ^ 8 from rfl, ← Nat.pow_mul] at ha hb
  have cast : ((2 ^ (8 * size) : Nat) : Int) = 2 ^ (8 * size) := by push_cast; rfl
  unfold Spec.signed at h
  rw [← cast] at h
  split at h <;> split at h <;> omega

/-- The order of two keys is that of the spec. -/
theorem order_eq {kind : Spec.Kind} {a b : Spec.Value} {x y : view.key.KeyRef} (hx : IsKey kind x a) (hy : IsKey kind y b) :
    ∃ o, view.key.KeyRef.order x y = ok o ∧ (o = .lt ↔ Spec.less kind a b) ∧ (o = .eq ↔ a = b) ∧ (o = .gt ↔ Spec.less kind b a) := by
  cases kind <;> cases x <;> cases a <;> try exact hx.elim
  all_goals cases y <;> cases b <;> try exact hy.elim
  all_goals simp only [IsKey] at hx hy
  all_goals rw [view.key.KeyRef.order]
  case s8 | s16 | s32 | s64 =>
    obtain ⟨la, hx⟩ := hx
    obtain ⟨lb, hy⟩ := hy
    exact ⟨_, rfl, by simp [Spec.less, ← hx, ← hy, compare_lt_iff_lt], by
      rw [Spec.Value.bits.injEq, ← signed_inj la lb, ← hx, ← hy]; exact compare_eq_iff_eq, by simp [Spec.less, ← hx, ← hy, compare_gt_iff_gt]⟩
  case u8 | u16 | u32 | u64 | char =>
    exact ⟨_, rfl, by simp [Spec.less, ← hx, ← hy, compare_lt_iff_lt], by simp [← hx, ← hy],
      by simp [Spec.less, ← hx, ← hy, compare_gt_iff_gt]⟩
  · rename_i p _ q _
    subst hx hy
    refine ⟨_, (bind_ok ..).trans (bind_ok ..), ?_⟩
    cases p <;> cases q <;> exact ⟨by decide, by simp, by decide⟩
  · rename_i p _ q _
    subst hx hy
    obtain ⟨o, e, lt, eq, gt⟩ := lexicographic_eq p.val q.val
    exact ⟨o, e, by simp [Spec.less, lt], by simp [eq], by simp [Spec.less, gt]⟩

variable {S : Type} {I : view.valid.Claimed S} (M : Lawful I) {v : Validator S} {used : Spec.Regions}

theorem slice_from {m : Slice U8} {off : U32} (h : off.val ≤ m.length) : ∃ s,
    core.slice.index.Slice.index (core.slice.index.SliceIndexRangeFromUsizeSlice U8) m
      { start := UScalar.cast .Usize off } = ok s ∧ s.val = m.val.drop off.val := by
  obtain ⟨s, e, hs, -⟩ := ok_of_spec (core.slice.index.SliceIndexRangeFromUsizeSlice.index.step_spec
    ⟨UScalar.cast .Usize off⟩ m (by show (UScalar.cast .Usize off).val ≤ _; rw [U32.cast_Usize_val_eq]; exact h))
  rw [U32.cast_Usize_val_eq] at hs
  exact ⟨s, e, hs⟩

theorem KeyOk.le {m : Spec.Mem} {kind : Spec.Kind} {off : Nat} (h : KeyOk m kind off) : off ≤ m.size := by
  cases kind <;> simp only [KeyOk] at h <;> omega

theorem order_agree (h : Holds M v used) {x : LayoutNode} {n : Spec.Node} (hx : Shows x n) {prev off : U32}
    (hp : KeyOk (mem v.mem) n.kind prev.val) (ho : KeyOk (mem v.mem) n.kind off.val) :
    Agree ((Visit I).order v x prev off)
      (if ¬Spec.less n.kind (keyAt (mem v.mem) n.kind prev.val) (keyAt (mem v.mem) n.kind off.val) then
        Spec.fail .unsortedMap off.val else pure ()) used fun _ _ used' v' => Kept M v.mem used' v' := by
  show Agree (view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.order I v x prev off) _ _ _
  obtain ⟨k, ek, hk⟩ := hx.kind
  rw [← hk] at hp ho ⊢
  obtain ⟨s, es, hs⟩ := slice_from (m := v.mem) (off := prev) hp.le
  obtain ⟨t, et, ht⟩ := slice_from (m := v.mem) (off := off) ho.le
  obtain ⟨kk, r, e₁, e₂, hr⟩ := read_eq hs hp
  obtain ⟨kk', r', e₁', e₂', hr'⟩ := read_eq ht ho
  obtain rfl : kk = kk' := by simpa using e₁.symm.trans e₁'
  obtain ⟨o, eo, lt, -⟩ := order_eq hr hr'
  rw [view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.order, ek, bind_ok, e₁, bind_ok, lift, bind_ok, es,
    bind_ok, e₂, bind_ok, lift, bind_ok, et, bind_ok, e₂', bind_ok, eo, bind_ok]
  cases o with
  | lt => rw [ite_eq_right (not_not.2 (lt.1 rfl))]; exact .ok ⟨h, rfl⟩
  | eq =>
    rw [ite_eq_left fun h => nomatch lt.2 h]
    show Agree (do let r ← view.valid.err Unit view.valid.Code.UnsortedMap off; ok (r, v)) _ _ _
    rw [err_eq]; exact .err rfl rfl
  | gt =>
    rw [ite_eq_left fun h => nomatch lt.2 h]
    show Agree (do let r ← view.valid.err Unit view.valid.Code.UnsortedMap off; ok (r, v)) _ _ _
    rw [err_eq]; exact .err rfl rfl

end laze
