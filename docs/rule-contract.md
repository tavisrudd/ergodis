# Finite Weighted Rule Contracts

`ergodis-rules` compiles finite relational rules and returns a certificate for
their least solution over a declared carrier: bounded nonnegative min-plus or
Boolean reachability. The wire format, the admitted carriers, the budgets and
the certificate records are `ergodis-contract`, which a producer builds
against and which depends on nothing else in the workspace. The independent
`ergodis-verify::grounded` checker reconstructs the equations from the
caller's source and replays the result over that carrier, and
`ergodis-verify::unlisted` checks larger programs. The direct evaluator
is in `ergodis-rules`; the separate `ergodis-rules-module` package provides its
coarse native/WASM module ABI. The evaluator retains the Rust descriptor paths
`ergodis_rules::provider_descriptor()` and
`ergodis_rules::provider::descriptor()`. C ABI symbols belong only to the
module package, so applications that previously linked the evaluator as a
standalone provider should now build or load `ergodis-rules-module`.

For example, the recursive rule

```prolog
dist(y) :- dist(x), edge(x,y).
```

extends distances along weighted edges. The complete source is
`crates/rules/tests/distance.json`; its text adapter is `distance.dl` alongside
it. This four-vertex graph has the cycle `1 → 3 → 2 → 1`. Distances from zero
are `[0, 3, 2, 6]`, reached after four synchronous rounds.
`crates/rules/tests/distance.certificate.json` retains the complete certificate
and is rechecked against that source by the ordinary test suite.

## Source and Grounding

The typed `Program` is independent of a surface syntax. Its version-one JSON
schema has these required fields:

| Field | Meaning |
|---|---|
| `schema` | `finite-min-plus-rules.v1` |
| `semiring` | `bounded-min-plus-u32` or `boolean` |
| `stability` | `0`, declaring uniform scalar zero-stability |
| `domain` | Cardinality of the common domain `0..domain` |
| `relations` | Ordered names, arities, and `input` flags; rules cannot write input relations |
| `facts` | Relation name, tuple, and value in the carrier's wire encoding; duplicates combine by the carrier's alternative |
| `rules` | Head atom and one or two ordered body atoms |
| `symmetries` | Explicit permutations of all grounded scalar coordinates |

Terms are `{"variable":"x"}` or `{"constant":0}`. A head variable must occur
in the body; all body variables range over the finite domain. Repeated variables
impose equality. Nullary relations are permitted. All unknown fields and
unsupported algebra declarations are rejected.

The same wire format carries a second language, positive Boolean Datalog for
the demand-driven evaluator, under the schema
`finite-boolean-datalog-rules.v1`. It admits larger domains and arities and
bodies of up to four atoms, requires the `boolean` carrier and refuses
symmetries. The schema field selects the language: grounding accepts only
`finite-min-plus-rules.v1`, the Datalog admission accepts only
`finite-boolean-datalog-rules.v1`, and every other value is refused by both.
A Datalog program's source identity is SHA-256 over its schema name, a zero
byte, and the compact serde JSON, so the same rules and facts under the two
schemas are two sources with two identities.

`parse_rules` provides the period-terminated Datalog-style adapter. Parenthesized
arguments are variable identifiers or unsigned integer constants. It does not
implement general Rel, negation, arithmetic expressions, aggregates beyond the
declared semiring, or an MLIR dialect.

Grounding assigns scalar slots in relation declaration order, using lexicographic
tuples with the last coordinate varying fastest. One final slot contains the
multiplicative unit. Unary rules multiply by that unit. This yields
`x[i] = inputs[i] ⊕ Σ (x[left] ⊗ x[right])`. Every scalar slot, including fixed
relations and the unit, contributes to the scalar bound N. The grounding also
records the tighter universal bound `round_bound = min(N, M + 1)`, where M is
the number of distinct grounded product outputs; that is the round budget the
producer iterates under and the largest `rounds` a certificate for the source
may claim. For the four-vertex distance example it is 5 rather than 21.

## Carriers

