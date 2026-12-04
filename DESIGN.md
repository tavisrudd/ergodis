# Ergodis component guide

Ergodis compiles finite algebraic structure into exact optimization procedures.
Its public interfaces separate four jobs: describing a problem, compiling an
executable representation, running an exact search, and checking the evidence
that authorizes a reduction. This separation lets a frontend or host change
without changing the mathematical meaning of a solve.

## From problem to result

The root `ergodis` crate contains the mathematical data structures, compilers,
specialized kernels, exact solvers, and witness reconstruction. A typical use
starts with a validated finite problem, compiles its run-constant choices into
an owned plan and workspace, executes the plan, and returns a result together
with the information needed to reconstruct or check its witness.

Evolve is Ergodis's discovery role: it searches for useful representations,
rules, parameters, and orderings. Discovery does not confer mathematical
authority. A proposed restriction can affect an exact result only after the
appropriate checker establishes its stated claim and scope. Evolve can be
called as a library operation; the native campaign daemon is one optional host
for longer-running discovery, not the definition of Evolve.

The bounded reduction workflow makes this distinction concrete:

```text
problem -> candidate discovery -> independent admission check -> exact solve
```

See [bounded discovery and scoped admission](docs/admission.md) for that
implemented finite family.

## Supplied components

| Component | Responsibility |
|---|---|
| `ergodis` | Mathematical types, validated compilation, exact kernels, search, and witness reconstruction. |
| `ergodis-contract` | Producer-facing wire formats, admitted carriers, budgets, admission, and certificate records. Depends on no other component. |
| `ergodis-certificate-codec` | Compact binary framing and codec helpers for dense certificates and verification records. |
| `ergodis-verify` | Independent finite checkers and scoped verification records. Depends on `ergodis-contract` and on neither the solver nor a host. |
| `ergodis-residual-hitting` | Reusable exact residual-hitting-set kernels used by search and verification backends. |
| `ergodis-sat` | Public conjunctive normal form (CNF) parsing and core Boolean satisfiability (SAT) types. |
| `ergodis-rules` | Finite weighted-rule and Boolean Datalog evaluation with checkable closure certificates. |
| `ergodis-rel-frontend`, `ergodis-rel-driver` | Bounded Rel source frontend, lowering, and layered demand-driven evaluation driver. |
| `ergodis-modules`, `ergodis-diagnostic` | Versioned executable-provider ABI, manifests, optional native dynamic loader, and shared structured failure envelopes. |
| `ergodis-rules-module`, `ergodis-datalog-module`, `ergodis-rel-module` | Native and WebAssembly ABI providers for weighted rules, Boolean Datalog, and Rel evaluation. |
| `ergodis-native-kernel` | Guarded x86-64 native code generation for validated virtual vector programs on Linux. |
| `ergodis-runtime`, `ergodis-session` | Portable run records, offline bundles, repository contract, and bounded in-memory campaign transitions. |
| `ergodis-repository-native` | Bounded local-filesystem implementation of the portable repository contract on Unix hosts. |
| `ergodis-serve` | Local workspace HTTP server for browser pages, site extensions, and read-only native run views. |
| `wasm` | Browser bindings for the portable runtime and repository, intended to run behind a Web Worker. |
| CLI and RPC binaries | Native entry points (`ergodis`, `ergodis-rpc`) over the same compiled mathematical operations. |
| `ergodis-plan/native` | Optional native campaign service and inspection client for local long-running work. |

These components form dependency boundaries, not a claim that every workflow
uses every crate. The core solver and verifier do not depend on the runtime.
The portable runtime does not depend on the native repository host. WASM uses
the portable contracts without importing Unix process or filesystem behavior.

## Exactness and evidence

A candidate is a proposal. An admission is permission, established by a
specific checker, to use that candidate for a stated problem and scope. A
receipt describes a check but cannot be deserialized into admission authority.
A certificate is evidence for a stated claim; it becomes a current verification
result only when the corresponding checker accepts it.

In the bounded reduction workflow, proof-generating execution requires the in-memory admission
produced by a successful check. Heuristic execution may proceed without it but
reports restricted coverage. Restoring a campaign replays its checks and solves;
it does not recover authority from serialized status fields.

Portable run records, bundles, and repositories preserve identities, content,
lineage, accounting, and annotations. Opening or storing them neither starts a
solver nor verifies their mathematical claims. The native repository supplies
bounded restart-persistent local storage; the in-memory repository remains
volatile. Their exact guarantees and limits are documented in
[run records](docs/run-records.md), [run bundles](docs/run-bundles.md), and the
[repository contract](docs/run-repository.md).

## Execution boundaries

Compilation resolves choices that remain constant during a run. Mutable worker
state is owned by presized workspaces, and search results refer to replayable or
reconstructible witnesses rather than host objects. Runtime metadata, transport,
serialization, persistence, and user annotations remain outside solver kernels.

The portable campaign is a bounded synchronous state machine. Its `Execute`
command is one atomic call; `Cancel` prevents later commands but does not
interrupt a call already in progress. The session service adds request identity,
bounded retries, and revisions without changing campaign mathematics. Browser
and native hosts provide their own transport and storage guarantees around that
contract.

## Where to read next

- [README.md](README.md) introduces supported workflows and entry points.
- [OPTIMIZATION.md](OPTIMIZATION.md) explains the mathematical compiler model.
- [Language semantics](docs/language-semantics.md) defines the portable
  check-and-solve language.
- [Campaign semantics](docs/campaign-semantics.md) specifies campaign states,
  commands, coverage, and replay.
- [Independent verification](docs/verification.md) describes the checker
  boundary.
- [Recursive queries](docs/recursive-queries.md) and the
  [finite weighted-rule contract](docs/rule-contract.md) describe supplied rule
  evaluation.
- [Contributor boundaries](docs/dev/contributor-boundaries.md) explains where
  public contributions belong and how public names should reflect their
  contracts.

The API documentation and tests specify detailed behavior and hard bounds. This
guide explains how the shipped components divide responsibility.
