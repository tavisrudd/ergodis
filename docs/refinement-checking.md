# How Ergodis checks refinement-type obligations

A refinement type checker such as Liquid Haskell reduces a program to
verification conditions (VCs): implications between facts the program
establishes and a refinement it must satisfy. Ergodis decides those
implications in the quantifier-free logic `QF_UFLIA` (linear integer
arithmetic with uninterpreted functions). Every `valid` or `invalid` answer
carries a certificate that a separate checker replays without the solver. The solver
and checker are the `ergodis-ufidl` crate in [`crates/ufidl`](../crates/ufidl).
They run natively and in the browser; the
[Liquid refinement types demo](https://tavisrudd.github.io/ergodis/demos/liquid)
runs them in a WebAssembly worker, and every example on it can be edited.

This page follows one obligation from its text to its checked answer, then
describes the second solver path for SMT-LIB scripts, the certificate
formats, and the current limits.

## From a refinement to a verification condition

Take `append` on non-empty lists with the measure `len`, in Liquid Haskell
syntax:

```text
append :: xs:{v:[a] | len v >= 1} -> ys:{v:[a] | len v >= 1} -> {v:[a] | len v >= 2}
```

with the specification `len(append(xs, ys)) == len(xs) + len(ys)`. The
obligation for the result is

```text
len(xs) >= 1  &&  len(ys) >= 1  &&  len(append(xs, ys)) == len(xs) + len(ys)
  =>  len(append(xs, ys)) >= 2
```

A VC is valid when every integer assignment and every interpretation of the
functions that satisfies the assumptions also satisfies the goal. Ergodis
decides this as unsatisfiability of `assumptions && !goal`: an unsatisfiable
conjunction means the VC is valid, and a satisfying assignment is a
counterexample.

The solver's input is a `RefinementVc` (in
[`contract.rs`](../crates/ufidl/src/contract.rs)): a list of terms, a list of
assumption formulas and a goal formula. Terms are numbered; term 0 is the
constant 0, and every other term is an integer variable or an application
`f(t1, ..., tk)` of an uninterpreted function to earlier terms, with between
1 and 16 arguments. The demo's parser turns the obligation above into seven
terms:

| Id | Term                  |
|----|-----------------------|
| 0  | `0`                   |
| 1  | `xs`                  |
| 2  | `len(xs)`             |
| 3  | `ys`                  |
| 4  | `len(ys)`             |
| 5  | `append(xs, ys)`      |
| 6  | `len(append(xs, ys))` |

Every term denotes an integer. A list variable such as `xs` is an integer
too, and functions map integers to integers; since the formulas only compare
lists by equality and pass them to functions, this loses nothing. A measure
is an uninterpreted function like any other: `len` has no definition, so a
fact such as `len(xs) >= 0` holds only if an assumption states it.

Formulas are Boolean combinations (`and`, `or`, `not`, `implies`) of four
atom kinds:

| Atom        | Meaning                    | Typical source                    |
|-------------|----------------------------|-----------------------------------|
| `diff_le`   | `a - b <= c`               | `0 <= i`, `i < n`, `j == i + 1`   |
| `linear_le` | `sum of k * t <= c`        | `2*mid <= lo + hi`                |
| `eq`        | `a == b`                   | `xs == ys`, `f(x) == f(y)`        |
| `neq`       | `a != b`                   | `x != 0`, `xs != ys`              |

Strict comparisons become non-strict ones over the integers (`a < b` is
`a - b <= -1`). An equality or disequality between two terms becomes an `eq`
or `neq` atom, which congruence closure reads; any other equality becomes two
inequalities and any other disequality a disjunction of two. In the example,
`len(xs) >= 1` is `diff_le(0, 2, -1)`, that is `0 - len(xs) <= -1`, the
specification is two `linear_le` atoms over terms 2, 4 and 6, and the goal is
`diff_le(0, 6, -2)`.

The parser that produces these terms belongs to the caller. A refinement
checker emits the same structure from its own constraint language, and the
demo has a small infix parser for it. That parser names a function argument
that is an expression or a constant, as in `f(i + 1)`, by a fresh variable
`[i + 1]` and adds the assumption `[i + 1] == i + 1`; equal expressions share
the variable, so congruence still applies to them. The SMT-LIB path described
below has its own front end, which does the same for its function arguments.

