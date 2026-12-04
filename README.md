# ergodis

**Exact algebraic optimization with adaptive discovery of useful structure.**

Ergodis compiles structured finite optimization problems — linear recovery,
capacitated repair scheduling, finite-field and quotient search, exact quantum
Calderbank--Shor--Steane (CSS) code distance, and finite weighted or Boolean
Datalog rules — into exact solvers that reconstruct original-space witnesses.
**Evolve** searches for structure-preserving reductions within supported
families, and an independent checker establishes what a proposed change
preserves before it may restrict an exact search.

> **Try it in your browser (no install):**
> **[Live interactive web demo](https://tavisrudd.github.io/ergodis/)** — runs
> compiled Ergodis WebAssembly (WASM) solvers, certificate checkers, and
> multi-threaded search races locally in your browser.

![Discovery, checking and exact execution in Ergodis](docs/discovery.svg)

## Quickstart (60 seconds)

Ergodis requires **Rust 1.95.0** (pinned in `rust-toolchain.toml`, selected
automatically by `rustup`) or the repository's [Nix flake](docs/getting-started.md#option-2-use-the-pinned-nix-flake).

```sh
git clone https://github.com/tavisrudd/ergodis.git
cd ergodis

# Run a bundled capacitated repair-scheduling example
cargo run --release -- schedule --input examples/data/schedule.json
```

The command reads JSON (or `--input -` from standard input) and writes the exact
assignment, aggregate loads, selected backend, and work counters to standard
output:

```json
{
  "repaired_count": 2,
  "complete": true,
  "assignment": [
    { "demand": 0, "loads": [0, 1] },
    { "demand": 1, "loads": [1, 0] }
  ],
  "total_loads": [1, 1],
  "backend": "dense-lattice",
  "transitions_examined": 8
}
```

Or try the local workspace web server with Nix:

```sh
nix run path:./nix#wasm-build
nix run path:./nix#serve          # http://127.0.0.1:8765/
```

See the [Getting started and testing guide](docs/getting-started.md) for
pure-Cargo vs. Nix setup, Cargo feature flags, and test commands.

## Try a supported workflow

| Your task | Start here | What to expect |
| :--- | :--- | :--- |
| Explore Ergodis without installing | [Live web demo](https://tavisrudd.github.io/ergodis/) or [browser guide](wasm/README.md) | Storage repair, capacity surfaces, shortcut checking, Datalog certificates, and Evolve races locally in WebAssembly |
| Run the local web workspace | [Local workspace server](docs/local-workspace.md) | Every browser page, native campaign views, and site extensions on one local port |
| Combine local choices into a global minimum | [Rust library example](#use-as-a-rust-library) | Compile a labelled cost table and recover minimizing local choices |
| Recover data through coded blocks or schedule repairs | [CLI workflows](#cli-commands) | Exact recovery costs, assignments, and concrete helper witnesses from JSON inputs |
| Prove exact quantum CSS or binary linear code distance | [CSS & binary linear distance](docs/css-distance.md) | Exhaustive connected-support search, symmetry verification, sharded ledgers, and randomized witness finders |
| Evaluate finite recursive rules and Datalog | [Rule contracts](docs/rule-contract.md) and [Datalog certificates](docs/datalog-certificates.md) | Reachability or bounded nonnegative costs with independent certificate checking |
| Call exact finite-field primitives from Python | [Python guide](python/README.md) | Typed Python 3.14+ client over a persistent `ergodis-rpc` worker |

## Use as a Rust library

The `ergodis` crate is the primary integration surface. The `ergodis` CLI calls
the same public APIs.

```toml
[dependencies]
ergodis = { git = "https://github.com/tavisrudd/ergodis" }
```

Enable `features = ["parallel"]` when independent subproblems are large enough
to benefit from Rayon. Sequential execution remains available and avoids
parallel setup cost on small instances.

This example compiles a binary two-block cost table and queries an exact cost
with its minimizing local labels:

```rust
use ergodis::{CompositionTable, CostTable, Matrix};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let zero = Matrix::new::<2>(1, 1, vec![0])?;
    let one = Matrix::new::<2>(1, 1, vec![1])?;
    let inner = CostTable::from_entries::<2>(
        1,
        1,
        [(zero, 0), (one.clone(), 1)],
    )?;
    let blocks = [one.clone(), one.clone()];
    let compiled = CompositionTable::compose::<2>(&blocks, &inner)?;
    let answer = compiled.answer::<2>(&one)?.expect("reachable label");

    assert_eq!(answer.cost, 1);
    assert_eq!(answer.local_labels.len(), 2);
    Ok(())
}
```

Run the checked version with `cargo run --release --example library_composition`,
or generate complete API documentation with `cargo doc --all-features --open`.

### Main library surfaces

| API | Use it for |
| :--- | :--- |
| `CostTable`, `CompositionTable`, `CompositionTower` | Labelled min--sum composition and expanded tower witnesses |
| `compile_binary_*`, `confinement_*`, `RankOneProbeCache`, `RankBoundedContextCache` | Recovery profiles, confinement certificates, and budget-aware context caches |
| Scheduler functions and workspaces | Capacitated and coefficient-weighted simultaneous recovery |
| Span, orbit, incidence, and projective modules | Compiled finite-field and symmetry-reduced search (`GeneratedSpanTable::build_bounded` fails closed with `SpanError::ResourceLimit`) |
| `SmallField`, `Matrix::null_space_*` | Runtime `GF(p^h)` arithmetic and field-presentation-bound kernels |
| `CompiledBinaryLinearCode` | Exact minimum nonzero weight for small-rank binary row spaces |
| Binary commutant and invariant-split compiler | Verified module blocks beyond coordinate-orbit reduction |
| `CompiledCssDistance`, `ergodis::bp_osd` | Exact bounded CSS distance and allocation-free BP-OSD candidate search |
| `compile_dense_fibres`, `verify_dense_fibres` | Bounded CSR fibre indexing separating `FibreRepresentative` from `ExhaustiveFibre` |
| Feature DAG, group aggregation, bounded subset sum | Replayable theorem-search coordinates and exact finite templates |
| Application types and functions | Worked storage, sparse-code, and dependent-task models |

The crate is at version `0.1.0`; lower-level interfaces may still evolve. Prime
fields are statically dispatched (`Prime<P>` rejects composite or zero moduli
at compile time), and canonical polynomial-basis `GF(4)` is supported by the
public composition and transfer paths.

### Symmetry and quotient readouts

Keeping an optimal representative does not guarantee retaining every solution or
its multiplicity. Check the preserved readout of each API family before relying
on counts:

| API family | Preserved readout and original witness | Count status |
| :--- | :--- | :--- |
| [Orbit product and meet-in-the-middle search](src/orbit.rs) | Existence under residue/total constraints; returns one original option label per family | No solution count or objective |
| [Ternary and integer affine compilation](src/orbit_compile.rs) | Equivalent constraints on the same option-index tuples; precheck alone does not establish feasibility | Assignment bijection (duplicate options retained); no counting API |
| [Nonempty-support anchors](src/semantic_symmetry.rs) | Existence and minimum cost when feasibility, cost, and nonempty support obey the action | No counting API; orbit sizes are not multiplicities |
| [Observational](src/observational.rs) and [group-action](src/group_action.rs) quotients | Observations and descended context paths with concrete class representatives | Observational equivalence does not imply equal state counts |
| [CSS coordinate anchoring](src/css_distance.rs) | Verified permutations preserve physical kernel, logical-zero subspace, and support weight; complete anchor search preserves bounded minimum distance | Orbit sizes and visited-support counts are not solution counts |

## CLI commands

Install the CLI locally with `cargo install --path . --features parallel`, or
run it directly with `cargo run --release -- ...` or `nix run path:./nix -- ...`.

| Command | Purpose |
| :--- | :--- |
| `compose` | Compose an existing labelled cost table through one outer layer (`--parallel`) |
| `transfer` | Derive exact rank-one transfer data from represented inner encoders |
| `transfer-subspace` | Analyze an explicit normalized target subspace of arbitrary rank |
| `transfer-tower` | Compile through several layers and replay coefficient witnesses (`--parallel`) |
| `schedule` | Optimize alternative recovery systems under resource capacities (`--parallel`) |
| `application` | Run a tagged storage, repair-DAG, QC-LDPC, vector, or GPU recovery model |
| `css-distance` | Exact bounded-distance exhaustion for sparse CSS quantum codes ([guide](docs/css-distance.md)) |
| `css-distance-random` | Parallel QDistRnd/OSD randomized upper-bound witness finder (requires `parallel`) |
| `css-distance-shard-ledger` | Verify and combine sharded `css-distance` records into a coverage manifest |
| `css-automorphism`, `css-isomorphism` | Check proposed coordinate symmetries and transport exact verdicts |
| `binary-linear-distance` | Exact minimum nonzero weight for small-rank binary linear codes |
| `hall`, `verify-hall` | Solve and independently verify bounded Hall projective-plane instances |

Run `ergodis <command> --help` for options. Bundled JSON inputs live in
`examples/data/`:

```sh
# Equal scalar recovery costs, different exact GF(4) transfer costs
ergodis transfer --input examples/data/f4-scalar-separation.json

# Arbitrary-rank target subspace analysis and replay
ergodis transfer-subspace --input examples/data/transfer-subspace.json

# Multi-layer composition with parallel workers
ergodis transfer-tower --input examples/data/transfer-tower.json --parallel --threads 8

# Built-in application examples
ergodis application --input examples/data/ceph-repair.json
ergodis application --input examples/data/azure-repair-batch.json
ergodis application --input examples/data/repair-dag.json
ergodis application --input examples/data/qc-ldpc-search.json
ergodis application --input examples/data/vector-repair.json
ergodis application --input examples/data/gpu-checkpoint-recovery.json
```

### Built-in application models

| Input `kind` | Exact question | Principal reduction |
| :--- | :--- | :--- |
| `ceph-xor` | List every minimal repair set in distributed storage | Shared decision graph for set families |
| `azure-lrc` | Serve the most losses within domain capacities | Six recurring load types and capacity bounds |
| `repair-dag` | Finish dependent repair tasks in the fewest capacity-safe slots | Equivalent ready-task sets plus capacity search |
| `qc-ldpc` | Find a small failure-causing pattern in a repeated sparse code | Cyclic symmetry and graph components |
| `vector-repair` | Find the fewest physical nodes whose symbols span the target | Merge identical generated node spans |
| `gpu-checkpoint` | Assign helpers without overloading nodes or rack links | Aggregate capacities, then construct the witness |

Long-running native discovery campaigns use the optional `ergodis-plan` crate
(`native` feature), documented in [CONTROL_PROTOCOL.md](CONTROL_PROTOCOL.md).
Ordinary solves do not compile this layer or pay its search-path costs.

## Performance highlights

These are bounded exact comparisons, not universal solver rankings. Every
control reproduces the same exact support family, optimum, or feasibility
verdict; timing includes input or model construction. These rows measure the
listed implementations and controls, not Evolve's discovery cost.

| Workload | Scale | Cold wall/solve (`ergodis / control`) | Cold speedup | Warm-batch wall/solve | Warm speedup |
| :--- | :--- | :--- | ---: | :--- | ---: |
| Ceph XOR support family | 8 diamonds, 256 minimal supports | 3.014 / 101.628 ms | 33.71x | 0.547 / 12.598 ms | 22.94x |
| Represented GF(4) tower | depth 6, fanout 4; 4,096 leaves | 4.559 ms / >400 s | >87,743.5x | 1.109 ms / >50 s | >45,103.0x |
| Published Hamming-outer LRC | binary `[4095,2718,6;2]` | 442.573 ms / 270.939 s | 657.88x | 254.452 ms / >50 s | >196.50x |
| GPU MDS checkpoint recovery | 10,000 shards, 6,000 data, 64 failures | 3.803 / 393.213 ms | 102.42x | 0.682 / 70.449 ms | 103.23x |

Cold samples run one solve per fresh process; warm-batch samples run eight
solves per fresh process on both sides and divide external wall time by eight.
See [BENCHMARKS.md](BENCHMARKS.md) for all comparison tables (including where
Ergodis loses), peak RSS, protocols, and exact replay commands. Raw samples and
summaries are in the companion evidence repository:
[application-readme-ab.json](https://github.com/tavisrudd/ergodis-evidence/blob/v0.1.0/evidence/application-readme-ab.json),
[application-readme-ab.raw.jsonl](https://github.com/tavisrudd/ergodis-evidence/blob/v0.1.0/evidence/application-readme-ab.raw.jsonl),
[application-long-cold.json](https://github.com/tavisrudd/ergodis-evidence/blob/v0.1.0/evidence/application-long-cold.json),
[application-long-cold.raw.jsonl](https://github.com/tavisrudd/ergodis-evidence/blob/v0.1.0/evidence/application-long-cold.raw.jsonl),
[application-long-warm.json](https://github.com/tavisrudd/ergodis-evidence/blob/v0.1.0/evidence/application-long-warm.json), and
[application-long-warm.raw.jsonl](https://github.com/tavisrudd/ergodis-evidence/blob/v0.1.0/evidence/application-long-warm.raw.jsonl).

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
- [Documentation index](docs/README.md) — Complete task-oriented index of all reference guides.
- [Component guide (DESIGN.md)](DESIGN.md) — Workspace crate boundaries and trust model.
- [Optimization guide (OPTIMIZATION.md)](OPTIMIZATION.md) — Mathematical model starting from a two-state example.
- [Benchmarks (BENCHMARKS.md)](BENCHMARKS.md) — Wins, losses, controls, and replay commands.
- [CSS & binary linear distance](docs/css-distance.md) — Quantum LDPC exact distance, symmetry verification, and sharding.
- [Browser guide (wasm/README.md)](wasm/README.md) and [Local workspace server](docs/local-workspace.md).
- [Python guide (python/README.md)](python/README.md) and [Control protocol](CONTROL_PROTOCOL.md).

## Validate

Using the repository Nix toolchain:

```sh
nix run path:./nix#check
```

Or directly with Rust 1.95.0 and Python 3:

```sh
cargo fmt --check
cargo test --locked --all-features
```

Builds and tests are validated on Linux x86-64; see the
[platform support table](docs/dev/platform-support.md) for tested commands and
target-specific restrictions.

## License

Copyright (C) 2026 Tavis Rudd <tavis@damnsimple.com>.

ergodis is distributed under the GNU Affero General Public License, version
3.0 (AGPL-3.0); see [LICENSE](LICENSE). Contact Tavis Rudd at
<tavis@damnsimple.com> for commercial licensing.
