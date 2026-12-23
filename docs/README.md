# Documentation guide

Start with the [Ergodis README](../README.md) for a
[first solve](../README.md#first-solve) and a
[comparison with other tools](../README.md#how-ergodis-compares-to-other-tools), or try the
[live interactive web demo](https://tavisrudd.github.io/ergodis/).
New users and testers building locally should read the
[getting started and testing guide](getting-started.md). AI agents and
automated tool-use pipelines should start with the
[AI agent cheatsheet](agent-guide.md). For the layered
architecture, design philosophy, and solver-free trust boundary, see
[DESIGN.md](../DESIGN.md) ([philosophy diagram](philosophy.svg),
[architecture diagram](architecture.svg)). The
[browser guide](../wasm/README.md) covers local WebAssembly builds, and the
[Python guide](../python/README.md) shows how to call the Rust solver from
Python, and the [Lean 4 backend guide](../lean/README.md) covers kernel-checked
`ergodis_solution` elaborators.

## Choose a representation and solver

- [Tailoring Ergodis to specialized domains](domain-case-studies.md): how
  Ergodis adapts to distributed storage, GPU checkpoint recovery, supply-chain
  audits, multi-budget scheduling, and quantum error correction, plus the
  bundled `ergodis demo-app` models.
- [Datalog & optimization for IDEs and formal methods](datalog-and-ide-analysis.md):
  browser-native Datalog, `QF_UFLIA` Liquid refinement types and checked
  SMT-LIB 2 solving (`ergodis-ufidl`), shortest min-plus blame paths,
  completeness certificates, pairing with Z3, and student/research project
  ideas.
- [How refinement-type obligations are checked](refinement-checking.md): how
  a verification condition becomes a `QF_UFLIA` problem, how case splitting
  and CDCL(T) decide it, what the certificates contain and how they are
  checked, and the current limits.
- [Computational mathematics research](computational-mathematics.md):
  producer/verifier supplements, independent `F_2` rank replays alongside
  PARI/GP and SageMath, and Lean 4 proof export from recent algebraic-geometry
  papers.
- [Exact phasor moments](phasor-moments.md): exact moments of planar walks
  with uniform phases, loss gradients, and the inverse to squared step lengths.
- [Optimization guide](../OPTIMIZATION.md): examples and the mathematical model.
- [Rules over facts](rules.md): reachability and least costs from rule text.
- [SMT-LIB scripts](smt.md): the commands and terms that `smt` accepts, its
  integer range, and what to do when a check answers `unknown`.
- [Allocation specializations](allocation-specializations.md): choosing an exact
  algorithm for resource-load families, including weighted selection under one
  capacity with every budget answered from one preparation.
- [CSS and binary linear distance](css-distance.md): exact quantum LDPC
  distance, symmetry verification, sharding, and BP-OSD.
- [Boolean support families](boolean-support-families.md): compressed minimal
  support sets and exact reliability queries.
- [Recursive queries](recursive-queries.md): finite weighted rules and updates.
- [Benchmark fit checklist](ergodis-shape-classifier.md): performance predictions
  and limits for subset-sum and scheduling workloads.
- [Benchmarks](../BENCHMARKS.md): measurements, controls, losses, and
  reproduction details.

## Discover, check, and certify results

An admission check establishes whether a proposed change may be used for a
particular problem. These guides describe the supported checks, certificates,
and dense binary formats.

- [Bounded discovery](admission.md) and [campaign commands](campaign-semantics.md).
- [Language semantics](language-semantics.md) and
  [scalar plan semantics](scalar-plan-semantics.md).
- [Composition shape checks](composition-admission.md) and
  [observable checks](observable-admission.md).
- [Finite lowering](finite-lowering.md): preserving transitions in a summary.
- [Independent verification](verification.md),
  [summary updates](summary-transitions.md),
  [weighted-rule certificates](rule-contract.md), and
  [Datalog certificates and verification records](datalog-certificates.md).
- Dense certificate and readout specifications:
  - [Dense certificate envelope](dense-certificate-envelope.md) and
    [native dense output](native-dense-output.md)
  - [Composition dense results](composition-dense-results.md)
  - [Datalog dense framing](datalog-dense-framing.md)
  - [Scheduling dense certificates](scheduling-dense-certificates.md) and
    [scheduling dominance dense format](scheduling-dominance-dense.md)
  - [Subset-sum dense certificates](subset-dense-certificates.md)
  - [Capacity selection certificates](capacity-selection-certificates.md)
  - [SMT check dense certificates](smt-dense-certificates.md)

## Control work and keep results

- [Local workspace server](local-workspace.md): every browser page, native
  runs, and site extensions on one port.
- [Portable runtime](runtime-service.md) and [browser control](browser-control.md).
- [Native control protocol](../CONTROL_PROTOCOL.md): the separate local daemon.
- [Run records](run-records.md), [offline bundles](run-bundles.md), and
  [repositories](run-repository.md): storage, identity, and recovery guarantees.
- [Module checkpoints](module-execution-checkpoints.md) and
  [search progress](module-search-progress.md): bounded browser module execution.

## Reference and contribution

- [Error codes](errors.md): what each error of `ergodis assign`, `select`,
  `smt`, `reachable` and `least-costs` means, with a corrected example.
- [Glossary](glossary.md): shared mathematical and system terms.
- [Component guide](../DESIGN.md): workspace crate responsibilities and trust
  boundaries.
- [Contributor guidance](dev/contributor-boundaries.md): component placement,
  dependencies, and naming.
- [Subsystem map](dev/subsystem-map.md): current owners and dependency
  direction.
- [Platform support](dev/platform-support.md): tested commands and untested or
  unsupported targets.