## Two solver paths

| Entry point                        | Input                          | Search                                   | Used by                                      |
|------------------------------------|--------------------------------|------------------------------------------|----------------------------------------------|
| `check_vc`                         | One `RefinementVc`             | Case splitting over a relaxation         | `checkUfidlJson`; demo tabs 1–3              |
| `SmtSession` and `check_vc_cdcl`   | SMT-LIB 2 scripts              | CDCL(T): clause learning over theories   | `runSmtLib`, `ergodis smt`; demo tab 4       |

Both return the same result type, `CheckResult`: `valid` with an
`UnsatProof`, `invalid` with a model, or `budget_exceeded` when a search
limit is reached first. Both paths take the same certificates to the same
checker, `verify_result`.

## Deciding one obligation by case splitting

`check_vc` (in [`solver.rs`](../crates/ufidl/src/solver.rs)) converts the
assumptions and the negated goal to negation normal form and collects the
active facts of one branch: difference bounds, linear bounds, equalities,
disequalities and the disjunctions not yet split. For each branch it then
runs the steps below.

1. **Congruence closure.** Union-find merges the terms of every active
   equality and every pair bounded both ways by zero (`a - b <= 0` and
   `b - a <= 0`). Two applications of the same function whose arguments are
   pairwise merged are merged in turn, until nothing changes, and each such
   merge is recorded as a congruence step. In the `append` example none is
   needed; with the assumption `xs == ys`, `len(xs)` and `len(ys)` are merged
   by one step.
2. **Arithmetic relaxation.** When the branch has only difference bounds, the
   solver looks for a negative cycle in the constraint graph, with an edge for
   each bound and a pair of zero edges for each congruence step, using the
   Shortest Path Faster Algorithm (SPFA) on buffers reused across branches. A negative cycle refutes the
   branch; otherwise the shortest-path potentials are an integer assignment.
   With general linear bounds the solver runs an exact-rational dual simplex
   (Dutertre and de Moura's formulation, with Bland's rule), after dividing
   each linear bound by the greatest common divisor of its coefficients and
   rounding the constant down, which is exact over the integers. An
   infeasible tableau yields Farkas multipliers; a feasible one yields a
   rational assignment.
3. **Integrality.** If the simplex assignment gives a term a fractional value
   `v`, the branch splits into `t <= floor(v)` and `t >= floor(v) + 1`.
4. **Lazy splits.** The solver evaluates the remaining facts at the
   assignment and splits only on one that fails: a disequality whose two
   sides are equal splits into `a < b` and `b < a`; a disjunction that is
   false splits into its disjuncts; and two applications of one function
   whose arguments are equal in value but whose results differ split on an
   argument pair that congruence has not merged, into `a < b`, `b < a` and
   `a == b`. That last split is the functional-consistency check that lets
   arithmetic and congruence agree.
5. **Answer.** A branch with nothing left to split is satisfied by its
   assignment, which is returned as a counterexample. A VC is valid when
   every branch is refuted; the proof is the tree of splits with a refutation
   at each leaf.

The first branch of the `append` VC has three difference bounds and two
linear bounds, so the simplex runs over all five and refutes the branch
directly. The proof is one Farkas combination, each multiplier 1:

```text
 len(append(xs, ys))                      <=  1    (negated goal)
-len(xs)                                  <= -1    (assumption)
-len(ys)                                  <= -1    (assumption)
 len(xs) + len(ys) - len(append(xs, ys))  <=  0    (specification)
-------------------------------------------------
 0                                        <= -1
```

Every call stops at a split depth of 256 and when a rational in the tableau
would exceed 1,024 bits. The default limits, which the browser entry point
uses, add 4,096 branches, 8,192 shortest-path runs and 8,192 simplex pivots
for each VC. Reaching any limit returns `budget_exceeded`.

## Deciding SMT-LIB scripts with CDCL(T)

