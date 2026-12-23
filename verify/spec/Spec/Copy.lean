import Spec.Total

/-! A copy of a value reads back as that value. -/

namespace Spec

variable {l : Schemas}

/-! ## Writes that a read gives back -/

/-- In any arena, `w` writes only bytes `lo` to `hi` and after the end, and then `r` gives `x`. That
stays so when other bytes change, and the regions that `r` claims are all after the old end. -/
def Good (w : Write Unit) (r : Mem → Read α) (x : α) (lo hi : Nat) : Prop :=
  ∀ a : Array UInt8, reserved ≤ a.size → hi ≤ a.size → ∃ a', w a = some ((), a') ∧ a.size ≤ a'.size ∧
    (∀ i < a.size, i < lo ∨ hi ≤ i → (Mem.ofArray a').byte i = (Mem.ofArray a).byte i) ∧
    ∀ (m : Mem) (used : Regions), a'.size ≤ m.size → m.size ≤ maxArena →
      (∀ i, (lo ≤ i ∧ i < hi) ∨ (a.size ≤ i ∧ i < a'.size) → m.byte i = (Mem.ofArray a').byte i) →
      (∀ q ∈ used, q.1 + q.2 ≤ a.size ∨ a'.size ≤ q.1) →
      ∃ new, r m used = some (.ok (x, new ++ used)) ∧ ∀ q ∈ new, a.size ≤ q.1 ∧ q.1 + q.2 ≤ a'.size

theorem Write.bind_eq {w : Write α} {f : α → Write β} {a a' : Array UInt8} {x : α}
    (h : w a = some (x, a')) : (w >>= f) a = f x a' := by
  show (w a).bind _ = _; rw [h]; rfl

theorem Read.bind_eq {r : Read α} {f : α → Read β} {s s' : Regions} {x : α}
    (h : r s = some (.ok (x, s'))) : (r >>= f) s = f x s' := by
  show ExceptT.bind (r s) _ = _; rw [h]; rfl

variable {w : Write Unit} {r : Mem → Read α} {x : α} {lo mid hi : Nat}

theorem Read.pure_eq {x y : α} {s s' : Regions} (h : (Pure.pure x : Read α) s = some (.ok (y, s'))) : x = y := by
  cases h; rfl

theorem Good.pure (h : ∀ m, r m = Pure.pure x) : Good (Pure.pure ()) r x lo hi := fun a _ _ =>
  ⟨a, rfl, Nat.le_refl _, fun _ _ _ => rfl, fun m u _ _ _ _ => ⟨[], by rw [h]; rfl, nofun⟩⟩

theorem Good.mono (h : Good w r x lo hi) (hl : lo' ≤ lo) (hh : hi ≤ hi') : Good w r x lo' hi' := fun a ha hi => by
  obtain ⟨a', hw, hs, hf, hr⟩ := h a ha (by omega)
  exact ⟨a', hw, hs, fun i hi h => hf i hi (by omega), fun m u h₁ h₂ h₃ => hr m u h₁ h₂ fun i hi => h₃ i (by omega)⟩

theorem Good.seq {w' : Write Unit} {r' : Mem → α → Read β} {y : β} (h : Good w r x lo mid)
    (h' : Good w' (fun m => r' m x) y mid hi) (hl : lo ≤ mid) (hh : mid ≤ hi) :
    Good (do w; w') (fun m => do r' m (← r m)) y lo hi := fun a ha hi => by
  obtain ⟨a₁, hw₁, hs₁, hf₁, hr₁⟩ := h a ha (by omega)
  obtain ⟨a₂, hw₂, hs₂, hf₂, hr₂⟩ := h' a₁ (by omega) (by omega)
  refine ⟨a₂, by rw [Write.bind_eq hw₁, hw₂], by omega, fun i hi h => ?_, fun m u h₁ h₂ h₃ h₄ => ?_⟩
  · rw [hf₂ i (by omega) (by omega), hf₁ i hi (by omega)]
  · obtain ⟨new₁, e₁, hn₁⟩ := hr₁ m u (by omega) h₂
      (fun i hi => by rw [h₃ i (by omega), hf₂ i (by omega) (by omega)]) fun q hq => by have := h₄ q hq; omega
    obtain ⟨new₂, e₂, hn₂⟩ := hr₂ m (new₁ ++ u) h₁ h₂ (fun i hi => h₃ i (by omega)) fun q hq => by
      rcases List.mem_append.1 hq with hq | hq
      · have := hn₁ q hq; omega
      · have := h₄ q hq; omega
    refine ⟨new₂ ++ new₁, (Read.bind_eq e₁).trans (by rw [List.append_assoc]; exact e₂), fun q hq => ?_⟩
    rcases List.mem_append.1 hq with hq | hq
    · have := hn₂ q hq; omega
    · have := hn₁ q hq; omega

/-- What a read does next may depend on the arena, if it claims no more regions. -/
theorem Good.next {r' : Mem → α → Read β} {y : β} (h : Good w r x lo hi)
    (h' : ∀ m : Mem, reserved ≤ m.size → r' m x = Pure.pure y) : Good w (fun m => do r' m (← r m)) y lo hi :=
  fun a ha hi => by
    obtain ⟨a', hw, hs, hf, hr⟩ := h a ha hi
    refine ⟨a', hw, hs, hf, fun m u h₁ h₂ h₃ h₄ => ?_⟩
    obtain ⟨new, e, hn⟩ := hr m u h₁ h₂ h₃ h₄
    exact ⟨new, (Read.bind_eq e).trans (by rw [h' m (by omega)]; rfl), hn⟩

/-! ## Bytes -/

theorem byte_set {a : Array UInt8} {off i : Nat} {b : UInt8} (h : off < a.size) :
    (Mem.ofArray (a.set! off b)).byte i = if i = off then b else (Mem.ofArray a).byte i := by
  simp only [Mem.ofArray, Array.set!_eq_setIfInBounds, Array.getElem?_setIfInBounds]
  by_cases e : off = i
  · subst e; simp [h]
  · simp [e, Ne.symm e]

theorem store_eq {bytes : List UInt8} {off : Nat} {a : Array UInt8} (h : off + bytes.length ≤ a.size) :
    ∃ a', store off bytes a = some ((), a') ∧ a'.size = a.size ∧
      (∀ i, i < off ∨ off + bytes.length ≤ i → (Mem.ofArray a').byte i = (Mem.ofArray a).byte i) ∧
      (Mem.ofArray a').bytes off bytes.length = bytes := by
  induction bytes generalizing off a with
  | nil => exact ⟨a, rfl, rfl, fun _ _ => rfl, rfl⟩
  | cons b rest ih =>
    simp only [List.length_cons] at h
    obtain ⟨a', hw, hs, hf, hb⟩ := ih (off := off + 1) (a := a.set! off b) (by simp; omega)
    refine ⟨a', hw, by simpa using hs, fun i hi => ?_, ?_⟩
    · simp only [List.length_cons] at hi
      rw [hf i (by omega), byte_set (by omega), ite_eq_right (by omega)]
    · simp only [Mem.bytes, List.length_cons, List.range_succ_eq_map, List.map_cons, List.map_map] at hb ⊢
      rw [Nat.add_zero, hf off (by omega), byte_set (by omega), ite_eq_left rfl]
      congr 1
      rw [← hb]
      simp only [List.length_map, List.length_range]
      exact List.map_congr_left fun i _ => by simp only [Function.comp]; congr 1; omega

theorem bytes_congr {m m' : Mem} {off n : Nat} (h : ∀ i, off ≤ i ∧ i < off + n → m.byte i = m'.byte i) :
    m.bytes off n = m'.bytes off n :=
  List.map_congr_left fun i hi => h _ (by have := List.mem_range.1 hi; omega)

theorem Good.store {bytes : List UInt8} {off : Nat} :
    Good (store off bytes) (fun m => Pure.pure (m.bytes off bytes.length)) bytes off (off + bytes.length) :=
  fun a _ h => by
    obtain ⟨a', hw, hs, hf, hb⟩ := store_eq h
    refine ⟨a', hw, by omega, fun i _ => hf i, fun m u _ _ h₃ _ => ⟨[], ?_, nofun⟩⟩
    dsimp only
    rw [bytes_congr fun i hi => h₃ i (.inl hi), hb]; rfl

theorem length_littleEndian {n x : Nat} : (littleEndian n x).length = n := by
  induction n generalizing x with
  | zero => rfl
  | succ n ih => simp [littleEndian, ih]

theorem uint_of_bytes {m : Mem} {off n x : Nat} (h : m.bytes off n = littleEndian n x) :
    m.uint off n = x % 256 ^ n := by
  induction n generalizing off x with
  | zero => simp [Mem.uint, Nat.mod_one]
  | succ n ih =>
    simp only [Mem.bytes, List.range_succ_eq_map, List.map_cons, List.map_map, littleEndian, List.cons.injEq] at h
    rw [Mem.uint, ih (x := x / 256) (by
      rw [← h.2]; exact List.map_congr_left fun i _ => by simp only [Function.comp]; congr 1; omega)]
    rw [show m.byte off = .ofNat x from h.1, Nat.pow_succ', Nat.mod_mul]
    simp

theorem Good.put {off n x : Nat} :
    Good (put off n x) (fun m => Pure.pure (m.uint off n)) (x % 256 ^ n) off (off + n) := fun a ha h => by
  have := Good.store (bytes := littleEndian n x) (off := off) a ha (by rwa [length_littleEndian])
  rw [length_littleEndian] at this
  obtain ⟨a', hw, hs, hf, hr⟩ := this
  refine ⟨a', hw, hs, hf, fun m u h₁ h₂ h₃ h₄ => ⟨[], ?_, nofun⟩⟩
  obtain ⟨new, e, -⟩ := hr m u h₁ h₂ h₃ h₄
  dsimp only
  rw [uint_of_bytes (Read.pure_eq e)]; rfl

/-! ## Allocations -/

theorem roundUp_mod {n a : Nat} : roundUp n a % a = 0 := Nat.mul_mod_left ..

theorem alloc_eq {n align : Nat} {a : Array UInt8} (h : 1 ≤ align) : ∃ a', alloc n align a =
    some (roundUp a.size align, a') ∧ a'.size = roundUp a.size align + n ∧
      ∀ i < a.size, (Mem.ofArray a').byte i = (Mem.ofArray a).byte i := by
  have := le_roundUp (n := a.size) h
  refine ⟨_, rfl, by simp; omega, fun i hi => ?_⟩
  simp only [Mem.ofArray, Array.getElem?_append, hi, ite_true]

theorem region_eq {m : Mem} {off n align : Nat} {used : Regions} (ha : off % align = 0)
    (hs : off + n ≤ m.size) (hn : n ≠ 0) (hr : reserved ≤ off)
    (hu : ∀ q ∈ used, q.1 + q.2 ≤ off ∨ off + n ≤ q.1) :
    region m off n align used = some (.ok ((), (off, n) :: used)) := by
  have : ¬((0, reserved) :: used).any (shares (off, n)) := by
    simp only [List.any_eq_true, decide_eq_true_eq, not_exists, not_and]
    intro q hq h
    rcases List.mem_cons.1 hq with rfl | hq
    · omega
    · have := hu q hq; omega
  unfold region
  rw [ite_eq_right (by omega), ite_eq_right (by omega), ite_eq_right hn, ite_eq_right this]

/-- `head` writes a pointer to a new region, and `w` the bytes of the region. The read claims the
region that the pointer `head` leads to. -/
theorem Good.points {γ : Type} {n align : Nat} {head w : Nat → Write Unit} {hdr : Mem → γ} {g : Nat → γ}
    {r : Mem → Nat → Read α} {r' : Mem → γ → Read α} (hn : n ≠ 0) (ha : 1 ≤ align)
    (hh : ∀ ptr, Good (head ptr) (fun m => Pure.pure (hdr m)) (g ptr) lo hi)
    (hb : ∀ ptr, Good (w ptr) (fun m => r m ptr) x ptr (ptr + n))
    (hr : ∀ m ptr, ptr ≠ 0 → ptr < 256 ^ 4 → r' m (g ptr) = do region m ptr n align; r m ptr) :
    Good (do let ptr ← alloc n align; head ptr; w ptr) (fun m => r' m (hdr m)) x lo hi := fun a ha' hi => by
  obtain ⟨a₁, hw₁, hs₁, hf₁⟩ := alloc_eq (n := n) (a := a) ha
  have hle := le_roundUp (n := a.size) ha
  have hmod := roundUp_mod (n := a.size) (a := align)
  generalize roundUp a.size align = ptr at *
  obtain ⟨a₂, hw₂, hs₂, hf₂, hr₂⟩ := hh ptr a₁ (by omega) (by omega)
  obtain ⟨a₃, hw₃, hs₃, hf₃, hr₃⟩ := hb ptr a₂ (by omega) (by omega)
  refine ⟨a₃, by rw [Write.bind_eq hw₁, Write.bind_eq hw₂, hw₃], by omega, fun i hi h => ?_, fun m u h₁ h₂ h₃ h₄ => ?_⟩
  · rw [hf₃ i (by omega) (by omega), hf₂ i (by omega) (by omega), hf₁ i hi]
  · obtain ⟨new, e, -⟩ := hr₂ m u (by omega) h₂
      (fun i hi => by rw [h₃ i (by omega), hf₃ i (by omega) (by omega)]) fun q hq => by have := h₄ q hq; omega
    have hg : hdr m = g ptr := Read.pure_eq e
    unfold reserved at ha'
    unfold maxArena at h₂
    obtain ⟨new, e, hn'⟩ := hr₃ m ((ptr, n) :: u) h₁ (by unfold maxArena; omega) (fun i hi => h₃ i (by omega))
      fun q hq => by
        rcases List.mem_cons.1 hq with rfl | hq
        · simp only; omega
        · have := h₄ q hq; omega
    refine ⟨new ++ [(ptr, n)], ?_, fun q hq => ?_⟩
    · show r' m (hdr m) u = _
      rw [hg, hr m ptr (by omega) (by omega), Read.bind_eq (region_eq hmod (by omega) hn (by unfold reserved; omega)
        fun q hq => by have := h₄ q hq; omega), List.append_assoc]
      exact e
    · rcases List.mem_append.1 hq with hq | hq
      · have := hn' q hq; omega
      · cases List.mem_singleton.1 hq; simp only; omega

/-! ## Parts in order -/

/-- Whether the parts `xs` are in order, without overlap, in bytes `lo` to `hi`. -/
def Laid (off size : α → Nat) (lo hi : Nat) : List α → Prop
  | [] => lo ≤ hi
  | x :: xs => lo ≤ off x ∧ Laid off size (off x + size x) hi xs

theorem Laid.le {off size : α → Nat} {xs : List α} (h : Laid off size lo hi xs) : lo ≤ hi := by
  induction xs generalizing lo with
  | nil => exact h
  | cons _ _ ih => have := ih h.2; have := h.1; omega

theorem laid_range {base size j len : Nat} :
    Laid (base + · * size) (fun _ => size) (base + j * size) (base + (j + len) * size) (List.range' j len) := by
  induction len generalizing j with
  | zero => exact Nat.le_refl _
  | succ len ih =>
    refine ⟨Nat.le_refl _, ?_⟩
    have := ih (j := j + 1)
    rwa [Nat.succ_mul, ← Nat.add_assoc, show j + 1 + len = j + (len + 1) by omega] at this

theorem Good.mapM {β : Type} {off size : α → Nat} {w : α → β → Write Unit} {r : Mem → α → Read β} {xs : List α}
    {ys : List β} (hl : ys.length = xs.length) (laid : Laid off size lo hi xs)
    (h : ∀ p ∈ xs.zip ys, Good (w p.1 p.2) (fun m => r m p.1) p.2 (off p.1) (off p.1 + size p.1)) :
    Good ((xs.zip ys).forM fun p => w p.1 p.2) (fun m => xs.mapM (r m)) ys lo hi := by
  induction xs generalizing ys lo with
  | nil => cases ys with
    | nil => exact .pure fun _ => List.mapM_nil
    | cons => cases hl
  | cons x xs ih => cases ys with
    | nil => cases hl
    | cons y ys =>
      simp only [List.mapM_cons]
      have h₁ := (h (x, y) (List.mem_cons_self ..)).mono laid.1 (Nat.le_refl _)
      have h₂ := ih (Nat.succ.inj hl) laid.2 fun p hp => h p (List.mem_cons_of_mem _ hp)
      refine .seq (r' := fun m y => do return y :: (← xs.mapM (r m))) h₁
        (.next (r' := fun _ ys => Pure.pure (y :: ys)) h₂ fun _ _ => rfl) ?_ laid.2.le
      have := laid.1; simp only; omega

theorem laid_fields {p base start : Nat} {fields : List Field} {parts : List Node}
    (hp : fields.mapM (l.part p ·.type) = some parts) (ho : fields.map (·.offset) = (offsets start parts).1)
    (ha : ∀ e ∈ parts, 1 ≤ e.align) :
    Laid (base + ·.offset) (fun f => ((l.part p f.type).map (·.size)).getD 0) (base + start)
      (base + (offsets start parts).2) fields := by
  induction fields generalizing start parts with
  | nil => cases hp; exact Nat.le_refl _
  | cons f fields ih =>
    simp only [List.mapM_cons, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.pure_def,
      Option.some.injEq] at hp
    obtain ⟨e, he, parts, hp, rfl⟩ := hp
    simp only [offsets, List.map_cons, List.cons.injEq] at ho ⊢
    have := le_roundUp (n := start) (ha e (List.mem_cons_self ..))
    refine ⟨by simp only; omega, ?_⟩
    have := ih hp ho.2 fun e he => ha e (List.mem_cons_of_mem _ he)
    simpa only [he, Option.map_some, Option.getD_some, ho.1, Nat.add_assoc] using this

/-! ## Values -/

theorem lift_some {a : α} : (liftM (some a) : Write α) = Pure.pure a := rfl

theorem deep_eq {n : Node} {off level : Nat} (h : level + n.height ≤ maxLevel) :
    deep n off level = Pure.pure () := by
  unfold deep; rw [ite_eq_right (by omega)]

/-- A string, list or map of `n` elements. `w` writes the elements, and `r` reads them. -/
theorem Good.items {off n size align : Nat} {w : Nat → Write Unit} {r : Mem → Nat × Nat → Read α}
    (hs : 1 ≤ size) (ha : 1 ≤ align) (hr : align ≤ reserved) (hn : n * size < maxBytes)
    (empty : n = 0 → w align = Pure.pure () ∧ ∀ m, r m (align, 0) = Pure.pure x)
    (h : n ≠ 0 → ∀ ptr, Good (w ptr) (fun m => r m (ptr, n)) x ptr (ptr + n * size)) :
    Good (do w (← putItems off n size align)) (fun m => do r m (← Spec.items m off size align)) x off (off + 8) := by
  have header ptr : Good (do Spec.put off 4 ptr; Spec.put (off + 4) 4 n)
      (fun m => Pure.pure (m.uint off 4, m.uint (off + 4) 4)) (ptr % 256 ^ 4, n % 256 ^ 4) off (off + 8) :=
    .seq (r' := fun m x => do return (x, ← (Pure.pure (m.uint (off + 4) 4) : Read Nat))) .put
      (.next (r' := fun _ y => Pure.pure (_, y)) .put fun _ _ => rfl) (by omega) (by omega)
  let r' (m : Mem) (x : Nat × Nat) : Read α := do
    if maxBytes ≤ x.2 * size then fail .tooLarge off
    region m x.1 (x.2 * size) align
    r m x
  have read m : (do r m (← Spec.items m off size align)) = r' m (m.uint off 4, m.uint (off + 4) 4) := by
    simp only [Spec.items, r']
    split <;> simp only [bind_assoc, pure_bind]
  have small : n < 256 ^ 4 := by
    have := Nat.le_mul_of_pos_right n hs
    unfold maxBytes at hn; omega
  have mod {ptr} (h : ptr < 256 ^ 4) : (ptr % 256 ^ 4, n % 256 ^ 4) = (ptr, n) := by
    rw [Nat.mod_eq_of_lt h, Nat.mod_eq_of_lt small]
  simp only [read]
  unfold putItems
  by_cases h₀ : n = 0
  · subst h₀
    simp only [ite_true, bind_assoc, pure_bind, (empty rfl).1]
    have := (header align).next (r' := r') (y := x) fun m hm => by
      rw [mod (by unfold reserved at hr; omega)]
      have : region m align (0 * size) align = Pure.pure () := by
        funext s
        unfold region
        rw [ite_eq_right (by simp), ite_eq_right (by omega), ite_eq_left (by omega)]; rfl
      simp only [r', this, pure_bind, (empty rfl).2]
      rw [ite_eq_right (by unfold maxBytes; omega)]
    simpa using this
  · simp only [h₀, ite_false, bind_assoc, pure_bind]
    have := Good.points (r' := r') (Nat.mul_ne_zero h₀ (by omega)) ha header (h h₀) fun m ptr _ hp => by
      rw [mod hp]
      simp only [r']
      rw [ite_eq_right (by omega)]
    simpa only [bind_assoc] using this

theorem Schemas.Ends.parts (wf : l.WellFormed) {t t' : Ty} {n d : Node} {form : Form} (ends : l.Ends t t' d form)
    (h : l.node t = some n) (values : n.kind.hasValues) : d.Parts l t'.place form ∧ d.size = n.size := by
  obtain ⟨_, _, _, data, -, hf, parts, size, -, -⟩ := wf.ends h values
  cases ends.1.symm.trans data
  cases ends.2.symm.trans hf
  exact ⟨parts, size⟩

theorem Good.unfold {t : Ty} {v : Value} {off level : Nat} {w : Write Unit} {r : Mem → Read Value}
    (hw : write l t v off = w) (hr : ∀ m, Spec.value l m t off level = r m) (h : Good w r v lo hi) :
    Good (write l t v off) (fun m => Spec.value l m t off level) v lo hi := by
  rw [hw]; simpa only [hr] using h

theorem Schemas.WellFormed.align_le (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n)
    (values : n.kind.hasValues) : n.align ≤ reserved := by
  obtain ⟨t', d, form, -, -, -, parts, size, align, height⟩ := wf.ends h values
  rw [← align]
  cases form with
  | bits | bool | char | text => simp only [Node.Parts] at parts; unfold reserved; omega
  | list | box | map => obtain ⟨-, h₂, -⟩ := parts; unfold reserved; omega
  | flags count => simp only [Node.Parts] at parts; have := flagsSize_eq count; unfold reserved; omega
  | array i len =>
    obtain ⟨hl, e, he, h₁, h₂, h₃⟩ := parts
    obtain ⟨he, hv⟩ := part_eq_some.1 he
    have : e.size ≤ len * e.size := Nat.le_mul_of_pos_left _ (Nat.pos_of_ne_zero hl)
    exact h₃ ▸ wf.align_le he hv
  | fields fs =>
    obtain ⟨ne, parts, hp, -, ha, hs, hh⟩ := parts
    refine ha ▸ largest_ind (P := (· ≤ reserved)) (by decide) fun e he => ?_
    obtain ⟨f, -, hf⟩ := (mapM_some hp).2 e he
    obtain ⟨hf, hv⟩ := part_eq_some.1 hf
    have := (wf.fit hp ha hs).2.2 e he
    have : e.height ≤ largest (·.height) parts 0 := le_largest he
    exact wf.align_le hf hv
  | cases ps size level =>
    obtain ⟨hd, parts, hp, ha, hs⟩ := parts
    refine ha ▸ largest_ind (P := (· ≤ reserved)) (by have := discSize_eq ps.length; unfold reserved; omega) fun e he => ?_
    obtain ⟨i, -, hi⟩ := (mapM_some hp).2 e he
    obtain ⟨hi, hv⟩ := part_eq_some.1 hi
    have h₁ : 1 ≤ d.align := ha ▸ Nat.le_trans (hd ▸ one_le_discSize _) least_le_largest
    have := le_roundUp (n := d.align + largest (·.size) parts 0) h₁
    have : e.size ≤ largest (·.size) parts 0 := le_largest he
    exact wf.align_le hi hv
termination_by (n.size, n.height)
decreasing_by all_goals simp only [Prod.lex_def]; omega

/-- The entries of a map, which a read collects in reverse. -/
theorem Good.entries {w : Nat → Value → Write Unit} {f : Mem → List Value → Nat → Read (List Value)}
    {base size : Nat} {kind : Kind} {es : List Entry} (asc : Ascending kind es)
    (h : ∀ e ∈ es, ∀ off before k, off = base + k * size → above kind e.1 before →
      Good (w off e.value) (fun m => f m before k) (e.value :: before) off (off + size)) :
    Good (((List.range es.length).zip (es.map Entry.value).reverse).forM fun x => w (base + x.1 * size) x.2)
      (fun m => (List.range es.length).foldlM (f m) []) (es.map Entry.value) base (base + es.length * size) := by
  induction es with
  | nil => exact .pure fun _ => rfl
  | cons e es ih =>
    have h₁ := ih asc.2 fun e he => h e (List.mem_cons_of_mem _ he)
    have h₂ := h e (List.mem_cons_self ..) (base + es.length * size) _ es.length rfl asc.1
    have := Nat.succ_mul es.length size
    have := h₁.seq (r' := fun m b => f m b es.length) h₂ (by omega) (by omega)
    simp only [List.length_cons, List.range_succ, List.map_cons, List.reverse_cons]
    rw [List.zip_append (by simp)]
    simp only [List.zip_cons_cons, List.zip_nil_left, List.forM_eq_forM, List.forM_append, List.foldlM_append, List.forM_cons,
      List.forM_nil, List.foldlM_cons, List.foldlM_nil, bind_pure, bind_pure_unit]
    simpa only [Nat.succ_mul, ← Nat.add_assoc, List.forM_eq_forM] using this

/-- An entry of a map, whose key is at its start. -/
theorem Good.entry {p off size : Nat} {k v : Field} {kn vn : Node} {level : Nat} {key val : Value} {kind : Kind}
    {before : List Value} (k₀ : k.offset = 0)
    (hk : Good (write l ⟨p, k.type⟩ key off) (fun m => Spec.value l m ⟨p, k.type⟩ off level) key off (off + kn.size))
    (hv : Good (write l ⟨p, v.type⟩ val (off + v.offset)) (fun m => Spec.value l m ⟨p, v.type⟩ (off + v.offset) level) val
      (off + v.offset) (off + v.offset + vn.size))
    (h₁ : off + kn.size ≤ off + v.offset) (h₂ : off + v.offset + vn.size ≤ off + size)
    (sorted : above kind key before) :
    Good (([k, v].zip [key, val]).forM fun x => write l ⟨p, x.1.type⟩ x.2 (off + x.1.offset))
      (fun m => do
        let key ← Spec.value l m ⟨p, k.type⟩ off level
        if ¬above kind key before then fail .unsortedMap off
        return .list [key, ← Spec.value l m ⟨p, v.type⟩ (off + v.offset) level] :: before)
      (.list [key, val] :: before) off (off + size) := by
  have w : (([k, v].zip [key, val]).forM fun x => write l ⟨p, x.1.type⟩ x.2 (off + x.1.offset)) =
      (do write l ⟨p, k.type⟩ key off; write l ⟨p, v.type⟩ val (off + v.offset)) := by
    simp only [List.zip_cons_cons, List.zip_nil_left, List.forM_eq_forM, List.forM_cons, List.forM_nil,
      bind_pure_unit, k₀, Nat.add_zero]
  rw [w]
  have hv := (hv.next (r' := fun _ v => Pure.pure (Value.list [key, v] :: before)) fun _ _ => rfl).mono (Nat.le_refl _) h₂
  let next (m : Mem) (key : Value) : Read (List Value) := do
    if ¬above kind key before then fail .unsortedMap off
    return .list [key, ← Spec.value l m ⟨p, v.type⟩ (off + v.offset) level] :: before
  have hv : Good (write l ⟨p, v.type⟩ val (off + v.offset)) (fun m => next m key) (.list [key, val] :: before)
      (off + v.offset) (off + size) := by
    simp only [next, not_not_intro sorted, ite_false]; exact hv
  exact (hk.mono (Nat.le_refl _) h₁).seq (r' := next) hv (by omega) (by omega)

set_option hygiene false in
/-- Goes to what `write` and `value` do with the form that `he` gives, whose parts are then `parts`. -/
local macro "of_form" : tactic => `(tactic| (
  obtain ⟨parts, size⟩ := he.parts wf h values
  rw [← size]
  refine .unfold (write.eq_1 ..) (fun m => value.eq_1 ..) ?_
  simp only [he.1, he.2, lift_some, given_some, pure_bind]))

theorem Valid.good (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n)
    (values : n.kind.hasValues) {level : Nat} {v : Value} (hv : Valid l t level v) (off : Nat) :
    Good (write l t v off) (fun m => value l m t off level) v off (off + n.size) := by
  induction hv generalizing n off with
  | bits he hx =>
    of_form
    rw [← parts.1] at hx ⊢
    exact .next (r' := fun _ x => pure (Value.bits x)) .put fun _ _ => by rw [Nat.mod_eq_of_lt hx]
  | bool he hx =>
    of_form
    rw [parts.1]
    refine .next (r' := fun _ x => do
      if 1 < x then fail .badBool off
      return Value.bits x) .put fun _ _ => ?_
    rw [Nat.mod_eq_of_lt (by omega), ite_eq_right (by omega)]
  | char he hx =>
    of_form
    rw [parts.1]
    have := hx.elim (fun h => Nat.lt_trans h (by decide : 0xd800 < 256 ^ 4)) fun h => Nat.lt_trans h.2 (by decide : 0x110000 < 256 ^ 4)
    refine .next (r' := fun _ x => do
      if ¬x.isValidChar then fail .badChar off
      return Value.bits x) .put fun _ _ => ?_
    rw [Nat.mod_eq_of_lt this, ite_eq_right (not_not_intro hx)]
  | @flags _ _ _ count _ _ he hs hx =>
    of_form
    refine .next (r' := fun _ x => do
      if 2 ^ count ≤ x then fail .badFlags off
      return Value.bits x) .put fun _ _ => ?_
    rw [Nat.mod_eq_of_lt hs, ite_eq_right (by omega)]
  | @text _ _ _ _ bytes he hl hu =>
    of_form
    rw [parts.1]
    refine .items (r := fun m x => do
      if ¬(ByteArray.mk (m.bytes x.1 x.2).toArray).validateUTF8 then fail .badUtf8 x.1
      return Value.string (m.bytes x.1 x.2)) (n := bytes.length) (Nat.le_refl 1) (Nat.le_refl 1) (by decide) (by omega) (fun h => ?_) fun _ ptr => ?_
    · cases List.eq_nil_of_length_eq_zero h
      exact ⟨rfl, fun m => ite_eq_right (not_not_intro hu)⟩
    · rw [Nat.mul_one]
      refine .next (r' := fun _ bytes => do
        if ¬(ByteArray.mk bytes.toArray).validateUTF8 then fail .badUtf8 ptr
        return Value.string bytes) .store fun _ _ => ?_
      rw [ite_eq_right (not_not_intro hu)]
  | @list _ t' _ i e level vs he hn hs hd ha ih =>
    of_form
    obtain ⟨hz, -, _, part⟩ := parts
    obtain ⟨hn', hv⟩ := part_eq_some.1 part
    cases hn.symm.trans hn'
    obtain ⟨h₁, h₂⟩ := wf.pos hn hv
    simp only [hn, lift_some, given_some, pure_bind]
    rw [hz]
    refine .items (r := fun m x => do
        if 0 < x.2 then deep e x.1 (level + 1)
        return Value.list (← (List.range x.2).mapM fun k => value l m ⟨t'.place, i⟩ (x.1 + k * e.size) (level + 1)))
      h₁ h₂ (wf.align_le hn hv) hs (fun h => ?_) fun ne ptr => ?_
    · cases List.eq_nil_of_length_eq_zero h
      exact ⟨rfl, fun _ => rfl⟩
    · have pos := Nat.pos_of_ne_zero ne
      simp only [pos, ite_true, deep_eq (hd (List.ne_nil_of_length_pos pos)), pure_bind]
      have laid := laid_range (base := ptr) (size := e.size) (j := 0) (len := vs.length)
      rw [← List.range_eq_range', Nat.zero_mul, Nat.zero_add, Nat.add_zero] at laid
      exact .next (r' := fun _ vs => pure (Value.list vs)) (.mapM (w := fun k v => write l ⟨t'.place, i⟩ v (ptr + k * e.size))
        (r := fun m k => value l m ⟨t'.place, i⟩ (ptr + k * e.size) (level + 1)) (by simp) laid
        fun p hp => ih _ (List.of_mem_zip hp).2 hn hv _) fun _ _ => rfl
  | @array _ t' _ i level vs he ha ih =>
    of_form
    obtain ⟨-, e, part, hz, -⟩ := parts
    obtain ⟨hn, hv⟩ := part_eq_some.1 part
    simp only [hn, lift_some, given_some, pure_bind]
    rw [hz]
    have laid := laid_range (base := off) (size := e.size) (j := 0) (len := vs.length)
    rw [← List.range_eq_range', Nat.zero_mul, Nat.zero_add, Nat.add_zero] at laid
    exact .next (r' := fun _ vs => pure (Value.list vs)) (.mapM (w := fun k v => write l ⟨t'.place, i⟩ v (off + k * e.size))
      (r := fun m k => value l m ⟨t'.place, i⟩ (off + k * e.size) (level + 1)) (by simp) laid
      fun p hp => ih _ (List.of_mem_zip hp).2 hn hv _) fun _ _ => rfl
  | @box _ t' _ i e level v he hn hd _ ih =>
    of_form
    obtain ⟨hz, -, _, part⟩ := parts
    obtain ⟨hn', hv⟩ := part_eq_some.1 part
    cases hn.symm.trans hn'
    obtain ⟨h₁, h₂⟩ := wf.pos hn hv
    simp only [hn, lift_some, given_some, pure_bind]
    rw [hz]
    refine .points (hdr := fun m => m.uint off 4) (r := fun m ptr => do
        return Value.box (← value l m ⟨t'.place, i⟩ ptr level)) (r' := fun m ptr => do
        if ptr = 0 then fail .nullBox off
        region m ptr e.size e.align
        deep e ptr level
        return Value.box (← value l m ⟨t'.place, i⟩ ptr level))
      (by omega) h₂ (fun _ => .put) (fun ptr => .next (r' := fun _ v => pure (Value.box v)) (ih hn hv ptr) fun _ _ => rfl)
      fun m ptr h₀ hp => ?_
    rw [Nat.mod_eq_of_lt hp, ite_eq_right h₀, deep_eq hd]
    simp only [pure_bind]
  | @fields _ t' _ fs level vs he hl ha ih =>
    of_form
    obtain ⟨-, ps, hp, ho, ha, hs, -⟩ := parts
    obtain ⟨pos, end_le, -⟩ := wf.fit hp ha hs
    have laid := laid_fields (base := off) hp ho pos
    refine .mono (.next (r' := fun _ vs => pure (Value.list vs)) (.mapM (w := fun f v => write l ⟨t'.place, f.type⟩ v (off + f.offset))
      (r := fun m f => value l m ⟨t'.place, f.type⟩ (off + f.offset) (level + 1)) hl laid
      fun p hz => ?_) fun _ _ => rfl) (Nat.le_refl _) (by omega)
    obtain ⟨e, -, part⟩ := (mapM_some hp).1 p.1 (List.of_mem_zip hz).1
    obtain ⟨hn, hv⟩ := part_eq_some.1 part
    simpa only [part, Option.map_some, Option.getD_some] using ih p hz hn hv (off + p.1.offset)
  | @case _ t' d payloads sz add c level he hc hp =>
    of_form
    obtain ⟨hd, ps, -, ha, hs⟩ := parts
    have h₁ : sz ≤ d.align := ha ▸ least_le_largest
    have h₂ := le_roundUp (n := d.align + largest (·.size) ps 0) (Nat.le_trans (hd ▸ one_le_discSize _) h₁)
    simp only [hp, bind_pure_unit]
    refine .mono (.next (r' := fun m x => do
      let some p := payloads[x]? | fail .badDiscriminant off
      let some i := p | return Value.case x none
      deep (← given (l.node ⟨t'.place, i⟩)) (off + d.align) (level + add)
      return Value.case x (some (← value l m ⟨t'.place, i⟩ (off + d.align) (level + add)))) .put fun _ _ => ?_)
      (Nat.le_refl _) (by omega)
    simp only [Nat.mod_eq_of_lt hc, hp]
  | @payload _ t' d payloads sz add c i e level v he hc hp hn hl _ ih =>
    of_form
    obtain ⟨hd, ps, hps, ha, hs⟩ := parts
    have h₁ : sz ≤ d.align := ha ▸ least_le_largest
    have h₂ := le_roundUp (n := d.align + largest (·.size) ps 0) (Nat.le_trans (hd ▸ one_le_discSize _) h₁)
    obtain ⟨e', he', part⟩ := (mapM_some hps).1 i (List.mem_filterMap.2 ⟨_, List.mem_of_getElem? hp, rfl⟩)
    obtain ⟨hn', hv⟩ := part_eq_some.1 part
    cases hn.symm.trans hn'
    have h₃ : e.size ≤ largest (·.size) ps 0 := le_largest he'
    simp only [hp]
    refine .seq (mid := off + sz) (r' := fun m x => do
      let some p := payloads[x]? | fail .badDiscriminant off
      let some i := p | return Value.case x none
      deep (← given (l.node ⟨t'.place, i⟩)) (off + d.align) (level + add)
      return Value.case x (some (← value l m ⟨t'.place, i⟩ (off + d.align) (level + add)))) .put ?_ ?_ ?_
    case refine_2 | refine_3 => omega
    simp only [Nat.mod_eq_of_lt hc, hp, hn, given_some, pure_bind, deep_eq hl]
    exact .mono (lo := off + d.align) (hi := off + d.align + e.size)
      (.next (r' := fun _ v => pure (Value.case c (some v))) (ih hn hv _) fun _ _ => rfl) (by omega) (by omega)
  | @map _ t' _ i e k v checks kn vn level es he hn hr hk hv hs hd _ _ asc ihk ihv =>
    of_form
    obtain ⟨hz, -, _, _, _, _, _, part, hr', partk, -⟩ := parts
    obtain ⟨hn', hev⟩ := part_eq_some.1 part
    cases hn.symm.trans hn'
    cases hr.symm.trans hr'
    obtain ⟨hk', hkv⟩ := part_eq_some.1 partk
    cases hk.symm.trans hk'
    obtain ⟨h₁, h₂⟩ := wf.pos hn hev
    -- The fields of the entry.
    obtain ⟨_, ends⟩ : ∃ form, l.Ends ⟨t'.place, i⟩ ⟨t'.place, i⟩ e form := ⟨.fields [k, v], Schemas.data_self hn (by simp [hr]), by simp [Node.form, hr]⟩
    have form : e.form = some (.fields [k, v]) := by simp [Node.form, hr]
    cases Option.some.inj (ends.2.symm.trans form)
    obtain ⟨⟨-, ps, hps, ho, ha, hes, -⟩, -⟩ := ends.parts wf hn hev
    obtain ⟨pos, end_le, -⟩ := wf.fit hps ha hes
    have laid base := laid_fields (base := base) hps ho pos
    obtain ⟨vn', -, partv⟩ := (mapM_some hps).1 v (by simp)
    obtain ⟨hv', hvv⟩ := part_eq_some.1 partv
    cases hv.symm.trans hv'
    have k₀ : k.offset = 0 := by
      cases ps with
      | nil => simp [offsets] at ho
      | cons =>
        simp only [offsets, List.map_cons, List.cons.injEq] at ho
        rw [ho.1]; simp [roundUp, Nat.div_eq_of_lt, Nat.sub_lt (pos _ (List.mem_cons_self ..)) Nat.one_pos]
    simp only [Laid, partk, partv, Option.map_some, Option.getD_some, k₀, Nat.add_zero] at laid
    let entry (m : Mem) (ptr : Nat) (before : List Value) (j : Nat) : Read (List Value) := do
      let key ← value l m ⟨t'.place, k.type⟩ (ptr + j * e.size) (level + 1)
      if ¬above kn.kind key before then fail .unsortedMap (ptr + j * e.size)
      return .list [key, ← value l m ⟨t'.place, v.type⟩ (ptr + j * e.size + v.offset) (level + 1)] :: before
    simp only [hn, hr, hv, hk, lift_some, given_some, pure_bind]
    rw [hz]
    refine .items (r := fun m x => do
        if 0 < x.2 then deep vn (x.1 + v.offset) (level + 1)
        return Value.list (← (List.range x.2).foldlM (entry m x.1) []).reverse)
      h₁ h₂ (wf.align_le hn hev) (by simpa using hs) (fun h => ?_) fun ne ptr => ?_
    · have : es = [] := by simpa using h
      subst this
      exact ⟨rfl, fun _ => rfl⟩
    · have ne : 0 < es.length := by simpa using Nat.pos_of_ne_zero ne
      simp only [List.length_reverse, List.length_map, ne, ite_true, deep_eq (hd (List.ne_nil_of_length_pos ne)), pure_bind]
      refine .next (r' := fun _ vs => pure (Value.list vs.reverse)) (.entries (w := fun off v => write l ⟨t'.place, i⟩ v off)
        asc fun en hen off before j hoff sorted => ?_) fun _ _ => rfl
      subst hoff
      obtain ⟨l₁, l₂, l₃⟩ := laid (ptr + j * e.size)
      rw [write.eq_1]
      simp only [ends.1, form, lift_some, pure_bind, Entry.value]
      exact .entry k₀ (ihk en hen hk hkv _) (ihv en hen hv hvv _) l₂ (by omega) sorted

/-- A copy of a value that validation gives, put in any arena, is valid there and is that value. A
copy also leaves what was in the arena as it was. -/
theorem copy_validates (wf : l.WellFormed) {t : Ty} {n : Node} (h : l.node t = some n)
    (values : n.kind.hasValues) {m : Mem} {off : Nat} {v : Value} {used : Regions}
    (valid : validate l m t off = some (.ok (v, used))) {before : Array UInt8} (hb : reserved ≤ before.size) :
    ∃ at_ after, copy l t v before = some (at_, after) ∧
      (∀ i < before.size, (Mem.ofArray after).byte i = (Mem.ofArray before).byte i) ∧
      (after.size ≤ maxArena → ∃ used, validate l (.ofArray after) t at_ = some (.ok (v, used))) := by
  obtain ⟨_, hr, hv⟩ := total (m := m) wf h values off
  cases valid.symm.trans hr
  obtain ⟨deep, hv⟩ := hv v used rfl
  obtain ⟨pos, al⟩ := wf.pos h values
  obtain ⟨a₁, hw₁, hs₁, hf₁⟩ := alloc_eq (n := n.size) (a := before) al
  have hle := le_roundUp (n := before.size) al
  have hmod := roundUp_mod (n := before.size) (a := n.align)
  generalize roundUp before.size n.align = at_ at *
  obtain ⟨a₂, hw₂, hs₂, hf₂, hr₂⟩ := hv.good wf h values at_ a₁ (by omega) (by omega)
  refine ⟨at_, a₂, ?_, fun i hi => by rw [hf₂ i (by omega) (by omega), hf₁ i hi], fun small => ?_⟩
  · unfold copy
    simp only [h, lift_some, pure_bind]
    rw [Write.bind_eq hw₁, Write.bind_eq hw₂]; rfl
  · have size : (Mem.ofArray a₂).size = a₂.size := rfl
    obtain ⟨new, e, -⟩ := hr₂ (.ofArray a₂) [(at_, n.size)] (Nat.le_refl _) small (fun _ _ => rfl) fun q hq => by
      cases List.mem_singleton.1 hq; exact .inl (by simp only; omega)
    refine ⟨new ++ [(at_, n.size)], ?_⟩
    unfold validate arena
    rw [ite_eq_right (by rw [size]; omega)]
    simp only [h, given_some, pure_bind, deep_eq (show 0 + n.height ≤ maxLevel by omega)]
    rw [Read.bind_eq (region_eq hmod (by rw [size]; omega) (by omega) (by omega) fun _ h => absurd h List.not_mem_nil)]
    exact e

end Spec
