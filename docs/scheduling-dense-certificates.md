# Dense resource-choice scheduling certificates

The scheduling adapters in `scheduler_dense` use the standard
[dense envelope](dense-certificate-envelope.md), writer, reader and immutable
registration interface. These payloads describe producer claims. Decoding
never establishes feasibility, a bound or optimality. Checking uses the
original externally expected source and the existing scheduler checkers.
There is no JSON or floating-point field in either payload.

## Root format and source

`resource-choice-root.le.v1` carries every field of `CertifiedSchedule`:
original assignment, exact dual numerators, root bound, certification flag
and search-node count. The assignment length supplies the repaired count.
A false certification flag means that this root witness does not prove the
reported optimum. It must not be presented as a verified optimality result.

`root_source_identity` computes BLAKE3 over this concatenation, without text,
terminators or padding. All integer words are u32 little-endian:

1. ASCII `resource-choice-root-v1`.
2. Resource count, then demand count.
3. Capacities in original resource order.
4. For each original demand: its option count, then every option's loads in
   original option and resource order.

This new binding names the source scheduling problem, with no extra query:
the objective is always the maximum number of selected distinct demands.
Tuning iterations, result values and certificates are not source inputs.
Prepare and retain the digest once with the input. Root source admission
limits remain 64 resources and 4,096 demands, with nonempty option families
and exactly one load per resource. Option counts must fit u32. This binding
does not rename an existing source identity or replace a provider selector.

The root payload is exactly 32 + 8A + 8R bytes:

| Offset | Width | Value |
|---|---|---|
| 0 | 4 | Payload version u32 = 1 |
| 4 | 4 | Assignment count A, u32, at most 4,096 |
| 8 | 4 | Multiplier count R, u32, at most 64 |
| 12 | 4 | Claimed root bound, u32 |
| 16 | 1 | Certified flag, u8 = 0 or 1 |
| 17 | 7 | Reserved zero bytes |
| 24 | 8 | Expanded search nodes, u64 |
| 32 | 8A | Assignment records: demand u32, option u32 |
| 32 + 8A | 8R | Dual numerator for each original resource, i64 |

Assignment demands are strictly increasing. The bound is at least A, and the
flag is 1 exactly when it equals A. Numerators are nonnegative and their sum
does not exceed `MAX_DUAL_MULTIPLIER_SUM`; their denominator is the existing
`DUAL_DENOMINATOR` (4,096). These are structural checks, not source replay.
The independent `scheduler_bound::verify_certificate` checks original option
membership, capacities and exact primal/dual closure. Nonclosing roots remain
uncertified even when the solver's exact search found an optimum.

Use `RootPayload::new(retained_source_identity, &result)` with `write_dense`
or `SliceSink::finish`. Encoding borrows the completed result and happens
after search. The encoded-length calculation checks counts, assignment order and price
ranges before the header is written. It does not serialize or reconstruct
the proof. Independent checking remains separate.

The common reader's payload JSON is the existing scheduling result projection
`answer`, `work`, `root_bound`, `certified`, `assignment`, `multipliers`.
`work` (u64) and multiplier numerators (i64) are exact decimal strings;
assignment indices, answer and root bound remain JSON numbers. Driver timing,
row labels, memory samples and independently checked verdicts are surrounding
run metadata, not certificate fields. The envelope supplies format, source
identity and inspection authority `none`.

Shared native and actual WASM tests cover golden payload bytes, exact field
projection, actual
closing and nonclosing solves, empty sources, malformed counts/status,
truncation and corrupt source, prices and assignments. The existing timed
root driver has no browser binding; adding a browser producer or migrating
its clock is separate from defining this format.

## Partition format and source

`resource-choice-partition.le.v1` carries the complete original assignment
and, for a completed proof, every `PartitionNode` and its eight exact prices.
The shared header uses the existing `PartitionSource::fingerprint()` unchanged:
BLAKE3 of ASCII `resource-choice-partition-v1`, u32 resource/demand counts,
capacities, and each demand's option count and loads, in the same ordered
little-endian concatenation described above. Its existing limits are 8
resources, 64 demands and 64 options per demand. The objective is unchanged.

