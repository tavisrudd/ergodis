# Dense SMT check certificates

`smt-check.le.v1` records one SMT-LIB `check-sat` answer with its model or
refutation. It uses the [common dense envelope](dense-certificate-envelope.md),
writer and reader; `smt_dense::DECODERS` supplies its registration. Decoded
data has inspection authority `none`: the existing SMT verifier checks a
decoded certificate against the check's verification condition.

## Source identity

`SmtScriptSource::new(script)` hashes the script bytes once with BLAKE3, when
the script is read. The identity of check `i`, counted from zero in script
order, is BLAKE3 of:

1. ASCII `smt-check-source-v1`, without terminator or padding.
2. The 32-byte script digest.
3. The check index as u64 little-endian.

The identity binds the script and the check's position, not the lowered
formula. A consumer that checks a refutation rebuilds the verification
condition by running the same script through `SmtSession` up to that check,
because refutation literals are numbered by that condition's clause encoding.

Use the version that wrote a file to check it. Another version can lower the
same script to another condition and refuse the file. In particular, the
conditions of version 0.2.0 kept the definitions of integers outside 64 bits
that `pop` had removed or that no assertion used. Later versions also give a
check with integers beyond 10^12 a helper term for 2^32 with its definition,
whether or not a literal needs it, and lower arithmetic beyond 64 bits exactly
instead of refusing it, so terms of such a script can be numbered differently.
Refutation files of version 0.2.0 for such scripts may no longer check; run the
script again to write new ones.

The model body holds 64-bit values only. A `sat` answer whose model has an
integer beyond 64 bits has no dense form and no file. The script runs on, and
`--dense-out` writes the files of the other checks; after the answers, the
command stops with the error `dense-wide-model`, which follows the script's own
error if it has one.

## Payload bytes

Every integer is fixed-width little-endian. There is no alignment, padding or
trailing data beyond what the tables below list.

| Offset | Width | Field |
|---|---|---|
| 0 | 4 | Payload version u32 = 1 |
| 4 | 4 | Answer u32: 0 unknown, 1 sat, 2 unsat, 3 refused |
| 8 | 4 | Body u32: 0 none, 1 model, 2 constant false, 3 refutation |
| 12 | 4 | Reserved u32 = 0 |
| 16 | 8 | Check index u64 |
| 24 | 16 | Solver counters, u32 each: decisions, difference-logic runs, simplex pivots, congruence steps |
| 40 | | Body |

A sat answer has a model body, an unsat answer a constant-false or refutation
body, and unknown and refused answers no body. Counters are zero for a check
refused before the solver answered.

A model body is a value count N u32, a reserved u32 = 0, then N i64 values,
one per term in the verification condition's term order. The payload length
is 48 + 8N bytes.

A constant-false body is empty: a top-level assertion is the constant false.

### Refutation body

A refutation from the Conflict-Driven Clause Learning modulo theories
(CDCL(T)) search starts with nine u32 counts and a reserved u32 = 0, then its
tables and pools in this order:

| Count | Record | Bytes | Contents |
|---|---|---|---|
| L | Lemma | 12 | Premise count, congruence step count and Farkas row count, u32 each |
| A | Premise atom | 24 | Kind u32, two term u32, entry count u32, bound i64 |
| C | Congruence step | 8 | Left and right term u32 |
| F | Farkas row | 32 | Bound i64, numerator i64, denominator u64, entry count u32, multiplier form u32 |
| S | Split | 24 | Kind u32, two term u32, entry count u32, value i64 |
| R | Clause length | 4 | Literal count u32 |
| E | Linear entry | 12 | Term u32, coefficient i64 |
| B | Multiplier limb | 8 | u64 |
| K | Literal | 4 | u32 |

