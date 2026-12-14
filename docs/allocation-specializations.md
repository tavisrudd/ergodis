# Allocation specializations

`allocation_surface::AllocationSource` compiles finite families of nonnegative
resource-load vectors. It exposes three exact, explicitly selected algorithms:

- `independent_minimum`: select one option from every family, minimizing the sum
  of all resource loads. This assumes additive unit costs and no capacity limits.
- `surface`: maximize the number of selected families under resource capacities.
  At most one option may be selected from each family. At most two resource
  coordinates may vary across the source; remaining positive coordinates must
  have the same load on every option of every family.
- `count_surface`: the same capacity objective, represented as a count/resource
  envelope that minimizes the other resource load for each count and budget.

`ScoreSurface`, built from a validated `capacity_selection::Instance`, adds a
score axis over one capacity: it maximizes an additive integer score vector in
lexicographic order, then the smaller load, and reports the smallest optimal
choice vector. Prepared with `ScoreRetention::Certificate`, it emits a
[suffix-bound certificate](capacity-selection-certificates.md) that
`ergodis_verify::capacity_selection::check` verifies without the solver.

The score axis is a Rust library API with no command-line binding. Build an
`ergodis_contract::capacity_selection::Instance` from per-family option
offsets, loads and k scores per option, then call
`ScoreSurface::new(&instance, maximum, ScoreRetention::Witness)` and `build`.
Each `query(budget, &mut score, &mut choices)` with a budget up to `maximum`
writes that budget's optimal scores and witness and returns its load, so one
build serves every budget. `score_shape` reports the table size, or the
refusal, before anything is allocated. `examples/allocation_surface_bench.rs`
reads an instance from a file (its `file` mode) and times each stage;
[BENCHMARKS.md](../BENCHMARKS.md#weighted-selection-under-one-capacity-against-cbc-and-cp-sat)
compares it with CBC and CP-SAT.

The surface uses a finite multi-choice dynamic program. Uniform coordinates
impose cardinality ceilings; removing choices from a maximum assignment attains
those ceilings while preserving all nonnegative capacity constraints. Witnesses
are original family-local option IDs, with `u32::MAX` denoting an unselected
family. Unsupported shapes are errors, never approximate answers.

Source compilation and workspace allocation precede `build`. Building the table
is optimization work, not compilation: include it in execution measurements.
Both `build` and `query` use presized storage without allocation. Repeated `build`
starts a fresh exact computation. Query capacities may not exceed the prepared
maximum vector. A surface owns its source, preventing accidental cross-source
reuse. Separate workers own separate workspaces.

For incremental construction, call `reset_build`, then `advance_build(max_jobs)`.
Read `completed_jobs` and `transitions` between calls. Partial tables reject
queries. Each call advances complete family layers; it is not a hard-duration
timeslice. Resetting, advancing and reading counters use existing storage without
allocation, callbacks or serialization in the transition loop.

With the `parallel` feature, both surface layouts expose `parallel_workspace_bytes`,
`parallel_workspace` and `advance_build_parallel`. Allocate scratch and initialize
and warm the Rayon pool before allocation-counted execution. The workspace byte
estimate is additional to the surface's own storage. Workers read an immutable
previous layer and write separate, cache-line-aligned tiles; the owner merges the
finished tiles before advancing the next layer. The option order, witnesses and
transition counts match sequential advancement. Scratch must have the same cell
count as the surface, otherwise advancement panics. Neither method selects a pool
size or enables parallelism automatically. Layer copies and scheduling can outweigh
parallel work on small or count/resource tables; measure the intended shape.

Limits: 1–16 resources, at most 4096 families and 255 alternatives per family,
2 million table cells and 32 million retained choice cells. Large rectangles or
sparse query sets may favor ordinary search. Work counts are table transitions;
they are not comparable to branch-and-bound decision counts.

The canonical browser package exports `AllocationKernel`. Its constructor accepts
JSON `{dimensions, families, maxima?}`. Omit `maxima` for
`independentMinimumJson()`; supply it for `buildSurface()` followed by
`queryJson(Uint32Array)`. The JSON boundary may allocate outside the core loops.
Call `free()` when a direct instance is no longer needed. `AllocationClient`
provides a disposable, single-flight Worker wrapper with bounded requests and
immediate termination on cancellation. After `surface(capacities)` completes,
`query(capacities)` reads further plans from the completed table without
rebuilding it; querying before a successful build is an error. Both operations
replay returned choices against the resource source. Its surface operation includes independent
source-witness replay in the Worker; optimality follows from the exact algorithm,
not from witness feasibility alone.

The WASM scalar counterparts are `resetSurface()` (boolean),
`advanceSurface(max_jobs)` (completed families), and `surfaceTransitions()`.
They avoid allocating multi-value `Result` arrays in the JS binding. On an
independent-choice plan they return false, -1 and NaN respectively. The JSON
methods retain their throwing error interface.

Pass `onProgress` and `progressHz` to `AllocationClient` to receive bounded
scalar checkpoints. Interim publication is capped at 12 Hz; terminal replies
are immediate. Short computations may have no intermediate update. Progress
does not settle the pending operation or extend its deadline. The worker's
message objects, JSON answers and witness processing are outside the
allocation-free kernel boundary.

These algorithms are available to native callers and browser callers. Explicit
comparison policies may choose different algorithms; no application identifiers,
known optima or precomputed assignments select or drive these kernels.
