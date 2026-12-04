# Portable run repository contract

`ergodis_runtime::repository` defines cold repository transactions and a bounded
in-memory reference implementation. It owns immutable publication, current heads,
writer fences, attempt accounting, request receipts and versioned sidecars. It
does not execute a solver, activate Campaign, check mathematics, access a filesystem
or promise persistence. `MemoryRepository` is volatile; dropping it loses its state.
The interface is the semantic contract shared by the native and browser hosts below.
Uploads, receipts and snapshots explicitly report `Persistence::Volatile` here.
An adapter may report `RestartPersistent` only for acknowledged state recoverable
after process restart; it must separately state power-loss and eviction guarantees.

## Publication and transactions

`publish_bundle` admits the existing bounded bundle format, checks included
content identities and stores immutable entries idempotently. Staging may contain
orphans, missing dependencies and competing candidate records. It selects no head.
`Create` and `Commit` validate the complete declared record/specification/content
and parent closure before publication. Opaque payloads may have dependencies the
generic repository cannot interpret; availability is not execution admission.

| Operation | Atomic responsibility |
|---|---|
| Create | Register an unused run ID at an included sequence-zero boundary, fixed specification and budget |
| Acquire | Compare run revision, check specification, mint a new fence and globally unused attempt ID; explicit takeover interrupts the previous attempt |
| Reserve | Check current writer/revision and debit logical/physical authorization before work starts |
| Commit | Compare writer/revision/head, validate the successor and closure, record monotone physical observation and optionally finish the attempt |
| SystemMetadata | Append a versioned observation attached to the current attempt under its fence and run revision |
| Annotate | Append an independently versioned note without changing run revision, records or evidence |

Every successful `apply(request_id, command)` retains the exact command and
reply atomically with its effects. Reusing that ID with another command rejects.
Retrying the same accepted request returns a historical receipt with `replayed`
set, even if another writer has since taken over. This performs no mutation and
does not renew the old lease; a subsequent mutation must pass the current fence.
Rejected requests have no effects or success receipt and can be retried after
their missing precondition is supplied. Receipts cannot be silently evicted while
retry guarantees remain advertised.

Run revision changes on every successful steering/accounting/system-metadata
transaction, even if its head stays the same. A repository revision covers all
accepted commands, including annotations; replays and failed commands do not
advance it. Staging immutable bytes does not change this committed-catalog revision.
The head and its specification are immutable identities, distinct from either
revision.

## Ownership and recovery accounting

A lease binds repository, run, attempt and monotonically increasing fence.
Neither PID, socket, heartbeat nor clock is authority. Acquire checks the exact
current run revision, so two competing activations cannot both succeed from one
observation. Replacing a current owner requires `replace_owner`; adapters must
authorize that administrative action. Replacement marks the old attempt
Interrupted and invalidates its subsequent writes. It does not claim the old
worker stopped. Hosts must actually enforce reservations and cancellation policy.

Compatible restart retains run identity, head, specification, budget and all
charges, with a fresh attempt ID. A changed specification rejects acquisition;
it needs a fresh-ID fork or a separately admitted migration (none is provided
here). Finishing an attempt releases ownership. This model does not define
terminal completion of a logical campaign or executable continuation.

Logical and physical work use separate caller-defined units and limits. The
host reserves both before launching work. The repository conservatively retains
the entire authorization as charged, even after a clean finish or interruption;
there is no refund operation in this version. Physical observations are monotone
per attempt, cannot exceed its reservation and never reduce charges. An
Interrupted attempt's observation is only a known lower bound on actual work.
Unknown work must not be described as zero.

Reconstruction/replay can reserve additional physical work with zero new logical
work. The scheduler is responsible for correctly identifying already-charged
logical work and enforcing the authorized units; the repository does not inspect
a solver trace. Retrying a reservation request charges neither counter again.
Starting a replacement attempt does not itself authorize additional work.
Logical reservations can precede the next committed mathematical boundary: a
crash between those events leaves the conservative charge attached to the run.

All validation that can reject precedes mutation. In particular, a missing
successor/blob, stale head, invalid parent or invalid physical observation cannot
partially advance the head, observation, attempt state, receipt or catalog revision.
Process failure of the volatile implementation provides no crash guarantee.

## Metadata and analytical readers

