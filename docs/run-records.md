# Portable run records

A run record stores a run's specification and references to its results and
history. You can open it without starting a solver or loading executable code.
Opening a record establishes only the integrity and structural properties the
record reader explicitly checks.

## Identity

Use a **UUIDv7 RunId** for a durable run. It stays the same across attachments
and compatible execution restarts. A fork receives a fresh RunId and records
the exact immutable parent boundary it derives from. A new execution attempt
has a separate identity; a PID, socket, session ID or snapshot hash is
not a run ID.

UUIDv7 provides a standard time-ordered UUID layout with a millisecond Unix
timestamp. The host supplies IDs using a UUID implementation and its clock and
randomness facilities. The portable record layer validates the version and
variant; it does not own a clock or generate entropy. This works with native
and browser hosts without introducing platform services into the solver.
See [RFC 9562, UUIDv7](https://www.rfc-editor.org/rfc/rfc9562.html#section-5.7).

Timestamp order is useful for catalog locality and approximate creation order.
It is not a causal clock, uniqueness proof or trusted creation timestamp.
Record sequences and explicit parent links define lineage. The
[repository](run-repository.md) rejects duplicate RunIds when creating runs;
validating UUID bytes alone cannot perform that check. Session and campaign
identifiers are separate from run identity.

Immutable specifications, records and referenced payloads instead use content
hashes. The distinction permits two runs with identical inputs, and multiple
boundaries within one run. References bind a semantic kind, a versioned format
and exact payload bytes; equal mathematical summaries do not imply equal
source or event identities. Domain adapters own their versioned encodings.

## What persists

An immutable execution specification identifies the model, query,
representation, semantics, implementation packages and search mode. A record
identifies a committed source state, event/snapshot material and evidence
references. A successor preserves its run identity and specification while
linking its predecessor. A fork starts a new sequence under a fresh run ID,
with an explicit parent record and its own specification.

Search mode, provenance and mathematical evidence remain separate. A
proof-generating run can contain unverified candidates; an imported certificate
is not an admitted theorem. Referenced historical checker reports remain
historical reports. Current verification requires executing the appropriate
checker against the identified source, claim and evidence. Changing a query or
source does not transfer a parent's verified status to the child.

Environment/build metadata and user annotations should be versioned referenced
objects, not fields in solver records. Editing a title or note should create an
annotation revision without altering an earlier result or certificate. Host
environment and library versions belong with execution attempts; theorem and
parameter origins belong with the objects they describe. A record reference
binds declared metadata, not the truth of the declaration.

## Admission layers

Keep these checks explicit:

1. Decode a bounded, supported record format and check its content identity.
2. Resolve and check the indicated parent boundary and run/sequence rules.
3. Resolve referenced bytes and check their content references.
4. Apply domain-specific source/event/representation admission.
5. Run the relevant independent checker for the requested claim.

An unavailable executable package can prevent replay while leaving the record
viewable. Missing ancestry cannot be silently accepted as checked lineage.
A content hash detects disagreement with identified bytes; it does not
authenticate the publisher or prove a mathematical claim.

## Reading records and bundles

Selected records and payloads can travel together in a bounded
[offline run bundle](run-bundles.md). That reader checks included content and
lineage while exposing missing dependencies; it does not activate execution.

The implementation is `ergodis_runtime::run_record`: opaque `RunId`,
`ContentRef`, `RunSpec` and `RunRecord` values. `RunRecord::decode` checks local
structure; `decode_expected` additionally checks the content identity supplied
by a containing protocol. Call `check_spec` and `check_parent` after resolving
their referenced objects. `ContentRef::verify_bytes` checks referenced bytes,
without interpreting them or authorizing execution. No process is started by
any of these operations.

### Binary format, version 1

All integers below are little-endian, except the 16 UUID bytes, which use their
standard UUID byte order. This codec is versioned independently of domain
formats and checker implementations.

| Object | Canonical encoding |
|---|---|
| Reference | kind u8, format length u16, UTF-8 format bytes, digest 32 bytes |
| Specification | `ERGSPEC1`, version u32=1, mode u8, model/query/representation/semantics references, package count u16 and references |
| Record | `ERGRUN01`, version u32=1, run UUID 16 bytes, spec digest 32 bytes, sequence u64, predecessor flag u8 and optional digest, payload |
| Start payload | tag 1, boundary |
| Update payload | tag 2, source reference, event reference, optional snapshot and evidence list |
| Fork payload | tag 3, parent run UUID, parent record digest, parent sequence u64, boundary |
| Boundary | source reference, snapshot flag u8 and optional reference, evidence count u16 and references |

Reference kinds 1–9 are model, query, representation, semantics, package,
source state, event, snapshot and evidence. Modes 1 and 2 are proof-generating
and heuristic. Flags are exactly zero or one. Formats are nonempty UTF-8 strings
of at most 96 bytes. Package and evidence lists contain at most 64 items and
must be strictly sorted by kind, format and digest, with no duplicates.
Record/spec inputs are capped at 1 MiB. Referenced payloads are borrowed byte
slices, hashed without copying their contents; their resource policy belongs
to the caller.

Hashes use SHA-256 with a zero byte after the domain string. Reference hashes
use `ergodis.content-ref.v1` followed by kind, format length, format and exact
payload bytes. Specification hashes use `ergodis.run-spec.v1` followed by the
specification encoding after its magic/version header. Record hashes use
`ergodis.run-record.v1` followed by the entire record encoding. Compatibility
vectors pin these distinctions in tests. Unknown tags/versions, noncanonical
collections, invalid UUIDs and trailing bytes are rejected.

The record API provides portable immutable records and parent links. It is
not a filesystem repository, transaction manager, daemon activation protocol,
complete exported bundle, catalog UI or execution-restoration mechanism.
No solver state or active ownership is created by decoding or forking records.

The [repository](run-repository.md) checks the expected revision and owner fence
before committing a head change. Two proposed successors of one parent may
both be structurally valid; only repository publication chooses the committed
head. Creating a fork does not reserve or spend a budget, inherit a live
session, resume a search stack or certify changed inputs. Those operations
require their own runtime and host admission.

Keep record formatting, hashing, indexing and storage outside solve loops.
No history metadata enters native or WASM kernel layouts.
