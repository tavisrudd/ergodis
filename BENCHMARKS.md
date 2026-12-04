# ergodis benchmarks

This document records bounded performance evidence, replay commands, and
backend-specific measurement notes. See [README.md](README.md) for installation
and use, and [docs/getting-started.md](docs/getting-started.md) for local test
setup.

## Contents

- [Where it loses](#where-it-loses)
- [Application-example comparisons](#application-example-comparisons)
- [Every budget of a precedence schedule](#every-budget-of-a-precedence-schedule)
- [Exact subset sum and random-load scheduling against CP-SAT and Z3](#exact-subset-sum-and-random-load-scheduling-against-cp-sat-and-z3)
- [Negative-control tier](#negative-control-tier)
- [Datalog against Soufflé](#datalog-against-soufflé)
- [Official MATA-corpus minimization](#official-mata-corpus-minimization)
- [A structured CNF instance, and the suite it was selected from](#a-structured-cnf-instance-and-the-suite-it-was-selected-from)
- [Exact CSS distance on published quantum LDPC codes](#exact-css-distance-on-published-quantum-ldpc-codes)
- [Bounded performance evidence](#bounded-performance-evidence)
- [GF(27) maximal arcs](#gf27-maximal-arcs)

These measurements distinguish implementations, inputs and preparation modes.
They do not by themselves measure how Evolve discovers a useful transformation.
A discovery comparison must also count candidate generation, failed checks and
preparation before crediting later solve savings. Warm execution is evidence
about reuse cost, not evidence that the reused structure was learned.

## Where it loses

All thirteen measured random-load scheduling optima have checked certificates:
ten root-price proofs and three include/exclude partition proofs. The October 21
compiled-control and encoding cohort gives Ergodis the lower median on all four
frozen inputs under both cold and warm clocks. The 24-demand cold comparison is
10.30 versus 13.52 ms, and warm is 9.57 versus 12.07 ms, against C++ CP-SAT
linear rows. Both observed ranges overlap. The close 12-demand warm comparison
is 4.27 versus 4.51 ms, also with overlapping ranges. Independent checking is
separate; scheduling proof production and the declared JSON construction are
paid. See [the compiled controls](#compiled-controls-encodings-and-measured-worker-use).

The 40-item subset returns a checked witness in 4.55 ms cold against Python
CP-SAT's 12.64 ms, and 4.10 ms warm against C++ CP-SAT's 10.62 ms. Python
reference arms, alternative encodings, unsupported cases and measured worker
use remain visible. These are post-import/input operations with separate
checking, not startup timings or a generic engine ranking.

At the bounded 524,288-state capacity, the precedence surface proves all
16 budgets on 17 of 18 graphs. On the 91-task rollout both solvers prove
fifteen budgets. Budget [4, 3] remains open for both: the lower bound is 14
and a replayed schedule takes 15 rounds. The retained October 13 eight-worker
operation cohort spans median ratios 4.37–23,452 on sixteen complete pairs;
incomplete grids have no completed exact-time ratio. The one-worker grid
refresh is deferred, and its earlier coverage labels remain explicit.

The September 36-task contended single-budget comparison records a historical
solve-stage loss: 111.6 versus CP-SAT's 48.1 ms cold, and 114.4 versus
24.6 ms per warm solve, under its recorded in-process boundary. See the
[contended discussion](#the-repair-dag-row-measures-a-fast-path-not-the-subset-descent).
The [Datalog comparisons](#datalog-against-soufflé)
also retain memory, CPU and elapsed-time losses on several queries. Those
specialized compiled controls have separate measurements from native Z3.

## Application-example comparisons

**Current post-import operation comparisons.** The four rows below exclude
Python startup, imports, argument parsing and source-parameter loading. Both
arms pay fresh model construction, solving and original-witness extraction.
Independent answer checking and JSON output are separate. Seven rotated
fresh-process pairs run on CPU 9 of the AMD Ryzen AI 9 HX 370; each control
uses one worker. Results are medians, with observed minimum–maximum ranges.

| Original input | Ergodis operation | Matched control operation | Ratio |
| :------------- | ----------------: | ------------------------: | ----: |
| Azure LRC, 100,000 requests | 0.003657 ms (0.002384–0.005350) | HiGHS, 1.854713 ms (1.625076–13.576465) | 507x |
| Repair DAG, 63 tasks | 0.019697 ms (0.018274–0.876432) | CP-SAT interval model, 48.039224 ms (45.038217–60.893234) | 2,439x |
| GPU MDS, 10,000 shards | 0.461710 ms (0.443726–0.833051) | OR-Tools max-flow, 58.698148 ms (55.236273–110.545781) | 127x |
| QC-LDPC, lift 50,000, weight four | 2.546201 ms (2.259246–3.255320) | CryptoMiniSat XOR, 712.120625 ms (705.587924–719.702922) | 280x |

The controls use OR-Tools 9.14.6206, SciPy 1.16.1 with HiGHS 1.8.0, and
CryptoMiniSat 5.14.7. The max-flow control inserts arcs and extracts flows
in bulk rather than making a Python call per arc. An import audit found no
lazy imports in these clocks. Original witnesses pass independent replay;
the QC row is the same exact infeasibility decision. These are comparisons
of the implemented API models and do not establish superiority over every
formulation or compiled-native control. The application adapters and retained
samples are maintained with the application tooling, outside this general
kernel repository. Earlier process-time ratios below are diagnostic history.
The separate compiled native Z3 comparisons retain their declared clocks.

These benchmarks ask six concrete questions about storage and coding systems.
Each example preserves the structure of its source problem rather than first
flattening it into generic Boolean variables.

### What the scenarios mean

**Distributed XOR repair (Ceph-style).** Ceph is a distributed object-storage
system. This synthetic Ceph-style case models an object protected by several
layers of XOR parity. Each layer offers alternative helper paths, so the number
of minimal repair sets doubles repeatedly. The benchmark constructs the
complete family of minimal surviving helper sets and keeps it available for
reliability and scheduling queries. A zero-suppressed decision diagram (ZDD)
stores this set family by sharing repeated choices instead of listing every set.

**Cloud repair batching (Azure-style).** A locally repairable code (LRC) is
designed so that a missing fragment can usually be rebuilt from a small nearby
group instead of reading the whole codeword. The benchmark uses a published
layout for Microsoft's Azure code. Many data fragments fail while nine storage
or upgrade domains have separate capacity limits. Each fragment can be
repaired locally or through either of two global parities, and those choices
load the domains differently. The benchmark chooses the repair mode for every
request to maximize the number served; the large instance contains 100,000
requests but only six distinct load types.

**Repair dependency graph.** A directed acyclic graph (DAG) records which repair
tasks must finish before other tasks can start. Several ready tasks may run
together if their combined resource loads fit within the slot capacities. The
benchmark finds the shortest valid schedule and returns the tasks assigned to
each slot.

**Sparse graph-code failure search.** A low-density parity-check (LDPC) code is
an error-correcting code defined by a sparse graph. In a quasi-cyclic (QC) LDPC
code, a large graph is assembled by cyclically shifting a small template.
Certain small groups of variables can trap an iterative decoder or prevent it
from making progress. The benchmark asks whether such a group of a prescribed
size exists and returns it when it does. The repeated cyclic structure and the
graph components replace a search over all subsets of the large code.

**Vector repair.** One physical storage node may hold several subpacketized
symbols, but reading any number of its symbols incurs one node cost. The
benchmark finds the fewest physical nodes whose combined linear span contains
the requested target subspace and returns those nodes.

**GPU checkpoint recovery.** A maximum-distance-separable (MDS) code lets any
sufficiently large set of surviving checkpoint shards reconstruct a failure.
The shards are spread across GPU nodes and racks, and a failed batch must be
rebuilt without exceeding per-node and same-rack or cross-rack transfer
capacities. The benchmark decides aggregate feasibility first and then emits
every concrete helper-shard assignment. It models repair traffic after
placement is fixed, not GPU execution or overlap with training.

### Headline results

The rows below are bounded demonstrations of these six application models, not
a claim that the subcommand is a complete storage or coding suite. Every
control reproduces the same exact support family, optimum, or feasibility
verdict, as applicable.

Read the chart as six separate matched comparisons, not as a ranking of the
applications or controls. The Ceph row asks for an entire support family and
therefore compares two compressed family representations. The other rows ask
for an optimum or an exact feasibility decision. Every multiplier is the
control time divided by the ergodis time: `1,000x` means that the control took
1,000 times as long to return the same exact result. The largest gains occur
when the algebra reduces a large raw model to a few load types, graph
components, or aggregate capacity totals before the exact solve begins.

### Historical application process timings

The following original table includes Python startup and is retained only as
diagnostic history. Its multipliers are not current solver rankings.

| application      | bounded instance                  | matched exact control          | cold wall/solve | cold speedup | warm speedup |
| :--------------- | :-------------------------------- | :----------------------------- | :-------------- | -----------: | -----------: |
| Ceph XOR         | 8 diamonds, 256 minimal supports  | Graphillion ZDD family closure | 3.014 / 101.628 ms | 33.71x | 22.94x |
| Azure LRC        | 100,000 demands, domain cap 100k  | HiGHS counted integer model    | 2.886 / 462.015 ms | 160.45x | 160.21x |
| Repair DAG       | 3 layers x 21 tasks               | CP-SAT interval scheduling     | 2.983 / 500.139 ms | 167.12x | 275.15x |
| QC-LDPC          | lift 50,000, weight 4             | CryptoMiniSat native XOR       | 6.983 / 1,339.715 ms | 190.45x | 39.72x |
| vector node span | 64 nodes, 2 symbols per node      | CryptoMiniSat native XOR       | 2.854 / 216.151 ms | 75.72x | 64.90x |
| GPU MDS          | 10,000 shards, k=6,000, 64 failed | OR-Tools bipartite max-flow    | 3.803 / 393.213 ms | 102.42x | 103.23x |

| application      | ergodis RSS | control RSS |
| :--------------- | ----------: | ----------: |
| Ceph XOR         |     2.1 MiB |    20.6 MiB |
| Azure LRC        |     2.0 MiB |    61.8 MiB |
| Repair DAG       |     2.0 MiB |    79.6 MiB |
| QC-LDPC          |     3.8 MiB |   231.9 MiB |
| vector node span |     1.9 MiB |    20.9 MiB |
| GPU MDS          |     3.3 MiB |    69.2 MiB |

### Matched native Z3 application comparison

The existing application inputs also have direct Z3 4.16.0 models. This
separate cohort includes process startup, model construction and every solve,
with one query in the cold profile and eight in the warm profile. Seven
rotated fresh-process rounds use CPU 3 on the current shared host, with the
powersave governor and boost enabled. Older CP-SAT, HiGHS and CryptoMiniSat
cohorts above retain their own clocks. Completed times are geometric means
with 95% intervals; no ratio crosses cohorts.

Azure uses the counted integer model with the same six request types and
nine domain constraints. The repair DAG uses integer start rounds, previous-
layer precedence and resource exclusions. QC-LDPC uses binary parity
constraints and exact weight four; vector repair uses shared node choices,
per-demand XOR coefficients and separate infeasibility/feasibility checks at
three/four nodes. The GF(4) tower and Hamming code use the original direct
binary coefficient constraints and support objectives. Z3 must prove the
objective bounds equal its model value before an optimum is accepted.
The Hamming control must prove the nonzero-sector optimum before applying
the same zero-sector comparison as the native driver.

| Input / profile | Ergodis | Z3 |
| :-- | --: | --: |
| azure_lrc_batch:cold | 2.47 ms [2.07, 2.94] | 13.33 ms [7.91, 22.47] |
| azure_lrc_batch:warm_batch | 2.56 ms [2.41, 2.73] | 20.31 ms [19.97, 20.66] |
| qc_ldpc_codeword:cold | 6.11 ms [5.84, 6.39] | 972.13 ms [950.44, 994.31] |
| qc_ldpc_codeword:warm_batch | 25.15 ms [23.16, 27.32] | 4958.42 ms [4726.84, 5201.35] |
| repair_dag:cold | 3.01 ms [2.43, 3.74] | 6132.32 ms [5250.95, 7161.63] |
| repair_dag:warm_batch | 3.61 ms [2.58, 5.05] | process limit, 10 s |
| vector_node_span:cold | 3.29 ms [2.85, 3.81] | 151.90 ms [145.47, 158.61] |
| vector_node_span:warm_batch | 3.36 ms [3.02, 3.73] | 998.48 ms [991.49, 1005.52] |
| hamming_outer_lrc:cold | 224.55 ms [223.73, 225.38] | process limit, 10 s |
| hamming_outer_lrc:warm_batch | 1750.63 ms [1736.87, 1764.50] | process limit, 10 s |
| represented_gf4_tower:cold | 4.22 ms [3.46, 5.14] | process limit, 10 s |
| represented_gf4_tower:warm_batch | 7.21 ms [6.96, 7.46] | process limit, 10 s |

Every completed Z3 result matches the native checksum exactly. Ergodis is
faster on all completed paired profiles. Z3 exceeds the 10-second process
limit on both tower and Hamming profiles and the eight-query repair-DAG
batch. Those are incomplete outcomes, not exact-time ratios. No Z3 speed
loss is observed in this bounded cohort; existing losses elsewhere remain.
The complete raw samples and build provenance are in
`evidence/z3-applications.json`, `evidence/z3-applications-extended.json`
and their `.raw.jsonl` files. Rebuild with `scripts/build-z3-datalog.sh`
and repeat with `scripts/z3_application_comparison.py`. The ZDD-family
and maximum-flow comparisons use different controls and are outside this
CP-SAT/HiGHS/XOR application comparison.

### Methodology

Each row uses a formulation-specific open-source control that matches the
question being answered. The corrected protocol starts a fresh process for
each sample, includes state or model construction and implementation startup,
and records process high-water RSS. Seven paired rounds run with the same CPU
affinity in rotated order. Cold profiles perform one solve per process;
warm-batch profiles perform eight solves on both sides and normalize external
wall time per solve. The table reports medians from unrounded samples.

The controls establish exact equality of the support family, optimum, or
feasibility verdict rather than agreement on a heuristic score. Raw samples,
checksums, package versions, and replay commands are recorded in
`evidence/application-readme-ab.json`; the line-buffered raw transcript is
adjacent. Evidence records the machine as a `host_id`: a random identifier
generated once per machine, so that runs taken on the same hardware stay
groupable without naming it. The CPU model, core and thread counts, memory,
kernel release, and architecture sit beside it, which is what a reader needs to
judge a time. Commercial solvers and domain-specific LDPC enumerators are not
included, so these measurements support only the declared instance
comparisons.

The same six applications also carry a standing no-regression record against a
retained baseline executable, so a change to the engine is measured on the rows
users see rather than on microcases alone.
`evidence/original-rust-head-to-head.json` holds 101 pairs per application of
that saved baseline against the current build, run as fresh processes in rotated
order under fixed CPU affinity, with paired t scores on raw differences and on
log ratios. The median candidate-to-baseline ratios are 1.001 for Azure-style
batching, 1.003 for Ceph-style XOR repair, 1.011 for GPU-checkpoint MDS, 0.985
for QC-LDPC codeword search, 0.985 for the repair DAG and 1.012 for vector node
span: every application within about 1.5% either way, which is the intended
reading — nothing moved. `evidence/original-rust-rerun.json` is the Ergodis-only
rerun of the same six under the same protocol.

The outcome strength is not identical across rows. Each control returns the
same support family, optimum, or feasibility verdict, as applicable; ergodis
often returns a richer application-level object:

| application      | exact control establishes        | additional ergodis output                                      |
| :--------------- | :------------------------------- | :------------------------------------------------------------- |
| Ceph XOR         | compact exact 256-support family | packed exact ZDD, canonical support, and closure-work counters |
| Azure LRC        | maximum repaired count           | mode counts, all nine loads, direct capacity check             |
| Repair DAG       | optimal makespan and schedule    | canonical task batches and ready-state count                   |
| QC-LDPC          | no weight-four codeword          | component reason; normalized witness when feasible             |
| vector node span | optimum is four nodes            | canonical helpers, span count, transition count                |
| GPU MDS          | feasible full helper flow        | every helper shard, node/rack loads, cyclic witness            |

The compressed Ceph kernel removes the earlier explicit-antichain bottleneck.
It retains the exponentially branching family as a packed ZDD, then reuses that
state for exact reliability and resource-aware scheduling without materializing
the supports.  The Graphillion samples above are unchanged; only the affected
Rust measurements were rerun.

| diamonds | represented supports | compressed family | exact reliability | scheduling quotient |
| -------: | -------------------: | ----------------: | ----------------: | ------------------: |
|       10 |                1,024 |             89 us |            100 us |              102 us |
|       30 |        1,073,741,824 |          1,002 us |          1,083 us |            1,101 us |
|       80 |       2^80 = 1.21e24 |  not materialized |          6,722 us |            7,727 us |

At ten diamonds, the previous explicit Rust path takes 728,737 us and 10.2 MiB
to materialize 1,024 supports.  The reliability column instead returns exact
success counts by available-helper cardinality.  The scheduling column compiles
the family to a Pareto-minimal two-domain load frontier, solves two demands,
and retains a representative helper support for each selected load vector.

The large wins come from mathematical reductions: six demand types for Azure
LRC, full-ready-set dominance for unit repair DAGs, connected components for
degree-two QC parity checks, quotienting identical generated node subspaces,
and aggregate MDS capacity followed by cyclic witness realization. The GPU
row is particularly diagnostic: max-flow is the natural general exact model,
but the symmetric placement theorem removes its complete
failure-by-survivor graph while still emitting all 384,000 assignments.

Direct CP-SAT remains as a common stress control rather than the headline
comparison:

| application / control            | bounded instance                  | ergodis time | CP-SAT time | outcome              |
| :------------------------------- | :-------------------------------- | -----------: | ----------: | :------------------- |
| Azure LRC / direct CP-SAT        | 100,000 demands, domain cap 100k  |        <1 us |      8.95 s | ergodis 319,347,596x |
| Azure LRC / counted CP-SAT       | same six-type quotient            |        <1 us |    1,732 us | ergodis 61,799x      |
| Repair DAG / direct CP-SAT       | 3 layers x 21 tasks               |         2 us |      1.20 s | ergodis 494,061x     |
| QC-LDPC / direct CP-SAT          | lift 50,000, weight 4             |     1,517 us |      1.52 s | ergodis 1,001x       |
| vector node span / direct CP-SAT | 64 nodes, 2 symbols per node      |        10 us |      1.21 s | ergodis 117,097x     |
| GPU MDS / direct CP-SAT          | 10,000 shards, k=6,000, 64 failed |       100 us |     11.82 s | ergodis 118,014x     |

| application / control     | ergodis RSS | CP-SAT RSS |
| :------------------------ | ----------: | ---------: |
| Azure LRC / direct        |     2.2 MiB |  916.6 MiB |
| Azure LRC / counted       |     2.2 MiB |   75.5 MiB |
| Repair DAG / direct       |     2.3 MiB |  145.5 MiB |
| QC-LDPC / direct          |     4.0 MiB |  381.6 MiB |
| vector node span / direct |     2.2 MiB |   85.9 MiB |
| GPU MDS / direct          |     3.6 MiB |    1.9 GiB |

When all replacements share a rack and every survivor is remote from the
replacement nodes, the GPU compiler first aggregates feasible reads by helper
node and rack tier, then realizes the resulting shard degrees cyclically. This
avoids both the exponential helper-family enumeration and the complete
failure-by-shard flow graph while still returning all 384,000 helper
assignments. Other placements retain the general exact scheduler. The direct
Azure and GPU rows each use one completed CP-SAT proof; their solves take
seconds and peak near 1 and 2 GiB respectively. The counted Azure control and
the other CP-SAT rows use seven rounds, as do all Rust rows. These are
formulation-specific results, not a universal solver ranking. The matched
controls use eleven rounds. Counted CP-SAT is 5,168x faster than direct CP-SAT
on the Azure instance, but ergodis is faster than both. Raw samples, RSS,
checksums, artifact hashes, and
exact package versions are stored in `evidence/benchmarks.json`; replay with:

```text
python/run_benchmarks.py --write --applications-only --ab-rounds 7
python/run_benchmarks.py --write --application-sota-only --ab-rounds 11
nix develop path:./nix -c uv run --no-project \
  --with pycryptosat==5.14.7 --with graphillion==2.1 \
  python3 python/verify_baseline_encodings.py
```

### The repair-DAG row measures a fast path, not the subset descent

The repair-DAG row above uses unit capacities and one distinct resource per
task, so every ready set fits the capacities whole,
`schedule_repair_dag` takes its whole-ready fast path at each layer, and the
instance visits four search states per solve. That row therefore never enters
the subset descent over ready sets, which is where the kernel's cost lives. It
is a valid row for the question it asks and it is unchanged; it is simply not
diagnostic of the descent.

The current descent returns the same exact six-slot original-task schedule in
seven popped states instead of 9,955. Competitive timings have not been
refreshed, so no current ranking against CP-SAT is claimed.

**Historical September comparison.** The 9,955-state result and competitive
timings below describe the old subset descent retained in
`evidence/repair-dag-contended-ab.json`.

A contended companion instance measured the old descent. It keeps the layered
precedence structure and contends two shared resource dimensions of capacity
three, with task `j` of every layer loading one unit of dimension `j mod 2`, so
an initial ready set does not fit whole; residual ready sets can fit. Three
predictions were fixed before the row was measured: the state count rises far above four, the optimal makespan rises above
the layer count, and ergodis still wins but by much less than the published
row's 167x.

| row | instance | states examined | optimal makespan | ergodis cold | control cold | ergodis warm | control warm |
| :-- | :------- | --------------: | ---------------: | -----------: | -----------: | -----------: | -----------: |
| repair DAG, published  | 3 layers x 21 tasks, unit capacity | 4 | 3 | 2.983 ms | 500.139 ms | -- | -- |
| repair DAG, contended | 3 layers x 12 tasks, 2 dimensions at capacity 3 | 9,955 | 6 | 116.3 ms | 509.7 ms | 115.2 ms | 83.5 ms |

The first two historical predictions hold: four states became 9,955 and the
makespan doubled. The third was wrong. OR-Tools 9.14 CP-SAT, using cumulative
unit intervals and one worker, proved the same optimum of six. The table's
whole-process cold margin includes the control's interpreter and imports and
is not a solver-speed claim. Under the recorded in-process boundary, the cold
control solved in 48.1 ms against ergodis's 111.6 ms; the eight-solve warm
profile was 24.6 versus 114.4 ms per solve. Historical peak RSS was 2.7 MiB
for ergodis and 74.0 MiB for the control.

The old descent enumerated every subset of a contended ready mask, with cost
exponential in ready-set width; CP-SAT propagated the cumulative constraint.
September's absolute times retain their original host and stage limitations: frequency
boost was enabled, and the paired, rotated comparison reproduced across two
independent seven-round runs. Raw samples, hashes and the protocol remain in
`evidence/repair-dag-contended-ab.json`. The historical reproduction recipe
requires that evidence's recorded source revision:

```text
nix develop path:./nix -c \
  cargo build --release --example repair_dag_contended
python3 python/run_repair_dag_contended_ab.py \
  --ergodis <shared-target-dir>/release/examples/repair_dag_contended \
  --python <application-ab-venv>/bin/python \
  --width 12 --layers 3 --capacity 3 --rounds 7 --cpu 3 \
  --raw-jsonl evidence/repair-dag-contended-ab.raw.jsonl \
  --output evidence/repair-dag-contended-ab.json
```

## Every budget of a precedence schedule

**Earlier process-time rankings are withdrawn.** The historical cohorts
below included Python interpreter/import startup in their headline clocks.
The current operation cohort excludes that cost and input loading, and pays
preparation, model construction, solving and schedule extraction. Original
answers, work and proof coverage remain valid under their recorded cohorts.

The blast-radius example plans the rollout of a fix: every affected package
is rebuilt after the affected packages it depends on, and every affected
service is redeployed after its rebuild. Each task takes one round; a rebuild
uses a build runner and a redeploy a deploy slot. The page asks for the
fewest rounds under each of 16 budgets, one to four runners by one to four
deploy slots. The precedence surface (`ergodis::precedence_surface`) answers
all 16 from one preparation: it gives every budget a list schedule and a
lower bound, then searches the sets of finished tasks once, in order of
size, for the budgets the bounds leave open. This comparison times that
against answering each budget separately with OR-Tools CP-SAT, with Z3, and
with Ergodis's single-budget scheduler `schedule_repair_dag`.

### Current operation comparison

Proof status as of October 30: the 91-task [4, 3] cell remains open at a
lower bound of 14 and a replayed 15-round schedule for Ergodis and both
eight-worker CP-SAT modes. Timings below retain the October 13 cohort;
no timing refresh accompanies this status.

October 13, 2026, AMD Ryzen AI 9 HX 370, Rust 1.95.0 and CP-SAT
9.14.6206 through its Python API. Ergodis uses CPU 3; CP-SAT has an eight-worker
budget on CPUs 0–7. Seven rotated native samples and completed-control
samples; bounded controls use three samples. The shared host’s one-minute
load ranged from 5.59 to 13.04, with boost enabled and the powersave governor.
Values are medians with observed minimum–maximum ranges, not confidence
intervals. All emitted schedules are independently replayed against original
task precedences and both resource capacities after the operation timer.

Both control modes are retained: a new model per budget and one model with
hints from neighboring budgets. Select the greatest guaranteed proof coverage
across every sample, then the lowest median. Ergodis closes seventeen grids;
CP-SAT closes sixteen. Their completed ratios span 4.37–23,452 times.
Incomplete whole grids are coverage results, without an exact speed ratio.

| Graph | Ergodis operation, ms [range] | Best CP-SAT eight-worker operation, ms [range] | Mode | Budgets proved, Ergodis / CP-SAT |
| :-- | --: | --: | :-- | :-- |
| rollout-1x2 | 0.152 [0.144, 0.258] | 86.058 [76.222, 101.905] | hinted | 16 / 16 |
| rollout-1x6 | 0.165 [0.156, 0.245] | 220.070 [195.933, 236.410] | hinted | 16 / 16 |
| rollout-1x12 | 0.174 [0.165, 0.262] | 536.754 [502.563, 761.629] | hinted | 16 / 16 |
| rollout-1x18 | 0.190 [0.185, 0.270] | 699.807 [641.130, 805.537] | hinted | 16 / 16 |
| rollout-2x8 | 10.459 [9.803, 14.142] | 1078.236 [1004.475, 1300.886] | separate | 16 / 16 |
| rollout-2x10 | 19.845 [19.015, 26.562] | 1178.621 [1089.189, 1476.930] | hinted | 16 / 16 |
| rollout-2x12 | 346.811 [342.192, 379.155] | 1514.193 [1469.907, 1756.078] | hinted | 16 / 16 |
| rollout-3x6 | 0.225 [0.221, 0.235] | 1312.870 [1238.502, 1431.687] | hinted | 16 / 16 |
| rollout-3x8 | 0.217 [0.202, 0.305] | 2174.190 [2032.170, 2528.809] | separate | 16 / 16 |
| rollout-3x12 | 0.669 [0.615, 0.741] | 10772.354 [10711.761, 12621.851] | separate | 15 / 15 |
| random-30-13 | 5.864 [5.567, 9.799] | 763.866 [712.124, 818.229] | separate | 16 / 16 |
| random-40-3 | 230.044 [226.908, 273.423] | 10514.698 [9915.924, 10892.931] | separate | 16 / 15 |
| random-48-11 | 10.842 [10.395, 11.260] | 2975.330 [2866.005, 3146.251] | hinted | 16 / 16 |
| random-56-12 | 528.722 [488.670, 808.753] | 6592.235 [5648.208, 12944.729] | hinted | 16 / 16 |
| random-60-11 | 360.193 [272.663, 437.423] | 6421.258 [5913.625, 6914.086] | hinted | 16 / 16 |
| layered-8x5-21 | 8.894 [8.605, 9.361] | 1846.313 [1794.887, 1965.791] | hinted | 16 / 16 |
| layered-10x5-22 | 43.285 [39.431, 59.891] | 3070.513 [2834.597, 3367.781] | hinted | 16 / 16 |
| layered-12x5-21 | 0.266 [0.258, 0.388] | 6233.801 [5684.015, 6688.049] | hinted | 16 / 16 |

The 60-task random graph takes 360 ms against 6.42 s, 17.8 times faster,
with every budget proved. Two teams of twelve take 347 ms against 1.51 s,
a 4.37-times margin. The 40-task random graph completes sixteen budgets
against the separate control’s fifteen; hinted CP-SAT proves fourteen to
fifteen. On the 91-task rollout both prove fifteen, with [4, 3] still at
14–15 rounds. One-worker CP-SAT and Z3 retain earlier coverage observations;
their operation timings still need a separate refresh. Compiled comparator
and actual thread-use audits remain open, rather than being inferred from
this Python-API cohort.

Support: `evidence/solver-operation-grid.json` and its `.raw.jsonl`. The
native driver emits every schedule; both controls extract task starts within
their operation clocks. The runner replays all returned schedules and checks
every proved optimum against the other arms before continuing.

```text
nix develop path:./nix -c cargo build --release --example precedence_grid_bench
python3 scripts/precedence_grid_comparison.py \
  --ergodis <retained-native-driver> --python <pinned-python> \
  --instances evidence/precedence-grid-instances.json \
  --raw-jsonl <raw.jsonl> --output <summary.json> \
  --arms surface,cpsat-separate-8,cpsat-hinted-8 \
  --rounds 7 --bounded-rounds 3 --cpu 3 --cpus 0-7 \
  --cell-limit 5 --state-capacity 524288
```

### Instances

All instances are in `evidence/precedence-grid-instances.json`, written by
`scripts/precedence_grid_instances.mjs`.

- **Rollouts** of the blast-radius page's registry with the most
  depended-on core library vulnerable. A team is a framework, its six most
  depended-on libraries and the first services built on them; a second and
  third team build on the next frameworks by rank. "Rollout, 2 × 10" is two
  teams of ten services. Rebuilds load the runner dimension, redeploys the
  deploy-slot dimension. Above 63 tasks the surface does not search; it
  returns each budget's list schedule and lower bound (`PrecedenceBounds`).
- **Random** DAGs: each earlier task is a predecessor with a fixed
  probability (one in 5 to 12 by instance), and each task loads one unit on
  one or both dimensions. Seeded.
- **Layered** DAGs: layers of equal width, each task after two tasks of the
  layer before, the same loads as the random DAGs. Seeded.

The random and layered instances were chosen from seeded candidates to cover
budgets the bounds settle, searches of every size, including two searches that
stopped at the original state capacity; they are not a sample of typical DAGs.

### Bounded beam closes the random-graph loss

Before the exhaustive finished-mask search, graphs of 48 through 63 tasks
try a width-1,024 beam on equal-capacity budgets whose list schedule is one
round above the lower bound. Its candidate, trace and membership pools are
presized; each cell permits at most 16,777,216 subset attempts and 131,072
candidate states. Beam truncation never proves a lower bound. Only a complete,
replayed original-task schedule changes an incumbent.

On the 60-task random graph, the beam finds 42-, 21-, 14- and 11-round
schedules for the four formerly open diagonal budgets. Each matches its
existing lower bound, so all sixteen budgets close before exact search,
leaving one root state and 148 bytes of retained search pools. The whole
native process takes 286 ms [285, 288] against the best measured eight-worker
CP-SAT mode’s 5.73 s [5.52, 6.04], a completed 20.0× comparison. Peak RSS is
9.4 MiB against 302.7 MiB. Both CP-SAT modes prove every budget in every round.
This supersedes the historical 85.4-second enlarged-search loss.

The four affected rows below use a fresh cohort: seven rotated rounds per
native and eight-worker CP-SAT arm, both separate and hinted CP-SAT modes,
whole-process timing, CPU 3 versus CPUs 0–7, and the unchanged five-second
per-budget limit. Older controls retain their separate cohorts and clocks.
No new exact-time ratio is inferred for the earlier bounded single-worker
CP-SAT or Z3 arms. Inputs, actual build provenance, CPU clock settings and
raw samples are in `evidence/precedence-grid-beam.json` and its `.raw.jsonl`.

Matched user-instruction checks on CPU 9 fall 84.55% on random-60, 91.06% on random-48,
38.68% on random-56 and 70.62% on layered-10x5. The tiny rollout remains
slightly cheaper after beam orchestration is extracted into a cold helper;
the two-team guard stays within the A/A null. On random-60, 22,954,836 bounded
subset attempts cost about 160 whole-process user instructions and 19 ns
per attempt from driver entry through the answer, including setup and witness
reconstruction. The nanosecond clock excludes loader startup and final JSON
printing. This establishes an
initial 200-instruction/25-ns budget on this input, not a universal bound.
The external clock cohort records native source `2a73bc78`. Subsequent
resource-arity specialization at entry preserves all answers and work counts,
while reducing matched instructions another 0.55–5.93% on the four affected
inputs. Those internal checks do not change the recorded CP-SAT timing ratios.
The latest browser replay records the specialized module’s actual fingerprint.
Candidate enumeration allocates nothing and has no common-path calls.
Presized selection and sorting occur between beam rounds; their cost remains
inside the measured process.

All 576 browser answers across both retained capacities independently replay
and agree with the clean native executable. The 60-task module uses 9 MiB of
WebAssembly linear memory, including transient beam preparation; this is
module heap, not Chromium’s total RSS. Source, input and loaded-module hashes
and full witnesses are in `evidence/precedence-grid-beam-browser.json`.

### Improved 91-task witness

The bounded scheduler now feeds cumulative resource supply over the next two
slots, trying this priority only on unsettled graphs above the 63-task search
limit. On the 91-task rollout, budget [3, 2] improves from 20 to 19 rounds and
matches the existing lower bound. Both native Ergodis and eight-worker CP-SAT
now prove the same 15 budgets; [4, 3] remains at 14–15 rounds for both.
In that increment, all other 287 grid answers and exact-search counters
were unchanged. Full
browser replay checks all 576 answers across both retained state capacities.

A fresh cohort uses seven native rounds and three bounded rounds for each
of CP-SAT’s separate and hinted eight-worker modes, retaining the five-second
per-budget limit and whole-process clock. Ergodis takes 3.29 ms [2.69, 7.60]
and 2.4 MiB; the selected hinted control takes at least 9.81 s [9.75, 10.32]
and 271.7 MiB. The separate control has the same proof coverage and takes at
least 10.11 s. There is no completed all-16-budget exact speed ratio.
Earlier one-worker CP-SAT and Z3 family stopping rules remain unchanged.

This is a paid proof-coverage improvement: 1,212 bounded priority evaluations
raise matched native instructions to 2.06 times the old 14-budget preparation,
with cycles at 1.91 times. It is retained because it supplies the missing
optimal witness. On the tiny rollout, instructions add 0.0194 per cent for
cold metadata and dispatch, below the standing 0.1 per cent guard; other
measured exact-search inputs stay within the A/A null. Scratch is presized,
the scheduling loop allocates nothing, and disassembly places setup allocation,
initialization and normalization division outside that loop.

Inputs and raw samples: `evidence/precedence-grid-pipeline.json` and its
`.raw.jsonl`; all-budget browser witnesses are in
`evidence/precedence-grid-pipeline-browser.json`. The original comparison below
retains its historical 14-budget result rather than being reinterpreted.

### Bounded capacity and historical process measurements

The page permits 524,288 finished-task states. The 56-task random graph
now needs 257,801 and proves every budget. The 60-task graph closes all
budgets before exact search; 17 of the 18 grids close completely. The
91-task bounds-only rollout proves fifteen after the bounded priority repair.
Every returned browser schedule
was independently replayed, at both the original and adopted capacities,
and all 288 answers at the adopted capacity agree with the native executable.

Preparation reserves one root when every budget already has matching bounds
and a schedule. Otherwise the pool is bounded by both the requested capacity
and the finite finished-mask universe. The earlier reservation-only change preserved search work while
avoiding unused allocation on six bounds-settled search inputs. In its three
matched counter rounds with an A/A null and separate cache counters, the
large searches' instruction counts were unchanged; on the smallest rollout,
whole-process user instructions fell 24 per cent and page faults 97.5 per cent.

Fresh native measurements use the existing whole-process protocol and pinned
CP-SAT 9.14.6206 controls: seven rotated rounds, three on bounded controls,
CPU 3 for Ergodis and CPUs 0–7 for eight-worker CP-SAT. The selected CP-SAT
mode is the fastest that proves all budgets in every round; if neither does,
select the greatest guaranteed proof coverage, then the fastest time. Ranges
below are the observed minimum and maximum in milliseconds. A bounded time
is not a completed exact speed ratio.

| instance | Ergodis budgets proved | Ergodis, median and range | CP-SAT, 8 workers, median and range | Ergodis peak MiB | CP-SAT peak MiB |
| :-- | --: | :-- | :-- | --: | --: |
| rollout-1x2 | 16 | 3.27 ms [3.00, 6.32 ms] | 274 ms [266.35, 811.00 ms] | 2.4 | 77.3 |
| rollout-1x6 | 16 | 3.04 ms [2.44, 3.25 ms] | 413 ms [397.64, 441.72 ms] | 2.4 | 86.7 |
| rollout-1x12 | 16 | 3.37 ms [2.97, 3.76 ms] | 964 ms [890.26, 1001.22 ms] | 2.5 | 101.2 |
| rollout-1x18 | 16 | 3.48 ms [2.94, 3.84 ms] | 1.28 s [1191.93, 1421.82 ms] | 2.5 | 117.0 |
| rollout-2x8 | 16 | 17.3 ms [13.71, 20.00 ms] | 1.8 s [1562.63, 1907.87 ms] | 24.4 | 121.3 |
| rollout-2x10 | 16 | 33.4 ms [26.75, 38.02 ms] | 2.05 s [1615.15, 2262.56 ms] | 24.9 | 130.0 |
| rollout-2x12 | 16 | 408 ms [362.46, 580.05 ms] | 2.06 s [1841.73, 2821.87 ms] | 34.9 | 153.1 |
| rollout-3x6 | 16 | 3.37 ms [2.85, 3.75 ms] | 1.6 s [1522.13, 1821.11 ms] | 2.5 | 142.2 |
| rollout-3x8 | 16 | 3.42 ms [2.90, 5.82 ms] | 2.51 s [2294.48, 3906.86 ms] | 2.5 | 174.8 |
| rollout-3x12 | 15 | 3.29 ms (15) [2.69, 7.60 ms] | ≥ 9.81 s (15) [9751.28, 10318.64 ms] | 2.4 | 271.7 |
| random-30-13 | 16 | 10.6 ms [9.61, 12.72 ms] | 1.05 s [1011.55, 1277.81 ms] | 24.4 | 101.2 |
| random-40-3 | 16 | 234 ms [230.20, 255.50 ms] | ≥ 9.04 s (15) [8558.34, 9431.95 ms] | 30.8 | 189.7 |
| random-48-11 | 16 | 14.54 ms [14.09, 22.47 ms] | 3054.96 ms [2929.31, 3225.51 ms] | 4.7 | 178.7 |
| random-56-12 | 16 | 495.89 ms [491.05, 514.69 ms] | 5574.54 ms [5136.02, 6277.99 ms] | 47.9 | 259.1 |
| random-60-11 | 16 | 285.97 ms [285.00, 287.62 ms] | 5733.42 ms [5523.87, 6040.83 ms] | 9.4 | 302.7 |
| layered-8x5-21 | 16 | 15.4 ms [14.30, 20.93 ms] | 2.53 s [2326.14, 2670.41 ms] | 24.5 | 141.1 |
| layered-10x5-22 | 16 | 44.66 ms [44.31, 44.96 ms] | 3000.91 ms [2901.60, 3049.23 ms] | 9.4 | 213.5 |
| layered-12x5-21 | 16 | 4.36 ms [3.55, 4.97 ms] | 8.93 s [8787.78, 9451.33 ms] | 2.5 | 308.5 |

Ergodis finishes every budget before eight-worker CP-SAT on the seventeen
complete grids: 5.0–734 times on rollouts and 11.2–2,047 times on random and
layered inputs. The 40-task ratio is a lower bound because CP-SAT leaves a
budget open. On the four refreshed rows, both eight-worker control modes
finish every budget and hinted is fastest. The 56-task graph takes 496 ms
against 5.57 s; the 60-task graph takes 286 ms against 5.73 s. Both comparisons
now have full exact agreement, rather than an early stop with open budgets.

The smallest rollout's previous setup penalty is removed. From process
start both schedulers take 3.27 ms; the surface's in-process median is
0.293 ms, against 0.895 ms for solving the budgets separately. Their
whole-process ranges overlap, so no tiny-input speed ranking is claimed.

In one live-browser diagnostic per input and capacity, the search module
uses at most 69.3 MiB of WebAssembly linear memory. Graphs closed by the beam
use 9 MiB; other bounds-settled and bounds-only graphs use 1.8 MiB. These are
module heap and browser diagnostics, not total Chromium memory or native
solver rankings.

Maintained support combines `evidence/precedence-grid-capacity.json`, the
separate 91-task `precedence-grid-pipeline.json` refresh, and the four-row
`precedence-grid-beam.json` refresh, each with its raw samples. Browser support
is `evidence/precedence-grid-beam-browser.json`; the original inputs and
comparison scripts remain tracked. Retained executables supply observed build
provenance from their adjacent manifest. An ordinary compiled executable also
runs, recording its hash without asserting an unobserved build revision.

```text
nix develop path:./nix -c cargo build --release --example precedence_grid_bench
python3 scripts/precedence_grid_comparison.py \
  --ergodis <shared-target-dir>/release/examples/precedence_grid_bench \
  --python <pinned-venv>/bin/python \
  --instances evidence/precedence-grid-instances.json \
  --raw-jsonl <raw.jsonl> --output <summary.json> \
  --state-capacity 524288 --rounds 7 --bounded-rounds 3 \
  --arms surface,cpsat-separate-8,cpsat-hinted-8
node wasm/scripts/precedence-capacity-smoke.mjs \
  evidence/precedence-grid-instances.json <browser.json> <live-core-base-url>
```

### Refreshed target controls

A second rotated cohort tests the same 56-task input against single-worker
CP-SAT and both Z3 4.16.0 encodings at configured worker budgets of one and
eight. The native executable, input and control sources are unchanged; only
documentation, UI and evidence were committed while this cohort ran.
Completed native samples use seven rounds; bounded controls use three.
Every proved optimum and every reported interval agrees with the native
answers. Configured Z3 worker budgets do not guarantee that Optimize uses
all workers. Its control counts an optimum only when SAT, the model's
makespan and both objective bounds agree.

| target arm | budgets proved | process-start median | observed range | peak MiB |
| :-- | --: | --: | :-- | --: |
| Ergodis surface | 16 | 0.866 s | 0.784–0.882 s | 47.9 |
| CP-SAT, separate, 1 worker | 2 | ≥ 73.91 s | 73.70–74.22 s | 103.3 |
| CP-SAT, hinted, 1 worker | 2 | ≥ 74.52 s | 74.28–74.62 s | 112.9 |
| Z3 integer, configured 1 | 0 | ≥ 83.05 s | 83.04–83.20 s | 106.1 |
| Z3 Boolean, configured 1 | 0 | ≥ 82.67 s | 82.58–82.98 s | 83.7 |
| Z3 integer, configured 8 | 0 | ≥ 83.25 s | 83.08–83.66 s | 105.4 |
| Z3 Boolean, configured 8 | 0 | ≥ 82.70 s | 82.63–82.81 s | 82.1 |

These controls are incomplete proofs, not completed exact speed ratios.
The target's completed exact comparison against eight-worker CP-SAT is the
first cohort above, with its own paired native median of 0.899 s. Do not
combine the two cohorts' native samples. Maintained support is
`evidence/precedence-grid-target-controls.json` and its `.raw.jsonl`.

```text
python3 scripts/precedence_grid_comparison.py \
  --ergodis <shared-target-dir>/release/examples/precedence_grid_bench \
  --python <pinned-venv>/bin/python \
  --instances evidence/precedence-grid-instances.json \
  --names random-56-12 --state-capacity 524288 \
  --arms surface,cpsat-separate-1,cpsat-hinted-1,z3-int,z3-bool,z3-int-8,z3-bool-8 \
  --rounds 7 --bounded-rounds 3 --raw-jsonl <target.raw.jsonl> --output <target.json>
```

### Original arms and protocol

The remainder of this section records the original 262,144-state comparison.
Its timings, memory figures and completion labels are historical, including
the former 56-task and tiny-input losses. They do not describe the adopted
capacity or cold reservation policy. Current UI timing rankings are withdrawn while operation clocks are refreshed.


| arm | what runs |
| :-- | :-------- |
| Ergodis surface | `examples/precedence_grid_bench.rs surface`: one `PrecedenceSurface` preparation and build at the page's capacity of 262,144 sets; single-threaded |
| CP-SAT | OR-Tools 9.14.6206 (`scripts/precedence_grid_cpsat.py`): a fixed-size unit interval per task, each start at least one after every predecessor's, one cumulative constraint per dimension with the task loads and the budget's capacity, makespan minimized |
| CP-SAT modes | *separate*: a fresh model per budget; *hinted*: one model whose capacities are variables fixed per budget, each solve hinted with the schedule of the next smaller budget |
| Z3 | Z3 4.16.0 `Optimize` per budget, the version the flake's nixpkgs provides (`scripts/precedence_grid_z3.py`); *integer*: a start round per task, per round and dimension a sum of `If(start == round, load, 0)` at most the capacity; *Boolean*: a task-in-round variable per pair, exactly one round per task and the capacity per round as pseudo-Boolean constraints |
| single-budget scheduler | `schedule_repair_dag` once per budget in the same executable, each limited to 262,144 examined states |

CP-SAT runs with one worker and with eight. In a one-round probe before the
run on five of the instances (not part of the recorded evidence), two and four
workers took 4.5 to 60 times as long as eight, so eight is the best count up
to eight here. Every other arm is single-threaded.

The protocol follows the repair-DAG and negative-control rows: a fresh
process per sample, arms in an order rotated each round, every sample under
`choom -n 1000`, process high-water RSS recorded, and times measured from
process start to the last of the 16 answers, so input parsing, interpreter
startup, the solver import and model construction are inside the timed
region. Single-threaded arms are pinned to CPU 3 (a Zen 5 core of an AMD
Ryzen AI 9 HX 370); eight-worker CP-SAT is pinned to CPUs 0 to 7 (four Zen 5
and four Zen 5c cores, no SMT siblings). Seven rounds per arm, three for an
arm bound by the time limit (below). The host was
shared with other work: the one-minute load average before a sample ranged
from 0.9 to 8.8 (median 2.2), frequency boost was on, and the governor was
`powersave`, so absolute times are this host's; ratios are same-host and
rotated.

**Time bound.** Each CP-SAT and Z3 budget stops at 5 s, and each sample at
140 s (16 budgets × 5 s + 60 s). An arm whose sample hits either bound, or
whose single-budget scheduler exhausts its state budget, runs three rounds
on that instance instead of seven, since its time is then a lower bound, and
is not run on the larger rollouts with the same team count. Each random and
layered instance stands alone.

**Exact agreement.** Every sample is checked before the next: every value an
arm proves shortest for a budget must equal every other arm's proved value,
and every arm's lower bound and schedule length must enclose it. No sample
disagreed.

### Results

The historical 91-task row below records fourteen Ergodis budgets proved
before the bounded priority improvement. Current coverage is fifteen for
both solvers, with [4, 3] open at lower bound 14 and a replayed 15-round
schedule; see the current operation comparison above.

Medians of process start to all 16 answers. A number in parentheses is the
count of budgets proved shortest when fewer than all 16; `≥` marks a time
with at least one budget stopped at its 5 s limit, so the time is a lower
bound; "over 140 s" is a sample stopped at the bound; "not run" means the arm
reached the bound on a smaller rollout with the same team count. CP-SAT
shows the faster of its two modes, Z3 the faster of its two encodings; every
arm and mode is in the evidence.

| instance         | tasks | sets searched     | Ergodis surface | CP-SAT, 8 workers | CP-SAT, 1 worker | Z3            | single-budget scheduler |
| :--------------- | ----: | ----------------: | --------------: | ----------------: | ---------------: | ------------: | ----------------------: |
| rollout, 1 × 2   |    11 |                 1 |          6.4 ms |            266 ms |           228 ms |        719 ms |                  3.8 ms |
| rollout, 1 × 6   |    19 |                 1 |          5.4 ms |            406 ms |           758 ms | ≥ 20.5 s (15) |                  206 ms |
| rollout, 1 × 12  |    31 |                 1 |          5.5 ms |            671 ms |     ≥ 53.7 s (8) |       not run |              over 140 s |
| rollout, 1 × 18  |    43 |                 1 |          6.1 ms |            868 ms |          not run |       not run |                 not run |
| rollout, 2 × 8   |    44 |               742 |         10.4 ms |            1.13 s |     ≥ 65.3 s (3) |  ≥ 81.5 s (0) |              over 140 s |
| rollout, 2 × 10  |    52 |             7,006 |         19.6 ms |            1.21 s |          not run |       not run |                 not run |
| rollout, 2 × 12  |    60 |           126,228 |          349 ms |            1.62 s |          not run |       not run |                 not run |
| rollout, 3 × 6   |    55 |                 1 |          5.9 ms |            1.50 s |     ≥ 65.6 s (3) |  ≥ 82.3 s (0) |              over 140 s |
| rollout, 3 × 8   |    67 | none, bounds only |          3.5 ms |            2.19 s |          not run |       not run |                 not run |
| rollout, 3 × 12 (historical) | 91 | none, bounds only | 3.1 ms (14) |     ≥ 9.84 s (15) |          not run |       not run |                 not run |
| random, 30 tasks |    30 |             1,207 |          6.2 ms |            932 ms |           2.29 s |  ≥ 38.5 s (9) |                 84.0 ms |
| random, 40 tasks |    40 |            78,832 |          225 ms |     ≥ 9.21 s (15) |     ≥ 68.8 s (3) |  ≥ 78.7 s (1) |              41.6 s (0) |
| random, 48 tasks |    48 |            30,403 |         82.9 ms |            2.97 s |     ≥ 60.6 s (4) |  ≥ 81.2 s (1) |              57.7 s (0) |
| random, 56 tasks |    56 |  262,144, stopped |     733 ms (13) |            5.50 s |     ≥ 73.6 s (2) |  ≥ 82.6 s (0) |              47.5 s (0) |
| random, 60 tasks |    60 |  262,144, stopped |     696 ms (12) |            5.68 s |     ≥ 80.3 s (0) |  ≥ 82.9 s (0) |              over 140 s |
| layered, 8 × 5   |    40 |             4,212 |          9.5 ms |            1.92 s |    ≥ 42.5 s (10) |  ≥ 81.2 s (1) |                  638 ms |
| layered, 10 × 5  |    50 |            72,613 |          115 ms |            3.05 s |     ≥ 73.0 s (3) |  ≥ 82.0 s (0) |              48.9 s (0) |
| layered, 12 × 5  |    60 |                 1 |          6.3 ms |            5.81 s |     ≥ 80.2 s (0) |  ≥ 82.9 s (0) |              over 140 s |

The surface against the faster mode of eight-worker CP-SAT, with the range
over seven rounds. "In process" is the surface's time from the start of
`main`; "CP-SAT solves" is the sum of its 16 solves, model construction
included, without interpreter startup and the OR-Tools import (190 to 205 ms
together). The ratio is CP-SAT's time over the surface's.

| instance         | Ergodis                    | CP-SAT, 8 workers       | ratio       | Ergodis in process | CP-SAT solves | Ergodis RSS | CP-SAT RSS |
| :--------------- | -------------------------: | ----------------------: | ----------: | -----------------: | ------------: | ----------: | ---------: |
| rollout, 1 × 2   |    6.4 ms [5.3 ms, 6.9 ms] | 266 ms [258 ms, 288 ms] |         42× |             2.3 ms |       74.6 ms |    13.3 MiB |     78 MiB |
| rollout, 1 × 6   |    5.4 ms [5.3 ms, 6.7 ms] | 406 ms [399 ms, 491 ms] |         75× |             2.5 ms |        214 ms |    13.3 MiB |     87 MiB |
| rollout, 1 × 12  |   5.5 ms [5.2 ms, 14.6 ms] | 671 ms [657 ms, 725 ms] |        122× |             2.5 ms |        478 ms |    13.3 MiB |    100 MiB |
| rollout, 1 × 18  |    6.1 ms [5.3 ms, 6.6 ms] | 868 ms [815 ms, 898 ms] |        143× |             2.6 ms |        663 ms |    13.3 MiB |    115 MiB |
| rollout, 2 × 8   |  10.4 ms [9.7 ms, 16.4 ms] | 1.13 s [1.02 s, 1.98 s] |        109× |             7.1 ms |        936 ms |    13.3 MiB |    122 MiB |
| rollout, 2 × 10  | 19.6 ms [18.9 ms, 21.8 ms] | 1.21 s [1.17 s, 1.35 s] |         62× |            16.2 ms |        1.02 s |    13.9 MiB |    128 MiB |
| rollout, 2 × 12  |    349 ms [345 ms, 351 ms] | 1.62 s [1.56 s, 1.76 s] |        4.6× |             344 ms |        1.43 s |    23.8 MiB |    153 MiB |
| rollout, 3 × 6   |   5.9 ms [4.8 ms, 17.6 ms] | 1.50 s [1.41 s, 2.90 s] |        255× |             2.5 ms |        1.31 s |    13.3 MiB |    141 MiB |
| rollout, 3 × 8   |    3.5 ms [3.0 ms, 4.0 ms] | 2.19 s [2.08 s, 2.32 s] |        629× |             0.3 ms |        2.00 s |     2.7 MiB |    176 MiB |
| rollout, 3 × 12  |    3.1 ms [2.5 ms, 4.1 ms] | 9.84 s [9.79 s, 9.87 s] | not matched |             0.4 ms |        9.64 s |     2.7 MiB |    272 MiB |
| random, 30 tasks |   6.2 ms [6.0 ms, 17.8 ms] | 932 ms [895 ms, 1.02 s] |        149× |             3.2 ms |        747 ms |    13.3 MiB |    101 MiB |
| random, 40 tasks |    225 ms [222 ms, 298 ms] | 9.21 s [7.57 s, 10.3 s] |         41× |             221 ms |        9.02 s |    19.9 MiB |    193 MiB |
| random, 48 tasks | 82.9 ms [81.8 ms, 84.3 ms] | 2.97 s [2.92 s, 3.10 s] |         36× |            79.5 ms |        2.77 s |    15.8 MiB |    187 MiB |
| random, 56 tasks |    733 ms [727 ms, 754 ms] | 5.50 s [5.22 s, 5.90 s] | not matched |             730 ms |        5.30 s |    35.3 MiB |    258 MiB |
| random, 60 tasks |    696 ms [685 ms, 726 ms] | 5.68 s [5.45 s, 6.25 s] | not matched |             691 ms |        5.48 s |    35.3 MiB |    321 MiB |
| layered, 8 × 5   |    9.5 ms [8.7 ms, 9.9 ms] | 1.92 s [1.84 s, 2.08 s] |        201× |             6.2 ms |        1.71 s |    13.7 MiB |    142 MiB |
| layered, 10 × 5  |    115 ms [114 ms, 117 ms] | 3.05 s [2.95 s, 3.40 s] |         26× |             112 ms |        2.84 s |    19.3 MiB |    214 MiB |
| layered, 12 × 5  |    6.3 ms [5.9 ms, 7.5 ms] | 5.81 s [5.56 s, 5.87 s] |        917× |             2.7 ms |        5.62 s |    13.3 MiB |    305 MiB |

"Not matched" rows are not a speed ratio: the two sides proved different
budgets (see the losses below).

### Wins

- On the 15 instances where the surface proves every budget, it answers all
  16 sooner than eight-worker CP-SAT, process start included: 4.6 to 629
  times on the rollouts (one team of two services to three teams of eight)
  and 26 to 917 times on the random and layered DAGs. On the 40-task random
  DAG CP-SAT also leaves one budget at its limit, so its 41× is a lower
  bound.
- Most of the surface's time on small instances is fixed: its in-process
  time is 2.3 to 2.7 ms wherever the bounds settle every budget, mostly
  presizing the 262,144-set pools (13.3 MiB). Above 63 tasks, where it builds
  bounds only, it takes 0.3 to 0.4 ms in process and 2.7 MiB.
- Eight-worker CP-SAT proves every budget on 16 of 18 instances. With one
  worker it proves all 16 only on the two smallest rollouts and the 30-task
  random DAG; elsewhere 0 to 10 budgets are left at the 5 s limit.
- Z3 proves all 16 budgets only on the 11-task rollout (719 ms with the
  Boolean encoding, 886 ms with the integer one). From 19 tasks on, both
  encodings leave budgets at the limit, and from 40 tasks on neither proves
  more than one. Neither encoding is pathological against the other: the
  integer encoding proved 15 budgets of the 19-task rollout and the Boolean
  one 12; both reach the limit on every larger instance.
- The surface's peak RSS is 2.7 to 35.3 MiB; eight-worker CP-SAT's is 78 to
  321 MiB.

### Losses

- **Smallest rollout.** On one team of two services (11 tasks) the
  single-budget scheduler answers all 16 budgets in 3.8 ms against the
  surface's 6.4 ms, and in 0.9 ms against 2.3 ms in process: the surface's
  fixed cost of presizing its pools is larger than 16 tiny searches. One
  worker of CP-SAT (228 ms) also beats eight (266 ms) there.
- **Searches past the page's state capacity.** On the 56- and 60-task random
  DAGs the surface stops at 262,144 sets and proves 13 and 12 budgets; for
  the rest it returns a schedule within one or two rounds of its proved
  lower bound. Eight-worker CP-SAT proves all 16 in 5.50 and 5.68 s. With a
  capacity of 4,194,304 sets (a supplementary arm, three rounds), the
  surface proves all 16 on the 56-task DAG in 815 ms (283,039 sets,
  202 MiB), but the 60-task DAG needs 3,599,772 sets and 85.4 s
  (480 MiB): CP-SAT on eight workers is 15 times faster there.
- **Bounds only above 63 tasks.** On three teams of twelve services
  (91 tasks) the surface's bounds prove 14 budgets in 3.1 ms. Eight-worker
  CP-SAT proves 15 in 9.84 s: with three runners and two deploy slots it
  proves 19 rounds, where the surface's list schedule takes 20 against a
  bound of 19. The remaining budget (four runners, three slots) is open on
  both sides at 14 to 15 rounds.
- **The margin narrows with the search.** Where the surface searches
  126,228 sets (two teams of twelve), it is 4.6 times faster end to end and
  4.1 times on solve time alone, against 42 to 629 times on the other
  rollouts.
The surface uses one core and the eight-worker CP-SAT arm eight; the
like-for-like single-core arm, one-worker CP-SAT, proves every budget only up
to 19 rollout tasks within the bound. These are results for unit-duration
tasks, two resource dimensions and a four-by-four budget grid on these
instances; they do not rank the solvers in general. The CP-SAT and Z3 models are straightforward ones; a
time-indexed CP-SAT model or added redundant constraints could change their
times.

### Replay

Historical process cohorts use the runner revision recorded in their receipts.
The current runner requires extracted schedules and source replay before it
labels a cohort as an operation comparison.

```text
node scripts/precedence_grid_instances.mjs evidence/precedence-grid-instances.json
nix develop path:./nix -c cargo build --release --example precedence_grid_bench
uv venv --python 3.12 <venv>
uv pip install --python <venv>/bin/python ortools==9.14.6206 z3-solver==4.16.0
nix develop path:./nix -c python3 scripts/precedence_grid_comparison.py \
  --ergodis <shared-target-dir>/release/examples/precedence_grid_bench \
  --python <venv>/bin/python \
  --instances evidence/precedence-grid-instances.json \
  --raw-jsonl evidence/precedence-grid-comparison.raw.jsonl \
  --output evidence/precedence-grid-comparison.json \
  --rounds 7 --bounded-rounds 3 --cell-limit 5 --cpu 3 --cpus 0-7 \
  --state-capacity 262144
nix develop path:./nix -c python3 scripts/precedence_grid_comparison.py ... --append \
  --names random-56-12,random-60-11 --arms surface-large --rounds 3
```

The recorded raw file was written in three invocations with these
parameters: the rollouts and the 30-task random DAG, then the other random
and layered instances with `--append`, then the supplementary arm. The
summary is rebuilt from the raw samples (`--from-raw`).

## Exact subset sum and random-load scheduling against CP-SAT and Z3

**Earlier process-time rankings are withdrawn.** The original and normalized
cohorts below included Python startup in their headline clocks. Preserve their
answers and proof coverage, but treat their timing ratios as historical
diagnostics. The partition comparison below uses post-import operation clocks.

### Compiled controls, encodings and measured worker use

October 21, 2026, same four frozen inputs, AMD Ryzen AI 9 HX 370, Rust
1.95.0, OR-Tools 9.14.6206 and Z3 4.16.0. Both Python and compiled C++
controls cover Boolean/pseudo-Boolean, integer, finite-domain, MaxSAT and
pure 0/1 linear formulations where supported. Every completed result matches
the retained optimum and independently replays. No new timing run supports
this presentation; it uses the retained encoding cohort.

Cold means one complete operation in a fresh process; warm means the second
complete operation in one loaded process, including repeated setup and model
construction. One-worker arms use CPU 3 and eight-worker budgets CPUs 0–7.
Seven completed records or three bounded records are retained. The first
control record supplies worker probes and is excluded from timing, leaving
six completed or two bounded timing samples; Ergodis retains seven. Controls
are selected by full completion, supported worker setting and lowest median.
The 840 records include 646 exact results, 184 bounded and ten refusals, plus
284 checked warmups. All 164 arm/input/budget/clock entries remain in the
evidence; the live charts retain the Python arms and the dated reference rows.

| Input | Clock | Ergodis ms [range] | Selected control | Control ms [range] | Median ratio | Replay µs |
| :-- | :-- | --: | :-- | --: | --: | --: |
| 12 demands | cold | 4.627 [2.687, 4.772] | C++ CP-SAT linear, budget 1 | 6.005 [5.703, 8.531] | 1.30× | 2.02 |
| 18 demands | cold | 4.248 [3.675, 6.971] | C++ CP-SAT linear, budget 1 | 6.961 [6.642, 7.360] | 1.64× (overlap) | 2.69 |
| 24 demands | cold | 10.302 [9.487, 15.306] | C++ CP-SAT linear, budget 1 | 13.517 [12.914, 18.919] | 1.31× (overlap) | 74.66 |
| 12 demands | warm | 4.269 [2.471, 4.489] | C++ CP-SAT Boolean, budget 1 | 4.509 [4.293, 6.776] | 1.06× (overlap) | 1.08 |
| 18 demands | warm | 3.701 [3.641, 4.273] | C++ CP-SAT linear, budget 1 | 5.305 [5.167, 5.573] | 1.43× | 2.11 |
| 24 demands | warm | 9.565 [8.961, 15.257] | C++ CP-SAT linear, budget 1 | 12.066 [11.445, 16.918] | 1.26× (overlap) | 72.66 |
| 40-item subset | cold | 4.551 [4.061, 6.589] | Python CP-SAT Boolean, budget 8 | 12.636 [7.849, 15.334] | 2.78× | 0.59 |
| 40-item subset | warm | 4.099 [3.792, 5.188] | C++ CP-SAT Boolean, budget 8 | 10.615 [9.130, 16.390] | 2.59× | 0.27 |

Ergodis has the lower median in all eight pairs. These are median ratios,
not general solver rankings: ranges overlap on both 24-demand clocks, the
18-demand cold clock and the 12-demand warm clock. The latter is only
4.27 versus 4.51 ms. The older 24-demand 1.47× result is also only a median
comparison: its 9.03–13.94 ms and 13.34–14.16 ms ranges overlap.

The clock boundaries differ and remain explicit beside the live values:

- Ergodis scheduling includes preparation, assignment search, partition proof
  production, full JSON value-tree construction, `/proc/self/status` and
  `compiled.fingerprint()`. In-memory checking is subtracted as `replay_ns`.
- Ergodis subset includes preparation, solving into witness words, method
  formatting and partial JSON construction through elapsed capture. Checking
  is subtracted; remaining JSON construction and text encoding are outside.
- C++ controls include setup, model construction, solving and compact numeric
  assignment extraction. Z3 optimization pays bound text inspection; native
  finite-domain additionally pays decision-log JSON text and unknown reasons.
- Python controls include model/solver construction, solving and list/dictionary
  extraction. Z3 PB/integer/linear extraction calls `model()` per variable;
  finite-domain pays check dictionaries and status text. Final JSON encoding
  and independent checking are outside.

Startup, imports, input loading and stdout/file output are excluded throughout.
These are declared operations, not matched dense-output comparisons. MaxSAT
and finite-domain deadlines include construction; CP-SAT and Z3 PB/integer/
linear limits apply to solving only, with construction still paid in operation
time. Native proof-production medians are included in the operation; independent
replay is the separate stage in the table. Component medians need not sum to
the operation median.

| Input | Cold proof production ms | Warm proof production ms |
| :-- | --: | --: |
| 12 demands | 0.031 | 0.028 |
| 18 demands | 0.086 | 0.079 |
| 24 demands | 3.659 | 3.536 |

Worker probes measure operation user plus system CPU divided by wall time,
with peak live threads and CP-SAT search-worker logs. Observed eight-worker
CP-SAT controls use parallel execution, averaging 2.13–5.80 busy CPUs;
this is not eight busy CPUs. All scheduler Z3 budget-eight settings remain
serial in practice and are parallel refusals for selection. Subset Z3 PB
and linear settings show parallel execution; the bit-vector setting remains
serial and bounded/mixed. Parallel classification requires multiple live
threads and more than 1.10 average busy CPUs, allowing a ten-percent margin
for clock/accounting differences. Each live tooltip gives its measured busy
CPU count. Unsupported subset MaxSAT and native bit-vector arms retain their
refusal reasons; incomplete arms have status but no exact-time ratio.

Support: `evidence/subset-schedule-encoding-comparison.json` and `.raw.jsonl`,
`evidence/subset-schedule-encoding-cpsat-build.json`,
`evidence/subset-schedule-encoding-z3-build.json`, and the compiled-driver reference
`evidence/subset-schedule-native-comparison.json`. Reproduce with
`scripts/subset_schedule_comparison.py` using `--encoding-alternatives`,
`--audit-workers` and `--ergodis-warm`; the recorded arguments and per-arm
clock descriptions are authoritative. The four frozen inputs are unchanged.

### October 13 root-certificate and subset reference timings

Fresh-process rotated operation measurements exclude interpreter startup,
imports and source loading, and include model/plan construction, solving and
witness extraction. Ergodis additionally pays optimality-certificate or
selected-item witness replay. Serialization and parent-side independent
checking are outside the operation clock. The controls use OR-Tools
9.14.6206 and Z3 4.16.0 Python APIs, with one- and eight-worker budgets.
Compiled controls and actual worker use on the four frozen inputs are
reported above; the root-only rows below retain their own earlier scope.

| Input | Ergodis, ms [range] | CP-SAT best completed arm, ms | Z3 best completed arm |
| :-- | --: | :-- | :-- |
| L2 | 0.323 [0.314, 0.632] | 9.408, cp-sat-1 | no optimum proved within 5 s |
| schedule-18-27-41 | 0.296 [0.289, 0.461] | 11.608, cp-sat-1 | no optimum proved within 5 s |
| schedule-18-27-73 | 0.442 [0.434, 0.954] | 6.917, cp-sat-1 | no optimum proved within 5 s |
| schedule-18-27-109 | 0.471 [0.462, 0.503] | 7.123, cp-sat-1 | no optimum proved within 5 s |
| L3, 40-item subset | 5.428 [4.849, 9.351] | 14.755, eight workers | 31.971 ms, pseudo-Boolean, one-thread budget |

The original scheduling case is 29.1 times faster than the best completed
CP-SAT arm. The larger-load cases are 15.1–39.2 times faster. Both existing
Z3 Optimize encodings and separately rotated finite-domain controls remain
bounded at five seconds on these four inputs. That is a completion result,
not an exact-time ratio. Every native root certificate passes independent
integer primal/dual checks.

The subset query asks for feasibility and an original-item witness; it does
not count all subsets. Ergodis is 2.7 times faster than the best completed
CP-SAT arm and 5.9 times faster than Z3’s pseudo-Boolean arm in the alternative
cohort. A range-safe bit-vector formulation proves no answer within five
seconds at either worker budget. All completed witnesses sum to the target.

Support: `evidence/solver-operation-subset-load.json`,
`evidence/solver-operation-load-fd.json`, and
`evidence/solver-operation-subset-alternative.json`, each with its `.raw.jsonl`.
The native and control inputs remain `evidence/subset-schedule-instances.json`.
Seven rotated samples are retained when complete, three when bounded;
reported ranges are observed minima and maxima, not confidence intervals.

```text
python3 scripts/subset_schedule_comparison.py \
  --ergodis <retained-negative-control-tier> --python <pinned-python> \
  --instances evidence/subset-schedule-instances.json \
  --names L2,L3,schedule-18-27-41,schedule-18-27-73,schedule-18-27-109 \
  --rounds 7 --limit 5 --z3-encoding both \
  --raw-jsonl <raw.jsonl> --output <summary.json>
```

Recheck finite-domain controls with the same scheduling rows and
`--z3-encoding fd`. Reproduce the subset alternatives with `--names L3` and
`--subset-z3-encodings pb,bv`. All reference arms and bounded alternatives
remain available; none of these Python-API results closes the compiled-native
comparator audit.

### Historical original comparison protocol

The two original losses now complete with checked answers. For the original
18-demand scheduling input, the native comparison driver selects a bounded
search with an independently replayable primal/dual optimality certificate.
For the original 40-item subset sum, an exact feasibility plan uses packed
word bitmaps and returns the selected-item bitmask. Exact subset counting
remains a separate API with its original arithmetic and resource bounds.

These are October 12, 2026 measurements on an AMD Ryzen AI 9 HX 370, with
Rust 1.95.0, OR-Tools 9.14.6206 and Z3 4.16.0. Ergodis uses one worker;
CP-SAT and Z3 each receive one- and eight-worker configurations. The single
worker is pinned to CPU 3, the parallel budget to CPUs 0–7. Z3 Optimize may
not use every configured worker. The comparison runs each arm in a fresh
process, rotates and reverses arm order, and takes seven samples per completed
arm. A limited or uncertified arm stops after three samples. Solver limits are five
seconds; process timeouts kill the entire process group.

The primary ranking uses parent process-start-to-exit time, including imports,
input loading, model construction, solving, native certificate checking and
output. Parent-side independent verification runs after that timer. The
process time includes the Python startup cost of the external controls. The
second timing below isolates the programs' own regions: native time includes
input loading and witness checking; control time starts after imports and
input loading and includes model construction and solving. It is not a pure
search-time comparison. Original historical tier tables used those internal
timers and must not be read as process-start measurements.

### Historical original problem cases

| Input | Program and worker budget | Process start to exit, ms | Internal region, ms | Exact answer / proof |
| :-- | :-- | --: | --: | :-- |
| L2 | Ergodis, one worker | 2.745 | 0.381 | 10 repairs, checked primal/dual |
| L2 | CP-SAT, 1 | 228.220 | 9.751 | 10 repairs |
| L2 | Z3 pseudo-Boolean, 1 | 5060.100 | 5010.241 | no optimality proof within 5 s |
| L2 | Z3 integer, 1 | 5067.111 | 5018.043 | no optimality proof within 5 s |
| L2 | CP-SAT, 8 | 240.271 | 12.707 | 10 repairs |
| L2 | Z3 pseudo-Boolean, 8 | 5059.875 | 5010.416 | no optimality proof within 5 s |
| L2 | Z3 integer, 8 | 5079.731 | 5016.628 | no optimality proof within 5 s |
| L3 | Ergodis, one worker | 8.435 | 5.205 | feasible, checked bitmask |
| L3 | CP-SAT, 1 | 277.560 | 59.188 | feasible |
| L3 | Z3 pseudo-Boolean, 1 | 80.711 | 30.315 | feasible |
| L3 | CP-SAT, 8 | 228.960 | 12.501 | feasible |
| L3 | Z3 pseudo-Boolean, 8 | 126.967 | 74.993 | feasible |

On L2, Ergodis is **83.1× faster** than the fastest completed
CP-SAT configuration. Both independently written models return optimum 10.
Neither measured Z3 encoding proves the optimum at either worker budget
within five seconds; this is a completion win, not a matched exact-time ratio.
On L3, Ergodis is **27.1× faster** than the fastest CP-SAT arm
and **9.6× faster** than the fastest Z3 arm. Both primary wins also
hold in the reported internal regions, so startup alone does not create them.

The scheduling certificate contains six nonnegative integer resource
multipliers and ten original demand/option indexes: 128 bytes of packed data.
The verifier reconstructs the dual slacks from the source options and proves
an upper bound of 10, while replaying an assignment of 10. The subset
certificate is an 8-byte bitmask whose selected source weights sum to the
target. Sizes exclude JSON envelopes and the original input. CP-SAT and Z3
assignments are independently replayed too; the controls emit no independently
replayable optimality proof in this protocol.

| Primary input | Ergodis peak RSS, MiB | CP-SAT peak RSS, MiB (1 / 8) | Z3 PB peak RSS, MiB (1 / 8) | Native work |
| :-- | --: | --: | --: | --: |
| L2 | 2.3 | 73.5 / 76.2 | 57.1 / 56.8 | 4,825 nodes |
| L3 | 21.7 | 74.0 / 75.2 | 44.0 / 182.5 | 2,475,360 word updates |

### Historical normalized-price comparison

A refreshed matched cohort closes all three larger-load root-price misses.
The cold fit uses capacity-normalized coordinates when its original starting
prices already cost at least the trivial all-demand bound. An adaptive level
step improves the price vector, and the fitter retains the best exact snapped
integer bound, so a better floating point cannot discard a better certificate.
The exact search and certificate checker retain their original semantics.

Seven rotated fresh-process samples per completed arm compare the retained
native implementation with CP-SAT at one/eight workers and both Z3 encodings
at one/eight configured workers. Bounded controls use three samples, a
five-second solver limit and process-group cleanup. These times include
startup, imports, construction, solving, native certificate checking and
output. This cohort is separate from the earlier full family matrix below.
Times are medians with observed minimum–maximum ranges in brackets.

| Input | Ergodis, one worker | CP-SAT, one worker | CP-SAT, eight workers | Native search nodes |
| :-- | --: | --: | --: | --: |
| schedule-18-27-41 | 3.32 ms [2.57, 4.45] | 322.99 ms [312.96, 706.43] | 429.22 ms [379.36, 521.39] | 61 |
| schedule-18-27-73 | 3.45 ms [2.69, 6.54] | 305.36 ms [301.13, 311.49] | 387.06 ms [323.99, 528.74] | 5,057 |
| schedule-18-27-109 | 3.64 ms [2.94, 3.83] | 312.10 ms [307.60, 338.37] | 381.63 ms [323.52, 448.05] | 6,637 |

Ergodis proves and independently checks each optimum, 86–97 times faster
than the best completed CP-SAT configuration. Neither Z3 encoding proves an
optimum at either configured worker budget on these three inputs within five
seconds. Those are completion results, not exact-time ratios. The two previous
larger-load timing losses are closed in this cohort.

### Checked partition certificates for random-load scheduling

October 13 Python-API reference, superseded on these inputs by the compiled
and alternative-encoding comparison above.

All thirteen scheduling inputs now have checked optimality certificates.
Ten close at the root; the other three use a separate native include/exclude
partition contract. The root-only `CertifiedSchedule::certified` flag retains
its meaning and stays false on these three genuine integer gaps. Each branch
includes or excludes one original option; the independent checker reconstructs
exhaustive, disjoint cases and verifies every leaf's exact integer upper bound.
A feasible original assignment supplies the matching lower bound.

Seven rotated rounds per completed arm compare native Rust 1.95.0 with
CP-SAT 9.14.6206 (one/eight workers) and Z3 4.16.0's finite-domain
pseudo-Boolean decision formulation (one/eight configured SAT threads).
Bounded arms use three samples and a five-second deadline. All 89 samples
are retained; all 21 native proofs pass native and independent integer checks.
Single-worker arms use CPU 3, eight-worker budgets CPUs 0–7. The host remains
shared; observed ranges include scheduling noise. Actual Z3 parallel use is
unverified, so its settings are budgets, not measured worker counts.

**No Python startup or imports enter these timings.** Operation clocks start
after imports and input loading and pay model construction, solving and
witness extraction. Native also pays compilation, workspace setup, proof
construction, checking and JSON-value assembly. JSON serialization/output and
parent-side independent replay are excluded. These are Python-API controls,
not yet compiled native comparator drivers; no wrapper-free engine ranking is
inferred. The faster completed CP-SAT arm uses one worker on each input.

| Input | Ergodis operation | CP-SAT, one worker | CP-SAT, eight workers | Z3 finite-domain | Proof nodes |
| :-- | --: | --: | --: | :-- | --: |
| schedule-12-9-109 | 3.07 ms [2.92, 4.35] | 9.40 ms [6.65, 40.90] | 11.34 ms [9.18, 14.92] | 570.12 ms [568.04, 576.48], eight-thread budget | 5 |
| schedule-18-9-109 | 4.15 ms [3.82, 6.54] | 7.70 ms [7.57, 8.22] | 12.11 ms [11.14, 15.28] | no proof within 5 s at either thread budget | 15 |
| schedule-24-9-73 | 9.17 ms [9.03, 13.94] | 13.46 ms [13.34, 14.16] | 20.15 ms [16.02, 20.48] | no proof within 5 s at either thread budget | 507 |

Native wins all three recorded operations, by median factors 3.06, 1.85 and
1.47 against the faster completed CP-SAT arm. The 24-demand loss closes by
spending less on each unclosed price fit: 50 passes produce a checked
507-node proof in 3.27 ms, versus the former 500-pass, 515-node proof's
20.50 ms. Its complete operation falls from 26.93 to 9.17 ms across the
separate recorded cohorts, with the bound and checker contracts unchanged.
The new 18-demand tree grows from five to fifteen nodes and its checker
cost rises, but its complete operation remains faster than CP-SAT.

Every completed optimum agrees. Native additionally returns an independently
replayable optimality certificate; external controls return solver status and
a feasible assignment, without such a proof. Z3 bounded results are completion
limits, not exact-time ratios. The October 21 compiled-control and worker-use comparison above supersedes
these Python-API rankings. In particular, the 1.47× 24-demand ratio compares
medians with overlapping observed ranges, not an unqualified timing win.

| Input | Native assignment search | Compilation/workspace setup | Partition production | Native check |
| :-- | --: | --: | --: | --: |
| schedule-12-9-109 | 2.033 ms | 0.912 ms | 0.022 ms | 1.54 µs |
| schedule-18-9-109 | 3.165 ms | 0.869 ms | 0.084 ms | 2.93 µs |
| schedule-24-9-73 | 4.677 ms | 0.832 ms | 3.267 ms | 67.35 µs |

Fixed native certificate payloads are 560, 1,552 and 48,808 bytes; their JSON
proof views are 745, 1,758 and 47,500 bytes. Native driver RSS and Python
control RSS are retained with samples, but runtime base memory differs;
these figures do not establish a native solver memory ranking. The earlier
process-time cohorts are diagnostic history and cannot support current
solver-speed rankings. The previous post-import 500-pass operation cohort
remains in `evidence/scheduler-partition-operation-comparison.json`.

The contract admits at most 64 demands, 64 options per demand and eight
resources. This run uses 4,095 proof records, depth 4,096, 50 fitting passes
per node and a 4 MiB limit for each presized workspace. The largest completed
proof has depth 41. An exhausted producer exposes no certificate. Repeated
real-loop allocation tests, malformed-proof controls and a separate Python
integer replay pass. No external linear-programming solver runs in native
production. Source, inputs, work, proof sizes, stages, build identity,
compiler, host controls and all slower/incomplete arms are in
`evidence/scheduler-partition-tight-comparison.json` and its `.raw.jsonl`.
Reproduce with:

```text
nix develop path:./nix -c cargo build --release --example negative_control_tier
python3 scripts/subset_schedule_comparison.py \
  --ergodis <shared-target-dir>/release/examples/negative_control_tier \
  --python <solver-venv>/bin/python \
  --instances evidence/scheduler-partition-inputs.json \
  --scheduler-method partition --z3-encoding fd --rounds 7 --limit 5 \
  --output <comparison.json> --raw-jsonl <comparison.raw.jsonl>
```

Ten of the thirteen scheduling root certificates now close. The three
remaining misses are schedule-24-9-73, schedule-12-9-109 and
schedule-18-9-109. Exact rational primal/dual witnesses establish a real
integer gap in their continuous relaxations: even the optimal root relaxation
has a floor one above the integer optimum. Fitting better root prices alone
cannot close those three. The separate [partition proof contract](#checked-partition-certificates-for-random-load-scheduling)
now closes each of them without changing root-only certificate semantics.
`evidence/scheduler-root-relaxations.json` carries all thirteen exact LP
witnesses, independently checked with `scripts/check_scheduler_relaxations.py`.
The refreshed measurements and all slower/incomplete controls are in
`evidence/scheduler-normalized-comparison.json` and its `.raw.jsonl`, with
retained build identity, compiler, source, timing controls, input hashes,
work and peak memory. Reproduce with `scripts/subset_schedule_comparison.py`
and the three named inputs. The host remains shared with the powersave
governor and boost enabled; raw samples retain load observations.

### Earlier full family comparison

The committed corpus has 29 inputs: both original cases and three seeds
(41, 73, 109) of five subset and four scheduling shapes. Subset families use
24, 40 and 48 weights up to 200,000, 32 weights up to 2,000,000, and a signed
24-item family. Their targets are planted feasible sums; an independent
arbitrary-width Python bitmap checks every answer. Separate exhaustive signed
fixtures cover infeasible targets. Scheduling families have six resources,
four options per demand, 12, 18 or 24 demands and load magnitudes 9 or 27;
capacities scale with demand count and load range. The native bounded search
visits complete exact trees, but its compact dual certificate need not close
on every input.

The full matrix below retains the earlier native implementation and its
matched controls. The current normalized-price cohort above supersedes the
three larger-load scheduling rows; other rows keep their recorded versions.
All times below are process medians in milliseconds. “No proof” means the
configured solver limit was reached; raw samples retain elapsed time and
solver statistics. A dagger means the native exact search finished and its
assignment matches the proved CP-SAT optimum, but its compact dual did not
close. Those rows are excluded from certified speed-win counts. The tables
preserve every arm, including slower parallel configurations.

| Subset input | Ergodis, 1 | CP-SAT, 1 | CP-SAT, 8 | Z3 PB, 1 | Z3 PB, 8 |
| :-- | --: | --: | --: | --: | --: |
| L3 | 8.43 | 277.56 | 228.96 | 80.71 | 126.97 |
| sum-24-200000-41 | 2.42 | 324.76 | 342.32 | 122.28 | 132.56 |
| sum-40-200000-41 | 8.59 | 263.61 | 308.81 | 58.61 | 103.73 |
| sum-48-200000-41 | 11.45 | 244.52 | 253.67 | 99.44 | 103.08 |
| sum-32-2000000-41 | 3.92 | 260.17 | 259.27 | 62.21 | 181.48 |
| sum-24-200000-41-signed | 2.20 | 244.66 | 236.66 | 51.68 | 109.26 |
| sum-24-200000-73 | 2.60 | 443.32 | 396.40 | 99.98 | 141.52 |
| sum-40-200000-73 | 9.08 | 262.81 | 255.88 | 67.30 | 112.84 |
| sum-48-200000-73 | 10.80 | 323.17 | 310.17 | 60.80 | 98.89 |
| sum-32-2000000-73 | 4.08 | 640.33 | 471.52 | 80.43 | 242.52 |
| sum-24-200000-73-signed | 2.55 | 243.38 | 318.55 | 103.28 | 116.88 |
| sum-24-200000-109 | 3.43 | 363.40 | 368.36 | 82.84 | 104.13 |
| sum-40-200000-109 | 8.85 | 260.15 | 353.04 | 78.44 | 122.28 |
| sum-48-200000-109 | 15.08 | 342.92 | 365.42 | 81.54 | 133.13 |
| sum-32-2000000-109 | 5.04 | 720.75 | 593.95 | 1369.81 | 146.27 |
| sum-24-200000-109-signed | 2.53 | 239.68 | 230.55 | 59.89 | 100.00 |

| Scheduling input | Ergodis, 1 | CP-SAT, 1 | CP-SAT, 8 | Z3 PB, 1 | Z3 integer, 1 | Z3 PB, 8 | Z3 integer, 8 |
| :-- | --: | --: | --: | --: | --: | --: | --: |
| L2 | 2.74 | 228.22 | 240.27 | no proof | no proof | no proof | no proof |
| schedule-12-9-41 | 2.34 | 214.54 | 240.86 | 1056.12 | 1056.82 | 1066.44 | 1060.38 |
| schedule-18-9-41 | 3.06 | 269.39 | 322.09 | no proof | no proof | no proof | no proof |
| schedule-24-9-41 | 5.92 | 245.63 | 262.96 | no proof | no proof | no proof | no proof |
| schedule-18-27-41 | 542.68 † | 344.15 | 313.64 | no proof | no proof | no proof | no proof |
| schedule-12-9-73 | 2.61 | 241.84 | 302.09 | 1601.94 | 1622.33 | 1551.26 | 1534.04 |
| schedule-18-9-73 | 2.72 | 229.84 | 239.14 | no proof | no proof | no proof | no proof |
| schedule-24-9-73 | 10.58 † | 266.39 | 273.40 | no proof | no proof | no proof | no proof |
| schedule-18-27-73 | 56.74 † | 236.31 | 268.90 | no proof | no proof | no proof | no proof |
| schedule-12-9-109 | 4.08 † | 229.75 | 280.87 | 1788.24 | 1799.12 | 1800.08 | 1798.19 |
| schedule-18-9-109 | 5.89 † | 216.12 | 241.50 | no proof | no proof | no proof | no proof |
| schedule-24-9-109 | 3.55 | 215.54 | 236.19 | no proof | no proof | no proof | no proof |
| schedule-18-27-109 | 695.35 † | 211.37 | 222.42 | no proof | no proof | no proof | no proof |

In that earlier cohort, Ergodis closes its certificate on 23 of 29 inputs: all 16 subset cases and
seven of thirteen scheduling cases. Those 23 cases beat the fastest completed
CP-SAT configuration; wherever Z3 also completes, they beat its fastest arm.
On ten scheduling inputs, neither Z3 encoding proves the optimum in five
seconds at either worker budget. CP-SAT proves all thirteen scheduling optima.

| Scheduling certificate gap | Found optimum (also proved by CP-SAT) | Native root bound |
| :-- | --: | --: |
| 18 demands, loads 1–27, seed 41 | 12 | 13 |
| 24 demands, loads 1–9, seed 73 | 13 | 14 |
| 18 demands, loads 1–27, seed 73 | 10 | 11 |
| 12 demands, loads 1–9, seed 109 | 6 | 7 |
| 18 demands, loads 1–9, seed 109 | 10 | 11 |
| 18 demands, loads 1–27, seed 109 | 11 | 12 |

In the earlier cohort, the 18-demand, loads 1–27 families at seeds 41 and 109 lose on time:
native 542.68 and 695.35 ms against CP-SAT's 313.64 and 211.37 ms. That earlier implementation fixed the original examples while the larger
load ranges still exposed search cost and compact-certificate gaps.

A completed exact search now retains its optimal source assignment while
subsequent bounded fits improve and independently check the dual. Those fits
do not repeat traversal. On the two larger-load losses, the first weak-bound
search already accounted for about 98% and 99.97% of the previous node counts,
so removing retries alone cannot close them. The normalized-price implementation above now improves the bound before
that first search and closes both timing losses. The six-resource bound uses a fixed-width
dot product, with the same exact integer arithmetic as the generic bound.

Method selection occurs once during preparation. The tier driver keeps the
small-sum count plan where it fits, and uses the new feasibility plan otherwise.
The feasibility plan chooses between packed signed-range bitmaps and two
sorted half-sum lists using bounded storage and a work estimate. Its default
bitmap budget is 4,194,304 64-bit words across retained rows, and each half-list
is bounded to 1,048,576 records. Cases beyond both method bounds still refuse.
For scheduling, ungraded inputs of 12–64 demands with at least four resources
use the bounded search in this driver; graded and repeated-type routes remain
on their existing frontier paths. These are native driver choices, not a claim
that every scheduling API automatically selects this route.

The solve loops pass allocation guards, exact Python fixture comparisons
and before/after instruction profiles. Matched retained-control counter checks
preserve W1–W3's answers and work. Their instruction differences remain within
control-null noise on the clean retained build.
The certified scheduling path uses 1.76% fewer instructions on the original
case and 10.08–11.15% fewer on the two larger-load losses than the preceding
retained implementation. These internal counters compare native kernels;
the competitive timings above are fresh process measurements.
The selected kernels are serial.

### Inputs, raw measurements and reproduction

[Summary](https://github.com/tavisrudd/ergodis-evidence/blob/v0.1.0/evidence/subset-schedule-comparison.json),
[raw samples](https://github.com/tavisrudd/ergodis-evidence/blob/v0.1.0/evidence/subset-schedule-comparison.raw.jsonl) and
[complete inputs](https://github.com/tavisrudd/ergodis-evidence/blob/v0.1.0/evidence/subset-schedule-instances.json) are tracked with
binary and input hashes, source revision, unrounded medians/minima/maxima,
peak resident memory, actual work and witness/checker fields. The reusable
runner independently verifies the native closing dual and every supplied
assignment before accepting the results. Z3 uses pseudo-Boolean subset
equality; scheduling compares pseudo-Boolean and integer resource encodings.
No control receives the native optimum or certificate.

Build the example in the configured shared target directory, then supply its
path as `<native-example>` and a Python environment with the two pinned
packages as `<solver-python>`:

```text
nix develop path:./nix -c cargo build --release --example negative_control_tier
<solver-python> -m pip install ortools==9.14.6206 z3-solver==4.16.0
python3 scripts/subset_schedule_comparison.py \
  --ergodis <native-example> --python <solver-python> \
  --instances evidence/subset-schedule-instances.json \
  --output comparison.json --raw-jsonl comparison.raw.jsonl --rounds 7
nix develop path:./nix -c python3 python/check_subset_sum_feasibility.py --ergodis <native-example>
nix develop path:./nix -c python3 python/check_resource_choice_search.py --ergodis <native-example>
```

## Negative-control tier

This section preserves the original measured implementations. Its L2 frontier
loss and L3 width refusal are historical; the current driver and generated
families are measured in the comparison above. The receipt pins the original
source files in Git so its hashes remain verifiable after later kernel edits.

The application rows above are all instances ergodis compiles well. This tier
measures the frontier instead: it runs instances on both sides of the compiler's
current reach, predicted before measurement, and reports the losses as rows
rather than as a disclaimer.

The predictions and the checklist that generated them are in
`docs/ergodis-shape-classifier.md`. That page identifies favorable structure,
poor-fit workloads and resource-bound refusals for these kernels. Its
predictions concern performance on this corpus, not general API acceptance.

Two kernels carry all six rows deliberately, so the comparison isolates the
classifier's decision rather than two different implementations. The bounded
subset-sum kernel appears three times and the weighted repair scheduler three
times, each on both sides of the frontier.

### Predicted before measurement

| row | instance | classifier verdict | deciding test | predicted |
| :-- | :------- | :----------------- | :------------ | :-------- |
| L1 | subset-sum feasibility, 60 generic weights in 1..32,000 | not yet compiled well | state scales with numeric magnitude | ergodis loses |
| L2 | scheduling, 6 resources, 18 demands, random loads 1..9, no grading | not yet compiled well | Pareto frontier is the state and grows with the load range | ergodis loses |
| L3 | subset-sum feasibility, 40 weights in 1..200,000 | not yet compiled | same, one magnitude further out | ergodis loses |
| W1 | subset-sum feasibility, 60 items over a 6-symbol weight alphabet | compiles today | repeated interface | ergodis wins |
| W2 | scheduling, 400 demands, equal weighted option mass 6 | compiles today | linear conservation law, verified positive grading | ergodis wins |
| W3 | scheduling, 4,000 demands over 6 demand types | compiles today | repeated interface | ergodis wins |

The classifier file was hashed before any measurement; the report records that
hash, the timestamp, and the two changes made to the file between the first hash
and the run.

### Historical measurements

Three paired rounds per row, fresh process per sample, rotated A/B order, both
sides pinned to the same CPU and run under `choom -n 1000`, with process
high-water RSS recorded. The displayed fields are internal elapsed timers:
native preparation and solve, or CP-SAT model construction and solve after
imports and input loading. They exclude process startup and must not be
compared with the process-start timings above. The control is single-worker
CP-SAT from OR-Tools 9.14. Times are medians of unrounded samples.

| row | ergodis | CP-SAT | ergodis RSS | CP-SAT RSS | exact agreement | outcome |
| :-- | ------: | -----: | ----------: | ---------: | :-------------- | :------ |
| L1 | 37.034 ms | 139.042 ms | 18.0 MiB | 351.5 MiB | both feasible | ergodis 3.75x — **misprediction** |
| L2 | 192.982 s | 14.098 ms | 28.5 MiB | 74.2 MiB | both 10 repairs | CP-SAT 13,689x — predicted loss |
| L3 | declined | 53.590 ms | 2.1 MiB | 74.6 MiB | control feasible; ergodis returned no answer | declared-bounds refusal — predicted loss |
| W1 | 0.056 ms | 1.691 ms | 2.0 MiB | 73.2 MiB | both feasible | ergodis 30.13x — predicted win |
| W2 | 0.682 ms | 56.278 ms | 2.3 MiB | 80.3 MiB | both 60 repairs | ergodis 82.51x — predicted win |
| W3 | 2.155 ms | 2.949 s | 3.1 MiB | 174.8 MiB | both 300 repairs | ergodis 1,368.75x — predicted win |

Five of six rows landed on the predicted side, so the acceptance gate — at least
one predicted loss and one predicted win as predicted — holds with two losses
and three wins.

### Matched Z3 controls for the repeated and graded rows

A fresh matched cohort adds Z3 4.16.0 on one thread to W1–W3. It preserves
these inputs and exact objectives: W1's repeated-weight subset feasibility,
W2's 400 graded demands with optimum 60, and W3's 4,000 repeated-type
demands with optimum 300. Z3 receives direct item/option variables, with
pseudo-Boolean subset equality and both pseudo-Boolean and integer resource
loads. Every returned assignment is independently replayed; an equal
optimizer lower and upper bound is required before an optimum is accepted.

Seven rotated fresh-process samples cover completed arms; bounded arms use
three samples. CPU 3, the current shared host, startup, model construction,
solve and output are included. Z3 has a five-second solve limit and a
30-second process limit. The old CP-SAT timings above remain a separate
cohort. Completed times are geometric means with 95% intervals.

| Input | Ergodis | Z3 pseudo-Boolean | Z3 integer loads |
| :-- | --: | --: | --: |
| W1 | 3.26 ms [2.49, 4.26] | 80.09 ms [65.89, 97.36] | same subset encoding |
| W2 | 3.70 ms [3.36, 4.08] | no optimum proved within 5 s | no optimum proved within 5 s |
| W3 | 5.94 ms [5.60, 6.29] | no optimum proved within 5 s | no optimum proved within 5 s |

W1 completes with the same feasibility answer in both engines, faster in
Ergodis. Neither Z3 load encoding proves W2 or W3 within the solve limit;
no exact-time ratio is inferred for them. The maintained inputs, sample
records and build identities are in `evidence/z3-weighted.json` and its
`.raw.jsonl`. Reproduce with `scripts/z3_weighted_comparison.py` and the
existing retained native driver plus the pinned Z3 Python environment.
The overview's separate paired charts and tables show these outcomes.

The W2 and W3 rows measure the scheduler after the counted-type reduction
described below, which was written in response to the first run of this tier.
Before that change, on a quieter host, they read 2.939 ms / 19.52x and
1.288 s / 2.35x. The predictions, the instances, and the protocol are unchanged;
only the kernel improved, and every row's answer is identical before and after.

This recorded run was taken on a more loaded host than the first: every row,
including the ones no change touched, is slower than in the earlier run, L1 by
about 1.6x and L2 by about 1.4x. Ratios within a row remain paired and rotated
and so stay meaningful, but the absolute times are not comparable across runs
and the ratios carry that noise too. All numbers in this section come from the
single recorded run in `evidence/negative-control-tier.json`.

### What each side hands back

The column below is an advantage column and it applies to the losses too: on L2,
where CP-SAT is four orders of magnitude faster, it still returns an assignment
with no independently checkable proof of its optimality.

| row | ergodis certificate | independent replay | control certificate |
| :-- | :------------------ | -----------------: | :------------------ |
| L1 | 8 B selected-item bitmask | 350 ns | none emitted |
| L2 | 280 B assignment, 10 demands x 6 loads | 2.42 us | none emitted |
| L3 | none: the instance was declined | -- | none emitted |
| W1 | 8 B selected-item bitmask | 361 ns | none emitted |
| W2 | 720 B assignment, 60 demands x 2 loads | 1.35 us | none emitted |
| W3 | 3,600 B assignment, 300 demands x 2 loads | 18.05 us | none emitted |

Certificate sizes and replay costs are from the pre-fix run; the counted-type
reduction returns the same assignment object, so they are unchanged in kind.

The ergodis replay is independent of the solve: it re-adds the selected weights
and compares with the target, or re-adds the chosen loads, checks every capacity
and checks that each chosen load vector really is an option of its demand. It
touches neither the compiled plan nor the dynamic-programming state. CP-SAT
returns an assignment, from which feasibility can be rechecked, but emits no
proof log here, so neither its claimed optimum on L2 and W-rows nor its
feasibility verdict on L3 carries an artifact a third party can replay. Where
this document reports "exact agreement", that means the two independently
written models returned the same number, which is the strongest cross-check
available for these rows.

### The one misprediction

L1 was predicted to lose and won by 3.85x. The prediction assumed that a
dynamic-programming width near 10^6 would already be past the point where
CP-SAT's search wins. It is not: a single equality row over 60 generic weights
gives CP-SAT a weak linear relaxation and no propagation to speak of, so it
searches, while the compiled dynamic program does a fixed 1.9 x 10^7 transitions
and finishes. The classifier's own deciding test was right about the shape — the
state does scale with the numeric magnitude of the data, and nothing about L1
contradicts that — but the test says nothing about where the resulting cost
crosses the control's. The historical feasibility ladder below found no
crossover among its admitted rows. The L3 refusal reflected the driver's width budget rather than a measured
timing loss, so the shape alone did not support the predicted direction.

### Historical feasibility ladder and current exact-count widths

In the historical run, L1 won by 3.75x at a compiled width near 10^6 and L3
was declined at roughly four times that width, leaving the crossover between
them unmeasured.
The following historical feasibility ladder used eight instances of the L1
shape with increasing weight magnitude. Its old width budget refused the last
three rows; it did not measure a crossover beyond that budget.

| row | maximum weight | compiled width | ergodis | CP-SAT | ergodis RSS | CP-SAT RSS | outcome |
| :-- | -------------: | -------------: | ------: | -----: | ----------: | ---------: | :------ |
| C1 |  2,000 |    52,886 |  1.584 ms |   6.539 ms |  2.8 MiB |  87.6 MiB | ergodis 4.13x |
| C2 |  6,000 |   195,557 |  4.685 ms |  20.423 ms |  5.1 MiB | 130.9 MiB | ergodis 4.36x |
| C3 | 12,000 |   285,576 |  6.187 ms |  28.191 ms |  6.9 MiB | 157.2 MiB | ergodis 4.56x |
| C4 | 20,000 |   625,002 | 14.768 ms |  59.492 ms | 12.7 MiB | 260.8 MiB | ergodis 4.03x |
| C5 | 28,000 |   866,296 | 21.002 ms |  82.821 ms | 17.0 MiB | 331.9 MiB | ergodis 3.94x |
| C6 | 34,000 | 1,097,493 |  declined | 106.245 ms |  2.1 MiB | 403.9 MiB | declared-bounds refusal |
| C7 | 40,000 | 1,317,625 |  declined | 127.804 ms |  2.0 MiB | 469.2 MiB | declared-bounds refusal |
| C8 | 60,000 | 1,966,503 |  declined | 189.501 ms |  2.0 MiB | 662.6 MiB | declared-bounds refusal |

The historical feasibility measurements show no crossover among the five
admitted rows. They do not establish performance beyond the original width
budget, and the refusal is not a timing loss. The later feasibility routes
and their comparisons are described above.

The exact-count plan now accepts widths up to the caller's explicit budget,
subject to the item, transition, reachability-word, window-offset and
addressable-storage limits. `MAX_SUBSET_SUM_WIDTH` remains a conventional
budget used by existing callers, not a global admission cap. The two count
arrays use 16 bytes per normalized width; packed reachability uses eight bytes
per word per item layer. These are workspace allocation sizes, not peak RSS.

The same eight inputs were run as exact-count queries with a width budget of
2,000,000. An independent Python coefficient counter checked every count, and
an independent original-index witness was matched for every row. No row was
refused. No competitive wall-time comparison was made for these count queries.

Reproduce the count and witness checks with the release example and the
independent Python counter:

```sh
nix develop path:./nix -c cargo build --release --all-features --example negative_control_tier
python3 scripts/negative_control_tier_run.py --ergodis <release-example> \
  --exact-count --output subset-count-width.json
```

| Row | Normalized width | Exact count | Workspace bytes |
| :-- | ---------------: | ----------: | --------------: |
| C1 | 52,886 | 7,777,162,806,637 | 1,249,752 |
| C2 | 195,557 | 1,735,352,910,881 | 4,620,240 |
| C3 | 285,576 | 1,388,998,726,810 | 6,747,160 |
| C4 | 625,002 | 603,232,181,483 | 14,765,840 |
| C5 | 866,296 | 410,276,597,468 | 20,466,304 |
| C6 | 1,097,493 | 327,937,162,906 | 25,928,600 |
| C7 | 1,317,625 | 234,318,960,675 | 31,128,944 |
| C8 | 1,966,503 | 163,987,961,313 | 46,458,824 |

The ladder fixes the item count at sixty and varies weight magnitude, so it
covers one line through the instance space. A bounded meet-in-the-middle
counting candidate was evaluated on these inputs and reverted after refusing
all eight rows at its half-sum entry bound. Its disjoint partition of original
item positions retained every half-subset mask, including equal-sum masks;
matching runs contributed the product of their lengths. Admitted small cases
matched exhaustive counts and original-item witnesses, but no ladder count
was obtained.

Each ladder row required 1,073,741,824 records per half, above the candidate's
16,777,216-entry ceiling. Three arrays of 16-byte records would require 48 GiB
for a row, exceeding the explicit 768 MiB workspace budget. These are calculated
allocation sizes; the candidate refused before allocating the arrays.
[The counting evaluation](https://github.com/tavisrudd/ergodis-evidence/blob/v0.1.0/evidence/subset-count-halves.json) records the
refusals and the single interleaved instruction-count set. Refusal instruction
counts describe admission cost. No competitive wall-time comparison was made.

### Why the original L2 frontier loses: dominance maintenance

L2 is the tier's one algorithmic loss, and the cause is not the size of the
search. A demand-scaling probe of the same shape:

| demands | transitions | peak Pareto states | repaired | ns per transition |
| ------: | ----------: | -----------------: | -------: | ----------------: |
|       8 |      17,295 |              6,192 |        8 |             5,862 |
|      10 |      76,779 |             16,761 |        9 |            15,500 |
|      12 |     258,499 |             28,669 |       10 |            30,674 |
|      14 |     476,352 |             50,277 |       10 |            48,424 |
|      16 |     851,424 |             76,752 |       10 |            69,008 |
|      18 |   1,466,440 |            111,079 |       10 |           149,494 |

The whole 18-demand instance examines 1.47 million transitions. For comparison,
W3 examined 172 million transitions in 1.29 seconds before the counted-type
reduction. L2's cost per examined transition is 5.9 microseconds at eight
demands and rises to about 132 microseconds in the tier run, four orders of magnitude worse than the roughly
7.5 nanoseconds per transition W3 achieves, and it rises in proportion to the
peak frontier size. Cost per transition proportional to frontier size is the
signature of a linear dominance scan: each candidate state is compared against
the whole retained frontier, giving quadratic behaviour in the frontier.

The dense lattice transform that replaces that scan with a prefix maximum cannot
be selected here, because six resources at capacity 40 give a dense state space
of `41^6`, about 4.75 x 10^9. So the six-dimensional case falls back to the
quadratic scan. The optimum is already 10 from twelve demands onward, so the
extra work buys nothing.

This reframes the row. L2 is not a shape whose search explodes; it is a shape
whose bookkeeping does. The two mechanisms that would close it are a dominance
structure with sublinear queries — divide-and-conquer maxima or a k-d tree over
the load vectors — and a dual bound on the compiled model to prune the frontier,
which is the piece CP-SAT has and the frontier search does not. Neither mechanism was part of this measured frontier. The later comparison
above instead selects a separate branch-and-bound kernel with a checked dual;
this probe describes the historical frontier route.


Replay both probes with:

```text
nix develop path:./nix -c \
  cargo build --release --example negative_control_l2_probe
taskset -c 3 <shared-target-dir>/release/examples/negative_control_l2_probe \
  > evidence/l2-dominance-scaling.tsv
```

These are bounded results for fourteen instances against one control on one host.
They are not a general solver comparison, they say nothing about instances
outside the six, and the classifier is not claimed to be complete. Raw samples,
artifact hashes, and the exact protocol are in
`evidence/negative-control-tier.json` with the adjacent raw transcript.
Replay every row with:

```text
scripts/negative-control-tier.sh
```

Validate a recorded bundle without rerunning it with
`scripts/check-negative-control-evidence.sh`.

## Datalog against Soufflé

The `ergodis-rules` crate includes a demand-driven evaluator for positive
Boolean Datalog (`Demand`), which the `ergodis-datalog-module` provider
wraps. This comparison runs it against [Soufflé](https://souffle-lang.github.io/)
2.5, a widely used compiled Datalog engine, on generated inputs. Both engines
run the same rules on the same fact files and must return the same tuples.

**Historical comparison cohorts.** Every Datalog timing and memory table below,
including the scaling, proof and Z3 cohorts, retains its original measurements
and versions. None measures the current evaluator after the storage and worker
changes described here; their ratios are historical, not current rankings.
No comparison was refreshed. In December 2026 the evaluator also gained
size-aware join planning with worst-case-optimal joins, a corrected hash mix,
parallel bucket sorting, worker hand-off without hot-path locks and a cheaper
certificate decode in the checker; no table below measures them.

The evaluator now compresses a static index only when its fact density is low
and its estimated probe count is below the key-space size. This preparation-time
probe filter keeps hot Access indexes unchanged. Internal retained-control
instruction guards on the ten frozen inputs recorded 1.04% and 3.10% fewer
instructions for the binary and three-column degree-32 triangles. Their
recorded resident peaks fell from 72.426 to 11.934 MiB and 126.232 to 65.816 MiB;
static-index storage fell from 68,714,520 to 5,275,668 bytes in each case.
The accepted tradeoff is +0.640% instructions on Access at 1.5 million accounts
and +0.164% on blast closure at 64,000 packages, beyond their control/control
(A/A) noise. These are internal regression results, not refreshed comparisons
with other engines.

Workers now park until the first phase is published and retain the bounded
watch between later phases. This removes the unused initial watch when all
steps stay below the parallel threshold, as on Access 10,000. Its internal
instruction guards passed on all ten inputs at one and eight workers; exact
outputs, work counts, checker acceptance and zero-allocation checks held.
The join-kernel machine code was unchanged. No complete-proof speedup is
inferred from those guards.

Remaining costs stay visible: smaller membership buckets were rejected because
extra collision-chain probes raised instructions by 0.69585% on large Access
and 0.27397% on blast closure. Triangle workers still spend CPU waiting between
phases. Row stores, witness support and membership storage retain memory gaps,
especially on same-generation and three-column triangle queries; the historical
Soufflé and scaling tables below document their original extent. Selective
static sizing does not establish that those gaps have closed.

### What the scenarios mean

**Transitive closure** derives every pair of nodes joined by a directed path:
`path(x,y) :- edge(x,y).` and `path(x,z) :- path(x,y), edge(y,z).` The sparse
graph gives each node three random out-edges; the dense graph gives each node
out-edges to a quarter of the nodes.

**Same generation** derives every pair of nodes at the same depth below a
common ancestor: `sg(x,y) :- par(x,p), par(y,p).` and
`sg(x,y) :- par(x,p), sg(p,q), par(y,q).` The sparse input is a random tree,
in which each node has one parent below it. The dense input is a random DAG,
in which each node has two parents.

**Triangles** keeps each edge that closes a directed triangle:
`tri(x,y) :- edge(x,y), edge(y,z), edge(z,x).` The variable `z` appears only
in the body, so one witness per edge is enough. It runs on five kinds of
graph: the dense closure graph at 1,024 and 2,048 nodes, where nearly every
edge closes many triangles; sparse graphs with 16 random out-edges per node at
4,096, 16,384 and 65,536 nodes, where few edges close one; 32 random out-edges
per node at 4,096 nodes; and a power-law graph of 16,384 nodes. The power-law
graph is a directed Chung–Lu graph with a degree exponent of 2.5 and a mean
out-degree of 16, so a few low-numbered hubs have thousands of edges in each
direction.

**Triangle listing** keeps every variable: `tri3(x,y,z) :- edge(x,y),
edge(y,z), edge(z,x).` lists each directed triangle once per rotation, on the
graph with 32 out-edges per node.

**Affected set** asks what a change affects in a dependency graph. Each of
4,000 packages depends on three distinct lower-numbered packages, which gives
11,994 dependency edges. One package is marked as changed, and the query
derives every package that depends on it directly or indirectly:
`affected(x) :- changed(x).` and `affected(x) :- dep(x,y), affected(y).`

### Results

Each wall time and peak resident set size (RSS) is the median of nine rounds.
The ratio is Ergodis time divided by Soufflé time, so a value below 1 favors
Ergodis. It is the geometric mean of the per-round ratios, with a 95% t
interval in brackets.

| scenario             |  nodes | input facts | output tuples | Ergodis wall / RSS   | Soufflé wall / RSS   | Ergodis/Soufflé      | faster        |
| :------------------- | -----: | ----------: | ------------: | :------------------- | :------------------- | :------------------- | :------------ |
| closure, sparse      |  4,096 |      12,288 |    15,679,566 | 663.9 ms / 484.5 MiB | 7,061 ms / 281.7 MiB | 0.094 [0.093, 0.095] | Ergodis 10.7x |
| closure, dense       |  1,024 |     262,144 |     1,048,576 | 863.2 ms / 44.7 MiB  | 7,020 ms / 31.1 MiB  | 0.123 [0.122, 0.123] | Ergodis 8.2x  |
| same gen, sparse     |  4,096 |       4,095 |     1,930,883 | 86.6 ms / 79.6 MiB   | 469.8 ms / 32.7 MiB  | 0.185 [0.182, 0.188] | Ergodis 5.4x  |
| same gen, dense      |  1,024 |       2,045 |     1,033,985 | 69.3 ms / 43.2 MiB   | 488.4 ms / 27.7 MiB  | 0.143 [0.140, 0.146] | Ergodis 7.0x  |
| triangles, dense     |  1,024 |     262,144 |       262,144 | 33.5 ms / 26.8 MiB   | 113.0 ms / 9.1 MiB   | 0.299 [0.292, 0.306] | Ergodis 3.3x  |
| triangles, dense     |  2,048 |   1,048,576 |     1,048,576 | 136.9 ms / 96.1 MiB  | 502.6 ms / 24.0 MiB  | 0.274 [0.270, 0.278] | Ergodis 3.6x  |
| triangles, 16 out    |  4,096 |      65,536 |         4,114 | 60.5 ms / 71.6 MiB   | 90.9 ms / 4.8 MiB    | 0.665 [0.646, 0.685] | Ergodis 1.5x  |
| triangles, 16 out    | 16,384 |     262,144 |         4,126 | 250.1 ms / 33.8 MiB  | 441.0 ms / 6.6 MiB   | 0.567 [0.562, 0.572] | Ergodis 1.8x  |
| triangles, 16 out    | 65,536 |   1,048,576 |         4,023 | 1,641 ms / 88.8 MiB  | 2,182 ms / 14.1 MiB  | 0.753 [0.744, 0.762] | Ergodis 1.3x  |
| triangles, 32 out    |  4,096 |     131,072 |        29,136 | 86.9 ms / 75.2 MiB   | 321.5 ms / 5.7 MiB   | 0.271 [0.266, 0.277] | Ergodis 3.7x  |
| triangles, power law | 16,384 |     262,494 |       119,629 | 250.7 ms / 56.8 MiB  | 542.6 ms / 7.8 MiB   | 0.462 [0.457, 0.466] | Ergodis 2.2x  |
| triangle listing     |  4,096 |     131,072 |        32,853 | 109.4 ms / 129.3 MiB | 352.7 ms / 5.9 MiB   | 0.311 [0.309, 0.314] | Ergodis 3.2x  |
| affected set         |  4,000 |      11,995 |         1,054 | 2.4 ms / 3.3 MiB     | 5.3 ms / 4.4 MiB     | 0.455 [0.421, 0.492] | Ergodis 2.2x  |

**Triangles stop at the first witness.** Because the head drops `z`, Ergodis
leaves the join at the first `z` that closes a triangle for an edge, as the
loop Soufflé generates does. Earlier versions enumerated every `z` and
discarded the repeated head tuples, which made the dense 1,024-node query 7.8
times slower than Soufflé (896 ms against 121 ms). The stop is chosen per
rule when the plan is compiled and changes no derived tuple, derivation order
or certificate byte; on the dense graph it cuts the evaluation from about
830 ms to 15 ms.

**Facts are admitted as a prepared source.** The driver reads each fact file
into one integer array and hands the arrays to `Demand` as a prepared source,
whose identity is a hash of a compact binary encoding. Earlier versions built
a wire `Program`, with one owned record per fact, and admitted it through the
JSON identity; that cost more than the evaluation on the triangle queries. On
the dense 1,024-node graph, reading and admitting the facts and reserving the
workspace now take 12 ms instead of 57 ms, and peak memory falls from 66 MiB
to 27 MiB. Callers that hold JSON programs still use the wire form, at the
earlier cost.

The historical losses are as much a part of the result as the wins:

- **Memory.** Ergodis uses more peak memory than Soufflé in every scenario
  but the affected set: 1.4 to 2.4 times as much on closure and same
  generation, and 3 to 22 times as much on the triangle queries. Its row
  stores, witness columns and join indexes are touched in proportion to the
  derived rows and the input. The witness columns are what later supports the
  certificate.
- **Triangles on large sparse graphs.** At 65,536 nodes and a million edges
  Ergodis is 1.3 times faster, the narrowest triangle margin. It spends 1.57 s
  of its 1.64 s in evaluation, almost all of it probing the join indexes over
  the million-edge relation; that cost is unchanged by the early stop, because
  nearly every edge has no witness at all.
- **Preparation on sparse triangle queries.** With 16 or 32 out-edges per node
  at 4,096 nodes, preparing the plan takes about 20 ms, a third of the
  Ergodis time; that is mostly reserving and building the join indexes, not
  admission.
- **Small queries.** The affected-set query finishes in under 10 milliseconds
  on both sides, and process startup accounts for most of that. Ergodis
  evaluates the query itself in about 0.1 ms, and admitting the source and
  reserving the workspace take about 0.3 ms. Timings of processes this short
  move between runs on a shared host, so read this row with care.

### Matched native Z3 comparison

A separate nine-round, rotated fresh-process comparison runs the same 13
positive Datalog inputs through Z3 4.16.0's native fixedpoint engine and
Ergodis on one thread each. Every completed output matches the original
canonical tuple digest. The timer includes startup, input reads, rule/model
construction, evaluation and complete TSV output. Compilation and digest
checks remain outside the timer. The current shared host uses the powersave
governor with boost enabled; these clocks are separate from the Soufflé
comparison above. Times below are geometric means with 95% intervals.

Ergodis is 4.0–2047 times faster on the 12 completed Z3 cohorts.

| Input | Ergodis | Z3 |
| :-- | --: | --: |
| affected-dag:4000 | 2.76 ms [2.44, 3.13] | 12.88 ms [11.01, 15.06] |
| closure-dense:1024 | 938.44 ms [862.13, 1021.51] | 35852.26 ms [33826.90, 37998.88] |
| closure-sparse:4096 | 596.80 ms [587.35, 606.40] | 39223.74 ms [39067.85, 39380.25] |
| samegen-dense:1024 | 64.79 ms [64.08, 65.50] | 2279.15 ms [2271.58, 2286.74] |
| samegen-sparse:4096 | 74.48 ms [72.56, 76.44] | 3835.96 ms [3817.25, 3854.76] |
| tri3-deg32:4096 | 104.40 ms [103.25, 105.55] | 2776.80 ms [2755.85, 2797.91] |
| triangle-deg32:4096 | 85.03 ms [83.16, 86.94] | 2726.83 ms [2719.56, 2734.13] |
| triangle-dense:1024 | 28.21 ms [27.57, 28.86] | 57740.80 ms [55953.48, 59585.22] |
| triangle-dense:2048 | 123.02 ms [113.35, 133.51] | out of memory |
| triangle-powerlaw:16384 | 576.48 ms [461.86, 719.54] | 34849.98 ms [32995.98, 36808.15] |
| triangle-sparse:16384 | 654.17 ms [574.52, 744.87] | 3844.48 ms [3700.67, 3993.88] |
| triangle-sparse:4096 | 85.25 ms [84.05, 86.47] | 761.31 ms [755.65, 767.01] |
| triangle-sparse:65536 | 4263.64 ms [3256.36, 5582.50] | 16861.49 ms [14985.55, 18972.25] |

The dense 2,048-node triangle input exhausts host memory in Z3, with a
kernel-confirmed kill at approximately 14 GiB resident memory. It has no
completed Z3 sample, so there is no exact-time ratio for that row. Ergodis
completes all 13 inputs. The earlier memory losses to Soufflé remain; this
new Z3 comparison does not erase them. Full samples, matched inputs,
build provenance, intervals, ratios and memory are in
`evidence/datalog-z3-legacy.json` and its `.raw.jsonl`. The overview's paired
charts and tables display the completed comparisons and the memory failure.
Reproduce with `scripts/build-z3-datalog.sh`, then
`scripts/datalog_z3_run.py --suite legacy` using retained native/Z3 binaries.

### Certificates

Ergodis can also emit a derivation certificate. It records, for each derived
tuple, the rule that produced it and the premises it used. The driver encodes
the prepared source in its canonical binary form, and the independent checker
in `ergodis-verify` decodes and admits that encoding again itself, checks
every derivation, and then checks that no rule can derive a missing tuple from
the final relations. Separate fresh processes measured these steps after the
timed rounds, with three rounds per scenario:

| scenario                     | derivations | source encoding | certificate build | independent check | checking process peak RSS |
| :--------------------------- | ----------: | --------------: | ----------------: | ----------------: | ------------------------: |
| closure, sparse              |  15,679,566 |          0.3 ms |          170.6 ms |          877.0 ms |                  1382 MiB |
| closure, dense               |   1,048,576 |          7.9 ms |           13.6 ms |        1,009.3 ms |                   133 MiB |
| same gen, sparse             |   1,930,883 |          0.1 ms |           26.6 ms |          171.8 ms |                   236 MiB |
| same gen, dense              |   1,033,985 |         0.07 ms |           14.6 ms |           84.3 ms |                   121 MiB |
| triangles, dense, 1,024      |     262,144 |          7.6 ms |            3.9 ms |           16.8 ms |                    57 MiB |
| triangles, dense, 2,048      |   1,048,576 |         32.4 ms |           17.7 ms |           76.2 ms |                   219 MiB |
| triangles, 16 out, 4,096     |       4,114 |          1.9 ms |            0.1 ms |           60.1 ms |                   157 MiB |
| triangles, 16 out, 16,384    |       4,126 |          7.7 ms |            0.1 ms |          256.1 ms |                    47 MiB |
| triangles, 16 out, 65,536    |       4,023 |         32.7 ms |            0.1 ms |        1,919.4 ms |                   141 MiB |
| triangles, 32 out            |      29,136 |          3.8 ms |            0.6 ms |          100.1 ms |                   203 MiB |
| triangles, power law         |     119,629 |          7.9 ms |            2.0 ms |          235.3 ms |                    75 MiB |
| triangle listing             |      32,853 |          4.0 ms |            0.7 ms |          151.1 ms |                   203 MiB |
| affected set                 |       1,054 |          0.3 ms |           0.01 ms |            6.5 ms |                    34 MiB |

The check repeats the closed-world join, so on most inputs checking costs as
much as evaluating or more. Like the evaluator, the checker stops joining a
rule body once the head variables are bound and the head tuple is present,
because every further match yields that same tuple; on the dense 1,024-node
triangles the check took about 2 s before that cut and now takes 17 ms. Re-admitting the
prepared encoding instead of the wire program also lowers the checking
process's peak memory, by half or more on the larger triangle inputs. On the
affected-set query, the check costs far more than the evaluation because the
checker builds its own stores and indexes. Soufflé has no comparable artifact.
Its provenance mode can explain an individual tuple after the fact, but it
does not emit an artifact that a separate program checks for soundness and
completeness. That mode was not measured here.

### A recursive minimum: a capability, not a timing

The rule `cost(y) = min over x of cost(x) + w` for each `link(x, y, w)`,
starting from `cost(source) = 0`, computes the cheapest route from one node,
such as the least repair traffic needed to reach each node. It recurses
directly through its own minimum. The probe writes it for Soufflé as
`benches/datalog-souffle/route.dl`:

```text
cost(s, 0) :- source(s).
cost(y, c) :- link(_, y, _), c = min c0 + w : { cost(x, c0), link(x, y, w) }.
```

On a generated graph of 4,096 nodes and 12,288 links with weights 1 to 9,
Soufflé 2.5 refuses the program in both the interpreter and `souffle -o`.
Both exit with status 1 and the message
`Unable to stratify relation(s) {cost}` ... `has cyclic aggregation`. The
same rule runs on the Ergodis relational min-plus evaluator (`WeightedPlan`)
over the same fact files. It returns costs for the 3,828 reachable nodes in
a median of 1.5 ms of evaluation. The independent weighted checker
(`ergodis_verify::weighted::verify`) accepts the detached result in 3.4 ms.
The costs equal two separate Dijkstra computations, one in the driver and one
in the probe script. This is a capability observation, not a speed
comparison: Soufflé produces no result to time. Soufflé can express shortest
paths in other ways, for example with subsumption, and the probe does not test
those. The verbatim diagnostics, input digests and Ergodis results are in
`evidence/datalog-souffle-recursive-min.json`.

A separate Z3 4.16.0 probe expresses the same minimum-cost map with integer
shortest-path potentials. Reachability is computed inside the process without
computing costs. Each reachable vertex has a nonnegative distance, sources
have distance zero, and every edge bounds its destination by the origin plus
its weight. Maximizing the sum returns the pointwise greatest feasible
potential, which is the shortest-distance map. This uses ordinary integer
optimization rather than finite Boolean Datalog's recursive minimum.

On 64 vertices, Z3 and Ergodis return the same 61 reachable costs and match an
independent Dijkstra map. On the original 4,096-vertex input, Ergodis returns
all 3,828 checked costs; Z3 returns no complete result before the 305-second
process limit, with a 300-second optimizer limit configured. These are single
capability probes, not stable timing or speedup claims. Input hashes, complete
observations and build provenance are in
`evidence/datalog-z3-recursive-min.json`. Reproduce with
`scripts/z3_route_probe.py` and the native clients rebuilt by
`scripts/build-z3-datalog.sh`.

### Methodology

Each sample starts a fresh process for one engine. The process is pinned to
one logical CPU with `taskset` and runs under `choom -n 1000`. Within each
round, the engine that starts first alternates. The timed region covers
process startup, reading the tab-separated fact files, evaluation, writing the
complete output relation as tab-separated text, and exit. A monotonic clock in
the parent process measures it. GNU time, wrapped directly around each engine,
records peak RSS. The Ergodis side is
`crates/rules/examples/datalog_process.rs`. It is built in release mode and
calls the public `Demand` API with a prepared source
(`Demand::prepared_builder`), built from the fact files read into one integer
array per relation; reading, admission and the source identity hash are all
inside the timed region. Soufflé is the
nixpkgs build at the revision the repository flake locks. It has a 32-bit word,
is compiled once per rule file with `souffle -o` (g++ 15.2.0, `-O3`), and runs
with `-j 1`. Compilation takes 8 to 12 seconds per rule file and about
465 MiB. It is not part of any timed sample.

The first output of each engine is reduced to its sorted set of distinct
lines. The two digests must be equal, and neither output may contain a
duplicate line. Every later output must be byte-identical to that engine's
first output. Every scenario passed before any ratio was computed.

The host was shared with other work, with a one-minute load average between
1.0 and 1.3 during the samples. Evaluator limits apply to
these inputs. `Demand` admits rule bodies of at most four atoms, relations of
arity at most four, at most 2^24 rows per derived relation by default, and a
workspace reservation of at most 16 GiB. The sparse closure, at 15.7 million
rows, is close to that row limit. The browser and module provider defaults are
much lower: 4,096 rows per relation and a 64 MiB reservation. The affected-set
query fits within them; the other scenarios do not.

Raw samples, input and output digests, binary hashes, versions and host
details are in `evidence/datalog-souffle.json` and the adjacent
`evidence/datalog-souffle.raw.jsonl`. Replay both the comparison and the
recursive-minimum probe with:

```text
ROUNDS=9 scripts/datalog-souffle.sh
```

### What this comparison does not establish

It covers the generated scenarios above, all positive Boolean Datalog, and one
recursive-minimum capability probe, on one x86-64 Linux host with both engines
on one thread. It does not rank the two engines in general. Soufflé supports
much more: negation, aggregation, arithmetic, records, strings, parallel
evaluation, an interpreter, and join planning for programs far larger than
these. None of those features is measured here, and no speed is claimed for
the recursive minimum.

### Datalog at scale

**Historical scaling cohorts.** These October 2026 measurements predate the
adopted static index sizing, first-phase worker parking and the December
join-planning, hashing, sorting, worker and checker changes. Values and original clock
boundaries are unchanged.

This comparison runs the browser examples' own queries from page size up to
tens of millions of facts. It adds DuckDB, TypeDB and multi-threaded runs
beside compiled Soufflé, and a hand-written C graph search as a lower bound.
Every arm reads the same fact files and must return the same tuples.

Ergodis runs in two arms: one thread on one core, and N threads built with
the `parallel` feature, which read the facts, prepare the plan, evaluate and
write the output on N cores. Soufflé, DuckDB and TypeDB also run on several
cores. CPU time is reported beside wall time for every multi-threaded arm,
because a threaded arm can finish sooner while spending more CPU.

#### Matched Z3 comparison

A separate fresh-process cohort adds Z3 4.16.0’s native fixedpoint Datalog
engine to all 24 existing scaling inputs. Its range-restricted rules copy
unsigned input IDs through 32-bit finite sorts; no arithmetic creates new
values. The client inserts facts directly through the native API and writes
the complete TSV relation. Input reads, rule construction, evaluation and
answer writing are inside the process timer; compilation and sorted distinct
output hashing are outside it. Every completed sample matches the existing
comparison’s canonical digest and has no duplicate tuple.

Ergodis completes all 24 inputs. Z3 completes every repeated sample on 20;
on those inputs Ergodis is 4.4–41 times faster on one thread and 3.5–86 times
faster on the previously probed four- or eight-thread mode. These ranges use
same-cohort geometric means; per-input times, 95 per cent intervals, paired
ratios, CPU time and peak resident memory are maintained in
`evidence/datalog-z3-scaling.json` and its `.raw.jsonl`. The host is shared,
uses the powersave governor and has boost enabled; the raw records retain
load and page-fault counts. Absolute times and memory failures are bounded
observations on this host, not a general solver ranking.

| input | Ergodis, one thread | Ergodis, parallel | Z3, one thread | completion |
| :-- | --: | --: | --: | :-- |
| access:1000 | 2.62 ms | 3.54 ms | 13.36 ms | all rounds completed |
| access:1500000 | 1293.81 ms | 297.02 ms | 15005.47 ms | all rounds completed |
| blast-core:1000000 | 98.94 ms | 53.30 ms | 4088.94 ms | all rounds completed |
| blast-closure:500000 | 2572.93 ms | 567.41 ms | 46927.43 ms | all rounds completed |
| blast-closure:1000000 | 6502.65 ms | 1644.74 ms | oom | incomplete |
| blast-core:4000000 | 487.98 ms | 173.19 ms | oom | incomplete |
| blast-core:10000000 | 1376.75 ms | 426.36 ms | not run: oom at 4000000 | incomplete |
| blast-mid:10000000 | 1232.79 ms | 388.34 ms | oom | incomplete |

The kernel’s memory guard terminated Z3 on the million-package closure,
four-million-package core blast radius and ten-million-package framework
blast radius, at approximately 14 GiB resident memory. On the four-million
core case, three samples completed before a later sample was killed; no
stable completion ranking is inferred from that partial cohort. The larger
core case was not run after that failure. No exact-time ratio is claimed
for a memory failure or omitted input. On the completed 500,000-package
closure, median peak resident memory is 394 MiB for serial Ergodis,
405 MiB for parallel Ergodis and 7,722 MiB for Z3.

The original Soufflé, DuckDB and TypeDB comparison remains in its own UI
panels. Two additional panels compare Z3 with the fresh serial and parallel
Ergodis samples; their rankings do not mix cohorts. The table exposes all
measurements and statuses, and the original certificate measurements remain
separately identified.

Reproduction:

```text
scripts/build-z3-datalog.sh <client-directory>
nix develop path:./nix -c cargo build --release -p ergodis-rules --example datalog_process
# Retain that serial executable, then build and retain --features parallel.
python3 scripts/datalog_z3_run.py --suite scaling \
  --ergodis <retained-serial-driver> --ergodis-parallel <retained-parallel-driver> \
  --z3 <client-directory>/z3_datalog --work <work-directory> \
  --raw-jsonl <raw.jsonl> --output <summary.json>
python3 scripts/datalog_z3_page.py <summary.json> wasm/www/datalog-z3-scaling.json
```

#### The queries

- **Blast radius** is the dependency page's query:
  `affected(P) :- vulnerable(P).` and
  `affected(P) :- depends(P, Q), affected(Q).` The facts come from the page's
  generator (`wasm/www/blast-model.js`, `ecosystem(total)`). It builds a
  layered package registry with popularity-skewed dependencies, about three
  per package. The size is the package count. One run marks the most popular
  core library vulnerable. The other marks the most popular framework, a
  package in the middle layer.
- **Transitive dependencies** derives every package's full dependency set
  over the same registry: `reaches(P, Q) :- depends(P, Q).` and
  `reaches(P, R) :- depends(P, Q), reaches(Q, R).` The ladder runs to a
  million packages and 38 million derived pairs.
- **Access audit** is the nested-groups page's four rules. They close group
  membership under nesting and derive `can_access(U, X)` through a group's
  role or a role assigned directly. The facts come from the page's generator
  (`wasm/www/access-model.js`, `organisation(total)`), and the size is the
  account count. The generator fails at two million accounts, so the ladder
  stops at 1.5 million.

#### Results

**TypeDB speed rankings are withdrawn pending an operation-clock refresh.**
The historical TypeDB process measurements below include Python client
startup and imports. Their times and ratios are diagnostic history, not
current solver comparisons. Post-import stage clocks exist in the client,
but the retained raw samples do not preserve the complete operation clocks
needed to reconstruct a corrected cohort. The live charts omit TypeDB timing
points and speed ratios until that refresh; its checked answers and recorded
failures remain visible. Soufflé, DuckDB and Z3 use compiled native programs.

Each time is the geometric mean, in milliseconds, of seven fresh-process runs.
The two 10-million-package blast-radius sizes use five runs, and TypeDB three
at every size. In brackets is the geometric mean of the per-round ratio of
that arm's time to an Ergodis arm's with the same threading: one-thread arms
and the C search against Ergodis on one thread, and multi-threaded arms
against Ergodis on N threads. For the Ergodis N column the bracket is its
time over Ergodis on one thread. A value above 1 means Ergodis was faster.
The number after an engine's name is its thread count: the count that ran
fastest in a probe at a large size. "C search" is the lower-bound program,
not a Datalog engine. "Timed out" means a sample ran past 300 seconds, and
"not run" means the arm failed at a smaller size of the same query.

Blast radius, most popular core library vulnerable:

| packages   | input facts |    output | Ergodis 1 |    Ergodis 8 |       Soufflé 1 |       Soufflé 2 |      DuckDB 1 |      DuckDB 8 |         TypeDB 4 |      C search |
| :--------- | ----------: | --------: | --------: | -----------: | --------------: | --------------: | ------------: | ------------: | ---------------: | ------------: |
| 4,000      |      12,163 |     3,554 |      2.83 | 3.72 (1.32x) |    5.79 (2.04x) |    5.41 (1.45x) |  17.8 (6.29x) |  22.5 (6.03x) |       678 (145x) |  2.22 (0.78x) |
| 64,000     |     194,954 |    54,962 |      7.21 | 11.3 (1.56x) |    60.4 (8.37x) |    62.9 (5.58x) |  41.0 (5.68x) |  48.5 (4.30x) |     5,315 (453x) |  5.83 (0.81x) |
| 250,000    |     762,039 |   187,588 |      30.1 | 31.2 (1.03x) |    334 (11.08x) |    322 (10.34x) |   132 (4.37x) |   154 (4.95x) |    24,841 (801x) |  23.2 (0.77x) |
| 1,000,000  |   3,050,125 |   828,457 |       125 | 67.8 (0.54x) |  1,365 (10.93x) |  1,322 (19.50x) |   442 (3.54x) |   251 (3.70x) | 124,022 (1,698x) |  86.6 (0.69x) |
| 4,000,000  |  12,210,260 | 2,749,730 |       583 |  199 (0.34x) |   5,546 (9.51x) |  5,726 (28.76x) | 2,083 (3.57x) | 1,011 (5.08x) |        timed out |   443 (0.76x) |
| 10,000,000 |  30,525,652 | 7,344,330 |     1,416 |  435 (0.31x) | 15,268 (10.79x) | 15,200 (34.93x) | 5,725 (4.04x) | 2,084 (4.79x) |          not run | 1,011 (0.71x) |

Blast radius, most popular framework vulnerable:

| packages   | input facts |    output | Ergodis 1 |    Ergodis 8 |       Soufflé 1 |       Soufflé 2 |      DuckDB 1 |      DuckDB 8 |         TypeDB 4 |     C search |
| :--------- | ----------: | --------: | --------: | -----------: | --------------: | --------------: | ------------: | ------------: | ---------------: | -----------: |
| 4,000      |      12,163 |     2,202 |      2.66 | 3.74 (1.40x) |    5.52 (2.07x) |    5.32 (1.42x) |  18.9 (7.08x) |  25.7 (6.88x) |       662 (150x) | 2.35 (0.88x) |
| 64,000     |     194,954 |    29,896 |      6.32 | 7.99 (1.27x) |    50.3 (7.97x) |    51.6 (6.46x) |  39.0 (6.18x) |  51.4 (6.43x) |     4,959 (609x) | 5.42 (0.86x) |
| 250,000    |     762,039 |   121,904 |      20.3 | 14.6 (0.72x) |    211 (10.41x) |    214 (14.66x) |  87.0 (4.29x) |  93.2 (6.39x) |  22,533 (1,505x) | 16.9 (0.83x) |
| 1,000,000  |   3,050,125 |   548,660 |      87.8 | 44.8 (0.51x) |  1,012 (11.53x) |  1,011 (22.58x) |   310 (3.53x) |   194 (4.33x) | 109,492 (2,450x) | 73.8 (0.84x) |
| 4,000,000  |  12,210,260 | 1,899,966 |       404 |  158 (0.39x) |  4,670 (11.56x) |  4,673 (29.62x) | 1,596 (3.95x) |   617 (3.91x) |        timed out |  338 (0.84x) |
| 10,000,000 |  30,525,652 | 5,326,975 |     1,217 |  389 (0.32x) | 12,654 (10.40x) | 12,688 (32.65x) | 4,439 (3.65x) | 1,529 (3.93x) |          not run |  910 (0.75x) |

Transitive dependencies of every package:

| packages  | input facts |     output | Ergodis 1 |     Ergodis 8 |      Soufflé 1 |      Soufflé 4 |      DuckDB 1 |      DuckDB 4 |      TypeDB 8 |
| :-------- | ----------: | ---------: | --------: | ------------: | -------------: | -------------: | ------------: | ------------: | ------------: |
| 4,000     |      12,162 |     92,489 |      6.60 |  9.48 (1.44x) |   23.0 (3.49x) |   24.2 (2.56x) |  30.9 (4.69x) |  30.7 (3.23x) |  1,622 (166x) |
| 16,000    |      48,597 |    389,759 |      27.1 |  24.5 (0.90x) |   95.0 (3.51x) |   96.7 (3.95x) |  79.2 (2.92x) |  81.2 (3.32x) |  6,344 (280x) |
| 64,000    |     194,953 |  1,832,685 |       208 |  70.3 (0.34x) |    467 (2.25x) |    465 (6.61x) |   336 (1.62x) |   327 (4.65x) | 30,915 (435x) |
| 250,000   |     762,038 |  8,639,229 |     1,150 |   267 (0.23x) |  2,292 (1.99x) |  2,278 (8.52x) | 1,693 (1.47x) | 1,429 (5.35x) | out of memory |
| 500,000   |   1,524,676 | 15,735,135 |     2,447 |   548 (0.22x) |  4,484 (1.83x) |  4,448 (8.11x) | 3,238 (1.32x) | 2,665 (4.86x) |       not run |
| 1,000,000 |   3,050,124 | 38,399,559 |     6,295 | 1,838 (0.29x) | 11,204 (1.78x) | 11,136 (6.06x) | 7,953 (1.26x) | 6,385 (3.47x) |       not run |

The transitive-dependency rows were measured again with the thread probe
limited to 2, 4 and 8 threads, which caps the Ergodis thread arm at eight
cores; the methodology below gives the details.

Access audit over nested groups. "Ergodis 1, default bound" is the same
one-thread evaluation without the page's row bound, explained below:

| accounts  | input facts |    output | Ergodis 1 |    Ergodis 4 | Ergodis 1, default bound |     Soufflé 1 |     Soufflé 4 |      DuckDB 1 |     DuckDB 4 |        TypeDB 4 |     C search |
| :-------- | ----------: | --------: | --------: | -----------: | -----------------------: | ------------: | ------------: | ------------: | -----------: | --------------: | -----------: |
| 1,000     |       1,420 |     2,383 |      2.90 | 2.99 (1.03x) |             2.24 (0.77x) |  4.34 (1.50x) |  3.55 (1.19x) |  19.4 (6.70x) | 19.1 (6.38x) |      675 (194x) | 2.25 (0.78x) |
| 10,000    |      13,313 |    23,713 |      12.6 | 15.2 (1.21x) |             12.2 (0.97x) |  10.1 (0.80x) |  10.0 (0.66x) |  28.1 (2.23x) | 26.2 (1.72x) |  1,425 (85.48x) | 2.70 (0.21x) |
| 50,000    |      66,094 |   118,564 |      16.0 | 11.7 (0.73x) |             79.3 (4.96x) |  38.3 (2.39x) |  40.2 (3.45x) |  55.3 (3.46x) | 49.1 (4.21x) |    6,660 (519x) | 5.84 (0.37x) |
| 300,000   |     395,969 |   711,377 |       189 | 54.3 (0.29x) |              242 (1.28x) |   223 (1.18x) |   226 (4.17x) |   237 (1.25x) |  173 (3.19x) | 98,249 (1,826x) | 21.7 (0.11x) |
| 1,000,000 |   1,319,610 | 2,371,240 |       747 |  159 (0.21x) |              804 (1.08x) |   771 (1.03x) |   765 (4.81x) |   888 (1.19x) |  527 (3.31x) |       timed out | 70.1 (0.09x) |
| 1,500,000 |   1,979,353 | 3,556,858 |     1,243 |  240 (0.19x) |            1,245 (1.00x) | 1,163 (0.94x) | 1,166 (4.85x) | 1,536 (1.24x) |  872 (3.63x) |         not run |  104 (0.08x) |

Ergodis on N threads against the multi-threaded engines and the C search,
with 95 per cent intervals. Each ratio is the other arm's time over Ergodis
N's, so a value above 1 means Ergodis on N threads was faster; the last
column is Ergodis N's time over Ergodis on one thread:

| query and size                         | DuckDB N / Ergodis N | Soufflé N / Ergodis N | C search / Ergodis N | Ergodis N / Ergodis 1 |
| :------------------------------------- | -------------------: | --------------------: | -------------------: | --------------------: |
| blast radius, core library, 4,000      |    6.03 [4.23, 8.60] |     1.45 [1.20, 1.76] |    0.60 [0.49, 0.72] |     1.32 [1.13, 1.53] |
| blast radius, core library, 64,000     |    4.30 [3.40, 5.43] |     5.58 [4.78, 6.51] |    0.52 [0.44, 0.60] |     1.56 [1.32, 1.86] |
| blast radius, core library, 250,000    |    4.95 [2.69, 9.11] |   10.34 [5.63, 18.99] |    0.75 [0.39, 1.44] |     1.03 [0.67, 1.60] |
| blast radius, core library, 1,000,000  |    3.70 [3.34, 4.10] |  19.50 [17.37, 21.88] |    1.28 [1.10, 1.48] |     0.54 [0.44, 0.66] |
| blast radius, core library, 4,000,000  |    5.08 [3.55, 7.27] |  28.76 [23.69, 34.91] |    2.23 [1.80, 2.76] |     0.34 [0.27, 0.43] |
| blast radius, core library, 10,000,000 |    4.79 [4.19, 5.48] |  34.93 [30.74, 39.69] |    2.32 [2.01, 2.68] |     0.31 [0.28, 0.34] |
| blast radius, framework, 4,000         |    6.88 [4.79, 9.88] |     1.42 [1.10, 1.84] |    0.63 [0.48, 0.83] |     1.40 [1.19, 1.66] |
| blast radius, framework, 64,000        |    6.43 [4.15, 9.95] |     6.46 [4.99, 8.36] |    0.68 [0.56, 0.83] |     1.27 [0.98, 1.63] |
| blast radius, framework, 250,000       |    6.39 [5.50, 7.43] |  14.66 [13.67, 15.71] |    1.16 [1.08, 1.24] |     0.72 [0.67, 0.77] |
| blast radius, framework, 1,000,000     |    4.33 [3.71, 5.06] |  22.58 [20.62, 24.72] |    1.65 [1.50, 1.81] |     0.51 [0.47, 0.55] |
| blast radius, framework, 4,000,000     |    3.91 [3.47, 4.41] |  29.62 [26.92, 32.58] |    2.14 [1.95, 2.35] |     0.39 [0.36, 0.43] |
| blast radius, framework, 10,000,000    |    3.93 [3.54, 4.38] |  32.65 [28.69, 37.14] |    2.34 [2.06, 2.66] |     0.32 [0.28, 0.37] |
| transitive deps, 4,000                 |    3.23 [2.80, 3.74] |     2.56 [2.24, 2.91] |                    – |     1.44 [1.22, 1.69] |
| transitive deps, 16,000                |    3.32 [2.72, 4.04] |     3.95 [3.25, 4.80] |                    – |     0.90 [0.75, 1.09] |
| transitive deps, 64,000                |    4.65 [4.29, 5.05] |     6.61 [6.31, 6.93] |                    – |     0.34 [0.32, 0.36] |
| transitive deps, 250,000               |    5.35 [5.09, 5.62] |     8.52 [8.21, 8.85] |                    – |     0.23 [0.22, 0.24] |
| transitive deps, 500,000               |    4.86 [4.66, 5.07] |     8.11 [7.74, 8.50] |                    – |     0.22 [0.21, 0.23] |
| transitive deps, 1,000,000             |    3.47 [3.08, 3.92] |     6.06 [5.35, 6.86] |                    – |     0.29 [0.26, 0.33] |
| access audit, 1,000                    |    6.38 [5.08, 8.01] |     1.19 [0.95, 1.48] |    0.75 [0.59, 0.96] |     1.03 [0.89, 1.20] |
| access audit, 10,000                   |    1.72 [1.59, 1.87] |     0.66 [0.60, 0.73] |    0.18 [0.16, 0.19] |     1.21 [1.15, 1.26] |
| access audit, 50,000                   |    4.21 [3.77, 4.71] |     3.45 [3.15, 3.78] |    0.50 [0.44, 0.57] |     0.73 [0.68, 0.78] |
| access audit, 300,000                  |    3.19 [3.05, 3.34] |     4.17 [4.05, 4.29] |    0.40 [0.38, 0.42] |     0.29 [0.27, 0.30] |
| access audit, 1,000,000                |    3.31 [3.22, 3.41] |     4.81 [4.69, 4.93] |    0.44 [0.43, 0.45] |     0.21 [0.21, 0.22] |
| access audit, 1,500,000                |    3.63 [3.44, 3.83] |     4.85 [4.65, 5.07] |    0.43 [0.41, 0.46] |     0.19 [0.18, 0.20] |

CPU time, in milliseconds, at the largest size of each query and at a few
smaller ones. Each cell is the median wall time, then the median user and
system CPU time of the process and every thread it ran, summed. N is each
engine's thread count in the tables above. For TypeDB the CPU time adds the
server's to the client's and the loader's:

| query and size                         |     Ergodis 1 |      Ergodis N |       Soufflé N |       DuckDB N |          TypeDB N |
| :------------------------------------- | ------------: | -------------: | --------------: | -------------: | ----------------: |
| blast radius, core library, 64,000     |   7.03 / 6.84 |    11.6 / 34.6 |     62.5 / 61.8 |    43.8 / 64.1 |    5,312 / 11,738 |
| blast radius, core library, 1,000,000  |     117 / 117 |     66.9 / 297 |   1,299 / 1,291 |      249 / 557 | 124,963 / 313,538 |
| blast radius, core library, 10,000,000 | 1,415 / 1,409 |    428 / 2,175 | 15,074 / 15,034 |  2,061 / 7,182 |                 – |
| blast radius, framework, 10,000,000    | 1,198 / 1,194 |    377 / 1,859 | 12,672 / 12,640 |  1,500 / 5,540 |                 – |
| transitive deps, 16,000                |   27.0 / 26.7 |     22.5 / 111 |     95.3 / 94.7 |     79.8 / 143 |     6,329 / 8,333 |
| transitive deps, 250,000               | 1,112 / 1,108 |    266 / 1,827 |   2,285 / 2,279 |  1,410 / 2,432 |     out of memory |
| transitive deps, 1,000,000             | 6,283 / 6,236 | 1,937 / 12,375 | 11,143 / 11,057 | 6,320 / 8,243 |                 – |
| access audit, 10,000                   |   12.4 / 12.1 |    14.6 / 22.8 |     9.79 / 9.60 |    25.5 / 34.1 |     1,430 / 1,778 |
| access audit, 1,500,000                | 1,245 / 1,240 |      236 / 818 |   1,172 / 1,168 |    865 / 1,426 |                 – |

Peak resident set size (RSS) at the largest size of each query, MiB:

| query                             | Ergodis 1 | Ergodis N | Soufflé 1 | Soufflé N | DuckDB 1 | DuckDB N | C search |
| :-------------------------------- | --------: | --------: | --------: | --------: | -------: | -------: | -------: |
| blast radius, core, 10 M packages |       506 |       515 |       356 |       356 |      725 |      810 |      654 |
| blast radius, framework, 10 M     |       506 |       515 |       337 |       337 |      586 |      708 |      654 |
| transitive deps, 1 M packages     |     1,038 |     1,049 |       579 |       578 |    1,516 |    1,516 |        – |
| access audit, 1.5 M accounts      |       383 |       389 |       120 |       120 |      528 |      429 |       75 |

TypeDB at the largest size of each query it finished, with the server's
start, which is not in the timed region, and the timed stages. Times are in
milliseconds; these are historical stage diagnostics, not corrected solver
rankings. Peak memory is the server's, the client's is under 75 MiB:

| query and size                        | server start | schema |    load |  query | write | timed total | server peak RSS |
| :------------------------------------ | -----------: | -----: | ------: | -----: | ----: | ----------: | --------------: |
| blast radius, core library, 1,000,000 |          494 |    190 | 100,228 | 24,272 |   226 |     124,022 |       2,268 MiB |
| blast radius, framework, 1,000,000    |          443 |    197 |  95,217 | 11,835 |   143 |     109,492 |       1,985 MiB |
| transitive deps, 64,000               |          416 |    190 |   4,398 | 25,274 |   638 |      30,915 |       2,795 MiB |
| access audit, 300,000                 |          403 |    207 |  10,900 | 86,818 |   244 |      98,249 |       1,577 MiB |

#### What the results show

- **Against DuckDB.** Ergodis on N threads is faster than DuckDB on its
  fastest thread count at every size of every query: 3.7 to 6.9 times on the
  blast radius against eight DuckDB threads, 3.2 to 5.4 times on the
  transitive dependencies and 1.7 to 6.4 times on the access audit, with
  every interval above 1. On one thread, Ergodis is faster than
  single-threaded DuckDB everywhere, by 1.19 to 7.1 times, and faster than
  eight DuckDB threads on the blast radius at every size. On the access
  audit, four DuckDB threads are faster than one-thread Ergodis from 300,000
  accounts (0.92 of its time) and take 0.70 of it from a million accounts.
  On the transitive dependencies at a million packages, four DuckDB threads
  and one-thread Ergodis are level.
- **Against Soufflé.** On the blast radius and the transitive dependencies
  Ergodis is faster at every size on one thread and on N, and the margin on N
  threads grows to 33 to 35 times on the 10-million-package blast radius,
  because Soufflé's times barely move with threads on these queries. The
  access audit has two losses. At 10,000 accounts, Soufflé takes 0.80 of
  Ergodis's time on one thread and 0.66 [0.60, 0.73] of it on four threads;
  on so few accounts membership is a direct bitmap over every pair of
  entities, which is touched sparsely (about 15,000 page faults against 660
  for Soufflé). At 1.5 million accounts, one-thread Soufflé takes 0.94 [0.92,
  0.96] of one-thread Ergodis's time. On four threads Ergodis is 3.4 to 4.9
  times faster than Soufflé from 50,000 accounts up.
- **Threads cost time on small inputs.** Ergodis on N threads is slower than
  on one thread at the smallest sizes: 1.3 to 1.6 times on the blast radius
  up to 64,000 packages, 1.4 times on the transitive dependencies at 4,000
  packages and 1.2 times on the access audit at 10,000 accounts. Starting
  the worker pool and the workers' bounded wait for the next phase cost more
  than the work they share. From a million packages or 300,000 accounts the
  N-thread run takes 0.19 to 0.54 of the one-thread time.
- **CPU time.** Once the input is large enough for threads to help, Ergodis
  on N threads spends 3 to 10 times its wall time in CPU time: an idle worker watches for the next phase for up to 3 ms before
  it blocks, and a watching worker counts as busy. At the largest sizes it
  still uses less CPU time than DuckDB on the blast radius (2,175 against
  7,182 ms) and the access audit (818 against 1,426 ms). On the transitive
  dependencies at a million packages it uses more: 12.4 s on eight cores
  against 8.2 s for DuckDB and 11.1 s for Soufflé, each on four, which is a
  loss in CPU time while it is 3.5 and 6.1 times faster in wall time. Up to
  500,000 packages it uses less CPU time than DuckDB on four threads (1,827
  against 2,432 ms at 250,000), and less than Soufflé from 64,000 to
  500,000 packages.
  At 16,000 packages it spends 111 ms of CPU for a 22.5 ms run that one
  thread finishes in 26.7 ms of CPU.
- **Against the hand-written search.** The C graph search, written for one
  query, is faster than one-thread Ergodis at every size: 0.69 to 0.88 of its
  time on the blast radius and 0.08 to 0.78 on the access audit. On N
  threads, Ergodis overtakes it on the blast radius from 250,000 packages
  for the framework and a million for the core library; at 10 million
  packages, eight threads take about 0.43 of the search's time. On the access audit the search remains
  faster than Ergodis on four threads at every size, taking 0.18 to 0.75 of
  its time. It reads the same text, but it does no rule evaluation, keeps no
  derivation record and admits no source.
- **Against TypeDB.** TypeDB 3.13.6 returns the same tuples as every other
  arm wherever it finished. Its speed ranking is withdrawn because the
  historical client process clock includes Python startup. The recorded
  stage diagnostics put most blast-radius time in the bulk load: at a
  million packages, loading a million entities and three million relations
  takes 95 to 100 s, and the recursive query 12 to 24 s. On the access audit
  and the transitive dependencies most of its time is the query. It
  exceeded the 300-second bound at 4 million packages on the blast radius
  and at a million accounts on the access audit. On the transitive
  dependencies at 250,000 packages, whose answer is 8.6 million pairs, the
  kernel's out-of-memory killer stopped its server at 10.4 GiB resident
  during the query; the host had about 9 GiB available. The larger sizes of
  those queries were not run.
- **Memory.** At the largest size of each query, Ergodis on N threads holds
  0.64 to 0.91 of DuckDB's peak RSS on DuckDB's fastest thread count (515
  against 810 MiB on the 10-million-package blast radius, 1,049 against
  1,516 MiB on a million packages' transitive dependencies, and 389 against
  429 MiB on 1.5 million accounts). It holds 1.4 to 1.8 times Soufflé's peak
  on the blast radius and the transitive dependencies and 3.2 times on the
  access audit, and five times the C search's on the access audit. The
  thread arm adds 6 to 17 MiB to the one-thread peak. TypeDB's server held
  1.6 to 2.8 GiB at the largest sizes it finished.
- **Where Ergodis's time goes.** On the 10-million-package blast radius on
  eight threads, the driver spends 49 ms reading the text fact files, 195 ms
  admitting and preparing the source, 134 ms evaluating and 10 ms writing.
  On the transitive dependencies at a million packages on eight threads,
  evaluation is 1.73 s of the driver's 1.87 s.

**The row bound.** The pages give the evaluator a row bound for each derived
relation: the package count, or a bound the access generator computes from
the group nesting. The Ergodis arms get the same bound, passed as the
driver's last argument. Computing it is part of fact generation and is
outside the timed region. Without a bound, the plan reserves the default
capacity of 2^24 rows. On the access audit it then hashes membership over a
table sized for that capacity, touching about thirteen times as many pages
at 50,000 accounts (69,000 minor faults against 5,200) and taking 79 ms
instead of 16 ms. The transitive dependencies have no page and no bound of
their own: up to 500,000 packages they run at the default capacity, and at
a million packages, whose 38 million derived pairs exceed it, the Ergodis
arms pass a bound of 2^26 rows. Soufflé, DuckDB and TypeDB need no such
bound.

#### Certificates at scale

These checker timings are historical and predate the December checker decode
and storage changes.

Ergodis's `check` mode runs in separate fresh processes, three per size, on
one thread. It evaluates, builds the derivation certificate, and has the
independent checker in `ergodis-verify` re-admit the prepared source and
check every derivation and the closed world. The checker accepted the
certificate at every size of every query, including the million-package
transitive dependencies. No other engine here produces a checkable
certificate, so this column has no counterpart.

| query and size                  | derivations | Ergodis run | certificate build | independent check | checking peak RSS |
| :------------------------------ | ----------: | ----------: | ----------------: | ----------------: | ----------------: |
| blast radius, 250 k packages    |     187,588 |     30.1 ms |           4.82 ms |           58.7 ms |            67 MiB |
| blast radius, 1 M packages      |     828,457 |      125 ms |           29.8 ms |            261 ms |           260 MiB |
| blast radius, 10 M packages     |   7,344,330 |    1,416 ms |            605 ms |          2,818 ms |         2,464 MiB |
| transitive deps, 64 k packages  |   1,832,685 |      208 ms |           28.6 ms |            546 ms |           242 MiB |
| transitive deps, 250 k packages |   8,639,229 |    1,150 ms |            120 ms |          5,072 ms |           753 MiB |
| transitive deps, 1 M packages   |  38,399,559 |    6,295 ms |            558 ms |         34,685 ms |         3,297 MiB |
| access audit, 50 k accounts     |     340,346 |     16.0 ms |           4.97 ms |           35.8 ms |            35 MiB |
| access audit, 1.5 M accounts    |  10,210,800 |    1,243 ms |            140 ms |          1,337 ms |           970 MiB |

The "Ergodis run" column is the one-thread arm. On the blast radius and the
access audit, checking costs one to two times the one-thread evaluating
process and four to seven times the N-thread one at the largest sizes. On
the transitive dependencies it costs three to five and a half times the
one-thread run, because the closed-world check repeats the join over every
derived pair. The checking process holds two and a half to five times the
evaluating process's memory. Every
size in the evidence file has its certificate row.

#### Methodology

The facts for each size are written once by `scripts/datalog_scaling_facts.mjs`.
It imports the pages' generators, so the instances are the ones the pages
run at the same size. Each sample is a fresh process under `choom -n 1000`.
Within a round the arms run in an order rotated by the round number. Before
every sample each fact file is mapped and every page of it touched, so every
arm reads its input from the page cache; the file system here is compressed,
and a file that has not been mapped can otherwise be decompressed again on
each read. The timed region covers process startup, reading the
tab-separated fact files, evaluation, writing the complete output relation as
tab-separated text, and exit. A monotonic clock in the parent measures it.
GNU time wrapped around the engine records peak RSS, and `wait4` gives the
user and system CPU time of the engine and its children.

Single-threaded arms are pinned to one full-size core. An arm with N threads
gets the first N cores, one logical CPU per physical core, full-size cores
first. The host has four full-size and eight compact cores, and SMT siblings
are not used. The thread probe ran each of 2, 4, 8 and 12 threads three
times for Ergodis, Soufflé and DuckDB on the 4-million-package blast radius,
the million-account audit and the 250,000-package transitive dependencies,
and for TypeDB on the 64,000-package blast radius, the 50,000-account audit
and the 16,000-package transitive dependencies. Each engine runs at the count
with the lowest median for that query family. Soufflé's times barely move
with threads on these queries, so its chosen count is within noise of the
others.

The transitive-dependency rows were measured again with the probe limited
to 2, 4 and 8 threads, so that the Ergodis thread arm uses at most eight
cores. The first probe had chosen twelve threads for Ergodis on this query
(211 ms against 259 ms on eight at 250,000 packages). The new probe chose
eight threads for Ergodis and, as before, four for Soufflé and DuckDB,
whose slowest count in the first probe was twelve. For TypeDB it chose
eight threads instead of four; its medians on four and eight threads at
16,000 packages differ by under 1 per cent (6.20 and 6.17 s).

- Ergodis: `crates/rules/examples/datalog_process.rs`, release build. The
  one-thread arm is built without features; the N-thread arm is built with
  `--features parallel` and run with `--threads N`, which reads the fact
  files, prepares the plan, evaluates it and writes the output on N threads.
  Both read each fact file into one integer array per relation and admit the
  program as a prepared source.
- Soufflé 2.5, compiled once per program with `souffle -o` and run with
  `-j 1` or `-j N`.
- DuckDB 1.5.2 command-line shell, in memory. It loads the facts with
  `read_csv` into tables and runs the recursive query as a recursive common
  table expression with `UNION`, which keeps only new rows each iteration.
  The queries are in `benches/datalog-scaling/*.sql`. `USING KEY` does not
  apply, because no row is updated in place.
- TypeDB Community Edition 3.13.6, the `typedb-all-linux-x86_64` release
  archive, checked against its published SHA-256 (TypeDB is not in nixpkgs).
  Each query is a recursive TypeQL stream function over `node` entities keyed
  by their integer id, with one TypeDB relation per input relation
  (`benches/datalog-scaling/*.tql`). Each sample starts a fresh server on an
  empty data directory, pinned to N cores, and waits until it answers its
  health check; that start is reported separately and is not timed. The
  timed client, `scripts/datalog_typedb_client.py`, then creates the database
  and schema, bulk-loads the facts with TypeDB's own loader (first one entity
  per id, then each relation, 250 rows per batch and four batches in flight,
  the fastest setting in a small sweep at 64,000 packages), runs the query
  over the server's HTTP interface with no answer-count limit, and writes
  the rows as tab-separated text. The loader reads comma-separated files, so
  the comma-separated copies and the id list are written once per instance,
  outside the timed region. TypeDB's CPU time and peak memory add the
  server's to the client's. It runs three rounds, each sample is bounded at
  300 seconds, and after a sample fails it is not run at the larger sizes of
  that query.
- C search: `benches/datalog-scaling/lower_bound.c`, gcc 15.2.0,
  `-O3 -march=native`.

Soufflé, DuckDB, GNU time, gcc and the C++ runtime the TypeDB binaries load
come from the nixpkgs revision the repository flake locks.

Before any ratio was read, each arm's first output was reduced to its sorted
distinct lines and hashed, and every digest had to equal Ergodis's. A later
output with different bytes was checked the same way, since a multi-threaded
writer may reorder rows. Every arm passed at every size it finished.

Each run was taken from a clean committed revision. The blast-radius and
access-audit rows come from one revision, the transitive-dependency rows
from a later one, and the evidence file records each row's revision.
Between the two, the only change to native code keeps the evaluator's
derivation segments in one log per workspace instead of one table per
relation. An interleaved comparison of the two evaluators on these
instances gave instruction ratios of 0.997 to 0.998 and time ratios whose
95 per cent intervals included 1, with identical outputs and certificates,
so the rows are comparable.

The host was shared with another session's builds during part of the first
run. The one-minute load average was 1.1 to 2.3 during the access rows and
1.7 to 8.7 during the blast-radius rows, which is why the core-library rows
at 250,000 to 4 million packages have wider intervals. During the
transitive-dependency rerun it was 1.5 to 6.8; another session's headless
browser used about a third of a core throughout, and another session's
compile overlapped the last certificate check. Eight-thread Ergodis at a
million packages ranged from 1.48 to 2.10 s, and its slowest samples ran at
load averages of 1.6 to 1.7, so that spread is not explained by the load.
Load averages include the benchmark's own threads.

Results, per-sample transcripts with CPU times, input digests, binary
hashes, versions and the thread probe are in `evidence/datalog-scaling.json`
and `evidence/datalog-scaling.raw.jsonl`. The pages read a small derived
summary, `wasm/www/datalog-scaling.json`. Replay everything with:

```text
scripts/datalog-scaling.sh
```

That script does not forward the run script's `--probe-threads` option. To
replay the transitive-dependency rows, call `scripts/datalog_scaling_run.py`
with the same arguments that script passes, plus `--probe-threads 2,4,8
--probe blast-closure:250000 --typedb-probe blast-closure:16000 --ladder
blast-closure:4000,16000,64000,250000,500000,1000000`.

#### What this does not establish

It covers three positive Boolean queries on generated inputs, on one x86-64
Linux host. It does not rank the engines in general. DuckDB is a SQL
database, so its time includes building tables and planning SQL. Its
recursive query also handles far more than Datalog. TypeDB is a database
server with transactions and a typed schema; its time includes loading the
facts through its loader and returning the answer over HTTP, and a tuned
setup, such as a different schema, larger loader batches on another host or
its gRPC driver, was not tried. A tuned DuckDB setup, such as persistent
tables or a different query form, was not tried either. The thread probe
picks a count from a few samples per engine and query family, not a full
scaling curve. On the transitive dependencies Ergodis was limited to eight
threads, four full-size and four compact cores, while its first probe had
found twelve faster there. The C search shows what a
program written for one query costs. It does not show what a Datalog engine
could reach. The text reading and admission that Ergodis performs in every
run is driver cost that a caller holding integer columns does not pay; this
comparison does not measure that case.

## Official MATA-corpus minimization

The external-validity benchmark uses all 169 entries in MATA's exact TACAS'24
`bench-single-presburger-explicit-complement.input` list.  Pinned MATA first
determinizes and trims each official Presburger NFA.  MATA Hopcroft and
ergodis then minimize the identical serialized DFA; parsing and the common
preparation are outside both timed regions.  Ergodis uses `SplitTranscript`,
so its time includes quotient construction, compact evidence emission, and
independent replay.

Across fifteen alternating process rounds per instance, ergodis wins 158/169
and every DFA with at least 13 states.  The suite geometric-mean speedup is
2.699x with instance-level log `t=26.20`; the median instance speedup is
2.809x.  This establishes the classical deterministic boundary case on
official application-derived inputs.  It is not an end-to-end comparison of
the original complement operation or MATA's NFA algorithms.

Reproduce with:

```text
scripts/mata-official-ab.sh MATA_ROOT NFA_BENCH_ROOT MATA_COMPARISON_ROOT
```

The script checks all three pinned revisions, keeps derived DFAs and builds in
the cache, and validates `evidence/mata-official-ab.json`, which records the
full scope, hashes, state-stratified results, and limitations.

## A structured CNF instance, and the suite it was selected from

`vlsat2_544_8738.cnf` from the VLSAT2 collection is a 544-variable, 8,738-clause
unsatisfiable instance. Read as a graph-colouring question it is a complete
multipartite graph on 34 vertices in 17 parts of two, asked for 16 colours, and
for that shape the chromatic number equals the number of parts, so the answer
follows from the structure without search. Over fifteen rounds in September 2026, before the DIMACS scanner was
rewritten in late November, recognition plus
certificate construction took a median of 1.28 ms, timed across two streaming
DIMACS passes; Kissat, timed end to end including process launch, does not
finish within the 120-second limit. Instance, solver and input hashes are in
`evidence/vlsat2-structured-sample.json`.

Read this for exactly what it is: one instance whose structure a theorem
settles, where recognizing the structure is the entire result. It is not a
solver comparison, it says nothing about instances without that structure, and
the two timed regions are deliberately different — one measures recognition, the
other an end-to-end solver run.

`evidence/satcomp24-commercial-suite.json` records the instance selection that
frames further work of this kind: the official SAT Competition 2024 metadata URL
with its hash, one target family (hardware miter) with five adjacent families,
control families chosen to be unlike it, and the resulting 80 instances with
their benchmark hashes. It is a manifest, not a result — no campaign
accompanies it — and it is published so the selection can be audited before any
numbers exist.

## Exact CSS distance on published quantum LDPC codes

These runs use the CSS distance tool (now `ergodis css-distance`) on codes
taken from the literature rather than constructed here, so the numbers can be
compared against what their sources report. Each run is an exhaustive connected-support search up to a
stated weight, and returns one of two things: a minimum-weight logical operator
with a replayable support, or the absence of any logical operator at or below
the bound. Nothing here is a formal proof artifact; each row is a search whose
input, bound, and result are recorded, and whose witness can be replayed
independently.

X and Z sectors are searched separately, so a row constrains the sector it
names. The pair together constrains the code.

| Instance | Sector | Bound | Result | Evidence |
| :--- | :--- | ---: | :--- | :--- |
| BB `[[360,12,?]]`, from the QDistSAT suite | Hx/Gz | 20 | no logical operator at or below 20 | `evidence/qdist-bb360-hx-gz-w20.jsonl` |
| BB `[[360,12,?]]` | Hx/Gz | 24 | minimum weight 24, witness recorded | `evidence/qdist-bb360-hx-gz-w24.jsonl` |
| BB `[[360,12,?]]` | Hz/Gx | 20 | no logical operator at or below 20 | `evidence/qdist-bb360-hz-gx-w20.jsonl` |
| BB `[[360,12,?]]` | Hz/Gx | 24 | minimum weight 24, witness recorded | `evidence/qdist-bb360-hz-gx-w24.jsonl` |
| BB `[[756,16,?]]` | Hx/Gz | 20, 22 | no logical operator at or below 22 | `evidence/bb756-hx-gz-w20.jsonl`, `evidence/bb756-hx-gz-w22.jsonl` |
| BB `[[784,24,24]]` | Hx/Gz | 24 | minimum weight 24, witness recorded | `evidence/bb784-hx-gz-w24.jsonl` |
| SCE lifted product over `Dic_11`, `[[1496,194,?]]` | X | 14, 18 | no logical operator at or below 18 | `evidence/sce-r2elite01-x-w14.jsonl`, `evidence/sce-r2elite01-x-w18.jsonl` |
| SCE lifted product over `Dic_11` | Z | 14, 18 | no logical operator at or below 18 | `evidence/sce-r2elite01-z-w14.jsonl`, `evidence/sce-r2elite01-z-w18.jsonl` |
| SCE lifted product over `Dic_11` | Z | — | a supplied weight-20 operator verified | `evidence/sce-r2elite01-z-w20-witness.jsonl` |
| SCE lifted product over `D_22`, `[[1496,198,?]]` | X | 16 | no logical operator at or below 16 | `evidence/sce-r2elite02-x-w16.jsonl` |
| SCE lifted product over `D_22` | Z | 16 | minimum weight 16, witness recorded | `evidence/sce-r2elite02-z-w16.jsonl` |

Both SCE codes were published with an upper bound obtained from QDistRnd, a
randomized estimator: 20 for the `Dic_11` code and 16 for the `D_22` code. The
searches above are exhaustive to their stated bounds, so they turn each
estimate into an exact statement about the searched range. For the `Dic_11`
code the two results bracket the Z-sector distance to 19 or 20, with 20
attained; the weight-19 case is not settled by these runs. For the `D_22` code
the Z sector attains the reported 16 and the X sector has nothing at or below
it.

The `[[360,12,?]]` instance is the one whose distance its suite leaves open.
The two sectors agree: nothing at or below 20, and a weight-24 operator found
by exhaustive search to 24.

Replay any row from its recorded input, with the feature-complete build the
evidence runs used:

```sh
cargo build --release --features large-css,parallel --bin ergodis
python3 python/generate_sce_lp_native.py --candidate r2elite01 --direction z \
    --maximum-weight 18 --out sce-r2elite01-z-w18-input.json
target/release/ergodis css-distance --input sce-r2elite01-z-w18-input.json \
    --maximum-weight 18 --threads 16 --evidence replay.jsonl
```

`python/import_qdist_native.py` builds the same inputs from a QDistSAT
distribution's matrices, `python/run_qdist_native_suite.py` runs the whole
27-instance suite under an explicit output root, and
`python/check_qdist_bb_pair.py` re-checks a paired result and the X/Z
isomorphism independently of the search that produced it. Long exhaustions can
be split with `--shard-index`/`--shard-count`, as described in `README.md`.
The source hashes of the build those suite runs used are in
`evidence/qdist-bb360.sha256`.

### The gross code, and a commercial MILP on the same problem

The `[[144,12,12]]` bivariate-bicycle code has a published distance, which
makes it the instance where the search can be checked against a known answer
rather than extending one. It returns 12 with a replayable witness, and the
same code is also where a commercial mixed-integer solver can be run to
completion on the identical problem, so the two are directly comparable.

Two search modes are recorded, eleven runs each at one, two, four and eight
threads:

| mode              | bound | result                                            | median search, 1 thread | 8 threads |
| :---------------- | ----: | :------------------------------------------------ | ----------------------: | --------: |
| certify incumbent |    12 | distance 12, witness recorded, exhaustive to 10   |                0.1575 s |  0.0390 s |
| bounded search    |    24 | minimum weight 12 over the whole searched range   |                1.0722 s |  0.2429 s |

The certify rows are `evidence/certify-scale-v3-t1.jsonl`,
`evidence/certify-scale-v3-t2.jsonl`, `evidence/certify-scale-v3-t4.jsonl` and
`evidence/certify-scale-v3-t8.jsonl`; the bounded-search rows are
`evidence/direct24-scale-v3-t1.jsonl`,
`evidence/direct24-scale-v3-t2.jsonl`,
`evidence/direct24-scale-v3-t4.jsonl` and
`evidence/direct24-scale-v3-t8.jsonl`.

Eight threads give 4.0x on the certify mode and 4.4x on the bounded search.
Earlier records of the same result under previous evidence schemas are retained
rather than replaced: `evidence/native-distance.jsonl` is the first, and
`evidence/native-cached-distance.jsonl` and
`evidence/native-parallel-distance.jsonl` are the cached-preparation and
two-thread runs that preceded the thread sweep. The symmetry structure the
searches exploit — the orbits of the optimal supports under the code's
72-element automorphism group — is recorded in
`evidence/optimal-support-orbits.json`.

Gurobi 13.0.2 was run on the same code with a zero MIP gap and a 300-second
limit per solve, one seed, and proved optimality in every configuration below.
The weight it proves is 12, agreeing with the search.

| MILP formulation                     | threads | solves |   nodes | total wall | evidence                                              |
| :----------------------------------- | ------: | -----: | ------: | ---------: | :---------------------------------------------------- |
| global                               |       1 |      1 | 475,730 |    25.80 s | `evidence/gurobi-13.0.2-global-seed1.jsonl`           |
| per logical observation              |       1 |     12 | 548,921 |   114.62 s | `evidence/gurobi-13.0.2-per-logical-seed1.jsonl`      |
| symmetry broken                      |       1 |      2 |  26,930 |     3.81 s | `evidence/gurobi-13.0.2-symbreak-seed1.jsonl`         |
| symmetry broken                      |       2 |      2 |  28,508 |     1.88 s | `evidence/gurobi-13.0.2-symbreak-threads2-seed1.jsonl` |
| symmetry broken, binary-slack parity |       1 |      2 |  26,930 |     3.78 s | `evidence/parity-binary-slack-symbreak.jsonl`         |
| symmetry broken, cascaded parity     |       1 |      2 |   5,571 |    13.14 s | `evidence/parity-cascaded-symbreak.jsonl`             |
| symmetry broken, root-cut parity     |       1 |      2 |  42,322 |    15.21 s | `evidence/parity-root-cuts-symbreak.jsonl`            |

The three parity encodings are the GF(2) parity constraint written three ways;
the cascaded encoding explores the fewest nodes and still takes longer, which
is the cost of the extra variables it introduces.

Read the comparison narrowly. Single-threaded, the bounded search to weight 24
has a median of 1.07 s against the fastest single-threaded MILP at 3.78 s of
total wall, so the search is the faster route to a proved minimum here by
roughly three and a half times, but the two are not measuring the same thing:
the MILP minimizes with no weight cap, the search is capped at 24, the MILP
figure is a total over its solves rather than a median of repeats, and thread
counts are matched only at one and two. What the MILP runs establish
unambiguously is that the answer is not an artifact of the search: an
independent commercial solver on an independent formulation proves the same
weight. The Gurobi evidence cannot be regenerated here — the local licence
rejects these formulations — so it is a retained record rather than a
replayable row.

## Bounded performance evidence

`python/run_benchmarks.py` runs fixed-affinity, rotated interleaved release comparisons
and records raw samples in `evidence/benchmarks.json`. On its one deterministic
workload per kernel, the seven-round medians are:

- weighted scheduling: 8.869 s Python versus 46.2 ms Rust flat, with identical
  35,334 transitions, a 1,907-state peak, and the same witness (`192x` here);
- ternary orbit search: 84.3 ms Python versus 1.064 ms Rust coordinatewise,
  with identical 16,645 visited states and the same infeasibility witness
  (`79x` here).

These are whole-solve, single-workload comparisons, not general speedups.
Python peak RSS was about 30 MiB; Rust was about 2.3--2.5 MiB, including
process overhead.

Two 11-round Rust-only A/B tests are instructive. Mixed-radix capacity keys
changed neither work nor frontier size and produced a paired median `1.005x`;
that is a wash, so the flat-load engine remains the default. Exact correlated
suffix residues reduced orbit DFS states from 16,645 to one, but took 4.28
times as long overall and raised peak RSS from 2.4 to 7.6 MiB because closure
construction dominated. It remains a bounded experimental backend for testing
an adaptive planner, not an accepted optimization.

The exact meet-in-the-middle orbit backend changes that conclusion on this
instance. In the 11-round competitor interleave recorded as
`orbit_competitors`, its 26.1 us median is `40.4x` faster than coordinate DFS,
`172.7x` faster than correlated closure, and `3,229x` faster than Python. Its
two half enumerations examine 486 assignments and retain 243 right states.
Bounded preallocation was measured in a separate 21-round tuning interleave of
1,000 solves per sample, recorded as `orbit_meet_preallocation`: 21.4 us with
every table reserved against 25.9 us unreserved, a `1.208x` improvement. The
two meet medians come from different runs and repetition counts; the
cross-backend ratios above use the competitor run.

Not every traversal change won. An early saved-binary A/B of an explicit-stack
traversal for the coordinate search, recorded as `orbit_iterative_ab` (21
rotated rounds, identical work and checksums), lost: `0.892x` on an
8,192-family grid and `0.995x` on the fixed coordinate fixture, with higher
peak RSS in both. The production traversal that replaced recursion was
reworked before adoption so that the current frame stays in a local record
and the presized array stores parents only.

A separate exact-feasibility scaling sweep holds four choices per family and
six ternary syndrome coordinates while increasing the number of orbit
families. CP-SAT receives one-hot family choices and the same exact ternary
syndrome equations. The packed coordinate engine is the appropriate ergodis
backend in this regime; building correlated suffix closure would waste both
time and memory.

| families | ergodis time | ergodis RSS | CP-SAT time | CP-SAT RSS | speedup |
| -------: | -----------: | ----------: | ----------: | ---------: | ------: |
|       80 |        50 us |     2.3 MiB |   30.024 ms |   77.4 MiB |    599x |
|      320 |       142 us |     2.4 MiB |  168.641 ms |   84.1 MiB |  1,184x |
|    1,280 |       647 us |     3.0 MiB |      1.11 s |  104.4 MiB |  1,712x |
|    8,192 |     2,792 us |     6.9 MiB |     20.32 s |  247.1 MiB |  7,279x |

The first two rows use 21 rotated rounds, the 1,280-family row seven, and the
seconds-scale 8,192-family row three. Every run returns the same feasibility
verdict; raw samples and artifact hashes are recorded separately from the
older Python-oracle comparison.
For unequal family sizes, the production split minimizes the exact sum of the
two contiguous half-assignment products, breaking ties toward the smaller
right table. On the skew `[2,2,2,2,2,2,64]` fixture this changes 520 examined
half assignments and 511 retained right states to 128 and 64, for a measured
`2.215x` improvement while preserving the first witness.

For scheduling, a mixed-radix dominance lattice replaces the quadratic Pareto
scan by a multidimensional prefix maximum. Direct addressing, guarded packed
capacity arithmetic, and once-dispatched `u64`/`u128` kernels remove hashing
and per-coordinate feasibility scans; each non-antichain frontier selects the
lattice transform only when its margin-adjusted `P H` estimate is no larger
than the quadratic `S^2 H` estimate.

A further exact certificate applies when every compiled option has the same
positive total load `m`: every frontier state has total load `m` times its
repair count, so two distinct states cannot dominate one another. Pareto
pruning is then skipped. In the narrow dense kernel, packed loads, the witness
ID, and the mixed-radix key form one 16-byte state. Coordinate loads are never
materialized, copied, or compacted. Equal-load incumbents cannot improve, so a
one-bit membership lattice replaces the `u32` incumbent table. Canonical final
witness selection uses an exact mixed-radix `u64` code when the certified
repair-depth bound fits; otherwise it compares persistent parent chains
iteratively with no allocation. The code, 24-bit parent, 8-bit depth, and
option ID occupy one 16-byte witness node. Compiled metadata selects sparse or dense generation once, with separate
occupancy models for this fused kernel and the general dominance kernels.

In the fresh 21-round fixed-affinity interleave, the balanced dense backend takes
144.0 us versus 1.170 ms for antichain-aware sparse Rust and 2.246 ms for a
reused-model OR-Tools 9.14 CP-SAT solve (`15.60x`). On the
small-state/high-demand case it takes 26.4 us versus 11.082 ms for CP-SAT
(`420.2x`). Relative to the immediately preceding certified implementation,
the fused state, bit membership, append-only loads, persistent index, and
allocation-free witness selection are representation changes; transition
counts and exact outputs are unchanged.

The seeded phase grid contains 26 profiles: thirteen `(H,c,D)` shapes at two
seeds, with equal four-option families, `P` from 81 through 1,048,576, and ten
solves per sample. The fused-kernel cost model selects correctly in all 26,
with maximum
measured dispatch regret `1.115x`. Rust beats reused-model single-worker CP-SAT
in all 26, with median `48.10x` and minimum `5.10x` speedup. This closes the two
previous large-lattice losses on the bounded grid, not universally.

A separate 11-round rotated comparison gives CP-SAT the same safe structural
preprocessing: capacity feasibility, option deduplication and Pareto
canonicalization, the exact positive-grading repair bound, one deterministic
worker, a reused model, and a reusable solver object.  On the new large-box
shell fixture Rust takes 73.4 us versus 185.3 us for this strengthened CP-SAT
control (`2.526x`); CP-SAT has zero branches and conflicts, so this is a
representation/dispatch comparison rather than a search-tree win.  The same
protocol gives Rust wins of `336.514x`, `560.936x`, and `18.074x` on the
balanced, small-state, and large-nonuniform profiles respectively.  These are
bounded warm-solve results, not universal claims about CP-SAT.

An end-to-end scaling sweep then increases one input axis at a time. The demand
sweep holds four options per demand; the option sweep holds 80 demands. Raw
CP-SAT receives all generated options, while the structured control receives
the same safe Pareto canonicalization and grading bound as ergodis. All
three backends return the same optimum.

| demands | ergodis time | ergodis RSS | raw CP-SAT |   raw RSS | structured CP-SAT | structured RSS | speedup: raw / structured |
| ------: | -----------: | ----------: | ---------: | --------: | ----------------: | -------------: | ------------------------: |
|      80 |        49 us |     2.3 MiB |   6.693 ms |  74.9 MiB |          6.768 ms |       74.7 MiB |               135x / 137x |
|     320 |       109 us |     2.4 MiB |  27.803 ms |  78.2 MiB |         27.695 ms |       77.7 MiB |               255x / 254x |
|   1,280 |       377 us |     2.7 MiB | 210.064 ms |  97.2 MiB |        208.984 ms |       95.5 MiB |               557x / 555x |
|   8,192 |     2,205 us |     4.8 MiB |     1.37 s | 199.9 MiB |            1.34 s |      188.1 MiB |               622x / 607x |

| options per demand | ergodis time | ergodis RSS | raw CP-SAT |   raw RSS | structured CP-SAT | structured RSS | speedup: raw / structured |
| -----------------: | -----------: | ----------: | ---------: | --------: | ----------------: | -------------: | ------------------------: |
|                 64 |       351 us |     2.6 MiB |  71.672 ms |  84.9 MiB |         17.168 ms |       77.4 MiB |                204x / 49x |
|              1,024 |     3,964 us |     6.7 MiB |     1.58 s | 386.2 MiB |         70.355 ms |       89.8 MiB |                398x / 18x |

The small and medium rows use 21 rotated rounds; the two seconds-scale rows
use seven. This sweep shows two different advantages: the dense certified
kernel scales gently with demand count, while option canonicalization prevents
a thousand alternatives per demand from reaching the residual optimizer.

The represented-tower path has a separate 21-round, fixed-affinity end-to-end
comparison. Direct CP-SAT receives binary coefficient variables, the exact
row-support objective, and GF(4) parity constraints. The stronger-preprocessing
control receives the same independently generated labelled cost tables as
ergodis, then uses one-hot leaf choices and the same parity constraints.
Every solver proves the same optimum; ergodis additionally expands its
canonical coefficient witness tree.

| depth / fanout | leaves | ergodis time | direct CP-SAT | labelled CP-SAT | speedup: direct / labelled |
| :------------- | -----: | -----------: | ------------: | --------------: | -------------------------: |
| 2 / 2          |      4 |        94 us |      2.983 ms |        4.901 ms |                  32x / 52x |
| 3 / 3          |     27 |       175 us |     11.578 ms |       27.461 ms |                 66x / 156x |
| 4 / 3          |     81 |       177 us |     43.054 ms |      112.447 ms |                243x / 635x |
| 5 / 4          |  1,024 |       316 us |        8.17 s |          1.58 s |           25,889x / 5,013x |
| 6 / 4          |  4,096 |     4.559 ms |        >400 s |       not rerun |              >87,743x / -- |

| depth / fanout | ergodis RSS | direct RSS | labelled RSS |
| :------------- | ----------: | ---------: | -----------: |
| 2 / 2          |     2.3 MiB |   74.6 MiB |     75.2 MiB |
| 3 / 3          |     2.3 MiB |   75.8 MiB |     77.3 MiB |
| 4 / 3          |     2.4 MiB |   78.8 MiB |     82.3 MiB |
| 5 / 4          |     2.4 MiB |  126.5 MiB |    158.1 MiB |
| 6 / 4          |     2.2 MiB |          -- |           -- |

These are bounded single-worker results for the identity-block GF(4) tower
family, not a general claim about CP-SAT. The first four rows retain the
historical amortized protocol. The corrected 4,096-leaf row uses three
fresh-process paired rounds; every direct CP-SAT run exceeded 400 seconds, so
`>87,743x` is a lower bound. The labelled-table model has not been rerun under
the corrected protocol. Its raw samples and artifact hashes are in
`evidence/application-long-cold.json`; the adjacent runner and checker
record the exact replay interface.

A benchmark taken directly from the paper uses Jin and Fu's published GF(4) cyclic
`[43,36,5]` outer code and binary `[3,2,2]` inner code, which produce their
binary `[129,72,10;2]` locally repairable code
([Example 5.7](https://arxiv.org/abs/2605.04618)). The harness constructs the
outer dual basis independently from the stated generator polynomial and
optimizes over all `4^7 - 1 = 16,383` nonzero outer functionals. ergodis
computes `M_1=2`, zero-functional cost `5`, best nonzero-functional cost `26`,
and hence `Gamma=5`, so the maximum confined radius is `4`. These recovery
quantities are new analysis of the published code, not claims made by Jin and
Fu.

| backend         | exact time | peak RSS | relative time |
| :-------------- | ---------: | -------: | ------------: |
| ergodis         |  20.938 ms |  2.2 MiB |            1x |
| direct CP-SAT   |     4.07 s | 78.5 MiB |          195x |
| labelled CP-SAT |     4.91 s | 79.2 MiB |          235x |

Direct CP-SAT receives binary inner coefficients, the support objective, and
the exact GF(4) outer-functional parity constraints. Labelled CP-SAT receives
the same four-entry ordinary and target-normalized cost tables as ergodis.
Both CP-SAT models prove the nonzero-sector optimum before it is compared with
the known zero sector; all three backends return the same exact `Gamma`.
Times are medians of seven rotated, fixed-affinity, deterministic single-worker
runs. Replay with `python/run_benchmarks.py --write --jin-fu-only --ab-rounds 7`.

A larger member of Jin and Fu's published Hamming-outer family makes the same
comparison at storage scale. Corollary 5.4 with extension degree six gives a
GF(4) Hamming `[1365,1359,3]` outer code and binary
`[4095,2718,6;2]` perfect LRC. The harness generates the complete projective
simplex dual, verifies its constant-weight property independently, and checks
all `4^6 - 1 = 4,095` nonzero outer functionals. All three backends prove the
same exact result: `M_1=2`, zero-functional cost `5`, best nonzero-functional
cost `1,023`, `Gamma=5`, and maximum confined radius `4`.

| backend         | exact time | peak RSS | relative time |
| :-------------- | ---------: | -------: | ------------: |
| ergodis         | 442.573 ms |  2.1 MiB |            1x |
| direct CP-SAT   |  270.939 s | 121.6 MiB |       657.88x |
| labelled CP-SAT |   not rerun |       -- |             -- |

The corrected cold row is the paired median of three rotated fresh-process
runs; all direct CP-SAT controls completed, and the log-ratio t-score is 49.09.
The equal eight-solve warm control exceeded 400 seconds in every round, giving
a separate `>196.50x` lower bound. The labelled-table model has not been rerun
under this protocol. This is a mixed
algorithm-and-engineering comparison: unlike the represented-tower results
above, it does not isolate min--sum composition as the sole source of the win.
Replay with the adjacent long-control runner and checker.

ergodis alone can be pushed much farther before ten seconds. The following
use fixed CPU affinity and are single end-to-end solves, including instance compilation and
complete witness construction. They are the largest completed geometric or
power-of-ten probes attempted, not claimed hard limits.

| kernel                     | input scale                                  |            exact work |   time |  peak RSS |
| :------------------------- | :------------------------------------------- | --------------------: | -----: | --------: |
| represented tower          | depth 14, fanout 4; 268,435,456 leaves       | 357,913,941 witnesses | 3.90 s |   2.5 MiB |
| scheduling: demand scaling | 40,000,000 demands; 4 alternatives each      |   2,039,999,880 moves | 8.03 s | 2,787 MiB |
| scheduling: fanout scaling | 80 demands; 14,000,000 alternatives each     |           9,338 moves | 9.12 s |   2.3 MiB |
| orbit feasibility          | 10,000,000 families; 4 alternatives, width 6 |     10,000,003 states | 3.08 s | 4,523 MiB |

The tower streams nearly 358 million reconstructible witness records. The
scheduler-fanout row generates and canonicalizes 1.12 billion alternatives,
yet retains only the antichain needed for 9,338 optimizer moves. The demand
and orbit axes remain representation-memory limited; tower replay and
scheduler fanout no longer are. Replay with
`python/run_benchmarks.py --write --ergodis-limits-only`.

Zen 5 top-down microarchitecture analysis supports that diagnosis. These are
percentages of pipeline slots, rounded to whole percentages; the top-level
group is multiplexed and therefore approximate. The memory/core columns come
from a separate nonmultiplexed backend-breakdown run.

| kernel                     | retiring | frontend | bad speculation | backend | memory | core |
| :------------------------- | -------: | -------: | --------------: | ------: | -----: | ---: |
| represented tower          |      55% |       2% |              1% |     42% |    21% |  20% |
| scheduling: demand scaling |      38% |      32% |             17% |     13% |     6% |   3% |
| scheduling: fanout scaling |      18% |      17% |             25% |     39% |    30% |   9% |
| orbit feasibility          |      61% |      14% |              1% |     24% |    22% |   2% |

These measurements follow streaming witness/input introduction and precede
the final narrow-load representation. They show the tower shifting from 48%
memory-bound to a balanced 21% memory / 20% core split, while the streamed
fanout compiler exposes branch and residual memory costs. Replay with
`python/run_benchmarks.py --write --tma-large-only`.

Tower witness replay therefore also has a low-memory mode. It retains the
compiled argmin tables, preallocates one `O(depth * fanout)` choice scratch,
and emits preorder records through a callback; it allocates neither per node
nor per push. A record contains its level, label bytes, cost, normalization
flag, and child count, so the original tree is reconstructible from the
stream. The eager API remains available when callers actually need an owned
tree.

| mode      | depth / fanout | witness records |   time |  peak RSS |
| :-------- | :------------- | --------------: | -----: | --------: |
| eager     | 12 / 4         |      22,369,621 | 1.32 s | 1,965 MiB |
| streaming | 12 / 4         |      22,369,621 | 238 ms |   2.4 MiB |
| streaming | 14 / 4         |     357,913,941 | 3.83 s |   2.4 MiB |

At depth 12, streaming is 6x faster and uses about 800x less peak memory. The
depth-14 run expands 268 million leaves and nearly 358 million exact witness
records below four seconds. These are seven-round rotated medians at depth 12
and three rounds at depth 14; replay with
`python/run_benchmarks.py --write --tower-stream-only --ab-rounds 7`.

Scheduling input compilation has a matching streaming path. Its generic
iterator API maintains each family's Pareto-minimal antichain online; generated
callers can yield stack arrays, and materialized callers use the same canonical
implementation. Family records occupy 8 bytes, option offsets are derived
from fixed-width layout rather than stored, and retained loads use the
narrowest exact `u8`/`u16`/`u32` representation selected once at construction.

| axis                   | materialized time | materialized RSS | streamed time | streamed RSS |
| :--------------------- | ----------------: | ---------------: | ------------: | -----------: |
| 10,000,000 demands x 4 |            2.81 s |        3,588 MiB |        2.31 s |    1,576 MiB |
| 80 demands x 1,000,000 |            2.69 s |        4,275 MiB |        891 ms |      2.2 MiB |

These three-round rotated comparisons use identical generated alternatives,
work counts, and optima. The final derived-offset and narrow-load changes then
move the 10-million-demand single run to about 2.14 s / 699 MiB and enable the
40-million-demand stress row above. Replay the paired comparison with
`python/run_benchmarks.py --write --streaming-input-only`.

The frontier-sized thread sweep includes compilation and uses CPUs 0--23 for
parallel variants. Additional workers act only on the small residual solve,
so the results are effectively flat; 24 is not the optimum.

| axis                    |      single thread |           best parallel | verdict |
| :---------------------- | -----------------: | ----------------------: | :------ |
| 40,000,000 demands x 4  | 8.25 s / 2,787 MiB | 8.13 s / 2,787 MiB (12) | neutral |
| 80 demands x 14,000,000 |   9.15 s / 2.4 MiB |    9.12 s / 2.6 MiB (8) | neutral |

Parentheses give worker count. These are single frontier probes, not stable
speedup claims; the sequential path remains the default for these shapes.
Streaming tower replay and the deep orbit DFS are currently sequential, so no
synthetic multithread number is reported for those rows.
Replay with `python/run_benchmarks.py --write --ergodis-thread-sweep-only`.

A fixed-affinity `perf stat` diagnostic on the largest nonuniform profile records
about 661,000 cycles, 2.01 million instructions, 341,000 branches, 454 branch
misses, and 961 cache misses per solve. Against the preceding implementation,
instructions per examined transition fall from about 357 to 61. Top-down slot
analysis attributes about 16.0% to memory-bound backend stalls, 0.7% to
core-bound backend stalls, 10.4% to frontend stalls, 0.1% to bad speculation,
and 33.4% to retiring; multiplexed counters make these approximate. The change
is state representation and allocation removal, not reduced transition counts.

Repeated callers can pass a `WeightedRepairWorkspace` to
`solve_adaptive_with_workspace`, `solve_adaptive_parallel_with_workspace`, or
`solve_dense_lattice_with_workspace`.
Frontiers, witnesses, membership bits, and narrow packed metadata then retain
their allocations between exact solves; result ownership remains unchanged.
The workspace is problem-independent and offers `shrink_to_fit` when a caller
wants to release retained capacity. In a fresh 21-round fixed-affinity interleave,
workspace reuse improves the large nonuniform profile from 205.0 to 133.3 us
(`1.538x`), the balanced profile from 9.48 to 7.72 us (`1.227x`), and the
tiny-state/high-demand profile from 12.20 to 11.07 us (`1.102x`). Work,
frontier peaks, checksums, and median process peak RSS agree. Sampling reduces
`memmove` from 3.7% to 0.9% and `realloc` below the reported threshold.

The next L1D pass uses the dense ceiling twice. Mixed-radix keys occupy at most
24 bits, so the high byte of the state's key word stores repair depth. Witness
nodes then need only `(parent: u32, option: u32)`, an asserted 8-byte
`repr(C)` record rather than 16 bytes. Exact lexicographic codes are constructed
once in a sequential scratch pass after the dynamic program instead of being
read and extended inside every accepted transition. A 21-round saved-binary
interleave improves the large nonuniform workspace case from 161.1 to 134.8 us
(`1.195x`), the balanced graded case from 10.09 to 8.15 us (`1.237x`), and the
small-state case from 14.90 to 12.15 us (`1.226x`), with exact output/work
parity and neutral RSS. Instructions fall from about 62.5 to 51.5 per examined
transition and L1D misses by about 11% in the large diagnostic.

L1I is not presently limiting: hardware counters report roughly 0.1% fetch
misses and only a few dozen L1I misses per solve. Forcing the 7.7 KiB graded
kernel out of the 16.5 KiB dispatch symbol measured `1.018x`, `1.009x`, and
`0.999x`; it was reverted. Glibc's AVX-512/ERMS `memmove` is about 1.2% of
samples, so manual REP/copy code was likewise rejected.

Architecture flags are measured rather than inherited from the Queens engine.
On this Zen 5 host, `target-cpu=znver5` is 11--16% slower for this scalar/bitmap
kernel. `x86-64-v3` improves all three profiles by `1.029x`--`1.055x` over
generic x86-64 and narrowly wins two of three against `znver3`, so the local
Cargo configuration pins that reproducible non-AVX-512 target. Thin LTO and one
codegen unit remain: disabling them measured 1--2% slower in the executable
A/B even though Criterion's harness-local absolute times moved in the opposite
direction.

Criterion 0.7 is the benchmark harness line used by the recorded runs.
`scheduler_locality` uses 60 samples, two seconds of warmup, four seconds of
measurement, a warmed workspace, and transition throughput. With the final
production-equivalent profile and `x86-64-v3`, its point estimates are 3.794 us
for balanced, 8.097 us for small-state, and 67.941 us for large nonuniform.
Criterion values are within-harness microbenchmark baselines; release claims
continue to use the controlled rotated cross-binary harness.

![ergodis parallel scaling by worker count](docs/parallel-scaling.svg)

The opt-in `parallel_kernels` sweep measures exact output parity at 1, 2, 4,
6, 8, 12, 16, 20, and 24 workers. On the 24-core benchmark host, the bounded
width-nine composition fixture improves from 4.925 ms sequential to 1.562 ms
at 16 workers (`3.15x`); 24 workers take 1.831 ms. The heterogeneous adaptive
scheduler fixture improves from 44.402 ms to 18.189 ms at 12 workers
(`2.44x`); 24 workers take 20.831 ms. The CLI defaults to the available CPU
count; these measured optima can instead be selected explicitly with
`--threads`. They are crossover measurements, not universal thread-count
prescriptions.

Explicit SIMD was considered after profiling. The stride/block prefix loop is
already contiguous and SIMD-friendly, but after division removal it was not
the measured bottleneck. Hash elimination and scalar packed arithmetic had
higher leverage, so no architecture-specific SIMD dependency or unsafe path
was added.

## GF(27) maximal arcs

Two compiled engines work on the same open question over GF(27): a
maximal-point search continuing a published defect branch, and a balanced-branch
front end that reduces the endpoint problem before any search runs.

### Maximal-point engine

`projective` and `defect` implement the custom continuation of the open
defect-19 branch. The plane uses flat fixed-stride `u16` incidence. The hot
augmentor stores 757 byte degrees and updates one 28-line pencil on push/pop.
The exact arithmetic catalogue contains 1,013 combined degree profiles derived
from all 3,435 labelled shells; precomputed tail-threshold masks reduce a
reversible parent/child refine from 1.193 us to 18.22 ns. The frontier and its
rollback delta are asserted 128-byte, cache-line-aligned records.

Criterion's `defect_augmentation` benchmark includes a shallow negative
control and a selective winning branch. On the deterministic depth-34 prefix,
the catalogue reduces a two-level scan from 261,726 to 18,897 nodes and from
16.027 ms to 1.378 ms (`11.63x`). Extending the same prefix to depth 54 proves
the conditioned branch impossible in 19,468 nodes and 1.409 ms. The matching
single-worker CP-SAT v9 conditioned model takes a 4.761 s median (about
`3380x` slower), but the fair
deployment is the Rust necessary-condition prefilter followed by CP-SAT on
survivors; the kernels do not encode identical constraint systems.

The terminal fixed-maximal analyzer chooses minimum-defect line labels and
expresses every other label as a signed unit correction of cost at most nine.
An exact budget-19 cardinality DP and 757 local pencil DPs provide further
necessary spatial checks. The prefix search retains its first survivor with a
single terminal allocation. `examples/gf27_prefix_probe.rs` supplies bounded
replay/profiling without starting an unbounded whole-instance solve.

The new bitmap search confirms the existing architecture decision: an
interleaved 2,000-solve probe measured 2.65 s for `x86-64-v3`, 2.73 s for
`native`, and 2.72 s for `znver5`. AVX-512 appears in the host-target binaries
but does not improve this workload.

The normalization API also fixes a lossless noncollinear maximal-point frame.
The two-point stabilizer is transitive on all 729 off-line points, and a
54-point set cannot lie on the 28-point anchor line. After fixing the third
point, the remaining diagonal stabilizer has order 676 and four point orbits
of sizes `26,26,26,676`. Tests pin their representatives, disjointness, and
coverage. Recursive stabilizer-orbit augmentation is the next search step; the
current lexicographic engine deliberately makes no isomorph-free claim.

### Balanced-branch front end

`balanced` compiles the newer almost-duplex endpoint reduction without
mirroring its CP-SAT model. Projective shear fixes `w=1`; residual homothety
fixes `e3(U)=1`; Frobenius collapses the four normalized ratio fibers to two
semilinear cases with `kappa=2,18`. Each case has exactly 530 transversal
mappings. The combined hot pool is 1,060 asserted 16-byte records; sorted
8-byte `(U,E)` keys leave 1,058 distinct pairs, with 1,056 simple and two
double mappings. This is precisely half of the unquotiented reference
2,120 mappings and 2,116 pairs. A table-driven Frobenius transport lifts any
representative mapping witness back through `{18,23,26}` and closes after
three powers, so the quotient loses neither feasibility nor witnesses. The
fixed `kappa=2` fiber has 11 Frobenius-fixed mappings and 173 three-cycles,
leaving 184 representatives; the moving orbit contributes 530. Thus the full
semilinear mapping quotient has 714 cases, a `2.969x` reduction from 2,120.
This quotient applies to the joint carrier--mapping search. For a fixed carrier
the full mapping pool remains necessary; a companion table transport implements
`A'(x^(3^j))=A(x)^(3^j)` and tests exact completion-cell-filter equivariance.
The catalogue stores 714 asserted eight-byte work items carrying the ratio
case, local mapping index, and orbit multiplicity; their weights sum exactly to
2,120 (11 singleton and 703 triple-orbit tasks). Scheduling borrows this
contiguous slice without rebuilding or allocating a queue.

Each mapping precomputes the three cubed row indices and the three forbidden
`A` values. A caller-owned `[u16;530]` scratch buffer therefore applies the
completion-cell avoidance test with no allocation and no field arithmetic.
The first independent post-quadratic Witt constraint is also precompiled:
the 17 nonmultiples of three in `1..=25` generate the full spectrum, and a
1,458-byte table stores `Theta_4(u,t;kappa)^9` for all cells of the two
semilinear cases. The newer six-monomial collapse is compiled too: the
carrier-level gates are `H4=-Delta_A` for `kappa=2` and
`H4=7*a5^9+26*Delta_A` for `kappa=18`. Two 729-byte field tables make that a
few indexed byte operations. Total catalogue payload is 34,052 bytes including
the prebuilt zero-allocation work queue.
The combined degree-54 support product uses an eight-byte streaming state for
`e1,...,e4`; terminal replay enforces `e1=0`, the coefficient-derived `e2=H2`,
and `e4=-H4-H2^2`, while deliberately leaving the characteristic-three `e3`
blind spot unconstrained.

The high-fiber coherence layer has a separate asserted 16-byte prefix state.
For nine fibers, `g` cubic and `9-g` quartic, it maintains all target counts
and `n2-n0=10-g`. With `R` rows remaining it rejects when the overlap target
is outside `delta+[-R,R]`, one fiber deficit exceeds `R`, or total deficit
exceeds `2R`. A complete 26-row replay measures 320 ns under the loaded-host
Criterion run (about 12.3 ns per row). A separate release probe with fixed CPU affinity over
26 million row transitions per round gives 236.3 ns per replay, 9.09 ns and 37.2 cycles
per row, 145.4 instructions per row, about `0.00005` L1D misses per row, and
negligible branch misses. The state is compute/front-end work, not cache-miss
bound; packed-nibble or SIMD rewriting is not justified by this profile.

On a heavily loaded host, fixed-affinity Criterion diagnostics gave 104.79 us to
compile both cases, 174--187 ns to scan one 530-record mapping pool, 540--559
ns for a complete three-evaluation avoidance pass, and 199--202 ns to scan all
729 precomputed fourth-Witt weights in one case. These are provisional
microbenchmarks; the 184-representative fixed-fiber avoidance scan measures
259 ns under the same degraded load. They are not clean-host or SOTA claims. Replay with
`cargo bench --bench balanced_frontend`.
`examples/gf27_balanced_probe.rs` is the bounded hardware-counter driver.

The contemporaneous four-worker direct incidence CP-SAT probes remained
`UNKNOWN` after 1,800 seconds in both semilinear ratio cases. The fixed case
visited 1,947,011 branches with 141,374 conflicts; the moving case visited
153,691 branches with 10,168 conflicts. The Rust front end is not a competing
complete solver, so these timings are evidence for compiling the quotient and
Witt-design filter ahead of CP-SAT, not a Rust/CP-SAT speedup claim.
The stronger 9,126-option carrier models, with Reed--Solomon and every affine
direction ledger enabled, also remained `UNKNOWN` at 600 seconds: 413,160
branches/3,600 conflicts for `kappa=2` and 54,154/103 for `kappa=18`.

The high-incidence continuation is now an exact three-way DFS.  For a fixed
mapping and nine-value high set, it chooses the unprocessed row with the
fewest feasible high subsets, tries rank-increasing subsets first, pushes
`C(x)-yA(x)=-y^2` into the 384-byte insertion-order basis, and rolls back by
rank.  Rank 18 checks one carrier; rank 17 enumerates all 27 points of the
Möbius-defect line.  Every compatible terminal replays, in order, splitting,
the complete `y`-fiber profile, the mapping exclusions, the unshifted and
reciprocal norms, and the collapsed fourth-Witt equality.  Prefix mismatch
and an exact 18-byte carrier key remove duplicate terminal work without
discarding a possible witness.

Splitting is compiled one step further on the rank-17 line.  For each row,
`A_lambda(x)^2-C_lambda(x)` must be a nonzero square; the 27 allowed values of
`lambda` fit in one `u32` mask.  Intersecting the 26 masks rejects an empty
Möbius line before root enumeration.  Greedy deletion records a minimal set
of rows with empty mask intersection.  The first bounded slice reaches the
minimum certificate shape of 17 carrier equations plus one discriminant row.
For a *completed* exceptional profile, however, double rows have full masks
and each of the 19 singleton rows excludes at most one parameter.  At least
eight parameters therefore remain split.  A multirow-empty mask is an exact
unfinished-node extension prune, not an additional completed terminal type;
the surviving parameters are candidate completions.  Structurally, no
completed rank-17 pattern exists: factoring the seven double rows makes the
kernel ratio fractional-linear on at least 18 singleton rows, where it cannot
fit into nine high values with fiber cap four.  Any candidate that passes the
complete high-fiber replay therefore has full rank 18 before the later gates.

The outer driver streams all `binom(26,9)=3,124,550` high sets for each of the
714 weighted joint mapping tasks; it does not materialize that product.
Nonzero limits always return `Incomplete`, never `Rejected`.  Rejections keep
greedily inclusion-minimal high-cell cores, canonicalized jointly with the
mapping and high set under Frobenius.  A completely rejected 714-task queue
can classify one minimal core per task and sum both task counts and orbit
weights.  No such exhaustive run has been completed: this API supplies the
finite decision engine and theorem-discovery ledger, not a `q=27`
nonexistence result.

The bounded deterministic probe takes
`max_tasks max_high_sets max_nodes max_terminal_carriers`:

```text
nix develop path:./nix -c \
  cargo run --release --example gf27_balanced_dfs -- 1 1 10000 10000
```

Append `cores` to print the canonical mapping, high values, discriminant rows,
and high cells of every retained minimal core in a bounded discovery run.
To bypass the lexicographic outer stream and probe one exact high set, use the
first argument as the zero-based work ordinal and append
`high=v1,...,v9`; exact-spec mode always prints its retained cores.

Its explicit status and stop counters are the safeguard against treating a
discovery cutoff as a certificate.

Replay after building the release binary:

```text
nix develop path:./nix -c \
  cargo build --release --bin ergodis
nix develop path:./nix -c \
  python3 python/run_benchmarks.py --write --rounds 7 --ab-rounds 11
nix develop path:./nix -c \
  python3 python/run_benchmarks.py --write --scheduler-tuning-only --ab-rounds 21
nix develop path:./nix -c \
  python3 python/run_benchmarks.py --write --phase-only --phase-rounds 5
nix develop path:./nix -c \
  python3 python/run_benchmarks.py --write --nonuniform-phase-only --phase-rounds 5
nix develop path:./nix -c \
  python3 python/run_benchmarks.py --write --workspace-only --ab-rounds 21
nix develop path:./nix -c \
  python3 python/run_benchmarks.py --write --locality-only \
    --baseline-binary /path/to/saved-pre-locality-binary --ab-rounds 21
nix develop path:./nix -c \
  cargo bench --bench scheduler_locality
nix develop path:./nix -c \
  cargo bench --features parallel --bench parallel_kernels
nix develop path:./nix -c \
  python3 python/run_benchmarks.py --write --tuning-only --ab-rounds 21
```

The nonuniform phase uses alternating helper weights `1,2`, common weighted
option mass `4`, and ordinary option loads ranging from `2` to `4`. Across its
18 seeded profiles, the verified certificate selects the faster backend in all
18, removes enough work for a `16.105x` median speedup over the same adaptive
solver without the certificate (`140.506x` maximum), and beats reused-model
single-worker CP-SAT in all 18 (`73.352x` median, `11.634x` minimum). This is a
bounded deterministic crossover map, not a general SOTA claim.
