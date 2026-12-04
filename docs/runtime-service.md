# Portable campaign runtime

Use `ergodis-session` to propose a change, check it and solve with the accepted
change in a bounded campaign. A campaign retains the candidate, results and
work budget across commands. The runtime manages this workflow above the solver.
It depends on `ergodis` with default features disabled. The core and verifier
never depend on the session crate.

## Using the runtime

Add a dependency on `ergodis-session` and import campaign types from
`ergodis_session::campaign`. The [campaign guide](campaign-semantics.md) describes
commands and results. The optional [native control daemon](../CONTROL_PROTOCOL.md)
uses a separate protocol and campaign type; its Python client does not connect
to this service.

`reduction_language::compile_problem` is the core's cold validated mathematical
construction boundary. It carries neither campaign metadata nor host services.
Verification still owns its scoped mathematical checks; the runtime cannot
deserialize a receipt into admission authority.

## Execution boundary

The service is synchronous and in-process. Each Apply completes one
bounded Campaign command before returning. Cancel gates later commands; it
does not stop a checker or solver already inside a call. Hosts own transport,
authentication, task scheduling and storage. The WASM package exposes a small
`CampaignSession` binding for synchronous JSON dispatch. The browser demo places
it inside a Worker with a bounded client. See [browser control](browser-control.md).

Creating or restoring a campaign activates an in-memory aggregate. Restore
replays checks and solves from an opaque checkpoint; it repeats physical work
and preserves the checkpoint's logical accounting. A service instance is not a
durable repository. Viewing old run records, activation fencing, durable retry
records, annotations and run-history forks remain repository/host work.

## Shared service contract

`service::SessionService::new(SessionId, ServiceLimits)` owns several named
campaigns in one service lifetime. A host must issue a unique session ID for
each new service lifetime, including after restart; reusing one defeats stale
request protection. Session and campaign IDs are distinct bounded strings,
not content digests, authentication credentials or persisted run identities.
The service does not independently generate or attest host identifiers.

The closed schema-1 `Request` enum provides Capabilities, Create, Apply,
Snapshot, Checkpoint and Restore. `dispatch_json` accepts bounded UTF-8 JSON
bytes and rejects an oversized frame before parsing. For example:

```json
{"operation":"Snapshot","envelope":{"schema":1,"session_id":"host-generation-7","request_id":42},"campaign_id":"investigation-a"}
```

Typed Rust callers can use `dispatch` or the corresponding methods. JSON is
the untrusted byte boundary; typed callers already own their allocated values.
The current synchronous method return correlates the response with its request.
A multiplexed transport must carry this correlation in its framing; no socket,
MessagePort or asynchronous response protocol is implemented here.
Successful JSON responses use `{"kind":"Campaign","response":{...}}`
(or Applied, Checkpoint, Capabilities). This envelope contains an observed
response, never a constructor for authority.

Every envelope binds schema, session generation and a u32 request ID. One
client/coordinator allocates monotonically increasing IDs across the service;
independent frontends must go through that coordinator. An ID must not wrap.
After exhaustion, the host must establish a fresh session and explicitly
reconcile state; it cannot transparently reset the counter.

Apply additionally binds an expected campaign **service revision**. This starts
at zero for Create and Restore and advances once per returned Campaign
Transition, including Paused or BudgetExhausted outcomes. It is separate from
candidate revision and the checkpoint's event sequence. Revision conflicts
change no campaign state. Restore replays the checkpoint into a new campaign
ID with service revision zero, preserving its internal campaign history.

Within the bounded cache, identical request ID plus normalized operation and
payload returns the original response, even after the campaign changes.
Changing that payload returns RequestConflict. An ID at or below the accepted
high-water mark with no retained response returns ResyncRequired; it never
executes again. Read requests participate in this same stream and cache.
Fresh requests must use higher IDs. This guarantees one logical commit within
a retained service lifetime, not exactly-once execution across process crashes.

Only successful service responses enter the retry cache. A Campaign Transition
whose outcome is Failed is still a successful service response and is cached.
A service/Campaign error returned before a transition commits is not cached,
does not consume an ID, and does not evict existing retry records. A client can
correct such a rejected request while its ID remains above the high-water mark.
Cache eviction occurs only when a new successful response commits.

Capacity checks happen before campaign mutation. Apply responses contain bounded
campaign data (at most eight 64-cell witness labels, fixed receipt fields, eight
counterexample indices and built-in error text); a 64 KiB assertion guards this
bound. The reserved commit has no recoverable failure after mutation.

## Resource and wire bounds

| Resource | Hard limit / behavior |
|---|---|
| Active campaigns | 128; default 16; no unbounded catalog or deletion/reuse API |
| Session/campaign ID | 1–128 UTF-8 bytes |
| Raw/normalized request | 8 MiB + 4096 bytes; configurable downward |
| Serialized response | 8 MiB + 4096 bytes |
| Retained request/response bytes | 18 MiB maximum/default; excludes allocator/container overhead and active campaign data |
| Retained responses | 128 maximum/default; actual retention also depends on byte capacity |
| Campaign history | Existing 128-event bound and immutable per-campaign budgets |

The response allowance accommodates a maximum 4 MiB campaign checkpoint encoded
as an opaque JSON string, including escape expansion and framing. Configuring
smaller request/cache limits may prevent restoring or retaining large checkpoints;
capacity errors are explicit. Capabilities advertises configured request/cache
bounds and the fixed response bound. These are admission limits, not latency guarantees or
the process's total resident-memory limit.

Snapshots encode every u64 counter as canonical decimal text, including solver
transitions and both receipt assignment counts. Other numeric counters and
revisions are explicitly u32. Checkpoint text preserves the existing schema
verbatim; JavaScript clients must keep it opaque rather than parse and rewrite
its legacy numeric fields. Observed wire receipts never construct verified
tokens or authorize a solve.

Unknown operations/fields and malformed JSON fail parsing; incompatible schemas
and stale sessions, revision conflicts, request-ID conflicts, expired retry
records, resource limits and campaign failures have distinct Rust error variants.
Host adapters must map these variants deliberately rather than parse Display
messages. A versioned transport error envelope is still adapter integration work.

## Build and maintenance

Run workspace formatting, all-target/all-feature clippy and workspace tests;
also test the runtime with default features and `parallel` separately. The
independent Python campaign oracle owns the corpus under
`crates/session/tests/fixtures`; generation remains in `python/campaign_semantics.py`.
Use `scripts/check-runtime-dependencies.py` for the resolved default dependency
boundary and `scripts/check-verifier-dependencies.py` for the independent checker.
The runtime must compile for wasm32 without native control features.
The Chromium smoke test runs the same ten independent campaign traces through
`CampaignSession.dispatchJson`, with retry and checkpoint/restore checks.
An additional interactive page test exercises Worker/client control and opaque
checkpoint file exchange. Neither test claims in-flight cancellation.

The runtime manages commands and campaign state. Solver hot loops, data layouts,
target dispatch and release profiles belong to the core library.

See [campaign semantics](campaign-semantics.md), [verification](verification.md)
and the [glossary](glossary.md).
