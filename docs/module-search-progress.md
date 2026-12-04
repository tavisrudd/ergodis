# Bounded-search progress readout

This format lets a browser module report search progress after a bounded step.
It distinguishes an incumbent from a completed search and records why the step
stopped. See [module execution checkpoints](module-execution-checkpoints.md)
for the Worker execution model.

A provider may declare an advancing readout with `output_format:
"search-progress.le.v1"`, `output_stride: 64`, and `effect: "advance"`.
The shared module worker executes it with the existing 12-byte request:
readout selector, run ID and work budget, all little-endian `u32`.
Initialization, witness readout and query admission remain provider operations.

The fixed response uses little-endian fields:

| Offset | Type | Meaning |
|---:|---|---|
| 0 | u32 | Layout discriminator `2` |
| 4 | u32 | `0` yielded, `1` complete, `2` budget exhausted, `3` cancelled |
| 8 | u32 | Run ID |
| 12 | u32 | Verdict: `0` unknown, `1` witness found, `2` exhausted |
| 16 | u64 | Cumulative candidate checks |
| 24 | u64 | Completed roots |
| 32 | u64 | Total roots assigned to this execution |
| 40 | u64 | Reserved, zero |
| 48 | u32 | Shard index |
| 52 | u32 | Shard count |
| 56 | u32 | Search radius |
| 60 | u32 | Reserved, zero |

A complete response has a known verdict. An exhausted response covers every
assigned root. Root costs need not be equal; these counters are coverage, not a
time estimate. Witnesses require a separate source-bound readout and verification.
A checkpoint is progress evidence, not an independent exclusion certificate.

The worker selects the layout from the provider descriptor and rejects mixed
layout tags. It retains the existing bounded publication rate, early-sample ring
and immediate terminal delivery. The original `execution-checkpoint.le.v1`
layout remains unchanged; its objective fields are not reused as root counters.
