# Ergodis local control protocol

The `ergodis-plan` crate with its optional `native` feature exposes a bounded
local protocol for long campaigns.  Rust, Python, and Lean clients use this
protocol as their common semantic boundary.  A binding is only a transport
convenience; it cannot promote a candidate to a proved theorem.

The current experimental schema is `ergodis-control-experimental-v0`.  A
client reads `manifest.json` from a caller-selected private run directory.  It
uses the manifest's exact socket path, run ID, and nonce on every request.
Simultaneous campaigns therefore have separate endpoints and handshakes.
Both reference clients bound manifest ingestion to the 65,536-byte frame
ceiling and reject a mismatched manifest schema before connecting.

## Wire format

Each connection carries one request and one response:

```text
4-byte unsigned little-endian payload length
UTF-8 JSON payload of exactly that length
```

Frames are at most 65,536 bytes.  Unknown request fields are rejected.  The
client must verify the response schema, request ID, and run ID.  The daemon
accepts connections through a blocking Unix-domain listener; it does not poll.
Accepted streams have the read/write deadline reported by `capabilities`, so a
client that abandons a partial frame cannot hold the serial controller forever.

The request object contains `schema`, `request_id`, `run_id`, `nonce`,
`max_bytes`, `op`, and an `args` object.  The response contains `schema`,
`request_id`, `run_id`, `epoch`, `ok`, and a `result` object.  `capabilities`
returns the daemon's framing, frame bound, operation names, large-result
policy, and proof-authority status.

Numbers follow the Rust wire types rather than a binding language's coercion
rules: request IDs and epochs are unsigned 64-bit integers, Boolean values are
not integers, and byte limits are positive bounded integers.  Non-finite
floating-point spellings are not JSON and are rejected.  Reference clients
fail closed if any envelope field has a different type.

Campaign-data headers may bind an offline feature extractor with an optional
`generator` object containing a nonempty `name`, nonempty `version`, and
64-hex-digit `digest`. The daemon copies this provenance into the manifest and
status response. A presentation hash alone does not identify how derived
features were computed.

`tests/fixtures/control_protocol_v0.json` is the language-neutral wire fixture.
New clients should parse and reproduce those compact payloads before speaking
to a live daemon.  In Lean, the stable starting point is a small client that
uses `read` until four bytes and then the declared payload length have arrived,
decodes the prefix explicitly as little-endian, and parses `Lean.Json`.  No
Rust/Lean object crosses the process boundary.

## Large evidence

Responses remain summaries.  Large traces and evidence are written to
create-only, run-relative files and returned as path/hash/byte-count metadata.
A client resolves paths beneath the manifested run directory and streams them
with a caller-selected record bound.  It must not read an entire evidence file
merely to iterate its records.

The daemon likewise does not retain a serialized evidence payload.  It first
streams compact JSON through a hash/count sink to enforce the configured bound
and derive the content address, then serializes directly through a buffered
create-only file writer.  This trades one cheap serialization pass for bounded
memory independent of the trace limit.

`candidate-batch` accepts a bounded list of lowered plans, evaluates them
against the frozen batch, and writes each complete record directly to a
create-only JSONL file under `evidence/`. The response contains only counts and
a caller-bounded top set. The daemon stops before the first record that would
cross `max_evidence_bytes` and reports `truncated: true`; it never silently
writes beyond the configured campaign trace limit.

The streaming `ergodisctl batch` client accepts one JSON plan document per
line. Each document may contain either validated bytecode or the high-level
typed `expr` form; the client lowers both through the same bounded compiler
used by `try` before sending one candidate at a time. This keeps the wire
surface bytecode-only while avoiding a separate manual-lowering step for
candidate populations.

`ergodisctl group-synthesize` composes two existing cold-path contracts. The
daemon first writes a create-only grouped parent campaign through
`group-compile`; the client reopens that exact artifact, learns and type-checks
a bounded decision tree locally, independently evaluates it over every parent
row, and writes a create-only plan. The source campaign remains immutable, the
grouped JSONL is retained for replay, and neither operation enters a solver
thread or grants proof authority.

## Textual plan authoring

Single plans passed to `ergodisctl try` and `ergodisctl apply` may use the
bounded textual syntax instead of hand-authored JSON:

