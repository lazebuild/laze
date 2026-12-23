import Spec.Value

/-! The values that a type has, without the bytes that they are read from. -/

namespace Spec

/-- An entry of a map. -/
abbrev Entry := Value × Value

def Entry.value (e : Entry) : Value := .list [e.1, e.2]

/-- Whether each key is greater than the one before it. The last entry of the map is first. -/
def Ascending (kind : Kind) : List Entry → Prop
  | [] => True
  | e :: before => above kind e.1 (before.map Entry.value) ∧ Ascending kind before

/-- Whether `t` ends at the data node `n` at `t'`, of this form. -/
def Schemas.Ends (l : Schemas) (t t' : Ty) (n : Node) (form : Form) : Prop :=
  l.data t = some (t', n) ∧ n.form = some form

/-- The values of the type `t` that fit in a value at `level`. -/
inductive Valid (l : Schemas) : (t : Ty) → (level : Nat) → Value → Prop
  | bits {t t' n size level x} : l.Ends t t' n (.bits size) → x < 256 ^ size → Valid l t level (.bits x)
  | bool {t t' n level x} : l.Ends t t' n .bool → x ≤ 1 → Valid l t level (.bits x)
  | char {t t' n level x} : l.Ends t t' n .char → x.isValidChar → Valid l t level (.bits x)
  | flags {t t' n count level x} : l.Ends t t' n (.flags count) → x < 256 ^ n.size → x < 2 ^ count →
      Valid l t level (.bits x)
  | text {t t' n level bytes} : l.Ends t t' n .text → bytes.length < maxBytes →
      (ByteArray.mk bytes.toArray).validateUTF8 → Valid l t level (.string bytes)
  | list {t t' n i e level vs} : l.Ends t t' n (.list i) → l.node ⟨t'.place, i⟩ = some e →
      vs.length * e.size < maxBytes → (vs ≠ [] → level + 1 + e.height ≤ maxLevel) →
      (∀ v ∈ vs, Valid l ⟨t'.place, i⟩ (level + 1) v) → Valid l t level (.list vs)
  | array {t t' n i level vs} : l.Ends t t' n (.array i vs.length) →
      (∀ v ∈ vs, Valid l ⟨t'.place, i⟩ (level + 1) v) → Valid l t level (.list vs)
  | map {t t' n i e k v checks kn vn level} {es : List Entry} : l.Ends t t' n (.map i) →
      l.node ⟨t'.place, i⟩ = some e → e.shape = .record [k, v] checks →
      l.node ⟨t'.place, k.type⟩ = some kn → l.node ⟨t'.place, v.type⟩ = some vn →
      es.length * e.size < maxBytes → (es ≠ [] → level + 1 + vn.height ≤ maxLevel) →
      (∀ e ∈ es, Valid l ⟨t'.place, k.type⟩ (level + 1) e.1) →
      (∀ e ∈ es, Valid l ⟨t'.place, v.type⟩ (level + 1) e.2) → Ascending kn.kind es →
      Valid l t level (.list (es.map Entry.value).reverse)
  | box {t t' n i e level v} : l.Ends t t' n (.box i) → l.node ⟨t'.place, i⟩ = some e →
      level + e.height ≤ maxLevel → Valid l ⟨t'.place, i⟩ level v → Valid l t level (.box v)
  | fields {t t' n fields level vs} : l.Ends t t' n (.fields fields) → vs.length = fields.length →
      (∀ p ∈ fields.zip vs, Valid l ⟨t'.place, p.1.type⟩ (level + 1) p.2) → Valid l t level (.list vs)
  | case {t t' n payloads size add c level} : l.Ends t t' n (.cases payloads size add) →
      c < 256 ^ size → payloads[c]? = some none → Valid l t level (.case c none)
  | payload {t t' n payloads size add c i e level v} : l.Ends t t' n (.cases payloads size add) →
      c < 256 ^ size → payloads[c]? = some (some i) → l.node ⟨t'.place, i⟩ = some e →
      level + add + e.height ≤ maxLevel → Valid l ⟨t'.place, i⟩ (level + add) v →
      Valid l t level (.case c (some v))

end Spec