System observations and user annotations have separate version histories keyed
by immutable record target and sidecar ID. Their schema, bounded text and declared
author are preserved, including unknown schema versions. They are opaque data,
not executable configuration, authentication or mathematical evidence. Corrections
append a version and preserve the previous text. Annotation CAS is independent
of execution steering; system observations require the current writer fence.
Rendering, author authentication and disclosure policy belong to the host.

`snapshot(ProjectionOptions)` returns one detached, coherent committed-state view:
repository identity/revision, current runs, attempt histories and opt-in sidecars.
Its deterministic identity order supports read-only SQL catalogs and notebook
views. A storage adapter must read these tables from one transaction boundary,
so a query cannot combine a replacement owner with stale reservation totals.
System metadata and notes are both withheld by default. The snapshot is a typed
read projection, not a new JSON wire format, mathematical receipt or database.

Read-only analytics may derive tables over immutable manifests, append-only
events and these projections. Any materialized cache must name its source
repository/revision and exact artifact identities and be rebuildable. A SQL row,
notebook output or observation that a log was flushed grants no writer lease,
publication acknowledgement or mathematical authority. Stable run, record,
attempt and request identities belong in joins; process directories and line
offsets are local storage details. This snapshot API does not provide an event
feed or a retained event cursor.

## Adapter obligations and bounds

Native and browser adapters must pass the same transaction/interleaving tests
and additionally demonstrate their actual durability and crash behavior:

- Make immutable bytes complete and integrity-checked before publishing a head.
  A failed multi-step upload may leave orphan content; it must not expose a head
  whose declared dependencies are absent. Cleanup follows reachability and
  retention policy, never PID liveness.
- Persist fence, attempt changes, reservations, head, observations, revision and
  request receipt under the relevant atomic transaction. Recover acknowledged
  receipts and fences before accepting new writers. Resolve lost acknowledgements
  by request lookup; do not blindly reissue work with a new request ID.
- State the durability achieved by acknowledgements and read snapshots. A native
  adapter must demonstrate cross-process exclusion and crash-safe publication on
  its actual filesystem. Do not infer those guarantees from a PID file, rename
  or language-level flush alone. Path safety and permissions belong there.
- A browser adapter must demonstrate transaction conflict/abort behavior,
  multi-tab fencing, quota failure, storage denial and eviction reporting.
  IndexedDB/OPFS adapters must specify their actual commit/retention guarantees;
  no POSIX rename, Unix socket or shared-memory assumption belongs in this API.
- Test interruptions before and after each durable publication step, competing
  writers, delayed old callbacks, lost replies, incompatible restart and
  ambiguous work. Snapshots must observe one committed revision. Authentication
  and takeover authorization are host responsibilities; a fence is not a secret.

The pilot caps storage at 4096 accounting slots and 64 MiB of admitted content/text
bytes. Each accepted command consumes two slots for bounded effect/receipt
overhead; each unique immutable item consumes one. Fixed object/index overhead is
separately bounded by that slot cap. Bundle limits remain 16 MiB per upload, 4 MiB
per item and 512 entries; sidecar text/author limits are 4096/128 UTF-8 bytes.
Reads return bounded owned copies. Requests exceeding these limits are rejected.
The portable reference is an in-memory store; persistent hosts are described below.

## Bounded replay image and browser adapter

`repository_journal::Journal` is the portable cold persistence format (`ERGREP01`).
It replays admitted uploads and successful commands through `MemoryRepository`;
receipts are reconstructed with their exact historical replies. Images carry a
SHA-256 corruption check, validated UUIDv7 repository identity, framed entries and
hard bounds: 16 MiB per image, 1024 events, 16 KiB per command. Wide JSON counters
are canonical decimal strings. Invalid commands/images fail closed. Exact upload
and request retries consume no additional image capacity. Reconstructing this
format itself remains Volatile: bytes and hashes supply neither durable storage
nor writer authentication. This format has no executable code or solver replay.

The initial adapter favors bounded demonstrations: it reconstructs and rewrites
the whole image on a successful mutation. It is not a large-history storage or
performance claim. Existing repository bounds also apply. Aggregate immutable
export uses the existing bundle limits; a repository that exceeds those export
limits needs a later selective/paginated export rather than a raised implicit cap.

