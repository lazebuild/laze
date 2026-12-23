import Proofs.Elem
import Proofs.Has

/-! The views of `crates/laze/src/view/read.rs`: each reads the value that the spec reads. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.read (View Elem Iter FixedList Boxed Opt Pair Map)
open Spec (Schemas Node Value Form)

/-- `E` reads the type `t`. Its size and alignment are those of the type, and where the value is `x` it makes a view `a`
of which `is a x` holds. -/
structure Reader {T : Type} (l : Schemas) (E : Elem T) (t : Spec.Ty) (is : T → Value → Prop) : Prop where
  node : ∃ n size align, l.node t = some n ∧ n.kind.hasValues ∧ E.SIZE = ok size ∧ size.val = n.size ∧
    E.ALIGN = ok align ∧ align.val = n.align
  of : ∀ {w x}, Has l t w x → ∃ a, E.of w = ok a ∧ is a x

/-- The type `t` has values, of this form. Their parts are types of the schema at `place`. -/
def Forms (l : Schemas) (t : Spec.Ty) (place : Nat) (form : Form) : Prop :=
  ∃ n d i, l.node t = some n ∧ n.kind.hasValues ∧ l.Ends t ⟨place, i⟩ d form

theorem form_flags {l : Schemas} {p : Nat} {n : Node} (h : l.build p n = some n) {count : Nat} (hf : n.form = some (.flags count)) :
    count ≤ 32 := by
  unfold Node.form at hf
  split at hf
  · split at hf <;> simp [Option.map_eq_some_iff] at hf
  · split at hf <;> cases hf
    exact flags_le h ‹_› ‹_›
  · split at hf <;> simp at hf
    split at hf <;> cases hf
  all_goals cases hf

