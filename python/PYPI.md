# ergodis

Ergodis finds exact answers to small and medium problems: which jobs fit on your
machines, what to pick within a budget, whether a logical statement can be true,
and what follows from a set of rules.

```sh
pip install ergodis
```

```python
import ergodis

best = ergodis.select(8, {
    "site": {"small": (3, 5), "large": (4, 6)},  # (cost, value)
    "app": {"small": (4, 7), "large": (6, 9)},
})
print(best.value, best.choices)  # 13 {'site': 'large', 'app': 'small'}
```

With a budget of 8, the large site and the small app are worth 13, and no other
choice is worth more.

The wheel contains the solver, so there is nothing else to install. Wheels need
Python 3.10 or newer, on Linux (x86-64 or ARM64, glibc 2.17 or newer) or macOS 13
or newer. The macOS wheels have not been tested on a Mac yet. There are no Windows
or Alpine wheels.

| Function | Answers |
| :--- | :--- |
| [`assign`](#assign-jobs) | Which option each job gets, so that as many jobs as possible fit |
| [`select`](#select-within-a-budget) | Which options are worth most within a budget |
| [`smt`](#check-statements-with-smt-lib) | Whether statements about integers can all be true |
| [`reachable`](#find-what-follows-from-rules) | Every fact that follows from rules |
| [`least_costs`](#find-least-costs) | The least cost of each fact |

## Assign jobs

Each job runs in one of several ways, and each way puts a load on the resources it
uses. A resource that an option leaves out has load 0. `assign` fits as many jobs as possible:

```python
plan = ergodis.assign(
    {"gpu": 5, "cpu": 4},
    {
        "train": {"on gpu": {"gpu": 4}},
        "build": {"on gpu": {"gpu": 3}, "on cpu": {"cpu": 3}},
        "backup": {"on cpu": {"cpu": 6}},
    },
)
print(plan.choices)  # {'train': 'on gpu', 'build': 'on cpu', 'backup': None}
print(plan.assigned, plan.all_assigned)  # 2 False
print(plan.total_loads)  # {'gpu': 4, 'cpu': 3}
```

A job that does not fit has `None`. Choices come back in the order of your jobs, and
loads in the order of your capacities. When several plans fit the same number of
jobs, you get one of them.

Data without names can be lists. A job is then a list of options, and an option
gives its load on each capacity. A choice is the position of the option:

```python
plan = ergodis.assign([5, 4], [[[4, 0]], [[3, 0], [0, 3]], [[0, 6]]])
print(plan.choices)  # (0, 1, None)
```

The first option has position 0, so test a choice with `is None`, not with `if`.

The search may not finish when only some of the jobs fit and each needs several
resources, mostly when no plan has as many jobs as the solver's bound allows, or
with thousands of jobs. Pass `timeout` or `max_work` for such a problem. If the
search stops, the error's `best` is a plan, and its `at_most` a number of jobs
that no plan can pass. Google's CP-SAT solver, in the package `ortools`, is
often the better tool there.

`positive_grading` can make the search faster when options put different loads on
different resources. It gives each capacity a weight, in the same form as
`capacities`, such that weight times load adds up to the same positive total for
every option that fits, and at least one option must fit. With
`positive_grading={"gpu": 1, "cpu": 2}`, an option with `{"gpu": 2}` and one with
`{"cpu": 1}` both total 2. Weights that do this leave the number of jobs assigned
unchanged; others raise `ErgodisInputError` with the code `grading`.

## Select within a budget

Each option is a `(cost, value)` pair, and each group gives at most one option. For
items to take or leave, give each a group of its own, such as
`{"tent": {"take": (3, 5)}}` or `[[(3, 5)]]`. Several budgets are
alternatives, and each gets its own answer:

```python
for best in ergodis.select([5, 8], [[(3, 5), (4, 6)], [(4, 7), (6, 9)]]):
    print(best.budget, best.value, best.cost, best.choices)
# 5 7 4 (None, 0)
# 8 13 8 (1, 0)
```

Answers come in the order of the budgets, and choices in the order of the groups.
Equal values prefer the smaller cost.

A value can hold up to four numbers, the most important first. The later ones break
ties:

```python
best = ergodis.select(5, [[(3, (5, 1)), (3, (5, 2))]])
print(best.choices, best.values)  # (1,) (5, 2)
```

A separate checker confirms a proof that each answer is the best. On large problems
the proofs take most of the time; `check=False` skips them.

## Check statements with SMT-LIB

`smt` runs a script in the SMT-LIB 2 language over integers, Booleans and functions.
It takes the text of the script; for a file, pass `Path("problem.smt2").read_text()`.
Each `(check-sat)` asks whether all the assertions can be true together:

```python
result = ergodis.smt("""
(declare-const x Int)
(assert (= (* 2 x) 14))
(check-sat)
(assert (< x 5))
(check-sat)
""")
print(result.answers)  # ('sat', 'unsat')
print(result.checks[0].model)  # {'x': 7}
```

`checks` has one entry for each `(check-sat)`, in the order of the script:

- `Sat` has a `model`, a value for each constant, ordered by name.
- `Unsat` means that the assertions contradict each other.
- `Unknown` means undecided. It is not `Unsat`.

Integers beyond 64 bits are exact, in the script and in `model`. The search computes
with integers below 2^1024 in magnitude, about 1.8 × 10^308; a check that passes
that is `Unknown` with the reason `"capacity"`. In `model`, a constant of a type made
with `declare-sort` has an integer such as 0 as its value. It is a label, not a
quantity: two such constants are equal exactly when their labels are.

A separate checker confirms each `Sat` and `Unsat`. To show that something always
holds, assert its opposite: `Unsat` then means that there is no counterexample.

`race=True` decides each check with two searches on two threads, each checking
function applications at a different time, and takes the first answer. It may
answer sooner, but each search has half the memory. It needs `threads` left out
or 2 or more, and does not support a script with very large integers.

The `reason` of an `Unknown` says what to do:

- `"timeout"`: the `timeout` ran out. Give more time, or none.
- `"memory"`: the search reached its limit of three quarters of the memory
  available, or 1 GiB where the system does not report available memory, as on
  macOS. Free memory, or narrow the problem with bounds or smaller checks.
- `"integer-range"`: the search needed to split an integer beyond the 64-bit
  range, from -2^63 to 2^63 - 1. Assert bounds within that range, if the
  problem allows them; they cannot help where the statements force a larger
  value. Later checks of the script still run.
- `"capacity"`: a fixed capacity of the search stopped it: the number of
  branches or simplex pivots, the room for learned clauses or in the simplex
  tableau, the size of an exact fraction, or the number of splits of a value whose parts go beyond 64 bits. Please
  [report the script](https://github.com/tavisrudd/ergodis/issues).
- `"not-recorded"`: a check ran two searches and they stopped for different
  reasons. If one ran out of time, more time can help. Otherwise, please
  [report the script](https://github.com/tavisrudd/ergodis/issues).

[SMT-LIB scripts](https://github.com/tavisrudd/ergodis/blob/main/docs/smt.md)
lists the commands and terms that `smt` accepts, what to write instead of others
such as `get-value`, `xor` and `mod`, and how it treats integers beyond 64 bits.

## Find what follows from rules

A label is a value in a fact, such as `"Bern"` in the example below.
**A program can have at most 1024 different labels and 262144 facts, and rules
that join two relations often allow fewer labels.** The `path` rules below work with
at most 644. The error for a larger program says how many labels fit.

```python
trains = [("Bern", "Paris"), ("Paris", "London")]
found = ergodis.reachable(
    """
    path(x, y) :- train(x, y).
    path(x, z) :- path(x, y), train(y, z).
    """,
    {"train": trains},
)
print(sorted(found.relation("path")))
# [('Bern', 'London'), ('Bern', 'Paris'), ('Paris', 'London')]
```

The second rule says that `path(x, z)` holds if `path(x, y)` and `train(y, z)` hold
for some `y`. A rule ends with a period, has one or two conditions, and uses at most
three variables. Every name in brackets is a variable, so write a label into the
facts and not into a rule. Labels are all text or all integers.

Give each fact once, for example as a `set` of tuples. Repeats in a list count
towards the limit on facts.

`relation` gives a set of tuples, which has no order. Every answer is complete: a
separate checker confirms that a fact that is missing does not follow.

### Find least costs

`least_costs` takes a cost for each fact. A rule adds the costs of its conditions,
and each fact gets the least total over all the ways to derive it:

```python
found = ergodis.least_costs(
    "dist(y) :- dist(x), road(x, y).",
    {
        "road": {("home", "mall"): 4, ("home", "park"): 1, ("park", "mall"): 2},
        "dist": {("home",): 0},
    },
)
print(found.relation("dist"))  # {('home',): 0, ('mall',): 3, ('park',): 1}
print(found.labels)  # ('home', 'mall', 'park')
```

The dictionary is ordered by label. A tuple that cannot be derived is not in it.
Both results also hold the numeric `program` that was solved and its `certificate`.
They refer to labels by number, and `labels` lists what each number stands for.
With `support=True` the certificate names a rule for each derived fact.
[Rules over facts](https://github.com/tavisrudd/ergodis/blob/main/docs/rules.md)
has the full language and its limits.

## Errors

An error names the place in your own terms, and helps where it can:

```python
try:
    ergodis.assign({"gpu": 5}, {"build": {"fast": {"gpuu": 3}}})
except ergodis.ErgodisInputError as error:
    print(error)
    print(error.code, error.path)
# [unknown-resource] jobs["build"]["fast"] uses "gpuu", which is not a capacity
#   = expected: "gpu"
#   = guess: did you mean "gpu"?
# unknown-resource ('jobs', 'build', 'fast')
```

Catch `ErgodisError` for all of these:

| Class | Meaning |
| :--- | :--- |
| `ErgodisTypeError` | A value has the wrong type, such as `3.0` or `True` for an integer. Also a `TypeError` |
| `ErgodisInputError` | The input is malformed or contradicts itself. Also a `ValueError` |
| `ErgodisUnsupportedError` | The input is valid, but the solver does not handle it |
| `ErgodisLimitError` | The run reached a limit; `limit` names it, `value` is its number, and from `assign`, `best` is the best plan found so far |
| `ErgodisError` itself | The solver failed, or a subcommand called with `run` did |

An installation without an executable of the solver that can run raises
`ErgodisNotFoundError`, a `FileNotFoundError`. When the system has no file
descriptors, processes or memory left to start the solver, its own `OSError` arrives
unchanged, with its `errno`.

`code` is a stable name from the
[list of codes](https://github.com/tavisrudd/ergodis/blob/main/docs/errors.md), and
`diagnostics` holds the mistakes as data, at most five different ones, and `omitted`
counts the rest. If `timeout` ends the search for more mistakes in a script, a last
entry with the code `timeout` says so. Wrong types are reported first, then unknown names, and then what
the solver checks, such as numbers out of range. Correcting the mistakes of one step
can therefore bring up those of the next, which `omitted` does not count. After the
first mistake in a script no check is solved, and the later mistakes listed are those
that correcting an earlier one cannot remove. In a script or a rule, `line` and
`column` give the place. `output` holds what a script printed before its mistake.

Nothing is converted silently. Integers are `int` or NumPy integers, and lists are
lists, tuples, ranges or NumPy arrays. A generator is refused; wrap it in `list(...)`.

## Limits

- `timeout` in `assign`, `select` and `smt` counts seconds. `assign` and `select`
  then raise `ErgodisLimitError`. `smt` answers `Unknown` for each check that is left, and
  raises the error only when the time ends before the script's first command.
  `reachable` and `least_costs` take it too and raise `ErgodisLimitError`.
- `max_work` limits the work of `assign`: a count of the search steps it takes
  and the comparisons it makes to drop plans that another plan beats. `work` of
  a finished plan shows how much a similar problem takes. The count repeats
  exactly for the same input and options, with any number of `threads`. It grows
  with time, but the time for one unit differs between problems, so use `timeout`
  to limit the time. A stop can pass the limit by one block of work.
- When `assign` stops at `max_work` or `timeout`, the error's `best` holds the
  best plan found so far, in the form `assign` returns, and another plan may
  assign more jobs. The error's `at_most` limits how many: it is proved that no
  plan assigns more than that, though perhaps no plan reaches it. A larger
  `max_work` never gives a smaller plan. A stopped search whose plan assigns
  `at_most` jobs returns that plan as the answer instead.
- When `select` stops at `timeout` during the check, which takes most of the time on
  large problems, the error's `best` holds the answers in the form `select` returns,
  with `certificate_checked` false. When it stops earlier, `best` is `None`. The clock
  is not read while the table is prepared, which can take half a second for a million
  options.
- `threads` in `assign` and `smt` sets how many threads may be used; one by default.
- Capacities, loads, budgets and the costs of `select` go from 0 to 4294967295,
  weights from 1 to 4294967295, and the costs of `least_costs` to 4294967294.
  Values have 64 bits. Scale fractions to integers first.
- `select` takes at most 65,535 groups, with at most 255 options each. It fills a
  table with one entry for each unit of the budget in each group, and the table may
  need 256 MiB: 4,096 groups of three options fit at a budget of 100,000. The number of
  table updates is at most the budget plus 1, times the number of options, and may
  reach 8589934592 with one value. The check of the answer may make 8589934592
  comparisons: at most the budget plus 1 plus the number of budgets, times the number of
  options and groups together. A factor that all costs share is divided out first.
- Past these, `select` raises `ErgodisLimitError` with the limit `memory`, `work`
  or `certificate-work`. Use a coarser unit for the costs and the budget, such
  as whole dollars instead of cents: round each cost up and the budget down. Every
  answer then stays within the real budget, though it may not be the best for the
  exact costs. For `certificate-work` alone, `check=False` also works.

Ergodis has no continuous variables and no general side constraints. Gurobi, HiGHS,
CP-SAT or Z3 suit those problems better.

## Command line

The package also installs the `ergodis` command:

```sh
ergodis --help
ergodis smt problem.smt2
```

`ergodis.run(["compose"], document)` sends a JSON document to a subcommand and
returns its JSON answer. With `--version` or `--help` among the arguments, or `help`
as the subcommand, it needs no document and returns the text the command prints,
as in `ergodis.run(["smt", "--help"])`. Any other call without a document raises
`ErgodisTypeError` with the code `no-document`. `ergodis.__version__` holds the version of the package. For exact character sums over finite fields, see
[the Python guide](https://github.com/tavisrudd/ergodis/blob/main/python/README.md).

Ergodis is licensed under AGPL-3.0, with commercial licences available from
Tavis Rudd at <tavis@damnsimple.com>. Report bugs and request features in the
[issue tracker](https://github.com/tavisrudd/ergodis/issues).
