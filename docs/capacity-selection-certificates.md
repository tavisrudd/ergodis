# Capacity selection certificates

`capacity-selection.le.v1` carries the answer to one weighted selection query
and the suffix bounds that prove it, inside the
[common dense envelope](dense-certificate-envelope.md). A score surface built
with `ScoreRetention::Certificate` emits it through `selection_dense::Payload`;
`selection_dense::from_bytes` decodes it and `selection_dense::DECODERS`
registers its inspection projection. Decoding grants no authority:
`ergodis_verify::capacity_selection::check` decides what a certificate proves,
against an independently validated `Instance`.

## Problem

Each of n families offers options, each with a load and a score vector of k
components, 1 to 4. A selection takes at most one option per family. Within a
budget, the answer maximizes the extended value (the score components, then
the negated load) in lexicographic order. The witness is the smallest choice
vector among optimal selections, where choosing no option ranks below
option 0.

## Source identity

SHA-256 over the following bytes, every integer little-endian, without
padding: ASCII `capacity-selection-source-v1`, u32 k, u32 n, then for each
family its u32 option count followed by each option's u32 load and k i64
scores, then the u32 budget. `Instance::source_identity` is its only
implementation.

## Payload layout

| Offset       | Width      | Field                                                   |
|--------------|------------|---------------------------------------------------------|
| 0            | 4          | Payload version, u32 = 1                                |
| 4            | 4          | Priority count k, u32, 1 to 4                           |
| 8            | 4          | Family count n, u32, at most 65,535                     |
| 12           | 4          | Budget c, u32                                           |
| 16           | 4          | Divisor g, u32, at least 1                              |
| 20           | 4          | Top capacity τ, u32, at most floor(c / g)               |
| 24           | 8          | Claimed load, u64                                       |
| 32           | 4          | Total breakpoint count P, u32                           |
| 36           | 4          | Reserved, u32 = 0                                       |
| 40           | 8k         | Claimed score, k i64                                    |
| 40 + 8k      | 4n         | Witness: option index within the family, or u32::MAX    |
| 40 + 8k + 4n | 4(n + 1)   | Breakpoint count of each layer j = 0..n, u32            |
| then         | P(12 + 8k) | Breakpoints in layer order: u32 t, then k + 1 i64 values |

The payload is exactly 44 + 8k + 8n + P(12 + 8k) bytes and at most
`selection_dense::MAX_BYTES` (256 MiB). Layer j bounds the best extended value
of families j to n - 1 within t units of g. Its breakpoints are the capacities
0..τ at which the bound changes, starting at 0; past its last breakpoint a
layer keeps that value, including past τ.

## Decoding and checking

The decoder refuses a payload above `MAX_BYTES` before reading, a wrong
version or reserved word, k or n out of range, layer counts that do not sum to
P, and any length mismatch, and claims every array's records before
allocating it. Its structural checks are a convenience: `check` repeats every
check it relies on, because `Certificate` has public fields.

`check` accepts when the layers are strictly increasing breakpoint lists, the
identity matches the instance and budget, g divides every load at most c, the
last layer is at least zero, every layer covers the next layer alone and with
each option of its family, the witness attains layer 0 at floor(c / g) with
the claimed score and load, and no lower-ranked choice reaches the witness's
remaining value. Bounds need not be exact: a raised slack bound or another
common divisor still proves the same claim. Checking allocates nothing and
visits at most 256 choices times the breakpoints of two adjacent layers per
layer.

`check` has two steps, which a caller with several budgets uses separately.
`check_bounds` tests everything except the answer and returns `CheckedBounds`,
which borrows the instance and the certificate. Its `check_answer` then tests
a score, load and witness at any budget b up to c: the witness must fit b,
attain layer 0 at floor(b / g) with the claimed score and load, and leave no
lower-ranked choice that reaches its remaining value. The layers hold at every
capacity up to floor(c / g), and g divides every load that fits b, so they
bound every selection within b. A budget above c is refused as `Binding`. The
certificate's identity names c, so the certificate alone claims an answer only
at c; `Checked::budget` reports the budget an answer was checked at. A bound
that is loose at floor(b / g) refuses the answer there, even when `check`
accepts the certificate at c.

`RowCheck` makes the same tests without a certificate: it takes the claims first and
then the layers one at a time, from the last to the first, and keeps a copy of
one layer. It accepts the claims that `check_bounds` and `check_answer` accept
from a certificate with these layers, g and τ. `finish` returns the accepted
claims only after exactly n + 1 accepted layers. The instance itself takes the
place of the source identity.

`ergodis select` checks all of its answers with one `RowCheck`, at the largest
budget requested. It builds the table a second time and gives the verifier each
layer as it is made, so it writes and keeps no certificate, and its tables may be
larger than those of a certificate file, which are limited to 256 MiB. An answer
accepted at one budget is reused, without another check, at each smaller requested
budget that its cost still
fits. That is proved by the accepted answer: the selections that fit the
smaller budget are a subset of those that fit the larger one, and the answer
is in that subset, so it is still the best and still the smallest choice
vector among the best. `certificate_checked` is true for both kinds of answer:
the checker accepted this selection, at this budget or at a larger requested
one from which this argument carries it down.

## Emission

`Payload::new(surface, instance, budget)` refuses a partly built surface
(`NotBuilt`), a surface prepared with witness retention (`Unsupported`), and a
budget above the prepared maximum or an instance of another shape (`Shape`),
before any byte is written. The instance must be the one the surface was
prepared from: only its shape is checked, and a certificate emitted against
another instance of the same shape carries that instance's identity and fails
checking. `SurfaceShape::certificate_bytes` is the largest
artifact the surface can emit; a `SliceSink` presized from it receives the
artifact without allocation. The bytes depend on the prepared maximum, which
fixes g and caps τ, so two surfaces prepared with different maxima can emit
different valid certificates for the same budget.

## Cost

Certificate retention keeps every layer's bounds, so it admits smaller
tables than witness retention: `ScoreSurface::new` refuses with
`WorkspaceLimit` when the retained layers or the largest possible payload
would exceed 256 MiB. In the
[weighted selection benchmark](../BENCHMARKS.md#weighted-selection-under-one-capacity-against-cbc-and-cp-sat),
tables of 1,000 families by 10,001 capacities with k = 1 emit certificates
of 131 to 151 MB, at 1.27 to 1.37 G instructions per budget on top of the
build. With certificate retention it refused the same tables with k = 2 or
4, the 1,000-family tables with 25,001 capacities and the 4,096-family table
with 5,001 capacities; witness retention answers all of them.

## Python reference

`python/recovery_algorithms/storage.py` solves the same problem without the
divisor, pruning or breakpoints: `capacity_selection_by_enumeration` tries
every choice vector in rank order, and `capacity_selection_surface` runs a
backward dynamic program in original load units with a forward traceback.
`python/generate_fixtures.py` requires the two to agree at every budget, then
writes the answers to `tests/fixtures/python_span_cases.json`.
`tests/python_parity.rs` compares each surface answer and each checked
certificate's claim with that fixture.
