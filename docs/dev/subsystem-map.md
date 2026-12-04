# Subsystem map

Ergodis separates finite mathematical execution, independent checking, workflow
state and physical hosts. Start from the owning component below rather than
adding another solver, runtime or transport layer.

- **Contracts — `crates/contract` and `crates/certificate-codec`.** Source
  encodings, admitted forms, scalar schemas, identities, certificate types, and
  compact dense certificate framing. The contract depends on no solver or host.
  Admission establishes the input invariants its consumers require.
- **Independent checking — `crates/verify`.** Composition, support, Datalog and
  weighted-rule checkers consume contracts and evidence. They do not invoke the
  producing solver. A verification record binds a named claim to source,
  certificate, contract and checker identities; a stored hash alone is no proof.
- **Mathematical core — `src`, `crates/residual-hitting`, `crates/sat`, and
  `crates/native-kernel`.** Compilation, finite-field representations,
  composition, specialized search, witness reconstruction, CNF/SAT types,
  application kernels, and guarded Linux x86-64 vector code generation. Plans
  prepare immutable data; owned workspaces carry execution state. Keep
  family-specific layouts and bounded readouts at their mathematical owner.
- **Rules and Rel — `crates/rules`, `crates/rel-frontend`, and
  `crates/rel-driver`.** Finite weighted and Boolean Datalog evaluation, Rel
  frontend lowering, prepared indexes, workspaces and certificate production.
  Rules depend on contracts and verification, not orchestration. Native
  parallel preparation and evaluation are optional; the browser route stays
  single-threaded.
- **Workflow — `crates/runtime` and `crates/session`.** Runtime owns lineage,
  run records, bundles and repository semantics. Session owns campaign
  transitions and service operations over the core. Both keep host effects
  outside portable state.
- **Persistence — `crates/repository-native`.** Unix filesystem publication,
  locking and recovery implement the runtime repository boundary. Browser
  storage is a separate host adapter under `wasm`; it is not a kernel concern.
- **Module boundary — `crates/modules`.** Versioned executable-provider ABI,
  manifests and an optional native dynamic loader. `crates/rules-module`,
  `crates/datalog-module`, and `crates/rel-module` adapt existing evaluators
  into separately compiled providers. `crates/diagnostic` supplies shared
  structured failure envelopes.
- **Hosts — root CLI binaries, `wasm`, `crates/serve`.** Typed commands, browser
  bindings/Workers and the local workspace server own input/output, transport
  and worker lifetime. The optional `crates/plan/src/control` control plane owns native Unix
  process coordination; it is separate from the portable campaign service.

Dependencies point toward mathematical contracts: hosts use runtime and
providers; session uses core and runtime uses rules; evaluators and independent
checkers use contracts. The mathematical core and verifier do not depend on
runtime, session, native repository services or browser APIs. Transport, persistence and annotations
must not supply mathematical authority.

Parsing, admission, execution and verification are separate boundaries. A
provider's successful preparation does not imply execution, a saved run opens
without executing, and certificate inspection does not imply verification.
Runtime operations coordinate work; executors apply mathematical plans; hosts
own physical workers. Updates and continuation require their own source and
state-preservation contracts.

For placement and naming, see [contributor boundaries](contributor-boundaries.md).
For definitions and public interfaces, see the [glossary](../glossary.md) and
[component design](../../DESIGN.md). The [platform table](platform-support.md)
names tested configurations and separates portable source intent from actual
host validation. Larger file/crate splits, new host adapters and identity
compatibility policies require a concrete consumer and their own validation.