Carrier values travel as `u32` in a wire encoding. For `bounded-min-plus-u32`
the value is a cost, `u32::MAX` is infinity, alternative is minimum and
composition is saturating addition. For `boolean` the value is `0` (false) or
`1` (true), any other value is refused, alternative is or and composition is
and; a fact valued `0` contributes nothing, and the unit slot is `1`. Both
carriers are ordered inflationary idempotent semirings, so the scalar-count
bound N and the rule-output bound `min N (M + 1)` apply to both; the Lean
module `WeightedRules.OrderedConvergence` proves them once for every such
carrier, and `WeightedRules.BooleanRules` gives the Boolean instance.

### The largest cost

The largest cost a min-plus result can hold is `4294967294`. The next value,
`4294967295` (`u32::MAX`), means that a fact has no derivation. A program in
which a derivable fact has a least cost of `4294967295` or more is refused with
`Error::CostLimit`, which names the relation and tuple of one such fact. Its
message reads "the cost of dist(2) is above 4294967294, the largest cost
allowed". Evaluation, incremental updates and both certificate checkers refuse
in this way, so an infinite cost in an accepted certificate means that the fact
cannot be derived from the facts of finite cost. An input fact whose cost is
`u32::MAX` is an absent fact and does not cause a refusal. Neither does a costly
derivation of a fact that also has an affordable one. Boolean programs add no
costs and have no such limit.

Composition still stops at infinity, so the evaluation rounds and the
certificate formats do not change. One scan of the products after the last round
finds whether a cost was lost. It looks for a product whose two factors are
finite, whose sum is `u32::MAX` or more, and whose output is infinite.

Such a product exists exactly when some derivable fact is reported as infinite.
Given the product, its output is derivable, and its infinite least value says
that no derivation of it costs less than `u32::MAX`. For the other direction,
call a fact hidden if it is derivable but infinite in the result, and take a
finite derivation of a hidden fact. Follow hidden facts down this derivation
until reaching one with no hidden fact below it. That fact is not an input,
because a finite input cost is representable. It is therefore the output of a
product whose factors are derivable and not hidden, so they have finite values,
and their sum must be at least `u32::MAX` because the output is infinite. A
fact that can be derived only through a hidden fact needs no search of its own:
the scan finds the hidden fact below it.

Both replay loops and the support checker depend on a fixed list of laws, now
documented on the `TransitionWeight` trait and checked over generated triples of
each carrier: an associative, commutative, idempotent alternative with unit
zero; an associative composition with unit one distributing over the alternative
on both sides; annihilation `zero ⊗ x = x ⊗ zero = zero`; the two `minus` laws
`u ⊕ (v ⊖ u) = u ⊕ v` and `(v ⊖ u) = zero` exactly when `u ⊕ v = u`; and a
canonical codec. Annihilation is what makes the rule skip in the semi-naive
replay valid: when both factors of a rule have zero delta the semi-naive
contribution is zero, which the running alternative absorbs, so skipping the
rule computes the same round. The round caps in both loops are the
`Stability::Uniform(0)` bound specifically, so `composition_graph::verify`,
`support::check` and the rules-crate entry points carry `const` assertions
requiring `Stability::Uniform(0)` and idempotence; a carrier that does
not declare them fails to compile rather than replaying under the wrong bound.

The producer evaluates every carrier on the min-plus kernel. A Boolean source
is lifted, `1 ↦ 0` and `0 ↦ infinity`; that lift is a semiring homomorphism, so
the kernel valuation stays in `{0, infinity}` and decodes exactly, with the same
round count, at every round (`WeightedRules.boolLift_iterate`). The verifier
does not use the lift: it replays a Boolean certificate over the Boolean weight
of the independent graph checker, and a min-plus-labelled certificate for a
Boolean source is refused. Transitive closure and same-generation sources are
retained as `crates/rules/tests/closure.json` and
`crates/rules/tests/same_generation.json`. The recursive incremental runtime
admits min-plus sources only.

