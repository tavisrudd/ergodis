# Datalog, weighted rules, and optimization for interactive IDEs and formal methods

Interactive programming environments, static debuggers, program slicers, and
formal-methods teaching tools share a demanding set of constraints: they need
**tractable, terminating reasoning** (unlike general Prolog search), **compact
in-browser WebAssembly execution** (zero-install student and IDE workflows),
**human-readable explanations and counterexamples**, and often a bridge between
**relational graph queries (Datalog)** and **constraint optimization or SMT**.

Ergodis provides a single Rust + WebAssembly engine combining positive Boolean
Datalog, recursive weighted min-plus rules, exact discrete optimization, and
independent solver-free certificate verification — designed to run identically
on native servers and inside browser Web Workers.

## Why this combination matters for IDEs and teaching

| Capability | Prolog (embedded) | Soufflé (Datalog) | Z3 (SMT) | Ergodis (WASM + Native) |
| :--- | :---: | :---: | :---: | :---: |
| Guaranteed termination on cyclic graphs | — | ✓ | ◐ | ✓ |
| Browser WebAssembly (compact, zero-install) | ◐ | — (native C++) | ◐ (large WASM) | ✓ (Web Worker) |
| Recursive reachability & data-flow (Datalog) | ✓ | ✓ | ◐ | ✓ |
| Recursive shortest-path / min-cost blame (min-plus) | ◐ | — | ◐ | ✓ |
| Exact discrete optimization & multi-budget grids | — | — | ◐ | ✓ |
| Completeness certificate (proves *non*-reachability) | — | — | — | ✓ (`ergodis-verify`) |
| Concrete counterexamples for bad shortcuts/rewrites | – | – | ✓ (models) | ✓ |
| Liquid refinement types (`QF_UFLIA`: LIA + EUF + diff logic) | – | – | ✓ | ✓ (`ergodis-ufidl`, verified) |
| Other SMT theories (arrays, bitvectors, strings, quantifiers) | – | – | ✓ | – (pair with Z3) |
| Stratified negation / general non-monotonic rules | ✓ | ✓ | ✓ | ◐ (bounded Rel; positive core Datalog) |

Legend: `✓` strong native support · `◐` partial / heavy encoding · `–` outside scope.

## Worked example: program slicing and shortest blame paths

Consider an IDE combining **set-based flow / soft-typing analysis** with
**interactive backward/forward program slicing**. Two positive Datalog rules
compute exact transitive dependence over a program's value-flow graph:

```prolog
flows_to(X, Y) :- edge(X, Y).
flows_to(X, Z) :- edge(X, Y), flows_to(Y, Z).
```

With Ergodis's Datalog engine (`ergodis-rules` / `ergodis-datalog-module` in
WASM):

1. **Guaranteed termination on cycles:** Recursive loops and mutual recursion in
   student programs terminate cleanly via semi-naive fixed-point evaluation — no
   tabling pitfalls or infinite backtracking.
2. **Certified "cannot affect" guarantees:** When the IDE tells a programmer
   *"this edit cannot reach function `f`"*, Ergodis emits a **whole-model
   soundness-and-completeness derivation certificate** checked by the tiny,
   solver-free `ergodis-verify` crate right in the browser. Dropping even a
   single affected node causes the checker to reject the certificate.
3. **Shortest blame / explanation traces via weighted min-plus rules:**
   Switching to `RecursiveSession` (weighted min-plus rules) computes the
   **minimum-cost derivation path** from a source expression to a type error or
   sink — giving an IDE the shortest, cleanest explanation chain to highlight
   rather than an arbitrary witness.
