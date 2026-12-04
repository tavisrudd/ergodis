# Finite source-lowering squares

Use this checker to establish that a summary preserves every transition in a
finite model. For example, a summary that groups several source states must
still predict the summary reached after each possible event.

`ergodis_verify::finite_lowering` checks the equation
`G(F(source, event)) = H(G(source), event)` over a supplied total finite model.
`F` is a source transition table, `G` lowers source IDs to summary IDs, and `H`
is the candidate summary transition table. The caller supplies the model;
the certificate cannot replace it.

Admission checks every index, exact table coverage, nonempty domains and
surjectivity of G. Bounds are 65,536 sources, 65,536 summaries, 256 events and
1,048,576 cells in either transition table. Summary/event cells are row-major.
The model digest binds dimensions, G and F with fixed little-endian encoding;
the certificate digest additionally binds H. The verifier source identity
includes this checker.

Successful verification mints an opaque `CheckedSquare` with the two digests and
the number of source/event cells checked. It proves the complete finite table
square. Establishing that these tables represent a source language, correct leaf
semantics, or every member of a larger family remains the adapter's obligation.
The result does not change the authority of other summary-transition formats.

`ergodis::finite_lowering::synthesize` performs counterexample-guided synthesis
over all deterministic H tables on the admitted summary domain. Starting with
an all-zero candidate, a failed square fixes one summary/event cell. If another
source in that same lowering fiber demands a different answer, synthesis returns
an independently checked `Obstruction` naming both sources and the event.
No deterministic H can satisfy that model. Otherwise, exhaustive verification
accepts the completed table. Surjectivity makes a successful H unique.

At most one refinement per summary/event cell precedes success or obstruction.
The reference synthesizer rescans the model to find each counterexample, so its
worst-case work is the product of source/event and summary/event cell counts.
This is cold finite admission and synthesis, not a hot solver or a timing claim.
Callers should select a small explicit model appropriate to their admission budget.

Tests exhaust all 4,374 total models with three source states, two events and
two surjectively used summaries. For each model, an independent enumeration of
all 16 candidate H tables confirms success/uniqueness or impossibility. Every
cell of each synthesized table is mutated and rejected, and each obstruction
is independently checked. Malformed and unbound claims are also rejected.

The mathematical reason is preservation of lowering fibers: whenever G(x)=G(y),
the same event must give G(F(x,e))=G(F(y,e)). Under surjectivity this condition is
both necessary and sufficient. A commuting one-step square preserves every
finite event trace by induction; it does not imply preservation of observations
that G was never specified to retain.