```text
plan "rigid-order" {
  role ordering;
  output score;
  scope root.kind 0x0000000000000005;
  expr select((rigid == 1) && !(debt > 3), max(score * 4, abs(slack)), -7);
}
```

The parser accepts ordinary arithmetic, comparisons, Boolean connectives, and
the bounded `abs`, `min`, `max`, and `select` forms. Quoted names allow field
names outside the identifier grammar. Text and expression-JSON decode to the
same typed AST and use the same lowering and type checker; canonical formatting
has parse/format/parse identity, and equivalent text and JSON lower to identical
serialized bytecode. Input bytes, tokens, expression nodes, and depth are all
bounded before a plan can enter the daemon. JSON and JSONL remain the protocol,
persistence, bulk-batch, and diagnostic encodings; expression JSON is accepted
by both single-plan and streaming batch clients, while text is the single-plan
human authoring surface only.

## Proof authority

The daemon currently advertises `proof_authority: false`. Plans may diagnose
or order work, but no control-plane plan is authorized to prune the exact
search. A fit to a frozen feature batch is evidence about that batch, not a
proof.

The reference Python client is `python/ergodis_client.py`.  It has no external
dependencies, uses monotone request IDs, enforces the frame bound, and provides
bounded line and JSONL iterators.  Capability negotiation also pins the socket
deadline, create-only large-result policy, proof-authority status, and minimum
operation inventory.

## Search-path isolation

The [component guide](DESIGN.md) describes library and host responsibilities.
In experimental v0, `ergodis-campaign` serves the serial
control protocol, durable ledger, bulk candidate evaluator, and one optional
low-priority evolution worker. `evolve-start`, `evolve-profile-refresh`,
`evolve-status`, and `evolve-cancel` manage that worker; `ergodisctl evolve`
provides an offline candidate search. The generic `theorem_search` engine also
supports caller-owned streaming sinks.

The daemon evolution worker shares only the immutable frozen feature batch,
streams its audit to a bounded create-only file, and publishes progress through
one isolated cache-line record. A distinct solver-side low-priority sampler consumes fixed-size root
snapshots, performs isolated bounded probes, and sends compact scorecards through
the watcher. Search workers do not run evolution, probe workspaces, or protocol
code.

### External proposer policy

The feature-gated control library provides deterministic cold primitives for a
portfolio of external theorem proposers. `select_proposer` filters by available
snapshot context, requested authority role, campaign cost/byte budgets,
provider tokens, concurrency, active retry deferral, circuit state, estimated
completion time, and an absolute deadline. It then ranks eligible candidates
by checked expected admitted work/reuse and independent operational-success
probability per cost plus an explicit bounded exploration bonus; duplicate IDs
and arithmetic overflow fail closed. Provider health does not overwrite the
mathematical admission estimate. Selection reads a controller-owned token snapshot but does not
debit it; ticket publication must first charge every applicable hierarchical
bucket and reselect if any charge is denied. `charge_token_buckets` implements
that all-or-none debit: every bucket first observes the same monotone timestamp
and previews its weighted cost, then tokens are subtracted only if all previews
admit.

`TokenBucket` uses caller-supplied monotone milliseconds, persists exact refill
remainder, and distinguishes invalid time or cost from an ordinary rate-limit
response. `RetryPolicy` never retries malformed, forbidden, semantically
rejected, or deterministic failures; transient failures use bounded full-jitter
backoff, provider `Retry-After`, and the owning deadline. Timeouts request a
smaller scope rather than silently repeating work. `CircuitBreaker` ignores
semantic rejection, grows bounded open intervals after attributable operational
failures, and admits at most one half-open probe. Expected provider throttling
and controller queue delay do not count as backend-health failures. The campaign
daemon uses these primitives for bounded proposer wire operations without
changing this protocol's search-path boundary.
`ProposalIdempotencyKey` already supplies the stable 32-byte logical-request
identity for that integration. Its typed form binds a bounded session ID,
nonzero request ID, request-schema identity, and canonical payload BLAKE3 under
a versioned domain separator; identical retries therefore share an identity
while semantically different schemas and revisions do not.

