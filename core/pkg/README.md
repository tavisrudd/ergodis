# Ergodis in the browser (WebAssembly)

> **Live demo:** Try the published interactive web demo directly at
> **[https://tavisrudd.github.io/ergodis/](https://tavisrudd.github.io/ergodis/)**
> without building locally.

This package compiles Ergodis's Rust solver kernels and independent certificate
checkers to `wasm32-unknown-unknown` so scheduling surfaces, recursive Datalog
queries, shortcut checking, and bounded discovery campaigns run locally inside
browser Web Workers — with zero server round-trips. Dedicated Workers own
synchronous WebAssembly (WASM) execution while the page renders controls and
results. Native filesystem, Unix control, CPU affinity, and native
parallel-search APIs remain outside this package. The browser `CampaignSession`
is a fixed workflow, not a general module loader; provider execution uses a
separate module Worker contract ([module checkpoints](../docs/module-execution-checkpoints.md)).

## Quickstart (build and serve locally)

Run these flake entry points from the Ergodis checkout root:

```sh
nix run path:./nix#wasm-build
nix run path:./nix#serve
```

The [local workspace server](../docs/local-workspace.md) binds to
`127.0.0.1:8765`; open `http://127.0.0.1:8765/` and choose a page, or open
`http://127.0.0.1:8765/core/` for these pages directly. Pass `-- --port 8080`
to choose another port. The flake pins the build tools; Cargo and `wasm-pack`
may fetch dependencies on the first build. For manual development commands,
enter `nix develop path:./nix#wasm`.

## Included browser pages

| Page | What it demonstrates locally in WebAssembly |
| :--- | :--- |
| `index.html` | Solver overview, four live interactive panels, and measured solver comparisons (wins and losses) |
| `budgets.html` | Prepare-once `AllocationKernel` capacity surface answering every two-resource budget with a replayed plan |
| `blast.html` | Recursive Datalog vulnerability blast radius with soundness-and-completeness certificates (plus tamper rejection) and multi-budget rollout planning (`PrecedenceSurfaceKernel`) |
| `access.html` | Nested-group access-control Datalog audit, completeness certificate replay, minimal policy-fix proposals, and recursive minimum-cost attacker routes (`RecursiveSession`) |
| `repair.html` | Exact linear/finite-field block repair via [dense composition results](../docs/composition-dense-results.md), comparing plan explosion against linear search |
| `shortcut.html` | Checking three proposed repair shortcuts through `CampaignSession`, showing counterexamples for unsafe shortcuts and smaller exact solves for admitted ones |
| `campaign.html` | Manual bounded campaign controls (create, propose, check, execute, export/import checkpoints) plus raw JSON playground ([browser control](../docs/browser-control.md)) |
| `bundle.html` | Offline run-bundle inspection (up to 16 MiB), integrity checks, and explicit min-plus summary checking without executing a solver ([run bundles](../docs/run-bundles.md)) |

## Implementation and testing reference

Both Datalog pages (`blast.html` and `access.html`) generate synthetic inputs
inside `datalog-worker.js` (`DatalogClient.generate`) using the canonical binary
`datalog-prepared-request.v1` encoding so large inputs never block the UI thread
and the provider skips JSON admission; `DatalogClient.evaluate(request, { form: 'wire' })`
remains available for JSON programs. Each page also runs a scaling ladder in a
separate Worker (`ladder.js`, `scaling-chart.js`) and charts whole-process
external solver timings when `datalog-scaling.json` is present. See
[Datalog certificates](../docs/datalog-certificates.md).

`nix run path:./nix#wasm-build` also builds `crates/datalog-module` for
`wasm32-unknown-unknown` and packages it under `www/datalog-module/` as
`manifest.json`, `LEGAL-NOTICE.txt` and the content-named `SHA256.wasm`, the
layout `module-host.js` checks before compiling the module. Like `www/pkg/`,
that directory is generated and not tracked.

`executeReductionJson` is a second bounded export for the core schema-1
reduction-language document. It calls the core-owned cold parser, finite
checker, and existing composition solver; a serialized receipt remains
untrusted and requires independent replay. It does not make the browser an
extension loader or expose the Unix control plane.

`checkUfidlJson`, `verifyUfidlJson`, and `runSmtLib` expose `ergodis-ufidl`
(`QF_UFLIA` refinement-type checking, independent solver-free proof/model
verification, and incremental SMT-LIB2 `push`/`pop` solving via CDCL(T)) inside
browser Web Workers.

The [`ergodis` npm package](npm/package/README.md) is built separately from
`npm/`, with one small module. It exports the functions `assign`, `select`,
`smt`, `reachable` and `leastCosts`, the result classes `Reachable` and
`LeastCosts`, and the error classes; `ergodis/worker` adds `ErgodisWorker`, which
runs the same functions in a Web Worker or a Node worker thread. Install it with `npm install ergodis`.
`nix run path:./nix#npm-pack -- OUTPUT` writes the packed package, and
`nix run path:./nix#npm-test` installs it in an empty project, compares it with
the native command and compiles its types. The browser check also needs
`ERGODIS_BROWSER_DRIVER`, described in `npm/test/browser.test.mjs`.

Native adapter tests use the same Rust library call as the browser:

```text
nix run path:./nix#wasm-test
```

After building, the smoke driver starts a local static server, launches
headless Chromium, waits for the Web Worker result through the browser debugging
protocol, and checks the exact cost and witness-label count:

```text
nix run path:./nix#wasm-smoke
```

Set `ERGODIS_BROWSER_BASE_URL` to run the same smoke against pages another
server publishes, for example `http://127.0.0.1:8765/core` on the local
workspace server.

Set `ERGODIS_ACCESS_PAGE_URL` to include another presentation of the access
page in the same shared repair checks. The checks require the expected
original fact IDs and named tuples, certificate acceptance, preserved required
rights and the limited optimality claim. Both presentations also get a forced
repair refusal: the whole page, including its static limits, must withhold an
optimum. Mutation controls reject wrong labels, a missing result and a stale
optimum claim in the refused page's limit note.

The same smoke also runs the twelve-case
`tests/fixtures/admission_semantics.json` corpus through the browser Worker. It
checks checked admission/refutation versus explicit skipped validation, bounded
cost and retained-label semantics, witness equations, and feasible rejected
tuples without requiring a particular optimal witness when costs tie. It also
runs the ten independent campaign traces through `CampaignSession` and exercises
the interactive campaign page through its real Worker and WASM module.
It also opens complete, partial, corrupt and oversized bundles through the
offline page. Regenerate its deterministic fixtures with:

```text
nix run path:./nix#wasm-bundle-fixtures
```

## Portable language versus JavaScript exports

The core's default-feature `ergodis_plan::scalar` module contains the scalar/text
language and bounded feature-batch stream codec. It is independent of native
control and filesystem APIs. This package exports composition/reduction entry
points and the bounded `CampaignSession`; library portability is not an additional
JavaScript API or a generic module-loading capability. See the core
[glossary](../docs/glossary.md) and
[scalar semantics](../docs/scalar-plan-semantics.md).

The offline page starts with **Open example run**, a synthetic saved run requiring
no upload or setup. Check its evidence, save it in this browser or download the file.
Saving creates the local IndexedDB library on first use; opening a file alone does not.
Saved runs can be reopened, and the optional new-run panel creates a linked child.
Full identities, specification controls and raw responses remain in expandable details. Runs survive browser restart while this origin's storage remains available.
Keep downloaded backups: browser eviction or site-data removal can erase the library.
The demo registers saved historical runs with zero execution budgets; it does not
resume execution. See [repository persistence](../docs/run-repository.md).

Repository transactions run through the portable Rust replay image in disposable
Workers. JavaScript supplies IndexedDB atomic commit and generation CAS, with no
WASM await inside a transaction. The smoke driver exercises competing browsing
contexts, aborted writes, injected quota/denial failures, explicit missing-storage
handling, UI save/reopen/fork, and a real Chromium process-group kill/restart using
the same profile and origin. Fault injection tests failure handling; it does not
establish physical disk-full, power-loss or automatic-eviction guarantees.

The example is an exact copy of the existing supported synthetic browser fixture,
not a new solved-workload claim. Regenerate it after fixture changes with:

```text
nix run path:./nix#wasm-demo-bundle
```

The browser smoke checks the served example against that fixture, first-save setup,
plain-language checked/unchecked states and the mobile layout, in addition to the
existing verification, fork and crash-recovery gates.

The shortcut page and campaign controls share `shortcut-model.js`. The browser
tests compare the campaign optimum with an independent enumeration of every read
plan, replay the returned choices against the lost block, and replay a refuted
restriction's counterexample to confirm it is a valid repair. Canonical
local-label ordering matches the checker choice indices. No Rust kernel or WASM
binary change is needed for this presentation layer.

The ranked parameter proposer also exposes `proposeEvolutionDense(bounds,
points, scores, beam)`: bounds and row-major points are `Uint16Array`, scores
are `Float64Array`, and the result is a flat `Uint16Array` with the same point
width. It uses the same ranking and mutation driver as `proposeEvolutionJson`
without JSON construction or parsing at the execution boundary.

`AllocationKernel.queryDense(capacities)` returns the same scheduled count,
original-family choices and work counters as `queryJson`, using a
`Uint32Array`. Source loading and table construction retain their existing
boundaries. The capacity-surface worker uses this compact reply, including
source-option witness replay, without JSON conversion during query execution.

| Word index | Value |
|---|---|
| 0 | Version 1 |
| 1 | Scheduled count |
| 2 | Number of original-family choices |
| 3 | Reserved zero |
| 4, 5 | Transitions, low/high halves of u64 |
| 6, 7 | Workspace bytes, low/high halves of u64 |
| 8 onward | One option index per original family; u32::MAX means skipped |

The compact reply is control telemetry. A standalone certificate also needs
the original source/request binding and the common dense envelope. The JSON
query API retains its existing fields and values.
