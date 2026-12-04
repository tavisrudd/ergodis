# Local browser campaign control

The browser pages show what Ergodis does on small storage-repair problems and
let you drive a bounded campaign by hand. The computation runs locally in
WebAssembly (WASM), on Web Workers that keep each page responsive.

Build the WASM package using `wasm/README.md`, start the
[local workspace server](local-workspace.md), and open `/core/`. No external
frontend framework, network service or account is required. The local server
supplies the code; requests execute locally in the browser.

## The browser pages

- `index.html` is the overview of what Ergodis does. Its live panels link to
  the cheapest repair of a lost block (`repair.html`), every budget answered
  from one prepared surface (`budgets.html`), shortcut checking
  (`shortcut.html`), the certified blast radius of a vulnerable package
  (`blast.html`), and a certified access audit (`access.html`).
- `blast.html` evaluates a recursive Datalog query over a synthetic package
  registry with the public Datalog provider module and checks its derivation
  certificate with the independent checker, which proves both the affected
  packages and that every other package is unaffected. The module is built by
  `nix run path:./nix#wasm-build` into `www/datalog-module/`. The page then plans the
  rollout of a fix for up to three teams' affected packages:
  `PrecedenceSurfaceKernel` gives every runner and deploy-slot budget on a
  grid a list schedule and a proved lower bound on the rounds, and up to 63
  tasks one search closes every remaining gap, so each plan is the shortest
  unit-round schedule of the rebuilds and redeploys. A larger rollout shows
  each budget's gap between schedule and bound. The page replays every plan
  and recomputes every bound.
- `access.html` evaluates who can reach each system of a synthetic
  organisation through nested groups and roles with the same module, checks
  the certificate, and replays its verification record, so accounts not listed
  are proved unable to reach a system. It searches for the smallest policy fix
  with `proposeEvolutionJson`, accepting an edit set only when its checked
  certificate shows no violator and every required access kept, and it
  evaluates a cheapest-route recursive minimum with `RecursiveSession`.
- `shortcut.html` is the guided explanation of why a search shortcut needs
  checking. A block is lost from a stripe spread over four racks, and each
  rack can read two local parities, a global parity and a parity of a
  neighbouring stripe. The page checks three shortcuts against every read plan
  through `CampaignSession`: the checker refutes two of them with a valid
  repair each would lose, and admits the third, whose smaller exact solve
  returns the full optimum.
- `campaign.html` is campaign controls, the hand-driven interface to the same
  runtime, described below. It also hosts the composition request playground,
  which sends raw composition JSON to a separate bounded Worker.

Here, a campaign is the sequence of proposals, checks and solves for one fixed
problem and budget. You choose the restriction; the page does not discover it
automatically. These examples are small and synthetic, not benchmarks.

## Campaign controls

The controls cover create, propose, check, execute, explicit heuristic mode,
cancel and resume, declared provenance and opaque checkpoint exchange. Each
create starts a bounded campaign in the current Worker session.

The default specification is the four-rack stripe from `shortcut.html`: four-bit
local labels in canonical lexicographic order, one block per rack, and a
target that is the lost block with every other bit cancelled. The default
restriction is coordinate three, value zero: never read neighbour-stripe
parity. Checking it admits the restriction, and executing returns the full
optimum with CompleteFiniteProblem coverage. Proposing coordinate two, value
zero (never read global parity) is refuted, and the state panel shows the
counterexample: a valid repair the restriction would discard.

Each Check request reserves enough assignments to enumerate every read plan of
the default problem. The specification editor accepts other bounded problems;
a check that exhausts its budget remains distinct from refutation. Mode becomes
immutable after creation, and a new candidate clears its admission.

Cancel gates later commands, and checkpoint imports replay bounded
requests under a fresh local campaign ID. Existing campaigns remain bounded in
the Worker; the default session admits 16 campaigns. Export before leaving, and
reload for a fresh session when needed. These checkpoint files are not immutable
run bundles; the separate bundle inspector is linked from the navigation bar.

## What the state panel means

Mode, current verification evidence, latest outcome, prior run coverage,
logical budget and prior run cost are separate fields. The choices field lists
each block's returned label, or the counterexample of a refuted restriction. A heuristic attempt does not become a
proof because it has an origin record, and a cancelled campaign does not lose
previously completed evidence. Inspect response exposes the bounded service
response for researchers who need its counters and witness details.

The provenance inputs are explicit 32-byte hexadecimal generator/run IDs for
Human origin declarations. They are not evidence of verification. The panel
shows the accepted candidate's actual theorem and parameter origins, including
kind, generator, run and parents. Editing draft fields does not change that
display. A successful Propose changes it; a rejected proposal does not.

For an imported checkpoint, Rust first verifies the replay. Only afterward
does the page read the original JSON for display metadata, selecting the
initial candidate followed by successfully Proposed candidates. The original
text is never rewritten or used to install authority from JavaScript. If
metadata cannot be decoded for display, the panel says unknown. Displaying
origin metadata grants no mathematical authority.

## Lifetimes, limits and failure behavior

`CampaignSessionClient` is one request coordinator with at most one request
in flight and no queue. It binds messages to the Worker's randomly generated
session lifetime and a monotone u32 request ID, and tracks the runtime's
campaign service revision. The Worker checks outer correlation against the
inner runtime envelope. Both sides enforce the shared bounded JSON frames.
The page disables command controls and imports while a request is running.

The default startup/request timeout is 30 seconds. A timeout or Worker failure
closes the client and terminates the Worker; no ambiguous command is replayed
automatically. The page requires reload before further work. Volatile campaign
state may be lost, including an outcome completed just before termination.
Recovery uses a previously saved checkpoint file. Explicit close and page
unload also terminate the Worker and release its WASM memory.

The Worker executes each Rust call synchronously. The page remains free to
render while it runs, but there is no in-flight stop or progress stream.
Cancel gates subsequent commands and is unavailable during the current call.
A process termination is not a successful Campaign Cancel.

Checkpoint imports reject files larger than 4 MiB before reading them.
Exports preserve the runtime's checkpoint text; imports pass that original
text to replay. JavaScript's display-only metadata projection must never be
serialized back over the checkpoint, since legacy u64 counters may not be
exactly representable as JavaScript numbers. Live snapshot u64 counters use
decimal strings in the service protocol.

Files are explicit checkpoint exchange, not a durable repository. There is
no automatic browser storage, remote daemon attachment, shared multi-tab
session, run-history catalog, fork UI, module loading or autonomous scheduler
in this demo. The [bundle inspector](run-bundles.md) and
[browser repository](run-repository.md) are separate interfaces.

## Implementation and tests

- `session-worker.js` owns WASM initialization, generation and dispatch.
- `session-client.js` owns framing, correlation, one outstanding request,
  revisions and lifetime failure; it contains no mathematical interpretation.
- `campaign.js` owns the form, result and counterexample rendering, and
  accepted-provenance presentation.
- `session-client.test.mjs` exercises fault paths with a controlled Worker.
- `campaign-ui-smoke.mjs` exercises actual controls, file exchange, Worker and
  WASM in Chromium as part of `browser-smoke.mjs`. Native/Python and
  serialized browser corpus tests check the same bounded mathematical semantics.

See [runtime service](runtime-service.md), [campaign semantics](campaign-semantics.md)
and the [glossary](glossary.md).