`ProposalTicketLedger` is the provider-neutral asynchronous state machine above
that identity. Its bounded, serializable snapshot records queued, running,
retry-wait, ready, terminal-failure, cancelled, and expired tickets. Submission
is create-or-return-existing; reuse of one key for a different normalized spec
fails closed. Every provider completion/failure carries the claimed attempt
number, so a late response from an earlier attempt cannot complete a later one;
identical duplicate callbacks return the already-recorded outcome. Restore
requires the configured ticket cap to match the persisted cap, validates every
transition timestamp and retry action, rejects duplicates, and immediately
expires overdue work. Admission and result retrieval check their distinct
absolute deadlines, allowing a diagnostic result to remain fetchable after its
admission window closes but never after retention expiry. A restored running
ticket remains running until the controller reaps or reconciles its orphan and
records that exact attempt's outcome.

`ProposalTicketStore` supplies the durable boundary: private create-only store
metadata pins the
schema and configured cap; each bounded ticket occupies one key-named compact
file; new tickets publish by fsynced temporary file plus atomic hard link, and
updates by fsynced temporary file plus atomic rename. Directories are synced,
symlinks/misnamed/oversized/corrupt records fail closed, and a persistence
error poisons the live store so dispatch cannot continue under ambiguous
durability. Restore tolerates a bounded set of crash-leftover temporary files,
avoids reusing their names, replays the ledger, persists deadline expirations,
and never rewrites all tickets for one transition.

Each external session has a separate durable quota ledger bound to the run and
source fingerprint. It retains exact ticket specifications and charges declared
work/return budgets permanently, including after cancellation. The composed
submission store publishes the session reservation before the ticket. Restart
can therefore reconstruct a reservation-only partial commit exactly; the
inverse ticket-without-reservation state fails closed. Terminal and expired
tickets settle the session's outstanding count during reconciliation.

The socket operations are `proposal-session-open`, `proposal-submit`,
`proposal-status`, `proposal-worker-claim`, `proposal-worker-failure`,
`proposal-worker-complete`, `proposal-cancel`, `proposal-result`, and
`proposal-revision-reserve`. The daemon derives absolute deadlines and retry
jitter from bounded typed requests. New submissions atomically debit
campaign/provider/session request-rate buckets. Exact retries return the
original ticket without another rate or quota debit; a changed provider, role,
resource envelope, or relative timeout under the same identity fails closed.
The corresponding `ergodisctl proposal-*` subcommands expose typed flags, so
clients need not construct request JSON manually.

Claiming a runnable attempt returns a deterministic run-relative upload path.
The worker creates that private file and streams its bounded payload directly
to disk; `proposal-worker-complete` then copies through one fixed 64 KiB buffer,
computes the BLAKE3 digest and byte count itself, fsyncs, and publishes a
read-only result by create-only hard link. The control frame never carries the
payload, and provider-supplied result metadata has no authority. Result lookup
re-hashes the retained file against the durable ticket before returning its
run-relative path. Oversized, non-private, symlinked, missing, or changed files
fail closed.

Campaign/provider/session rate state is published as one private, source-bound
snapshot after each all-or-none debit. The snapshot preserves exact refill
remainders and monotone timestamps, rejects duplicate provider/session entries,
and fails closed on binding, permission, schema, capacity, or clock drift.
Ambiguous replacement poisons dispatch. The durable store has an explicit
reopen path; attaching restored proposal sessions to a resumed campaign remains
the campaign-resume integration step. Provider SDK code and autonomous provider
selection remain outside the generic layer.

Provider circuit state is now part of that same durable snapshot and gates
ticket claims. Three attributable transport/timeout/crash/protocol failures
open a provider for a bounded exponential interval; semantic rejection,
throttling, and controller delay do not. After expiry exactly one half-open
claim is persisted and bound to its ticket key. Other tickets receive a finite
provider deferral or a provider-busy result, never a polling instruction.
Completion closes the circuit; typed failure updates it before ticket retry;
cancellation or expiry releases only the matching half-open lease. Replay
rejects a Boolean/lease mismatch, preventing an unowned half-open bit from
deadlocking a provider after restart.

The Python `ProviderRunner` supplies the first provider-neutral execution
adapter. Its callback owns exactly one asynchronous attempt. The runner obtains
the attempt number and absolute execution deadline from the durable ticket,
uses structured cancellation at that deadline, translates explicit provider
failures, timeouts, transport errors, and unexpected crashes into the existing
failure classes, and follows only daemon-recorded retry-wait transitions. A
deferred ticket sleeps once until `not_before_ms`; it is never polled. Busy or
terminal claims return immediately. A successful callback yields a binary
stream that follows the bounded artifact path above. Concrete SDK adapters and
event notifications remain provider-specific projections, not changes to the
ticket state machine.