`SmtSession` (in [`smtlib.rs`](../crates/ufidl/src/smtlib.rs)) reads
incremental SMT-LIB 2 scripts: declarations, definitions, `assert`, `push`
and `pop`, `check-sat` and `get-model`. Lowering turns terms into the same
`RefinementVc` structure. A Boolean constant or Boolean-valued function `b`
becomes the atom `v >= 1` over an integer term `v`; an integer `ite`, and a
function argument that is not a plain term, become fresh terms with defining
assertions; an uninterpreted sort is represented by the integers. Each
`check-sat` asks whether the assertions in scope imply `false`, so a valid VC
is an `unsat` answer and a counterexample is a `sat` model. Input outside the
fragment is refused with a typed reason and a
[report that marks its place](errors.md) instead of answered: `div`, `mod`,
`abs`, products of two non-constant terms, undeclared symbols, sort errors and operators with the wrong
number of arguments. One form beyond the standard is accepted, because many
generators write it: `and`, `or`, `+` and `*` may have a single argument, which
is then the result. Integer literals and
expression arithmetic wider than 64 bits are lowered exactly through auxiliary
terms, and a model may hold values beyond 64 bits; the checker evaluates them
exactly. The limits of a
`RefinementVc`, such as a constant's magnitude of at most 10^12 and at most
16 function arguments, are enforced when `check-sat` builds the VC, so input
beyond them is refused there.

Each `check-sat` builds a `RefinementVc` from the assertions in scope and
decides it from scratch; the script is incremental, the search is not. When
a top-level conjunct is the constant `false` the answer is `unsat` with no
search. Otherwise the CDCL(T) search, `check_vc_cdcl` and its variants (in
[`cdcl.rs`](../crates/ufidl/src/cdcl.rs)), converts the formulas to clauses
with a Tseitin encoding, giving each distinct atom, up to negation, a Boolean
variable, and runs conflict-driven clause learning:
two watched literals per clause for unit propagation, clauses learned at the
first unique implication point (1-UIP) with non-chronological backjumping,
decisions on the most active variable in the polarity it last took, and
restarts on the Luby sequence. The theories work as follows.

- **Arithmetic.** One sparse simplex tableau per input has a column for each
  term and one for each distinct linear form of two or more terms, so every
  arithmetic literal is a bound on one column. Bounds are asserted and
  retracted with the Boolean trail and the tableau is checked after every propagation fixpoint, not only
  when the assignment is complete. An infeasible tableau gives a Farkas
  combination over the literals that asserted its bounds; the negation of
  those literals is learned as a clause and kept as a theory lemma.
- **Congruence.** By default congruence closure runs at each complete
  assignment. An early mode keeps the closure across theory checks and
  retracts it with the trail, so congruence conflicts are found sooner. The
  two modes give the same answers by different search paths. A structural
  scan of the assertions classifies each check, and the class picks the
  mode, or lets the two modes take turns; the choice changes only how the
  search runs.
- **Integers, disequalities and functions.** At a complete assignment the
  solver checks integrality, disequalities and functional consistency as
  `check_vc` does, but adds each split to the clause database as a clause
  instead of branching. An integer split is first made on one term; a term
  split more than twice is instead split on the integer part of its simplex
  row when that row gives a valid split, which helps when the other terms in
  the row keep compensating for it.
- **Linear equations over the integers.** A term in asserted linear
  equations that has been split eight times, and again at each doubling of
  that count, or whose value lies beyond the range the search splits, takes
  a lattice step. Unimodular column operations (extended gcd) give forms of
  the integer solutions: some fixed by the equations, the others free
  parameters. Rounding the parameters, and moving other terms or the free
  directions to repair a bound the rounding broke, may give integer values
  that satisfy every asserted bound, which end the check. Otherwise a free
  parameter is split when the term's row has no other term, and after
  sixteen splits a fixed form with a fractional value, which means the
  equations have no integer solution, is split so that both sides fail.
  Every split is on an integer linear form, a valid split that the
  certificate records like any other.

In the browser `runSmtLib` uses the same fixed limits as `check_vc`, on
decisions and simplex pivots; `ergodis smt` has no fixed decision or pivot
count and stops at a learned-memory ceiling, an optional timeout or the
1,024-bit rational limit. Either answers `unknown` at a limit. By default
`SmtSession` checks every certificate before it prints the answer and
refuses the check if a certificate is rejected.

## Certificates and how they are checked

The checker, `verify_result` (in
[`verify.rs`](../crates/ufidl/src/verify.rs)), reads the VC and the result.
It imports no search code. It shares with the solver the input types and
their validation, negation normal form, the canonical form and divisor
tightening of linear bounds, the clause encoding certificates are written
in, and exact rational arithmetic.

