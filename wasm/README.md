# Ergodis browser prototype

> **Live demo:** You can try the published interactive web demo directly at
> **[https://tavisrudd.github.io/ergodis/](https://tavisrudd.github.io/ergodis/)**
> without building locally.

This package runs bounded Ergodis composition and campaign workflows locally
in the browser. Dedicated Workers own synchronous WASM execution; the page
renders controls and results. Native filesystem, Unix control, affinity and
parallel-search APIs remain outside this package. The browser
`CampaignSession` is a fixed workflow, not a general module loader. Provider
execution uses a separate module Worker contract; see
[module checkpoints](../docs/module-execution-checkpoints.md).

## Quickstart (build and serve locally)

Run these flake entry points from the Ergodis checkout root:

```text
nix run path:./nix#wasm-build
nix run path:./nix#serve
```

The [local workspace server](../docs/local-workspace.md) binds to
`127.0.0.1:8765`; open `http://127.0.0.1:8765/` and choose a page, or open
`http://127.0.0.1:8765/core/` for these pages directly. Use
`nix run path:./nix#serve -- --port 8080` to choose another port. The flake pins the
build tools; Cargo and wasm-pack may fetch dependencies on the first build.
For manual development commands, enter `nix develop path:./nix#wasm`.

First-time visitors start at `index.html`, an overview of what Ergodis does
with live examples that link to the pages described below.

Open `campaign.html` for campaign controls: create a bounded campaign, propose a
coordinate restriction, check it, execute it, and export or import a checkpoint
by hand. Its default specification is the four-rack stripe repair problem from
`shortcut.html`, with a restriction the checker admits. The page shows the
current evidence, coverage, cost and returned choices, or the counterexample a
refuted restriction would lose. The browser client owns correlation and
revisions; the portable Rust session crate owns campaign transitions, checking and
solve policy through a Worker. The same page keeps the composition request
playground, which sends raw JSON to a separate bounded Worker. See
[browser control](../docs/browser-control.md) for the pages, lifetime and
checkpoint limits.

Open `index.html` for live examples of what Ergodis does, beside a short
table of measured wins and losses. `repair.html` finds the cheapest set of
fragment reads that rebuilds a lost block, using the [dense composition result](../docs/composition-dense-results.md), and charts how
the possible read plans grow against the search steps taken. `budgets.html`
builds one `AllocationKernel` capacity surface and answers every network and
disk-time budget on a grid, each with a plan the Worker replays.
`shortcut.html` checks three repair shortcuts for a four-rack stripe through
`CampaignSession` against every read plan; it shows each refutation's
counterexample, the cost of trusting a refuted shortcut, and the admitted
shortcut's smaller exact solve. `blast.html` marks one package of a synthetic
package registry vulnerable and evaluates two recursive Datalog rules with the
public Datalog provider module, loaded through `module-host.js` in a Worker. It
shows every affected package, the dependency chain the derivation certificate
records for any of them, and the independent checker's verdict on the whole
certificate, including the replayed verification record and the rejection of a
copy that omits one affected package. From the certified set it then derives
the rebuild and redeploy tasks of up to three teams' packages and plans the
rollout for every build-runner and deploy-slot budget on a grid with
`PrecedenceSurfaceKernel` in `rollout-worker.js`: each budget gets a list
schedule and a proved lower bound, and up to 63 tasks one search closes every
gap the bounds leave, so every plan is the shortest. Past 63 tasks, or when
the search exceeds its presized state capacity, each budget keeps its list
schedule and lower bound, and the page shows the gap instead of calling the
plan shortest. The page replays each plan and recomputes each bound.
`access.html` audits a synthetic organisation's nested groups, roles and
grants with the same Datalog module, through the shared `datalog-client.js`
and `datalog-worker.js`. It shows who can reach each system, the certified
route of every policy violator, the checker's verdict with the replayed record
and the rejection of a copy that hides one violator. It then searches for the
smallest fix: `proposeEvolutionJson` proposes edit sets from their scores, and
each is evaluated with a rule that keeps the required access and its
certificate checked, every single edit included. A last section evaluates a
recursive minimum, the cheapest attacker route to each system, with
`RecursiveSession` and checks one retraction through a cycle.
Each page replays the returned plans, or checks the returned sets with a
separate graph search, before showing them.
Both Datalog pages generate their synthetic input inside the Datalog Worker
(`DatalogClient.generate`), so large inputs never block the page, and build
the prepared source (`datalog-prepared-request.v1`) there from the generated
facts: each relation's facts are one ascending integer column, and
`datalog-worker.js` writes the canonical binary encoding, so the module and
its checker skip JSON admission. The worker hands certificates back as typed
columns and forges the omission copies the pages show rejected. The check
verdict shows the source form the verification record names.
`DatalogClient.evaluate(request, { form: 'wire' })` still sends a JSON
program. Each page then runs the same query on a ladder of sizes in a
separate Worker and charts the browser's load, evaluation and check times
(`ladder.js`, `scaling-chart.js`). When `datalog-scaling.json` is present,
`engines.js` charts whole-process times measured outside the browser for
Ergodis and other engines; without it that section stays hidden. See
[Datalog certificates](../docs/datalog-certificates.md).

`nix run path:./nix#wasm-build` also builds `crates/datalog-module` for
`wasm32-unknown-unknown` and packages it under `www/datalog-module/` as
`manifest.json`, `LEGAL-NOTICE.txt` and the content-named `SHA256.wasm`, the
layout `module-host.js` checks before it compiles the module. Like `www/pkg/`,
that directory is generated and not tracked; the blast-radius and access pages
both load it.

Open `bundle.html` to inspect an offline run bundle without a campaign. The
file limit is 16 MiB; the existing portable parser owns integrity, included-parent
checks and missing-dependency diagnostics. Inspection never runs the solver or
checks mathematics. See [run bundles](../docs/run-bundles.md).
The page also offers explicit checking of supported min-plus snapshots and
fresh-UUIDv7 child bundle downloads with a chosen specification/mode. Checking
covers supplied summaries only; forks carry no inherited evidence authority and
do not execute or resume a solver.

`executeReductionJson` is a second bounded export for the core schema-1
reduction-language document. It calls the core-owned cold parser, finite
checker, and existing composition solver; a serialized receipt remains
untrusted and requires independent replay. It does not make the browser an
extension loader or expose the Unix control plane.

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
