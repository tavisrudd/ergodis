# Changelog

Releases that change only documentation are left out. Each release's full notes
are in the message of its Git tag's commit.

## 0.4.0 (2026-12-30)

Larger selections and rule programs, a new command for three kinds of SAT formula, and
`assign` runs that finish more often and say more when they stop:

- **`select`** takes up to 65,535 groups and checks its answer without holding the whole
  proof. It also takes `--timeout`.
- **`ergodis sat`** decides parity, pigeonhole and clique formulas, and can write a proof that
  an outside checker reads.
- **`assign`** finishes many problems that ran without an end. When it stops, it returns its
  best plan and a number of jobs that no plan can pass.
- **`reachable` and `least-costs`** take up to 1,024 labels, where the limit was 32.
- **`smt`** reports up to five mistakes at once and decides equations with very large numbers.

Read the next section before you update. Most of its entries concern Rust code.

### Changes that can break existing use

- A program that reads the limit of the error `memory` of `select` finds bytes, where it
  found table entries. The error `certificate-memory` now has no number: it means that the
  system refused the memory for the check.
- In Rust, `ScoreRetention` has the new variant `Checkpoints` and is
  `#[non_exhaustive]`, and the `Error` of
  `ergodis_contract::capacity_selection` the new variants `Memory` and `Stopped`.
- `smt` refuses a `:named` label that is already the name of a constant, a function or
  another label, with the code `name-taken`, and a later declaration of a label's name.
  The label was ignored, and the name kept its first meaning.
