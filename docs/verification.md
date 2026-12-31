# Independent verification and its trust boundary

`select`, `reachable`, `least-costs`, `sat` and `smt` prove their answers: a checker that
uses none of the search code must accept a certificate before you see the answer. The
table says what each command checks. The Python and npm functions of the same names check
the same things.

| Command | Checked before you see the answer | Checker | What you still trust |
| :--- | :--- | :--- | :--- |
| `select` | The choice fits the budget, and no other choice is better | `capacity_selection` in `ergodis-verify` | The reading of your document |
| `reachable`, `least-costs` | Each fact follows from the rules, none is missing, and each cost is the least | `grounded` in `ergodis-verify`, or `unlisted` for larger programs | The translation of your rules and labels into the numeric `program`, which is part of the answer, and of the checked values back into facts. The checker shares the reading of `program` with the solver, and for smaller programs also the code that expands its rules |
| `smt` | `sat`: the values satisfy every assertion, as the solver read it. `unsat`: a refutation shows that no values do. `unknown` claims nothing | `verify_result` in `ergodis-ufidl` | The reading of the script, and the [code that the checker shares with the solver](refinement-checking.md#certificates-and-how-they-are-checked) |
| `sat` | `s SATISFIABLE`: the model makes every clause true. `s UNSATISFIABLE`: the cited clauses give parity constraints that contradict each other, or more clauses compete than there are choices for them. `s UNKNOWN` claims nothing | `verify_parity` or `pigeonhole::verify` in `ergodis` | The reading of the formula, which the checker shares with the solver, and the printing of the model. With `--proof`, [another project's verified checker](sat-proofs.md) can confirm the answer instead, but not the printed model |
| `assign`, `schedule` | The plan fits the capacities, also the best plan of a stopped `assign`. That no plan has more jobs is not checked, and the answer has no certificate | The command adds up the loads from your document. In Rust, `replay_exhaustion` can prove that no plan has more jobs; it has no time limit | The solver, that no plan has more jobs, and for the number `at_most` of a stopped `assign` |
| `css-distance` | The distance: nothing, and the answer has no certificate. The `anchors`: only when you also give `coordinate_generators` | None for the distance | The search and, without generators, the [`anchors`](css-distance.md#exact-css-distance-css-distance) that you give |

`rules-cert` checks its certificate before it prints it. `hall` does not check its answer,
but writes a certificate with `--certificate`, which `verify-hall` checks.
`css-distance-random` checks that its witness is valid, which proves only an upper bound on
the distance. For any other command, do not assume that the answer was checked.

**The certificate of `smt` is about the problem after the script has been read.** A
mistake in reading the script or in translating its terms would pass the check, for
`sat` as for `unsat`.

The commands `select` and `smt` skip the check with `--no-check`, and `select` in the
packages with `check=False` or `check: false`. `reachable`, `least-costs` and `sat` always check.

`reachable` and `least-costs` print their certificate with the answer. `smt` writes its
certificates to files with `--dense-out`, `sat` writes a proof with `--proof` that
[CakePB](sat-proofs.md) checks, and `select` only says that a proof was checked, row by
row, and keeps none. To
check a stored certificate again, call its checker from Rust.

For pipelines that need speed, answers and proofs also have compact binary formats. They
share one [versioned envelope](dense-certificate-envelope.md) and are bound to their
input.

Every answer also rests on the code of its checker, the compiler and the machine. The
rest of this page describes the checkers for programs that call them.

## What the checkers are

`ergodis-verify` contains bounded checkers independent of the solver. Its
`binary_composition` module checks one bounded necessary-coordinate restriction
for a complete GF(2) composition problem. Core `admission` adapts native data to
that verifier and binds the checked result to a candidate's declared provenance.
The verifier itself has no search mode, campaign, origin policy, filesystem,
transport, plugin loader or solver dependency.

This is an implemented dependency boundary with executable checkers. It is not
a machine-checked end-to-end soundness proof of the Rust checking executable.
Acceptance has the family-specific meaning below. For the
separate authenticated min-plus tree checker, see
[summary transitions](summary-transitions.md). The Datalog derivation and
ranked certificates, their three identities and the verification records their
checkers issue are described in
[Datalog certificates and verification records](datalog-certificates.md).
Shared terms are defined in [the glossary](glossary.md).

## Checker coverage

This matrix covers the checkers of `ergodis-verify` and, from the solver crate, those
that prove a scheduling, subset or composition result. Among the checkers it leaves out
are the one for `smt`, [described with its certificates](refinement-checking.md#certificates-and-how-they-are-checked),
the one behind `ergodis verify-hall`, and the replay of
[dominance traces](scheduling-dominance-dense.md), which proves no optimum. Many solver
outputs have no checker. Each source link names the checking entry point, rather than a
producer or decoder.

All rows trust the implementation of their parsing/admission, input binding,
canonicalization and arithmetic, the dependencies, compiler and runtime, and
the caller's faithful encoding of its domain problem. Browser use also trusts
the WebAssembly engine and browser host. The last column identifies additional
family obligations within that common boundary.

| Family and checking entry | Mathematical claim on acceptance | Binding to the expected input | Refusal or non-acceptance | Family trust obligations |
| --- | --- | --- | --- | --- |
| [GF(2) coordinate restriction: `verify`, `replay`](../crates/verify/src/binary_composition.rs) | Every feasible tuple in the admitted Cartesian domain obeys the coordinate restriction on every block. | Caller supplies a validated `Problem` and restriction; replay requires exact equality with the freshly checked record. | `Refuted` carries a violating feasible tuple; invalid parameters, domain limits, budget and record mismatch are errors. | Binary array interpretation and exhaustive finite enumeration; no optimum is checked. |
| [Composition graph: `verify`, `replace_input`](../crates/verify/src/composition_graph.rs) | Claimed values equal the least solution of the supplied product equations over the admitted weight type, and a variable at zero has no derivation. | Inputs and rules come from the caller; replacements check sequence and expected old value against held state. There is no external source identity check. | Shape, budget, allocation, stale state, sequence overflow, claim mismatch or a derivable value too large for the weight type returns an error; failed replacements preserve state. | Weight operations/laws and the lowering from domain semantics to those equations. |
| [Support: `check`](../crates/verify/src/support.rs) | Values absorb every fact and product and have well-founded support, establishing the least solution of the supplied equations; a value at zero has no derivation. | Caller supplies inputs, products, values, ranks and witnesses directly; no source digest or source re-admission. | Coverage, endpoint, fact, product, unsupported-coordinate or too-large-value rejection. | Weight operations/laws and correctness of the caller's grounding and wire decoding. |
| [Grounded rules: `verify`, `verify_support`](../crates/verify/src/grounded.rs) | Least solution over the declared Boolean or bounded min-plus carrier, by replay or support checking, with declared symmetry invariance; an infinite cost means that the fact cannot be derived. | Re-grounds the supplied `Program`; checks carrier-specific schema, source identity and scalar count. | Schema, binding, grounding, invariance, support, cost-limit or replay errors; an inadequate round claim can refuse. | Shared contract grounding, carrier arithmetic and interpretation of the source program. |
| [Grounded rules without a list of products: `verify`, `verify_support`](../crates/verify/src/unlisted.rs) | The same claim for programs of up to 1024 labels, by a pass over all products and a derivation of every fact. Programs with declared symmetries are refused. | Re-admits the supplied `Program`; checks carrier-specific schema, source identity and scalar count. | Schema, binding, admission, support, cost-limit or claim errors; an inadequate round claim can refuse. | Shared contract admission of atoms, carrier arithmetic and interpretation of the source program. |
| [Datalog derivation: `check`](../crates/verify/src/derivation.rs) | Least model of the supplied positive Boolean program: trace support and closure under every rule. | Re-admits caller-supplied wire or prepared source; checks schema, source identity and fact count. | A refused source admission keeps its structured reason; bad binding, premises, ranks, unification, heads, coverage, duplicates or incomplete closure rejects. | Shared source admission and relation stores; trace and closure implementations. |
| [Datalog ranked: `check`, `check_runs`, `check_round_blocks`](../crates/verify/src/ranked.rs) | Same least-model claim, using lower-rank support search and a closure pass; compact encodings retain that claim. | Re-admits wire or prepared source and checks its identity and encoding-specific schema/structure. `_admitted` entries use the caller's admitted object and issue no record. | A refused source admission keeps its structured reason; unsupported rows, incomplete closure, binding or encoding errors reject; compact row/rank storage limits can refuse. | Shared admission, stores and support helpers; ranked support search and closure. |
| [Boolean support families: `check`](../crates/verify/src/family.rs) | For each tuple of the least model, the listed sets of facts are exactly the minimal sets that derive it ([format](boolean-support-families.md)). | Re-admits the caller's source, checks its model certificate, and compares the schema and source identity. | Admission, binding, size-limit, proof, repeated or non-minimal set, and missing-set errors. A source that lists a fact twice is refused. | Shared source admission and relation stores; the enumeration of rule matches and of their combined sets. |
| [Layered Datalog: `check`](../crates/verify/src/layered.rs) | Each layer's relations are the least model of its rules, over inputs taken from the caller's rows, the dictionary or layers already checked; the last layer is returned. | Caller supplies the whole statement: dictionary, rows, and the layers with the origin of each input. The certificate holds proofs only. Each must name the identity of its layer, which the checker computes from the statement. The statement as a whole has no identity, and of the dictionary only the number of values is bound. | The index of the layer and the cause: shape, row or value errors, a proof refusal, or the byte limit. | Ranked checker of each layer, and the caller's layers, rows and dictionary: that they mean what the original program means is not checked. |
| [Detached weighted rules: `verify`](../crates/verify/src/weighted.rs) | Every claimed weighted row has finite source-rooted support, and every source fact and final rule match is covered at no greater claimed cost. | Decodes canonical source and result bytes; recomputes both identities and compares the supplied envelope. | Contract/binding, structural rows, unsupported rows, missing or more expensive heads, overflow or checker budget errors. | Shared weighted admission, typed cost expressions and support/closure arithmetic. |
| [Finite lowering: `verify`, `verify_obstruction`](../crates/verify/src/finite_lowering.rs) | Exhaustive square `G(F(x,e)) = H(G(x),e)` on the supplied finite model; separately, an obstruction checks two equal summaries that diverge after one event. | Validated `Model` is supplied by the caller; certificate/obstruction schema and model identity must agree. | `Error::Mismatch` carries a checked counterexample refuting the supplied candidate square; model, binding, candidate-shape and obstruction errors are separate refusals. | Completeness and domain meaning of the caller's finite transition tables. |
| [Min-plus tree: `verify_snapshot`, `TransitionVerifier`](../crates/verify/src/min_plus_transition.rs) | Snapshot root matches composed leaf summaries; deltas authenticate a transition from the held root and sequence. | Snapshot artifact identity describes the fixed format and tree shape, not a domain source. `verify_delta_for_leaf` additionally compares caller-admitted replacement costs; plain `verify_delta` does not. | Wire/shape, padding, allocation, artifact, path, root, sequence or replacement mismatch errors; failed deltas do not advance state. | Hash authentication and min-plus composition; caller checks initial leaf meaning and admits domain events. |
| [Scheduling root: `verify_certificate`](../src/scheduler_bound.rs) | Supplied original assignment is feasible and its size equals the integer floor of the recomputed exact dual bound, proving the maximum selected-demand count. | Caller supplies original capacities/options, multipliers and assignment; checker takes no envelope digest or claimed certification flag. | Malformed source, price/range/width, invalid assignment, capacity or nonclosing bound errors. | Resource-choice model, exact dual arithmetic and correspondence to the original scheduling request. |
| [Scheduling partition: `verify_partition`](../src/scheduler_partition.rs) | Feasible assignment plus exhaustive include/exclude coverage and closing integer leaf bounds proves the maximum selected-demand count. | Caller supplies admitted original `PartitionSource`; proof fingerprint must match it. | Source/assignment, tree/coverage, leaf or workspace/depth limit errors. An exhausted producer has no complete certificate. | Source admission, branch reconstruction and exact bound arithmetic. |
| [Scheduling search: `replay_exhaustion`](../src/scheduler_bound.rs) | No plan selects more than the claimed number of demands, by trying every partial plan whose bound allows more. It does not check the plan itself. `WeightedRepairProblem::replay_count_bounds` checks that a result's plan fits and that its loads, unmatched demands and recorded bounds are right. It returns `ProvedOptimal` when that shows that no plan has more demands: by `replay_exhaustion` for an answer of the depth-first search, or by the recomputed bound of the empty plan. It returns `RecordsChecked` for any other result, which does not show that the plan is optimal. | Caller supplies original capacities and options in the certificate's order, the claimed number and the prices. `replay_count_bounds` takes the options from the compiled problem, and the prices, the order and the kind of certificate from the result. | Malformed source or price errors; a larger plan is returned as `LargerPlan` and refutes the claim. No limit on time. | Resource-choice model, its own bound in `i128`; through `replay_count_bounds` also the compilation of the problem. |
| [Subset count: `BoundedSubsetSumPlan::verify_certificate`](../src/bounded_subset_sum.rs) | Count agrees with re-evaluation; a positive count has a valid original-index witness, and a zero count has a zero mask. | Caller constructs the plan from expected original weights and target; checker compares certificate target and mask shape. | Existing plan/solve refusals, including work or count overflow, and invalid certificate errors. | Count checking reuses `solve_into`; this is re-evaluation with the counting implementation, not an independent counting algorithm. |
| [Subset positive feasibility: `SubsetSumFeasibilityPlan::verify_witness`](../src/subset_sum_feasibility.rs) | Selected original weights sum to the plan's target. | Caller constructs the plan from expected original weights and target; checker validates mask width and unused bits. | Invalid mask or sum rejects. A negative feasibility payload has no standalone UNSAT proof. | Original item positions and exact sum arithmetic; no count or negative answer is established. |
| [Capacity selection: `check`, `check_bounds`, `CheckedBounds::check_answer`, `RowCheck`](../crates/verify/src/capacity_selection.rs) | `check` and `check_answer`: the witness is a feasible selection of greatest lexicographic score, then least load, within the budget, and the smallest such choice vector. `RowCheck` proves the same of several claims, from layers given one at a time. `check_bounds` alone proves only upper bounds, for every budget up to the certificate's, and says nothing about the certificate's own answer. | Caller supplies a validated `Instance`; the certificate's source identity must equal the instance's identity for the certificate's budget. `check_answer` takes its budget from the caller and uses the instance and certificate that `check_bounds` accepted. `Checked::budget` reports the budget checked. | Structure, binding, divisor, bound, witness or canonicality refusals; `check_answer` refuses a budget above the certificate's as binding. Valid bounds that are loose at a smaller budget refuse the true answer there, which does not refute that answer. | Lexicographic suffix-bound arithmetic in `i128`, or in `i64` where the checker has tested that no sum can overflow; the instance's validation in the contract crate. |
| [Dense composition witness: `replay_bytes`](../src/composition_dense.rs) | Each selected label belongs to its applicable original inner table; its summed cost and finite-field target reconstruction match the feasible result. Compiled-label cardinality is checked by re-evaluation; no independent optimality or transition-work claim. | Requires the independently retained exact JSON document and its domain-separated source identity. | Bad framing, source, geometry, label or cost refuses; negative results have no standalone witness and are explicitly refused by this positive checker. | Shared finite-field matrix arithmetic and minimum-cost table admission; producer negatives require additional checking. |

A checker rejection does not generally refute the mathematical claim. It may
mean malformed evidence, a different source, unsupported scope or insufficient
resources. Only a designated checked counterexample has refutation meaning.
A producer's refusal is neither infeasibility nor optimality evidence. A
transport receipt can successfully carry a refusal without changing that fact.

## Binding, records and trusted execution

An independently expected source must come from the consumer's request or
retained original input. Comparing two digests both supplied by a producer
does not establish that this is the requested problem. The consumer must also
bind the mathematical request: for example, subset counting and feasibility
are different queries. Source-based entries re-admit the supplied source;
entries taking equations or an admitted object rely on the caller to supply
the expected object. Their acceptance does not validate an external domain
encoder.

The [dense envelope](dense-certificate-envelope.md#inspection-and-verification)
only transports claims. Its source comparison is optional, its registered
payload parser checks structure, and successful conversion reports authority
`none`. Supplying original source bytes to a structural decoder does not turn
that decoder into a mathematical checker. A consumer must invoke the matching
family checker after decoding, with the independently expected source and
query. In particular, a scheduling flag, a subset zero mask or a producer's
source hash cannot substitute for that check.

Records are family-specific. The [Datalog `replay_derivation`, `replay_ranked`,
`replay_ranked_runs` and `replay_round_blocks` entries](
../crates/verify/src/datalog_record.rs) recheck the certificate and compare
fresh evidence with stored fields. Serialized records remain editable data;
opaque in-process results are minted by successful checking. The checker and
contract [`implementation_identity` digests](../crates/verify/src/lib.rs) identify
their respective source packages. They do not identify a compiler, dependency
graph or executable build, and neither is executable attestation. The
restriction record and admission bridge are described below; do not assume
other families issue the same kind of record or capability.

The trusted execution boundary includes the Rust/JSON/binary parsers,
admission and canonicalization code, source-identity construction and digest
implementations, family checker arithmetic and logic, dependencies, compiler,
runtime, and any browser/JavaScript host that passes inputs and presents
results. Tests, Python differential checks and dependency separation exercise
this boundary; they do not remove it. An abstract proof of a calculus or of
WebAssembly language semantics does not establish that this Rust executable,
its domain encoding or the browser integration implements that proof.

No general rule joins the proof chunks of a resumed run into one theorem. A checker's
limits on work and input size do not bound its time or its total memory.

## Finite GF(2) restriction claim

Given canonical local labels `L`, blocks `B_i` and target `T`, let

```text
F = { (l_1, ..., l_b) in L^b : sum_i B_i l_i = T over GF(2) }
K = { l in L : l[coordinate] = value }
```

A `VerifiedRestriction` establishes the fixed claim `F ⊆ K^b` for the particular
problem and coordinate/value. It does not certify an arbitrary solver answer's
optimality, implement a general quotient, or authorize the same restriction on a
different problem. A refutation gives canonical label indices for a feasible
tuple outside `K^b`, and identifies a rejected block.

Feasibility, optimality, infeasibility, restriction preservation and quotient
preservation require different certificate contracts. This module implements
only the stated finite restriction family; other checker families have the
distinct contracts in the matrix above. In particular a feasible witness is
not an optimality certificate, and an absent heuristic answer is not an
infeasibility proof.

## Inputs and bounded work

`ProblemSpec` contains primitive row-major binary arrays, fixed-width dimensions,
labels with costs, blocks and target. `Problem::new` independently checks shapes,
binary values and domain limits, then sorts labels lexicographically and combines
duplicates at their minimum cost. `Problem` has private state: no deserialization
or public field mutation bypasses its constructor. `Problem::from_json` rejects
inputs over one MiB before JSON decoding; callers using their own decoders remain
responsible for bounding input bytes before allocating an untrusted specification.

Dimensions are positive and at most 64; labels and target have at most 64 cells.
There are 1–64 raw labels and 1–8 blocks. Blocks can have at most 4,096 cells each.
The canonical Cartesian domain has at most 65,536 assignments. Costs bind problem
identity, but checking the restriction does not optimize them or replace solver
cost-range preflight. These limits bound verification resources, not the size of
all problems Ergodis can solve.

`VerificationBudget` bounds assignments and conservative cell work. Required cell
work is

```text
blocks * labels * cells * (inner_rows + 2)
+ assignments * cells * (blocks + 2) + cells
```

The checker rejects insufficient budget before its arithmetic work. It recomputes
block/label contributions with direct XOR/AND arithmetic, then checks every tuple
in the admitted Cartesian domain. Budget exhaustion means no completed
verification; it is not a counterexample. The bound is not an instruction or
wall-time guarantee. Extraction does not make this exhaustive check succinct.

## Records, capabilities and replay

`VerificationRecord` is untrusted serialized evidence containing its schema/rule
version, exact problem, coordinate restriction, checker implementation identity
and scoped counts. `VerifiedRestriction` is an opaque result minted by `verify`
or successful `replay`; it cannot be deserialized or constructed from a record.
Unknown versions, forged counts, wrong scope and unknown checker identity cannot
be replayed into a capability. Invalid input, a refutation, an insufficient
budget and a mismatched record are different outcomes.

The core adapter retains `AdmissionReceipt` as its existing wire format. It adds
candidate identity, including independent theorem and parameter origins, around
the mathematical verification. `Admission` retains the opaque verifier result;
solver admission checks both its mathematical scope and the core receipt's
problem/candidate bindings. A plan role, declared origin, package signature or
user note cannot create either capability.

## Version and compatibility boundary

Mathematical rule version and checker implementation identity are separate. The
implementation digest hashes every source module of the verifier package under
its versioned domain separator, and a completeness test fails when a module of
the package is missing from the hashed list. It identifies source, including
validation/canonicalization, not the full compiler, dependency graph,
executable or build environment. A host can record those additional identities
separately.

A verification record carries two identities. `checker` is the verifier
package's; `contract` is `ergodis-contract`'s, computed the same way over that
package's own sources under its own domain separator. The formats and the
admission a verdict rests on are therefore still covered, and a reader of two
records can tell a change to the producer-facing contract from a change to the
checkers. Every later consumer of "which checker accepted this" carries the
pair.

A record made by another version of the checker cannot be replayed. Check the certificate
again to get a current record.

The verifier depends only on `ergodis-contract`, serde, SHA-256 and error support;
[a script](../scripts/check-verifier-dependencies.py) checks this.
