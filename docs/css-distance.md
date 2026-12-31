# Exact CSS and binary linear code distance

Ergodis provides exact bounded-distance search, symmetry verification, shard
accounting, and randomized witness-finding tools for Calderbank--Shor--Steane
(CSS) quantum codes and small-rank binary linear codes.

## Build requirements

Large portfolio instances require the `large-css` and `parallel` features:

```sh
cargo build --release --features large-css,parallel --bin ergodis
```

Without `large-css`, `ergodis css-distance` rejects instances above 384
coordinates or physical rank 192; without `parallel`, `--threads` cannot exceed
one.

For multi-hour proof campaigns, the opt-in `campaign` profile retains release
optimization while enabling integer overflow checks:

```sh
cargo build --profile campaign --features large-css,parallel --bin ergodis
```

Ordinary application and benchmark builds use `release`; campaign evidence
should record which profile produced the executable.

## Exact CSS distance (`css-distance`)

```sh
ergodis css-distance --input - <<'EOF'
{
  "label": "five coordinates",
  "coordinate_count": 5,
  "physical_checks": [[0, 1, 2]],
  "logical_observations": [[3]],
  "maximum_weight": 4,
  "anchors": [0, 1, 2, 3, 4]
}
EOF
```

Each check and each observation lists the coordinates it contains, counted from 0.
The distance is the least number of coordinates that meet every check evenly and at
least one observation oddly: here it is 1, by coordinate 3 alone. `maximum_weight` is
the largest weight to search, and is required also when `--maximum-weight` is given.