4. **Live interactive updates:** See the live browser demos running these exact
   WASM engines on real graphs:
   - [Who is affected](https://tavisrudd.github.io/ergodis/demos/affected) —
     250,000-node transitive reachability + completeness proof + tamper
     rejection in browser WASM.
   - [Who can get in](https://tavisrudd.github.io/ergodis/demos/access) —
     recursive Datalog policy audit, completeness proof, minimal fix proposals,
     and recursive minimum-cost path (`RecursiveSession`).
   - [Pyret → Ergodis WASM](https://tavisrudd.github.io/ergodis/demos/pyret-wasm) —
     interactive AST dataflow graph driven through a Pyret `runtime-anf`
     `pauseStack` JS FFI module calling Ergodis Datalog and min-plus WASM
     workers.
   - [Liquid refinement types](https://tavisrudd.github.io/ergodis/demos/liquid) —
     browser-native `QF_UFLIA` refinement-type checker with break-it/fix-it
     code verification, live Houdini type inference, tamper-lab certificate
     checks, and an interactive incremental SMT-LIB2 (`push`/`pop`) & CDCL(T)
     playground.
   - [Check a shortcut](https://tavisrudd.github.io/ergodis/demos/shortcut) —
     how an independent checker proves a proposed reduction safe or refutes it
     with a concrete counterexample.
   - [Every budget at once](https://tavisrudd.github.io/ergodis/demos/budgets) —
     combining Datalog reachability with exact multi-budget discrete
     optimization in one browser session.

## Model checking (TLA+ / finite-state protocols)

Ergodis is not a drop-in TLA+, TLC, or Apalache replacement, but it already
covers finite-state safety checking directly:

- **Reachability and safety invariants:** Encode a finite transition system in
  positive Boolean Datalog (`ergodis-rules` or `ergodis-datalog-module`) to
  compute exact reachable states in milliseconds, with a
  soundness-and-completeness certificate proving no reachable bad state was
  missed.
- **Shortest counterexample traces:** Weighted min-plus rules
  (`RecursiveSession`) find the shortest path from an initial state to an
  invariant violation, including on cyclic state graphs.
- **Symmetry reduction and CEGAR checks:** Quotient and orbit compilers
  collapse interchangeable processes with proof, and `Evolve` + `ergodis-verify`
  admit sound reductions or refute unsound ones with concrete counterexamples.

Current limits and planned exploration:

- **No TLA+ / PlusCal / Veil frontend:** Transition systems are written in
  Datalog, bounded Rel, JSON, or Rust.
- **Finite bounded domains (plus Lean 4 backend):** Like TLC or Alloy/Forge,
  Ergodis checks finite instantiations. For Lean 4 workflows, the included
  [WeightedRules Lean 4 package](../lean/README.md) exposes `ergodis_solution`,
  `ergodis_improvement`, and `ergodis_support_solution` term elaborators that
  invoke `ergodis-rules-module` during elaboration and check certificates by
  Lean kernel reduction with zero added axioms.
- **Planned exploration:** We plan to explore adding **temporal logic,
  liveness, and fairness** (`<>`, `[]<>`, `~>`, lasso/Büchi cycle checking) and
  broader **stratified negation and universal quantifiers** beyond positive
  Datalog and bounded Rel.

## Liquid refinement types in browser WASM (`QF_UFLIA`)

For Liquid-style refinement type systems (such as `liquid-shplait` or
`liquid-fixpoint`), `crates/ufidl` (`ergodis-ufidl`) provides a self-contained,
proof-producing `QF_UFLIA` solver and independent solver-free verifier compiled
to both native Rust (`ergodis smt` CLI and Rust library) and browser WebAssembly
(`checkUfidlJson`, `verifyUfidlJson`, and `runSmtLib` in `ergodis_wasm`, adding
about 155 KiB gzipped to the WASM bundle):

- **SMT-LIB 2 frontend:** `SmtSession` (`ergodis smt` / WASM `runSmtLib`) reads
  incremental SMT-LIB 2 scripts with an iterative reader (`declare-const`,
  `declare-fun`, `declare-sort`, `define-fun`, `assert`, `push`/`pop`,
  `check-sat`, `get-model`, and `:global-declarations`). It lowers `let`, `ite`,
  Boolean terms (including as function arguments), n-ary `distinct`, chained
  comparisons, and nested `and`/`or`; `define-fun` and declarations follow
  `push`/`pop` scoping. Wide integer literals lower to exact radix chains over
  auxiliary terms; large atom bounds, coefficient sums and expression arithmetic
  beyond 64 bits use the same encoding. Refutations use the existing
  certificate format, and a model lists the values beyond 64 bits exactly
  beside its 64-bit values. Unsupported and over-limit inputs return typed
  refusal codes, including undeclared symbols, `div`/`mod`/`abs`, nonlinear
  products, capacity and nesting limits, and the deadline.
- **CDCL(T) search:** `check_vc_cdcl` runs a conflict-driven clause-learning
  Boolean core with two watched literals, 1-UIP clause learning, decisions
  from an activity heap (VSIDS-style) with saved phases, and Luby restarts.
  In `ergodis smt`, search limits are sized from the machine — a
  learned-memory ceiling plus an optional `--timeout` — rather than fixed
  branch counts; the WASM `runSmtLib` entry point keeps fixed default limits.
- **Incremental exact simplex for the arithmetic theory:** Each input gets one
  sparse Dutertre–de Moura simplex tableau over a two-tier exact rational
  carrier (`i64/u64` inline fast path with automatic `BigInt` promotion).
  Integer bounds are asserted and retracted with the search trail, and the
  tableau is checked after every Boolean propagation, not only at a full
  assignment. The leaving row is the least violated one, with Bland's rule as
  the fallback. Arithmetic conflicts become Farkas lemmas over the original
  constraints, and EUF congruence conflicts are explained by exactly the
  equalities and congruence steps they used. Integer search branches on a
  single term and switches to branching on a row's integer part when the same
  term keeps being split. A term in linear equations that keeps being split
  takes a lattice step: unimodular column operations give the integer
  solutions of its equations as fixed forms and free parameters, whose
  rounding may give a model at once and whose forms give further splits.
  Every kind of split is recorded in the certificate.
- **Non-CDCL entry point with a `QF_UFIDL` fast path:** `check_vc` decides a
  single refinement obligation by explicit case splitting. Pure
  difference-logic obligations (`0 <= i`, `i < len(xs)`, `j == i + 1`,
  `x != 0`) run through a Goldberg–Radzik negative-cycle kernel with
  presized buffers, with EUF congruence closure and Nelson–Oppen trichotomy
  splits; general linear obligations (`len(append(xs, ys)) == len(xs) + len(ys)`,
  `2*mid <= lo + hi`, `2*x + 3*y == 5`) use an exact-rational Dual Simplex with
  Bland's rule, exact integer GCD tightening, and integer branch-and-bound
  (`IntegerBranch`).
- **Independent solver-free verification (`ergodis_ufidl::verify`):** Depends
  only on the wire contract — never imports the simplex or the solver. Every
  `Valid` verdict carries a checkable proof tree of negative cycles, Farkas
  multipliers (verifying exact rational cancellation to `0` and strictly
  negative RHS), congruence steps, case splits, or a `CdclTheory` refutation;
  every `Invalid` verdict carries a concrete congruent integer counterexample
  model. For a `CdclTheory` refutation the verifier re-encodes the input,
  checks each theory lemma (Farkas or negative cycle), checks each recorded
  integer or trichotomy split, and replays the learned-clause trace by reverse
  unit propagation. `ergodis smt` checks every `unsat` certificate and every
  `sat` model by default; `--no-check` skips checking for timing runs, and
  `--check-time` reports solve and check times separately.
  `--congruence early` checks congruence of function applications after
  every propagation fixpoint, and `--congruence complete` only at complete
  assignments. Without the option, the kind of each check's input chooses. The
  answers are the same and the search path differs, so neither is faster on
  every input. `--seed N` changes how
  the search breaks ties between equally active variables. Under either
  option every answer given is the same, while the time, and whether a run
  ends at a limit with `unknown`, vary. `--race` decides each check with two
  searches on two threads, one in each congruence mode, and returns the
  first answer; it may answer sooner but is not certain to, since each
  search gets half the memory budget and the threads cost time to start.
- **Standard benchmarks:** On the 659-file SMT-LIB 2025 `QF_UFLIA` benchmark
  set, Ergodis decides 580 files with checked certificates and gives Z3's
  answer on every file it decides. Z3 with proofs on decides 26 files that
  Ergodis does not: 24 files with integers beyond 64 bits, which the measured
  version refused, and 2 it does not finish within 10 s. See the
  [SMT-LIB comparison](../BENCHMARKS.md#smt-lib-qf_uflia-against-z3).
- **Try it live:** [Liquid refinement types & SMT-LIB2 demo](https://tavisrudd.github.io/ergodis/demos/liquid).
  [How refinement-type obligations are checked](refinement-checking.md)
  walks one obligation from its text to its checked certificate.

## Pairing Ergodis with Z3 in a type system

Ergodis does **not** try to replace Z3's full SMT-LIB2 theory stack (arrays,
bitvectors, strings, nonlinear arithmetic, or quantifiers / E-matching).
Instead, the two complement each other cleanly in an IDE or gradual/refinement
type checker:

- **Ergodis (in-browser WASM, sub-ms to ms):** Handles the high-frequency
  structural and linear-refinement layer — control-flow/data-flow reachability,
  program slicing, shortest blame paths, finite discrete optimization, and
  `QF_UFLIA` refinement obligations — with independently checkable certificates
  and zero server round-trips.
- **Z3 (SMT backend):** Handles non-`QF_UFLIA` theory obligations (arrays,
  bitvectors, strings, nonlinear invariants, quantifiers) only on the residual
  slice that Ergodis identifies as relevant.

## Calling the browser WASM engine from JavaScript / TypeScript

The `wasm/` package compiles both the core engine and the Datalog provider
module (`ergodis-datalog-module`) to `wasm32-unknown-unknown` behind dedicated
Web Workers:

```sh
# Build the browser WASM package and Datalog provider locally
nix run path:./nix#wasm-build
nix run path:./nix#serve
```

Inside a browser app, `DatalogClient` evaluates programs off the main thread
using either JSON (`form: 'wire'`) or canonical ascending-integer binary columns
(`datalog-prepared-request.v1`) and invokes the independent checker in the same
Worker:

- `DatalogClient.evaluate(request)` — returns derived relations plus the
  soundness-and-completeness certificate and checker verdict.
- `RecursiveSession` — evaluates weighted min-plus recursive rules (shortest
  explanation/blame paths) and supports incremental retraction checks.
- `ergodis-verify` — compiles to WASM with zero dependency on the solver or host
  runtime, making it a concrete, auditable trusted computing base (TCB) for
  courses and IDE trust boundaries.

See [Browser / WebAssembly guide](../wasm/README.md),
[Datalog certificates](datalog-certificates.md), and
[Weighted-rule contract](rule-contract.md) for the exact schemas and contracts.

## Ideas for student and formal-methods projects

1. **Browser-native program slicer with certified "unaffected" regions:**
   Lower a small functional language's AST / IR (e.g., Pyret or a core lambda
   calculus) into Datalog facts, compute forward/backward slices in Ergodis
   WASM, and let students inspect both the derivation tree for included lines
   and the completeness certificate proving excluded lines cannot be affected.
2. **Shortest-path static debugger (min-plus blame traces):**
   Encode set-based type/flow constraints as weighted recursive rules in
   `RecursiveSession` so the IDE highlights the *shortest* flow path from a
   value constructor to a type mismatch, rather than an arbitrary Prolog trace.
3. **Hybrid Ergodis + Z3 refinement-type checker:**
   Use Ergodis Datalog in the browser to slice only the definitions and flow
   paths relevant to a refinement obligation, then discharge only the trimmed
   arithmetic predicate with Z3.
4. **Teaching proof-checking and TCB design with `ergodis-verify`:**
   Because `ergodis-verify` depends only on `ergodis-contract` (never on the
   solver), students can intentionally introduce bugs into a solver or tamper
   with certificates and watch the independent checker catch missing tuples or
   invalid reductions with concrete counterexamples.
5. **Agent-proposed invariants with counterexample feedback:**
   Pair an LLM or heuristic proposer with Ergodis's admission checker (see
   [AI agent cheatsheet](agent-guide.md)) so students see how untrusted
   generators can be safely bounded by an exact verifier.

## Current boundaries

- **Positive Datalog in the core WASM module:** `ergodis-datalog-module`
  currently supports positive Boolean Datalog and `ergodis-rules` supports
  nonnegative weighted min-plus rules. General stratified negation is not yet
  exposed in the core WASM Datalog module (bounded scoped negation is under
  active development in `ergodis-rel-frontend` / `ergodis-rel-driver`).
- **Scoped SMT-LIB 2 (`QF_UFLIA` only):** `ergodis smt` and WASM `runSmtLib`
  support incremental `QF_UFLIA` scripts and return a reason code for
  unsupported operations such as `div`/`mod`/`abs`. A check with very
  large integers runs on a single search thread, also with `--threads`, and
  `--race` refuses it with `race-unsupported`.
  Z3 decides files of the standard `QF_UFLIA` benchmark set that Ergodis does
  not, mostly in its Certora family, where integers exceed 64 bits. Ergodis
  accepts integers beyond 64 bits but does not yet decide those files. Pair
  with Z3 when you need those results, arrays, bitvectors, strings, nonlinear arithmetic, or quantifiers.
- **License and toolchain:** Public core is `AGPL-3.0` (commercial licensing
  available) and pins Rust `1.95.0` via `rust-toolchain.toml` and `nix/`.
