# Changelog

Releases that change only documentation are left out. Each release's full notes
are in the message of its Git tag's commit.

## 0.3.1 (2026-12-23)

**Version 0.3.0 can give wrong answers in two rare cases.** Both are corrected. Check
results from 0.3.0 that could fall under one of them:

- **`assign` and `schedule` could give a wrong plan**, in the command, in Python and npm
  and in the Rust scheduler. The plan could load a resource beyond its capacity, or have
  the wrong number of jobs. This takes a long search that rules out more than about a
  million partial plans, or that runs short of memory. The one input of the command known to
  show it has more than 4,000 jobs and runs for ten seconds. To check a plan, compare
  `total_loads` (`totalLoads` in npm) with the capacities. A plan that fits can still have
  too few jobs, so solve a problem with a long search again. Version 0.2.0 has the same code
  in its scheduler.
- **`smt` could answer `unsat` for a script that is `sat`**, with a certificate that the
  checker accepted. Only scripts with `(set-option :global-declarations true)` after a
  `push` are affected, if they then define something that uses a name from that level,
  `pop` the level and declare the name again. The definition was taken to use the new name.

### Changes that can break existing use

- `smt` refuses `(set-option :global-declarations ...)` after the first declaration,
  definition, assertion or `push`, with the code
  [`late-option`](docs/errors.md#late-option). SMT-LIB allows it only before them. Move the
  option to the top of the script.

### Documentation

- The commands in the README that run Ergodis from a checkout started the web server
  program and failed. They now name the program `ergodis`.
- The README said that `ergodis-verify` checks a certificate of every answer. `assign` and
  `schedule` give none, and `smt` has a checker of its own.
  [Independent verification](docs/verification.md) now says what is checked for each
  command.
- The README says that Z3 decides 606 of the 659 files of the SMT-LIB comparison, against
  580 for Ergodis, and how to add the Rust library from crates.io.

## 0.3.0 (2026-12-18)

**Version 0.2.0 gives misleading answers in four cases.** Each is now refused
with an error. Check results from 0.2.0 that could fall under one of them:

- Least-cost rules in which a fact costs 4294967295 or more. The fact was
  reported as unreachable, with a certificate that the checker accepted. The
  error now names the fact ([limit](docs/rule-contract.md#the-largest-cost)).
- SMT-LIB scripts whose sorts do not match, such as a Boolean passed to a function
  of integers, or constants of two declared sorts compared with `=`. They were
  answered.
- `get-model` after an assertion, declaration or scope has changed since the last
  `check-sat`. It printed the earlier model, or panicked after a new constant.
- `(check-sat p)`, which is not standard SMT-LIB. It was answered without the
  assumption `p`.

### New packages and commands

- The Python package contains the solver and adds `assign`, `select`, `smt`,
  `reachable` and `least_costs`, from Python 3.10 ([examples](python/PYPI.md)).
- The new npm package `ergodis` runs `assign`, `select`, `smt`, `reachable` and
  `leastCosts` in Node and in the browser, directly, or in a Web Worker or a Node
  worker thread. It has no dependencies and includes TypeScript types
  ([examples](wasm/npm/package/README.md)).
- The solver crates share one version number and are packaged for crates.io.
- `ergodis assign` assigns as many jobs as fit several capacities and names each
  job's option by its position
  ([guide](docs/allocation-specializations.md#assigning-jobs-from-a-json-document)).
- `ergodis select` finds the best weighted selection within one capacity, for
  one or many budgets, and checks each answer's optimality certificate
  ([guide](docs/allocation-specializations.md)).
- `ergodis reachable` and `ergodis least-costs` take rules as text and facts with
  text or integer labels, and print every fact that follows, or the least cost of
  each, with its checked certificate ([guide](docs/rules.md)). In Rust they are
  `ergodis::rule_io`, under the new feature `rules`, which `cli` includes.

### Changes that can break existing use

- `ergodis schedule` takes `--max-work` in place of `--max-transitions`, its
  answer reports `work` in place of `transitions_examined`, and a run stopped by
  that limit prints `{"refused": "max-work"}`. Work counts search steps and
  comparisons. It repeats exactly for the same input and options and grows with
  time, but the time for one unit differs between problems. In Rust,
  `ScheduleLimits::max_transitions` is now `max_work`.
- In Python, `Client` and the character sums are imported from `ergodis.client`
  and `ergodis.character`.
- `ergodis smt` refuses an operator with too few or too many arguments, such as
  `(+)`. It still accepts `and`, `or`, `+` and `*` with one argument.
- `ergodis smt` checks its options before it runs. `--threads 0`, `--threads -3`
  and `--timeout -1` exit with status 1, not 2. A `--timeout` too large to count,
  such as `1e300`, sets no limit.
- `ergodis smt` refuses commands with parts missing or left over, such as
  `(check-sat p)`, `(set-logic)` and `()`, a `let` that binds one name twice, and a
  `define-fun` with two parameters of one name. Version 0.2.0 ignored the extra
  parts.
- Refutation files that 0.2.0 wrote with `--dense-out` for scripts with integers
  outside 64 bits may no longer check
  ([why](docs/smt-dense-certificates.md#source-identity)).
- The Rust changes are listed [below](#rust-libraries).

### Assignments

- `schedule` answers many problems with several capacities in which only some of
  the jobs fit in hundredths of a second, where it used to take seconds or not
  finish. The problems measured had 60 jobs of two options on four capacities, or
  20 jobs of three options on eight; others of these sizes still take long
  ([guide](docs/allocation-specializations.md#assigning-jobs-from-a-json-document)). It decides the jobs cheapest first in the prices of a
  linear-relaxation bound, and drops each partial plan that the bound shows
  cannot assign more jobs. The optimal count is unchanged; among several optimal
  plans a different one may be returned. Problems with more than 64 capacities
  or 4096 jobs run without the bound. `assign` runs the same search.
- `schedule` and `assign` first make a plan in one pass over the jobs, and return
  it when it assigns every job that can be assigned, or as many as the bound or
  the capacity divided by the least load of an option allows. Such a plan is
  returned whatever the limits, and `schedule` then prints `first-fit` as the
  `backend`. Giving 24 equal jobs to 24 people used to take 20 to 30 seconds.
- `schedule` answers small problems over many or large capacities that it used to
  refuse as too large, such as 3 jobs that each need one of 60 people.
- `schedule` and `assign` check their limits after each block of work, so a stop
  can pass the work limit by up to one block, and the timeout by the time that
  one block takes, usually a few milliseconds. A block is a layer's transitions,
  or pruning of at most about 2^22 comparisons, unless a frontier holds more than
  2^22 states, or 2^24 lattice cells.
- An `assign` run stopped by a limit prints the best plan found so far on standard
  output, with exit status 1, and its message says how many jobs that plan
  assigns. The Python and npm packages give the plan as the error's `best`. A
  larger work limit never gives a smaller plan. A stopped run whose plan assigns
  every job has the answer and returns it.

### SMT-LIB scripts

- Each command runs as soon as it arrives, and its answer is printed at once, so a
  program can drive `ergodis smt` over a pipe ([guide](docs/smt.md)).
- `ergodis smt FILE` reads the script from a file, as `--input FILE` does. `assign`,
  `select`, `reachable` and `least-costs` take a file in the same way.
- Many linear equations over unbounded integers are decided from their integer
  solutions, as in `(= y (* 5 (+ y x z (- 1))))` or
  `(= (* 1000000007 x) (+ (* 998244353 y) 1))`. The search used to run without end
  on the first and answer `unknown` on the second. Some small equations with large
  coefficients still answer `unknown`
  ([limits](docs/smt.md#integers-beyond-64-bits)).
- Long chains of differences such as `x0 < x1 < ... < x99999` are decided in well
  under a second, with a checked model or refutation. They used to answer
  `unknown` from about 1,300 variables on.
- A check whose assertions no longer use an integer outside 64 bits is answered.
  Version 0.2.0 refused every later satisfiable check once such a number had
  appeared, even after `pop` removed it or in a definition that nothing used.
- `--format json` prints the answers as one JSON document: the printed text, and
  for each `check-sat` its answer, the value of every constant for `sat`, whether
  the certificate was checked, and the reason for `unknown`
  ([guide](docs/getting-started.md#check-an-smt-lib-script),
  [reasons](docs/smt.md#when-a-check-answers-unknown)).
- A timeout also stops the preparation of a large script and arithmetic on integers
  of thousands of digits, and the search state is freed in the background, so the run
  ends soon after the limit. Every check left in the script then answers `unknown`.
- Models give a constant of a declared sort that sort and an abstract value, such
  as `(as @0 S)`, and quote a name that is not a plain SMT-LIB symbol or is a
  reserved word, so `|a b|` reads back as one name.
- With `:global-declarations` on, a declaration is kept after `pop` when its name
  was also declared as a type, or as a constant or function, earlier in that
  level. It used to be forgotten.
- Scripts with a function named `||` are answered. They used to be refused.

### Error messages

- `assign`, `select`, `reachable`, `least-costs` and `smt` say what is wrong and
  where. Each error has a stable code ([list](docs/errors.md)), and
  `--error-format json` prints the same report for programs.
- `assign`, `select` and the rule commands report up to five mistakes at a time,
  and state each limit with the amount that the problem needs.
- `smt` marks the place of a mistake in the script. It explains a name that is not
  declared, that `pop` removed, or that is an operator in other languages, quotes
  an argument of the wrong type with the declaration that shows why it does not
  fit, and gives the nearest name for a misspelled command or type.
- `smt` says how to write `exists`, `div`, `mod`, `xor`, `abs` and decimal numbers
  with what it supports, where that keeps the meaning of the script, and how to
  prove a `forall`, which it cannot assume.
- `smt` gives the number in the message of a limit on arguments, formulas or
  memory. A function of more than 16 arguments is refused where a formula uses it;
  it used to be refused at the next `check-sat`, even after `pop`.
- `hall` refuses a graph beyond its stated size before it allocates memory.

### Rust libraries

- The new crate `ergodis-report` holds the type of an error report.
- `WeightedRepairProblem::solve_mixed_radix` compares each state only with those that
  can dominate it. Its answers and counts are unchanged.
- `WeightedRepairProblem::with_count_bound` turns on the bound that `schedule` uses,
  and the first plan that the adaptive solves may return without a search.
  Each partial plan it drops is recorded in the new public field
  `WeightedParallelRepairResult::count_bound` (a `CountBoundCertificate`, empty by
  default), so code that builds that struct with a literal must set it, for
  example to `Default::default()`. `replay_count_bounds` checks that the returned
  plan fits and redoes each record's arithmetic against it. Like
  `replay_dominance`, it takes each record as given and is not a proof that the
  plan is optimal.
- In `ergodis-ufidl`, `SmtError` is `#[non_exhaustive]` and has a `report`, which
  holds the message, the code and the output that `SmtError::output` held. It no
  longer implements `Eq` or `From<Refusal>`. `SmtError::offset` is the start of the
  use of a defined function when the mistake is in its body; it used to be `None`.
- `Refusal` has no text and no `code` of its own any more. `SortMismatch` and
  `Arity` hold the sorts or counts expected and found, the function or operator,
  and where it was declared, in place of a name. `StaleModel` is new.
  `ArgumentCapacity`, `DistinctCapacity`, `TermCapacity`, `FormulaCapacity` and
  `Memory` replace `NodeCapacity` and `SolverCapacity`, and `Internal` is a failure
  of the solver. A `define-fun` without parameters that uses its own name is
  `RecursiveDefinition`, as one with parameters is; it used to be `Undeclared`.
- `SmtCheck::outcome` and `SmtResult` build the data that `--format json` prints.
  `MemoryNeed` is new.
- `solver::IdlWorkspace`, `solver::IdlOutcome` and `solver::DiffEdge` are removed.
  `check_vc` decides difference logic with the same method as the search.
- The number of pairs that a `distinct` compares is counted in 64 bits on every
  platform, also where `usize` has 32.

## 0.2.0 (2026-12-14)

- Exact phasor moments, their signed loss gradients and the inverse map, in
  `ergodis::phasor_moments` ([guide](docs/phasor-moments.md)).
- `ergodis-modular`, a crate for exact arithmetic modulo word-size primes.
- `ergodis schedule` accepts `--max-transitions` and `--timeout`, and reports a
  typed refusal when it reaches either limit.
- Weighted selection under one capacity has an independent Python reference
  ([guide](docs/allocation-specializations.md)).
