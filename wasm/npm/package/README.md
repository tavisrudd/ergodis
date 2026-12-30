# ergodis

Ergodis finds exact answers to four kinds of problem: which jobs fit limited
resources, which options are worth most within a budget, whether logical
statements about integers can all hold, and which facts follow from rules. It
runs in Node and in the browser. It has no dependencies and includes TypeScript
types.

```sh
npm init -y
npm install ergodis
```

Three jobs share a GPU that is free for five hours and a CPU that is free for
five. Each job lists the ways to run it. Save this as `first.mjs`:

```js
import { assign } from "ergodis";

const plan = assign({ gpu: 5, cpu: 5 }, {
  build: { "on gpu": { gpu: 3 }, "on cpu": { cpu: 3 } },
  train: { "on gpu": { gpu: 5 } },
  test: { "on cpu": { cpu: 2 } },
});
console.log(plan.assigned, plan.choices); // 3 { build: 'on cpu', train: 'on gpu', test: 'on cpu' }
```

Then run it:

```sh
node first.mjs
```

There is nothing to initialise and no `.wasm` file to serve. The functions are:

| Function | Answers |
| :--- | :--- |
| `assign` | Which jobs fit the capacities, as many as possible |
| `select` | Which options have the greatest value within a budget |
| `smt` | Whether the assertions of an SMT-LIB script can all hold |
| `reachable` | Every fact that follows from rules |
| `leastCosts` | The least cost of every such fact |

## Assign jobs to resources

`assign(capacities, jobs, options)` takes each job's options and gives each job
at most one of them. No assignment has more jobs. It does not choose start times.

With names, as above, a resource that an option leaves out has load 0. Lists work
too, with one load for each capacity. In TypeScript, a wrapper around `assign` should
take plain types such as `Record<string, number>` for the capacities, or cast to them,
because `assign` cannot check names against a type parameter.

```js
import { assign } from "ergodis";

const plan = assign([5, 4], [
  [[6, 0], [3, 0]], // job 0: option 0 or option 1
  [[0, 5]],         // job 1: one option, which never fits
]);
console.log(plan.choices, plan.totalLoads); // [ 1, null ] [ 3, 0 ]
console.log(plan.allAssigned); // false
```

A choice is then the position of an option. Compare it with `null`, because
position 0 counts as false. When several assignments are equally large, you get
one of them.

The option `maxWork` stops a long search with an `ErgodisLimitError`. It counts
the search's work: the steps it takes and the comparisons it makes to drop plans
that another plan beats. The count repeats exactly for the same input and grows
with time, but the time for each unit differs between problems. The result's
`work` shows how much a similar problem takes. A stop can pass the limit by one
block of work, so `work` can be larger than `maxWork`. The error's `best`
holds the best plan found before the stop, in the form `assign` returns;
another plan may assign more jobs. The error's `atMost` limits how many: it is
proved that no plan assigns more than that, though perhaps no plan reaches it. A
larger `maxWork` never gives a smaller plan. A stopped search whose plan assigns
`atMost` jobs returns that plan as the answer instead.

A search that needs more memory than the page or the process may use stops in the same
way, with the limit `memory`. How much there is can differ from call to call, so
`maxWork` is the way to stop at the same point every time.

The option `positiveGrading` can make the search faster when options put different
loads on different resources. It gives each capacity a weight, in the same form as
the capacities, such that weight times load adds up to the same positive total for
every option that fits, and at least one option must fit. With
`{ positiveGrading: { gpu: 1, cpu: 2 } }`, an option with `{ gpu: 2 }` and one with
`{ cpu: 1 }` both total 2. Weights that do this leave the number of jobs assigned
unchanged; others throw an `ErgodisInputError` with the code `grading`.

## Select within a budget

`select(budget, groups, options)` chooses at most one option from each group for
the greatest total value, then for the smallest cost.

