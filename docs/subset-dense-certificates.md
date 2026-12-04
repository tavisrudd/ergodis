# Dense subset witness results

`subset-witness.le.v1` uses the [common dense envelope](dense-certificate-envelope.md),
writer and reader. `subset_dense::DECODERS` supplies its explicit registration.
The payload distinguishes exact counting from feasibility and preserves a
completed negative answer separately from an operation that refused to answer.
Decoded data always has inspection authority `none`.

## Source and mathematical request

`SubsetSource::new(weights, target, query)` binds the original ordered i64
weights, i64 target and requested readout. The source identity is BLAKE3 of:

1. ASCII `subset-witness-source-v1`, without terminator or padding.
2. Query u32 (0 count, 1 feasibility), then item count u32, little-endian.
3. Target i64 little-endian, then each original weight i64 little-endian.

Prepare this identity once with input reading. No sorting, deduplication or
index remapping occurs. Duplicate-valued items remain distinct positions.
The query is mathematical: choosing bitmap or half-sums, or using a counting
kernel to answer feasibility, does not change a feasibility source identity.
Workspace bounds and tuning are execution choices, not mathematical inputs.
This is a new binding; no existing source identity or certificate is renamed.

Source identity preparation is not solver admission. It can retain a refused
input, such as an empty array or unsorted counting input. Complete results
require 1..4,096 items, matching existing solver limits. Both existing solvers
refuse an empty input; this format does not invent a successful empty-input
case. A positive result can have an empty selected subset when target is zero.

Counting retains every `BoundedSubsetSumCertificate` field: target, exact u64
subset count and original-index witness words. Equal-valued items are counted
as distinct selectable positions. The existing counting plan requires sorted
input and never silently sorts it. Feasibility retains the Boolean and witness
from `SubsetSumFeasibilityPlan::solve_into`, or the Boolean projection of a
counting result. It does not report an invented exact count of one.

## Payload bytes

Every integer is fixed-width little-endian. Length is exactly 40 + 8W bytes.

| Offset | Width | Field |
|---|---|---|
| 0 | 4 | Payload version u32 = 1 |
| 4 | 4 | Query u32: 0 count, 1 feasibility |
| 8 | 4 | Status u32: 0 completed negative, 1 completed positive, 2 refused |
| 12 | 4 | Original item count, u32 |
| 16 | 8 | Original target, i64 |
| 24 | 8 | Exact subset count, u64, only for completed count requests |
| 32 | 4 | Witness word count W, u32 |
| 36 | 4 | Refusal code u32, zero for completed results |
| 40 | 8W | Original-index witness words, u64 each |

For completed results W is ceil(item_count / 64). Bit i modulo 64 of word
floor(i / 64) selects original item i. Unused high bits of the last word are
zero. A negative result has all witness words zero. A completed count result
has status 1 exactly when its count is nonzero. Feasibility's count field is
always zero and is not interpreted as an exact count. A positive target-zero
result may have all witness words zero: status disambiguates this from a
negative answer.

A refused result has count = 0, W = 0 and exactly one nonzero refusal code.
Its item count can exceed the completed-result limit, without allocating a
witness. Codes preserve existing `BoundedSubsetSumError` causes:

| Code | Cause |
|---|---|
| 1 | InvalidBounds |
| 2 | InvalidWeights |
| 3 | SumRange |
| 4 | WorkLimit |
| 5 | WorkspaceShape |
| 6 | WitnessShape |
| 7 | CountOverflow |
| 8 | SnapshotVersion |
| 9 | InvalidCertificate |
| 10 | ItemLimit |
| 11 | WidthLimit |
| 12 | ReachabilityLimit |
| 13 | TransitionLimit |
| 14 | WindowLimit |
| 15 | StorageLimit |

Unknown query/status/refusal codes, inconsistent counts, wrong witness length,
nonzero unused bits and negative results with selected items refuse decoding.
The common reader applies input, record, nesting and JSON-output limits and
exact framing. Each witness word is a record for limit accounting; counts are
checked before iteration. Structural validation precedes header writing.
I/O or flush failure can leave partial bytes: discard the sink on error and
publish only after the common writer returns its completed output receipt.
A receipt for a refused result completes transport, not a successful solve.

## JSON projection and checking

The payload object has `query` (`count` or `feasibility`), `status` (`complete`
or `refused`), `item_count`, `target`, `feasible`, `subset_count`, `refusal`
and `witness_words`. Target, exact count and witness words use decimal strings;
item count remains a JSON number. `subset_count` is null for feasibility or
refusal. `feasible` is null for refusal. `refusal` is null for completed results
and otherwise the existing typed error's display message. Refusals have an
empty witness array, rather than an all-zero successful witness.

The counting certificate JSON's target/count/mask numbers project to exact
decimal strings without losing any field or integer. The example driver's
`answer` 0/1 maps to Boolean `feasible`; `status: declined`, `answer: null`
and `detail` map to a refused payload, null `feasible` and `refusal`. The
generic solve record can retain its unused default numeric answer on refusal;
status takes precedence over that value.
The example's count-based route advertises feasibility, so that caller uses
the feasibility adapter even though its kernel computed a count. Explicit
count callers use the counting adapter. Target, item count and the full mask
are retained even where an older diagnostic record omitted them. Driver work
counters, timings, labels and selected representation remain run metadata.
Existing JSON interfaces and provider selectors remain unchanged.

Decoding checks no subset sum. Before independent replay, compare query,
target and item count with the externally expected original request, and
compare the envelope identity with its retained digest. For an exact count,
`BoundedSubsetSumPlan::verify_certificate` re-evaluates the count and checks
the witness against that original source. For positive feasibility,
`SubsetSumFeasibilityPlan::verify_witness` checks the selected original weights.
A false feasibility result has no standalone UNSAT certificate: its zero mask
proves nothing. It remains a producer claim unless independently re-evaluated.
A zero count likewise gains no authority from framing; the existing count
checker recomputes it. Refusal is neither UNSAT nor an optimality claim.

## Validation and consumers

Native timed consumers are the existing `negative_control_tier` example's
count-based and feasibility paths (`solve`, `solve-file`, `solve-file-warm`
and bitmap/halves/feasibility methods). The reusable counting certificate
also serves bounded theorem-template callers. These routes have no browser
producer binding today. The new adapters borrow existing results and do not
change any solver, checker or timed driver.

`cargo test --locked --test scheduling subset_dense::` checks golden bytes, exact numeric
projection, duplicate/signed original positions, both feasibility methods,
empty selected subsets, negative results and typed refusals, including actual
count overflow and work limits. It replays the fixture's frozen 40-item
witness words against the original input, then asserts that a fresh solve
returns those same words. Corruption and resource-limit controls cover masks,
counts, source bindings and false but well-framed witnesses/counts. The common
`scripts/check-certificate-codec-wasm.py` runs these same case groups in actual
Node WASM alongside the scheduling and common codec cases. Run it with
`nix develop path:./nix#wasm -c python3 scripts/check-certificate-codec-wasm.py`
to supply the wasm32 target, Node and required `wasm-ld` linker.

The example's cold serde record type is shared with the round-trip test,
which serializes its own output for positive, negative and declined cases
before passing the mapped result through the common codec. Additional golden
payloads cover feasibility and refusal. Direct corruption controls reject
refusals with count or witness data, unknown refusal codes and feasibility
readouts containing a nonzero exact count.
