# Offline run bundles

A run bundle carries immutable run records, specifications and selected
referenced payloads. Opening it requires no daemon, live session, solver,
executable module or mathematical checker.

The portable reader validates framing, included object identities and included
parent links. It exposes a bounded manifest, records and borrowed payload
bytes. It never treats a package as executable or an evidence object as a
verified result. Actual source/event admission and certificate verification
remain explicit operations after content resolution.

## Partial material is useful

A bundle may omit an executable package, source payload, specification or historical
parent. The records remain viewable and unresolved dependencies are reported
explicitly. Missing content is distinct from an included empty payload.
Missing ancestry is not checked ancestry. An empty missing-dependency list says
only that the represented references resolve; it does not establish mathematical
correctness, replay capability or transitive completeness of an opaque payload.

For example, you can share run history, inputs, results
and checker evidence without including the executable package. The viewer
can describe what is present and what is missing. Whether the checker can
verify a particular claim without that package is decided by its explicit
evidence contract. Bundle loading does not decide or grant it.

## Identity and ancestry

Run IDs remain UUIDv7; immutable records and typed payload references use their
content hashes. Included records must match their declared hashes. Included
source/event/evidence bytes must match their exact kind, format and digest.

The reader checks each included parent boundary using the record contract.
Updates stay in one run/specification and increment the sequence. Forks begin
a new run at sequence zero and name their exact old boundary. Duplicate object
identities and conflicting records at the same run/sequence are rejected.
This container represents selected committed history, not a staging area for
competing publications. Repository head selection and atomic publication remain
separate operations.

Checksums establish content integrity, not the publisher's identity. If an
attacker replaces an entire bundle and recomputes its identities, these checks
do not authenticate that replacement. A trusted outer reference or publisher
authentication belongs to the delivery/storage protocol.

## Memory, portability and extension

The initial API is `ergodis_runtime::run_bundle::Bundle`, with `BundleEntry`
for encoding and caller-supplied `BundleLimits`. Limits must be positive and
cannot exceed the portable caps: 16 MiB total input, 4 MiB per item and 512
entries. Record/specification codecs additionally retain their own bounds.
The manifest reports counts; `missing_dependencies` lists missing specifications,
parent records and typed content references. An optional content lookup returning
`None` is distinct from `Some(&[])` for an included empty blob.

The version-one frame is `ERGBND01`, version u32=1, entry count u32, then
entries in caller order. Each entry has a tag u8, declared digest 32 bytes,
payload length u32 and payload bytes. Tag 1 is a RunSpec, tag 2 a RunRecord,
and tag 3 a blob. A blob additionally carries its typed reference after the
payload: kind u8, format length u16, UTF-8 format and digest 32 bytes. Integers
are little-endian. Included identities use the existing run-record domains;
there is no canonical global bundle identity or implicit entry sorting.
Unknown tags/versions, trailing bytes, invalid references and duplicate entries
are rejected. These are integrity and local consistency checks only.

The reader borrows blob payloads from the supplied bounded byte slice. Parsed
record/specification metadata is owned and bounded separately by entry and
frame limits. Input lengths and counts are checked before metadata allocation;
there is no decompression, archive path extraction or implicit file access.
The encoder admits aggregate sizes before hashing blob payloads and reserves
one bounded output buffer; it does not first copy blobs into temporary buffers.
Callers must also bound file/network reads before supplying the slice.

All of this work is outside solver loops. No run metadata enters native or
WASM kernel records. Native and browser hosts can use the same framing and
reader. The browser prototype provides a local file picker at `bundle.html`.
Large streaming archives, repository indexes, attempt recovery,
publication fencing and export/disclosure policy are later layers.

An explicit workflow is: open and inspect the manifest; resolve missing
material if desired; select a supported source/event adapter; invoke the
checker for a named claim; then create a fork with a fresh run ID if further
work is wanted. No previous verification authority is copied into the fork.