The first concrete projection is an argv-only command provider. It accepts a
bounded private request file, never invokes a shell, streams stdout into a
disk-backed anonymous file under a private run directory, retains only bounded
stderr, and reports temporary versus deterministic exits through the same
failure vocabulary. Cancellation sends `SIGKILL` to the isolated process group
and awaits the child, preventing an execution timeout from leaving an orphaned
provider. This adapter can front local models or provider-specific wrappers;
a hosted SDK adapter remains an optional later transport layer.

Request/context delivery now mirrors result delivery. Opening a session returns
a private run-relative upload directory and a nonempty bounded registry of
request-schema descriptors. A descriptor identity is a BLAKE3 commitment to
its logical name, version, encoding, maximum bytes, role mask, and canonical
sorted provider allowlist. Duplicate identities and duplicate logical
name/version pairs fail closed. The standard registry currently exposes the
versioned external byte-stream schema; embedded controllers may supply a
bounded registry for typed plan, canonical CBOR/JSON, UTF-8, or provider-
specific contracts without changing ticket or artifact framing.

Submit names one advertised schema. Before charging or publishing, the daemon
checks the schema's byte, role, and provider envelope. Schema identity is part
of the idempotency key and bumped durable ticket/session schemas, preventing
the same bytes from silently changing meaning. Every runnable claim rechecks
the durable ticket against the live registry and returns the exact validated
descriptor to the provider. An unknown, drifted, or incompatible schema is a
hard failure, not an opaque fallback.

The client streams one nonempty,
at-most-1-MiB request to its deterministic request-ID filename and submits only
its schema identity, canonical BLAKE3, and measured byte count. After
hierarchical rate debit,
the daemon independently hashes, caps, fsyncs, and publishes it read-only; a
mismatch creates no ticket. Digest and size live in the durable ticket schema.
Every runnable claim also re-hashes the request before returning its path. The
Python runner confines that path to the authenticated run directory and passes
the typed schema descriptor with it before a backend sees either. Request and
result payloads therefore never enter JSON frames or whole-memory buffers.

The optional hosted-SDK wrapper preserves that boundary. A vendor translation
receives one validated invocation and an already-open request stream, performs
exactly one attempt, and returns a closeable async byte stream. The wrapper
requires an explicit schema-identity allowlist, limits each chunk, streams the
aggregate into an anonymous disk-backed file, enforces the ticket result cap,
and bounds response closure during cancellation. Provider authentication,
throttle, transport, and deterministic errors are normalized to the existing
failure classes; the adapter never retries or overrides daemon deadlines,
backoff, rate accounting, or circuits.

`ergodisctl evolve-start` accepts an optional direct seed JSONL file and up to
eight repeated `--resume-evidence` paths.  A replay archive must match the
problem, ordered feature schema, and exact feature-generator provenance.  When
no generator provenance exists, its complete presentation hash must also
match.  The daemon recomputes every archived plan hash, ranks candidates within
each archive, interleaves archives in request order, removes structural
duplicates, and admits at most 32 direct-plus-replayed seeds.  Replayed plans
are compiled and evaluated again on the current frozen batch; archived scores
are selection evidence, never current results.  Each output header records the
current presentation and producing code commit, while replay roots record a
separate source hash and archive path rather than creating a false parent edge
in the mutation lineage.

Completed predicate evaluations also persist a bounded failure shape: the
false-positive/false-negative class, first mismatching row identity and label,
and at most eight values for fields referenced by the candidate.  The daemon
uses that counterexample to target simple ordered-comparison thresholds before
trying the generic mutation family.  The generated constant is the nearest
integer boundary that gives the requested label on that row; overflow yields
no candidate.  Evidence serialization happens immediately.  Ranked candidates
retain only the mismatch-row index, and feature probes are reconstructed only
for the bounded beam selected for expansion.

Expansion first selects outcome-distinct parents, then divides the remaining
candidate budget across them with shares differing by at most one.  An earlier
parent cannot consume a later parent's share; unused capacity carries forward
when a parent has fewer mutations.  This preserves beam diversity without
building a candidate list per parent or increasing the configured global
candidate bound.