A symmetry must be a bijection preserving the base vector and the complete
multiset of ordered grounded products. This sufficient structural check may
reject other semantically valid symmetries. An accepted permutation is an
automorphism of the grounded equations, so the least solution is invariant under
it; `verify` and `verify_support` therefore check `values[i] == values[pi[i]]`
for every declared permutation and refuse a claim that fails with
`Error::Invariance`, before any replay. `Error::Symmetry` remains the admission
failure. This provider still does not use symmetries to quotient or accelerate
execution.

Two admissions read this format. `rule_contract::ground` lists every product; it
serves incremental updates, declared symmetries and the module interface below. Its
limits are a 1 MiB source, domain at most 32, at most
32 relations, arity at most three, at most 128 source rules, at most three
variables per rule, 4,096 scalar slots, 65,536 grounded products, eight symmetry
generators, and at most 16,777,216 product checks for N+1 complete scans (the
producer needs at most `min(N, M + 1) ≤ N` of them). All
these bounds are admission conditions; exceeding them returns a refusal.

`unlisted::admit` keeps the rules as atoms instead. It has the same slots, product
numbers and source identity, and its limits are a 32 MiB source, 262,144 facts,
domain at most 1,024, 1,048,576 scalar slots and 268,435,456 products, with the same
limits on relations, arity, rules and variables. It refuses declared symmetries.
`certify::certify`, and with it `ergodis rules-cert`, `reachable` and `least-costs`,
uses it for the programs that `ground` finds too large.

## Evaluation and Certificate

`Prepared::evaluate_into` uses preallocated, exclusively owned workspace and
synchronous polynomial iteration from zero. A compiled dependency index visits
only products with an improved factor; using their current factor values includes
all mixed and double-delta contributions. Base facts form the first iterate, and
at most `min(N, M + 1)` propagation scans are performed, including the fixedness
scan. The refusal after that loop is retained so the loop has no unchecked exit,
and it is unreachable for an admitted source. Certificate serialization occurs
after evaluation. Workspaces may execute independent queries concurrently;
the provider does not divide a single query across threads.

The certificate schema is `finite-min-plus-certificate.v1` for a min-plus
source and `finite-boolean-certificate.v1` for a Boolean source; the provider
descriptor lists the formats under `semirings`. A certificate carries a
SHA-256 source identity, scalar count, round bound, and all scalar values in
the carrier's wire encoding. `rounds` is the producer's claimed from-zero
convergence bound: the cold path writes the sharp measured sweep count, while
`update_into` and the recursive runtime write the grounding's universal
`min(N, M + 1)`, because a warm sweep count is not a from-zero bound.
The source identity hashes the source-schema name followed by the compact serde
serialization of the typed Program, including declaration order, facts, rules
and symmetries. It binds that exact typed source; it is not a semantic canonical
form or a publisher signature.

Verification requires the caller's source, reconstructs its complete grounding,
checks binding and `rounds ≤ min(N, M + 1)`, then uses the independent semi-naive
graph checker with exactly that many rule scans. Its difference propagation is
algorithmically distinct from the
producer's sparse full-product frontier. Both share source admission/grounding code. A fixed
point with unsupported cyclic values is rejected by replay from zero. A larger
round value can certify an earlier converged result, but a smaller insufficient
bound cannot. No result is accepted merely because its values satisfy the
equations.

The replay's `Budget` refusal is therefore reachable only for a false claim.
Every admitted source is fixed within `min(N, M + 1)` synchronous rounds over
every input vector — the Lean modules `WeightedRules.Convergence` (scalar bound
N) and `WeightedRules.OrderedConvergence` (`rule_output_fixed`,
`fixed_after_outputs`, `rule_output_least`: bound M + 1 for every ordered
inflationary carrier) prove it, with `WeightedRules.ConvergenceSharpness` the
companion sharpness development — so a certificate that claims the admitted
maximum always replays to fixedness. The measurement is available without a wire field:
the replay returns the number of scans it performed, `VerifiedGraph::rounds` and
`Verified::rounds` expose it, and that count is the least budget the same replay
would have accepted. For a cold certificate it equals the producer's `rounds`.