`wasm/www/repository-client.js` supplies `IndexedRepository.create/open`,
`publish`, `apply`, `snapshot`, `exportBundle` and `close`. A disposable Worker
runs the shared Rust journal through WASM. Preparation occurs outside storage
transactions. A short IndexedDB read/write transaction compares the exact
repository identity and generation token, then writes the complete prepared
image. Concurrent changes reject; the client never silently rebases a fence or
revision. The committed image includes content, heads, attempts, reservations,
sidecars and request receipts together. Reads use a detached image from one
completed read transaction. An upload may stage incomplete data without selecting
a head; Create/Commit still require complete declared closure.

Acknowledgement occurs on transaction **completion**, with requested `strict`
durability, and reports RestartPersistent. Successful individual IDB requests or
Worker replies are not acknowledgements. Aborts, quota exceptions and storage
denial reject without an alternative volatile store. After a lost acknowledgement,
retry the exact request ID/command; a replayed receipt does not renew an old lease.
An open of absent storage rejects and does not silently create a new repository.
Creation is explicit and cannot replace an existing repository. Version changes
close old connections. The browser origin/profile owns access; this is not a
multi-user authorization service, and takeover remains an explicit caller action.

RestartPersistent describes surviving browser process restart. It does not
promise survival of power loss, device failure, user-cleared site data, private
browsing teardown, or browser eviction. Retention follows browser policy; keep
bundle backups. A missing store is reported as missing/removed, because total
origin eviction leaves no reliable evidence distinguishing it from first use.
These boundaries follow the [IndexedDB transaction contract](https://w3c.github.io/IndexedDB/#transaction-lifecycle)
and [Storage Standard retention model](https://storage.spec.whatwg.org/#persistence).

The offline demo can create a local library, save a selected sequence-zero Start
or Fork, reopen saved material, explicitly check supported evidence, and save a
fresh-ID child. It registers historical demo runs with zero execution budgets.
It neither resumes execution nor fabricates a head for an imported later boundary;
such transitions use the explicit repository command API. Reopening clears current
verification results; saved bytes do not grant mathematical authority. Forks retain
parent boundaries and carry no inherited evidence. Native filesystem persistence
uses the same portable image/semantics in a separate host adapter.

## Native local-filesystem host

`ergodis-repository-native::FilesystemRepository` is a separate Unix host crate;
it is not a dependency of the portable runtime or WASM package. `create(path, id)`
creates a new private directory; `open(path)` requires valid committed state.
`publish`, `apply_json`, `snapshot` and `export_bundle` reuse the portable image.
Each operation opens a fresh `writer.lock` file description and takes an advisory
exclusive lock before loading the current image. Concurrent processes therefore
validate against current revisions/fences. A handle itself carries no writer lease.

The host writes a same-directory candidate, synchronizes its file, atomically
replaces `state.ergrep`, then synchronizes the directory. Creation also synchronizes
the parent directory. Only then does a mutation return RestartPersistent. A failure
before replacement returns an I/O error; a failure after replacement reports an
uncertain publication and directs the caller to retry the exact request identity.
Exact historical retries re-synchronize the image before acknowledging. Read
snapshots synchronize visible state before reporting restart retention, including
when the previous process died after replacement. Orphan candidates are ignored,
never selected as authority; interrupted initialization is not silently repaired.

Use a caller-trusted parent and a private local repository directory. Final directory
symlinks, group/other directory permissions, symlink or multiply-linked state/lock
files, non-regular files and group/other file permissions reject. Paths inside the
repository are fixed by the adapter. Cooperating clients must not remove/replace
`writer.lock`, edit the image directly, rename the active directory, or modify its
permissions. Same-user filesystem tampering is not an authorization boundary.

The host has actual local Unix process-crash tests and advisory-lock interleaving
tests. It does not claim Windows, network-filesystem, hardware power-loss or device
failure support. Its synchronization uses [Rust file synchronization](https://doc.rust-lang.org/std/fs/struct.File.html#method.sync_all)
and [fs2 advisory locks](https://docs.rs/fs2/latest/fs2/trait.FileExt.html#notes-on-file-locks).
No solver kernel, scheduling, executable resumption, analytical adapter or automatic
orphan-collection policy is added. The same bounded whole-image rewrite limit applies.
