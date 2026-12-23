import Lean.Data.Json
import Spec.File
import Spec.Value

/-! Runs the spec on the conformance suites, and compares it with what Rust gives for the values that
`crates/laze/examples/spec_values.rs` writes. -/

open Lean Spec

def ofBytes (b : ByteArray) : Mem := ⟨b.size, fun i => b[i]?.getD 0⟩

def unhex (s : String) : ByteArray :=
  let digit (c : UInt8) : UInt8 := if c ≤ '9'.toUInt8 then c - '0'.toUInt8 else c - 'a'.toUInt8 + 10
  let b := s.toUTF8
  .mk ((Array.range (b.size / 2)).map fun i => digit b[2 * i]! * 16 + digit b[2 * i + 1]!)

def get (j : Json) (key : String) (α) [FromJson α] : IO α := IO.ofExcept (j.getObjValAs? α key)

def read (path : System.FilePath) : IO Json := do IO.ofExcept (Json.parse (← IO.FS.readFile path))

/-- `layout.md` Validation's name of a code. -/
def name : Code → String
  | .outOfBounds => "out_of_bounds"
  | .misaligned => "misaligned"
  | .overlap => "overlap"
  | .tooLarge => "too_large"
  | .badUtf8 => "bad_utf8"
  | .badBool => "bad_bool"
  | .badChar => "bad_char"
  | .badDiscriminant => "bad_discriminant"
  | .badFlags => "bad_flags"
  | .nullBox => "null_box"
  | .unsortedMap => "unsorted_map"
  | .depthLimit => "depth_limit"

/-- Compiled schemas, and the names of the last one's declarations. -/
structure Linked where
  name : String
  schemas : Schemas
  decls : Array String
  deriving Inhabited

def Linked.read (name : String) (decls : Array String) (bundles : Array Json) : IO Linked := do
  let schemas ← bundles.mapM fun b => do
    let some nodes := (ofBytes (unhex (← get b "file" String))).nodes | throw (.userError s!"{name}: bad nodes")
    return ⟨nodes.toArray, ← get b "imports" (Array Nat)⟩
  return ⟨name, schemas, decls⟩

/-- Says which nodes of a list are not the ones that a compiler makes. -/
def wellFormed (l : Linked) : IO Bool := do
  if l.schemas.WellFormed then return true
  IO.println s!"{l.name}: not well formed"
  for (s, p) in l.schemas.toList.zipIdx do
    for (n, i) in s.nodes.toList.zipIdx do
      let made := l.schemas.build p n
      if made ≠ some n then IO.println s!"  {p}.{i}: {repr n}\n  made {repr made}"
  return false

/-- Runs `conformance/values`, whose schemas are the first lists. -/
def values (lists : Array Linked) (cases : Array Json) : IO Nat := do
  let mut wrong := 0
  for (c, i) in cases.toList.zipIdx do
    let l := lists[← get c "schema" Nat]!
    let some index := l.decls.idxOf? (← get c "type" String) | throw (.userError s!"case {i}: no such type")
    let t : Ty := ⟨l.schemas.size - 1, index⟩
    let got := validate l.schemas (ofBytes (unhex (← get c "arena" String))) t (← get c "root" Nat)
    let ok : Bool ← match c.getObjVal? "invalid", got with
      | .ok want, some (.error (code, off)) => pure (name code = (← get want "code" String) ∧ off = (← get want "off" Nat))
      | .error _, some (.ok (v, _)) =>
        let want ← get c "copy" Json
        let after := (← get want "root" Nat, (unhex (← get want "arena" String)).data)
        pure (copy l.schemas t v (unhex (← get want "arenaBefore" String)).data = some after)
      | _, _ => pure false
    if !ok then
      wrong := wrong + 1
      IO.println s!"case {i} ({← get c "type" String}): {repr (got.map (·.map (·.2)))}"
  return wrong

/-- Compares the spec with Rust on each value in `file`. Returns how many there are, and how many
differ. -/
def compare (lists : Array Linked) (file : ByteArray) : IO (Nat × Nat) := do
  let m := ofBytes file
  let blob (off : Nat) : ByteArray × Nat := let e := off + 4 + m.uint off 4; (file.extract (off + 4) e, e)
  let mut (off, count, wrong) := (0, 0, 0)
  while off < file.size do
    let l := lists[m.uint off 4]!
    let t : Ty := ⟨l.schemas.size - 1, m.uint (off + 4) 4⟩
    let (root, at_, size) := (m.uint (off + 8) 4, m.uint (off + 12) 4, m.uint (off + 16) 4)
    let (code, next) := blob (off + 20)
    let (arena, next) := blob next
    let (copied, next) := blob next
    let got := validate l.schemas (ofBytes arena) t root
    let same : Bool := match got with
      | some (.ok (v, used)) =>
        code.isEmpty ∧ (used.map (·.2)).sum = size ∧ copy l.schemas t v (.replicate reserved 0) = some (at_, copied.data)
      | some (.error (c, o)) => (name c).toUTF8 = code ∧ o = at_
      | none => false
    if !same then
      wrong := wrong + 1
      if wrong ≤ 10 then
        IO.println s!"value {count} of {l.name} {l.decls[t.index]!}: Rust {String.fromUTF8! code} {at_}, spec {repr (got.map (·.map (·.2)))}"
    off := next
    count := count + 1
  return (count, wrong)

def main (args : List String) : IO UInt32 := do
  let [repo, data] := args | throw (.userError "usage: suite <repo> <data>")
  let (repo, data) := (System.FilePath.mk repo, System.FilePath.mk data)
  let lists ← (← get (← read (data / "lists.json")) "lists" (Array Json)).mapM fun l => do
    Linked.read (← get l "name" String) (← get l "names" (Array String)) (← get l "bundles" (Array Json))
  let mut programs := #[]
  for f in ← (repo / "conformance" / "program").readDir do
    if f.path.extension = some "json" ∧ f.fileName ≠ "file.json" then
      programs := programs.push (← Linked.read s!"program/{f.fileName}" #[] (← get (← read f.path) "bundles" (Array Json)))
  let bad := (← (lists ++ programs).mapM wellFormed).count false
  let nodes := (lists ++ programs).foldl (fun n l => l.schemas.foldl (· + ·.nodes.size) n) 0
  IO.println s!"well formed: {lists.size + programs.size} lists of {nodes} nodes, {bad} are not"
  let cases ← get (← read (repo / "conformance" / "values" / "cases.json")) "cases" (Array Json)
  let wrong ← values lists cases
  IO.println s!"conformance/values: {cases.size} cases, {wrong} wrong"
  let (count, differ) ← compare lists (← IO.FS.readBinFile (data / "values.bin"))
  IO.println s!"against Rust: {count} values, {differ} differ"
  return if bad + wrong + differ = 0 then 0 else 1