```js
import { select } from "ergodis";

const projects = {
  site: { small: { cost: 3, value: 5 }, large: { cost: 4, value: 6 } },
  app: { small: { cost: 4, value: 7 }, large: { cost: 6, value: 9 } },
};
const best = select(8, projects);
console.log(best.value, best.cost, best.choices); // 13 8 { site: 'large', app: 'small' }

for (const { budget, value } of select([5, 8], projects)) console.log(budget, value);
// 5 7
// 8 13
```

A list of budgets asks for alternatives, each answered separately. It is faster
than one call for each. Groups and options may be lists, as in `assign`.

For items to take or leave, make each item a group with one option:

```js
import { select } from "ergodis";

const packed = select(5, {
  tent: { take: { cost: 3, value: 5 } },
  stove: { take: { cost: 2, value: 4 } },
  books: { take: { cost: 4, value: 6 } },
});
console.log(packed.choices); // { tent: 'take', stove: 'take', books: null }
```

A value may be a list of up to four numbers, the most important first. A later
number only breaks ties. `values` in the result has every total, and `value` the
first.

Each answer is proved, and a separate checker accepts the proof before you see the
answer. `{ check: false }` skips this. The answer is the same and needs less time,
and `certificateChecked` is then false.

## Check statements with SMT-LIB

`smt(script, options)` runs an SMT-LIB 2 script over integers, Booleans and
uninterpreted functions. It takes the text of the script, not the name of a file.
Each `check-sat` gives one entry in `checks`:

```js
import { smt } from "ergodis";

const { checks } = smt(`
  (declare-const x Int)
  (declare-const y Int)
  (assert (= (+ x y) 10))
  (assert (= (- x y) 4))
  (check-sat)
  (assert (> x 7))
  (check-sat)
`);
for (const check of checks) {
  console.log(check.answer, check.answer === "sat" ? check.model : "without a model");
}
// sat { x: 7, y: 3 }
// unsat without a model
```

