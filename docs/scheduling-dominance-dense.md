# Dense scheduling dominance traces

`scheduling-dominance.le.v1` is an inspection adapter for the existing
sparse scheduler result and complete recorded dominance trace. It uses the
common envelope, PayloadWriter and DenseReader, without modifying a search
loop or replacing the existing replay checker.

## Source binding and layout

The envelope source identity is SHA-256 over ASCII
`scheduling-dominance-source-v1` (no terminator), the raw existing 32-byte
ordered-family source digest, capacity count u32 and each original capacity u32,
little-endian. The ordered-family digest covers the original ordered families,
options and load coordinates, including empty families. Source preparation
retains this identity once. The existing ordered-family digest function is shared
without changing its input, bytes or legacy API.

The payload retains mode: legacy 0, exact 1 or clamped suffix 2. Mode is an
execution/proof relation choice, not a different mathematical source.
An optional layout retains its original capacities. Each lane has the minimum
value bits required for capacity plus one guard bit; lanes are packed in
coordinate order from the low bit. This determines shifts, lane limits and
guards exactly, without Rust memory layout or caller-supplied decoder data.
A present layout must fit 64 packed bits and match the original capacities.
Present-layout capacities are at most i32::MAX, keeping the existing replay
API's u32 lane-limit carrier representable. A source without such a layout
can still be inspected when it has no recorded trace.

## Canonical payload

All integers are fixed-width little-endian.

| Offset | Width | Field |
|---|---|---|
| 0 | 4 | Payload version u32 = 1 |
| 4 | 4 | Mode u32 |
| 8 | 4 | Original family count J, u32 |
| 12 | 4 | Resource dimensions D, u32 |
| 16 | 4 | Assignment count A, u32 |
| 20 | 4 | Unmatched demand count U, u32 |
| 24 | 4 | Dominance witness count W, u32 |
| 28 | 4 | Layer-start count L, u32 |
| 32 | 4 | Layout-present u32, zero or one |
| 36 | 4 | Reserved u32 = 0 |
| 40 | 4 | Peak frontier states u32 |
| 44 | 4 | Reserved u32 = 0 |
| 48 | 32 | Raw ordered-family source digest |
| 80 | 8 | Transitions examined u64 |
| 88 | 8 | Pruned states u64 |
| 96 | 8 | Comparisons u64 |
| 104 | 8 | Comparison-budget exhaustion count u64 |
| 112 | 8 | Witness-capacity exhaustion count u64 |
| 120 | 4D | Original capacities, u32 values |

The prefix is followed in order by layout capacities (D u32 values only if
present), D total loads u64, A assignment records (original demand u32 then
D loads u32), U unmatched demand IDs u32, L layer starts u32 and W dominance
records. Each dominance record is exactly 32 bytes: packed dominator u64,
packed pruned u64, dominator index u32, pruned index u32, dominator repair
count u32 and pruned repair count u32.

Exact length is 120 + 12D + layout_present(4D) + A(4 + 4D) + 4U + 4L + 32W.
Dimensions are in 1..64; families and layer starts are bounded by 4,096,
witnesses by 4,194,304. Counts are bounded by remaining bytes and common
record limits before allocation. Assignments and unmatched demands partition
the original demand IDs without duplicates; their counts sum to J. Totals
equal assignment loads. Pruned-state count equals W. Layer starts begin at
zero when present, are nondecreasing and at most W. No trace/layer boundaries
are permitted without a layout; legacy mode has no layout. No recorded
witness is dropped when a limit is reached: encoding refuses instead. It also
refuses a result with count-bound deletions, and an answer of the depth-first
search, because the format has no place for what proves them.

## Projection and source replay

JSON preserves mode, capacities, scheduled count, complete/all-demands-served
flag, complete original assignment, unmatched demands, total loads, work and
peak state counts, layout capacities/lane limits, layer starts, every counter
and every packed witness field. Packed u64 values and counters are decimal
strings; narrow IDs remain exact JSON numbers.

`replay_original` reconstructs the source binding from externally supplied
original families/capacities, checks every assignment against its original
family, re-adds capacity loads and runs the existing independent local
comparison replay against the retained layout and every witness. Source
mismatch, a false original option or a false local comparison fails.
This preserves the existing checker's scope: it does not establish global
optimality or prove packed-state reachability. Inspection and decoding grant
no authority. Existing readouts and source/certificate identities stay intact.

Native/WASM shared tests exercise legacy, exact and clamped modes with real
nonempty traces, compare every emitted witness field, replay original-source
controls, and refuse malformed framing. Well-framed false comparisons remain
inspectable but fail replay. Timed producers retain the entire trace through dense output and flush.

`decode_payload(bytes, limits)` returns an owned DominancePayload through
the shared DenseReader and the JSON decoder's same structural parser.
`replay_bytes(bytes, original_capacities, original_families, limits)` computes
the expected source identity, compares it with the artifact and replays every
decoded assignment and local comparison. No producer-side object or JSON is
required. Self-consistent changed capacities and well-framed false witnesses
are rejected against the expected original source.
