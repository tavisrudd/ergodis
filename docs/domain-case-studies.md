# Tailoring Ergodis to specialized domains

Ergodis is a general-purpose, structure-compiling exact solver and reasoning
engine. While its core primitives cover broad problem classes — discrete
optimization and multi-budget scheduling, recursive relational logic (Datalog
and Rel), and structured Boolean satisfiability (SAT) — the same architecture
can be tailored to specialized domains where algebraic, combinatorial, or
repeated-interface structure gives order-of-magnitude speedups over generic
encodings.

## The tailoring pattern

Every specialized solver built on Ergodis follows the same four-step pattern:

1. **Identify the exploitable structure.** Look for repeated load types,
   coordinate symmetries, finite-field linear equations, compressed support
   families, transitive closures, or parameter grids that a general solver
   would flatten away.
2. **Compile into a compact exact state.** Use Ergodis's core compilers
   (quotients, spans, ZDD support families, Pareto/allocation surfaces, or
   semi-naive Datalog evaluators) to separate cold preparation from an
   optimized hot loop.
3. **Keep proposal separate from authority.** Any domain heuristic, symmetry
   finder, or Evolve-discovered shortcut proposes a reduction, but an
   independent checker in `ergodis-verify` must admit it against the canonical
   source before it may restrict an exact search.
4. **Reconstruct original-space witnesses and certificates.** Return concrete
   decisions in the user's original coordinates alongside a compact certificate
   that replays identically on native servers and in browser WebAssembly.

See [DESIGN.md](../DESIGN.md) ([architecture diagram](architecture.svg)) for
the crate boundaries and trust model.

## Domain case studies

### 1. Distributed storage and cloud repair planning

Distributed erasure-coded storage systems (Ceph, Azure Locally Repairable
Codes, vector-coded clusters) face exact combinatorial repair questions with
strong linear and repeated-type structure.

- **Minimal repair set families (`ceph-xor`):** Compiles recursive exclusive-or
  (XOR) recovery sets into a shared Zero-suppressed Decision Diagram (ZDD)
  instead of enumerating combinations explicitly (**33.7x** cold speedup over
  exact baseline).
- **Large-scale repair batching (`azure-lrc`):** Collapses 100,000 repair
  requests into six recurring load types and solves under domain capacity
  bounds (**507x** faster than HiGHS 1.8.0 on the matched exact model).
- **Dependent repair scheduling (`repair-dag`):** Quotients equivalent
  ready-task sets under capacity constraints (**2,439x** faster than CP-SAT
  interval scheduling on a 63-task layered DAG).
- **Vector-code node span repair (`vector-repair`):** Merges identical
  generated node spans over finite fields before searching for the fewest
  physical nodes whose symbols span the target.