- `smt` refuses a `:named` label on an expression that uses a name bound by a `let` around
  it, or a parameter of a `define-fun`, with the new code
  [`label-scope`](docs/errors.md#label-scope). SMT-LIB does not allow such a label, and it
  was ignored. Leave it out.
- A stopped `assign` whose best plan has as many jobs as any plan can have now exits with
  status 0, and Python and npm return the plan. It ended with a limit error.
- In the npm package, a capacity, load, weight, budget or cost beyond 2^53 - 1 gives an
  `ErgodisInputError` with the code `number-range`. It gave an `ErgodisTypeError` with
  `inexact-number`, whose advice to pass a bigint could not work.
- The npm types refuse three calls that always failed when run: text and number labels
  in one row, five values in one option, and a function as a group.
- Every subcommand that prints an answer exits with status 1 when its standard output
  is closed, as with `>&-`. It exited with 0, and the answer was lost. Send an answer
  that you do not need to `/dev/null`.
- In Rust, `StoppedPlan`, `CountBoundCertificate`, `AssignOutput` and
  `BoundReplayError` are now `#[non_exhaustive]`, because the first three have new
  public fields and the last has the new variant `LargerPlan`. Code outside the crate
  can no longer build these structs with a struct expression, not even with `..`; for a
  `CountBoundCertificate`, start from its `default()` and set the fields. A pattern for
  one of the structs needs `..`, and a `match` on the error needs a `_` arm. The prices
  in a `CountBoundCertificate` are over its `denominator`, which is often no longer
  `DUAL_DENOMINATOR`.
- In the `ergodis-sat` crate, `Cnf::parse` refuses a clause of more than 1,024 literals as
  `Refusal::NotApplicable(Shape::Width)`. It gave a `Capacity` refusal of
  `Resource::ClauseWidth`. `Refusal::is_clause_width` is gone: compare with the new value.
  The functions of `ergodis::sat` that parse a source return the same refusal inside
  `StructuredSatError::Refused`. The text of a `NotApplicable` refusal is now in words,
  and the example `vlsat_clique_certificate` says that a fixed-width limit was exceeded,
  where it printed `ClauseWidth capacity 1024`.
- In the `ergodis-sat` crate, `cnf::scan_dimacs_clauses` is no longer public. Read a source
  with `Cnf::parse`, or with `Cnf::parse_with` to refuse clauses by width as they are read.
  Both give each clause sorted, without duplicate literals, and a tautology only as such;
  the clauses as written are no longer available.
- In Rust, `ergodis::sat::xor` no longer has `decide_parity`, `decide_parity_counted`,
  `decide_parity_profiled`, `ParityDecision`, `ParityProofMode` and
  `ParityLimits::classify_parse_error`. Use `certify_parity` or `certify_parity_counted`,
  which return the certificate. `parity_candidate` gives an answer without one, but it does
  not check the assignment that it returns: check it against the clauses yourself. Convert a
  parse error with `StructuredSatError::from`: a malformed source is then `Format`, also
  when its header claims more variables or clauses than the limits allow, and a clause of
  more than 1,024 literals is refused for its width under any header. The example
  `xor_certificate` loses `--proof-free` and `--algebra`, and its note on standard error the
  fields `proof_mode`, `algebra_ns` and `algebra_diagnostic`.
- In Rust, `WeightedRepairProblem::replay_count_bounds` returns a `CountBoundReplay` in
  place of a number: `ProvedOptimal` when it has shown that no plan has more demands, and
  otherwise `RecordsChecked`. Both hold the number that it returned. It also refuses a result
  whose loads or unmatched demands are not those of its plan.
- In Rust, `DominanceReplayError` has the new variant `DominatorDeleted`, for a record
  whose dominator the same layer deletes. A `match` on the error needs an arm for it.
- In Rust, `SurfaceError` has the new variants `MemoryRefused`, for a table or certificate
  whose memory the system did not give, and `Stopped`, for work that its caller stopped. A
  `match` on the error needs an arm for each.
- In Rust, `DominanceStorage::begin_solve` clears the limits that `prepare` set. A scan
  after it needs a new call of `prepare`; without one, `certified_pareto_keep_into`
  returns `false`, as it does whenever it declines a frontier.

### Parity, pigeonhole and clique formulas

- `ergodis sat FILE.cnf` solves a formula in DIMACS CNF that consists of parity constraints,
  and checks the answer against the clauses. It prints `s SATISFIABLE` with the model,
  `s UNSATISFIABLE` or `s UNKNOWN`, each with exit status 0
  ([guide](docs/getting-started.md#solve-a-parity-pigeonhole-or-clique-formula)). For other
  formulas, use a general SAT solver such as Kissat or CaDiCaL.
- `ergodis sat` also prints `s UNSATISFIABLE` for a formula in which too many clauses compete
  for too few choices, such as a pigeonhole formula or the colouring of a graph with a large
  clique, whatever the numbers and signs of its variables. In Rust, `ergodis::sat::pigeonhole`
  has the search and its checker.
- With `--proof PROOF`, `ergodis sat` writes a proof of its answer, a model or a refutation,
  in VeriPB's pseudo-Boolean format. CakePB, a formally verified checker from another
  project, checks it against the formula ([how](docs/sat-proofs.md)). In Rust,
  `write_parity` and `write_clique` in `ergodis::sat::proof` write the same proofs.
- In Rust, the text of `StructuredSatError::Certificate` no longer says "parity".

### Assignments

- A stopped `assign` also gives a number of jobs that no plan can pass: `at_most` in the
  printed plan and on the Python error, `atMost` on the npm error, and in the message
  when it is less than the number of jobs ([how it is proved](docs/errors.md#max-work)).
- `assign` and `schedule` finish many problems that ran without an end, in which only
  some of the jobs fit several capacities, among them most that pack many jobs onto
  equal machines. A few of those still do not finish, mostly where the best plan has
  fewer jobs than the bound `at_most` allows. The plan can differ from the one 0.3.0
  gave, and so does `work`; the number of jobs is the same.
- `assign` and `schedule` check that a plan fits the capacities before they return it, and
  so do Python, npm and the scheduling models of `demo-app`. A plan that does not is
  reported as the error `internal`, and nothing is printed in its place. No input is known
  that leads to one.
- `assign` and `schedule` compare fewer partial plans with each other in problems whose
  loads need more than 64 bits together, and in some with few capacities, so a search
  that finishes them is faster. `work` counts the comparisons made, so it falls for the
  same search. The same `--max-work` therefore gets further, and a search that it stops,
  or one that ends in another way than before, may return another plan with as many jobs
  or more. A finished answer has the same number of jobs.
- `assign` stops with the error `memory` and its best plan when the system refuses the
  memory that the search needs, or on Linux before the search takes more than three
  quarters of the memory that is available when it starts, within the limits of its
  container. The command was aborted, or ended by the system, without a plan, and in Python
  and npm the error was `solver-stopped`. `schedule` prints `{"refused": "memory"}`. In Rust,
  every solve can now return `SchedulerError::Refused` for `Resource::WorkspaceBytes`, also
  one without limits.
  A search that needs nearly all of the available memory finished before and can stop now.
- `assign` and `schedule` need less than half of the memory for long lists of jobs on few
  resources with small capacities, because they no longer keep partial plans that lead
  nowhere. In the npm package, some of these lists ended with `solver-stopped` and get
  their answer now.
- `assign` and `schedule` are faster on long lists of jobs with few resources and small
  capacities, with the same answers and the same `work`.
- `assign` and `schedule` run the same search with any number of threads, so the plan,
  `work` and the place where `--max-work` stops do not depend on `--threads`. With
  several threads they left out a first search for lists with few kinds of job that come
  up many times. For such lists, several threads now give another `work` and sometimes
  another plan with as many jobs, and a search that `--max-work` stops can give a larger
  or a smaller plan than before. Most take less time: with four threads, 1,146 jobs of
  six kinds on capacities of 292 and 754 take 0.02 seconds instead of 0.73. Some with
  large capacities take more: 28 jobs of seven kinds on 3,988 and 3,639 take 0.4 seconds
  instead of 0.04. Answers with one thread are unchanged.
- In Rust, `DominanceMode::Legacy` no longer compares all pairs of states. It still finds
  the same plan as `Exact` and records no deletion.
- In Rust, `StoppedPlan` holds the prices that prove `at_most`, and `replay_exhaustion`
  proves that no plan is larger than a given one, with code separate from the solver's.

### Selections

- `select` takes up to 65,535 groups, and tables of up to 256 MiB in place of 2,000,000
  entries for each group and 32,000,000 in all. A selection of 4,096 groups at a budget of
  100,000 is answered and checked. It ended with the error `memory`.
- `select` does up to four times as many table updates as before, 2^34 divided by the number
  of values plus one. A selection of 20,000 groups at a budget of 100,000 is answered and
  checked.
- The check of an answer no longer holds the whole proof, so a selection no longer fails
  because its proof is too large. For many groups the check needs little more memory than
  the answer. A proof that needs more than 2^33 comparisons is refused with the new code
  [`certificate-work`](docs/errors.md#certificate-work). A large selection that was refused
  at once can now run for a minute or more; `--no-check` skips the check.
- The check of a selection needs 33 to 68 per cent of the instructions that it needed, and
  `select` with its check 42 to 79 per cent, on all but the smallest inputs, because the
  check compares values in 64 bits. Totals beyond about 4.6 × 10^18 are still compared in
  128 bits.
- `select` takes `--timeout SECONDS`, and `timeout` in Python. When the time ends during
  the check, the answers come with the error, marked as not checked. In Rust,
  `select_within` does the same.
- In Rust, `ScoreRetention::Checkpoints` and `ScoreSurface::answers` answer large tables,
  `ScoreSurface::prove` has the verifier check answers, and `RowCheck` in `ergodis-verify`
  takes the bounds of a proof one layer at a time.
- `select` ends with the error `memory`, or `certificate-memory` for the proof, when the
  system refuses the memory that it needs, as under `ulimit -v` or in a page of a
  browser. The command was aborted, and in Python and npm the error was
  `solver-stopped`.

### SMT-LIB scripts

- Linear integer equations with numbers beyond 10^12 are decided like those with small
  ones: `(= (+ (* 2 x) (* 2 y)) 2000000000001)` is `unsat` at once, and equations
  between numbers of 40 digits get exact models. This holds wherever the number stands
  in the equation, and when the variables have bounds beyond 10^12.
- A check that meets a fraction beyond 64 bits goes on where it answered `unknown` with
  the reason `integer-range`: `(< 18446744073709551616 (* 2 x) 18446744073709551618)` is
  `unsat`. It still stops when it needs many such splits for one value.
- Checks with a number beyond 10^12 also try to round a fractional solution, as other
  checks do. Some that ran until a limit are `sat` at once.
- A `distinct` of 165 or more constants, and chains of 1,293 or more disequalities or
  two-part `or` terms, are decided. They answered `unknown` with the reason `capacity`.
- A check with a number past the limit of 2^1024 answers `unknown` in about a tenth of
  a second. One of 10,000 digits took six seconds.
- `smt` keeps within a limit on its address space, as `ulimit -v` sets, and within the
  memory limits of the control groups above its own. In most cases a check that needs
  more answers `unknown` with the reason `memory`. The process was aborted, and with
  `--format json` the answers of earlier checks were lost. That can still happen when
  the memory is small for the script itself ([memory of a run](docs/smt.md#memory-of-a-run)).
- In a container, `smt` no longer counts file cache as used memory. After much reading of
  files, small checks could stop with the error `memory` or answer `unknown`.
- A check whose formulas are too large for the memory of a container is refused with the
  error `memory` before it copies them. In a small container the system could end the
  process first.
- A comment ends at a carriage return too, not only at a line feed. In a file with
  carriage returns alone, everything after the first comment was skipped.

### Rules

- `reachable` and `least-costs` take up to 1024 different labels and 262144 facts, in
  the command and in the Python and npm packages. The limits were 32 labels and
  65536 facts. All paths of a graph can have 644 nodes, where 24 were possible before
  ([limits](docs/rules.md#limits)). `rules-cert` has the same limits. The documents and
  certificates keep their form, and `ergodis_verify::unlisted` checks those of
  the larger programs.
- Both commands take `--timeout SECONDS`, and `reachable` and `least_costs` in Python
  take `timeout`.
- An answer whose facts take more than 268435456 bytes is refused with `answer-size`
  before it is built. Only very long labels make one that large.

### Error messages

- `smt` reports up to five mistakes of a script at once, and counts the rest, instead of
  only the first. It leaves out those that correcting an earlier one could remove. A
  script from a pipe still gets only its first mistake
  ([when several are reported](docs/smt.md#errors-pipes-and-files)). The Python and npm errors list them in
  `diagnostics`.
- Errors of `compose`, `demo-app` and `rules-cert` name the place, the value found and
  what fits there.
- In Python, a solver killed before it reports an error always raises `solver-stopped`,
  also in a program that ignores `SIGCHLD`. `ergodis.run` no longer blames an `--input`
  option that the caller did not write.
- In a script whose lines end in carriage returns alone, `smt` counts the lines and quotes
  the one with the mistake, also in Python and npm. It gave line 1 for every place.
- `smt` says when it was given the name of a file in place of a script, or a script that
  starts with a byte order mark.
- `smt` says that using a `:named` label in a formula is not supported, and what to
  write instead. It asked for a declaration of the label.

### Output and files

- A JSON document of up to 64 KiB is printed in one write, so `| head -1` no longer
  makes the command fail on Linux.
- The distance commands write the file of `--evidence` or `--output` before they print,
  and `smt --dense-out` writes every certificate, also when the answers cannot be printed.
- The npm types accept facts whose type is a declared interface.

### Speed

- `ergodis select` with several budgets checks the shared part of its certificate once.
  A hundred budgets now cost about as much as one.
- `assign` in the npm package reads long lists of jobs faster. A call with a million short
  jobs takes about 4 seconds instead of 20.
- An `assign` that needs its longer search reserves memory as the search grows. In the npm
  package this took about 77 MiB at once, whatever the problem.

### Lean

- The Lean packages can prove that a least cost is exact and that an infinite cost
  means no derivation (`IsLeastCost`). `by ergodis` proves such goals, and the Lean
  checks refuse a program in which a derivable fact costs 4294967295 or more.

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
