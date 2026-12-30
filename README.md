# ergodis

**An exact, structure-compiling solver and reasoning engine in Rust, with independent verification.**

`v0.4.0` · `Python 3.10+` · `Node.js 20.19+` · `Rust 1.95.0` · `AGPL-3.0` ([commercial licensing](#license))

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

- **Rules over facts:** what follows from a set of rules, and at what least cost
  (Datalog).
- **Logic:** whether statements about integers and functions can all hold (SMT-LIB
  `QF_UFLIA`).
- **Choices:** which options are worth most within a budget, and which jobs fit
  limited resources.
- **Structured problems:** parity, pigeonhole and clique formulas in SAT, storage
  repair, and the exact distance of quantum and linear codes.

Before it searches, Ergodis looks for structure: symmetries, linear relations,
repeated blocks, and work that many queries share. Problems that have it can be solved
much faster than by a general solver ([measurements](#performance-highlights)). For
problems without it, use Gurobi, CP-SAT, Z3 or Kissat.

For `select`, `reachable`, `least-costs`, the formulas that `sat` decides, and the `sat`
and `unsat` answers of `smt`, Ergodis makes a certificate, and a checker must accept it
before you see the answer. The checker uses none of the search code, but it shares the
code that reads the problem. The commands `select` and `smt` skip this with
`--no-check`. `assign` and `schedule` give no certificate. [Independent
verification](docs/verification.md) says what each checker proves.

**Evolve** searches for shortcuts, such as a symmetry or a smaller representation,
and takes proposals from other programs. An exact solve uses a shortcut only after a
checker has proved that it keeps the answer. A wrong shortcut can be refuted with a
counterexample.

![Flatten-and-search vs. structure compilation in Ergodis](docs/philosophy.svg)

## How Ergodis compares to other tools

| Capability                                           | Ergodis                                | Gurobi / HiGHS (MILP)   | OR-Tools (CP-SAT)     | Z3 (SMT)                | Kissat / CMS (SAT)         | Soufflé (Datalog)    | DuckDB (SQL)          |
| :--------------------------------------------------- | :------------------------------------: | :---------------------: | :-------------------: | :---------------------: | :------------------------: | :------------------: | :-------------------: |
| Recursive rules over facts (Datalog, least costs)    | ✓                                      | —                       | —                     | ◐                       | —                          | ✓                    | ◐                     |
| Structured SAT, parity & constraint solving          | ✓                                      | —                       | ◐                     | ✓                       | ✓                          | —                    | —                     |
| Discrete optimization & resource scheduling          | ✓                                      | ✓                       | ✓                     | ◐                       | —                          | —                    | —                     |
| Compiles symmetries, spans & quotients up front      | ✓                                      | ◐                       | ◐                     | —                       | —                          | —                    | —                     |
| Prepare-once, query-many budget surfaces             | ✓                                      | —                       | —                     | —                       | —                          | —                    | —                     |
| Checked adaptive shortcut discovery (Evolve)         | ✓                                      | —                       | —                     | —                       | —                          | —                    | —                     |
| Solver-free certificates (incl. completeness)        | ✓                                      | —                       | —                     | ◐                       | ✓ (UNSAT)                  | —                    | —                     |
| Continuous variables & arbitrary side constraints    | —                                      | ✓                       | ◐ integers only       | ✓                       | —                          | —                    | —                     |
| Any SAT formula (general CNF)                        | —                                      | ◐                       | ◐                     | ✓                       | ✓                          | —                    | —                     |
| **Capability**                                       | **Ergodis**                            | **Gurobi / HiGHS (MILP)**| **OR-Tools (CP-SAT)** | **Z3 (SMT)**            | **Kissat / CMS (SAT)**     | **Soufflé (Datalog)**| **DuckDB (SQL)**      |
| In-browser WebAssembly build (gzip-compressed .wasm) | ✓ 0.77 MB¹                             | ◐ HiGHS 1.35 MB²        | ◐ community, 2.65 MB³ | ✓ 9.27 MB               | ◐ community CMS, 4.31 MB⁴  | ◐ source build only⁵ | ✓ 7.64 MB             |
| Callable as a Lean 4 tactic, proof checked by Lean   | ✓ weighted rules⁶                      | —                       | —                     | —⁷                      | —⁸                         | —                    | —                     |
| Returns a proof or certificate                       | ✓ certificates, VeriPB⁹                | —                       | ◐ LRAT, pure SAT¹⁰    | ✓ proof objects, DRAT   | ✓ DRAT / XLRUP¹¹           | ◐ provenance trees   | —                     |
| Input formats read                                   | ✓ JSON, SMT-LIB 2, DIMACS¹²            | ✓ MPS, LP               | ✓ protobuf            | ✓ SMT-LIB 2             | ✓ DIMACS                   | ✓ Datalog            | ✓ SQL                 |
| Incremental solving                                  | ✓ SMT push/pop, Datalog warm start     | ✓ warm start            | ◐ assumptions, hints  | ✓ push/pop, assumptions | ◐ CMS assumptions          | —                    | —                     |
| Multi-core parallel search                           | ✓ Datalog, SMT, scheduling, codes¹³    | ✓ Gurobi; HiGHS limited | ✓ worker portfolio    | ◐ off by default        | ◐ CMS threads              | ✓ `-j`               | ✓                     |
| Optimization objectives                              | ✓ least cost, best value, count        | ✓ linear, quadratic     | ✓ linear              | ✓ MaxSMT                | —                          | —                    | —                     |
| Licence                                              | AGPL-3.0 / commercial                  | proprietary / MIT       | Apache-2.0            | MIT                     | MIT                        | UPL-1.0              | MIT                   |
| Language bindings                                    | Rust, Python, JS, Lean                 | C, Python, others       | C++, Python, Java, C# | C, Python, JS, others   | C, C++, Python             | C++, CLI             | C, Python, JS, others |

Legend: `✓` primary strength · `◐` partial or via generic encoding · `—` outside
scope (use the general solver directly).

Notes. Sizes are gzip-compressed (`gzip -9`) `.wasm` files measured in December 2026. ¹
The browser package; the Datalog provider module loads separately (0.52 MB). ² `highs`
on npm, listed in the HiGHS documentation; Gurobi has none. ³ `or-tools-wasm` on npm,
not published by Google. ⁴ `@sudoku-studio/cryptominisat` on npm; no Kissat build found.
⁵ An interpreter-only Emscripten build exists in the Soufflé repository; releases do not
ship it. ⁶ `by ergodis` closes weighted-rule goals by kernel-checking a support
certificate. ⁷ lean-smt replays cvc5 proofs; lean-auto calls Z3 without Lean-checked
proofs. ⁸ Lean's `bv_decide` checks LRAT proofs from CaDiCaL. ⁹ `reachable` and
`least-costs` print one, `smt` writes them with `--dense-out`, `sat --proof` writes a
VeriPB proof, which the verified checker CakePB reads ([how](docs/sat-proofs.md));
[what each command checks](docs/verification.md). ¹⁰ Only for pure SAT models. ¹¹
Kissat writes DRAT; CryptoMiniSat writes XLRUP. ¹² SMT-LIB 2 covers
`QF_UFLIA`/`QF_UFIDL`; `ergodis sat` solves parity, pigeonhole and clique formulas in DIMACS CNF. ¹³
Datalog, SMT, scheduling, allocation tables, composition, transfer towers and code
distance; in Rust, all but SMT need the `parallel` feature. The browser package runs on
one thread.

See [DESIGN.md](DESIGN.md) for the four-layer architecture diagram and trust
boundary (`ergodis-verify` is a small Rust trusted computing base (TCB)
depending only on `ergodis-contract`, with zero solver or host dependencies),
and [BENCHMARKS.md](BENCHMARKS.md) for measured head-to-head comparisons (wins
and losses) against these tools.

## Try a supported workflow

| Your task | Start here | What to expect |
| :--- | :--- | :--- |
| Explore Ergodis without installing | [Live web demo](https://tavisrudd.github.io/ergodis/) or [browser guide](wasm/README.md) | Scheduling surfaces, Datalog completeness proofs, shortcut checking, and Evolve races locally in WebAssembly |
| Find what follows from rules (Datalog) | [Rules over facts](docs/rules.md) and [Datalog certificates](docs/datalog-certificates.md) | Reachability, policy audits and least costs, with checked certificates that no fact is missing |
| Check statements about integers and functions | [SMT-LIB scripts](docs/smt.md) | `sat` with a model, `unsat` or `unknown` for each check |
| Choose within a budget, or assign jobs to limited resources | [Allocation guide](docs/allocation-specializations.md) | The best choice for each of many budgets, with a checked certificate, or a plan with the most jobs, without one |
| Use Ergodis from AI agents or training loops | [AI agent cheatsheet](docs/agent-guide.md) | Routing table, proposer-verifier loops, counterexample feedback, and language-agnostic CLI templates |
| Build interactive IDEs, refinement-type checkers, or model checkers | [IDEs & formal methods guide](docs/datalog-and-ide-analysis.md) | Browser-native Datalog slicing, `QF_UFLIA` Liquid refinement types and checked SMT-LIB 2 solving (`ergodis-ufidl`), finite-state safety checking, shortest blame paths, and pairing with Z3 |
| Use Ergodis in computational mathematics research | [Computational math guide](docs/computational-mathematics.md) | Producer/verifier supplements, independent `F_2` rank replays with PARI/GP, and Lean 4 proof export |
| Specialized algebraic & domain case studies | [Tailoring Ergodis to domains](docs/domain-case-studies.md) and [CSS distance](docs/css-distance.md) | Storage repair, GPU recovery, supply-chain audits, and exact quantum LDPC code distance |

## Performance highlights

Each row compares exact answers to the same problem. Most of these problems have
structure that Ergodis uses. The time that Evolve needs to discover a method is not
included.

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

**Where Ergodis loses:**

- **SMT-LIB `QF_UFLIA`:** In 10 s for each of the 659 files, Z3 decides 606 with proofs
  and 614 without, and Ergodis 580. Against Z3 with proofs, the difference is 24 Certora
  files, with integers beyond 64 bits, and 2 `wisas` files. Of the files that Ergodis
  decides, Z3 is faster on 67, most of them `wisas`. Counting an undecided file as 20 s,
  the average is 1.758 s for Z3 and 2.427 s for Ergodis. The most memory Ergodis used was
  2.0 GiB, against 0.5 GiB for Z3. The Ergodis times are interim: they were taken three
  days after Z3's, on the same processor.
- **General CNF:** Ergodis has no general SAT search. Its SAT comparison
  covers only parity and clique formulas its examples decide; for general
  CNF, including random 3-SAT, use Kissat, CaDiCaL or CryptoMiniSat.
- **Packing many jobs onto equal machines:** `ergodis assign` and `schedule` finish
  most problems in which only some of the jobs fit and each needs more than one
  resource, such as processors and memory. They can still run without finishing,
  mostly when the best plan has fewer jobs than the solver's bound allows, or when
  there are thousands of jobs. Try CP-SAT for such problems, or give `assign` a
  `--timeout`: it then prints the best plan it has found and a number of jobs that
  no plan can pass.
- **Tightly contended schedules with one budget:** On a graph of 36 tasks, CP-SAT
  took 48.1 ms and Ergodis 111.6 ms in September 2026. The search has changed since
  and has not been timed again.
- **Datalog:** Ergodis uses more memory than Soufflé on 11 of the 13 smaller inputs. On
  one thread, Soufflé is faster at four of the six sizes of the access audit.

[BENCHMARKS.md](BENCHMARKS.md) has the full tables, the methods, the evidence and the
commands to repeat them, and lists [more losses](BENCHMARKS.md#where-it-loses).

## Modes of use

The same solver runs natively and in WebAssembly. The browser and npm builds use one
thread and have no time limit option.

### Rust library

Ergodis needs Rust 1.95.0. Add the solver, or only the checkers, from crates.io:

```toml
[dependencies]
# The solver, without the parts that only the command needs
ergodis = { version = "0.3", default-features = false }
# Or the checkers of `ergodis-verify`, without the solver
ergodis-verify = "0.3"
```

`features = ["rules"]` adds `rule_io`, which solves rules over facts, and
`features = ["parallel"]` adds threads. SMT-LIB scripts and their checker are in the
crate `ergodis-ufidl`. In a checkout, where `rustup` selects the right Rust by itself,
`cargo run --release --example library_composition` runs a checked example and
`cargo doc --all-features --open` builds the API documentation. The `ergodis-rel-*`
crates, the Datalog modules and `ergodis-runtime` are only in the repository.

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
`nix run path:./nix -- ...`. `smt` reads and answers SMT-LIB scripts, and `sat` formulas in
DIMACS CNF. The other subcommands that solve a problem read JSON from `--input FILE` or
`--input -` (standard input) and write JSON to standard output. `assign`, `select`,
`reachable`, `least-costs`, `sat` and `smt` also take the file as `ergodis assign FILE`:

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
| `sat` | Solve a parity formula in DIMACS CNF, or refute a pigeonhole or clique formula, and check the answer; for other formulas it prints `s UNKNOWN`, so use a general SAT solver such as Kissat or CaDiCaL (`--proof`, `--error-format`; [guide](docs/getting-started.md#solve-a-parity-pigeonhole-or-clique-formula)) |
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
  that every omitted node is unreachable
  ([demo](https://tavisrudd.github.io/ergodis/demos/real-dependencies)).
- **Lean 4 backend (`lean/`):** `lean/core/` is a zero-Mathlib Lake package
  providing `ergodis_solve` and the `by ergodis` tactic: it reflects a Lean
  `Program` in memory, pipes it directly to `ergodis rules-cert --input -
  --support`, and kernel-checks the one-pass support certificate with zero
  added axioms. `lean/` also includes the Mathlib-backed `WeightedRules`
  convergence and incremental-replay library (see [lean/README.md](lean/README.md)).

## Exactness, scope, and limits

- **Read the status of an answer.** An optimum, a plan that merely fits and an
  unfinished search are different results.
  [Independent verification](docs/verification.md) says what is proved for each.
- **When to use another solver:** Continuous variables, arbitrary side constraints and
  strong linear relaxations suit CP-SAT, MILP or flow solvers better. See
  [OPTIMIZATION.md](OPTIMIZATION.md#scope-and-limits).
- **Companion paper:** [Exact Compositional Transfer of Bounded Linear Recovery](https://github.com/tavisrudd/compositional-recovery)
  proves the labelled composition and transfer laws from which the recovery
  compiler is derived. The Python code in `python/` is an independent reference
  and evidence layer, not the production solver.

The [documentation index](docs/README.md) lists every guide.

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