Because `round_bound` depends only on the grounded equations, and `with_fact`
changes only the input vector, one `round_bound` admitted at the initial verify
stays a valid from-zero budget for every later input of the same grounding.
`RecursiveQuery` relies on that: the `VerifiedGraph` retains its `max_rounds`
from the initial verification and reuses it for every `replace_input`. The
warm-start side is covered by `WeightedRules.Incremental`
(`iterate_le_iterateFrom`, `improved_iterateFrom_bound`,
`improved_iterateFrom_fixed`): the warm iterate from the old solution under
improved inputs lies between the fresh iterate and the new least solution, so
every from-zero bound is also a warm-start bound.

`with_fact` replaces the aggregate fact at a declared tuple, normalizing duplicates;
the carrier's zero (infinity, or `0` for a Boolean source) removes that fact. Admission rechecks the source and its symmetries.
`update_into` propagates improvements from a workspace bound to the old source;
any worsening restarts evaluation. A completed workspace can produce its certificate
through `current_certificate`. Incremental sweep counts describe the update work;
their certificates claim the independent from-zero bound `min(N, M + 1)`. Failed execution
invalidates workspace binding; transactional callers use a separate candidate copy.
Mutable worker buffers reserve an unused cache line after their logical payloads.

Round convention. The producer counts sweeps over the rules: the `rounds` value
returned by evaluation is the number of sweeps that changed some coordinate plus
the final sweep that changes nothing, and a source whose grounded inputs are all
infinity reports zero. The formal contract counts iterates: iterate zero is the
all-infinity valuation and iterate one loads the inputs. Under these two
conventions the producer's count equals the least index at which the
synchronous iterate from zero is fixed, so a certificate is accepted at its own
round count and rejected one round earlier. The same identity holds for
`update_into`: loading the lowered inputs is the first warm step, so its sweep
count is the least replay count at which the synchronous iterate from the held
values under the new inputs is fixed. Both identities, and agreement of the
producer's grounding with hand-written scalar programs, are checked by kernel
reduction on producer-emitted tables in the Lean `WeightedRules.RoundConvention`
modules; the `lean_boundary_fixtures` example emits those tables.

