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
`ergodis_verify::capacity_selection::check` verifies without the solver. For
several budgets, `check_bounds` checks one certificate's bounds and
`check_answer` then checks the answer at each budget against them.

`ergodis select` answers the same problem from a JSON document:

```json
{
  "budget": [5, 7],
  "groups": [
    [{ "cost": 3, "value": 5 }, { "cost": 4, "value": 6 }],
    [{ "cost": 4, "value": 7 }],
    [{ "cost": 2, "value": 3 }]
  ]
}
```

`budget` is one capacity or a list answered from one build, and `value` is one
integer or a list of up to four, most important first. The older names
`families`, `load` and `score` are accepted too. The output holds one entry in
`answers` per budget, in request order. The entry for budget 7 is:

```json
{ "budget": 7, "values": [12], "cost": 7, "choices": [0, 0, null], "certificate_checked": true }
```

`choices` gives each group's chosen option, counted from 0, or null for none.
`certificate_checked` is true when the independent verifier accepted a proof of
that answer, and false only with `--no-check` or after a stop at `--timeout`. The verifier
checks one set of suffix bounds, at the largest budget; they hold
at every smaller budget, so each different answer needs only a short check
against them. No certificate is written or kept. An accepted answer is also the
answer at every smaller requested budget that its cost still fits, and is reused there
[without another check](capacity-selection-certificates.md#decoding-and-checking).
Checking the bounds takes most of the time on a large table.
When the request has no options at all, `values` is `[0]`.

`transitions_examined`, beside `answers`, counts the table cells updated by the
first build. It does not count what is built again to read the answers or to
check them. It does not grow with the number of budgets of the same maximum, and
it is not comparable with the count `ergodis assign` prints.

A request beyond a limit is [reported](#errors) with one of these codes:

| Code                 | Limit                                                                   |
|----------------------|-------------------------------------------------------------------------|
| `groups`             | 65,535 groups                                                           |
| `options-per-group`  | 255 options in one group                                                |
| `values-per-option`  | Four values                                                             |
| `output-size`        | 1,048,576 choices, the budgets times the groups                         |
| `value-total`        | Totals that fit 64 bits                                                 |
| `work`               | 2^34 table updates, divided by the number of values plus one            |
| `memory`             | 256 MiB for the table                                                   |
| `certificate-work`   | 2^33 comparisons in the check; `--no-check` answers without it          |
| `certificate-memory` | The memory that the system gives for the check                          |

The table has one entry for each unit of budget in each group. The entries for
one group are the largest budget plus 1, or fewer when the largest cost of each
group adds up to less than the budget. When all costs share a factor, the costs
and the budget are divided by it first. The table updates are at most the entries
for one group times the number of options.

A table of up to 32,000,000 entries keeps a choice for each entry. A larger one,
unless it has few groups, keeps some of its rows, evenly spaced, and builds the
choices between them again while it reads the answers, which takes at most as many
updates as the first build. Its memory grows with the square root of the number of
groups: with one value, about 470,000 entries for each group fit for 4,096 groups,
and about 120,000 for 65,535 groups. With four values it is about 275,000 and 75,000.
With several options in a group, the limit on updates is often reached first.

The check builds the table a second time and gives each row to the verifier,
which compares it with its own copy of the row before. The comparisons are at
most the entries for one group plus the number of budgets, times the number of
options and groups together. On a large table they take most of the time. The check
also needs up to 24 + 16 × values bytes for each entry of one group, beside the table.

`--timeout SECONDS` stops `select` with the [error `timeout`](errors.md#timeout). A stop
before the answers are read from the table gives none. A stop during the check gives
them all, with `"certificate_checked": false`. An answer whose check is complete is
printed as checked. The time counts from the moment the input is read. It does not
stop the reading of the document and the preparation of the table, which can take half
a second for a million options.

A budget in fine units, such as cents, meets these limits quickly: 5,000 groups of
20 options with a budget of 100,000 can need 10,000,000,000 updates. A coarser unit
for the costs and the budget, such as whole dollars, makes the table smaller. Round
each cost up and the budget down, so that every answer stays within the real budget. The best
choice for the rounded costs may then differ from the best for the exact ones.

## Assigning jobs from a JSON document

`ergodis assign` assigns as many jobs as fit the capacities, each by at most one
of its options. An option lists the load it puts on each capacity:

```json
{
  "capacities": [1, 1],
  "jobs": [
    [[1, 0], [0, 1]],
    [[1, 0], [0, 1]]
  ]
}
```

The answer names each job's option by its position, or null for none:

```json
{ "assigned": 2, "all_assigned": true, "choices": [1, 0], "total_loads": [1, 1], "work": 4 }
```

No other assignment has more jobs, but the answer carries no certificate.
Before the search, `assign` makes a plan by adding jobs while they fit, and then
improves it for a short time by taking a few jobs out and adding others. When the
plan assigns every job that can be assigned, or as many as a bound from the
capacities allows, it is the answer, whatever the limits, and nothing is searched.
`work` counts the search steps and comparisons the answer took. The count repeats
exactly for the same input and options, with any number of threads. It grows with
time, but the time for one unit differs between problems. `--max-work` and
`--timeout` stop a long search, with the best plan found so far; a stop can pass the
limit by one block of work. The search also stops when it needs more memory than there
is ([error `memory`](errors.md#memory)).
That plan has at least as many jobs as the plan made before the search, and a
larger `--max-work` never gives a smaller one. It comes with the number
`at_most`, which no plan can pass ([how it is proved](errors.md#max-work)).
`--threads` adds workers for the pruning of partial plans. They help only where the
search keeps a table of all loads, which takes few and small capacities; any other
search runs on one processor. The answer, `work` and the place where `--max-work`
stops the search are the same with any number of threads; only a stop at `--timeout`
or for want of memory can differ. `ergodis schedule` solves the same problem from the
same document with `families` for `jobs`; its output lists loads instead of
positions.

When only some of the jobs fit several capacities, the time depends on the bound.
If a plan has as many jobs as the bound allows, `assign` usually finds one at
once. That is so for most problems that pack jobs with several needs, such as
processors and memory, onto equal machines. If the best plan has fewer jobs than
the bound allows, the search must rule out every larger plan, and it may not
finish. With thousands of jobs it may also miss a plan that meets the bound. For
such problems, set `--timeout` and take the best plan found with its `at_most`, or
use CP-SAT, which can also take long.

## Errors

`assign` and `select` print nothing on standard output when they have no answer.
They exit with status 1 and say on standard error what is wrong and where, up to
five mistakes at a time:

```text
error[load-count]: jobs[1][0] has 1 load, but there are 2 capacities
  = found: [2]
  = expected: one load for each capacity
```

`--error-format json` prints the same report as one line of JSON. `kind` is
`input`, `type`, `unsupported`, `limit` or `fault`. Each entry of `diagnostics`
has a stable [`code`](errors.md), a `message` and a `place`, here `{"path": ["jobs", 1, 0]}`.
In a message with a path, `{0}` stands for that place, `{1}` for the first
related place, and doubled braces for single ones. `repeats`, when present,
gives the `count` of further places with the same mistake and the words `unit`
and `units` for them. `{option}` stands for the
option named in `option`. Replace these texts literally, in one pass, and do not
pass the message to a string formatter: names from the input can contain
anything. `value` is the limit, when one number states it.

`text` is the text form of an error, with its marked lines when it is in a
script. An error at a path has no `text`, because its message needs the
caller's names. When `option` is present, `text` holds `{option}` where the
option's name belongs, and every other brace is doubled. Replace `{option}` by
your spelling, `{{` by `{` and `}}` by `}`, all in one pass. Without `option`,
`text` is ready to show.

In Rust, `ergodis::allocation_io::assign` and `select` take the document's bytes
and return the answer or an `ergodis_report::Report`. They need no `cli`
feature.

## Using the surfaces from Rust

To work without JSON, use the Rust API directly. Build an
`ergodis_contract::capacity_selection::Instance` from per-family option
offsets, loads and k scores per option, then call
`ScoreSurface::new(&instance, maximum, ScoreRetention::Witness)` and `build`.
Each `query(budget, &mut score, &mut choices)` with a budget up to `maximum`
writes that budget's optimal scores and witness and returns its load, so one
build serves every budget. Past the entry limits of that retention, use
`ScoreRetention::Checkpoints`, and `answers` for one budget or several at once.
`prove(&instance, &claims)` has the verifier check the answers of either; it
builds the table a second time. `score_shape` reports the table size, or the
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

Limits: 1–16 resources, at most 65,535 families and 255 alternatives per family,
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
