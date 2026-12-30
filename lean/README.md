# Ergodis Lean 4 backend (`Ergodis` core + `WeightedRules`)

Ergodis provides two Lean 4 Lake packages under `lean/`:

1. **`lean/core/` (`Ergodis` — zero Mathlib, recommended):** Pure Lean 4
   (`Init`/`Lean` only) package with the `ergodis_solve` term elaborator and
   the `by ergodis` tactic. Reflects a Lean `Program n` in memory, pipes it
   directly to `ergodis rules-cert --input - --support`, and kernel-checks the
   one-pass support certificate with zero added axioms — no Mathlib, no Python,
   and no external JSON fixture files.
2. **`lean/` (`WeightedRules` — with Mathlib):** Full formal convergence,
   sharpness, incremental replay, relational support, and lowering-square
   proofs (`OrderedConvergence.lean`, `BooleanRules.lean`, `Incremental.lean`,
   `Support.lean`, `RelationalSupport.lean`, and `*AxiomAudit.lean`).

## Quickstart (zero-Mathlib `lean/core/`)

You need [elan](https://github.com/leanprover/elan), which installs the Lean version named
in `lean-toolchain`.

1. Build the `ergodis` binary from the repository root:

```sh
cargo build --release --bin ergodis
```

2. Build the zero-Mathlib Lean 4 core package (calls `ergodis` directly during
   elaboration):

```sh
cd lean/core
export ERGODIS_BIN="$(realpath ../../target/release/ergodis)" # or put ergodis on PATH
lake build
```

## Example (`lean/core/Ergodis/Example.lean`)

```lean
import Ergodis.Oracle
open Ergodis

-- chainInputs and chainRules, defined in Example.lean, describe a chain of six places:
def chainProgram : Program 7 := ⟨chainInputs, chainRules⟩

-- Term elaborator: reflects `chainProgram` in memory, calls `ergodis rules-cert`,
-- and kernel-checks the returned support certificate in one pass:
def chainSol : SupportedSolution chainProgram := ergodis_solve chainProgram

-- Tactic mode: prove that the listed values are the exact least costs:
theorem chain_leastCost :
    IsLeastCost chainProgram
      (listState [⟨0, by decide⟩, ⟨1, by decide⟩, ⟨2, by decide⟩, ⟨3, by decide⟩,
                  ⟨4, by decide⟩, ⟨5, by decide⟩, ⟨1, by decide⟩]) := by
  ergodis
```

`IsLeastCost` adds costs as natural numbers with no upper limit. A finite value is
exactly the least cost of a derivation, and `infinity` means that no derivation
exists. The largest cost a certificate can hold is 4294967294; a program in which a
derivable fact costs more is refused. The tactic also closes `IsLeastClosed` goals,
which concern the bounded costs only and do not say what `infinity` means.

The Rust producer is untrusted and adds zero custom axioms (`#print axioms
Ergodis.Example.chain_leastCost` depends only on standard Lean axioms: `propext`,
`Classical.choice`, `Quot.sound`). Once elaborated, importing the compiled
`.olean` module does not invoke Ergodis again.

## Full Mathlib development (`WeightedRules`)

To build the Mathlib-backed convergence and incremental-replay library in
`lean/`:

```sh
cargo build --release -p ergodis-rules-module
cd lean
export ERGODIS_RULE_LIBRARY="$(realpath ../target/release/libergodis_rules_module.so)"
lake build WeightedRules
```

See [WeightedRules/README.md](WeightedRules/README.md) for the complete module
map, rejection tests, and C ABI oracle details.