**The answer is only as complete as `anchors`.** The search looks at supports that
contain an anchor and does not check that the anchors suffice. The output says so
with `"anchor_verification": "trusted-input"`, and its `"complete"` and `"global"`
take the anchors as given. With `"anchors": []` or `[0]`, the example above reports
`"distance": null`, which is wrong. A list of every coordinate is always
right. A shorter list is right when the code has symmetries and the list holds one
coordinate of each orbit; [`css-automorphism`](#automorphisms-css-automorphism)
finds such a list and checks it.

`ergodis css-distance` consumes sparse physical checks, logical observations,
coordinate-orbit anchors, and an optional incumbent support. It
independently replays the incumbent and exhaustively closes every smaller
connected-support class to prove a lower bound. This connected-support approach
follows the irreducible-cluster verification lineage of Dumer, Kovalev, and
Pryadko ([arXiv:1611.07164v1](https://arxiv.org/abs/1611.07164v1)).

Key flags and behavior:

- `--rounds` reuses the compiled residual-syndrome filters.
- `--evidence` writes one create-only JSONL record.
- `--compiled-out` creates a versioned, checksummed filter artifact, and
  `--compiled-in` reloads it only when its cryptographic source fingerprint
  matches the supplied matrices. Artifact and evidence output never overwrite.
  Compatible older payloads remain readable across internal layout-width
  changes (including large-CSS version-1 migration).
- Evidence schema v7 records both the raw input-file BLAKE3 and a canonical
  semantic BLAKE3 of the coordinate order, physical row space, and
  physical-plus-logical observable row space, distinguishing harmless row
  reordering from a changed search predicate. The shard ledger still reads v6
  evidence.
- With `parallel`, `--threads N` statically partitions anchors across workers
  with disjoint depth-first search (DFS) workspaces and deterministic post-join
  reduction. On Linux, `--worker-cpus` pins the Rayon pool in worker-index order
  and verifies affinity startup before search.
- Direct optimization uses parity-aware iterative deepening and anchor-level
  Young-Brothers-Wait with cache-line-separated worker mailboxes controlled by
  `--pulse-interval`.

### Check presentation seeding and probing

For long syndrome-driven searches with dependent physical checks,
`--check-presentation-seed S` deterministically selects another original-row
basis and fixed check order for the same physical row space. This is an exact
cold compilation choice: the zero-syndrome and logical predicates are
unchanged. Evidence records the seed, shard ledgers reject mixed seeds, and
compiled artifacts persist and replay it. Omitting the flag preserves the
default presentation byte-for-byte.

For searches long enough to amortize compilation, `--check-presentation-probes N`
tests the default plus seeds `0..N-1` at an exact shallow radius (default
`min(15, maximum_weight)`, configurable via `--check-presentation-probe-weight`)
and retains the presentation visiting the fewest candidates. Use
`--compiled-out` once, then `--compiled-in` for every long shard. Autotuning is
rejected inside a shard invocation, and short solves should omit it.

## Symmetry discovery and transport

Coordinate symmetry discovery is optional and stays outside the solver. External
graph-automorphism tools have proposal authority only; Ergodis independently
checks every admitted generator for bijection, preservation of the physical row
space, preservation of the physical-plus-logical observable row space, and the
final orbit transversal. Malformed, cross-instance, oversized, or
observable-breaking proposals fail closed.

### Automorphisms (`css-automorphism`)

`ergodis css-automorphism` can invoke a `dreadnaut` executable on the sparse
physical Tanner graph, or consume the same bounded backend-neutral proposal
schema from `--proposal-in`:

```sh
ergodis css-automorphism --input problem.json --output upgraded.json \
  --proposal-out proposal.json
ergodis css-automorphism --input problem.json --output replayed.json \
  --proposal-in proposal.json
```

### Isomorphisms (`css-isomorphism`)

`ergodis css-isomorphism` applies the same proposal-versus-proof boundary to two
CSS inputs, verifying equality of the transported physical row space and
physical-plus-logical observable row space. A successful create-only admission
record transports every exact bounded-distance verdict and witness in both
directions:

```sh
ergodis css-isomorphism --source a.json --target b.json \
  --proposal-out a-to-b.json --output admitted.json
ergodis css-isomorphism --source a.json --target b.json \
  --proposal-in a-to-b.json --output replayed.json
```

## Sharded exhaustions and coverage ledgers

Long exhaustions can be split into deterministic, thread-count-independent
pieces with `--shard-index I --shard-count N`. Run every `I` in `0..N` with
identical input, maximum weight, anchors, and binary semantics. Shards may run
in any order, on different machines, and survive session boundaries
independently. Maintainers can check every supported CSS feature combination
with `scripts/check-css-feature-matrix.sh`.

`ergodis css-distance-shard-ledger` accepts one record per shard and emits a
create-only compact coverage manifest only when every index is present exactly
once and the schema, input, executable, compiled artifact, search kernel,
requested and effective search maxima, completed rounds, frontier-partition
digests, and final-round counters agree:

```sh
cargo run --release --bin ergodis -- css-distance-shard-ledger \
  shard-*.json --output coverage.json
```

Supplying `--transport-source`, `--transport-target`, `--transport-admission`,
and `--transport-output` together transports a verified complete shard cover
across a checked `css-isomorphism` admission, independently rechecking the
coordinate equivalence and mapping any positive witness.

## Randomized witness finding and BP-OSD

- `ergodis css-distance-random` (requires `parallel`) searches for upper-bound
  witnesses by random information sets, as in QDistRnd
  ([arXiv:2308.15140v1](https://arxiv.org/abs/2308.15140v1)), with optional
  bounded order-2 ordered statistics decoding (OSD). `--seed`, `--trials`,
  `--threads`, `--osd-order`, `--osd-window`, `--best-effort`, and `--evidence`
  are explicit. This is a witness finder, not a lower-bound procedure.
- `ergodis::bp_osd` provides a library-level sparse normalized-min-sum belief
  propagation backend followed by OSD-0, bounded combination sweep, or bounded
  exhaustive OSD, with allocation-free typed solves over pre-sized worker
  workspaces. Applications must independently replay a nontrivial logical
  observable to verify a distance upper bound.

## Exact small-rank binary linear distance (`binary-linear-distance`)

`ergodis binary-linear-distance` takes a sparse JSON input (`label`,
`coordinate_count`, `generators`) and returns the exact minimum nonzero weight
and a replayable support. It uses a canonical GF(2) basis and optimized
packed Gray-code enumeration for small spans, switching to exact
Brouwer--Zimmermann fixed-weight enumeration at rank 24 and above when its
cost model predicts at least an 8x win (related to
[arXiv:2408.10743v2](https://arxiv.org/abs/2408.10743v2)). Both hot kernels
dispatch once to POPCNT/AVX2/BMI implementations when supported by the host.
The CLI defaults to `--maximum-rank 30` (hard limit 63).

## Wide-backend highlights (BB288)

Inputs with 257--320 coordinates dispatch to a separately monomorphized wide
backend that removes redundant check rows for syndrome tracking, applies
precomputed odd-check neighborhood packings as exact lower bounds, and branches
on the first odd check (related to translation-anchored cluster search in
[arXiv:2609.39395v2](https://arxiv.org/abs/2609.39395v2)).

On the official bivariate-bicycle `[[288,12,18]]` code:

- Warm single-core exact search closes distance 18 in about 2.5--2.6 s after a
  ~1.8 s compile (compiled artifact reload: 12--25 ms).
- The 16-worker multiversioned x86-64 kernel closes the exact distance in a
  retained median of 0.1537 s (16.24x over the retained single-worker run).
- On the same input and two verified translation anchors, an 8-thread Gurobi
  binary-slack control remained unresolved after two 60-second orbit limits
  (lower bound 13), making the cached-cold exact Ergodis run more than 282x
  faster in time to proof on this protocol.

Evidence records for these measurements live in the companion evidence
repository: [bb288-native-distance.jsonl](https://github.com/tavisrudd/ergodis-evidence/blob/v0.4.0-docs4/evidence/bb288-native-distance.jsonl),
[bb288-native-scale-t1.jsonl](https://github.com/tavisrudd/ergodis-evidence/blob/v0.4.0-docs4/evidence/bb288-native-scale-t1.jsonl) through
[bb288-native-scale-t8.jsonl](https://github.com/tavisrudd/ergodis-evidence/blob/v0.4.0-docs4/evidence/bb288-native-scale-t8.jsonl),
[bb288-native-cached-t8.jsonl](https://github.com/tavisrudd/ergodis-evidence/blob/v0.4.0-docs4/evidence/bb288-native-cached-t8.jsonl),
[bb288-native-multiversion-t16.jsonl](https://github.com/tavisrudd/ergodis-evidence/blob/v0.4.0-docs4/evidence/bb288-native-multiversion-t16.jsonl),
[bb288-native-input.json](https://github.com/tavisrudd/ergodis-evidence/blob/v0.4.0-docs4/evidence/bb288-native-input.json), and
[bb288-gurobi-binary-t8.jsonl](https://github.com/tavisrudd/ergodis-evidence/blob/v0.4.0-docs4/evidence/bb288-gurobi-binary-t8.jsonl), verified
independently by `python/check_bb_native.py` and `python/check_bb_gurobi.py`.
See [BENCHMARKS.md](../BENCHMARKS.md#exact-css-distance-on-published-quantum-ldpc-codes)
for additional published quantum LDPC codes.
