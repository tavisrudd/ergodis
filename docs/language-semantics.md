# Language and admission semantics

Ergodis uses separate languages for proposing a computation and checking whether
it may be used. This guide describes their executable semantics and limits.
A rule's presence in a source document, intermediate representation or stored
record does not establish its correctness. See [the glossary](glossary.md) for
the terms used here.

## Layers

| Layer | Current representation | Limit |
|---|---|---|
| Source | Plan text, expression JSON, bytecode JSON | Text parses to ExpressionPlanSpec; expression JSON lowers to PlanSpec; bytecode JSON is already PlanSpec. |
| Logical plan IR | PlanSpec and PlanOp | Named scoped scalar predicate/score over integer feature fields. |
| Feature IR | FeatureDag and FeatureOp | Canonical bounded integer terms; supported terms lower to plan operations. |
| Physical plan | CompiledPlan/private compiled operations | Checked fields/types/bounds and implementation-specific fast forms. |
| Reduction document | reduction_language schema 1 | Cold bounded JSON for one binary composition admission/solve family, not universal IR. |
| Admission | CompositionProblem, ReductionCandidate, Admission | Fixed theorem family with opaque in-memory token and replayable receipt. |
| Kernel/control | Composition kernel and optional control plane | The reduction document does not invoke external PlanSpec kernels, the separate module ABI, or a source-to-native compiler. |

## Plans and features

Plan text declares role, output, optional scope, and scalar expression. Source bytes, tokens, depth, names, and expression size are bounded before lowering. Expression JSON uses the same AST/lowerer. Bytecode is ordered post-order operations and does not retain source formatting or expression-tree sharing.

Scalar values are signed integers and Booleans. Operations include arithmetic, division/modulus, gcd, Gaussian/Eisenstein norms, extrema, abs, population count, parity, odd-prime Legendre symbol, comparisons, Boolean connectives, and selection. Unknown fields, type/stack failures, invalid Legendre moduli and compilation resource limits are compilation errors. Arithmetic overflow and invalid division/remainder are evaluation errors. The complete checked integer and evaluation-order contract is in `scalar-plan-semantics.md`.

PlanRole is only Diagnostic or Ordering; PlanOutput is Predicate or Score. Predicate observation is nonzero; score observation is the integer. A scope is a named field plus 64-bit value mask. Plan role is not search mode, theorem status, origin, or pruning permission.

FeatureDag supports input, constant, add, subtract, multiply, modulus, abs, Gaussian norm, and Eisenstein norm. It records degree/evaluation-cost bounds, has canonical snapshots, and evaluates through caller workspace. Diagnostic transition/bundle artifacts explicitly have no proof authority. It lowers only this overlap to PlanOp; it cannot express every plan operation and PlanSpec does not preserve arbitrary DAG sharing.

Plan compilation checks schema, bounded name/program, fields, scope, stack arity/types, and output type. Its hash binds logical PlanSpec under the current implementation, not a source compiler, feature extractor, module, or theorem. FeatureBatch evaluation reports finite-batch weighted correctness, false positives/negatives, mismatches, and outcome hash. A fit or rank is not a universal predicate proof or exact-search pruning right.

## Bounded reduction document

reduction_language schema 1 is implemented cold logical input, not a general parser replacement. It carries row-major GF2 composition data: inner_rows, inner_cols, output_rows; labels with values/costs; blocks; target; existing ReductionCandidate; existing SearchMode; validation Check or Skip; and assignment/cell-update budget. Dimensions and budgets are unsigned 32-bit values. The JSON input is at most 1 MiB; unknown or duplicate struct fields fail decoding. Shapes are positive, with at most 64 cells per label and target, 1–64 raw labels, 1–8 blocks and at most 65,536 canonical tuples. Blocks may have up to 4,096 cells from those shape bounds. Labels are canonically sorted and duplicate labels retain minimum cost. Preflight validates binary shape, raw-label cap, and cost-times-block arithmetic before fixed CompositionProblem construction.

Check runs finite admission. Refutation returns a counterexample and does not solve. Admission solves with complete finite-problem coverage. Skip is allowed only in heuristic mode and its result has restricted-only coverage. These are executable semantics for this fixed family, never evidence for other theorem forms or inputs.

### Mathematical denotation of schema 1

After canonicalization, let `L` be the lexicographically sorted set of distinct
local label matrices, with `c(l)` the least supplied cost for label `l`. For
blocks `B_1, ..., B_b` and target `T`, define

```text
F   = { (l_1, ..., l_b) in L^b | sum_i B_i l_i = T over GF(2) }
K   = { l in L | l[coordinate] = value }
F_K = F intersect K^b
```

The candidate is admitted exactly when `F` is a subset of `K^b`. Its finite
denotation is the minimum of `sum_i c(l_i)` over `F`; if `F` is empty the
answer is null. A witness is any tuple reaching that minimum, so tied witness
bytes and tuple order are not semantics. A counterexample is any tuple in
`F \ K^b`; current enumeration order is not part of its meaning.

