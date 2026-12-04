# Documentation guide

Start with the [Ergodis README](../README.md) for an overview and quickstart,
or try the [live interactive web demo](https://tavisrudd.github.io/ergodis/).
New users and testers building locally should read the
[getting started and testing guide](getting-started.md). The
[browser guide](../wasm/README.md) covers local WebAssembly builds, and the
[Python guide](../python/README.md) shows how to call the Rust solver from
Python.

## Choose a representation and solver

- [Optimization guide](../OPTIMIZATION.md): examples and the mathematical model.
- [Allocation specializations](allocation-specializations.md): choosing an exact
  algorithm for resource-load families.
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

- [Glossary](glossary.md): shared mathematical and system terms.
- [Component guide](../DESIGN.md): workspace crate responsibilities and trust
  boundaries.
- [Contributor guidance](dev/contributor-boundaries.md): component placement,
  dependencies, and naming.
- [Subsystem map](dev/subsystem-map.md): current owners and dependency
  direction.
- [Platform support](dev/platform-support.md): tested commands and untested or
  unsupported targets.
