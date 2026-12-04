# Ergodis Lean 4 backend (`WeightedRules`)

This standalone Lake package exposes Ergodis as a checked external solver
backend for Lean 4 via term elaborators (`ergodis_solution`,
`ergodis_improvement`, and `ergodis_support_solution`).

During elaboration, `WeightedRules.Oracle` invokes Ergodis's compiled native
rules provider (`ergodis-rules-module` over C ABI v1) to compute a certificate,
then verifies that certificate by **Lean kernel reduction** against the caller's
formal Lean program. The Rust producer is untrusted and adds zero axioms; once
elaborated, importing the compiled `.olean` module does not call Ergodis again.

## Quickstart

1. Build the native rules provider shared library from the repository root:

```sh
cargo build --release -p ergodis-rules-module
```

2. Point `ERGODIS_RULE_LIBRARY` at the built shared library and build the Lean
   package:

```sh
cd lean
export ERGODIS_RULE_LIBRARY="$(realpath ../target/release/libergodis_rules_module.so)"
lake build WeightedRules
```

## Example

```lean
import WeightedRules.Oracle
open WeightedRules

set_option maxRecDepth 16384 in
def result : CheckedSolution distanceProgram :=
  ergodis_solution distanceProgram from "WeightedRules/fixtures/distance.json"

theorem result_least : IsLeastFixed distanceProgram (listState result.values) :=
  result.least
```

## What is included

- **Elaborators (`WeightedRules/Oracle.lean`):** `ergodis_solution` (from-zero
  certificate replay), `ergodis_improvement` (incremental update replay), and
  `ergodis_support_solution` (support-certificate replay).
- **Formal convergence & soundness proofs:** `OrderedConvergence.lean` (proving
  the `min(N, M + 1)` round bound for every ordered inflationary idempotent
  semiring), `BooleanRules.lean`, `Incremental.lean`, `Support.lean`,
  `RelationalSupport.lean`, and `LoweringSquare.lean`.
- **Axiom audits:** `*AxiomAudit.lean` verify that the elaborated theorems
  depend only on standard Lean axioms (`propext`, `Quot.sound`,
  `Classical.choice`), with zero custom axioms.

See [WeightedRules/README.md](WeightedRules/README.md) for the complete module
map, rejection tests, and oracle protocol details.
