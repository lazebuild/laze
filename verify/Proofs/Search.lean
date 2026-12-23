import Proofs.Reader

/-! The binary search of a map finds the entry of a key, or where it would go. -/

open Aeneas Aeneas.Std Result

namespace laze
open view.read (View)
open formats.layout (NodeKind)
open Spec (Schemas Node Value)

theorem less_trans {kind : Spec.Kind} {a b c : Value} (h : Spec.less kind a b) (h' : Spec.less kind b c) : Spec.less kind a c := by
  cases a <;> cases b <;> try exact absurd h Bool.false_ne_true
  all_goals cases c <;> try exact absurd h' Bool.false_ne_true
  · cases kind <;> simp only [Spec.less, decide_eq_true_eq] at h h' ⊢ <;> omega
  · simp only [Spec.less, decide_eq_true_eq] at h h' ⊢; exact List.lt_trans h h'

/-- Each key is less than all the keys after it, not only the next. -/
theorem ascending_pairwise {kind : Spec.Kind} {es : List Spec.Entry} (h : Spec.Ascending kind es) :
    es.reverse.Pairwise fun a b => Spec.less kind a.1 b.1 := by
  rw [List.pairwise_reverse]
  induction es with
  | nil => exact .nil
  | cons e es ih =>
    refine .cons (fun b hb => ?_) (ih h.2)
    cases es with
    | nil => cases hb
    | cons p es =>
      have next : Spec.less kind p.1 e.1 := h.1
      rcases List.mem_cons.1 hb with rfl | hb
      · exact next
      · exact less_trans ((List.pairwise_cons.1 (ih h.2)).1 b hb) next

/-- What a search gives: the index of the entry of `key`, or the index where it would go, after the lesser keys and before the greater. -/
def Found (kind : Spec.Kind) (es : List Spec.Entry) (key : Value) : core.result.Result U32 U32 → Prop
  | .Ok i => ∃ h : i.val < es.length, es[i.val].1 = key
  | .Err i => i.val ≤ es.length ∧ (∀ j (h : j < es.length), j < i.val → Spec.less kind es[j].1 key) ∧
      ∀ j (h : j < es.length), i.val ≤ j → Spec.less kind key es[j].1

variable {l : Schemas} {t : Spec.Ty}

/-- A key that the spec reads is good to read. -/
theorem Has.key (wf : l.WellFormed) {n : Node} (node : l.node t = some n) (key : n.kind.isKey) {w : View} {x : Value} (h : Has l t w x) :
    KeyOk (mem w.mem) n.kind w.off.val ∧ x = keyAt (mem w.mem) n.kind w.off.val := by
  obtain ⟨n', hn, -, within⟩ := h.within
  cases node.symm.trans hn
  obtain ⟨level, h⟩ := h.value
  rw [value_key wf node key] at h
  obtain ⟨_, ⟨used, used', check⟩, h⟩ := h.bind
  exact ⟨key_ok wf node key check within, h.pure⟩

theorem search_eq {kind : Spec.Kind} {k : NodeKind} (hk : kindOf k = kind) {kk : view.key.KeyKind} (ek : view.key.KeyKind.of k = ok kk)
    {m : Slice U8} (small : m.length ≤ U32.max) {first stride n : U32} {es : List Spec.Entry} (order : es.Pairwise fun a b => Spec.less kind a.1 b.1)
    (hn : n.val = es.length) (within : first.val + es.length * stride.val ≤ m.length)
    (keys : ∀ i (h : i < es.length), KeyOk (mem m) kind (first.val + i * stride.val) ∧ es[i].1 = keyAt (mem m) kind (first.val + i * stride.val))
    {r : view.key.KeyRef} {key : Value} (hr : IsKey kind r key) :
    ∃ found, view.key.KeyKind.search kk m first stride n r = ok found ∧ Found kind es key found := by
  refine ok_of_spec ?_
  rw [view.key.KeyKind.search, view.key.KeyKind.search_loop]
  refine loop.spec_decr_nat (fun x => x.2.val - x.1.val) (fun x => x.1.val ≤ x.2.val ∧ x.2.val ≤ es.length ∧
    (∀ j (h : j < es.length), j < x.1.val → Spec.less kind es[j].1 key) ∧ ∀ j (h : j < es.length), x.2.val ≤ j → Spec.less kind key es[j].1) _ _ _ ?_
    ⟨by simp, by show n.val ≤ _; omega, fun _ _ h => absurd h (by simp), fun j h h' => absurd h (by have : n.val ≤ j := h'; omega)⟩
  rintro ⟨lo, hi⟩ ⟨le, top, before, after⟩
  show view.key.KeyKind.search_loop.body kk m first stride r lo hi ⦃ _ ⦄
  dsimp only at le top before after
  rw [view.key.KeyKind.search_loop.body]
  by_cases h : lo < hi
  · have h' : lo.val < hi.val := h
    have most : hi.val < 2 ^ 32 := hi.hBounds
    rw [ite_eq_left h]
    obtain ⟨a, ea, ha, -⟩ := ok_of_spec (U32.sub_spec (x := hi) (y := lo) le)
    obtain ⟨b, eb, hb⟩ := ok_of_spec (U32.div_spec a (y := 2#u32) (by decide))
    have hb : b.val = a.val / 2 := hb
    obtain ⟨mid, em, hm⟩ := ok_of_spec (U32.add_spec (x := lo) (y := b) (by scalar_tac))
    have lt : mid.val < es.length := by omega
    have one := Nat.mul_le_mul_right stride.val (Nat.le_of_lt lt)
    obtain ⟨p, ep, hp⟩ : ∃ p, core.num.U32.saturating_mul mid stride = ok p ∧ p.val = mid.val * stride.val :=
      ⟨_, rfl, by rw [dite_eq_left (by omega : mid.val * stride.val ≤ U32.max)]; rfl⟩
    have hq : (core.num.U32.saturating_add first p).val = first.val + mid.val * stride.val := by
      have small : first.val + p.val ≤ U32.max := by omega
      rw [← hp]
      simp only [core.num.U32.saturating_add, UScalar.saturating_add, UScalar.val, BitVec.toNat_ofNat]
      rw [Nat.min_eq_right (by rw [UScalar.max]; scalar_tac)]
      exact Nat.mod_eq_of_lt (show first.val + p.val < 2 ^ 32 by scalar_tac)
    obtain ⟨good, at_⟩ := keys mid.val lt
    obtain ⟨s, es', hs⟩ := slice_from (m := m) (off := core.num.U32.saturating_add first p) (by omega)
    rw [hq] at hs
    subst hk
    obtain ⟨kk', r', e₁, e₂, hr'⟩ := read_eq hs good
    cases ok_inj (ek.symm.trans e₁)
    rw [← at_] at hr'
    obtain ⟨o, eo, less, eq, greater⟩ := order_eq hr' hr
    rw [ea, bind_ok, eb, bind_ok, em, bind_ok, ep, bind_ok, lift, bind_ok, lift, bind_ok, es', bind_ok, e₂, bind_ok, eo, bind_ok]
    have pairs := List.pairwise_iff_getElem.1 order
    cases o with
    | lt =>
      obtain ⟨c, ec, hc⟩ := ok_of_spec (U32.add_spec (x := mid) (y := 1#u32) (by scalar_tac))
      have hc : c.val = mid.val + 1 := hc
      show Std.bind (mid + 1#u32) _ ⦃ _ ⦄
      rw [ec, bind_ok, WP.spec_ok]
      refine ⟨⟨by show c.val ≤ hi.val; omega, top, fun j hj hlt => ?_, after⟩, by show hi.val - c.val < hi.val - lo.val; omega⟩
      have hlt : j < c.val := hlt
      rcases Nat.lt_or_eq_of_le (show j ≤ mid.val by omega) with h | rfl
      · exact less_trans (pairs j mid.val hj lt h) (less.1 rfl)
      · exact less.1 rfl
    | eq => exact (WP.spec_ok ..).2 ⟨lt, eq.1 rfl⟩
    | gt =>
      show ok _ ⦃ _ ⦄
      rw [WP.spec_ok]
      refine ⟨⟨by show lo.val ≤ mid.val; omega, by show mid.val ≤ _; omega, before, fun j hj hle => ?_⟩, by show mid.val - lo.val < hi.val - lo.val; omega⟩
      have hle : mid.val ≤ j := hle
      rcases Nat.lt_or_eq_of_le hle with h | rfl
      · exact less_trans (greater.1 rfl) (pairs mid.val j lt hj h)
      · exact greater.1 rfl
  · have h' : ¬lo.val < hi.val := h
    rw [ite_eq_right h, WP.spec_ok]
    exact ⟨by omega, before, fun j hj hle => after j hj (by omega)⟩

/-- What `Map::find` calls finds the entry of `key` in the map at `w`. -/
theorem find_eq (wf : l.WellFormed) {w : View} {x : Value} (h : Has l t w x) {t' : Spec.Ty} {d : Node} {i : Nat} (ends : l.Ends t t' d (.map i))
    {f v : Spec.Field} (entry : Forms l ⟨t'.place, i⟩ t'.place (.fields [f, v])) {n e : Node} (node : l.node ⟨t'.place, f.type⟩ = some n)
    (enode : l.node ⟨t'.place, i⟩ = some e) {k : NodeKind} (hk : kindOf k = n.kind) {kk : view.key.KeyKind} (ek : view.key.KeyKind.of k = ok kk)
    {first stride len : U32} (ep : View.u32 w 0#u32 = ok first) (hs : stride.val = e.size) (en : View.u32 w 4#u32 = ok len)
    {r : view.key.KeyRef} {key : Value} (hr : IsKey n.kind r key) : ∃ es found, x = .list (es.map Spec.Entry.value) ∧
      view.key.KeyKind.search kk w.mem first stride len r = ok found ∧ Found n.kind es key found := by
  have room := (h.parts wf ends).2
  obtain ⟨size, -⟩ := (h.parts wf ends).1
  rw [view.read.View.u32_eq w 0#u32 (by show w.off.val + 0 + 4 ≤ _; omega)] at ep
  rw [view.read.View.u32_eq w 4#u32 (by show w.off.val + 4 + 4 ≤ _; omega)] at en
  have hp : first.val = (mem w.mem).uint w.off.val 4 := by rw [← ok_inj ep, u32At_val]; rfl
  have hn : len.val = (mem w.mem).uint (w.off.val + 4) 4 := by rw [← ok_inj en, u32At_val]; rfl
  obtain ⟨e', f', v', n', _, he, is, es, rfl, count, order, elems⟩ := h.map wf ends
  cases enode.symm.trans he
  obtain ⟨_, _, _, hn', -, eends⟩ := entry
  obtain ⟨cs, shape⟩ := is.shape
  obtain ⟨rfl, rfl⟩ : f = f' ∧ v = v' := by
    have data : l.data ⟨t'.place, i⟩ = some (⟨t'.place, i⟩, e) := Schemas.data_self (left := 257) enode (by simp [shape])
    cases data.symm.trans eends.1
    simpa [Node.form, shape, eq_comm] using eends.2
  cases node.symm.trans is.key.1
  obtain ⟨e', he', evalues, within, get⟩ := elems.within
  cases enode.symm.trans he'
  rw [List.length_reverse, List.length_map] at within
  have keys j (hj : j < es.reverse.length) : KeyOk (mem w.mem) n.kind (first.val + j * stride.val) ∧
      es.reverse[j].1 = keyAt (mem w.mem) n.kind (first.val + j * stride.val) := by
    have hj' : j < (es.map Spec.Entry.value).reverse.length := by simpa using hj
    have one := Nat.mul_le_mul_right e.size (Nat.succ_le_of_lt (List.length_reverse ▸ hj))
    rw [Nat.succ_mul] at one
    have small := h.small
    obtain ⟨off, -, ho⟩ := ok_of_spec (U32.add_spec (x := first) (y := UScalar.ofNatCore (ty := .U32) (j * stride.val) (by rw [hs]; scalar_tac)) (by
      show first.val + j * stride.val ≤ _; rw [hs]; omega))
    have ho : off.val = first.val + j * stride.val := ho
    have has : Has l ⟨t'.place, i⟩ ⟨w.mem, off⟩ (es.map Spec.Entry.value).reverse[j] := by
      refine ⟨small, ⟨e, enode, evalues, ?_⟩, ?_⟩
      · show off.val + e.size ≤ w.mem.length; rw [ho, hs]; omega
      · show ∃ level, Gets (Spec.value l (mem w.mem) _ off.val level) _
        rw [ho, hp, hs]; exact get j hj'
    obtain ⟨xs, hx, -, each⟩ := has.fields wf eends
    have value : (es.map Spec.Entry.value).reverse[j] = es.reverse[j].value := by simp
    rw [value, Spec.Entry.value] at hx
    cases hx
    have := (each 0 (by simp) (by simp) ⟨w.mem, off⟩ rfl (by show off.val = off.val + f.offset; rw [is.start]; rfl)).key wf node is.key.2
    rw [← ho]; exact this
  obtain ⟨found, eq, spec⟩ := search_eq hk ek h.small (first := first) (stride := stride) (n := len) (es := es.reverse) (ascending_pairwise order)
    (by rw [List.length_reverse, hn, count]) (by rw [List.length_reverse, hp, hs]; exact within) keys hr
  exact ⟨es.reverse, found, by rw [List.map_reverse], eq, spec⟩

end laze