## Browser inspection

Open `/core/bundle.html` on the [local workspace server](local-workspace.md).
Choose a file to display manifest counts, run and record IDs, exact sequence strings, fork
lineage, declared search mode and unresolved dependencies. A missing specification
leaves its mode unknown. An absent parent is reported; a corrupt included parent
rejects the file. All file-derived text is rendered as text, never HTML.

The client admits one file at a time, checks `Blob.size` against 16 MiB before
starting a Worker, and sends an immutable Blob handle. The Worker checks the
size again before reading, then calls `inspectBundleJson` in WASM. JavaScript
does not parse bundle framing. The input uses one bounded ArrayBuffer and one
wasm-bindgen slice copy (at most 32 MiB combined, excluding the original Blob,
module and bounded metadata). Rust borrows payloads from that slice. Only a
metadata summary returns to the page; payload bytes are never expanded into JSON.
Record/spec limits also bound the number of missing references. The single-use
Worker is terminated after success, failure or a 30-second deadline, releasing
its heap. Repeated opens do not retain prior input buffers or Workers.

Inspection does not create a Campaign, invoke a solver/checker, authenticate a
publisher or activate saved history. Verification and fresh-ID fork actions are
separate controls. Existing campaign controls use their own page and Worker.

## Explicit verification and forks

Choose a record and one of its snapshot/evidence references, then select
**Check evidence**. The closed dispatch table currently supports
`min-plus-matrix.snapshot.v1.sha256`: schema-one `ERGGSN01`, four-by-four
min-plus matrices and SHA-256 backend 1. It calls the independent
`ergodis-verify::min_plus_transition::verify_snapshot` with a 4096-leaf limit.
Unknown formats remain inspectable but unsupported. Missing selected bytes
require including that content; a corrupt included blob rejects inspection,
while internally invalid, correctly content-hashed evidence fails verification.

Success establishes composition of the supplied leaf summaries and the
committed snapshot root under the checker's bounded arithmetic. It does not
establish a source interpretation, domain optimum, relationship to the record's
sequence/source, complete run history or publisher authentication. Results are
displayed against the exact selected record and evidence identity. Changing
selection clears the displayed report. A stored report/reference is never
accepted as a current verification capability. Domain source checks remain in
separately admitted adapters; no bundle can load executable code.

Choose an included specification and child search mode, then select
**Download new run**. The browser host uses its clock and crypto
randomness to issue UUIDv7. The portable operation rejects IDs already present
in any included record. It creates a sequence-zero child naming the exact parent
run, record and sequence, and preserves all original bundle entries. Changing
the mode creates a distinct specification identity. The child carries the
parent's source reference but no inherited snapshot or evidence. It does not
assert that the source is compatible with the chosen specification. The parent
view and original file stay unchanged; the output is a new downloaded bundle.

Missing sources/packages remain explicit diagnostics, and a missing chosen
specification prevents a fork. Forking is history creation, not execution or
resumption. This page offers neither. Fork output exceeding
the existing bundle byte/entry limits is rejected without modifying the parent.
Repository-wide run-ID collisions and publication ownership belong to the
repository contract; local UUID validation does not establish ownership.

Each explicit action rereads the bounded selected Blob in a new disposable
Worker. The page retains only that selected immutable Blob and display data.
Forking additionally allocates the bounded Rust output frame and wasm-bindgen
output copy, each at most 16 MiB, then transfers the result buffer to the page
without another message copy. This adds at most 32 MiB of frame copies to the
inspection input-copy bound, excluding Blob backing, module and bounded metadata.
Download URLs are revoked. Verification never calls the solver, and neither
action changes solver/update hot records.

The [portable repository contract](run-repository.md) defines the next storage
boundary: immutable publication, head CAS, writer fencing, attempts, accounting
and coherent analytical snapshots. Its current reference implementation is
in memory; bundle inspection and fork downloads require no repository instance.
