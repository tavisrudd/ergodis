# Ergodis cheatsheet for AI agents

Which command to call, the shortest working inputs, and how to read the answers.

## 1. When to call Ergodis (routing decision table)

Use Ergodis standalone when the problem fits one of its exact families, or sit
Ergodis **in front of general solvers** (Gurobi, HiGHS, OR-Tools CP-SAT, Z3,
Kissat) to compile structure and fail closed on the unstructured residual.

| Problem shape | Entry point | What you get back | When to hand off instead |
| :--- | :--- | :--- | :--- |
| Discrete choices under resource capacities / multi-budget grids | `ergodis assign`, `ergodis schedule` or `ergodis` scheduler API | From a finished run, a plan with the most jobs possible, its loads and work count. The commands give no certificate; the Rust scheduler API has checkers ([verification.md](verification.md#checker-coverage)) | Continuous variables or arbitrary side constraints → Gurobi / HiGHS / CP-SAT |
| Weighted selection under one capacity (multiple-choice knapsack), lexicographic scores, many budgets | `ergodis select`, or Rust API `ergodis::allocation_surface::ScoreSurface` | Optimal score vector, load and smallest optimal choice vector for each budget; suffix bounds checked by `ergodis_verify::capacity_selection`: `RowCheck` for a table of any size, as `select` does through `ScoreSurface::prove`, or `check` for a certificate file; reported per answer as `certificate_checked` | More than one capacity, or a table refused as `memory` (`WorkspaceLimit` in Rust), which needs more than 256 MiB, or one refused as `work` (`WorkLimit`), where its updates times (scores + 1) exceed 2^34, or a check refused as `certificate-work` → CBC / CP-SAT |
| Precedence DAG scheduling under shared budgets | `ergodis demo-app` (`"kind": "repair-dag"`) or `PrecedenceSurfaceKernel` | A schedule with the fewest rounds, for one budget or many; a budget that a grid search leaves open gets a schedule and a lower bound | Single tightly contended schedule with no reusable structure → CP-SAT |
| Recursive graph reachability, policy audits, min-plus rules | `ergodis reachable` or `ergodis least-costs` for up to 1024 labels ([limits](rules.md#limits)); `ergodis-rules`, `ergodis-rel-driver`, or WASM Datalog module | Exact derived tuples + soundness-and-completeness certificate (proves omitted rows are unreachable) | Ad-hoc SQL analytics without recursion or proofs → DuckDB |
| Structured SAT / CNF parsing and algebraic checks | `ergodis sat FILE.cnf` for parity formulas, and for pigeonhole and clique contradictions; `ergodis-sat` (public CNF/SAT types) | `s SATISFIABLE` with a model, `s UNSATISFIABLE` or `s UNKNOWN`, all with exit status 0; with `--proof FILE`, a [proof](sat-proofs.md) for the verified checker CakePB; shared parsed CNF, typed refusals on unsupported shapes | Any other SAT formula → Kissat / CaDiCaL / CryptoMiniSat |
| Exact quantum CSS or binary linear code distance | `ergodis css-distance`, `ergodis binary-linear-distance` | Exact bounded distance, logical-operator witness, sharded ledger | — |
| Finite-field composition, coding theory, character sums | `ergodis compose`, `ergodis transfer*`, Python `Client` (`ergodis-rpc`) | Exact costs, coefficient witnesses, finite-field sums | Symbolic algebra outside finite fields → SymPy / Sage |
| Testing an agent-proposed shortcut, symmetry, or rewrite | `ergodis-verify` / `CampaignSession` / `ergodis css-automorphism` | In-memory admission proof, or a **concrete counterexample** refuting the proposal | Never trust an unchecked heuristic in an exact solve |

## 2. CLI cheatsheet (JSON stdin/stdout contract)

`sat` reads DIMACS CNF and prints `s` and `v` lines, and `smt` reads and answers SMT-LIB
scripts. The other subcommands that solve a problem read JSON from `--input FILE` or
`--input -` (standard input) and write structured JSON to standard output. `assign`,
`select`, `reachable`, `least-costs`, `sat` and `smt` also take the file as `ergodis
assign FILE`. Non-zero exit codes indicate invalid input, budget exhaustion, or typed
refusal; inspect stderr for diagnostics. `sat` and `smt` exit with 0 also when they
answer `s UNKNOWN` or `unknown`.

```sh
# Build once with Rayon parallelism
cargo build --release --features parallel --bin ergodis
```

### Minimal copy-pasteable JSON inputs

**Assigning jobs under capacities (`ergodis assign --input -`):**

```json
{
  "capacities": [1, 1],
  "jobs": [
    [[1, 0], [0, 1]],
    [[1, 0], [0, 1]]
  ]
}
```

A job is a list of options, and an option lists its load on each capacity.
`"choices"` gives each job's option, counted from 0, or `null`. `"assigned"` is
the greatest possible number of jobs; the answer carries no certificate.

`assign` and `select` report every mistake with its place on standard error, and
print nothing on standard output. Add `--error-format json` to read the report
from a program; see
[allocation-specializations.md](allocation-specializations.md#errors).
`smt` solves nothing after the first mistake. It prints the answers before it, reports
up to five mistakes of a script in a file but only the first from a pipe, and accepts
`--error-format json` too. `--format json` prints its answers and models
as [one JSON document](getting-started.md#check-an-smt-lib-script). [errors.md](errors.md) lists the codes with
corrected examples.

**The same problem in the older form (`ergodis schedule --input -`):**

```json
{
  "capacities": [1, 1],
  "families": [
    [[1, 0], [0, 1]],
    [[1, 0], [0, 1]]
  ],
  "positive_grading": [1, 1]
}
```

In the JSON output, `"complete": true` means every demand was assigned
(`"unmatched_demands"` is empty). A partial assignment can still be optimal, for
example capacity `[1]` with two demands that each need one unit leaves one
demand unmatched at the maximum. The CLI output carries no optimality flag. To
confirm that `"repaired_count"` is the maximum, use the scheduling certificate
checkers `verify_certificate` and `verify_partition`
(see [verification.md](verification.md)). `"backend"` is `first-fit` when a plan
made by adding demands while they fit, and perhaps improved, was shown optimal
and nothing was searched, otherwise the recommended backend, `sparse-pareto` or
`dense-lattice`.

`--max-work N` and `--timeout SECONDS` bound the search of `assign` and `schedule`; a
stop can pass a limit by one block of work. At either limit, `schedule` prints
`{"refused": "max-work", "limit": N}` or
`{"refused": "timeout", "limit": MILLISECONDS}`. `assign` prints the best plan found,
with `at_most`, a number of jobs that no plan can pass. Both exit with status 1, except
that a plan of `assign` with `at_most` jobs is the answer and exits with 0. Both stop in
the same way for want of memory: `{"refused": "memory", "limit": BYTES}`, without `limit`
when the system refused it. The `work` of
an answer repeats exactly for the same input and options, with any number of threads,
but is not a measure of time.

**Weighted selection under one capacity (`ergodis select --input -`):**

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

`"budget"` is one integer or a list. `"value"` is one integer or a list of up to
four, most important first. Each entry of `"answers"` has the best `"values"`,
their `"cost"`, the option chosen in each group (`null` for none) and
`"certificate_checked"`, which is false only with `--no-check` or after a stop at
`--timeout`. `--timeout SECONDS` limits the time: a stop during the check prints the
unchecked answers, an earlier one prints none, and both exit with status 1 and the
error `timeout`. Report an answer as proved optimal only when `"certificate_checked"`
is true. On the errors `certificate-work` and `certificate-memory`, only the check is
too large: `--no-check` gives the unchecked answer. See
[allocation-specializations.md](allocation-specializations.md) for the limits.

**Precedence-DAG scheduling (`ergodis demo-app --input -`):**

```json
{
  "kind": "repair-dag",
  "capacities": [1, 1],
  "tasks": [
    { "predecessors": 0, "loads": [1, 0] },
    { "predecessors": 0, "loads": [0, 1] },
    { "predecessors": 3, "loads": [1, 1] }
  ],
  "budget": 1000
}
```

**Bundled working schemas:** Inspect `examples/data/*.json` (in a checkout or
[on GitHub](https://github.com/tavisrudd/ergodis/tree/main/examples/data); the
installed packages do not contain them) before inventing a JSON shape. Most CLI schemas have a tested example there (`assign.json`, `schedule.json`, `select.json`,
`reachable.json`, `least-costs.json`,
`repair-dag.json`, `azure-repair-batch.json`, `ceph-repair.json`,
`gpu-checkpoint-recovery.json`, `qc-ldpc-search.json`, `vector-repair.json`,
`f4-scalar-separation.json`, `transfer-tower.json`). The input of `css-distance` is in
[its guide](css-distance.md#exact-css-distance-css-distance).

**Common flags and contracts:**

- `--parallel --threads N` — enable Rayon workers (`compose`, `transfer-tower`, `schedule`). `css-distance` takes `--threads N` alone.
- Evidence and artifact output paths, such as those of `css-distance`, are
  **create-only**: Ergodis refuses to overwrite an existing file. Pass a fresh
  path per run. `smt --dense-out DIR` is the exception: it writes
  `DIR/check-N.dense` and replaces a file of that name without warning, so give
  each run its own directory.
- `ergodis <subcommand> --help` is the authoritative flag reference.

## 3. Using Ergodis as an AI proposer-and-verifier loop

Ergodis enforces a strict split between **proposal** and **mathematical
authority**. This makes it safe to put an LLM or heuristic agent in the outer
loop:

1. **Propose:** The agent proposes a symmetry permutation, coordinate
   restriction, policy edit, or candidate reduction.
2. **Check:** Pass the proposal to `ergodis-verify` (or `ergodis css-automorphism`,
   `ergodis verify-hall`, or `CampaignSession::check`).
3. **Act on the verdict:**
   - **Admitted:** The reduction is proved safe for the stated source identity
     and query; run the faster exact solve.
   - **Refuted:** Ergodis returns a **concrete original-space counterexample**
     (e.g., the cheaper plan or violating path the shortcut would hide). Feed
     that counterexample back into the agent's next iteration.

For long-running native campaigns, connect an external agent or LLM wrapper as
a bounded proposer via `python/ergodis_client.py` (`ProposalRole.HEURISTIC`) or
`ergodis_command_provider.CommandProvider` over Unix sockets — see
[Python guide](../python/README.md#control-a-native-campaign) and
[CONTROL_PROTOCOL.md](../CONTROL_PROTOCOL.md).

## 4. Rust crate selection cheatsheet

| Need | Crate | Notes |
| :--- | :--- | :--- |
| Scheduling, allocation surfaces, finite fields, composition, CSS distance | `ergodis` | Enable `features = ["parallel"]` for Rayon; `large-css` above 384 qubits |
| Boolean Datalog & weighted min-plus rules | `ergodis-rules` | Emits soundness-and-completeness certificates |
| Rel source frontend & layered demand driver | `ergodis-rel-frontend`, `ergodis-rel-driver` | Bounded finite Rel evaluation with source-bound certificates |
| Shared CNF parsing & core SAT types | `ergodis-sat` | Public foundation for structured SAT pipelines |
| Independent verification (zero solver dependency) | `ergodis-verify`, `ergodis-contract` | Always call this to validate certificates or admissions |
| Browser WebAssembly workers | `wasm` (`wasm32-unknown-unknown`) | Runs the same Rust kernels and verifiers client-side |

## 5. Python quickstart

`ergodis.assign`, `select`, `smt`, `reachable` and `least_costs` each solve one
problem and return typed results; `ergodis.run(["compose"], document)` sends a JSON
document to a subcommand that reads one from standard input. A run that reaches a
limit raises `ErgodisLimitError`, and an SMT check that runs out of time answers
`Unknown`. When the solver refuses a problem or fails, these functions raise an
`ErgodisError` with a stable [code](errors.md) and, for a mistake, its place. A
missing executable raises `ErgodisNotFoundError`, and a system that cannot start
another process raises its own `OSError`; neither is an `ErgodisError`. See
[the package page](../python/PYPI.md) for an example of each.

For many character sums, keep one `ergodis-rpc` worker alive with `Client`:

```sh
nix run path:./nix#python -- my_agent_script.py
```

```python
from ergodis.character import CharacterSumQuery, Polynomial
from ergodis.client import Client

with Client() as client:
    chi = client.GF(5).quadratic_character
    batch = chi.sum_many([
        CharacterSumQuery("S", Polynomial([36, -108, 213, -246, 213, -108, 36])),
    ])
    print(batch["S"].value)
```

`Client` has errors of its own, which are not `ErgodisError`s. An error that the
worker reports is an `ErgodisRpcError` from `ergodis.client`, a `RuntimeError`. When
the worker has stopped or the client is closed, a call raises a `RuntimeError`, an
`OSError` such as `BrokenPipeError`, or a `ValueError`.

Use `Client.call()` for newly registered RPC methods; one persistent
`ergodis-rpc` worker stays alive across calls in the `with` block.

## 6. Critical rules and common agent pitfalls

- **Do not take a stored result as proof.** A status field, hash or saved file proves
  nothing by itself. Check its certificate again with [its checker](verification.md), or
  with `ergodis verify-hall` for a Hall certificate. If it has no certificate, solve the
  problem again.
- **Always check completion / budget status.** An optimum, a feasible witness,
  and a budget-exhausted search are distinct results. Never report an
  incomplete run as proved optimal.
- **Do not confuse orbit/quotient counts with solution counts.** Symmetry and
  quotient reductions preserve existence and optimal values, not solution
  multiplicities.
- **Respect typed refusals.** When Ergodis refuses an unsupported shape or
  exceeds a presized workspace budget, do not retry blindly with the same
  parameters — either adjust the explicit budget or route the problem to a
  general solver (Gurobi, HiGHS, CP-SAT, Z3, Kissat).
- **Check exact schema files first.** Read `examples/data/*.json` and
  [verification.md](verification.md#checker-coverage) before generating inputs
  or claiming what a certificate proves.
