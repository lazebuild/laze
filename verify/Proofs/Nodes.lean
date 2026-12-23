import Proofs.Read

/-! The nodes that Rust reads, against those of the spec. -/

open Aeneas Aeneas.Std Result

namespace laze
open formats.layout (NodeKind)

theorem uint_congr {a b : Spec.Mem} {i j n : Nat} (h : ∀ k, k < n → a.byte (i + k) = b.byte (j + k)) :
    a.uint i n = b.uint j n := by
  induction n generalizing i j with
  | zero => rfl
  | succ n ih =>
    rw [Spec.Mem.uint, Spec.Mem.uint, show a.byte i = b.byte j from h 0 (by omega), ih fun k hk => ?_]
    rw [Nat.add_assoc, Nat.add_assoc, Nat.add_comm 1]; exact h _ (by omega)

theorem bind_of_eq {α β} {x : Result α} {a : α} {f : α → Result β} (h : x = ok a) : Std.bind x f = f a := by
  rw [h, bind_ok]

/-! ## Some of the bytes -/

theorem to_slice_val {n : Usize} (b : Array U8 n) : b.to_slice.val = b.val := Slice.from_val ..

/-- `b` is the `n` bytes at `o` of `m`. -/
structure Bytes {n : Usize} (b : Array U8 n) (m : Slice U8) (o : Nat) : Prop where
  same : ∀ k, k < n.val → (mem b.to_slice).byte k = (mem m).byte (o + k)

namespace Bytes
variable {n : Usize} {b : Array U8 n} {m : Slice U8} {o : Nat}

theorem uint (h : Bytes b m o) {k s : Nat} (hk : k + s ≤ n.val) : (mem b.to_slice).uint k s = (mem m).uint (o + k) s :=
  uint_congr fun j hj => by rw [Nat.add_assoc]; exact h.same _ (by omega)

theorem u8 (h : Bytes b m o) (i : Usize) {k : Nat} (hi : i.val = k) (hk : k < n.val) :
    ∃ x, Array.index_usize b i = ok x ∧ x.val = (mem m).uint (o + k) 1 := by
  subst hi
  obtain ⟨x, e, hx⟩ := ok_of_spec (Array.index_usize_spec b i (by simpa using hk))
  refine ⟨x, e, ?_⟩
  rw [← h.uint (by omega), uint_one, hx, to_slice_val, getElem!_pos b.val i.val (by simpa using hk)]

theorem u32 (h : Bytes b m o) (i : Usize) {k : Nat} (hi : i.val = k) (hk : k + 4 ≤ n.val) :
    ∃ x, linked.u32_at b.to_slice i = ok x ∧ x.val = (mem m).uint (o + k) 4 := by
  subst hi; exact ⟨_, u32_at (by simpa using hk), by rw [u32At_val, h.uint hk]⟩

end Bytes

