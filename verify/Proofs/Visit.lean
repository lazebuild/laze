import Proofs.Claims
import Proofs.Nodes

/-! What the validator does with each part of a value, against what the spec reads there. -/

open Aeneas Aeneas.Std Result

namespace laze
open node (LayoutNode)
open view.valid (ValidateError Validator)
open formats.layout (NodeKind)

variable {S : Type} {I : view.valid.Claimed S} (M : Lawful I)

/-- What stays true of the validator while it goes on: it holds the claims so far, of the same bytes. -/
def Kept (m : Slice U8) (used : Spec.Regions) (v : Validator S) : Prop := Holds M v used ∧ v.mem = m

abbrev Visit (I : view.valid.Claimed S) := view.valid.Validator.Insts.LazeViewWalkVisitMValidateError I

theorem checks_eq : (Visit I).CHECKS = ok true := by
  show ok (view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.CHECKS I) = _
  rw [view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.CHECKS]

theorem view_u8 {m : Slice U8} {off : U32} (h : off.val < m.length) :
    ∃ x, view.read.View.u8 ⟨m, off⟩ 0#u32 = ok x ∧ x.val = (mem m).uint off.val 1 :=
  ⟨_, view.read.View.u8_eq ⟨m, off⟩ 0#u32 h, (uint_one ..).symm⟩

theorem view_u32 {m : Slice U8} {off k : U32} (h : off.val + k.val + 4 ≤ m.length) :
    ∃ x, view.read.View.u32 ⟨m, off⟩ k = ok x ∧ x.val = (mem m).uint (off.val + k.val) 4 :=
  ⟨_, view.read.View.u32_eq ⟨m, off⟩ k h, u32At_val ..⟩

/-! ## Leaves -/

/-- What is checked of a value that is its bits. -/
def leaf (m : Spec.Mem) (n : Spec.Node) (off : Nat) : Spec.Read Unit :=
  match n.kind with
  | .bool => if 1 < m.uint off 1 then Spec.fail .badBool off else pure ()
  | .char => if ¬(m.uint off 4).isValidChar then Spec.fail .badChar off else pure ()
  | .enum => if shapeLen n.shape ≤ m.uint off n.size then Spec.fail .badDiscriminant off else pure ()
  | .flags => if 2 ^ shapeLen n.shape ≤ m.uint off n.size then Spec.fail .badFlags off else pure ()
  | _ => pure ()

variable {v : Validator S} {used : Spec.Regions}

theorem case_eq {m : Slice U8} {off size cases : U32} (hs : size.val = 1 ∨ size.val = 2 ∨ size.val = 4)
    (h : off.val + size.val ≤ m.length) : ∃ d, d.val = (mem m).uint off.val size.val ∧
      view.valid.case m off size cases = ok (if cases.val ≤ d.val then
        .Err (.Invalid ⟨.BadDiscriminant, off⟩) else .Ok d) := by
  obtain ⟨x, e, hx⟩ := view.read.View.disc_eq ⟨m, off⟩ size hs h
  refine ⟨UScalar.cast .U32 x, hx, ?_⟩
  rw [view.valid.case, e, bind_ok, lift, bind_ok]
  split
  · rename_i h; rw [ite_eq_left (show cases.val ≤ _ from h), view.valid.err]
  · rename_i h; rw [ite_eq_right (show ¬cases.val ≤ _ from h)]

