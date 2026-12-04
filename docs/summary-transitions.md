# Independent summary-transition verification

`ergodis-verify::min_plus_transition` checks the fixed four-by-four min-plus
summary format with SHA-256 backend 1. It has no optimizer dependency and
implements composition and authenticated tree replay itself.

Costs use the existing bounded arithmetic: `u32::MAX` denotes absence, and
finite sums saturate to that sentinel. This is not an unbounded-integer
min-plus guarantee.

Load a complete snapshot through `verify_snapshot(bytes, max_leaves)`, then
construct a `TransitionVerifier` from that validated snapshot. A delta must
name the current artifact, root, sequence and real leaf; its old leaf and every
sibling summary/digest must match the retained authenticated state. Only after
all checks pass does the verifier replace the leaf and its path to the root.
Rejected or replayed deltas leave the verifier unchanged.

Adapters can compare `VerifiedSnapshot::leaf_costs` with their source lowering
for every real leaf, then use `verify_delta_for_leaf` to require the leaf and
new costs admitted by an event. The checker owns decoding and checks this
replacement before committing anything. An adapter should finish its fallible
domain checks first, invoke this method, and then commit its prepared source
replacement through an infallible assignment. No full-tree clone per update
is needed. The original `verify_delta` remains a summary-only operation.

Equal summaries can come from different source models or events. These APIs
establish consistency with the caller's interpretation, not unique source or
event identity. Persisted provenance and event identity need their own binding.

The checker accepts schema-one `ERGGSN01` snapshots and `ERGGDL01` deltas for
`min-plus-matrix`. Other algebras and hash backends are not accepted by this wire reader.
Exact lengths, identity padding, checked shape arithmetic and sequence
overflow are enforced. Snapshot admission takes a caller-specified leaf bound
before allocating storage. The internal 64-byte summary layout is asserted on
native and WASM targets; serialized fields are explicitly little-endian.

## What the claim covers

A successful check establishes composition of the supplied initial summaries
and subsequent authenticated summary replacements. It does not establish that
a domain event produced the new leaf, that an initial leaf correctly lowers
the source model, or that a root cost proves domain optimality. Those are
separate evidence obligations. Loading a snapshot also does not establish its
publisher's identity or authority.

The verifier retains both node summaries and digests: memory is linear in the
padded tree size, with logarithmic transition work. Constructing it from a
snapshot clones that retained state. It does not rerun a domain solver.

This storage has a correctness purpose. A composed value can mask a changed
sibling summary, so reconstructing an old root alone does not authenticate
that summary against an opaque sibling digest. The checker compares each
sibling against the previously verified tree. Its proof format therefore
requires this retained state to authenticate the sibling summaries.

Verifier implementation identity includes this module. A changed checker
identity requires fresh verification under the admission contract; old receipts
are not silently upgraded.

## Scalar weights and recursive composition

`weight::TransitionWeight` declares canonical encoded width, stability class,
comparison minus, idempotence, product commutativity and carrier exactness.
The admitted implementations are bounded nonnegative min-plus and Boolean
reachability. Both scalar carriers are uniformly 0-stable: `one + u = one`.
The trait is sealed so untrusted certificates cannot supply algebra laws.
An additional algebra requires implementation and validation in the verifier.
For min-plus, `v.minus(u)` is v when v < u and infinity otherwise. This is
an improvement delta; cost increases and deletions cannot use it alone.
The matrix algebra is not declared 0-stable: adding an off-diagonal edge to
the identity changes the matrix. Recursive matrices lower to scalar equations.

The tree reader now propagates comparison deltas for pointwise improvements,
merging each new contribution into the authenticated parent. Mixed changes
and increases recompute the affected path. Every update, including a no-op,
still checks every sibling, root and sequence. Wire bytes and layouts retain
their existing meanings.

`composition_graph::verify` checks a supplied graph of scalar equations
`x[i] = input[i] + sum(x[left] * x[right])`. Each `ProductRule` contributes one
ordered product. Constant leaves and base facts occupy the input vector;
derived slots usually start at zero. The same checker handles DAGs and cycles
by replaying the least solution from zero, then comparing every claimed value.
A fixed-point equality alone would wrongly accept self-supporting cycles.

Semi-naive replay propagates `delta_left * old_right +
(old_left + delta_left) * delta_right`, followed by comparison minus against
the held output. This includes the cross term when both factors change.
The caller bounds variables, rules and replay rounds; exhausting a bound is
a refusal, never a verified approximation. A round scans the admitted rules;
the bound counts rule-scanning rounds, and the final check that the delta is
empty is free. `VerifiedGraph::rounds` reports the scans the accepted replay
performed, which is the least bound that replay would have been accepted at:
one fewer leaves a nonzero delta. That count equals the producer's own round
count for the same instance, since the producer's last sweep is the one that
changes nothing and the checker's last scan is the one that empties the delta.
Storage is allocated before the iterative loop. No runtime scheduling or
performance claim follows from this cold checker.

`VerifiedGraph::replace_input` checks the held sequence and old input, and
compares the full proposed result before committing. Improvements reuse the
least solution; retractions replay from zero to remove unsupported cyclic
values. Failed checks preserve graph, inputs, summaries and sequence.
The held graph is immutable and owned by the checker. This API supplies typed
in-memory verification only; a graph wire format, portable ABI, runtime
executor, source-lowering proof and publisher authentication remain separate.
Implementation identity includes the scalar and graph checker sources.
