import Ergodis.Oracle

/-!
# Zero-Mathlib, zero-JSON-file example

Solves a 6-vertex shortest-path problem directly from Lean using `ergodis_solve`
and `by ergodis`. No Mathlib, no Python, no external JSON fixtures, and no
`maxRecDepth` / `maxHeartbeats` overrides.
-/

namespace Ergodis.Example

/-- Six-vertex directed chain `0 → 1 → 2 → 3 → 4 → 5` (indices 0..5 = distances, 6 = unit edge cost 1). -/
def chainInputs (i : Fin 7) : Cost :=
  if i.val = 0 then ⟨0, by decide⟩
  else if i.val = 6 then ⟨1, by decide⟩
  else infinity

def chainRules : List (ProductRule 7) := [
  { output := ⟨1, by decide⟩, left := ⟨0, by decide⟩, right := ⟨6, by decide⟩ },
  { output := ⟨2, by decide⟩, left := ⟨1, by decide⟩, right := ⟨6, by decide⟩ },
  { output := ⟨3, by decide⟩, left := ⟨2, by decide⟩, right := ⟨6, by decide⟩ },
  { output := ⟨4, by decide⟩, left := ⟨3, by decide⟩, right := ⟨6, by decide⟩ },
  { output := ⟨5, by decide⟩, left := ⟨4, by decide⟩, right := ⟨6, by decide⟩ }
]

def chainProgram : Program 7 := ⟨chainInputs, chainRules⟩

/-- Term elaborator: reflects `chainProgram` in memory, calls `ergodis rules-cert`, and kernel-checks. -/
def chainSol : SupportedSolution chainProgram := ergodis_solve chainProgram

/-- Verified shortest distances `[0, 1, 2, 3, 4, 5]`. -/
theorem chainSol_values :
    (chainSol.values.take 6).map Fin.val = [0, 1, 2, 3, 4, 5] := by rfl

/-- Tactic mode: prove with `by ergodis` that the listed values are the exact least
costs, and that a coordinate listed as infinite would have no derivation. -/
theorem chain_leastCost :
    IsLeastCost chainProgram
      (listState [⟨0, by decide⟩, ⟨1, by decide⟩, ⟨2, by decide⟩, ⟨3, by decide⟩,
                  ⟨4, by decide⟩, ⟨5, by decide⟩, ⟨1, by decide⟩]) := by
  ergodis

/-- The same values as the least closed state of the bounded equations. -/
theorem chain_least :
    IsLeastClosed chainProgram
      (listState [⟨0, by decide⟩, ⟨1, by decide⟩, ⟨2, by decide⟩, ⟨3, by decide⟩,
                  ⟨4, by decide⟩, ⟨5, by decide⟩, ⟨1, by decide⟩]) := by
  ergodis

end Ergodis.Example