**A counterexample** is a value for every term. The checker requires term 0
to be 0, requires every two applications of one function to the same argument
values to have the same value, which makes the values a function
interpretation on the points the VC uses, then evaluates every assumption to
true and the goal to false.

**A refutation** is a tree whose nodes the checker replays against the facts
active in the branch, starting from the assumptions and the negated goal.

- `direct_false` claims that `false` is active in the branch, and the checker
  confirms it.
- `negative_cycle` lists congruence steps, then edges `a - b <= c`. The
  checker replays each step, which must merge two applications of one
  function whose arguments are already merged. The edges must form a closed
  cycle, each edge must be implied by an active bound or have a non-negative
  weight between merged terms, and the weights must sum below 0.
- `farkas` lists congruence steps, then bounds `sum <= c` with multipliers.
  Each multiplier must be a positive rational, and each bound must be implied
  by an active bound, possibly after the divisor tightening described above,
  or by a merged equality. The weighted sum must cancel every term and leave
  a negative constant.
- `case_split` names a split and gives one proof per case. The split must be
  a disjunction active in the branch, an active disequality, or a split that
  holds for all integers: trichotomy, or `t <= k` against `t >= k + 1` for a
  term or a linear form. Each case's proof is checked with the case added.
- `cdcl_theory` lists theory lemmas, splits and learned clauses. Each
  lemma's proof must refute its premises, and each split must hold for all
  integers. The checker re-encodes the input to clauses, adds each split and
  the negation of each lemma's premises as clauses, and requires every
  learned clause to follow from the clauses before it by reverse unit
  propagation (RUP) and unit propagation over all of them to reach a
  conflict.

The demo shows these proofs. Its tamper button adds 1,000 to the first bound
of a Farkas or cycle proof, following the first case of a split, or replaces
any other leaf with the unjustified bound `0 - 0 <= -1`, and passes the
changed proof to the checker, which rejects it.

The trusted part of an answer is therefore the checker, the code it shares
with the solver, and the front end that built the VC: a certificate shows that the VC it was checked
against is valid or invalid, not that the VC states what the program needs.

## Limits

- **Logic.** Only `QF_UFLIA`: no quantifiers, arrays, bitvectors, strings,
  real arithmetic or nonlinear arithmetic, and no `div`, `mod` or `abs`.
  Refinement checkers that need these still need Z3 or another SMT solver for
  those obligations, and Z3 decides many `QF_UFLIA` problems, especially
  integer-heavy ones, that Ergodis does not.
- **Functions.** Functions map integers to integers. Measures and other
  functions carry no definitions or axioms, and recursive measures are not
  unfolded; their facts must be stated as assumptions.
- **Integers.** Values and literals are 64-bit. In a `RefinementVc` a bound's
  magnitude is at most 10^12 and a linear form's coefficient magnitudes sum
  to at most 2^62; larger input is refused.
- **Search limits.** In the browser both paths stop at fixed decision and
  pivot limits and answer `budget_exceeded` or `unknown`.
- **Models.** `get-model` prints the values of constants, with abstract values
  such as `(as @0 S)` for a declared sort `S`, but not the tables of
  functions; the counterexample certificate holds the value of every
  application term.
- **The demo's parser.** Integer literals above 2^53 - 1 are refused
  because the page reads them as JavaScript numbers. The inference tab
  checks each candidate qualifier separately against fixed assumptions. Its
  examples make no recursive call, so this single pass keeps the same set a
  fixed-point (Houdini-style) iteration would; the tab does not infer types
  for recursive functions.

## Using the solver

- **Browser.** `ergodis_wasm` exports `checkUfidlJson(vc)`,
  `verifyUfidlJson(vc, result)` and `runSmtLib(script)`; the
  [demo](https://tavisrudd.github.io/ergodis/demos/liquid) calls them from a
  Web Worker, off the main thread. See the [browser guide](../wasm/README.md).
- **Rust.** `ergodis_ufidl::check_vc`, `check_vc_cdcl`, `verify_result` and
  `SmtSession`.
- **Command line.** `ergodis smt --input FILE` runs an SMT-LIB script and,
  unless given `--no-check`, checks every certificate before printing its
  answer.

The [IDEs and formal methods guide](datalog-and-ide-analysis.md#liquid-refinement-types-in-browser-wasm-qf_uflia)
places this solver next to the Datalog tools and describes pairing it with
Z3.
