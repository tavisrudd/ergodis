// Compares the package with the native `ergodis` command on shared fixtures.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { assign, leastCosts, reachable, select, smt } from "ergodis";

const { ERGODIS_BIN, ERGODIS_FIXTURES } = process.env;
const read = (path) => readFileSync(join(ERGODIS_FIXTURES, path), "utf8");

/** Run a subcommand and return its output, or the first line of its error. */
function native(args, input) {
  const { error, status, stdout, stderr } =
    spawnSync(ERGODIS_BIN, [...args, "--input", "-"], { input, encoding: "utf8" });
  if (error) throw error;
  if (status === 0) return { output: stdout };
  return { printed: stdout, message: stderr.trim().split("\n")[0].replace(/^error(\[.*?\]):/, "$1") };
}

const answer = (args, document) => {
  const result = native(args, JSON.stringify(document));
  assert.ok(result.output, JSON.stringify(result));
  return JSON.parse(result.output);
};

/** A deterministic sequence of integers below the given bounds. */
function sequence(seed) {
  let state = seed;
  return (bound) => {
    state = (Math.imul(state, 1103515245) + 12345) >>> 0;
    return (state >>> 16) % bound;
  };
}
const times = (count, make) => Array.from({ length: count }, make);

const withNames = (values) => Object.fromEntries(values.map((value, index) => [`n${index}`, value]));

/** Check an assignment and the same one with names. */
function sameAssignment(capacities, jobs) {
  const expected = answer(["assign"], { capacities, jobs });
  const plan = assign(capacities, jobs);
  assert.deepEqual(plan, {
    assigned: expected.assigned, allAssigned: expected.all_assigned, choices: expected.choices,
    totalLoads: expected.total_loads, work: expected.work,
  });
  const named = assign(withNames(capacities),
    withNames(jobs.map((job) => withNames(job.map(withNames)))));
  assert.deepEqual(named, {
    ...plan, totalLoads: withNames(plan.totalLoads),
    choices: withNames(plan.choices.map((choice) => (choice === null ? null : `n${choice}`))),
  });
}

/** Check a selection and the same one with names. */
function sameSelection(budget, groups, options = {}) {
  const args = ["select", ...(options.check === false ? ["--no-check"] : [])];
  const expected = answer(args, { budget, groups }).answers.map((one) => ({
    budget: one.budget, cost: one.cost, value: one.values[0], values: one.values, choices: one.choices,
    certificateChecked: one.certificate_checked,
  }));
  const result = select(budget, groups, options);
  assert.deepEqual(result, Array.isArray(budget) ? expected : expected[0]);
  const named = [select(budget, withNames(groups.map(withNames)), options)].flat();
  assert.deepEqual(named, expected.map((one) => ({
    ...one, choices: withNames(one.choices.map((choice) => (choice === null ? null : `n${choice}`))),
  })));
}

test("assignments match", () => {
  const { capacities, families } = JSON.parse(read("examples/data/schedule.json"));
  sameAssignment(capacities, families);
  for (let seed = 1; seed <= 40; seed++) {
    const next = sequence(seed);
    const places = 1 + next(4);
    sameAssignment(
      times(places, () => next(9)),
      times(next(9), () => times(1 + next(4), () => times(places, () => next(4)))),
    );
  }
});

test("selections match", () => {
  const { budget, groups } = JSON.parse(read("examples/data/select.json"));
  sameSelection(budget, groups);
  sameSelection(budget, groups, { check: false });
  for (let seed = 1; seed <= 40; seed++) {
    const next = sequence(seed);
    const count = 1 + next(4);
    const value = () => (count === 1 ? next(50) - 10 : times(count, () => next(5) - 1));
    sameSelection(
      seed % 2 ? next(30) : times(3, () => next(30)),
      times(next(9), () => times(next(5), () => ({ cost: next(12), value: value() }))),
    );
  }
});

test("SMT-LIB output matches, models included", () => {
  const head = "(set-option :produce-models true)(set-logic QF_UFLIA)(declare-fun f (Int) Int)" +
    "(declare-const x Int)(declare-const y Int)";
  for (const script of [
    `${head}(assert (= x y))(assert (not (= (f x) (f y))))(check-sat)`,
    `${head}(assert (> (f x) (+ y 2)))(assert (< y x))(check-sat)(get-model)`,
    `${head}(assert (> x 3))(check-sat)(push 1)(assert (< x 2))(check-sat)(pop 1)(check-sat)`,
    `${head}(assert (or (= (* 3 x) 7) (= (+ x y) 5)))(assert (distinct x y))(check-sat)`,
  ]) {
    const expected = native(["smt"], script);
    assert.equal(smt(script).output, expected.output);
  }
});