The lemma table's columns sum to A, C and F; the clause lengths sum to K.
Each lemma takes the next premises, steps and rows in table order and is a
Farkas proof of `premises => false`. Splits are the integer splits whose
disjunctions were added as clauses, in order. Clauses are the learned
clauses in order, each a reverse unit propagation (RUP) consequence of the
input's clause form, the negated lemma premises, the splits and the clauses
before it. A literal is `2v` for Boolean variable `v` and `2v + 1` for its
negation. Variables number the atoms of the input's clause encoding, then
the split atoms in order, as `UnsatProof::CdclTheory` defines.

Premise atom kinds: 0 `lhs - rhs <= bound`; 1 a linear inequality with its
entry count and bound; 2 `lhs = rhs`; 3 `lhs != rhs`. Split kinds: 0 an
integer branch on a term at a floor; 1 a branch on a linear form with its
entry count and floor; 2 trichotomy of two terms; 3 a disequality split of
two terms. Fields a kind does not use are zero.

The entry pool holds the linear entries of the premise atoms, then of the
Farkas rows, then of the linear splits, each in table order. Its total is E.

A Farkas multiplier is exact and in lowest terms with a positive
denominator. Form 0 stores it in the numerator and denominator fields when
both fit 64 bits. Otherwise form 1 (positive) or 2 (negative) stores the
numerator and denominator limb counts in those fields, and the limb pool
holds the numerator magnitude and then the denominator, least significant
limb first, with a nonzero top limb, for each such row in row order. A wide
form is used only when the value has no 64-bit form. Its total is B.

The payload length is 80 + 12L + 24A + 8C + 32F + 24S + 4R + 12E + 8B + 4K
bytes. Each count is at most 2^32 - 1.

The encoder refuses proof shapes the CDCL(T) search does not produce, such as
a split on an explicit disjunction or a lemma proved other than by Farkas.

## Decoding and checking

`smt_dense::decode` reads one artifact with caller-selected limits and an
optional expected identity, and returns the answer, counters and the
certificate in the form the verifier takes. It refuses unknown codes,
nonzero reserved or unused fields, inconsistent counts, a body that does not
match the answer, non-canonical multipliers and trailing bytes. Every table
and pool length is claimed against the remaining bytes before allocation.

Decoding checks no mathematics. To verify an answer, compare the identity
with the one computed from the retained script, rebuild the check's
verification condition with `SmtSession`, and pass the decoded certificate to
`verify_result`. A decoded unknown or refused answer carries no claim.

The JSON projection through the common reader gives `index`, `answer`,
`stats` as an array, `model` as decimal strings and `refutation`: for a
refutation, only its nine counts as an array in table order; `direct_false`
for a constant-false body; otherwise null. The typed decoder is the full
form and returns the complete refutation.

## Output timing

`ergodis smt --dense-out DIR` writes `DIR/check-N.dense` for each check. It
refuses to start when `DIR` is not an existing directory.

Each artifact is buffered whole in memory. Before its clock starts, the
reused buffer reserves the artifact's length from `artifact_bytes`; this
reserves address space only. The clock covers building the payload,
encoding through the common writer, including the first touch of any buffer
pages not written before, and the flush into memory. It stops when the bytes
are flushed into the buffer; the file write follows the clock and is
excluded. The `--check-time` line reports the clocks' total as `emit_ns`,
beside `solve_ns`, and the dense boundary of a run is `solve_ns + emit_ns`.
Peak memory includes the buffer, which is as large as the largest artifact
of the run.

## Validation

`cargo test --locked --test formats smt_dense` round-trips the certificates
of real checks (models, Farkas lemmas with congruence steps, integer, linear
and trichotomy splits, constant false, unknown and refused checks) and
checks that each decoded certificate equals the in-memory one and gets the
same verdict from the verifier. Synthetic certificates cover every atom and
split kind and multipliers wider than 64 bits of either sign, and a
refutation of tens of kilobytes whose records cross the encoder's staging
boundaries. Further cases cover golden model and refutation bytes written
from this page, hostile counts, sums and multiplier forms with their exact
errors, corrupt and non-canonical payloads, a wrong source identity, zero
allocations for warm encoding up to the stop marker, and the command line's
files, which match an in-process encoding byte for byte, `emit_ns` and
refusal of a missing directory.