theorem uint_testBit {m : Spec.Mem} {off n i : Nat} :
    (m.uint off n).testBit i = if i < 8 * n then (m.byte (off + i / 8)).toNat.testBit (i % 8) else false := by
  induction n generalizing off i with
  | zero => simp [Spec.Mem.uint]
  | succ n ih =>
    rw [Spec.Mem.uint, Nat.add_comm, show 256 = 2 ^ 8 from rfl, Nat.testBit_two_pow_mul_add _ (m.byte off).toNat_lt, ih]
    by_cases h : i < 8
    · rw [ite_eq_left h, ite_eq_left (by omega), Nat.div_eq_of_lt h, Nat.mod_eq_of_lt h]; rfl
    · rw [ite_eq_right h, show off + 1 + (i - 8) / 8 = off + i / 8 by omega, show (i - 8) % 8 = i % 8 by omega]
      by_cases h' : i < 8 * (n + 1)
      · rw [ite_eq_left (by omega), ite_eq_left h']
      · rw [ite_eq_right (by omega), ite_eq_right h']

theorem byte_testBit {b s : U8} {k : Nat} (hk : k < 8) (hs : s.val = (1 <<< k) % U8.size) : (b &&& s != 0#u8) = b.val.testBit k := by
  have hs : s.val = 2 ^ k := by
    rw [hs, Nat.one_shiftLeft]
    exact Nat.mod_eq_of_lt (by simp only [U8.size, U8.numBits]; exact Nat.pow_lt_pow_right (by decide) hk)
  have hv : (b &&& s).val = (b.val.testBit k).toNat * 2 ^ k := by
    rw [UScalar.val_and, hs, Nat.and_two_pow]
  rw [Bool.eq_iff_iff, bne_iff_ne]
  cases h : b.val.testBit k with
  | false =>
    rw [h] at hv
    have : b &&& s = 0#u8 := UScalar.eq_of_val_eq (by rw [hv]; simp)
    simp [this]
  | true =>
    rw [h] at hv
    refine ⟨fun _ => rfl, fun _ h => ?_⟩
    rw [h] at hv
    simp at hv

/-- A list is empty where its length is 0. -/
theorem zero_isEmpty {α : Type} {n : U32} {xs : List α} (h : n.val = xs.length) : decide (n = 0#u32) = xs.isEmpty := by
  rw [Bool.eq_iff_iff, decide_eq_true_iff, List.isEmpty_iff, ← List.length_eq_zero_iff, ← h]
  exact ⟨fun h => h ▸ rfl, fun h => UScalar.eq_of_val_eq h⟩

theorem byte_bool {b : U8} (h : b.val ≤ 1) : (b != 0#u8).toNat = b.val := by
  by_cases h' : b = 0#u8
  · subst h'; rfl
  · have : b.val ≠ 0 := fun h => h' (UScalar.eq_of_val_eq h)
    rw [bne_iff_ne.2 h', Bool.toNat_true]; omega

section
variable {l : Schemas} {t : Spec.Ty} {place : Nat} {T : Type} {E : Elem T} {is : T → Value → Prop}

theorem Forms.node (wf : l.WellFormed) {form : Form} (h : Forms l t place form) : ∃ n d i, l.node t = some n ∧ n.kind.hasValues ∧
    l.Ends t ⟨place, i⟩ d form ∧ d.Parts l place form ∧ d.size = n.size ∧ d.align = n.align ∧ l.build place d = some d := by
  obtain ⟨n, d, i, hn, values, ends⟩ := h
  obtain ⟨_, _, _, data, hd, hf, parts, size, align, -⟩ := wf.ends hn values
  cases ends.1.symm.trans data
  cases ends.2.symm.trans hf
  exact ⟨n, d, i, hn, values, ends, parts, size, align, wf.build hd⟩

/-- A reader of a type whose size and alignment are `size` and `align`. -/
theorem Reader.mk' (wf : l.WellFormed) {form : Form} (h : Forms l t place form) {size align : U32} (es : E.SIZE = ok size)
    (ea : E.ALIGN = ok align) (hs : ∀ d : Node, d.Parts l place form → d.size = size.val ∧ d.align = align.val)
    (of : ∀ {w x d i}, Has l t w x → l.Ends t ⟨place, i⟩ d form → w.off.val + size.val ≤ w.mem.length → ∃ a, E.of w = ok a ∧ is a x) :
    Reader l E t is := by
  obtain ⟨n, d, i, hn, values, ends, parts, hsize, halign, -⟩ := h.node wf
  have := hs d parts
  refine ⟨⟨n, size, align, hn, values, es, by omega, ea, by omega⟩, fun h => of h ends ?_⟩
  have := (h.parts wf ends).2
  omega

/-! ## Numbers -/

theorem reader_u8 (wf : l.WellFormed) (h : Forms l t place (.bits 1)) :
    Reader l U8.Insts.LazeViewReadElem t fun a x => x = .bits a.val := by
  refine .mk' wf h (size := 1#u32) (align := 1#u32) (by simp [U8.Insts.LazeViewReadElem.SIZE]) (by simp [U8.Insts.LazeViewReadElem.ALIGN])
    (fun d parts => ⟨parts.1, parts.2.1⟩) fun h ends within => ⟨_, view.read.View.u8_eq _ 0#u32 (by exact within), ?_⟩
  rw [h.bits ends]
  show _ = Value.bits _
  rw [uint_one]; rfl

theorem reader_u16 (wf : l.WellFormed) (h : Forms l t place (.bits 2)) :
    Reader l U16.Insts.LazeViewReadElem t fun a x => x = .bits a.val := by
  refine .mk' wf h (size := 2#u32) (align := 2#u32) (by simp [U16.Insts.LazeViewReadElem.SIZE]) (by simp [U16.Insts.LazeViewReadElem.ALIGN])
    (fun d parts => ⟨parts.1, parts.2.1⟩) fun h ends within => ⟨_, view.read.View.u16_eq _ 0#u32 (by exact within), ?_⟩
  rw [h.bits ends, u16At_val]; rfl

theorem reader_u32 (wf : l.WellFormed) (h : Forms l t place (.bits 4)) :
    Reader l U32.Insts.LazeViewReadElem t fun a x => x = .bits a.val := by
  refine .mk' wf h (size := 4#u32) (align := 4#u32) (by simp [U32.Insts.LazeViewReadElem.SIZE]) (by simp [U32.Insts.LazeViewReadElem.ALIGN])
    (fun d parts => ⟨parts.1, parts.2.1⟩) fun h ends within => ⟨_, view.read.View.u32_eq _ 0#u32 (by exact within), ?_⟩
  rw [h.bits ends, u32At_val]; rfl

theorem reader_u64 (wf : l.WellFormed) (h : Forms l t place (.bits 8)) :
    Reader l U64.Insts.LazeViewReadElem t fun a x => x = .bits a.val := by
  refine .mk' wf h (size := 8#u32) (align := 8#u32) (by simp [U64.Insts.LazeViewReadElem.SIZE]) (by simp [U64.Insts.LazeViewReadElem.ALIGN])
    (fun d parts => ⟨parts.1, parts.2.1⟩) fun h ends within => ⟨_, view.read.View.u64_eq _ 0#u32 (by exact within), ?_⟩
  rw [h.bits ends, u64At_val]; rfl

/-- `a` is the integer of `size` bytes in two's complement whose bits are `x`. -/
def IsSigned (size : Nat) (a : Int) (x : Value) : Prop := ∃ n, x = .bits n ∧ a = Spec.signed size n

theorem reader_s8 (wf : l.WellFormed) (h : Forms l t place (.bits 1)) :
    Reader l I8.Insts.LazeViewReadElem t fun a x => IsSigned 1 a.val x := by
  refine .mk' wf h (size := 1#u32) (align := 1#u32) (by simp [I8.Insts.LazeViewReadElem.SIZE]) (by simp [I8.Insts.LazeViewReadElem.ALIGN])
    (fun d parts => ⟨parts.1, parts.2.1⟩) fun {w _ _ _} h ends within => ⟨_, bind_of_eq (view.read.View.u8_eq _ 0#u32 (by exact within)), ?_⟩
  refine ⟨_, h.bits ends, (hcast_val (size := 1) (by decide) (by scalar_tac) rfl).trans ?_⟩
  rw [← uint_one]; rfl

theorem reader_s16 (wf : l.WellFormed) (h : Forms l t place (.bits 2)) :
    Reader l I16.Insts.LazeViewReadElem t fun a x => IsSigned 2 a.val x := by
  refine .mk' wf h (size := 2#u32) (align := 2#u32) (by simp [I16.Insts.LazeViewReadElem.SIZE]) (by simp [I16.Insts.LazeViewReadElem.ALIGN])
    (fun d parts => ⟨parts.1, parts.2.1⟩) fun {w _ _ _} h ends within => ⟨_, bind_of_eq (view.read.View.u16_eq _ 0#u32 (by exact within)), ?_⟩
  refine ⟨_, h.bits ends, (hcast_val (size := 2) (by decide) (by scalar_tac) rfl).trans ?_⟩
  rw [u16At_val]; rfl

theorem reader_s32 (wf : l.WellFormed) (h : Forms l t place (.bits 4)) :
    Reader l I32.Insts.LazeViewReadElem t fun a x => IsSigned 4 a.val x := by
  refine .mk' wf h (size := 4#u32) (align := 4#u32) (by simp [I32.Insts.LazeViewReadElem.SIZE]) (by simp [I32.Insts.LazeViewReadElem.ALIGN])
    (fun d parts => ⟨parts.1, parts.2.1⟩) fun {w _ _ _} h ends within => ⟨_, bind_of_eq (view.read.View.u32_eq _ 0#u32 (by exact within)), ?_⟩
  refine ⟨_, h.bits ends, (hcast_val (size := 4) (by decide) (by scalar_tac) rfl).trans ?_⟩
  rw [u32At_val]; rfl

theorem reader_s64 (wf : l.WellFormed) (h : Forms l t place (.bits 8)) :
    Reader l I64.Insts.LazeViewReadElem t fun a x => IsSigned 8 a.val x := by
  refine .mk' wf h (size := 8#u32) (align := 8#u32) (by simp [I64.Insts.LazeViewReadElem.SIZE]) (by simp [I64.Insts.LazeViewReadElem.ALIGN])
    (fun d parts => ⟨parts.1, parts.2.1⟩) fun {w _ _ _} h ends within => ⟨_, bind_of_eq (view.read.View.u64_eq _ 0#u32 (by exact within)), ?_⟩
  refine ⟨_, h.bits ends, (hcast_val (size := 8) (by decide) (by scalar_tac) rfl).trans ?_⟩
  rw [u64At_val]; rfl

theorem reader_bool (wf : l.WellFormed) (h : Forms l t place .bool) :
    Reader l Bool.Insts.LazeViewReadElem t fun a x => x = .bits a.toNat := by
  refine .mk' wf h (size := 1#u32) (align := 1#u32) (by simp [Bool.Insts.LazeViewReadElem.SIZE]) (by simp [Bool.Insts.LazeViewReadElem.ALIGN])
    (fun d parts => parts) fun h ends within => ⟨_, bind_of_eq (view.read.View.u8_eq _ 0#u32 (by exact within)), ?_⟩
  obtain ⟨rfl, le⟩ := h.bool ends
  rw [uint_one] at le ⊢
  exact congrArg Value.bits (byte_bool le).symm

theorem reader_char (wf : l.WellFormed) (h : Forms l t place .char) :
    Reader l Char.Insts.LazeViewReadElem t fun a x => x = .bits a.toNat := by
  refine .mk' wf h (size := 4#u32) (align := 4#u32) (by simp [Char.Insts.LazeViewReadElem.SIZE]) (by simp [Char.Insts.LazeViewReadElem.ALIGN])
    (fun d parts => parts) fun {w _ _ _} h ends within => ?_
  obtain ⟨rfl, valid⟩ := h.char ends
  refine ⟨Char.ofNat ((mem w.mem).uint w.off.val 4), ?_, by simp [Char.ofNat, valid, Char.toNat, Char.ofNatAux]⟩
  show Std.bind (view.read.View.u32 w 0#u32) _ = _
  rw [view.read.View.u32_eq w 0#u32 (by exact within), bind_ok, core.char.methods.Char.from_u32, bind_ok, ite_eq_left (by rw [u32At_val]; exact valid),
    u32At_val]
  rfl

/-! ## Flags -/

/-- A flag of a flags type is a bit of its value. -/
theorem flag_eq (wf : l.WellFormed) {count : Nat} (h : Forms l t place (.flags count)) {w : View} {x : Value} (has : Has l t w x) :
    ∃ bits, x = .bits bits ∧ ∀ i : U32, i.val < count → view.read.View.flag w i = ok (bits.testBit i.val) := by
  obtain ⟨n, d, _, hn, values, ends, parts, -, -, build⟩ := h.node wf
  have within := (has.parts wf ends).2
  refine ⟨_, (has.flags ends).1, fun i hi => ?_⟩
  have room : i.val / 8 < d.size := by
    have := form_flags build ends.2
    rw [parts.1]; unfold Spec.flagsSize; split; · omega
    split <;> omega
  obtain ⟨q, eq, hq⟩ := ok_of_spec (U32.div_spec i (y := 8#u32) (by decide))
  obtain ⟨r, er, hr⟩ := ok_of_spec (U32.rem_spec i (y := 8#u32) (by decide))
  have hq : q.val = i.val / 8 := hq
  have hr : r.val = i.val % 8 := hr
  obtain ⟨s, es, hs, -⟩ := ok_of_spec (U8.ShiftLeft_spec 1#u8 r (by show r.val < 8; omega))
  rw [view.read.View.flag, eq, bind_ok, view.read.View.u8_eq w q (by omega), bind_ok, er, bind_ok, es, bind_ok, lift, bind_ok]
  congr 1
  rw [uint_testBit, ite_eq_left (by omega), mem_byte, ← hq, ← hr]
  exact byte_testBit (by omega) hs

/-! ## Strings -/

/-- What a program reads of a string: its bytes, which are UTF-8. -/
def IsStr (s : view.read.Str) (x : Value) : Prop := ∃ b : Slice U8, x = .string (b.val.map fun b => UInt8.ofNat b.val) ∧
  view.read.Str.bytes s = ok b ∧ view.read.Str.as_str s = ok b ∧ (∃ n, view.read.Str.len s = ok n ∧ n.val = b.length) ∧ view.read.Str.is_empty s = ok b.val.isEmpty

theorem reader_str (wf : l.WellFormed) (h : Forms l t place .text) : Reader l view.read.Str.Insts.LazeViewReadElem t IsStr := by
  refine .mk' wf h (size := 8#u32) (align := 4#u32) (by simp [view.read.Str.Insts.LazeViewReadElem.SIZE])
    (by simp [view.read.Str.Insts.LazeViewReadElem.ALIGN]) (fun d parts => parts) fun {w _ _ _} h ends within => ⟨w, rfl, ?_⟩
  have within : w.off.val + 8 ≤ w.mem.length := within
  obtain ⟨rfl, inside, utf8⟩ := h.text ends
  have ep := view.read.View.u32_eq w 0#u32 (by show w.off.val + 0 + 4 ≤ _; omega)
  have en := view.read.View.u32_eq w 4#u32 (by show w.off.val + 4 + 4 ≤ _; omega)
  obtain ⟨s, b, es, eb, hb⟩ := slice_eq (m := w.mem) (ptr := u32At w.mem w.off.val) (n := u32At w.mem (w.off.val + 4)) (by simpa using inside)
  rw [u32At_val, u32At_val] at hb
  have bytes : view.read.Str.bytes w = ok b := by
    rw [view.read.Str.bytes]
    refine (bind_of_eq ep).trans ?_
    rw [lift, bind_ok]
    refine (bind_of_eq es).trans ((bind_of_eq en).trans ?_)
    rw [lift, bind_ok]; exact eb
  have len : (u32At w.mem (w.off.val + 4)).val = b.length := by
    have := congrArg List.length hb
    simpa [Spec.Mem.bytes, Slice.length] using this.symm
  refine ⟨b, by rw [hb], bytes, ?_, ⟨_, en, len⟩, ?_⟩
  · rw [view.read.Str.as_str, bytes, bind_ok, core.str.converts.from_utf8, bind_ok, ite_eq_left (by rw [hb]; exact utf8)]; rfl
  · rw [view.read.Str.is_empty]
    refine (bind_of_eq en).trans (congrArg ok ?_)
    exact zero_isEmpty len

/-! ## Lists -/

/-- What an iterator gives, in order. -/
inductive Yields (E : Elem T) : Iter T → List T → Prop
  | nil {it} : Iter.Insts.CoreIterTraitsIteratorIterator.next E it = ok (none, it) → Yields E it []
  | cons {it it' a items} : Iter.Insts.CoreIterTraitsIteratorIterator.next E it = ok (some a, it') → Yields E it' items → Yields E it (a :: items)

/-- What a program reads of the elements `xs`: how many there are, each one by its index, and all of them in order. -/
structure IsItems (E : Elem T) (is : T → Value → Prop) (xs : List Value) (len : Result U32) (is_empty : Result Bool)
    (get : U32 → Result T) (iter : Result (Iter T)) : Prop where
  len : ∃ n, len = ok n ∧ n.val = xs.length
  is_empty : is_empty = ok xs.isEmpty
  get (i : U32) (hi : i.val < xs.length) : ∃ a, get i = ok a ∧ is a xs[i.val]
  iter : ∃ it items, iter = ok it ∧ Yields E it items ∧ List.Forall₂ is items xs

/-- The elements of a reader, by the size that it says. -/
theorem Elems.has (h : Elems l t m ptr xs) (r : Reader l E t is) : ∃ size, E.SIZE = ok size ∧
    ptr + xs.length * size.val ≤ m.length ∧ ∀ i (hi : i < xs.length) (off : U32), off.val = ptr + i * size.val → Has l t ⟨m, off⟩ xs[i] := by
  obtain ⟨n, size, _, hn, values, es, hs, -⟩ := r.node
  obtain ⟨e, he, -, within, get⟩ := h.within
  cases hn.symm.trans he
  refine ⟨size, es, by rw [hs]; exact within, fun i hi off ho => ⟨h.small, ⟨n, he, values, ?_⟩, ?_⟩⟩
  · have := Nat.mul_le_mul_right n.size (Nat.succ_le_of_lt hi)
    rw [Nat.succ_mul] at this
    show off.val + n.size ≤ m.length
    rw [ho, hs]; omega
  · show ∃ level, Gets (Spec.value l (mem m) t off.val level) _
    rw [ho, hs]; exact get i hi

theorem yields (r : Reader l E t is) {m : Slice U8} {size : U32} (es : E.SIZE = ok size) (small : m.length ≤ U32.max) {xs : List Value} {next left : U32}
    (len : left.val = xs.length) (within : next.val + xs.length * size.val ≤ m.length)
    (has : ∀ i (hi : i < xs.length) (off : U32), off.val = next.val + i * size.val → Has l t ⟨m, off⟩ xs[i]) :
    ∃ items, Yields E ⟨m, next, left, ()⟩ items ∧ List.Forall₂ is items xs := by
  induction xs generalizing next left with
  | nil =>
    have : left = 0#u32 := UScalar.eq_of_val_eq len
    exact ⟨[], .nil (by rw [Iter.Insts.CoreIterTraitsIteratorIterator.next, ite_eq_left this]), .nil⟩
  | cons x xs ih =>
    have len : left.val = xs.length + 1 := len
    have within : next.val + (xs.length + 1) * size.val ≤ m.length := within
    rw [Nat.succ_mul] at within
    obtain ⟨a, ea, ha⟩ := r.of (has 0 (by simp) next (by simp))
    obtain ⟨n, en, hn⟩ := ok_of_spec (U32.add_spec (x := next) (y := size) (by omega))
    obtain ⟨k, ek, hk, -⟩ := ok_of_spec (U32.sub_spec (x := left) (y := 1#u32) (by show 1 ≤ left.val; omega))
    have hk : k.val = left.val - 1 := hk
    obtain ⟨items, ys, each⟩ := ih (next := n) (left := k) (by omega) (by omega) fun i hi off ho => has (i + 1) (Nat.succ_lt_succ hi) off (by
      rw [ho, hn, Nat.succ_mul]; omega)
    refine ⟨a :: items, .cons ?_ ys, .cons ha each⟩
    rw [Iter.Insts.CoreIterTraitsIteratorIterator.next, ite_eq_right (show ¬left = 0#u32 from fun h => by rw [h] at len; exact absurd len (by simp)), ea, bind_ok, es, bind_ok, en, bind_ok, ek, bind_ok]

/-- The iterator over `len` elements from `first` on. -/
theorem iter_new (h : Elems l t m first.val xs) (r : Reader l E t is) {len : U32} (hlen : len.val = xs.length) :
    ∃ it items, Iter.new E m first len = ok it ∧ Yields E it items ∧ List.Forall₂ is items xs := by
  obtain ⟨size, es, within, has⟩ := h.has r
  have small := h.small
  obtain ⟨items, ys, each⟩ := yields r es small hlen within has
  obtain ⟨a, ea, ha⟩ := ok_of_spec (U64.mul_spec (x := UScalar.cast .U64 len) (y := UScalar.cast .U64 size)
    (by rw [U32.cast_U64_val_eq, U32.cast_U64_val_eq]; scalar_tac))
  obtain ⟨b, eb, hb⟩ := ok_of_spec (U64.add_spec (x := UScalar.cast .U64 first) (y := a)
    (by rw [ha, U32.cast_U64_val_eq, U32.cast_U64_val_eq, U32.cast_U64_val_eq]; scalar_tac))
  rw [ha, U32.cast_U64_val_eq, U32.cast_U64_val_eq, U32.cast_U64_val_eq] at hb
  have max : (UScalar.cast .U64 core.num.U32.MAX).val = U32.max := by rw [U32.cast_U64_val_eq]; simp [U32.max, U32.rMax, U32.numBits]
  refine ⟨⟨m, first, len, ()⟩, items, ?_, ys, each⟩
  rw [Iter.new, lift, bind_ok, lift, bind_ok, es, bind_ok, lift, bind_ok, ea, bind_ok, eb, bind_ok, lift, bind_ok, massert,
    ite_eq_left (show b ≤ UScalar.cast .U64 core.num.U32.MAX from (show b.val ≤ _ by rw [max, hb, hlen]; omega)), bind_ok]

/-- What a program reads of a list. -/
def IsList (E : Elem T) (is : T → Value → Prop) (a : view.read.List T) (x : Value) : Prop := ∃ xs, x = .list xs ∧
  IsItems E is xs (view.read.List.len E a) (view.read.List.is_empty E a) (view.read.List.get E a) (view.read.List.iter E a)

theorem list_items (r : Reader l E t is) {w : View} {xs : List Value} (within : w.off.val + 8 ≤ w.mem.length)
    (len : xs.length = (mem w.mem).uint (w.off.val + 4) 4) (elems : Elems l t w.mem ((mem w.mem).uint w.off.val 4) xs) :
    IsItems E is xs (view.read.List.len E (w, ())) (view.read.List.is_empty E (w, ())) (view.read.List.get E (w, ()))
      (view.read.List.iter E (w, ())) := by
  have small := elems.small
  have ep := view.read.View.u32_eq w 0#u32 (by show w.off.val + 0 + 4 ≤ _; omega)
  have en := view.read.View.u32_eq w 4#u32 (by show w.off.val + 4 + 4 ≤ _; omega)
  have elems : Elems l t w.mem (u32At w.mem (w.off.val + (0#u32).val)).val xs := by rw [u32At_val]; exact elems
  have hn : (u32At w.mem (w.off.val + (4#u32).val)).val = xs.length := by rw [u32At_val, len]; rfl
  refine ⟨⟨_, en, hn⟩, ?_, fun i hi => ?_, ?_⟩
  · show Std.bind (view.read.List.len E (w, ())) _ = _
    exact (bind_of_eq (show view.read.List.len E (w, ()) = _ from en)).trans (congrArg ok (zero_isEmpty hn))
  · obtain ⟨size, es, within, has⟩ := elems.has r
    have := Nat.mul_le_mul_right size.val (Nat.le_of_lt hi)
    obtain ⟨off, ho, e⟩ := list_get (i := i) ep en es (by omega) (by omega)
    rw [e]; exact r.of (has i.val hi off ho)
  · obtain ⟨it, items, e, h⟩ := iter_new elems r hn
    refine ⟨it, items, ?_, h⟩
    show Std.bind (view.read.View.u32 w 0#u32) _ = _
    rw [ep, bind_ok, show view.read.List.len E (w, ()) = _ from en, bind_ok]; exact e

theorem reader_list (wf : l.WellFormed) {i : Nat} (h : Forms l t place (.list i)) (r : Reader l E ⟨place, i⟩ is) :
    Reader l (view.read.List.Insts.LazeViewReadElem E) t (IsList E is) := by
  refine .mk' wf h (size := 8#u32) (align := 4#u32) (by simp [view.read.List.Insts.LazeViewReadElem.SIZE])
    (by simp [view.read.List.Insts.LazeViewReadElem.ALIGN]) (fun d parts => ⟨parts.1, parts.2.1⟩) fun {w _ _ _} h ends within => ⟨(w, ()), rfl, ?_⟩
  obtain ⟨xs, rfl, len, elems⟩ := h.list wf ends
  exact ⟨xs, rfl, list_items r within len elems⟩

/-- The elements of a list of bytes are the bytes themselves. -/
theorem elems_bytes {m : Slice U8} {ptr n : U32} {xs : List Value} (h : Elems l t m ptr.val xs)
    (r : Reader l U8.Insts.LazeViewReadElem t fun a x => x = .bits a.val) (hn : n.val = xs.length) : ∃ s b : Slice U8,
    core.slice.index.Slice.index (core.slice.index.SliceIndexRangeFromUsizeSlice U8) m { start := UScalar.cast .Usize ptr } = ok s ∧
    core.slice.index.Slice.index (core.slice.index.SliceIndexRangeToUsizeSlice U8) s { «end» := UScalar.cast .Usize n } = ok b ∧
    xs = b.val.map fun b => .bits b.val := by
  obtain ⟨size, es, within, has⟩ := h.has r
  have small := h.small
  have hs : size.val = 1 := by
    have : U8.Insts.LazeViewReadElem.SIZE = size := ok_inj es
    rw [← this]; simp [U8.Insts.LazeViewReadElem.SIZE]
  rw [hs, Nat.mul_one] at within
  obtain ⟨s, b, es, eb, hb⟩ := slice_eq (m := m) (ptr := ptr) (n := n) (by omega)
  have len : b.val.length = xs.length := by simpa [Spec.Mem.bytes, hn] using congrArg List.length hb
  refine ⟨s, b, es, eb, List.ext_getElem (by simp [len]) fun i hi hi' => ?_⟩
  have hi'' : i < b.val.length := len ▸ hi
  obtain ⟨off, eo, ho⟩ := ok_of_spec (U32.add_spec (x := ptr) (y := UScalar.ofNat i (by scalar_tac)) (by simp; omega))
  have ho : off.val = ptr.val + i := by simpa using ho
  obtain ⟨a, ea, ha⟩ := r.of (has i hi off (by rw [hs, ho, Nat.mul_one]))
  have ea' : U8.Insts.LazeViewReadElem.of ⟨m, off⟩ = _ := view.read.View.u8_eq ⟨m, off⟩ 0#u32 (by show off.val + 0 + 1 ≤ m.length; omega)
  cases ok_inj (ea.symm.trans ea')
  rw [ha, List.getElem_map]
  have hb : UInt8.ofNat b.val[i].val = (mem m).byte (ptr.val + i) := by
    have := congrArg (·[i]?) hb
    simpa [Spec.Mem.bytes, hi'', show i < n.val by omega] using this
  have hb := congrArg UInt8.toNat hb
  rw [mem_byte, UInt8.toNat_ofNat', Nat.mod_eq_of_lt (show b.val[i].val < 2 ^ 8 from b.val[i].hBounds)] at hb
  show Value.bits m.val[off.val + 0]!.val = _
  rw [hb, ho]; rfl

/-- `bytes` of a list of bytes gives its elements. -/
theorem list_bytes (wf : l.WellFormed) {w : View} {x : Value} (h : Has l t w x) {t' : Spec.Ty} {d : Node} {i : Nat} (ends : l.Ends t t' d (.list i))
    (r : Reader l U8.Insts.LazeViewReadElem ⟨t'.place, i⟩ fun a x => x = .bits a.val) :
    ∃ b, view.read.ListAU8.bytes (w, ()) = ok b ∧ x = .list (b.val.map fun b => .bits b.val) := by
  have within := (h.parts wf ends).2
  obtain ⟨size, -⟩ := (h.parts wf ends).1
  obtain ⟨xs, rfl, len, elems⟩ := h.list wf ends
  have ep := view.read.View.u32_eq w 0#u32 (by show w.off.val + 0 + 4 ≤ _; omega)
  have en := view.read.View.u32_eq w 4#u32 (by show w.off.val + 4 + 4 ≤ _; omega)
  have elems : Elems l ⟨t'.place, i⟩ w.mem (u32At w.mem (w.off.val + (0#u32).val)).val xs := by rw [u32At_val]; exact elems
  obtain ⟨s, b, es, eb, hb⟩ := elems_bytes elems r (n := u32At w.mem (w.off.val + (4#u32).val)) (by rw [u32At_val, len]; rfl)
  refine ⟨b, ?_, congrArg Value.list hb⟩
  show Std.bind (View.u32 w 0#u32) _ = _
  rw [ep, bind_ok, lift, bind_ok, es, bind_ok, en, bind_ok, lift, bind_ok, eb]

/-- `bytes` of a fixed list of bytes gives its elements. -/
theorem fixed_list_bytes (wf : l.WellFormed) {w : View} {x : Value} (h : Has l t w x) {t' : Spec.Ty} {d : Node} {i : Nat} {N : U32}
    (ends : l.Ends t t' d (.array i N.val)) (r : Reader l U8.Insts.LazeViewReadElem ⟨t'.place, i⟩ fun a x => x = .bits a.val) :
    ∃ b, view.read.FixedListAU8N.bytes (N := N) (w, ()) = ok b ∧ x = .list (b.val.map fun b => .bits b.val) := by
  obtain ⟨xs, rfl, len, elems⟩ := h.array wf ends
  obtain ⟨s, b, es, eb, hb⟩ := elems_bytes elems r (n := N) len.symm
  refine ⟨b, ?_, congrArg Value.list hb⟩
  show Std.bind (lift (UScalar.cast .Usize w.off)) _ = _
  rw [lift, bind_ok, es, bind_ok, lift, bind_ok, eb]

/-- What a program reads of a list of a fixed length. -/
def IsFixedList {N : U32} (E : Elem T) (is : T → Value → Prop) (a : FixedList T N) (x : Value) : Prop := ∃ xs, x = .list xs ∧
  IsItems E is xs (FixedList.len E a) (FixedList.is_empty E a) (FixedList.get E a) (FixedList.iter E a)

theorem reader_fixed_list (wf : l.WellFormed) {i : Nat} {N : U32} (h : Forms l t place (.array i N.val)) (r : Reader l E ⟨place, i⟩ is) :
    Reader l (view.read.FixedList.Insts.LazeViewReadElem N E) t (IsFixedList E is) := by
  obtain ⟨e, size, align, he, values, es, hs, ea, ha⟩ := r.node
  obtain ⟨n, d, _, hn, _, ends, parts, dsize, dalign, _⟩ := h.node wf
  have small : N.val * size.val < 2 ^ 28 := by
    obtain ⟨-, e', he', hz, -⟩ := parts
    cases (Spec.part_eq_some.1 he').1.symm.trans he
    have := size_lt wf hn
    rw [hs, ← hz]; omega
  obtain ⟨total, et, ht⟩ := ok_of_spec (U32.mul_spec (x := N) (y := size) (by scalar_tac))
  refine .mk' wf h (size := total) (align := align) (by
    show view.read.FixedList.Insts.LazeViewReadElem.SIZE N E = _
    rw [view.read.FixedList.Insts.LazeViewReadElem.SIZE, es, bind_ok, et]) (by
    show view.read.FixedList.Insts.LazeViewReadElem.ALIGN N E = _
    rw [view.read.FixedList.Insts.LazeViewReadElem.ALIGN, ea]) (fun d parts => ?_) fun {w _ _ _} h ends within => ⟨(w, ()), rfl, ?_⟩
  · obtain ⟨-, e', he', hz, -, hl⟩ := parts
    cases (Spec.part_eq_some.1 he').1.symm.trans he
    exact ⟨by rw [ht, hs]; exact hz, by rw [ha]; exact hl⟩
  · obtain ⟨xs, rfl, len, elems⟩ := h.array wf ends
    refine ⟨xs, rfl, ⟨N, rfl, len.symm⟩, congrArg ok (zero_isEmpty len.symm), fun k hk => ?_, iter_new elems r len.symm⟩
    obtain ⟨size', es', within, has⟩ := elems.has r
    cases ok_inj (es.symm.trans es')
    have small := elems.small
    have := Nat.mul_le_mul_right size.val (Nat.le_of_lt hk)
    obtain ⟨o, eo, ho⟩ := ok_of_spec (U32.mul_spec (x := k) (y := size) (by omega))
    obtain ⟨w', ew, hm, hw⟩ := view.read.View.at_eq w o (by omega)
    show ∃ a, Std.bind (massert (k < N)) _ = _ ∧ _
    rw [massert, ite_eq_left (show k < N from (show k.val < N.val by omega)), bind_ok, es, bind_ok, eo, bind_ok, ew, bind_ok]
    obtain ⟨m, off⟩ := w'
    cases hm
    exact r.of (has k.val hk off (by rw [← ho]; exact hw))

/-! ## Boxes, options and pairs -/

/-- What a program reads of a box. -/
def IsBox (E : Elem T) (is : T → Value → Prop) (a : Boxed T) (x : Value) : Prop := ∃ y b, x = .box y ∧ Boxed.get E a = ok b ∧ is b y

theorem reader_box (wf : l.WellFormed) {i : Nat} (h : Forms l t place (.box i)) (r : Reader l E ⟨place, i⟩ is) :
    Reader l (view.read.Boxed.Insts.LazeViewReadElem E) t (IsBox E is) := by
  refine .mk' wf h (size := 4#u32) (align := 4#u32) (by simp [view.read.Boxed.Insts.LazeViewReadElem.SIZE])
    (by simp [view.read.Boxed.Insts.LazeViewReadElem.ALIGN]) (fun d parts => ⟨parts.1, parts.2.1⟩) fun {w _ _ _} h ends within => ⟨(w, ()), rfl, ?_⟩
  obtain ⟨y, rfl, has⟩ := h.box wf ends
  have ep := view.read.View.u32_eq w 0#u32 (by exact within)
  obtain ⟨b, eb, hb⟩ := r.of (has { w with off := u32At w.mem (w.off.val + (0#u32).val) } rfl (by rw [u32At_val]; rfl))
  exact ⟨y, b, rfl, (bind_of_eq ep).trans eb, hb⟩

/-- What a program reads of an option. -/
def IsOption (E : Elem T) (is : T → Value → Prop) (a : Opt T) (x : Value) : Prop :=
  (x = .case 0 none ∧ Opt.get E a = ok none) ∨ ∃ y b, x = .case 1 (some y) ∧ Opt.get E a = ok (some b) ∧ is b y

theorem reader_option (wf : l.WellFormed) {i : Nat} (h : Forms l t place (.cases [none, some i] 1 0)) (r : Reader l E ⟨place, i⟩ is) :
    Reader l (view.read.Opt.Insts.LazeViewReadElem E) t (IsOption E is) := by
  obtain ⟨e, size, align, he, values, es, hs, ea, ha⟩ := r.node
  obtain ⟨n, d, _, hn, _, ends, parts, dsize, dalign, _⟩ := h.node wf
  have sizes (d : Node) (parts : d.Parts l place (.cases [none, some i] 1 0)) :
      d.align = max 1 e.align ∧ d.size = Spec.roundUp (d.align + e.size) d.align := by
    obtain ⟨-, ps, hp, hl, hz⟩ := parts
    have hp : (l.part place i).bind (fun e => some [e]) = some ps := by simpa using hp
    rw [Spec.part_eq_some.2 ⟨he, values⟩] at hp
    cases hp
    simpa [Spec.largest] using And.intro hl hz
  obtain ⟨k, hk⟩ := align_pow wf he values
  obtain ⟨hl, hz⟩ := sizes d parts
  have pos := (wf.pos he values).2
  have small := size_lt wf hn
  have least := Spec.le_roundUp (n := d.align + e.size) (a := d.align) (by omega)
  obtain ⟨pay, ep, hp⟩ := max_eq 1#u32 align
  have hp : pay.val = d.align := by rw [hp, hl, ha]; rfl
  have payload : Opt.PAYLOAD E = ok pay := by rw [Opt.PAYLOAD, ea, bind_ok, ep]
  obtain ⟨s, eq, hq⟩ := ok_of_spec (U32.add_spec (x := pay) (y := size) (by scalar_tac))
  obtain ⟨total, et, ht⟩ := align_to_eq (n := s) (a := pay) ⟨k, by omega⟩ (by scalar_tac)
  refine .mk' wf h (size := total) (align := pay) (by
    show view.read.Opt.Insts.LazeViewReadElem.SIZE E = _
    rw [view.read.Opt.Insts.LazeViewReadElem.SIZE, payload, bind_ok, es, bind_ok, eq, bind_ok, et]) (by
    show view.read.Opt.Insts.LazeViewReadElem.ALIGN E = _
    rw [view.read.Opt.Insts.LazeViewReadElem.ALIGN, payload]) (fun d' parts' => ?_) fun {w _ _ _} h ends' within => ⟨(w, ()), rfl, ?_⟩
  · obtain ⟨hl', hz'⟩ := sizes d' parts'
    exact ⟨by rw [ht, hq, hp, hs, hz', hl', ← hl], by omega⟩
  · obtain ⟨y, rfl, case⟩ := h.cases wf ends'
    have hl' := (sizes _ (h.parts wf ends').1).1
    have room : w.off.val + (0#u32).val + 1 ≤ w.mem.length := by
      show w.off.val + 0 + 1 ≤ _
      rw [ht, hq, hp, hs] at within; omega
    have small := h.small
    have tag := view.read.View.u8_eq w 0#u32 room
    have hv : (mem w.mem).uint w.off.val 1 = w.mem.val[w.off.val + (0#u32).val]!.val := uint_one ..
    rw [hv] at case ⊢
    generalize w.mem.val[w.off.val + (0#u32).val]! = b at *
    have get : Opt.get E (w, ()) = if (b != 0#u8) = true then
        Std.bind (view.read.Opt.get.closure.Insts.CoreOpsFunctionFnOnceTupleT.call_once E w ()) fun value => ok (some value) else ok none := by
      show Std.bind (view.read.View.u8 w 0#u32) _ = _
      rw [tag, bind_ok, core.bool.Bool.then]
      rfl
    match hb : b.val, y with
    | 0, none =>
      have : b = 0#u8 := UScalar.eq_of_val_eq hb
      exact .inl ⟨rfl, by rw [get, this]; rfl⟩
    | 0, some _ => rw [hb] at case; exact case.elim
    | 1, none => rw [hb] at case; exact case.elim
    | 1, some y =>
      rw [hb] at case
      obtain ⟨w', ew, hm, hw⟩ := view.read.View.at_eq w pay (by rw [ht, hq, hp, hs] at within; omega)
      obtain ⟨a, eo, ho⟩ := r.of (case w' hm (by rw [hw, hp, hl', ← hl]))
      refine .inr ⟨y, a, rfl, ?_, ho⟩
      rw [get, ite_eq_left (by rw [bne_iff_ne]; intro h; rw [h] at hb; exact absurd hb (by decide)),
        view.read.Opt.get.closure.Insts.CoreOpsFunctionFnOnceTupleT.call_once, payload, bind_ok, ew, bind_ok, eo, bind_ok]
    | n + 2, _ => rw [hb] at case; simp at case

variable {K V : Type} {EK : Elem K} {EV : Elem V} {isK : K → Value → Prop} {isV : V → Value → Prop}

/-- What a program reads of a tuple of two. -/
def IsPair (EK : Elem K) (EV : Elem V) (isK : K → Value → Prop) (isV : V → Value → Prop) (a : Pair K V) (x : Value) : Prop :=
  ∃ k v x₁ x₂, x = .list [x₁, x₂] ∧ Pair.key EK EV a = ok k ∧ isK k x₁ ∧ Pair.value EK EV a = ok v ∧ isV v x₂

theorem reader_pair (wf : l.WellFormed) {k v : Spec.Field} (h : Forms l t place (.fields [k, v])) (rk : Reader l EK ⟨place, k.type⟩ isK)
    (rv : Reader l EV ⟨place, v.type⟩ isV) : Reader l (view.read.Pair.Insts.LazeViewReadElem EK EV) t (IsPair EK EV isK isV) := by
  obtain ⟨nk, ks, ka, hk, kvalues, eks, hks, eka, hka⟩ := rk.node
  obtain ⟨nv, vs, va, hv, vvalues, evs, hvs, eva, hva⟩ := rv.node
  obtain ⟨n, d, _, hn, _, ends, parts, dsize, dalign, _⟩ := h.node wf
  have kpos := (wf.pos hk kvalues).2
  have vpos := (wf.pos hv vvalues).2
  have zero : Spec.roundUp 0 nk.align = 0 := by
    rw [Spec.roundUp, Nat.zero_add, Nat.div_eq_of_lt (by omega), Nat.zero_mul]
  have sizes (d : Node) (parts : d.Parts l place (.fields [k, v])) : k.offset = 0 ∧ v.offset = Spec.roundUp nk.size nv.align ∧
      d.align = max nk.align nv.align ∧ d.size = Spec.roundUp (v.offset + nv.size) d.align := by
    obtain ⟨-, ps, hp, ho, hl, hz, -⟩ := parts
    simp only [List.mapM_cons, List.mapM_nil, Spec.part_eq_some.2 ⟨hk, kvalues⟩, Spec.part_eq_some.2 ⟨hv, vvalues⟩, Option.pure_def,
      Option.bind_eq_bind, Option.bind_some, Option.some.injEq] at hp
    subst hp
    simp only [Spec.offsets, List.map_cons, List.map_nil, List.cons.injEq, zero, Nat.zero_add, and_true] at ho hz
    refine ⟨ho.1, ho.2, ?_, by rw [hz, ho.2]⟩
    rw [hl]; simp only [Spec.largest, List.foldl_cons, List.foldl_nil]; omega
  obtain ⟨start, second, hl, hz⟩ := sizes d parts
  have small := size_lt wf hn
  obtain ⟨kp, hkp⟩ := align_pow wf hk kvalues
  obtain ⟨vp, hvp⟩ := align_pow wf hv vvalues
  have dpos : 1 ≤ d.align := by omega
  have kmost : nk.align ≤ 8 := wf.align_le hk kvalues
  have vmost : nv.align ≤ 8 := wf.align_le hv vvalues
  have kmin : nk.size ≤ v.offset := second ▸ Spec.le_roundUp vpos
  have least := Spec.le_roundUp (n := v.offset + nv.size) (a := d.align) dpos
  obtain ⟨sec, esec, hsec⟩ := align_to_eq (n := ks) (a := va) ⟨vp, by omega⟩ (by scalar_tac)
  have hsec : sec.val = v.offset := by rw [hsec, hks, hva, second]
  have esec : Pair.SECOND EK EV = ok sec := by rw [Pair.SECOND, eks, bind_ok, eva, bind_ok, esec]
  obtain ⟨al, eal, hal⟩ := max_eq ka va
  have hal : al.val = d.align := by rw [hal, hka, hva, hl]
  have eal : view.read.Pair.Insts.LazeViewReadElem.ALIGN EK EV = ok al := by
    rw [view.read.Pair.Insts.LazeViewReadElem.ALIGN, eka, bind_ok, eva, bind_ok, eal]
  obtain ⟨s, es, hs⟩ := ok_of_spec (U32.add_spec (x := sec) (y := vs) (by scalar_tac))
  obtain ⟨total, et, ht⟩ := align_to_eq (n := s) (a := al) (by
    rw [hal, hl]; rcases Nat.le_total nk.align nv.align with h | h
    · exact ⟨vp, by omega⟩
    · exact ⟨kp, by omega⟩) (by scalar_tac)
  have ht : total.val = d.size := by rw [ht, hs, hsec, hvs, hal, hz]
  refine .mk' wf h (size := total) (align := al) (by
    show view.read.Pair.Insts.LazeViewReadElem.SIZE EK EV = _
    rw [view.read.Pair.Insts.LazeViewReadElem.SIZE, esec, bind_ok, evs, bind_ok, es, bind_ok, eal, bind_ok, et]) eal
    (fun d' parts' => ?_) fun {w _ _ _} h ends' within => ⟨(w, ()), rfl, ?_⟩
  · obtain ⟨-, -, hl', hz'⟩ := sizes d' parts'
    exact ⟨by rw [ht, hz, hz', hl, hl'], by rw [hal, hl, hl']⟩
  · obtain ⟨xs, rfl, len, has⟩ := h.fields wf ends'
    have small := h.small
    match xs, len, has with
    | [x₁, x₂], _, has =>
      obtain ⟨a₁, e₁, h₁⟩ := rk.of (has 0 (by simp) (by simp) w rfl (by show _ = _ + k.offset; omega))
      obtain ⟨w', ew, hm, hw⟩ := view.read.View.at_eq w sec (by omega)
      obtain ⟨a₂, e₂, h₂⟩ := rv.of (has 1 (by simp) (by simp) w' hm (by show _ = _ + v.offset; omega))
      exact ⟨a₁, a₂, x₁, x₂, rfl, e₁, h₁, (bind_of_eq esec).trans ((bind_of_eq ew).trans e₂), h₂⟩

/-! ## Maps -/

/-- What a program reads of a map: the list of its entries. -/
def IsMap (EK : Elem K) (EV : Elem V) (isK : K → Value → Prop) (isV : V → Value → Prop) (a : view.read.Map K V) (x : Value) : Prop :=
  let E := view.read.Pair.Insts.LazeViewReadElem EK EV
  ∃ b, view.read.Map.entries EK EV a = ok b ∧ IsList E (IsPair EK EV isK isV) b x ∧ view.read.Map.len EK EV a = view.read.List.len E b ∧
    view.read.Map.is_empty EK EV a = view.read.List.is_empty E b ∧ view.read.Map.iter EK EV a = view.read.List.iter E b

theorem reader_map (wf : l.WellFormed) {i : Nat} (h : Forms l t place (.map i)) {k v : Spec.Field} (entry : Forms l ⟨place, i⟩ place (.fields [k, v]))
    (rk : Reader l EK ⟨place, k.type⟩ isK) (rv : Reader l EV ⟨place, v.type⟩ isV) :
    Reader l (view.read.Map.Insts.LazeViewReadElem EK EV) t (IsMap EK EV isK isV) := by
  refine .mk' wf h (size := 8#u32) (align := 4#u32) (by simp [view.read.Map.Insts.LazeViewReadElem.SIZE])
    (by simp [view.read.Map.Insts.LazeViewReadElem.ALIGN]) (fun d parts => ⟨parts.1, parts.2.1⟩) fun {w _ _ _} h ends within => ⟨(w, ()), rfl, ?_⟩
  obtain ⟨_, _, _, _, _, -, -, es, rfl, len, -, elems⟩ := h.map wf ends
  have items := list_items (reader_pair wf entry rk rv) within (by rw [List.length_reverse, List.length_map, len]) elems
  refine ⟨(w, ()), bind_ok .., ⟨_, rfl, items⟩, rfl, rfl, ?_⟩
  obtain ⟨it, _, e, -⟩ := items.iter
  refine Eq.trans ?_ e.symm
  refine (bind_of_eq (show view.read.Map.entries EK EV (w, ()) = ok (w, ()) from bind_ok ..)).trans ?_
  exact (bind_of_eq e).trans rfl

end
end laze