Each evaluated child records its exact change from the selected parent under
the same ordering used by the beam: weighted correctness first, then fewer
false positives, then lower semantic complexity.  The record also carries the
rows evaluated, semantic operation count, and their saturating product as a
deterministic evaluation-cost proxy.  The completion summary aggregates
trials, completed and cascade-rejected evaluations, parent comparisons,
improvements, perfect candidates, rows, and semantic-operation rows by the
finite built-in mutation operator label.  Direct and replay roots therefore do
not dilute an operator's parent-relative improvement rate.  Only the previous
generation's bounded expanded-parent scores are retained for lineage joins.
The archive reserves 8 KiB before admitting candidate records and always ends
with a compact summary footer, including on cancellation or candidate
truncation.  Its recorded byte count includes the footer and equals the status
response.  A limit too small for the identity header plus this reserve fails
before writing a partial header.

When parent-relative scorecards exist, every outcome-distinct parent first
receives one exploration slot.  Remaining slots are assigned by a deterministic
max-heap using, in order, the best observed correctness gain per semantic-op
row, false-positive reduction per semantic-op row, parent-relative improvement
rate, diminishing quota, and the exact candidate rank.  Each gain remains
paired with the cost of the trial that achieved it; unrelated extrema are
never combined.  With no parent-relative evidence, allocation falls back to
the balanced shares above.  The summary separately counts exploration,
scorecard-guided, and no-signal balanced slots.

Before assigning those slots, the daemon forms bounded semantic niches from
the mutation operator, the complete false-positive/false-negative error class,
and the base-two bucket of semantic-operation rows.  It admits the best
outcome-distinct candidate from each niche in global score order, up to the
beam bound, then fills remaining beam positions by the ordinary global order.
Up to four repeated `evolve-start --target-field NAME` options add the exact
tuple of those named features on the candidate's first mismatching row to that
niche. Fields must be distinct and present in the frozen batch; no feature-name
inference is performed. Tuples are interned once per frozen row into compact
`u32` class IDs, so ranked candidates carry one class rather than repeated
feature vectors. This preserves at least one elite from each admitted target
error stratum while the ordinary weighted evaluation score still orders
high-mass strata globally. Perfect candidates, which have no mismatching row,
occupy the target-independent stratum. The evidence header records the ordered
target fields, each candidate record carries its exact target values, and the
completion summary records up to 64 selected classes plus a checked overflow
count. The former singular `target_field` request and summary fields remain a
compatibility projection when exactly one target is present. Footer reservation
scales with the frozen class bound. The feature is daemon-only and changes no
solve-worker safe point.

`evolve-start --target-profile FILE` optionally supplies a strict bounded
operational graph:

```json
{
  "schema": "ergodis-evolution-target-profile-v0",
  "fields": ["root", "debt"],
  "nodes": [
    {"values": [3, 7], "mass": 1200, "unit_cost": 40,
     "strategy": "structural"},
    {"values": [5, 2], "mass": 80, "unit_cost": 900,
     "strategy": "numeric"}
  ],
  "edges": [{"from": 0, "to": 1, "kind": "continuation"}]
}
```

The ordered fields must exactly match the requested target fields. There are
at most 64 distinct nodes and 256 distinct non-self edges; every tuple must
occur in the frozen batch, and mass, unit cost, products, and accumulated work
must be positive and fit `u64`. `dependency` and `continuation` edges both
contribute reachability. For each node, the daemon sums the direct
`mass * unit_cost` of every reachable node exactly once and uses that priority
with diminishing quota when assigning surplus expansion slots. Every parent
still receives its exploration slot first, and candidate correctness,
perfection, replay, and proof authority are unchanged. The canonical profile
and its independently checked hash are bound in the evidence header; the
summary reports its node/edge counts and profiled surplus slots. Thus measured
profiles can guide discovery but can never suppress a semantic counterexample
or authorize pruning.

Each node may also select `balanced` (the backward-compatible default),
`numeric`, or `structural` mutation ordering. Numeric targets try constants and
comparisons before scope, field, and Boolean changes; structural targets do the
reverse. Failure-derived exact thresholds remain first, and every finite
mutation family remains reachable under every strategy. A changed strategy
resets only an affected retained parent's mutation cursor, preventing the new
order from skipping an untried prefix. Strategy changes proposal order only;
they do not prune, score, validate, or authorize candidates.