theorem array_eq (N : Usize) {m : Slice U8} {off : U32} (h : off.val + N.val ≤ m.length) :
    ∃ b, node.array N m off = ok b ∧ Bytes b m off.val := by
  have ho := U32.cast_Usize_val_eq off
  obtain ⟨s, t, a, e, e', ha⟩ := chunk_eq N (b := m) (i := UScalar.cast .Usize off) (by omega)
  refine ⟨a, ?_, ⟨fun k hk => ?_⟩⟩
  · rw [node.array, lift, bind_ok, e, bind_ok]
    show Std.bind (core.slice.Slice.first_chunk N t) _ = _
    rw [e', bind_ok]; rfl
  · have h : off.val + N.val ≤ m.val.length := h
    rw [ho] at ha
    simp only [mem]
    rw [to_slice_val, ha, getElem!_pos _ k (by rw [List.length_take, List.length_drop]; omega), getElem!_pos _ (off.val + k) (by omega),
      List.getElem_take, List.getElem_drop]

theorem usize_add {a b : Usize} (c : Nat) (h : a.val + b.val = c) (small : c ≤ 100) : ∃ x : Usize, a + b = ok x ∧ x.val = c := by
  obtain ⟨x, e, hx⟩ := ok_of_spec (Usize.add_spec (x := a) (y := b) (by scalar_tac))
  exact ⟨x, e, hx.trans h⟩

/-! ## Kinds -/

def kindOf : NodeKind → Spec.Kind
  | .Bool => .bool | .S8 => .s8 | .U8 => .u8 | .S16 => .s16 | .U16 => .u16 | .S32 => .s32 | .U32 => .u32
  | .S64 => .s64 | .U64 => .u64 | .F32 => .f32 | .F64 => .f64 | .Char => .char | .String => .string
  | .List => .list | .Record => .record | .Tuple => .tuple | .Variant => .variant | .Enum => .enum
  | .Option => .option | .Result => .result | .Map => .map | .Flags => .flags | .Box => .box | .Rule => .rule
  | .Trusted => .trusted | .Sink => .sink | .Source => .source | .Interface => .interface | .World => .world

/-- The byte of a kind is its place in the table of the spec. -/
theorem kind_of_eq {x : U8} {k : Spec.Kind} (h : Spec.kinds[x.val]? = some k) :
    ∃ nk, node.kind_of x = ok nk ∧ kindOf nk = k := by
  have hlt : x.val < 29 := (List.getElem?_eq_some_iff.1 h).1
  unfold node.kind_of
  simp only [lift, bind_ok]
  have hc := U8.cast_U32_val_eq x
  generalize UScalar.cast .U32 x = y at hc ⊢
  rw [← hc] at h hlt
  obtain ⟨n, hn⟩ : ∃ n, y.val = n := ⟨_, rfl⟩
  obtain rfl : y = ⟨.ofNat _ n⟩ := UScalar.eq_of_val_eq (by rw [hn]; exact (Nat.mod_eq_of_lt (Nat.lt_trans (hn ▸ hlt) (by decide))).symm)
  rw [hn] at h hlt
  clear hc hn
  iterate 29 rcases n with _ | n; · cases h; refine ⟨_, by rw [show NodeKind.from_disc _ = ok (some _) from rfl, bind_ok]; exact rfl, ?_⟩; exact rfl
  omega

/-! ## Lists -/

theorem list_eq {α : Type} {m : Spec.Mem} {off size : Nat} {elem : Nat → Option α} {xs : List α}
    (h : m.list off size elem = some xs) : xs.length = m.uint (off + 4) 4 ∧
      ∀ i (hi : i < xs.length), elem (m.uint off 4 + i * size) = some xs[i] := by
  unfold Spec.Mem.list at h
  have hl := Spec.length_mapM h
  rw [List.length_range] at hl
  refine ⟨hl, fun i hi => ?_⟩
  have := Spec.mapM_get h (i := i) (by rw [List.length_range]; omega) hi
  rwa [List.getElem_range] at this

/-- The list whose pointer is at `off` is within the bytes. -/
def Within (m : Spec.Mem) (off size : Nat) : Prop := m.uint off 4 + m.uint (off + 4) 4 * size ≤ m.size

/-- So are the lists of the node at `off`. -/
def ListsWithin (m : Spec.Mem) (off : Nat) : Prop :=
  match m.uint (off + 12) 1 with
  | 3 => Within m (off + 16) 8 ∧ Within m (off + 24) 12
  | 4 => Within m (off + 16) 8
  | _ => True

/-! ## Nodes -/

/-- `x` is the node `n`, which is at `off` in the bytes of its layout. -/
structure Shows (x : node.LayoutNode) (n : Spec.Node) : Prop where
  small : x.mem.length ≤ U32.max
  node : ∃ off, Bytes x.fixed x.mem off ∧ (mem x.mem).node off = some n ∧ ListsWithin (mem x.mem) off

theorem node_parts {m : Slice U8} {o : Nat} {n : Spec.Node} (hn : (mem m).node o = some n) :
    ∃ k s, (mem m).kind o = some k ∧ (mem m).shape (o + 12) = some s ∧
      n = ⟨k, (mem m).uint (o + 1) 1 ≠ 0, (mem m).uint (o + 2) 1, (mem m).uint (o + 3) 1, (mem m).uint (o + 4) 4, s⟩ := by
  simp only [Spec.Mem.node, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at hn
  obtain ⟨k, hk, s, hs, rfl⟩ := hn
  exact ⟨k, s, hk, hs, rfl⟩

namespace Shows
variable {x : node.LayoutNode} {n : Spec.Node}

theorem kind (h : Shows x n) : ∃ k, node.LayoutNode.kind x = ok k ∧ kindOf k = n.kind := by
  obtain ⟨off, bytes, hn, -⟩ := h.node
  obtain ⟨k, s, hk, -, rfl⟩ := node_parts hn
  obtain ⟨y, e, hy⟩ := bytes.u8 0#usize (k := 0) (by simp) (by simp)
  rw [Spec.Mem.kind, ← show y.val = (mem x.mem).uint off 1 from hy] at hk
  obtain ⟨nk, e', hnk⟩ := kind_of_eq hk
  exact ⟨nk, by rw [node.LayoutNode.kind, node.KIND, e, bind_ok, e'], hnk⟩

theorem plain (h : Shows x n) : node.LayoutNode.plain x = ok n.plain := by
  obtain ⟨off, bytes, hn, -⟩ := h.node
  obtain ⟨k, s, -, -, rfl⟩ := node_parts hn
  obtain ⟨b, e, hb⟩ := bytes.u8 1#usize (k := 1) (by simp) (by simp)
  rw [node.LayoutNode.plain, node.PLAIN, e, bind_ok]
  congr 1
  rw [← hb, Bool.eq_iff_iff, bne_iff_ne]
  exact (not_congr ⟨fun h => h ▸ rfl, fun h => UScalar.eq_of_val_eq h⟩).trans decide_eq_true_iff.symm

theorem height (h : Shows x n) : ∃ y, node.LayoutNode.height x = ok y ∧ y.val = n.height := by
  obtain ⟨off, bytes, hn, -⟩ := h.node
  obtain ⟨k, s, -, -, rfl⟩ := node_parts hn
  obtain ⟨y, e, hy⟩ := bytes.u8 2#usize (k := 2) (by simp) (by simp)
  exact ⟨_, by rw [node.LayoutNode.height, node.HEIGHT, e, bind_ok], by rw [U8.cast_U32_val_eq, hy]⟩

theorem align (h : Shows x n) : ∃ y, node.LayoutNode.align x = ok y ∧ y.val = n.align := by
  obtain ⟨off, bytes, hn, -⟩ := h.node
  obtain ⟨k, s, -, -, rfl⟩ := node_parts hn
  obtain ⟨y, e, hy⟩ := bytes.u8 3#usize (k := 3) (by simp) (by simp)
  exact ⟨_, by rw [node.LayoutNode.align, node.ALIGN, e, bind_ok], by rw [U8.cast_U32_val_eq, hy]⟩

theorem payload_offset (h : Shows x n) : ∃ y, node.LayoutNode.payload_offset x = ok y ∧ y.val = n.align := h.align

theorem size (h : Shows x n) : ∃ y, node.LayoutNode.size x = ok y ∧ y.val = n.size := by
  obtain ⟨off, bytes, hn, -⟩ := h.node
  obtain ⟨k, s, -, -, rfl⟩ := node_parts hn
  obtain ⟨y, e, hy⟩ := bytes.u32 4#usize (k := 4) (by simp) (by simp)
  exact ⟨y, by rw [node.LayoutNode.size, lift, bind_ok, node.SIZE, e], hy⟩

end Shows

/-! ## Shapes -/

/-- The list `x` has the items `xs`, of `size` bytes each, and `read` reads each as `is` says. -/
structure Lists {α T : Type} (is : α → T → Prop) (read : U32 → Result T) (m : Slice U8) (size : Nat) (xs : List α)
    (x : node.Items) : Prop where
  len : x.len.val = xs.length
  within : x.first.val + xs.length * size ≤ m.length
  item : ∀ i (h : i < xs.length) (o : U32), o.val = x.first.val + i * size → ∃ a, read o = ok a ∧ is xs[i] a

def IsField (f : Spec.Field) (x : node.Field) : Prop := x.offset.val = f.offset ∧ x.ty.val = f.type

/-- `x` is an entry of `checks`. -/
def IsCheck (c : Spec.Check) (x : node.Check) : Prop :=
  x.offset.val = c.offset ∧ x.ty.val = c.type ∧ x.levels.val = c.levels ∧ kindOf x.kind = c.kind

/-- `x` is the payload `c` of a case. -/
def IsCase (c : Option Nat) (x : Option U32) : Prop := x.map (·.val) = c

def IsBase : Spec.Base → node.Base → Prop
  | .alias i, .Local x | .refines i, .Local x => x.val = i
  | .import source decl, .Import x y => x.val = source ∧ y.val = decl
  | _, _ => False

/-- The case that `node.Variant.case` reads at an offset. -/
def readCase (m : Slice U8) (o : U32) : Result (Option U32) := do
  let b ← node.array 8#usize m o
  let i ← Array.index_usize b 0#usize
  if i = 0#u8 then ok none
  else
    let s ← lift (Array.to_slice b)
    let x ← linked.u32_at s 4#usize
    ok (some x)

/-- The shape that Rust reads from a layout of the bytes `m` is that of the spec. -/
def IsShape (m : Slice U8) : Spec.Shape → node.Shape → Prop
  | .leaf, .Leaf => True
  | .labels count, .Labels x => x.val = count
  | .elem i len, .Elem x => x.ty.val = i ∧ x.len.val = len
  | .record fields checks, .Record x =>
      Lists IsField (node.Field.read m) m 8 fields x.fields ∧ Lists IsCheck (node.Check.read m) m 12 checks x.checks
  | .variant cases size, .Variant x => Lists IsCase (readCase m) m 8 cases x.cases ∧ x.disc_size.val = size
  | .base b, .Base x => IsBase b x
  | _, _ => False

theorem field_read {m : Slice U8} {o : U32} (h : o.val + 8 ≤ m.length) :
    ∃ a, node.Field.read m o = ok a ∧ IsField ⟨(mem m).uint o.val 4, (mem m).uint (o.val + 4) 4⟩ a := by
  obtain ⟨b, e, bytes⟩ := array_eq 8#usize (m := m) (off := o) (by simpa using h)
  obtain ⟨x, ex, hx⟩ := bytes.u32 0#usize (k := 0) (by simp) (by simp)
  obtain ⟨y, ey, hy⟩ := bytes.u32 4#usize (k := 4) (by simp) (by simp)
  exact ⟨⟨x, y⟩, by rw [node.Field.read, e, bind_ok, lift, bind_ok, ex, bind_ok, bind_ok, ey, bind_ok], hx, hy⟩

theorem check_read {m : Slice U8} {o : U32} (h : o.val + 12 ≤ m.length) {k : Spec.Kind} (hk : (mem m).kind (o.val + 9) = some k) :
    ∃ a, node.Check.read m o = ok a ∧
      IsCheck ⟨(mem m).uint o.val 4, (mem m).uint (o.val + 4) 4, (mem m).uint (o.val + 8) 1, k⟩ a := by
  obtain ⟨b, e, bytes⟩ := array_eq 12#usize (m := m) (off := o) (by simpa using h)
  obtain ⟨x, ex, hx⟩ := bytes.u32 0#usize (k := 0) (by simp) (by simp)
  obtain ⟨y, ey, hy⟩ := bytes.u32 4#usize (k := 4) (by simp) (by simp)
  obtain ⟨l, el, hl⟩ := bytes.u8 8#usize (k := 8) (by simp) (by simp)
  obtain ⟨d, ed, hd⟩ := bytes.u8 9#usize (k := 9) (by simp) (by simp)
  rw [Spec.Mem.kind, ← hd] at hk
  obtain ⟨nk, ek, hnk⟩ := kind_of_eq hk
  refine ⟨⟨x, y, UScalar.cast .U32 l, nk⟩, ?_, hx, hy, by dsimp only; rw [U8.cast_U32_val_eq, hl], hnk⟩
  rw [node.Check.read, e, bind_ok, lift, bind_ok, ex, bind_ok, bind_ok, ey, bind_ok, el, bind_ok, lift, bind_ok, ed, bind_ok, ek, bind_ok]

theorem case_read {m : Slice U8} {o : U32} (h : o.val + 8 ≤ m.length) :
    ∃ a, readCase m o = ok a ∧ IsCase (if (mem m).uint o.val 1 = 0 then none else some ((mem m).uint (o.val + 4) 4)) a := by
  obtain ⟨b, e, bytes⟩ := array_eq 8#usize (m := m) (off := o) (by simpa using h)
  obtain ⟨x, ex, hx⟩ := bytes.u8 0#usize (k := 0) (by simp) (by simp)
  obtain ⟨y, ey, hy⟩ := bytes.u32 4#usize (k := 4) (by simp) (by simp)
  have hx : x.val = (mem m).uint o.val 1 := hx
  show ∃ a, Std.bind _ _ = ok a ∧ _
  rw [e, bind_ok]
  show ∃ a, Std.bind _ _ = ok a ∧ _
  rw [ex, bind_ok, ← hx, ← hy]
  by_cases zero : x.val = 0
  · exact ⟨none, by rw [ite_eq_left (UScalar.eq_of_val_eq zero)], by rw [ite_eq_left zero]; rfl⟩
  · refine ⟨some y, ?_, by rw [ite_eq_right zero]; rfl⟩
    rw [ite_eq_right fun h => zero (congrArg UScalar.val h)]
    show Std.bind (ok _) _ = _
    rw [bind_ok]; exact bind_of_eq ey

theorem lists_eq {α T : Type} {is : α → T → Prop} {read : U32 → Result T} {m : Slice U8} {o size : Nat} {elem : Nat → Option α}
    {xs : List α} {x : node.Items} (hf : x.first.val = (mem m).uint o 4) (hl : x.len.val = (mem m).uint (o + 4) 4)
    (h : (mem m).list o size elem = some xs) (within : Within (mem m) o size)
    (item : ∀ (o' : U32) y, o'.val + size ≤ m.length → elem o'.val = some y → ∃ a, read o' = ok a ∧ is y a) :
    Lists is read m size xs x := by
  obtain ⟨len, get⟩ := list_eq h
  have within : (mem m).uint o 4 + (mem m).uint (o + 4) 4 * size ≤ m.length := within
  rw [← hf, ← len] at within
  refine ⟨by omega, within, fun i hi o' ho => item o' _ ?_ (by rw [ho, hf]; exact get i hi)⟩
  have : (i + 1) * size ≤ xs.length * size := Nat.mul_le_mul_right _ hi
  rw [Nat.succ_mul] at this
  omega

theorem Bytes.items {x : node.LayoutNode} {o : Nat} (h : Bytes x.fixed x.mem o) {at_ : Usize} {k : Nat} (hk : at_.val = k)
    (hi : k + 8 ≤ 40) : ∃ a, node.LayoutNode.items x at_ = ok a ∧ a.first.val = (mem x.mem).uint (o + k) 4 ∧
      a.len.val = (mem x.mem).uint (o + k + 4) 4 := by
  obtain ⟨f, ef, hf⟩ := h.u32 at_ hk (by simp; omega)
  obtain ⟨i, ei, hi⟩ := usize_add (a := at_) (b := 4#usize) (k + 4) (by simp [hk]) (by omega)
  obtain ⟨l, el, hl⟩ := h.u32 i hi (by simp; omega)
  exact ⟨⟨f, l⟩, by rw [node.LayoutNode.items, lift, bind_ok, ef, bind_ok, bind_ok, ei, bind_ok, el, bind_ok], hf, hl⟩

/-- The shape of a node, and the parts of a record as `LayoutNode.record` reads them. -/
theorem Shows.shape_parts {x : node.LayoutNode} {n : Spec.Node} (h : Shows x n) :
    ∃ s, node.LayoutNode.shape x = ok s ∧ IsShape x.mem n.shape s ∧
      ∀ r, s = .Record r → node.LayoutNode.parts x = ok r := by
  obtain ⟨off, bytes, hn, lists⟩ := h.node
  obtain ⟨k, s, -, hs, rfl⟩ := node_parts hn
  obtain ⟨d, ed, hd⟩ := bytes.u8 12#usize (k := 12) (by simp) (by simp)
  have hd' : d = ⟨.ofNat _ ((mem x.mem).uint (off + 12) 1)⟩ :=
    UScalar.eq_of_val_eq (by rw [hd]; exact (Nat.mod_eq_of_lt (hd ▸ d.hBounds)).symm)
  obtain ⟨i20, e20, h20⟩ := usize_add (a := 16#usize) (b := 4#usize) 20 (by simp) (by omega)
  obtain ⟨i24, e24, h24⟩ := usize_add (a := 16#usize) (b := 8#usize) 24 (by simp) (by omega)
  obtain ⟨a, ea, ha⟩ := bytes.u32 16#usize (k := 16) (by simp) (by simp)
  obtain ⟨b, eb, hb⟩ := bytes.u32 i20 h20 (by simp)
  obtain ⟨c, ec, hc⟩ := bytes.u32 i24 h24 (by simp)
  obtain ⟨first, e1, f1, l1⟩ := bytes.items (at_ := 16#usize) (k := 16) (by simp) (by omega)
  obtain ⟨second, e2, f2, l2⟩ := bytes.items h24 (by omega)
  rw [node.LayoutNode.shape, node.SHAPE, ed, bind_ok, node.PART]
  unfold ListsWithin at lists
  unfold Spec.Mem.shape at hs
  split at hs <;> rename_i heq <;> (try (rw [heq] at hd' lists; subst hd'))
  · cases hs; exact ⟨.Leaf, rfl, trivial, nofun⟩
  · cases hs
    exact ⟨.Labels a, by show Std.bind _ _ = _; rw [lift, bind_ok, ea, bind_ok], ha, nofun⟩
  · cases hs
    exact ⟨.Elem ⟨a, b⟩, by
      show Std.bind (node.LayoutNode.held x) _ = _
      rw [node.LayoutNode.held, lift, bind_ok, node.PART, ea, bind_ok, bind_ok, e20, bind_ok, eb, bind_ok, bind_ok], ⟨ha, hb⟩, nofun⟩
  · simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at hs
    obtain ⟨fields, hf, checks, hc, rfl⟩ := hs
    have parts : node.LayoutNode.parts x = ok ⟨first, second⟩ := by
      rw [node.LayoutNode.parts, node.PART, e1, bind_ok, e24, bind_ok, e2, bind_ok]
    refine ⟨.Record ⟨first, second⟩, by show Std.bind _ _ = _; rw [parts, bind_ok], ⟨?_, ?_⟩, by rintro _ ⟨⟩; exact parts⟩
    · exact lists_eq f1 l1 hf lists.1 fun o y ho hy => by cases hy; exact field_read ho
    · refine lists_eq f2 l2 hc lists.2 fun o y ho hy => ?_
      simp only [Option.bind_eq_some_iff, Option.some.injEq] at hy
      obtain ⟨k, hk, rfl⟩ := hy
      exact check_read ho hk
  · simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at hs
    obtain ⟨cases, hc, rfl⟩ := hs
    obtain ⟨z, ez, hz⟩ := bytes.u8 i24 h24 (by simp)
    refine ⟨.Variant ⟨first, UScalar.cast .U32 z⟩, by
      show Std.bind _ _ = _; rw [e1, bind_ok, e24, bind_ok, ez, bind_ok, lift, bind_ok], ⟨?_, by dsimp only; rw [U8.cast_U32_val_eq, hz]⟩, nofun⟩
    exact lists_eq f1 l1 hc lists fun o y ho hy => by cases hy; exact case_read ho
  · obtain ⟨t, et, ht⟩ := bytes.u8 16#usize (k := 16) (by simp) (by simp)
    have ht' : t = ⟨.ofNat _ ((mem x.mem).uint (off + 16) 1)⟩ :=
      UScalar.eq_of_val_eq (by rw [ht]; exact (Nat.mod_eq_of_lt (ht ▸ t.hBounds)).symm)
    split at hs <;> cases hs <;> rename_i heq <;>
      (rw [show off + 12 + 4 = off + 16 from rfl] at heq; rw [heq] at ht'; subst ht')
    · exact ⟨.Base (.Local b), by show Std.bind _ _ = _; rw [et, bind_ok]; show Std.bind _ _ = _; rw [lift, bind_ok, e20, bind_ok, eb, bind_ok], hb, nofun⟩
    · exact ⟨.Base (.Local b), by show Std.bind _ _ = _; rw [et, bind_ok]; show Std.bind _ _ = _; rw [lift, bind_ok, e20, bind_ok, eb, bind_ok], hb, nofun⟩
    · exact ⟨.Base (.Import b c), by
        show Std.bind _ _ = _; rw [et, bind_ok]; show Std.bind _ _ = _
        rw [lift, bind_ok, e20, bind_ok, eb, bind_ok, bind_ok, e24, bind_ok, ec, bind_ok], ⟨hb, hc⟩, nofun⟩
  · cases hs

theorem Shows.shape {x : node.LayoutNode} {n : Spec.Node} (h : Shows x n) :
    ∃ s, node.LayoutNode.shape x = ok s ∧ IsShape x.mem n.shape s :=
  have ⟨s, e, hs, _⟩ := h.shape_parts; ⟨s, e, hs⟩

/-- The number that a shape has: how many labels, or the length of a fixed list. -/
def shapeLen : Spec.Shape → Nat
  | .labels count => count
  | .elem _ len => len
  | _ => 0

theorem Shows.len {x : node.LayoutNode} {n : Spec.Node} (h : Shows x n) :
    ∃ y, node.LayoutNode.len x = ok y ∧ y.val = shapeLen n.shape := by
  obtain ⟨s, e, hs⟩ := h.shape
  rw [node.LayoutNode.len, e, bind_ok]
  cases s <;> cases hn : n.shape <;> rw [hn] at hs
  all_goals try exact hs.elim
  · exact ⟨_, rfl, rfl⟩
  · exact ⟨_, rfl, hs⟩
  · exact ⟨_, rfl, hs.2⟩
  · exact ⟨_, rfl, rfl⟩
  · exact ⟨_, rfl, rfl⟩
  · exact ⟨_, rfl, rfl⟩

theorem Lists.at {α T : Type} {is : α → T → Prop} {read : U32 → Result T} {m : Slice U8} {size : U32} {xs : List α}
    {x : node.Items} (h : Lists is read m size.val xs x) (small : m.length ≤ U32.max) (i : U32) (hi : i.val < xs.length) :
    ∃ o a, node.Items.at x i size = ok o ∧ read o = ok a ∧ is xs[i.val] a := by
  have within := h.within
  have len := h.len
  have hle : (i.val + 1) * size.val ≤ xs.length * size.val := Nat.mul_le_mul_right _ hi
  rw [Nat.succ_mul] at hle
  obtain ⟨a, ea, ha⟩ := ok_of_spec (U32.mul_spec (x := i) (y := size) (by omega))
  obtain ⟨o, eo, ho⟩ := ok_of_spec (U32.add_spec (x := x.first) (y := a) (by omega))
  obtain ⟨y, ey, hy⟩ := h.item i.val hi o (by omega)
  refine ⟨o, y, ?_, ey, hy⟩
  rw [node.Items.at, massert, ite_eq_left (show i < x.len by show i.val < x.len.val; omega), bind_ok, ea, bind_ok, eo]

/-- The field `i` of a record. -/
theorem Shows.field {x : node.LayoutNode} {n : Spec.Node} (h : Shows x n) {fs : List Spec.Field} {cs : List Spec.Check}
    (hs : n.shape = .record fs cs) (i : U32) (hi : i.val < fs.length) :
    ∃ v, node.LayoutNode.field x i = ok v ∧ IsField fs[i.val] v := by
  obtain ⟨s, e, shape, parts⟩ := h.shape_parts
  rw [hs] at shape
  cases s <;> try exact shape.elim
  rename_i r
  obtain ⟨o, v, eo, ev, hv⟩ := shape.1.at (size := 8#u32) h.small i hi
  refine ⟨v, ?_, hv⟩
  rw [node.LayoutNode.field, node.LayoutNode.record, e, bind_ok]
  show Std.bind (Std.bind (ok true) _) _ = _
  rw [bind_ok, massert, ite_eq_left rfl, bind_ok, parts r rfl, bind_ok, node.Record.field, node.Field.SIZE, eo, bind_ok, ev]

/-! ## Lists of schemas -/

/-- The linked schema `x` is the schema `s` of the spec. -/
structure IsSchema (x : linked.Linked) (s : Spec.Schema) : Prop where
  small : x.layout.mem.length ≤ U32.max
  /-- The layout holds the nodes: its first list, which is at offset 8. -/
  types : (mem x.layout.mem).list (x.layout.off.val + 8) 40 (mem x.layout.mem).node = some s.nodes.toList
  lists : ∀ i, i < s.nodes.size →
    ListsWithin (mem x.layout.mem) ((mem x.layout.mem).uint (x.layout.off.val + 8) 4 + i * 40)
  /-- `nodes` holds the bytes of those nodes. -/
  length : x.nodes.length = s.nodes.size
  nodes : ∀ i (h : i < x.nodes.val.length) k, k < 40 → (mem x.nodes.val[i].to_slice).byte k =
    (mem x.layout.mem).byte ((mem x.layout.mem).uint (x.layout.off.val + 8) 4 + i * 40 + k)
  imports : x.imports.val.map (·.val) = s.imports.toList

/-- The linked schemas `list` are the schemas `l` of the spec. -/
structure IsSchemas (list : Slice linked.Linked) (l : Spec.Schemas) : Prop where
  length : list.val.length = l.size
  schemas : ∀ p (h : p < list.val.length) (h' : p < l.size), IsSchema list.val[p] l[p]

/-- `ty` is the type `t` of the spec. -/
abbrev tyOf (ty : linked.Ty) : Spec.Ty := ⟨ty.place.val, ty.index.val⟩

abbrev Layouts := SharedMSliceLinked.Insts.LazeLinkedLayouts

namespace IsSchemas
variable {list : Slice linked.Linked} {l : Spec.Schemas}

theorem schema (h : IsSchemas list l) {p : U32} {s : Spec.Schema} (hs : l[p.val]? = some s) :
    ∃ x, Slice.index_usize list (UScalar.cast .Usize p) = ok x ∧ IsSchema x s := by
  obtain ⟨hp, rfl⟩ := Array.getElem?_eq_some_iff.1 hs
  have hp' : p.val < list.val.length := by rw [h.length]; exact hp
  have hc := U32.cast_Usize_val_eq p
  obtain ⟨x, e, hx⟩ := ok_of_spec (Slice.index_usize_spec list (UScalar.cast .Usize p) (by rw [Slice.length]; omega))
  refine ⟨x, e, ?_⟩
  have : x = list.val[p.val] := by rw [hx]; congr 1
  rw [this]; exact h.schemas _ hp' hp

theorem node (h : IsSchemas list l) {ty : linked.Ty} {n : Spec.Node} (hn : l.node (tyOf ty) = some n) :
    ∃ x, Layouts.node list ty = ok x ∧ Shows x n := by
  simp only [Spec.Schemas.node, Option.bind_eq_bind, Option.bind_eq_some_iff] at hn
  obtain ⟨s, hs, hn⟩ := hn
  obtain ⟨hi, hn⟩ := Array.getElem?_eq_some_iff.1 hn
  obtain ⟨x, e, hx⟩ := h.schema hs
  have hc := U32.cast_Usize_val_eq ty.index
  have hl := hx.length
  obtain ⟨a, ea, ha⟩ := ok_of_spec (Slice.index_usize_spec x.nodes (UScalar.cast .Usize ty.index) (by omega))
  have hi' : ty.index.val < x.nodes.val.length := by rw [show x.nodes.val.length = _ from hl]; exact hi
  have ha : a = x.nodes.val[ty.index.val] := by rw [ha]; congr 1
  refine ⟨⟨x.layout.mem, a⟩, ?_, hx.small, ?_⟩
  · show SharedMSliceLinked.Insts.LazeLinkedLayouts.node list ty = _
    rw [SharedMSliceLinked.Insts.LazeLinkedLayouts.node, lift, bind_ok, e, bind_ok, linked.Linked.node, lift, bind_ok, ea,
      bind_ok, node.LayoutNode.new]
  · refine ⟨_, ⟨fun k hk => by rw [ha]; exact hx.nodes _ hi' k (by simpa using hk)⟩, ?_, hx.lists _ hi⟩
    have := (list_eq hx.types).2 ty.index.val hi
    rw [this, ← hn]; rfl

/-- The import stub names a schema of the list. -/
theorem import_eq (h : IsSchemas list l) {place source : U32} {s : Spec.Schema} {q : Nat}
    (hs : l[place.val]? = some s) (hq : s.imports[source.val]? = some q) :
    ∃ y, Layouts.import list place source = ok y ∧ y.val = q := by
  obtain ⟨x, e, hx⟩ := h.schema hs
  have hm : (x.imports.val.map (·.val))[source.val]? = some q := by
    rw [hx.imports, Array.getElem?_toList]; exact hq
  rw [List.getElem?_map, Option.map_eq_some_iff] at hm
  obtain ⟨y, hy, rfl⟩ := hm
  obtain ⟨hi, rfl⟩ := List.getElem?_eq_some_iff.1 hy
  have hc := U32.cast_Usize_val_eq source
  obtain ⟨a, ea, ha⟩ := ok_of_spec (Slice.index_usize_spec x.imports (UScalar.cast .Usize source)
    (by rw [Slice.length]; omega))
  refine ⟨a, ?_, by rw [ha]; simp only [U32.cast_Usize_val_eq]⟩
  show SharedMSliceLinked.Insts.LazeLinkedLayouts.import list place source = _
  rw [SharedMSliceLinked.Insts.LazeLinkedLayouts.import, lift, bind_ok, lift, bind_ok, e, bind_ok, ea]

theorem target (h : IsSchemas list l) {ty : linked.Ty} {t : Spec.Ty} {b : Spec.Base} {x : node.Base}
    (hb : IsBase b x) (ht : l.target (tyOf ty) b = some t) :
    ∃ ty', linked.target Layouts list ty x = ok ty' ∧ tyOf ty' = t := by
  cases b <;> cases x <;> try exact hb.elim
  · cases ht; exact ⟨_, rfl, by simp only [tyOf, show _ = _ from hb]⟩
  · cases ht; exact ⟨_, rfl, by simp only [tyOf, show _ = _ from hb]⟩
  · obtain ⟨hx, hy⟩ := hb
    simp only [Spec.Schemas.target, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at ht
    obtain ⟨s, hs, q, hq, rfl⟩ := ht
    obtain ⟨z, ez, hz⟩ := h.import_eq hs (hx ▸ hq)
    exact ⟨⟨z, _⟩, by show Std.bind _ _ = _; rw [ez, bind_ok], by simp only [tyOf, hz, hy]⟩

theorem base (h : IsSchemas list l) {ty : linked.Ty} {n : Spec.Node} (hn : l.node (tyOf ty) = some n) :
    ∃ x o, Layouts.node list ty = ok x ∧ node.LayoutNode.base x = ok o ∧ match n.shape, o with
      | .base b, some x => IsBase b x
      | .base _, none => False
      | _, o => o = none := by
  obtain ⟨x, e, hx⟩ := h.node hn
  obtain ⟨s, es, hs⟩ := hx.shape
  cases s <;> cases hn' : n.shape <;> rw [hn'] at hs
  all_goals first
    | exact hs.elim
    | exact ⟨x, _, e, by rw [node.LayoutNode.base, es, bind_ok], rfl⟩
    | exact ⟨x, _, e, by rw [node.LayoutNode.base, es, bind_ok], hs⟩

theorem end_loop (h : IsSchemas list l) (i : U32) (left : Nat) {iter : core.ops.range.RangeInclusive U32}
    (hi : iter.start.val + left = 258 ∧ iter.end.val = 257 ∧ (0 < left → iter.exhausted = false)) {ty : linked.Ty}
    {t : Spec.Ty} {n : Spec.Node} (hd : l.data (tyOf ty) left = some (t, n)) :
    ∃ ty', linked.end_loop Layouts i iter list ty = ok ty' ∧ tyOf ty' = t := by
  induction left generalizing iter ty with
  | zero => cases hd
  | succ left ih =>
    obtain ⟨h1, h2, h3⟩ := hi
    have h3 := h3 (Nat.succ_pos _)
    rw [Spec.Schemas.data] at hd
    simp only [Option.bind_eq_bind, Option.bind_eq_some_iff] at hd
    obtain ⟨n', hn, hd⟩ := hd
    obtain ⟨x, o, ex, eo, ho⟩ := h.base hn
    obtain ⟨iter', enext, hiter⟩ : ∃ iter', core.ops.range.RangeInclusive.Insts.CoreIterTraitsIteratorIterator.next
        core.iter.range.StepU32 iter = ok (some iter.start, iter') ∧ (0 < left → iter'.start.val + left = 258 ∧
          iter'.end.val = 257 ∧ iter'.exhausted = false) := by
      unfold core.ops.range.RangeInclusive.Insts.CoreIterTraitsIteratorIterator.next core.ops.range.RangeInclusive.is_empty
      rw [h3, ite_eq_right (by simp)]
      have le : core.iter.range.StepU32.partialOrdInst.le iter.start iter.end = ok true :=
        congrArg ok (decide_eq_true (by omega : iter.start.val ≤ iter.end.val))
      rw [le]
      show ∃ iter', Std.bind (Std.bind (ok true) _) _ = _ ∧ _
      rw [bind_ok]
      show ∃ iter', Std.bind (ok false) _ = _ ∧ _
      rw [bind_ok, ite_eq_right (by simp)]
      by_cases lt : iter.start.val < iter.end.val
      · have hlt : core.iter.range.StepU32.partialOrdInst.lt iter.start iter.end = ok true :=
          congrArg ok (decide_eq_true lt)
        have next : core.iter.range.StepU32.forward_checked iter.start 1#usize =
            ok (some (UScalar.ofNatCore (iter.start.val + 1) (by show _ < 2 ^ 32; omega))) := by
          show core.iter.range.UScalarStep.forward_checked iter.start 1#usize = _
          unfold core.iter.range.UScalarStep.forward_checked
          rw [dite_eq_left (by
            rw [show (1#usize).val = 1 by simp, UScalar.max]; show _ ≤ 2 ^ 32 - 1; omega)]; rfl
        rw [hlt, bind_ok, ite_eq_left rfl]
        show ∃ iter', Std.bind (core.iter.range.StepU32.forward_checked iter.start 1#usize) _ = _ ∧ _
        rw [next, bind_ok]
        refine ⟨_, rfl, fun _ => ⟨?_, h2, rfl⟩⟩
        show (UScalar.ofNatCore _ _).val + left = 258
        rw [UScalar.ofNatCore_val_eq]; omega
      · have hlt : core.iter.range.StepU32.partialOrdInst.lt iter.start iter.end = ok false :=
          congrArg ok (decide_eq_false lt)
        rw [hlt, bind_ok, ite_eq_right (by simp)]
        exact ⟨_, bind_ok .., fun _ => by omega⟩
    rw [linked.end_loop, loop]
    show ∃ ty', Std.bind (linked.end_loop.body Layouts i list iter ty) _ = _ ∧ _
    rw [linked.end_loop.body, enext, bind_ok]
    show ∃ ty', Std.bind (Std.bind _ _) _ = _ ∧ _
    rw [ex, bind_ok, eo, bind_ok]
    cases o with
    | none =>
      refine ⟨ty, bind_ok .., ?_⟩
      split at hd
      · rename_i hb; rw [hb] at ho; exact ho.elim
      · cases hd; rfl
    | some v =>
      split at hd
      · rename_i hb
        rw [hb] at ho
        simp only [Option.bind_eq_some_iff] at hd
        obtain ⟨t', ht, hd⟩ := hd
        obtain ⟨ty', et, rfl⟩ := h.target ho ht
        have pos : 0 < left := by cases left with
          | zero => cases hd
          | succ => omega
        obtain ⟨i1, i2, i3⟩ := hiter pos
        obtain ⟨ty'', e, rfl⟩ := ih ⟨i1, i2, fun _ => i3⟩ hd
        refine ⟨ty'', ?_, rfl⟩
        show Std.bind (Std.bind (linked.target Layouts list ty v) _) _ = _
        rw [et, bind_ok, bind_ok]; exact e
      · rename_i hb
        split at ho
        · rename_i hb' _; exact absurd hb' (hb _)
        · exact ho.elim
        · cases ho

theorem max_references : linked.MAX_REFERENCES = ok 257#u32 := by
  rw [linked.MAX_REFERENCES, lift, bind_ok, linked.MAX_REFINEMENTS, linked.MAX_PATH]
  have cast : UScalar.cast .U32 65#usize = 65#u32 := by
    apply UScalar.eq_of_val_eq
    rw [UScalar.cast_val_eq, show (65#usize).val = 65 by simp]; rfl
  rw [cast, show (64#u32 + 65#u32 : Result U32) = ok 129#u32 from rfl, bind_ok,
    show (2#u32 * 129#u32 : Result U32) = ok 258#u32 from rfl, bind_ok]
  rfl

/-- Rust follows the references of a type to the data node that the spec does. -/
theorem data (h : IsSchemas list l) {ty : linked.Ty} {t : Spec.Ty} {n : Spec.Node} (hd : l.data (tyOf ty) = some (t, n)) :
    ∃ ty', linked.data Layouts list ty = ok ty' ∧ tyOf ty' = t := by
  have hd' := hd
  rw [show Spec.maxDeref = 257 + 1 from rfl, Spec.Schemas.data] at hd'
  simp only [Option.bind_eq_bind, Option.bind_eq_some_iff] at hd'
  obtain ⟨n', hn, hd'⟩ := hd'
  obtain ⟨x, o, ex, eo, ho⟩ := h.base hn
  rw [linked.data, ex, bind_ok, eo, bind_ok]
  cases o with
  | none =>
    refine ⟨ty, rfl, ?_⟩
    split at hd'
    · rename_i hb; rw [hb] at ho; exact ho.elim
    · cases hd'; rfl
  | some v =>
    show ∃ ty', linked.end Layouts list ty = _ ∧ _
    rw [linked.end, max_references, bind_ok, core.ops.range.RangeInclusive.new, bind_ok]
    exact h.end_loop 257#u32 258 ⟨rfl, rfl, fun _ => rfl⟩ hd

end IsSchemas

end laze
