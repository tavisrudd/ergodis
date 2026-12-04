# Native certificate output clocks

Current scheduling and subset driver records name `dense-output-v1` and the
format at which their operation finishes. A reused byte buffer receives one
complete canonical artifact per repeated solve through the common writer and
`Write::flush`. The final buffer passes to the common reader after completion.
Instance/workspace construction, solving, witness extraction, certificate
construction and output remain paid. Original source fingerprints precede
the operation. The partition route reports its compiled-source preparation
separately; producer workspaces and certificate construction remain paid.

| Route | Result format |
|---|---|
| Root certificate | `resource-choice-root.le.v1` |
| Complete or exhausted partition | `resource-choice-root.le.v1` followed by `resource-choice-partition.le.v1` |
| Subset feasibility or typed refusal | `subset-witness.le.v1` |
| Sparse scheduling and full dominance trace | `scheduling-dominance.le.v1` |

The partition route emits both existing artifacts because its record also
retains the root result and multipliers. Each artifact has its own common
header and source binding. `artifact_bytes` gives the two frame lengths;
`result_formats` names their order. Completion follows the second flush.
The common reader converts each bounded frame separately, preserving the
complete answer and both proof claims without a new payload layout.

Independent witness checking has its own stage. JSON construction and
encoding, output hashing, process memory inspection and final text presentation
follow dense output completion. A failed write or flush has no successful
completion marker. Refused source preparation has no successful dense-output
clock. Existing historical records keep their recorded boundaries and values.

## Compact control answers

Current CP-SAT and Z3 ports name `compact-output-v1` and
`subset-schedule-answer.le.v1`. Their elapsed clock includes model/solver
construction, solving, original-index witness extraction and compact byte-buffer
output and flush. Numeric bound extraction remains paid. Served-demand
objectives are bounded integers; exactness compares their integer bounds
without rendering solver expressions. Decision audits retain typed records;
their JSON and solver-statistics text are built after output. Independent
witness checking and final text encoding also follow completion.

This control format uses its own compact representation. It carries producer
claims and grants no checking authority. Its original source is supplied by
the caller. Every integer is little-endian:

| Offset | Width | Field |
|---|---|---|
| 0 | 4 | Version u32 = 1 |
| 4 | 4 | Kind u32: subset 0, scheduling 1 |
| 8 | 4 | Flags u32: exact 1, answer present 2, unknown 4 |
| 12 | 4 | Answer i32, zero when absent |
| 16 | 4 | Objective lower bound i32 |
| 20 | 4 | Objective upper bound i32 |
| 24 | 4 | Assignment count A, u32, at most 4,194,304 |
| 28 | 4 | Decision count D, u32, at most 32 |
| 32 | 8A | Original demand/item i32 and option i32 per assignment |
| after assignment | 8D | Decision target i32 and status u32: unsat 0, sat 1, unknown 2 |

Subset assignments use option -1. Scheduling assignments use original demand
and option indices. Python controls floor a finite fractional upper bound for
the integer objective; an unavailable upper bound falls back to the source
cardinality bound. Statistics, diagnostic reasons and clock samples are
presentation metadata. There are no omitted assignment or decision records,
and no trailing bytes. The C++ and Python implementations share literal-byte
tests, plus failed write/flush controls with synthetic stop markers.
