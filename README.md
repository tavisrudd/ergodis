# ergodis

**An exact, structure-compiling solver and reasoning engine in Rust, with independent verification.**

`v0.3.1` · `Python 3.10+` · `Node.js 20.19+` · `Rust 1.95.0` · `AGPL-3.0` ([commercial licensing](#license))

> **Try it in your browser (no install):**
> **[Live interactive web demo](https://tavisrudd.github.io/ergodis/)** runs
> compiled Ergodis WebAssembly solvers and certificate checkers locally in your
> browser.

## First solve

Install the Python package, which contains the solver and the `ergodis` command:

```sh
pip install ergodis
```

Choose at most one option from each group for the greatest value within a
budget of 8:

```python
import ergodis

best = ergodis.select(8, {
    "site": {"small": (3, 5), "large": (4, 6)},  # (cost, value)
    "app": {"small": (4, 7), "large": (6, 9)},
})
print(best.value, best.choices)  # 13 {'site': 'large', 'app': 'small'}
```

The `ergodis` command also answers SMT-LIB scripts. Ask whether a function can
give two results for equal inputs:

```sh
ergodis smt <<'EOF'
(declare-fun f (Int) Int)
(declare-const x Int)
(declare-const y Int)
(assert (= x y))
(assert (not (= (f x) (f y))))
(check-sat)
EOF
```

The answer is `unsat`: no counterexample exists, and Ergodis has checked a
proof of that.

| Install with | What you get |
| :--- | :--- |
| `pip install ergodis` | Python functions and the `ergodis` command, for Linux and macOS (not yet tested on a Mac) ([examples](python/PYPI.md)) |
| `npm install ergodis` | JavaScript and TypeScript functions for Node.js and the browser ([examples](wasm/npm/package/README.md)) |
| `cargo +1.95.0 install --locked --features parallel ergodis` | The `ergodis` command, compiled from source |
| `cargo add ergodis` | The Rust library |

The Python package needs no Rust. Compiling from source needs Rust 1.95.0, which
[`rustup`](https://rustup.rs/) installs with `rustup toolchain install 1.95.0`.
[Getting started](docs/getting-started.md) has more examples, and
[CONTRIBUTING.md](CONTRIBUTING.md) says where to send bugs and ideas.

## What Ergodis solves

Ergodis solves exact problems across **discrete optimization and multi-budget
scheduling** (MILP / CP-SAT class), **recursive relational logic and graph
queries** (Datalog and Rel), and **structured Boolean satisfiability (SAT)**.
The same engine also handles specialized algebraic domains such as distributed
storage repair, GPU checkpoint recovery, and exact quantum error-correction
(QEC) code distance.

General-purpose solvers flatten structured models into generic variables,
clauses, or inequalities. Domain symmetries, linear relations, repeated blocks,
and parametric budget grids are lost in encoding and have to be rediscovered
per query. Ergodis compiles that structure up front into optimized native
and WebAssembly (WASM) kernels.

For `select`, `reachable`, `least-costs` and the `sat` and `unsat` answers of `smt`,
Ergodis makes a certificate, and a checker must accept it before you see the answer.
The checker uses none of the search code, but it shares the code that reads the problem.
The commands `select` and `smt` skip this with `--no-check`. `assign` and `schedule` give
no certificate. [Independent verification](docs/verification.md) says what each checker
proves.

Ergodis runs standalone or in front of general-purpose solvers as a structure
compiler. It solves or collapses structured cores in milliseconds and fails
closed when arbitrary side constraints or continuous variables dominate, so
Gurobi, CP-SAT, Z3, or Kissat can handle the unstructured residual.

**Evolve** adds Counterexample-Guided Abstraction Refinement (CEGAR) to the
solver. It searches for useful symmetries, quotient reductions, and smaller
representations while a solve runs, and external heuristics or AI agents can
propose conjectures during long-running campaigns. Every candidate has
*proposal authority only*: before a shortcut may restrict an exact search,
`ergodis-verify` either proves it preserves the stated query or refutes it with
a concrete original-space counterexample for the next iteration.

![Flatten-and-search vs. structure compilation in Ergodis](docs/philosophy.svg)

## How Ergodis compares to other tools

Ergodis runs on its own or in front of a general-purpose solver as a structure
detector and compiler. It decides or collapses algebraic, symmetry and
repeated-interface structure in milliseconds, and fails closed on the rest, so
Gurobi, CP-SAT, Z3 or Kissat can handle any unstructured residual.

| Capability                                           | Ergodis                                | Gurobi / HiGHS (MILP)   | OR-Tools (CP-SAT)     | Z3 (SMT)                | Kissat / CMS (SAT)         | Soufflé (Datalog)    | DuckDB (SQL)          |
| :--------------------------------------------------- | :------------------------------------: | :---------------------: | :-------------------: | :---------------------: | :------------------------: | :------------------: | :-------------------: |
| Discrete optimization & resource scheduling          | ✓                                      | ✓                       | ✓                     | ◐                       | —                          | —                    | —                     |
| Recursive relational logic (Datalog / min-plus)      | ✓                                      | —                       | —                     | ◐                       | —                          | ✓                    | ◐                     |
| Structured SAT, parity & constraint solving          | ✓                                      | —                       | ◐                     | ✓                       | ✓                          | —                    | —                     |
| Compiles symmetries, spans & quotients up front      | ✓                                      | ◐                       | ◐                     | —                       | —                          | —                    | —                     |
| Prepare-once, query-many budget surfaces             | ✓                                      | —                       | —                     | —                       | —                          | —                    | —                     |
| Checked adaptive shortcut discovery (Evolve)         | ✓                                      | —                       | —                     | —                       | —                          | —                    | —                     |
| Continuous variables & arbitrary side constraints    | —                                      | ✓                       | ◐ integers only       | ✓                       | —                          | —                    | —                     |
| Any SAT formula (general CNF)                        | —                                      | ◐                       | ◐                     | ✓                       | ✓                          | —                    | —                     |
| **Capability**                                       | **Ergodis**                            | **Gurobi / HiGHS (MILP)**| **OR-Tools (CP-SAT)** | **Z3 (SMT)**            | **Kissat / CMS (SAT)**     | **Soufflé (Datalog)**| **DuckDB (SQL)**      |
| In-browser WebAssembly build (gzip-compressed .wasm) | ✓ 0.77 MB¹                             | ◐ HiGHS 1.35 MB²        | ◐ community, 2.65 MB³ | ✓ 9.27 MB               | ◐ community CMS, 4.31 MB⁴  | ◐ source build only⁵ | ✓ 7.64 MB             |
| Callable as a Lean 4 tactic, proof checked by Lean   | ✓ weighted rules⁶                      | —                       | —                     | —⁷                      | —⁸                         | —                    | —                     |
| Returns a proof or certificate                       | ◐ own formats⁹                         | —                       | ◐ LRAT, pure SAT¹⁰    | ✓ proof objects, DRAT   | ✓ DRAT / XLRUP¹¹           | ◐ provenance trees   | —                     |
| Input formats read                                   | ◐ JSON, SMT-LIB 2 subset¹²             | ✓ MPS, LP               | ✓ protobuf            | ✓ SMT-LIB 2             | ✓ DIMACS                   | ✓ Datalog            | ✓ SQL                 |
| Incremental solving                                  | ◐ SMT push/pop, Datalog warm start     | ✓ warm start            | ◐ assumptions, hints  | ✓ push/pop, assumptions | ◐ CMS assumptions          | —                    | —                     |
| Multi-core parallel search                           | ◐ per domain¹³                         | ✓ Gurobi; HiGHS limited | ✓ worker portfolio    | ◐ off by default        | ◐ CMS threads              | ✓ `-j`               | ✓                     |
| Optimization objectives                              | ◐ min-plus, counts; not general linear | ✓ linear, quadratic     | ✓ linear              | ✓ MaxSMT                | —                          | —                    | —                     |
| Licence                                              | AGPL-3.0 / commercial                  | proprietary / MIT       | Apache-2.0            | MIT                     | MIT                        | UPL-1.0              | MIT                   |
| Language bindings                                    | Rust, Python, JS, Lean                 | C, Python, others       | C++, Python, Java, C# | C, Python, JS, others   | C, C++, Python             | C++, CLI             | C, Python, JS, others |

Legend: `✓` primary strength · `◐` partial or via generic encoding · `—` outside
scope (use the general solver directly).

Notes. Sizes are gzip-compressed (`gzip -9`) `.wasm` files measured in
December 2026. ¹ The browser package; the Datalog provider module loads
separately (0.52 MB). ² `highs` on npm, listed in the HiGHS documentation;
Gurobi has none. ³ `or-tools-wasm` on npm, not published by Google. ⁴
`@sudoku-studio/cryptominisat` on npm; no Kissat build found. ⁵ An
interpreter-only Emscripten build exists in the Soufflé repository; releases
do not ship it. ⁶ `by ergodis` closes weighted-rule goals by kernel-checking
a support certificate. ⁷ lean-smt replays cvc5 proofs; lean-auto calls Z3
without Lean-checked proofs. ⁸ Lean's `bv_decide` checks LRAT proofs from
CaDiCaL. ⁹ `reachable` and `least-costs` print one, `smt` writes them with
`--dense-out`, and `assign` and `schedule` have none
([details](docs/verification.md)); no DRAT or LRAT. ¹⁰ Only
for pure SAT models. ¹¹ Kissat writes DRAT; CryptoMiniSat writes XLRUP.
¹² SMT-LIB 2 covers `QF_UFLIA`/`QF_UFIDL`; DIMACS is library-only. ¹³
Scheduling, composition, transfer towers and code distance, behind the
`parallel` feature; browser builds are single-threaded.

See [DESIGN.md](DESIGN.md) for the four-layer architecture diagram and trust
boundary (`ergodis-verify` is a small Rust trusted computing base (TCB)
depending only on `ergodis-contract`, with zero solver or host dependencies),
and [BENCHMARKS.md](BENCHMARKS.md) for measured head-to-head comparisons (wins
and losses) against these tools.

## Try a supported workflow

| Your task | Start here | What to expect |
| :--- | :--- | :--- |
| Explore Ergodis without installing | [Live web demo](https://tavisrudd.github.io/ergodis/) or [browser guide](wasm/README.md) | Scheduling surfaces, Datalog completeness proofs, shortcut checking, and Evolve races locally in WebAssembly |
| Optimize schedules, capacities, or subset sums | [Modes of use](#modes-of-use) and [Allocation guide](docs/allocation-specializations.md) | Exact assignments, multi-budget surfaces, and weighted selections under one capacity for every budget, with checked optimality certificates for the selections |
| Evaluate recursive rules, Datalog, and Rel | [Rule contracts](docs/rule-contract.md) and [Datalog certificates](docs/datalog-certificates.md) | Graph reachability, policy audits, or weighted min-plus queries with independent completeness certificates |
| Use Ergodis from AI agents or RLVR loops | [AI agent cheatsheet](docs/agent-guide.md) | Routing table, proposer-verifier loops, counterexample feedback, and language-agnostic CLI templates |
| Build interactive IDEs, refinement-type checkers, or model checkers | [IDEs & formal methods guide](docs/datalog-and-ide-analysis.md) | Browser-native Datalog slicing, `QF_UFLIA` Liquid refinement types and checked SMT-LIB 2 solving (`ergodis-ufidl`), finite-state safety checking, shortest blame paths, and pairing with Z3 |
| Use Ergodis in computational mathematics research | [Computational math guide](docs/computational-mathematics.md) | Producer/verifier supplements, independent `F_2` rank replays with PARI/GP, and Lean 4 proof export |
| Specialized algebraic & domain case studies | [Tailoring Ergodis to domains](docs/domain-case-studies.md) and [CSS distance](docs/css-distance.md) | Storage repair, GPU recovery, supply-chain audits, and exact quantum LDPC code distance |

## Performance highlights

These are bounded exact comparisons against named commercial and open-source
controls, not universal solver rankings. Every control reproduces the same
exact optimum, support family, or feasibility verdict; timings measure the
listed implementations and controls, not Evolve's discovery cost.

| Workload | Scale | Ergodis | Matched exact control | Speedup |
| :--- | :--- | ---: | :--- | ---: |
| Precedence DAG schedule | 63 tasks | 0.020 ms | OR-Tools CP-SAT interval model (48.0 ms) | 2,439x |
| Multi-budget rollout grids | 16 completed 16-budget grids | 0.15–528.7 ms (1t) | 8-worker OR-Tools CP-SAT (86–10,772 ms) | 4.4x–23,452x |
| Capacitated repair batching | 100,000 requests | 0.0037 ms | HiGHS 1.8.0 MILP (1.85 ms) | 507x |
| GPU MDS checkpoint recovery | 10,000 shards, 64 failures | 0.462 ms | OR-Tools max-flow (58.7 ms) | 127x |
| QC-LDPC failure search | lift 50,000, weight 4 | 2.55 ms | CryptoMiniSat XOR (712.1 ms) | 280x |
| IBM gross code `[[144,12,12]]` | exact distance to weight 24 | 1.07 s (1t) / 243 ms (8t) | Gurobi 13.0.2 symmetry-broken MILP (3.78 s, 1t) | ~3.5x (1t) |
| SMT-LIB `QF_UFLIA`, the standard suite (interim) | 659 files: Ergodis decides 580, Z3 606 | 1.03 ms median (0.018 ms check) | Z3 4.16.0 with proofs (4.26 ms median) | 5.41x geomean over the 580 files that both decide |
| Structured SAT: parity and clique formulas selected because the core examples decide them (not a neutral suite) | 71 decided of 71 formulas | 0.054 ms median (no dense form; clock stops before JSON output) | Kissat 4.0.4 (15.00 ms median, self-reported process CPU time from launch at 10 ms resolution; 60 decided in 300 s) | 6,161x geomean over 36 files with a nonzero Kissat reading (three circulants interim) |

**Standard SMT-LIB `QF_UFLIA` status:** On the full 659-file SMT-LIB 2025
`QF_UFLIA` suite (10 s limit, 3 rounds, in-memory certificate boundary),
Ergodis decides 580 files with zero wrong answers and 580/580 independently
verified certificates (median check 0.018 ms), winning 508–93 head-to-head
against Z3 4.16.0 with proofs on (21.20x faster on Hash, 10.01x on
TwoSquares, 8.19x on EufLaArithmetic, 3.45x on Wisa, and near parity on
`wisas` at 0.83x). The figures are interim: after new routes for Hash and
EufLaArithmetic and search and setup changes, Ergodis was re-measured alone
on the same CPU beside Z3's recorded times, pending a full rerun.

**Where Ergodis loses:**
- **SMT-LIB `QF_UFLIA` gaps:** Z3 decides 606 of the 659 files with proofs and
  614 without, and Ergodis 580. Z3 with proofs on is faster on more `wisas`
  files (56 of 107) and decides 2 `wisas` files where Ergodis times out;
  Ergodis decides none of the 76 Certora files, whose integer literals
  exceed 64 bits (Z3 decides 24; the recorded run refused them before
  search, and Ergodis now lowers them but does not yet decide them),
  leaving overall PAR-2 at 2.427 s (interim) vs. Z3's 1.758 s, and reaches
  2.0 GiB peak RSS on its worst `wisas` file (median 4.5 MiB vs. Z3's
  27.5 MiB).
- **General CNF:** Ergodis has no general SAT search. Its SAT comparison
  covers only parity and clique formulas its examples decide; for general
  CNF, including random 3-SAT, use Kissat, CaDiCaL or CryptoMiniSat.
- **Packing jobs onto a few equal machines:** `ergodis assign` and `schedule` can
  run without finishing from about 15 jobs, when each job may go to any of
  several equal machines and needs more than one resource, such as processors
  and memory. Fourteen jobs on 3 machines take several seconds. Of 20 jobs on 3 machines,
  `assign` had placed 17 after 100 s, where CP-SAT proves in 0.07 s that 18 is
  the most. Use CP-SAT for such problems, or give `assign` a `--timeout` and take
  the best plan it has found, which may leave out jobs that fit. The same holds for
  other problems with several capacities in which only some of the jobs fit: of 8
  random ones with 40 or 60 jobs and 5 capacities, 3 took more than 8 s, and CP-SAT
  proved each within 0.1 s.
- **Tightly contended schedules with one budget:** On a graph of 36 tasks, CP-SAT
  took 48.1 ms and Ergodis 111.6 ms in September 2026. The search has changed since
  and has not been timed again.
- **Datalog memory:** On several Datalog queries, Ergodis uses more peak
  resident memory than Soufflé because it retains witness columns for
  completeness certificates.

See [BENCHMARKS.md](BENCHMARKS.md) (including [Where it loses](BENCHMARKS.md#where-it-loses)
and [SMT-LIB QF_UFLIA against Z3](BENCHMARKS.md#smt-lib-qf_uflia-against-z3))
for full tables, peak RSS, protocols, raw evidence links, and exact replay
commands.

## Modes of use

The same solver runs natively and in WebAssembly. The browser and npm builds use one
thread and have no time limit option.

| Mode | Best for | Start here |
| :--- | :--- | :--- |
| **Rust library** | Zero-overhead embedding, custom solvers, standalone `ergodis-verify` TCB | [Rust library](#rust-library) |
| **Browser / JavaScript (WASM)** | Interactive IDEs, zero-install demos, client-side certificate checking in Web Workers | [wasm/README.md](wasm/README.md) · [Local server](docs/local-workspace.md) |
| **CLI (`ergodis`)** | Scripting, CI pipelines, and language-agnostic JSON stdin/stdout integration | [CLI](#cli-json-stdinstdout) |
| **Python & Jupyter** | `assign`, `select`, `smt`, `reachable` and `least_costs` for scripts and notebooks, from Python 3.10 | [python/README.md](python/README.md) |
| **DuckDB & graph analytics** | SQL/Parquet/SBOM ingestion paired with certified Ergodis Datalog reachability | [Live SBOM demo](https://tavisrudd.github.io/ergodis/demos/real-dependencies) · [Datalog certificates](docs/datalog-certificates.md) |
| **Lean 4 backend (`Ergodis` / `WeightedRules`)** | Zero-Mathlib `ergodis_solve` & `by ergodis` tactic (`lean/core/`) plus Mathlib proofs (`lean/`) | [lean/README.md](lean/README.md) |
| **Dense binary certificates** | High-throughput native/WASM binary framing with zero JSON on the hot path | [Dense certificate formats](#dense-binary-certificate-formats) |

### Rust library

Ergodis requires **Rust 1.95.0** (pinned in `rust-toolchain.toml`, selected
automatically by `rustup`) or the repository's [Nix flake](docs/getting-started.md#option-2-use-the-pinned-nix-flake).
Add the solver, or only the checkers, from crates.io:

```toml
[dependencies]
# The solver, without the parts that only the command needs
ergodis = { version = "0.3", default-features = false }
# Or the checkers of `ergodis-verify`, without the solver
ergodis-verify = "0.3"
```

`features = ["rules"]` adds `rule_io`, which solves rules over facts, and
`features = ["parallel"]` adds threads. SMT-LIB scripts and their checker are in the
crate `ergodis-ufidl`. In a checkout, `cargo run --release --example library_composition`
runs a checked example and `cargo doc --all-features --open` builds the API
documentation. The `ergodis-rel-*` crates, the Datalog modules and `ergodis-runtime` are
only in the repository.

General solver and verification crates:

| Surface | Use it for |
| :--- | :--- |
| Scheduling, allocation surfaces & bounded subset sum (`ergodis`) | Capacitated scheduling, prepare-once multi-budget surfaces, weighted selection under one capacity (`allocation_surface::ScoreSurface`), and exact discrete optimization |
| Recursive logic & relational queries (`ergodis-rules`, `ergodis-rel-*`) | Positive Boolean Datalog, weighted min-plus rules, and bounded Rel evaluation with completeness proofs |
| Public SAT / CNF foundation (`ergodis-sat`) | Shared Conjunctive Normal Form (CNF) parsing and core Boolean satisfiability types |
| Independent verification (`ergodis-verify`, `ergodis-contract`) | Solver-free admission checks and certificate replay depending on neither the solver nor host runtime |
| Dense binary codecs (`ergodis-certificate-codec`) | Canonical byte-level certificate envelopes and dense result framing |
| Symmetry, quotient, orbit & span compilation (`ergodis`) | Finite-group reduction, observational quotients, and compressed ZDD support families |
| Portable runtime & browser bindings (`ergodis-runtime`, `wasm`) | Run records, offline bundles, and Web Worker execution on `wasm32` |

Specialized algebraic and domain-specific surfaces built on the same core:

| Surface | Use it for |
| :--- | :--- |
| `CostTable`, `CompositionTable`, `CompositionTower`, `SmallField` | Labelled min-sum composition, finite-field `GF(p^h)` / `GF(4)` transfer towers, and witness replay |
| `CompiledCssDistance`, `CompiledBinaryLinearCode`, `ergodis::bp_osd` | Exact bounded quantum CSS and binary linear code distance plus optimized BP-OSD search |
| Built-in domain demo models (`ergodis::applications`) | Worked distributed storage, repair-DAG, QC-LDPC, and GPU checkpoint recovery models |

### Browser / JavaScript and WebAssembly

Build and serve the local WebAssembly workspace (scheduling surfaces, recursive
Datalog with completeness proofs, shortcut checking, and bounded campaigns in
Web Workers):

```sh
nix run path:./nix#wasm-build
nix run path:./nix#serve          # http://127.0.0.1:8765/
```

See [wasm/README.md](wasm/README.md) for the JavaScript Worker clients
(`DatalogClient`, `RecursiveSession`, `CampaignSession`, `AllocationKernel`).

### CLI (JSON stdin/stdout)

[Install the `ergodis` command](#first-solve), build it as below, or run it from a
checkout with `cargo run --release --features parallel --bin ergodis -- ...` or
`nix run path:./nix -- ...`. `smt` reads and answers SMT-LIB scripts. The other
subcommands that solve a problem read JSON from `--input FILE` or `--input -`
(standard input) and write JSON to standard output. `assign`, `select`, `reachable`,
`least-costs` and `smt` also take the file as `ergodis assign FILE`:

```sh
git clone https://github.com/tavisrudd/ergodis.git
cd ergodis
cargo build --release --features parallel --bin ergodis

# Every fact that follows from rules
./target/release/ergodis reachable examples/data/reachable.json

# The greatest value within each of two budgets
./target/release/ergodis select examples/data/select.json

# A storage repair schedule, one of the bundled domain examples
./target/release/ergodis demo-app --input examples/data/repair-dag.json
```

| Command | Purpose |
| :--- | :--- |
| `schedule` | Assign at most one option to each demand within resource capacities, maximizing the number of demands assigned (`--parallel`, `--max-work`, `--timeout`) |
| `assign` | The same problem with `jobs` for `families`, options named by position, and errors that name each mistake's place (`--max-work`, `--timeout`, `--threads`, `--error-format`) |
| `select` | Choose at most one option per group for the best value within one budget, for one or many budgets, with checked optimality certificates (`--no-check`) |
| `smt` | Run an SMT-LIB 2 script over integers and uninterpreted functions (`QF_UFLIA`), checking each answer's certificate; `ergodis smt FILE` or `--input FILE` (`--timeout`, `--threads`, `--format`, `--error-format`; [guide](docs/smt.md)) |
| `reachable` | Find every fact that follows from rules such as `path(x, z) :- path(x, y), edge(y, z).`, with a checked certificate ([guide](docs/rules.md)) |
| `least-costs` | Find the least cost of every such fact, for example distances ([guide](docs/rules.md)) |
| `rules-cert` | Evaluate a finite weighted/Boolean rule program and emit a checked certificate (`--support`) |
| `demo-app` | Run bundled domain case-study models ([see all 6 models](docs/domain-case-studies.md#run-the-bundled-demo-app-examples)) |
| `compose` | Compose a labelled cost table through an outer layer (`--parallel`) |
| `transfer`, `transfer-subspace`, `transfer-tower` | Exact finite-field transfer analysis and multi-layer witness replay |
| `css-distance`, `css-distance-random`, `css-distance-shard-ledger` | Exact and randomized quantum CSS code distance and sharded ledgers ([guide](docs/css-distance.md)) |
| `css-automorphism`, `css-isomorphism` | Check proposed coordinate symmetries and transport exact verdicts |
| `binary-linear-distance` | Exact binary linear code weight |
| `hall`, `verify-hall` | Decide a bipartite Hall restriction graph, giving a matching or an exact obstruction, and replay its certificate; at most 16777216 vertices on each side and a 1 GiB adjacency matrix, refused before the adjacency matrix is allocated |

Run `ergodis <command> --help` for options. Example inputs are in
[`examples/data/`](https://github.com/tavisrudd/ergodis/tree/main/examples/data) of
the repository; the installed packages do not contain them. See [Getting started and testing guide](docs/getting-started.md)
for pure-Cargo vs. Nix setup and feature flags.

### Python, Jupyter, DuckDB, and Lean 4

- **Python & Jupyter:** `ergodis.assign`, `select`, `smt`, `reachable` and
  `least_costs` solve one problem per call from Python 3.10 or newer; see
  [python/PYPI.md](python/PYPI.md) for an example of each.
  `nix run path:./nix#python` starts a Python session with the package ready.
  To attach external proposers to long-running campaigns, use
  `python/ergodis_client.py` and [CONTROL_PROTOCOL.md](CONTROL_PROTOCOL.md).
- **DuckDB & graph analytics:** Pair DuckDB (native or DuckDB-WASM in the
  browser) for SQL/Parquet/SBOM ingestion with Ergodis's positive Datalog and
  weighted min-plus rules (`ergodis-rules` / `ergodis-datalog-module`) for
  certified transitive reachability — proving both which nodes are affected and
  that every omitted node is unreachable.
- **Lean 4 backend (`lean/`):** `lean/core/` is a zero-Mathlib Lake package
  providing `ergodis_solve` and the `by ergodis` tactic: it reflects a Lean
  `Program` in memory, pipes it directly to `ergodis rules-cert --input -
  --support`, and kernel-checks the one-pass support certificate with zero
  added axioms. `lean/` also includes the Mathlib-backed `WeightedRules`
  convergence and incremental-replay library (see [lean/README.md](lean/README.md)).

### Dense binary certificate formats

For high-throughput native and WebAssembly pipelines, Ergodis avoids JSON on
hot paths by encoding answers, witnesses, and proofs as canonical byte-level
**dense certificates** (`ergodis-certificate-codec`) sharing one versioned
envelope and source-identity binding:

- [Dense certificate envelope](docs/dense-certificate-envelope.md) and
  [native dense output](docs/native-dense-output.md)
- [Datalog dense framing](docs/datalog-dense-framing.md)
- [Scheduling dense certificates](docs/scheduling-dense-certificates.md) and
  [dominance dense format](docs/scheduling-dominance-dense.md)
- [Subset-sum dense certificates](docs/subset-dense-certificates.md) and
  [composition dense results](docs/composition-dense-results.md)

Long-running native discovery campaigns use the optional `ergodis-plan` crate
(`native` feature), documented in [CONTROL_PROTOCOL.md](CONTROL_PROTOCOL.md).
Ordinary solves do not compile this layer or pay its search-path costs.

## Exactness, scope, and limits

- **Witnesses and checking:** An optimum, a feasible choice, and an unfinished
  search are different results. Check the selected API's status and evidence
  fields. The [checker trust-boundary matrix](docs/verification.md#checker-coverage)
  states each family's claim, input binding, refusals, and trusted components.
- **Admission:** Checked permission to use a proposed reduction applies only to
  the stated source problem and query. Restoring a saved record does not by
  itself restore admission authority; see [bounded discovery](docs/admission.md)
  and [campaign semantics](docs/campaign-semantics.md).
- **When to use Ergodis vs. another solver:** Ergodis excels when finite
  linear, quotient, symmetry, span, syndrome, orbit, or repeated-interface
  structure removes substantial search or amortizes preparation across queries.
  When arbitrary side constraints, continuous variables, or strong linear
  relaxations dominate, CP-SAT, MILP, flow, or decision-diagram solvers may
  remain the better tool. See [OPTIMIZATION.md](OPTIMIZATION.md#scope-and-limits)
  for detailed crossover criteria.
- **Companion paper:** [Exact Compositional Transfer of Bounded Linear Recovery](https://github.com/tavisrudd/compositional-recovery)
  proves the labelled composition and transfer laws from which the recovery
  compiler is derived. The Python code in `python/` is an independent reference
  and evidence layer, not the production solver.

## Documentation map

- [Getting started and testing guide](docs/getting-started.md) — Cargo and Nix builds, feature flags, and troubleshooting.
- [AI agent cheatsheet](docs/agent-guide.md) — Routing table, JSON stdin/stdout templates, proposer-verifier loops, and pitfalls for AI agents.
- [Datalog & optimization for IDEs and formal methods](docs/datalog-and-ide-analysis.md) — Browser-native Datalog, shortest blame paths, completeness proofs, and pairing with Z3.
- [How refinement-type obligations are checked](docs/refinement-checking.md) — From a Liquid-style verification condition to a `QF_UFLIA` problem, the two solver paths, and how their certificates are checked.
- [Tailoring Ergodis to specialized domains](docs/domain-case-studies.md) — Domain case studies and bundled `ergodis demo-app` models.
- [Documentation index](docs/README.md) — Complete task-oriented index of all reference guides.
- [Component guide (DESIGN.md)](DESIGN.md) — Workspace crate boundaries and trust model.
- [Optimization guide (OPTIMIZATION.md)](OPTIMIZATION.md) — Mathematical model starting from a two-state example.
- [Benchmarks (BENCHMARKS.md)](BENCHMARKS.md) — Wins, losses, controls, and replay commands.
- [CSS & binary linear distance](docs/css-distance.md) — Quantum LDPC exact distance, symmetry verification, and sharding.
- [Browser guide (wasm/README.md)](wasm/README.md) and [Local workspace server](docs/local-workspace.md).
- [Python guide (python/README.md)](python/README.md) and [Control protocol](CONTROL_PROTOCOL.md).

## Support and contributing

Report bugs and suggest features in the
[issue tracker](https://github.com/tavisrudd/ergodis/issues). Pull requests are
not accepted; [CONTRIBUTING.md](CONTRIBUTING.md) explains why and what makes a
report useful. Report vulnerabilities privately, as [SECURITY.md](SECURITY.md)
describes. [CHANGELOG.md](CHANGELOG.md) lists what each release changed.

## Citing ergodis

Cite Ergodis with the DOI
[10.5281/zenodo.25213412](https://doi.org/10.5281/zenodo.25213412), which covers all
versions. [CITATION.cff](CITATION.cff) has the metadata.

## License

Copyright (C) 2026 Tavis Rudd <tavis@damnsimple.com>.

ergodis is distributed under the GNU Affero General Public License, version
3.0 (AGPL-3.0); see [LICENSE](LICENSE). Contact Tavis Rudd at
<tavis@damnsimple.com> for commercial licensing.