- `sat`: all assertions hold for the values in `model`.
- `unsat`: no values make them all hold.
- `unknown`: the solver stopped without deciding, so either may be true. `reason`
  says why:
  - `"memory"`: the search reached its limit of 1 GiB. Narrow the problem with
    bounds on the integers, or split it into smaller checks.
  - `"integer-range"`: the search needed to split an integer beyond the 64-bit
    range, from -2^63 to 2^63 - 1. Assert bounds within that range, if the
    problem allows them; they cannot help where the statements force a larger
    value. Later checks of the script still run.
  - `"capacity"`: a fixed capacity of the search stopped it: the number of
    branches or simplex pivots, the room for learned clauses or in the simplex
    tableau, the size of an exact fraction, or the number of splits of a value whose parts go beyond 64 bits.
    Please [report the script](https://github.com/tavisrudd/ergodis/issues).

Every `sat` and `unsat` answer is checked before you see it. Integers beyond 64
bits are exact. The search computes with integers below 2^1024 in magnitude, about
1.8 × 10^308; a check that passes that is `unknown` with the reason `"capacity"`.
In `model`, a constant of a type declared with `declare-sort` has an integer such
as 0 as its value. It is a label: two such constants are equal exactly when their
labels are. A model integer beyond 2^53 - 1 needs `{ bigint: true }`; without it
the call throws `bigint-needed`. `output` has the text that the script printed.
In a script, `(get-model)` prints the values:

```js
import { smt } from "ergodis";

const { output } = smt("(declare-const on Bool) (assert on) (check-sat) (get-model)");
console.log(output.startsWith("sat\n(model"), output.includes("true")); // true true
```

[SMT-LIB scripts](https://github.com/tavisrudd/ergodis/blob/main/docs/smt.md)
lists the commands and terms that `smt` accepts, what to write instead of others
such as `get-value`, `xor` and `mod`, and how it treats integers beyond 64 bits.
The command's `--race`, which decides each check with two searches on two threads,
has no option here, because the package's WebAssembly build runs on one thread.

## Derive facts from rules

`reachable(rules, facts, options)` derives every fact that follows from rules and
given facts. A fact such as `edge("a", "b")` relates labels. A label is a string
or a number that names one thing, here a node of a graph:

```js
import { reachable } from "ergodis";

const result = reachable(`
  path(x, y) :- edge(x, y).
  path(x, z) :- path(x, y), edge(y, z).
`, { edge: [["a", "b"], ["b", "c"]] });
console.log(result.relation("path")); // [ [ 'a', 'b' ], [ 'a', 'c' ], [ 'b', 'c' ] ]
```

The second rule says that `path(x, z)` holds if `path(x, y)` and `edge(y, z)` hold
for some `y`. Every name inside brackets is a variable, never a label.

A program can have at most 1024 different labels and 262144 facts, and often fewer
labels: the rules above allow at most 644. The error of a program beyond a limit says
how many labels fit its rules. For a larger program without costs, use the
[Datalog evaluator](https://github.com/tavisrudd/ergodis/blob/main/docs/datalog-and-ide-analysis.md)
of the Rust crates.

`leastCosts` takes a cost with each fact. A rule adds the costs of its conditions:

```js
import { leastCosts } from "ergodis";

const result = leastCosts("dist(y) :- dist(x), road(x, y).", {
  dist: [{ tuple: ["home"], cost: 0 }],
  road: [
    { tuple: ["home", "mall"], cost: 4 },
    { tuple: ["home", "park"], cost: 1 },
    { tuple: ["park", "mall"], cost: 2 },
  ],
});
for (const { tuple, cost } of result.relation("dist")) console.log(tuple[0], cost);
// home 0
// mall 3
// park 1
```

`relation(name)` is the way to the facts, the given ones included; printing the
result does not show them. A tuple that is missing cannot be derived. Labels are all strings
or all numbers. The
[description of rules](https://github.com/tavisrudd/ergodis/blob/main/docs/rules.md)
has the whole grammar and every limit.

`certificate` is a checked proof of the answer to `program`, the form in which the
solver reads the rules. Both refer to labels by number, and `labels` lists what
each number stands for. With `{ support: true }` it names a rule for each fact.

## Handle errors

An error says what is wrong and where, in your own names:

```js
import { assign, ErgodisInputError } from "ergodis";

const jobs = JSON.parse('{ "build": { "fast": { "gpuu": 3 } } }');
try {
  assign({ gpu: 5, cpu: 4 }, jobs);
} catch (error) {
  if (!(error instanceof ErgodisInputError)) throw error;
  console.log(error.message);
  console.log(error.code, error.path);
}
// [unknown-resource] jobs["build"]["fast"] uses "gpuu", which is not a capacity
//   = expected: "gpu" or "cpu"
//   = guess: did you mean "gpu"?
// unknown-resource [ 'jobs', 'build', 'fast' ]
```

| Class | Meaning |
| :--- | :--- |
| `ErgodisTypeError` | A value has the wrong type, such as `"3"` or 1.5 for an integer |
| `ErgodisInputError` | The input is malformed or contradicts itself |
| `ErgodisUnsupportedError` | The input is valid, but this solver does not handle it |
| `ErgodisLimitError` | A limit stopped the run; `limit` names it, `value` is its number, and after `maxWork` or `memory` stops `assign`, `best` is the best plan found so far |
| `ErgodisError` | The parent of the others; on its own, a failure of the solver |

`code` keeps its meaning between versions, while the wording may change. Errors in
a script or in rules have a `line` and a `column`. `diagnostics` lists each mistake
as data, and `output` keeps what a script printed before it stopped. The
[list of codes](https://github.com/tavisrudd/ergodis/blob/main/docs/errors.md)
explains each one.

## Solve without blocking

The functions block until they have an answer. `ErgodisWorker` runs them in a Web
Worker in a browser, and in a worker thread in Node. It has the same functions, and
each returns a promise:

```js
import { ErgodisWorker } from "ergodis/worker";

const solver = new ErgodisWorker();
const plan = await solver.assign([1], [[[1]], [[1]]]);
console.log(plan.assigned); // 1
solver.terminate();
```

In a browser and in Node, `terminate()` stops a long solve at once. Unfinished
calls reject with an `ErgodisError` whose code is `terminated`. In Node, the thread keeps the process
running only while a call waits for its answer.

There is no option for a time limit, because the solver has no clock in
WebAssembly. To limit the time, call `terminate()` from a timer, and clear the
timer when the call ends, so that it does not keep Node running:

```js
import { ErgodisWorker } from "ergodis/worker";

const solver = new ErgodisWorker();
const timer = setTimeout(() => solver.terminate(), 10_000);
const { answers } = await solver.smt("(declare-const x Int) (assert (> x 2)) (check-sat)")
  .finally(() => {
    clearTimeout(timer);
    solver.terminate();
  });
console.log(answers); // [ 'sat' ]
```

## Limits

- **Large integers.** Capacities, loads, weights, budgets, costs, values and
  `maxWork` may be numbers or bigints. A number beyond 2^53 - 1 is refused,
  because JavaScript may have rounded it. A label in the facts of rules is text or
  a number, never a bigint, so write a larger label as text. If a result is that
  large, the call throws unless you pass `{ bigint: true }` to `select` or `smt`.
- **Ranges.** Capacities, loads, budgets and the costs of `select` go from 0 to
  4294967295, weights from 1 to 4294967295, and the costs of `leastCosts` to
  4294967294. Values have 64 bits.
- **Selection tables.** `select` takes at most 65,535 groups, with at most 255
  options each. It fills a table with one entry for each unit of the budget in
  each group, and the table may need 256 MiB: 4,096 groups of three options fit at a
  budget of 100,000. The number of table updates is at most the budget plus 1, times
  the number of options, and may reach 8589934592 with one value. The check of the
  answer may make 8589934592 comparisons: at most the budget plus 1 plus the number of
  budgets, times the number of options and groups together. A large check can take
  minutes and blocks the page meanwhile: 20,000 groups at a budget of 100,000 took about
  a minute in Node, and five seconds without the check. Run it in an
  [`ErgodisWorker`](#solve-without-blocking), whose `terminate()` stops a check that
  takes too long, or leave the check out with `{ check: false }`. A factor that all
  costs share is divided out first. Past these limits, `select` throws an
  `ErgodisLimitError` with the limit `memory`, `work` or `certificate-work`. Use a
  coarser unit for the costs and the budget, such as whole dollars instead of cents:
  round each cost up and the budget down. Every answer then stays within the real
  budget, though it may not be the best for the exact costs.
  For `certificate-work` alone, `{ check: false }` also works.
- **Names like numbers.** JavaScript puts keys such as `"7"` before all others, in
  increasing order. Results by name follow that order too.
- **Node.** The package needs Node 20.19 or later in the 20 series, or Node 22.12
  or later. It is an ES module, and `require("ergodis")` loads it too. A TypeScript
  project that compiles to CommonJS needs `"module": "node20"` or `"nodenext"`.
- **Browsers.** It needs Chrome 115 or later, or a current Firefox or Safari. A
  content security policy must allow `'wasm-unsafe-eval'` in `script-src`, and
  `blob:` in `worker-src` for `ErgodisWorker`.
- **Deno and Bun.** `terminate()` rejects the unfinished calls of an
  `ErgodisWorker`, but cannot stop a solve that is already running, and Bun's
  process waits for that solve to finish.

Ergodis has no continuous variables and no general side constraints. Gurobi,
HiGHS, CP-SAT or Z3 suit those problems better. The native `ergodis` command can
use several threads and has a time limit.

Ergodis is licensed under AGPL-3.0, with commercial licences available from
Tavis Rudd at <tavis@damnsimple.com>. Report bugs and request features in the
[issue tracker](https://github.com/tavisrudd/ergodis/issues).