The payload is exactly 24 + 8A + 96N bytes:

| Offset | Width | Value |
|---|---|---|
| 0 | 4 | Payload version u32 = 1 |
| 4 | 4 | Complete flag u32 = 0 or 1 |
| 8 | 4 | Assignment count A, u32, at most 64 |
| 12 | 4 | Emitted producer records E, u32 in 1..65,535 |
| 16 | 4 | Included proof records N, u32 |
| 20 | 4 | Reserved u32 = 0 |
| 24 | 8A | Original assignment: demand u32, option u32 |
| 24 + 8A | 96N | Parent-before-child records in producer order |

Each record is parent u32, demand u16, option u16, kind u8, side u8,
22 reserved zero bytes, then eight i64 price numerators. This describes
explicit wire fields, not a memory dump. Kind 1 is a branch, 2 a priced leaf,
3 an infeasible leaf. The root has parent u32::MAX and side 0. Every other
record names an earlier branch parent and side 1 (include) or 2 (exclude).
Each branch has exactly one child of each side; leaves have no children.
Prices are nonnegative with sum at most `MAX_DUAL_MULTIPLIER_SUM` per record.
Every field and price is retained, including fields unused for that kind.

A complete result has E = N > 0. `PartitionPayload::complete(&proof)` borrows
all fields without rebuilding the tree or modifying the presized producer.
An exhausted result has E > 0 and N = 0; it includes the supplied assignment
and diagnostic emitted count, with no partial proof. Use
`PartitionPayload::exhausted(&source, &assignment, emitted_count)` only after
`PartitionOutcome::Exhausted`. The producer's existing certificate accessor
exposes no certificate after exhaustion. A source, assignment or workspace
refusal is an error before a payload is available; it is not encoded as a
successful complete artifact. A writer failure returns no output receipt.

The JSON payload contains `complete`, `outcome`, `nodes`, `answer`, `records`
and the complete original `assignment`. `outcome` is exactly
`Complete` or `Exhausted`. Every record preserves `parent`, `side`, `kind`,
`demand`, `option` and `prices`, with prices as decimal strings. Source is in
the common header. Timing and independently checked verdicts remain external
run metadata; root-relaxation diagnostics can be carried as a separate root
artifact. The format does not replace any existing JSON interface.

The decoder checks framing, count limits, reserved bytes, price ranges,
parent order and complete child coverage. The existing
`scheduler_partition::verify_partition` then independently replays the
original source, assignment, exhaustive branches, price bounds and leaves.
Source option membership, capacities, inactive price coordinates and whether
a leaf bound actually closes remain that checker's responsibility. Neither
an exhausted result nor a decoded false proof grants optimality authority.
There is no browser producer binding for this route today.

## Validation

`cargo test --locked --test scheduling scheduling_dense::` runs nine named native cases.
`nix develop path:./nix#wasm -c python3 scripts/check-certificate-codec-wasm.py`
builds the default-feature core and common codec for wasm32-unknown-unknown
and runs those same cases plus the common codec cases in Node WebAssembly.
Frozen scheduling trees retain every record and price through JSON projection
and independent replay; corruption controls exercise source identity, counts,
prices, assignments, reserved bytes and tree links. Tests perform no timing
comparison and do not move any existing driver boundary.

## Output failure and projection mapping

Scheduling adapters validate all their write-side structural conditions in
`encoded_len`, before the common writer emits a header. This adds one read
pass over the retained result. I/O or flush failures can still leave partial
bytes; discard the sink contents on any error and publish only a successful
receipt. Preflight validation is separate from independent source checking.

The example JSON's `partition_nodes` maps to payload `nodes`, and
`partition_outcome` maps to `outcome`. The tools adapter already uses `nodes`
and `outcome`; its optional debug form `Some(Complete)` or `Some(Exhausted)`
maps to `Complete` or `Exhausted`. The projection uses decimal strings for
i64 prices and u64 work counts where example JSON uses JSON numbers. The
converter must preserve these field mappings and exact integer values.