`Check` first constructs/canonicalizes the bounded problem, then checks the
candidate. Refutation produces only the counterexample report. Admission runs
the restricted solver and reports complete finite-problem coverage. `Skip` in
proof-generating mode is rejected before problem evaluation; `Skip` in
heuristic mode runs the restricted solver and reports restricted-only coverage.
Unsupported schema is rejected first. Other malformed-domain, cost-range,
candidate, and budget errors are errors rather than result variants. The
maximum canonical local cost times number of blocks must fit `u32`; this bounds
cost accumulation, while the assignment/cell-update budget bounds admission
work only. It is neither a wall-time bound nor a solve-work bound.

Candidate ancestry is ordered syntax in the identity record. It is not a hash
of semantic equivalence: reordered, duplicated, or otherwise different parent
lists may identify distinct candidates even when a caller considers their
meaning equivalent. This is conservative for binding and does not attest the
origin claim.

## Fixed finite admission family

Mathematical verification lives in the independent `ergodis-verify` crate,
over the formats and admission of `ergodis-contract`; core admission supplies a
cold native-data/provenance bridge. Neither has a solver dependency. See
[independent verification](verification.md) for the bounded contract, opaque
results and explicit checker-identity transition.


The checker proves only: for one bounded binary problem, every local-label tuple whose block composition equals target has selected coordinate equal to selected bit. The constructor checks dimensions, finite limits, binary fields, canonical CostTable entries, and target. The checker enumerates the full Cartesian product and recomputes direct GF2 output; it does not ask CompositionTable which tuples are feasible.

ReductionCandidate carries coordinate/value plus separate theorem and parameter origins. Origin is declared lineage: structural checks bound parents and require parents for evolved/composed claims, but it is neither validation nor ownership attestation. Candidate identity binds both origins and value.

Success yields opaque Admission. Receipt binds problem, candidate, checker-source identity, examined-domain count, feasible count, and retained-label count. Replay reruns checker on original problem/candidate; receipt cannot construct Admission.

Execution JSON is a report, not an authority token. In particular its
`validation`, `coverage`, answer, and counterexample fields are useful observed
results but cannot recreate admission after serialization. A consumer needing
the complete finite claim must replay the receipt against the original document
through the checker.

SearchMode is separate from origin/admission. Heuristic mode may use an unadmitted restriction but absent answer is restricted-only coverage. Proof-generating mode requires matching opaque admission. An admitted candidate may be used heuristically without changing origin. The kernel receives a restricted cost table; since every feasible tuple retained labels, feasibility, optimum, and available witnesses are preserved for this finite problem only.

## Independent metadata

| Fact | Carrier | Must not be inferred from |
|---|---|---|
| Mode/coverage obligation | admission::SearchMode | Plan role, origin, package, receipt presence |
| Theorem origin | admission::Origin | Validation, source text, human authorship |
| Parameter origin | Second Origin in ReductionCandidate | Theorem origin or parameter value |
| Validation/scope | Admission plus receipt replay | Batch score, DAG bundle, identity, origin |
| Feature provenance | FeatureGeneratorProvenance | Plan hash or theorem/parameter origin |
| Control permission | Control-plane capability/protocol | Plan/proposal role or successful lowering |

The control protocol's no-proof-authority statement applies to control plans. The fixed admission family is separate and has no control operation that turns a plan into a reduction.

## Portable campaign transitions

`ergodis_session::campaign::Campaign` joins this one bounded reduction family into a
synchronous in-memory transition state machine. It has typed Propose, Check,
Execute, Cancel, and Resume commands; immutable mode/problem/limits; candidate
revisions; explicit evidence and coverage reports; and checkpoint restoration
by exact rerun. Its full executable contract is in `campaign-semantics.md`.

This is not a generic transition object, theorem registry, daemon scheduler,
runtime module loader, external kernel-call instruction, or browser control
surface. The browser adapter exposes bounded composition and
`executeReductionJson`; neither is a general WASM extension interface.

## What the restriction preserves

Schema 1 is a necessary-condition restriction: it retains every feasible tuple.
It does not implement a general quotient that replaces many feasible witnesses
with one representative. Those transformations need different obligations.

Preserving feasible witnesses is stronger than producing a valid witness. A
candidate that produces some valid answers may still exclude every optimum;
this restriction checker requires that no feasible tuple be removed.

## Compilation and conformance

Compiler correctness is observational preservation: accepted source and lowered logical plans
must denote the same permitted results; specialized physical plans must preserve that relation
and reconstruct valid source-level witnesses. Target layout, instruction selection and workspace
strategy may differ. Exact native size/alignment guards remain physical invariants and do not
become part of the portable mathematical representation. Reference interpretation stays off
production solve paths.

Scalar PlanSpec operations and FeatureDag lowering have a documented checked-integer
contract and native conformance suites in `scalar-plan-semantics.md`. The portable
campaign is a separate fixed-family layer. Its checks do not grant authority to
plans submitted through the native control protocol.

`python/admission_semantics.py` and `tests/fixtures/admission_semantics.json`
are an executable independent finite-semantics corpus for selected valid
documents. The Rust conformance test replays returned witnesses and compares
the selected corpus. Neither the Python script nor the corpus is a
machine-checked proof of the Rust implementation, a full parser/bounds oracle,
or formal semantics for all PlanSpec operations.