test("rule answers and certificates match", () => {
  for (let seed = 1; seed <= 20; seed++) {
    const next = sequence(seed);
    const label = seed % 2 ? (value) => value * 3 - 9 : (value) => `v${value}`;
    const pairs = times(2 + next(12), () => [label(next(8)), label(next(8))]);
    const support = next(2) === 1;
    const cases = [
      [reachable, "reachable", { edge: pairs }, "path(x, y) :- edge(x, y). path(x, z) :- path(x, y), edge(y, z)."],
      [leastCosts, "least-costs", {
        edge: pairs.map((tuple) => ({ tuple, cost: next(9) })), path: [{ tuple: [pairs[0][0]], cost: next(3) }],
      }, "path(y) :- path(x), edge(x, y)."],
    ];
    for (const [solve, command, facts, rules] of cases) {
      const expected = answer([command, ...(support ? ["--support"] : [])], { rules, facts });
      const result = solve(rules, facts, { support });
      for (const name of ["path", "edge"]) assert.deepEqual(result.relation(name), expected.relations[name]);
      assert.deepEqual(result.program, expected.program);
      assert.deepEqual(result.certificate, expected.certificate);
    }
  }
});

test("errors have the command's words", () => {
  const one = [{ cost: 1, value: 1 }];
  const spread = (from) => times(40, (_, i) => [{ cost: from + i, value: 1 }]);
  const selections = {
    "groups": [1, times(65_536, () => one)],
    "options-per-group": [1, [times(256, () => one[0])]],
    "values-per-option": [1, [[{ cost: 1, value: [1, 1, 1, 1, 1] }]]],
    "output-size": [times(1025, () => 1), times(1024, () => one)],
    "value-total": [4, times(4, () => [{ cost: 1, value: 2 ** 52 }, { cost: 1, value: 4611686018427387904n }])],
    "work": [4_294_967_295, spread(2 ** 31)],
    "memory": [8_000_000, spread(4_000_000)],
    "certificate-work": [2_097_151, [...times(16, () => times(255, () => ({ cost: 500_000, value: 1 }))), one]],
    "no-values": [1, [[{ cost: 1, value: [] }]]],
    "value-count": [1, [[{ cost: 1, value: 1 }, { cost: 1, value: [1, 2] }]]],
  };
  const text = (document) => JSON.stringify(document, (_, value) => (typeof value === "bigint" ? `${value}n` : value))
    .replace(/"(\d+)n"/g, "$1");
  const cases = [
    ...Object.entries(selections).map(([code, [budget, groups]]) =>
      [code, ["select"], text({ budget, groups }), () => select(budget, groups)]),
    ["load-count", ["assign"], text({ capacities: [1], jobs: [[[1, 2]]] }), () => assign([1], [[[1, 2]]])],
    ["missing-field", ["select"], text({ budget: 1, groups: [[{ value: 1 }]] }), () => select(1, [[{ value: 1 }]])],
    ["not-a-label", ["reachable"], text({ rules: "p(x) :- e(x).", facts: { e: [[1.5]] } }),
      () => reachable("p(x) :- e(x).", { e: [[1.5]] })],
    ["not-an-integer", ["assign"], text({ capacities: [1], jobs: [[["1"]]] }), () => assign([1], [[["1"]]])],
    ...[
      ["unsupported-type", "(set-logic QF_UFLIA)(check-sat)(declare-const x Real)(check-sat)"],
      ["unclosed-bracket", "(set-logic QF_UFLIA)(assert"],
    ].map(([code, script]) => [code, ["smt"], script, () => smt(script)]),
  ];
  for (const [code, args, document, solve] of cases) {
    const { message, printed } = native(args, document);
    assert.throws(solve, (error) => {
      assert.equal(error.code, code);
      assert.equal(error.message.split("\n")[0], message);
      assert.equal(error.output, printed);
      return true;
    });
  }
  sameSelection(...selections["certificate-work"], { check: false });
});
