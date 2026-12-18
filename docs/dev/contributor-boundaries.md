# Contributor boundaries and naming

Ergodis keeps mathematical meaning independent of the host that runs it. Public
contributions should preserve that separation: core code describes and executes
finite mathematics; verification establishes scoped claims; runtime code owns
workflow; hosts own transport and persistence.

## Choosing a component

Add a mathematical representation, compiler, kernel, or witness reconstruction
to the root `ergodis` crate when it has a domain-neutral contract and can be
tested with public inputs. Reusable residual-hitting-set kernels live in
`ergodis-residual-hitting`, public CNF/SAT types live in `ergodis-sat`, and
guarded Linux x86-64 vector code generation lives in `ergodis-native-kernel`.
Add a wire type, schema constant, budget, admitted form or certificate record to
`ergodis-contract` (which depends on no other component), and compact binary
framing helpers to `ergodis-certificate-codec`. Report a mistake in a caller's
input, or a limit, through `ergodis-report` (which also depends on no other
component) rather than a new error type or text form. Add an independent checker to
`ergodis-verify`; it must not depend on the solver or on a host. Add weighted
or Boolean Datalog evaluation and its certificates to `ergodis-rules`, and
bounded Rel frontend/driver logic to `ergodis-rel-frontend` and
`ergodis-rel-driver`.

Campaign transitions and service operations belong in `ergodis-session`. Run
records, bundles, and portable repository semantics belong in `ergodis-runtime`.
Native filesystem behavior belongs in `ergodis-repository-native`; the local
workspace HTTP server belongs in `ergodis-serve`; browser bindings and storage
belong under `wasm`. Versioned module manifests and module execution interfaces
belong in `ergodis-modules`, with shared structured failure envelopes in
`ergodis-diagnostic`. Scalar plans, feature DAGs and bounded multiset evaluation
belong in `ergodis-plan` (its `native` feature supplies optional native campaign
steering). Finite-rules, Datalog, and Rel ABI provider adapters live in
`ergodis-rules-module`, `ergodis-datalog-module`, and `ergodis-rel-module`;
evaluator logic remains in `ergodis-rules` and `ergodis-rel-driver`.

A reusable kernel should enter the public crate with its smallest complete
contract, public documentation, and public tests. Keep application policy,
credentials, proprietary formats, local paths, and deployment assumptions out
of public interfaces. A downstream application can translate its vocabulary
and data into the public contract without renaming the contract for one domain.

## Dependency and trust rules

- The verifier does not call the solver whose claim it checks.
- The core solver and verifier do not depend on the runtime or session.
- The portable runtime does not depend on native filesystem, socket, or process
  services.
- Hosts may depend on portable components; portable components do not import a
  host to obtain authority.
- Serialization, storage, and provenance do not turn a proposal into an
  admission or a certificate into a successful verification.
- Runtime identities, annotations, transport, and repository handles stay out
  of mathematical kernels and worker state.

## Naming public interfaces

Name types for the mathematical or operational object they represent:
`RunRecord`, `VerificationRecord`, `CompositionShape`, and `Lease` expose
more than `Data`, `Info`, `Manager`, or `Context`. Use a qualified `Status` only
when the owner is clear, such as `AttemptState`.

Commands express intent (`Propose`, `Check`, `Execute`, `Cancel`); outcomes and
events state an observed fact. Do not use a completed-state name for a request:
a cancellation request can be accepted before execution has stopped. Name
identifiers for their entity (`RunId`, `AttemptId`, `RequestId`) and do not pass
interchangeable strings across typed boundaries.

Avoid booleans such as `verified`, `safe`, or `done` when several facts are
involved. Prefer a scoped result that identifies the claim, checker, coverage,
and lifecycle state. Name serialized artifacts by content kind and format;
filenames and suffixes are labels, not authoritative type detection.

User-facing text may be shorter than internal type names while retaining the
distinction. “Open run” reads stored state and starts no work. “Run again” creates
a new execution with explicit inputs and linkage. “Verify certificate” invokes a
checker and reports its claim and scope. “Resume” must say whether it removes a
campaign gate or replays a checkpoint; the supplied campaign `Resume` operation
does only the former.

## Documentation

Introduce a capability through its purpose before its types or wire fields.
Define a term before using it, and link to the API or contract that supplies the
behavior. State exact limits and trust boundaries near the claim they qualify.
Do not describe an intended API as available, and do not use a successful test,
stored receipt, or content hash as shorthand for mathematical authority.

The [component guide](../../DESIGN.md) gives the public architecture map, and
the [glossary](../glossary.md) defines the shared vocabulary.