theorem leaf_agree (h : Holds M v used) {k : NodeKind} {x : LayoutNode} {n : Spec.Node} (hx : Shows x n)
    (hk : kindOf k = n.kind) (off : U32) (hoff : off.val + n.size ≤ v.mem.length)
    (hs : match n.kind with
      | .bool => n.size = 1
      | .char => n.size = 4
      | .enum => n.size = 1 ∨ n.size = 2 ∨ n.size = 4
      | .flags => (n.size = 1 ∨ n.size = 2 ∨ n.size = 4) ∧ shapeLen n.shape ≤ 32
      | _ => True) (dst : U32) :
    Agree ((Visit I).leaf v k x off dst) (leaf (mem v.mem) n off.val) used fun _ _ used' v' => Kept M v.mem used' v' := by
  have kept : Kept M v.mem used v := ⟨h, rfl⟩
  obtain ⟨size, es, hsize⟩ := hx.size
  obtain ⟨len, el, hlen⟩ := hx.len
  show Agree (view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.leaf I v k x off dst) _ _ _
  unfold view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.leaf leaf
  rw [← hk] at hs ⊢
  cases k <;> simp only [kindOf] at hs ⊢
  all_goals try exact .ok kept
  · obtain ⟨b, eb, hb⟩ := view_u8 (m := v.mem) (off := off) (by omega)
    rw [eb, bind_ok, ← hb]
    by_cases h1 : b.val ≤ 1
    · rw [ite_eq_left (show b ≤ 1#u8 from h1), ite_eq_right (by omega)]; exact .ok kept
    · rw [ite_eq_right (show ¬b ≤ 1#u8 from h1), ite_eq_left (by omega), err_eq]; exact .err rfl rfl
  · obtain ⟨c, ec, hc⟩ := view_u32 (m := v.mem) (off := off) (k := 0#u32) (by show off.val + 0 + 4 ≤ _; omega)
    have hc : c.val = (mem v.mem).uint off.val 4 := hc
    rw [ec, bind_ok, ← hc, core.char.methods.Char.from_u32, bind_ok]
    by_cases h1 : c.val.isValidChar
    · rw [ite_eq_left h1, ite_eq_right (not_not.2 h1)]; exact .ok kept
    · rw [ite_eq_right h1, ite_eq_left h1]
      show Agree (do let r ← view.valid.err Unit view.valid.Code.BadChar off; ok (r, v)) _ _ _
      rw [err_eq]; exact .err rfl rfl
  · rw [es, bind_ok, el, bind_ok, ← hsize, ← hlen]
    obtain ⟨d, hd, e⟩ := case_eq (m := v.mem) (off := off) (size := size) (cases := len) (by omega) (by omega)
    rw [e, bind_ok, ← hd]
    by_cases h1 : len.val ≤ d.val
    · rw [ite_eq_left h1, ite_eq_left h1, core.result.Result.map, bind_ok]; exact .err rfl rfl
    · rw [ite_eq_right h1, ite_eq_right h1, core.result.Result.map]
      show Agree (Std.bind (Std.bind (ok ()) _) _) _ _ _
      rw [bind_ok, bind_ok]; exact .ok kept
  · rw [es, bind_ok, el]
    obtain ⟨d, e, hd⟩ := view.read.View.uint_eq ⟨v.mem, off⟩ size (by omega) (by show off.val + size.val ≤ v.mem.length; omega)
    have hd : d.val = (mem v.mem).uint off.val size.val := hd
    rw [e, bind_ok, bind_ok, ← hlen, ← hsize, ← hd]
    obtain ⟨y, ey, hy, -⟩ := ok_of_spec (U64.ShiftRight_spec d len (by omega))
    rw [Nat.shiftRight_eq_div_pow] at hy
    have pos : 0 < 2 ^ len.val := Nat.two_pow_pos _
    rw [ey, bind_ok]
    by_cases h1 : 2 ^ len.val ≤ d.val
    · have : 0 < y.val := hy ▸ Nat.div_pos h1 pos
      rw [ite_eq_right (fun h => by rw [h] at this; exact Nat.lt_irrefl 0 this), ite_eq_left h1, err_eq]
      exact .err rfl rfl
    · have : y.val = 0 := hy.trans (Nat.div_eq_of_lt (by omega))
      rw [ite_eq_left (UScalar.eq_of_val_eq this), ite_eq_right h1]; exact .ok kept

theorem disc_agree (h : Holds M v used) {size cases off : U32} (hs : size.val = 1 ∨ size.val = 2 ∨ size.val = 4)
    (hoff : off.val + size.val ≤ v.mem.length) (dst : U32) :
    Agree ((Visit I).disc v size cases off dst) (if cases.val ≤ (mem v.mem).uint off.val size.val then
        Spec.fail .badDiscriminant off.val else pure ((mem v.mem).uint off.val size.val)) used
      fun a b used' v' => a.val = b ∧ Kept M v.mem used' v' := by
  show Agree (view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.disc I v size cases off dst) _ _ _
  obtain ⟨d, hd, e⟩ := case_eq (m := v.mem) (off := off) (cases := cases) hs hoff
  rw [view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.disc, e, bind_ok, ← hd]
  by_cases h1 : cases.val ≤ d.val
  · rw [ite_eq_left h1, ite_eq_left h1]; exact .err rfl rfl
  · rw [ite_eq_right h1, ite_eq_right h1]; exact .ok ⟨rfl, h, rfl⟩

/-! ## Pointers -/

theorem max_bytes : view.MAX_BYTES = ok 268435455#u64 := by
  obtain ⟨x, e, hx, -⟩ := ok_of_spec (U64.ShiftLeft_IScalar_spec 1#u64 28#i32 (by decide) (by decide))
  have : x = 268435456#u64 := UScalar.eq_of_val_eq (by rw [hx, show (28#i32).toNat = 28 from rfl]; simp [U64.size, U64.numBits])
  rw [view.MAX_BYTES, e, bind_ok, this]; rfl

/-- The bytes that a pointer and a length name. -/
theorem slice_eq {m : Slice U8} {ptr n : U32} (h : ptr.val + n.val ≤ m.length) : ∃ s b : Slice U8,
    core.slice.index.Slice.index (core.slice.index.SliceIndexRangeFromUsizeSlice U8) m
      { start := UScalar.cast .Usize ptr } = ok s ∧
    core.slice.index.Slice.index (core.slice.index.SliceIndexRangeToUsizeSlice U8) s
      { «end» := UScalar.cast .Usize n } = ok b ∧
    b.val.map (fun b => UInt8.ofNat b.val) = (mem m).bytes ptr.val n.val := by
  obtain ⟨s, es, hs, ls⟩ := ok_of_spec (core.slice.index.SliceIndexRangeFromUsizeSlice.index.step_spec
    ⟨UScalar.cast .Usize ptr⟩ m (by show (UScalar.cast .Usize ptr).val ≤ _; rw [U32.cast_Usize_val_eq]; omega))
  simp only [U32.cast_Usize_val_eq] at hs ls
  obtain ⟨b, eb, hb, lb⟩ := ok_of_spec (core.slice.index.SliceIndexRangeToUsizeSlice.index.step_spec
    ⟨UScalar.cast .Usize n⟩ s (by show (UScalar.cast .Usize n).val ≤ _; rw [U32.cast_Usize_val_eq, ls]; omega))
  simp only [U32.cast_Usize_val_eq] at hb lb
  refine ⟨s, b, es, eb, ?_⟩
  rw [hb, hs, List.slice]
  refine List.ext_getElem ?_ fun i h₁ h₂ => ?_
  · have : m.val.length = m.length := rfl
    simp [Spec.Mem.bytes]; omega
  · simp only [List.length_map, List.length_take, List.length_drop] at h₁
    have : i < n.val := by omega
    have : ptr.val + i < m.val.length := by have : m.val.length = m.length := rfl; omega
    simp [Spec.Mem.bytes, mem, *]

theorem ascii_utf8 {b : List U8} (h : b.all fun b => b.val < 128) :
    (ByteArray.mk (b.map fun b => UInt8.ofNat b.val).toArray).validateUTF8 := by
  rw [ByteArray.validateUTF8_eq_true_iff]
  induction b with
  | nil => exact ByteArray.isValidUTF8_empty
  | cons x xs ih =>
    rw [List.all_cons, Bool.and_eq_true, decide_eq_true_iff] at h
    have hc : (Char.ofNat x.val).val.toNat = x.val := by
      rw [Char.ofNat, dite_eq_left (Or.inl (by omega))]; rfl
    have : [Char.ofNat x.val].utf8Encode = ByteArray.mk [UInt8.ofNat x.val].toArray := by
      rw [List.utf8Encode_singleton, String.utf8EncodeChar_eq_singleton]
      · apply ByteArray.ext
        rw [show (Char.ofNat x.val).val.toUInt8 = UInt8.ofNat x.val from UInt8.toNat_inj.1 (by
          rw [UInt32.toNat_toUInt8, hc, UInt8.toNat_ofNat'])]
        rfl
      · rw [Char.utf8Size, ite_eq_left (UInt32.le_iff_toNat_le.2 (by rw [hc]; exact Nat.le_of_lt_succ h.1))]
    rw [show ByteArray.mk ((x :: xs).map fun b => UInt8.ofNat b.val).toArray =
        [Char.ofNat x.val].utf8Encode ++ ByteArray.mk (xs.map fun b => UInt8.ofNat b.val).toArray by
      rw [this]; apply ByteArray.ext; simp]
    exact .append ByteArray.isValidUTF8_utf8Encode (ih h.2)

theorem fail_bind {α β} {c o} {f : α → Spec.Read β} : (Spec.fail c o >>= f) = Spec.fail c o := rfl

theorem ite_bind {α β} {c : Prop} [Decidable c] {x y : Spec.Read α} {f : α → Spec.Read β} :
    ((if c then x else y) >>= f) = if c then x >>= f else y >>= f := by split <;> rfl

theorem items_bind {m : Spec.Mem} {off size align : Nat} {f : Nat × Nat → Spec.Read β} :
    (Spec.items m off size align >>= f) =
      if Spec.maxBytes ≤ m.uint (off + 4) 4 * size then Spec.fail .tooLarge off
      else Spec.region m (m.uint off 4) (m.uint (off + 4) 4 * size) align >>= fun _ => f (m.uint off 4, m.uint (off + 4) 4) := by
  simp only [Spec.items, ite_bind, fail_bind, bind_assoc, pure_bind]

theorem items_eq {m : Spec.Mem} {off size align : Nat} : Spec.items m off size align =
    if Spec.maxBytes ≤ m.uint (off + 4) 4 * size then Spec.fail .tooLarge off
    else Spec.region m (m.uint off 4) (m.uint (off + 4) 4 * size) align >>= fun _ => pure (m.uint off 4, m.uint (off + 4) 4) :=
  (bind_pure _).symm.trans items_bind

/-- A region that is claimed is in the arena. -/
theorem region_within {m : Spec.Mem} {off n align : Nat} {used used' : Spec.Regions} {u : Unit}
    (h : Spec.region m off n align used = some (.ok (u, used'))) : off + n ≤ m.size ∧ off % align = 0 := by
  unfold Spec.region at h
  split at h; · cases h
  split at h; · cases h
  omega

/-- What is checked of a string. -/
def text (m : Spec.Mem) (off : Nat) : Spec.Read Unit := do
  let (ptr, n) ← Spec.items m off 1 1
  if ¬(ByteArray.mk (m.bytes ptr n).toArray).validateUTF8 then Spec.fail .badUtf8 ptr

theorem string_agree (h : Holds M v used) {off : U32} (hoff : off.val + 8 ≤ v.mem.length) (dst : U32) :
    Agree ((Visit I).string v off dst) (text (mem v.mem) off.val) used fun _ _ used' v' => Kept M v.mem used' v' := by
  show Agree (view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.string I v off dst) _ _ _
  obtain ⟨ptr, ep, hp⟩ := view_u32 (m := v.mem) (off := off) (k := 0#u32) (by show off.val + 0 + 4 ≤ _; omega)
  obtain ⟨n, en, hn⟩ := view_u32 (m := v.mem) (off := off) (k := 4#u32) (by show off.val + 4 + 4 ≤ _; omega)
  have hp : ptr.val = (mem v.mem).uint off.val 4 := hp
  have hn : n.val = (mem v.mem).uint (off.val + 4) 4 := hn
  rw [view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.string, ep, bind_ok, en, bind_ok, lift, bind_ok,
    max_bytes, bind_ok]
  rw [text, items_bind, ← hp, ← hn, Nat.mul_one]
  have cast : (UScalar.cast .U64 n).val = n.val := U32.cast_U64_val_eq n
  refine .ite (by show 268435455 < _ ↔ 2 ^ 28 ≤ _; omega) (fun _ => ?_) fun _ => ?_
  · rw [err_eq]; exact .err rfl rfl
  refine .bind (region_agree M h ptr n 1#u32 ⟨0, rfl⟩) (by raise) ?_
  rintro _ _ used' v' hr ⟨h', e⟩
  have hw := (region_within hr).1
  go_on
  obtain ⟨s, b, es, eb, hb⟩ := slice_eq (m := v'.mem) (ptr := ptr) (n := n) (by rw [e]; exact hw)
  have kept : Kept M v.mem used' v' := ⟨h', e⟩
  rw [lift, bind_ok, es, bind_ok, lift, bind_ok, eb, bind_ok, core.slice.ascii.SliceU8.is_ascii, bind_ok,
    core.str.converts.from_utf8, bind_ok, hb, e]
  dsimp only
  by_cases ha : (b.val.all fun b => b.val < 128) = true
  · have := ascii_utf8 ha
    rw [hb, e] at this
    rw [ite_eq_left ha, ite_eq_right (not_not.2 this)]; exact .ok kept
  · rw [ite_eq_right ha]
    by_cases hu : (ByteArray.mk ((mem v.mem).bytes ptr.val n.val).toArray).validateUTF8 = true
    · rw [ite_eq_left hu, ite_eq_right (not_not.2 hu)]
      show Agree (Std.bind (ok false) _) _ _ _
      rw [bind_ok]; exact .ok kept
    · rw [ite_eq_right hu, ite_eq_left hu]
      show Agree (Std.bind (ok true) _) _ _ _
      rw [bind_ok]
      show Agree (do let r2 ← view.valid.err Unit view.valid.Code.BadUtf8 ptr; ok (r2, v')) _ _ _
      rw [err_eq]; exact .err rfl rfl

theorem pointer_agree (h : Holds M v used) {x e : LayoutNode} {n ne : Spec.Node} (hx : Shows x n) (he : Shows e ne)
    (hk : n.kind ≠ .box) (ha : ∃ k, ne.align = 2 ^ k) (hs : ne.size < Spec.maxBytes) {off : U32}
    (hoff : off.val + 8 ≤ v.mem.length) (dst : U32) :
    Agree ((Visit I).pointer v x e off dst) (Spec.items (mem v.mem) off.val ne.size ne.align) used
      fun a b used' v' => (∃ p len : U32, a = some (p, p, len) ∧ p.val = b.1 ∧ len.val = b.2 ∧ p.val + len.val * ne.size ≤ v.mem.length) ∧
        Kept M v.mem used' v' := by
  show Agree (view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.pointer I v x e off dst) _ _ _
  obtain ⟨ptr, ep, hp⟩ := view_u32 (m := v.mem) (off := off) (k := 0#u32) (by show off.val + 0 + 4 ≤ _; omega)
  obtain ⟨len, el, hl⟩ := view_u32 (m := v.mem) (off := off) (k := 4#u32) (by show off.val + 4 + 4 ≤ _; omega)
  have hp : ptr.val = (mem v.mem).uint off.val 4 := hp
  have hl : len.val = (mem v.mem).uint (off.val + 4) 4 := hl
  obtain ⟨k, ek, hkk⟩ := hx.kind
  obtain ⟨size, es, hsize⟩ := he.size
  obtain ⟨align, ea, halign⟩ := he.align
  rw [view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.pointer, ep, bind_ok, ek, bind_ok, bind_of_eq (a := false)
    (by cases k <;> first | rfl | exact absurd hkk.symm hk), ite_eq_right (by decide), el, bind_ok, lift, bind_ok, es,
    bind_ok, lift, bind_ok]
  have small : len.val * size.val ≤ (2 ^ 32 - 1) * 2 ^ 28 :=
    Nat.mul_le_mul (by scalar_tac) (by rw [hsize]; exact Nat.le_of_lt hs)
  obtain ⟨bytes, eb, hb⟩ := ok_of_spec (U64.mul_spec (x := UScalar.cast .U64 len) (y := UScalar.cast .U64 size)
    (by rw [U32.cast_U64_val_eq, U32.cast_U64_val_eq]; scalar_tac))
  rw [U32.cast_U64_val_eq, U32.cast_U64_val_eq] at hb
  rw [eb, bind_ok, max_bytes, bind_ok, items_eq, ← hp, ← hl, ← hsize, ← hb]
  refine .ite (by show 268435455 < _ ↔ 2 ^ 28 ≤ _; omega) (fun _ => ?_) fun hlt => ?_
  · rw [err_eq]; exact .err rfl rfl
  have hlt : bytes.val ≤ 268435455 := Nat.le_of_not_lt hlt
  have hc : (UScalar.cast .U32 bytes).val = bytes.val := by
    rw [UScalar.cast_val_eq]; exact Nat.mod_eq_of_lt (by show _ < 2 ^ 32; omega)
  rw [lift, bind_ok, ea, bind_ok, ← hc, ← halign]
  refine .bind (region_agree M h ptr _ align (halign ▸ ha)) (by raise) ?_
  rintro _ _ used' v' hr ⟨h', e⟩
  have hw := (region_within hr).1
  rw [hc, hb] at hw
  go_on
  exact .ok ⟨⟨ptr, len, rfl, rfl, rfl, hw⟩, h', e⟩

/-- What is checked of a box: the offset of its target. -/
def boxed (m : Spec.Mem) (off size align : Nat) : Spec.Read Nat := do
  let ptr := m.uint off 4
  if ptr = 0 then Spec.fail .nullBox off
  Spec.region m ptr size align
  return ptr

theorem boxed_agree (h : Holds M v used) {x e : LayoutNode} {n ne : Spec.Node} (hx : Shows x n) (he : Shows e ne)
    (hk : n.kind = .box) (ha : ∃ k, ne.align = 2 ^ k) {off : U32}
    (hoff : off.val + 4 ≤ v.mem.length) (dst : U32) :
    Agree ((Visit I).pointer v x e off dst) (boxed (mem v.mem) off.val ne.size ne.align) used
      fun a b used' v' => (∃ p : U32, a = some (p, p, 1#u32) ∧ p.val = b ∧ p.val + ne.size ≤ v.mem.length) ∧
        Kept M v.mem used' v' := by
  show Agree (view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.pointer I v x e off dst) _ _ _
  obtain ⟨ptr, ep, hp⟩ := view_u32 (m := v.mem) (off := off) (k := 0#u32) (by show off.val + 0 + 4 ≤ _; omega)
  have hp : ptr.val = (mem v.mem).uint off.val 4 := hp
  obtain ⟨k, ek, hkk⟩ := hx.kind
  obtain ⟨size, es, hsize⟩ := he.size
  obtain ⟨align, ea, halign⟩ := he.align
  rw [view.valid.Validator.Insts.LazeViewWalkVisitMValidateError.pointer, ep, bind_ok, ek, bind_ok, bind_of_eq (a := true)
    (by cases k <;> first | rfl | exact absurd (hkk.trans hk) (by decide)), ite_eq_left rfl]
  simp only [boxed, fail_bind, ← hp, ← hsize, ← halign]
  refine .ite ⟨fun h => by rw [h]; rfl, fun h => UScalar.eq_of_val_eq h⟩ (fun _ => ?_) fun _ => ?_
  · rw [err_eq]; exact .err rfl rfl
  rw [es, bind_ok, ea, bind_ok]
  refine .bind (region_agree M h ptr size align (halign ▸ ha)) (by raise) ?_
  rintro _ _ used' v' hr ⟨h', e⟩
  go_on
  exact .ok ⟨⟨ptr, rfl, rfl, (region_within hr).1⟩, h', e⟩

end laze