Support certificates. A second certificate schema,
`finite-min-plus-support-certificate.v1` (`finite-boolean-support-certificate.v1`
for a Boolean source), carries the values together with a derivation rank and
a rule witness per coordinate: witness zero names the base fact (or the
carrier's zero), witness `k + 1` names grounded product `k`. A valuation is the
least solution exactly when it is locally fixed (the certified output absorbs
its base fact and every listed product) and every nonzero coordinate is
justified by its witness with both factors of strictly smaller rank; the rank
excludes unsupported cycles. Checking is one pass over the coordinates and one
over the products and does not replay the iteration, so its cost is independent
of the round count. The checker uses only the semiring operations, so one
implementation serves both carriers. The producer derives ranks and witnesses
in a cold pass after the solve; `verify_support` is the native checker and the
Lean module `WeightedRules.Support` proves the statement and checks the same
min-plus certificates by kernel reduction. A raw scalar program can be admitted through `from_scalars`,
which expresses it as a source over one unary relation with constant-only rules.

### Checking without a list of products

`ergodis_verify::unlisted` checks both kinds of certificate for programs that are
too large to list. It reads the caller's source and the certificate. From the source
it takes the admitted atoms, the input value of each slot and the source identity.
It works out the slots of each product, and the product that a witness number
names, with its own arithmetic. It takes nothing else from the evaluator: it
computes the rounds of a value certificate itself, and it checks each rank and
witness of a support certificate.

It accepts when three things hold for the claimed values `v`.

1. *Closed.* `v` absorbs every input, and for every product of every rule `v` of the
   output absorbs `v` of the left factor times `v` of the right factor. The pass
   visits every choice of labels for the variables of every rule. It skips a run of
   choices only when they share a factor whose value is zero, because each product is
   then zero.
2. *Derived.* Every value that is not zero equals its input, or equals a product whose
   factors were derived before it. For a value certificate the checker finds these
   derivations round by round, starting from the inputs. For a support certificate it
   checks that the named product has this output and this value, and that both factors
   have smaller ranks.
3. *Nothing hidden.* No product has two factors that are present and an output that is
   absent.

These give exact least costs. By induction on a derivation of a fact, using the first
condition at each step, no derivation costs less than the claimed value. By induction
on the round or the rank, using the second, each value that is not zero is the cost of
some derivation. So each finite value is the least cost. Suppose that a fact with an
infinite value had a derivation. Follow the absent facts down it to one whose own
factors are all present. It is not an input, since the first condition gives an input
its value. So it is the output of a product with two present factors, which the third
condition excludes. A fact that is left out therefore has no derivation at any cost,
and a least cost of 4294967295 or more is refused with `Error::CostLimit`.

The search for derivations in the second condition can only refuse: a product that it
overlooked would leave a value without a derivation. The rounds that it counts are
those of the replay above. A value is reached in the round after the later of its
factors, for the product that allows the earliest round. The certificate must claim at
least that many rounds and at most `min(N, M + 1)`. Each product is visited a bounded
number of times, once in the first condition and at most twice in the second, whatever
the costs and the number of rounds. The first two conditions are those of the support
certificate that the Lean module `WeightedRules.Support` treats; the Rust code is not
itself verified.

The evaluator for these programs, `ergodis_rules::ordered`, settles facts in order of
cost and then of the height of their derivation, so it also tries each product at most
twice. On programs that both admit, its value certificate equals that of
`WeightedRulePlan`. Its support certificate can name another derivation of the same
cost.

The claim concerns the supplied finite equations over the bounded carrier.
`u32::MAX` is infinity and finite sums saturate there. The native checkers also
refuse a result in which a sum saturated and hid a derivable fact, so the values
they accept are the exact least costs.

Both Lean packages prove that this check is enough. Their `IsLeastCost` adds costs
as natural numbers with no upper limit. It says that a finite value is exactly the
least cost of a derivation, and that an infinite value means the fact has no
derivation at any cost.

- In the package without Mathlib (`lean/core`), the check is part of
  `checkSupport`. `Ergodis.checkSupport_leastCost` proves `IsLeastCost` for every
  accepted certificate, and `Ergodis.checkSupport_refuses` proves that no
  certificate is accepted for a program with a fact over the limit. The tactic
  `by ergodis` proves goals of the form `IsLeastCost P (listState values)`.
- In `WeightedRules`, the certificate checkers and `IsLeastFixed` remain
  statements about the bounded carrier, where infinite alone does not mean
  underivable. The check is the separate function `noHiddenCost`, and
  `WeightedRules.IsLeastFixed.leastCost` proves `IsLeastCost` from the two
  together. `ergodis_solution`, `ergodis_improvement` and
  `ergodis_support_solution` refuse values that fail the check.

Both packages also prove, as `hidden_of_scan`, that the check fails only when some
derivable fact really is reported as infinite.

The Lean contract states scalar laws, monotone polynomial semantics, lowering
commutation, symmetry invariance and finite-certificate leastness. Its concrete
bounded min-plus example checks the same 21-coordinate distance system by kernel
reduction. This does not formally verify the Rust parser, JSON codec, grounding
implementation or C ABI. A complete bijection between ground relation tuples and
scalar coordinates, together with an explicit source-step commutation proof,
transports certificate leastness to the source relation semantics.

The formal terminal declarations are `WeightedRules.certificate_least`,
`WeightedRules.boundedMinPlus_zero_stable`, `WeightedRules.boundedMinus`,
`WeightedRules.distance_least`, `WeightedRules.distance_values`,
`WeightedRules.relational_certificate_least` and
`WeightedRules.IsLeastFixed.leastCost`, in `WeightedRules.Contract`,
`WeightedRules.BoundedMinPlus`, `WeightedRules.Relations` and
`WeightedRules.LeastCost`.

## Portable Provider

The crate builds as both a Rust library and a native/WASM dynamic library.
`ergodis_module_v1` exposes the existing native `Api`; the standard
`ergodis_abi/create/invoke/destroy/alloc/free` exports support the existing WASM
module host. Buffers are borrowed per call and must be disjoint and valid.

| Operation | Input and result |
|---|---|
| DESCRIBE (0) | Handle zero, empty input → provider descriptor |
| PREPARE (1) | Handle zero, Program JSON → 8-byte little-endian plan handle |
| WORKSPACE (2) | Plan handle, empty input → 8-byte workspace handle |
| EXECUTE (3), selector 1 | Workspace handle, u32-LE selector only → certificate JSON in the source's carrier format |
| EXECUTE (3), selector 2 | Workspace handle, selector followed by certificate JSON → `{"verified":true}` on successful independent replay |
| EXECUTE (3), selector 3 | Workspace handle, selector only → support certificate JSON (values, derivation ranks, rule witnesses) for the completed valuation |
| EXECUTE (3), selector 4 | Workspace handle, selector followed by support certificate JSON → `{"verified":true}` after the one-pass support check |
| RELEASE (4) | Plan or workspace handle, empty input → empty output |

A program over the largest cost is refused by selector 1 with the status
`INVALID` (1), as are a malformed program and a rejected certificate. The module
interface does not name the fact; the Rust interface does.

Instances bind handles to a nonzero host nonce. Each supports 32 lifetime plan
allocations and 32 lifetime workspace allocations. Released slots are not
reused. A plan cannot be released while its workspaces remain live. Stale,
foreign-instance and released handles are rejected; failures report zero
written bytes. Evaluating twice resets the workspace and yields the same result.

Tests include a live Python Floyd-Warshall oracle, malformed and mutated sources,
certificate and symmetry mutations, zero-allocation evaluation, four independent
workspaces, generated Boolean programs against a naive Boolean oracle and the
min-plus lift, and native/actual-WASM ABI replay through the existing browser host.
Generated properties additionally cover the round budget (chains, where the
bound is sharp and the producer and the replay agree on the count), declared
symmetry invariance of both certificate kinds, source binding across two
programs of equal scalar count, the streamed incremental identity against a full
re-grounding over random update sequences, programs near the largest cost
against exact `u128` arithmetic, the algebra laws of both carriers,
and sequences of fact replacements through the recursive runtime against a fresh
from-zero verification. No benchmark ranking or optimized recursive runtime is
asserted.

The `replay_profile` example carries three fixtures and two evaluators. Its
`competitive` fixture — the forward half of the complete graph with edge costs
convex in hop length — keeps at least half of the output coordinates improving
in each of the first `domain / 2` rounds, and its `full-scan` evaluator is a
plain synchronous Kleene pass over every grounded product. The frontier loses on
that pair: the frontier is a policy choice, not a free win.

## Replay

From the repository root, enter `nix develop path:./nix#wasm` for the pinned Cargo, Rust,
Python, Node.js and lld tools, then run:

```sh
cargo test -p ergodis-rules -p ergodis-rules-module -p ergodis-verify -p ergodis-contract
cargo build -p ergodis-rules-module --release
rule_target=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
rule_cache="${XDG_CACHE_HOME:-$HOME/.cache}/ergodis/rule-contract"
mkdir -p "$rule_cache"
python3 crates/rules-module/tests/native_abi.py "$rule_target/release/libergodis_rules_module.so" "$rule_cache/native.json"
RUSTFLAGS='-C linker=wasm-ld' cargo build -p ergodis-rules-module --release --target wasm32-unknown-unknown
node crates/rules-module/tests/wasm_abi.mjs "$rule_target/wasm32-unknown-unknown/release/ergodis_rules_module.wasm" "$rule_cache/native.json"
```

The native command shown targets Linux's shared-library filename. The WASM replay
uses the existing `ModuleProvider` host, checks a byte-identical native certificate,
and compares 128 additional programs with the independent Python oracle.
To regenerate the retained certificate deliberately, supply
`crates/rules/tests/distance.certificate.json` as the native script's third argument,
then rerun the tests. Ordinary replay leaves the tracked certificate unchanged.
