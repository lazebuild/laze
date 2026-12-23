import Proofs.Generated
import Proofs.Search
import Spec.Regions

/-! No theorem of `Proofs` or `Spec` depends on an axiom that is not one of Lean's own. The imports reach every file of
both. -/

open Lean

run_cmd
  let env ← getEnv
  for (thm, _) in env.constants.map₁.toList do
    let some i := env.getModuleIdxFor? thm | continue
    unless (env.header.moduleNames[i]!).getRoot ∈ [`Proofs, `Spec] do continue
    for ax in ← collectAxioms thm do
      unless ax ∈ [``propext, ``Classical.choice, ``Quot.sound] do
        throwError "{thm} depends on the axiom {ax}"