Try it in your browser: [Rebuild a lost block](https://tavisrudd.github.io/ergodis/demos/repair)
and [Check a shortcut](https://tavisrudd.github.io/ergodis/demos/shortcut).

### 2. AI cluster and GPU checkpoint recovery

When nodes fail during distributed training, assigning helper nodes to rebuild
Maximum-Distance-Separable (MDS) checkpoint shards without overloading node or
rack links is normally formulated as a large network-flow problem.

- **Helper assignment (`gpu-checkpoint`):** Aggregates equivalent rack and node
  capacities first, solves the reduced system, and reconstructs concrete helper
  flows with independently checked load witnesses (**102x–127x** faster than
  OR-Tools max-flow on 10,000 shards and 64 failures).

### 3. Multi-budget rollout and resource scheduling

Operational planning rarely asks for one fixed budget — engineers want to know
how much work fits across a grid of runner, bandwidth, and disk-time limits.

- **Prepare-once, query-many surfaces:** Instead of re-running an integer
  solver for every `(budget_x, budget_y)` pair, Ergodis compiles a single
  precedence or allocation surface and answers every budget point with a
  replayed schedule (**4.4x–23,452x** faster than 8-worker CP-SAT across 16
  completed 16-budget precedence grids).

- **Weighted selection under one capacity:** Choosing at most one option per
  family for the best score within one budget is a multiple-choice knapsack.
  `ergodis::allocation_surface::ScoreSurface` prepares one table for every
  budget up to a maximum, then answers each budget with its optimal scores,
  load and witness, optionally with a solver-free
  [certificate](capacity-selection-certificates.md). On generated instances
  with 1,000 to 4,096 families of two to four options, one CBC solve of a
  single budget uses 4.8 to 35 times the instructions of one preparation
  and query where it proves the answer, and each further budget costs under
  80 k instructions when the whole table is kept. CBC is
  cheaper for a single budget when each family has one option. Ergodis
  refuses a table that needs more than 256 MiB or 2^34 updates of its values
  ([benchmark](../BENCHMARKS.md#weighted-selection-under-one-capacity-against-cbc-and-cp-sat)).
  On the command line it is [`ergodis select`](allocation-specializations.md), and
  the Python and npm packages have it as `select`.

Try it in your browser: [Every budget at once](https://tavisrudd.github.io/ergodis/demos/budgets).

### 4. Software supply-chain and access-control auditing

Security and compliance teams need exact transitive reachability over millions
of packages or nested identity groups — and need proof that no affected node
was missed.

- **Certified recursive Datalog and Rel:** Evaluates positive Boolean Datalog
  and recursive min-plus queries over large graphs while emitting an
  independently checkable soundness-and-completeness certificate covering both
  reachable *and* safe nodes. Runs cleanly both natively and locally in browser
  WebAssembly alongside DuckDB.

Try it in your browser: [Who is affected](https://tavisrudd.github.io/ergodis/demos/affected)
and [On real dependency data](https://tavisrudd.github.io/ergodis/demos/real-dependencies).

### 5. Quantum error correction (QEC) and coding theory

Computing exact minimum distance for sparse quantum Calderbank–Shor–Steane
(CSS) codes or finding small trapping sets in Quasi-Cyclic LDPC (QC-LDPC) codes
is typically cast as a large MILP (Gurobi) or SAT+XOR (CryptoMiniSat) problem.

- **Exact CSS code distance (`css-distance`):** Combines connected-support
  search, verified coordinate-automorphism anchoring, isomorphism transport,
  and deterministic sharded ledgers. On IBM's `[[144,12,12]]` gross code,
  bounded search to weight 24 finishes in 1.07 s single-threaded (243 ms on 8
  threads; 39 ms for incumbent certification) versus 3.78 s for the fastest
  symmetry-broken single-threaded **Gurobi 13.0.2** MILP formulation, with both
  proving exact distance 12 (see [CSS & binary linear distance](css-distance.md)
  and [BENCHMARKS.md](../BENCHMARKS.md#exact-css-distance-on-published-quantum-ldpc-codes)).
- **QC-LDPC failure search (`qc-ldpc`):** Exploits cyclic lift symmetry and
  graph components (**280x** faster than CryptoMiniSat XOR at lift 50,000).
- **Hierarchical finite-field transfer towers (`transfer-tower`):** Compiles
  labelled min-sum composition over prime fields and `GF(4)` (**>87,000x**
  cold speedup over direct exact enumeration at depth 6, fanout 4).

Try it in your browser: [How strong is the code?](https://tavisrudd.github.io/ergodis/demos/code-distance).

## Run the bundled `demo-app` examples

The `ergodis demo-app` subcommand runs six worked domain models from bundled
JSON inputs in
[`examples/data/`](https://github.com/tavisrudd/ergodis/tree/main/examples/data) of
the repository. A `pip` or `npm` install does not contain them, so run the commands
below from a checkout:

| Input `kind` | Domain question | Principal reduction | Example command |
| :--- | :--- | :--- | :--- |
| `ceph-xor` | List every minimal repair set in distributed storage | Shared ZDD for set families | `ergodis demo-app --input examples/data/ceph-repair.json` |
| `azure-lrc` | Serve the most losses within domain capacities | Six recurring load types and capacity bounds | `ergodis demo-app --input examples/data/azure-repair-batch.json` |
| `repair-dag` | Finish dependent tasks in the fewest capacity-safe slots | Equivalent ready-task sets plus capacity search | `ergodis demo-app --input examples/data/repair-dag.json` |
| `qc-ldpc` | Find a small failure-causing pattern in a sparse code | Cyclic symmetry and graph components | `ergodis demo-app --input examples/data/qc-ldpc-search.json` |
| `vector-repair` | Find the fewest physical nodes whose symbols span the target | Merge identical generated node spans | `ergodis demo-app --input examples/data/vector-repair.json` |
| `gpu-checkpoint` | Assign helpers without overloading nodes or rack links | Aggregate capacities, then construct witness | `ergodis demo-app --input examples/data/gpu-checkpoint-recovery.json` |

See [BENCHMARKS.md](../BENCHMARKS.md) for full comparison protocols, peak
memory, replay commands, and where general-purpose solvers remain faster.