The watcher may assemble the same profile incrementally without a temporary
file. `target-profile-reset --field NAME ...` creates campaign-local storage;
`target-profile-observe --value N ... --mass M --unit-cost C` sets one absolute
observation, with optional `--strategy balanced|numeric|structural`;
`target-profile-edge --from A,... --to B,... --kind KIND` adds one edge; and
`target-profile-status` reports the bounded occupancy. Repeating an
identical observation or edge is idempotent. Nodes and edges canonicalize by
their exact tuples, so message order does not change the snapshot bytes or
hash. A first-seen tuple absent from the frozen feature batch is rejected at
the observation boundary rather than poisoning a later evolution refresh.
`evolve-start --target-profile-current` takes an owned snapshot before
starting the worker. `evolve-profile-refresh` queues the current snapshot for
the next generation boundary of the active job. Only the latest pending
snapshot is retained, and the response reports whether it replaced an older
one. The worker compiles and streams the complete profile and canonical hash
before using it; if the bounded evidence file cannot hold that record, it
truncates before applying the refresh. Cancellation observed at the boundary
also stops before consuming it. `evolve-status` reports whether a refresh is
pending. Campaigns on different socket/run paths share no profile state, and
completed jobs reject refresh requests. Refreshes change only bounded expansion
priority and mutation ordering: correctness, counterexamples, replay, and proof
authority remain unchanged.
Every evidence record carries its niche and the summary counts niche and global
elite positions.  A selected elite with an unconsumed deterministic mutation
suffix carries a bounded ordinal cursor into the next generation.  Resumption
skips the consumed prefix, emits only new offspring, and drops the elite after
the finite stream is exhausted.  Fresh candidates precede retained cursors
within the same niche, so resumption cannot displace a newly reached stepping
stone; the summary counts retained positions.
Durable archives preserve the candidate itself for later campaign replay, where
mutation starts afresh under the new campaign identity.

For selected beam parents, the daemon also performs bounded exact hindsight on
proper postfix subexpressions.  It examines longest fragments first, compiles
at most 16 typed predicate fragments per parent, retains at most four with
positive weighted coverage and zero false positives on the complete frozen
batch, examines at most 256 distinct semantics, and records at most 64 accepted
fragments per campaign.  Each
`hindsight-fragment` record contains its source edge, structural semantic hash,
compiled hash, plan, exact coverage, and rows examined.  Such a fragment is an
empirical theorem candidate, not proof authority: records set `trusted` to
false and carry an explicit compatible-batch replay obligation.  Fragment
records consume the ordinary bounded evidence allowance; lack of room rejects
the fragment without truncating candidate search.

Compatible zero-false-positive fragments may be joined by the exact OR rule.
Composition requires identical role, output type, and scope.  Coverage is kept
in an adaptive sparse-index or dense-bitmap representation.  A bounded bitmap
union first rejects pairs that add no weighted positive coverage; only useful
unions are ranked by exact marginal positive coverage per combined semantic
operation before compilation.  Selected unions are replayed on the full batch,
where any negative hit or
bitmap/weight mismatch fails closed.  The daemon attempts at most 16 new pairs
per generation and 64 per campaign, accepting at most eight per generation
within the shared 64-fragment ledger.  A `hindsight-composition` record names
both semantic parents and the `or-zero-false-positive` derivation rule.  It
remains untrusted pending its recorded replay obligation.

`resume_evidence` also imports at most 64 distinct hindsight nodes across its
bounded archive list.  Archive identity, semantic hash, compiled hash, output
type, and plan compilation are checked before launch.  The daemon then replays
every node on the current frozen batch before admitting it to the composition
ledger; a new false positive or zero positive coverage rejects that node.
Accepted nodes are streamed again as `hindsight-replay` records naming their
source archive, and status/footer counters expose accepted nodes, rejected
nodes, and exact replay rows.  Imported nodes never acquire proof authority.

Socket I/O, JSON, evidence serialization, and plan compilation happen outside
worker hot loops.  Uncontrolled solves compile without `ergodis-plan/native`.
Controlled workers retain only the existing coarse safe-point flag; adding a
language binding does not add another search-path check.
