# Portable campaign semantics

A campaign holds a fixed problem and work budget while you propose a
restriction, check it and solve. `ergodis_session::campaign` implements this
workflow as a bounded, synchronous in-memory state machine for the
binary-composition family in [language semantics](language-semantics.md).
The host supplies transport and storage; the campaign owns command transitions.

`Execute` performs the existing solver call as one atomic transition. It does
not expose a compile command, cache a compiled artifact, retain a kernel handle,
or persist a physical solver artifact; its serializable result is an observed
report. Host daemon transport remains outside this aggregate. The WASM
`CampaignSession` binding delegates to the outer session facade.

The in-process session facade is documented in `runtime-service.md`. It adds
request identity, bounded retries and service revisions above this aggregate;
those fields do not alter the mathematical transition or checkpoint schema.

## Construction and immutable context

`Campaign::new(CampaignSpec)` accepts schema `1`, a reduction `Problem`, an
initial `ReductionCandidate`, immutable `SearchMode`, and `Limits`. Cold
construction uses the core's cold `reduction_language::compile_problem` boundary, so dimensions, binary matrices,
canonical labels/costs, and finite-domain limits are validated before the
candidate coordinate is bound. Candidate identity binds its coordinate/value
and its distinct theorem and parameter origins. Origin remains declared
lineage, not validation or authority.

`Limits` bounds the recorded command count, total reserved checker assignments,
total reserved checker cell updates, and executions. `max_events` is 1 through
128; `max_executions` is at most 128. These are operation-accounting bounds,
not a wall-time or generic solver-work guarantee. Mode, problem, and limits
have no transition command and therefore cannot change in a live campaign.

## Commands and transitions

Every successful `apply(Command)` is atomic and synchronous. It produces a
typed `Transition { sequence, outcome, snapshot }`, then appends the command
and transition to the bounded log. Sequence starts at one and orders recorded
effects; it is separate from candidate identity. Reaching the event limit
returns an error and records no further event.

| Command | Effect |
| --- | --- |
| `Propose { candidate }` | Validates and replaces the candidate, increments candidate revision even for the same identity, and clears admission, refutation, and stored run result. |
| `Check { budget }` | If campaign checker totals allow it, reserves the entire requested budget and runs the independent finite checker. It may admit, refute, be incomplete, exhaust campaign budget, or fail. An incomplete or budget-exhausted check preserves earlier completed evidence for the same candidate. |
| `Execute` | In proof-generating mode, requires the current opaque admission. In heuristic mode it may execute without admission. A matching admission remains complete finite-problem coverage even in heuristic mode; otherwise coverage is restricted-only. |
| `Cancel` | Gates later `Propose`, `Check`, and `Execute` with `Paused`. It records `Cancelled` and preserves candidate revision, evidence, result, and spent budgets. It cannot interrupt an already-running atomic command. |
| `Resume` | Removes that gate and records `Resumed`; it does not replay, reset, or discard state. |

An accepted `Propose` is the only command which advances `candidate_revision`.
`Check` does not retrospectively upgrade an earlier unchecked result. A later
refutation removes current admission; a successful check removes current
refutation. `Snapshot` and `RunReport` expose observations, including
candidate revision, coverage, costs/witness labels, receipt, refutation, and
accounting. They are reports, not constructors for a `Campaign` or `Admission`.

## Evidence and mode

The fixed checker enumerates the entire bounded Cartesian label domain and
recomputes GF(2) composition independently of the optimizer. A successful
check stores only opaque in-memory `Admission`; its portable `AdmissionReceipt`
is evidence metadata. Proof-generating execution requires that matching token,
so a caller cannot promote a candidate by setting a status, supplying a
receipt, editing a snapshot, or restoring serialized data.

Mode is campaign-wide and immutable. It is distinct from candidate theorem
origin, parameter origin, receipt provenance, and coverage. An admitted
candidate used under heuristic mode retains complete coverage for this finite
problem; an unchecked heuristic execution has restricted-only coverage.

## Checkpoints and restoration

`checkpoint_json` serializes schema `1`, immutable original specification, the
ordered command/transition log, and a SHA-256 digest over that specification
and log. The checkpoint is bounded to 4 MiB and 128 records. The digest checks the decoded specification and records under their typed
serialization; JSON whitespace is not part of the binding. Anyone can recompute
it, so it is not a signature, provenance attestation, or admission token.

`restore_json` validates those structural bounds and digest, constructs a new
campaign from the original specification, replays every logged command with
the saved logical budgets, and requires each newly observed transition to be
structurally equal to the recorded transition. That replay reruns the actual
checker and solver, including checker-source receipt identity and concrete
solver witness. A mismatch fails restoration. This is conservative exact
replay of the present implementation, not cross-version semantic equivalence.

There is no command that deserializes an `Admission`, imports a proof claim,
or restores authority from a receipt. A restored campaign receives authority
only from its newly rerun successful check.

## Accounting and conformance

A check reserves the submitted assignment and cell budgets even when it refutes
early or finds that the allowance cannot cover a complete check. Reservations
are never refunded. Aggregate exhaustion consumes no new checking allowance,
and proof-mode `Execute` without admission consumes no execution slot. Each
of these reported outcomes still consumes one event. Structurally invalid
proposals and event-limit errors leave state and log unchanged; proposal
validation runs even while cancelled so paused logging stays bounded.

Restoration recomputes past work to recover the same logical expenditure;
it does not debit a second copy of that work from the reconstructed campaign.
A host-wide resource budget for repeated restore requests is outside this
in-memory model. The model has no asynchronous completion callback, scheduler
or mid-operation cancellation latency guarantee.

`python/campaign_semantics.py` is an independent transition reference over
selected valid command sequences. It obtains finite problem facts from the
independent admission reference, not from Rust. `crates/session/tests/campaign_semantics.rs`
compares the actual checker/solver workflow with that model and restores each
resulting checkpoint. `crates/session/tests/campaign_transitions.rs` separately tests malformed
proposals, bounded replay, immutable expenditure, revision invalidation and
forged observations with recomputed checksums. These are executable conformance
tests, not machine-checked state-machine proofs.

The API distinguishes the latest command's
outcome, evidence currently established for the candidate, and coverage of an
earlier completed run. For example, an incomplete recheck can coexist with
valid earlier admission, and a later admission does not change the coverage
reported by an earlier heuristic run. A single success/failure status would
lose these distinctions.

## Checker-version compatibility

Checkpoint replay compares stored transitions, including admission receipts.
Receipts bind the checker source identity. A checkpoint made with a different
checker cannot be treated as an exact replay, even if both checkers implement
the same mathematical rule. Historical display is separate from activation; fresh verification
or an explicit reconstruction/fork must retain the original history. No automatic
old-checker dispatch or checkpoint migration is implemented. See
[independent verification](verification.md).
