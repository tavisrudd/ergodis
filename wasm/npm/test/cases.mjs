// One table of calls for the module and the Worker client, with what each must
// give. Expected values come from the documented contract, not from a run.

const EITHER = [[2, 0], [0, 2]];
const LIMITED = [[3, 3], [EITHER, EITHER, EITHER]];
const ROADS = {
  road: [{ tuple: ["home", "mall"], cost: 4 }, { tuple: ["home", "park"], cost: 1 },
    { tuple: ["park", "mall"], cost: 2n }],
  dist: [{ tuple: ["home"], cost: 0 }],
};
const CLOSURE = "path(x, y) :- edge(x, y).\npath(x, z) :- path(x, y), edge(y, z).";
const ONE = [[{ cost: 1, value: 1 }]];
const BIG = 9007199254740993n;
// Two exact values whose sum, 9007199254740993, is not an exact number.
const SUMS = [[{ cost: 1, value: [9007199254740991, 0] }], [{ cost: 1, value: [2, 0] }]];
const LATER_SUMS = SUMS.map(([{ cost, value }]) => [{ cost, value: [...value].reverse() }]);
const NEEDS_BIGINT = "[bigint-needed] a total value is 9007199254740993, which a JavaScript number cannot hold exactly\n" +
  "  = help: pass { bigint: true }";
const NAMED_JOBS = '\n  = help: a job has options, and an option has loads, for example {"build": {"fast": {"gpu": 3}}}';
const ONE_OPTION = '\n  = help: for an item to take or leave, give it one option: {"tent": {"take": { cost: 3, value: 5 }}}';
class Machine { gpu = 5; }
const hole = [5, , 4];
const proto = JSON.parse('{"__proto__": 3, "constructor": 1}');

/** [what it shows, function, arguments, the answer] */
export const answers = [
  // A limit of 0 pays for no work, but first fit places both jobs, which no
  // plan passes, so that plan is the answer.
  ["a stop that assigns every job answers", "assign", [[1, 1], [[[1, 0]], [[0, 1]]], { maxWork: 0 }], {
    assigned: 2, allAssigned: true, choices: [0, 0], totalLoads: [1, 1],
  }],
  ["lists give indexes", "assign", [[5, 4], [[[6, 0], [3, 0]], [], [[0, 4]]]], {
    assigned: 2, allAssigned: false, choices: [1, null, 0], totalLoads: [3, 4],
  }],
  // Capacities whose product passes the 32-bit addresses of WebAssembly.
  ["one job on the largest capacity", "assign", [[4294967295], [[[1]]]], {
    assigned: 1, allAssigned: true, choices: [0], totalLoads: [1],
  }],
  ["one job on a machine", "assign", [{ vcpu: 64, ramMb: 65536, diskMb: 1000000 },
    { vm: { small: { vcpu: 1, ramMb: 0, diskMb: 0 } } }], {
    assigned: 1, allAssigned: true, choices: { vm: "small" }, totalLoads: { vcpu: 1, ramMb: 0, diskMb: 0 },
  }],
  // The third job of each half fits beside neither of the other two. Fractions
  // of jobs reach 0.8 more for each half, 5.6 in all, so no bound made from them
  // shows that 4 is the most, and the search runs.
  ["a search over capacities with a large product", "assign", [[9, 9, 9, 9, 4294967295], [
    [[5, 0, 0, 0, 5]], [[0, 5, 0, 0, 5]], [[5, 5, 0, 0, 0]],
    [[0, 0, 5, 0, 5]], [[0, 0, 0, 5, 5]], [[0, 0, 5, 5, 0]],
  ]], {
    assigned: 4, allAssigned: false, choices: [0, 0, null, 0, 0, null], totalLoads: [5, 5, 5, 5, 20],
  }],
  ["names give names", "assign", [{ gpu: 5, cpu: 4 }, {
    build: { huge: { gpu: 6 }, "on gpu": { gpu: 3n } }, test: { "on cpu": { cpu: 4 } },
  }], {
    assigned: 2, allAssigned: true, choices: { build: "on gpu", test: "on cpu" }, totalLoads: { gpu: 3, cpu: 4 },
  }],
  ["any name is safe as a key", "assign", [proto,
    { 'a "b".c\nd': { [10]: { ["__proto__"]: 3 }, [9]: { constructor: 2 } }, ...JSON.parse('{"__proto__": {"toString": {}}}') },
  ], {
    assigned: 2, allAssigned: true, choices: JSON.parse('{"a \\"b\\".c\\nd": "10", "__proto__": "toString"}'),
    totalLoads: JSON.parse('{"__proto__": 3, "constructor": 0}'),
  }],
  ["typed arrays and bigints are lists of integers", "assign",
    [BigUint64Array.of(1n, 2n), [[Uint8Array.of(1, 2)]], { maxWork: 2n ** 70n }],
    { assigned: 1, allAssigned: true, choices: [0], totalLoads: [1, 2] }],
  // Weights 1 and 2 give every option the total 2; build must take the cpu.
  ["a positive grading gives the same assignment", "assign",
    [[2, 1], [[[2, 0]], [[2, 0], [0, 1]]], { positiveGrading: [1, 2] }],
    { assigned: 2, allAssigned: true, choices: [0, 1], totalLoads: [2, 1] }],
  ["named weights follow the capacities", "assign", [{ gpu: 2, cpu: 1 },
    { train: { "on gpu": { gpu: 2 } }, build: { "on gpu": { gpu: 2 }, "on cpu": { cpu: 1 } } },
    { positiveGrading: { cpu: 2, gpu: 1 } }], {
    assigned: 2, allAssigned: true, choices: { train: "on gpu", build: "on cpu" }, totalLoads: { gpu: 2, cpu: 1 },
  }],
  ["one budget gives one selection", "select",
    [3, [[{ cost: 2, value: [1, 5] }, { cost: 3, value: [1, 9] }], [{ cost: 1, value: [0, 50] }], []]],
    { budget: 3, cost: 3, value: 1, values: [1, 55], choices: [0, 0, null], certificateChecked: true }],
  ["several budgets give several selections, in order", "select",
    [[8, 0, 5], [[{ cost: 3, value: 5 }, { cost: 4, value: 6 }], [{ cost: 4, value: 7 }, { cost: 6, value: 9 }]], { check: false }],
    [
      { budget: 8, cost: 8, value: 13, values: [13], choices: [1, 0], certificateChecked: false },
      { budget: 0, cost: 0, value: 0, values: [0], choices: [null, null], certificateChecked: false },
      { budget: 5, cost: 4, value: 7, values: [7], choices: [null, 0], certificateChecked: false },
    ]],
  ["a list of one budget gives a list", "select", [[1], ONE],
    [{ budget: 1, cost: 1, value: 1, values: [1], choices: [0], certificateChecked: true }]],
  ["options may have other fields", "select", [[4], { site: { small: { cost: 3, value: 5, load: 9 } } }],
    [{ budget: 4, cost: 3, value: 5, values: [5], choices: { site: "small" }, certificateChecked: true }]],
  ["bigint values keep every digit", "select", [1, [[{ cost: 1, value: BIG }]], { bigint: true }],
    { budget: 1, cost: 1, value: BIG, values: [BIG], choices: [0], certificateChecked: true }],
  ["a sum beyond the exact numbers keeps every digit", "select", [2, SUMS, { bigint: true }],
    { budget: 2, cost: 2, value: BIG, values: [BIG, 0n], choices: [0, 0], certificateChecked: true }],
  ["a negative model integer keeps its sign", "smt", ["(declare-const x Int)(assert (= x (- 5)))(check-sat)"],
    { output: "sat\n", checks: [{ answer: "sat", model: { x: -5 } }], answers: ["sat"] }],
  ["each check has its model", "smt", [
    "(declare-const x Int)(declare-const |__proto__| Int)(declare-const on Bool)(assert (= (* 2 x) 14))" +
    "(assert (= |__proto__| 1))(assert on)(check-sat)(push 1)(assert (< x 2))(check-sat)(pop 1)",
  ], {
    output: "sat\nunsat\n",
    checks: [{ answer: "sat", model: JSON.parse('{"__proto__": 1, "on": true, "x": 7}') }, { answer: "unsat" }],
    answers: ["sat", "unsat"],
  }],
  // y is 2^62 and z is 2^124, so x would be 2^123 + 1/2.
  ["a check may stop undecided", "smt", ["(declare-const x Int)(declare-const y Int)(declare-const z Int)" +
    "(assert (= y 4611686018427387904))(assert (= z (* 4611686018427387904 y)))(assert (< z (* 2 x) (+ z 2)))(check-sat)"],
    { output: "unknown\n", checks: [{ answer: "unknown", reason: "integer-range" }], answers: ["unknown"] }],
  ["model integers may be bigints", "smt", [`(declare-const x Int)(assert (= x ${BIG}))(check-sat)`, { bigint: true }],
    { output: "sat\n", checks: [{ answer: "sat", model: { x: BIG } }], answers: ["sat"] }],
  // 2^63 - 1 + 1 = 2^63; 10^29 * x = 10^29 * 3 holds only at x = 3; and
  // 10^30 - 2 < x < 10^30 only at x = 10^30 - 1. Each check runs.
  ["integers beyond 64 bits are exact", "smt", [
    "(declare-const x Int)(push 1)(declare-const y Int)(assert (= x 9223372036854775807))" +
    "(assert (= y (+ x 1)))(check-sat)(pop 1)" +
    "(push 1)(assert (= (* 100000000000000000000000000000 x) (* 100000000000000000000000000000 3)))" +
    "(check-sat)(pop 1)(assert (< x 1000000000000000000000000000000))" +
    "(assert (> x (- 1000000000000000000000000000000 2)))(check-sat)(assert (< x 1))(check-sat)",
    { bigint: true }], {
    output: "sat\nsat\nsat\nunsat\n",
    checks: [
      { answer: "sat", model: { x: 9223372036854775807n, y: 9223372036854775808n } },
      { answer: "sat", model: { x: 3n } },
      { answer: "sat", model: { x: 999999999999999999999999999999n } },
      { answer: "unsat" },
    ],
    answers: ["sat", "sat", "sat", "unsat"],
  }],
  ["reachable facts", "reachable", [CLOSURE, { edge: [["a", "b"], ["b", "c"]] }],
    { path: [["a", "b"], ["a", "c"], ["b", "c"]], edge: [["a", "b"], ["b", "c"]] }],
  ["number labels stay numbers and text labels text", "reachable", ["p(x) :- e(x).", { e: [[-7], [10], [9]] }],
    { p: [[-7], [9], [10]] }],
  ["digits given as text stay text", "reachable", ["p(x) :- e(x).", { e: [["7"]] }, { support: true }], { p: [["7"]] }],
  ["least costs", "leastCosts", ["dist(y) :- dist(x), road(x, y).", ROADS],
    { dist: [{ tuple: ["home"], cost: 0 }, { tuple: ["mall"], cost: 3 }, { tuple: ["park"], cost: 1 }] }],
];

const type = (message, path, code = /^\[(.*?)\]/.exec(message)[1]) => ({ name: "ErgodisTypeError", code, message, path });
const input = (message, path = null, more = {}) => ({ ...type(message, path), name: "ErgodisInputError", ...more });

/** [function, arguments, the error] */
export const mistakes = [
  // Types, from the package.
  ["assign", [[true], [[[1]]]], type("[not-an-integer] capacities[0] must be an integer, not true\n  = found: a Boolean", ["capacities", 0])],
  ["assign", [["5"], [[[1]]]], type('[not-an-integer] capacities[0] must be an integer, not the text "5"', ["capacities", 0])],
  ["assign", [{ gpu: 5 }, { build: { fast: { gpu: null } } }], type(
    '[not-an-integer] jobs["build"]["fast"]["gpu"] must be an integer, not null\n  = help: leave out a capacity the option does not use',
    ["jobs", "build", "fast", "gpu"])],
  ["assign", [[NaN], []], type("[not-an-integer] capacities[0] must be an integer, not NaN", ["capacities", 0])],
  // No capacity can be so large, so a bigint would be refused too.
  ["assign", [[2 ** 53], []], input("[number-range] capacities[0] is 9007199254740992, " +
    "but a capacity must be from 0 to 4294967295", ["capacities", 0])],
  ["assign", [[1], [], { maxWork: 2 ** 53 }], type("[inexact-number] maxWork is 9007199254740992, which JavaScript may have rounded\n" +
    "  = help: numbers above 9007199254740991 must be bigints, such as 9007199254740993n", ["maxWork"])],
  ["assign", [5, []], type("[not-a-list] capacities must be a list of integers or named integers, not 5", ["capacities"])],
  ["assign", ["54", []], type('[not-a-list] capacities must be a list of integers or named integers, not the text "54"', ["capacities"])],
  ["assign", [new Set([5, 4]), [[[1, 0]]]], type("[not-a-list] capacities must be a list, but a set has no order\n" +
    "  = help: pass a list, so that each load belongs to a known capacity", ["capacities"])],
  ["assign", [[5], [[[1]].values()]], type("[not-a-list] jobs[0] must be a list of options, but an iterator can be read only once\n" +
    "  = help: wrap it in Array.from(...)", ["jobs", 0])],
  ["assign", [new Float64Array([5]), []], type("[not-a-list] capacities must be a list of integers or named integers, not a Float64Array", ["capacities"])],
  ["assign", [{ gpu: 5 }, [[[3]]]], type("[mixed-forms] jobs is a list, but capacities has names\n" +
    '  = help: name the jobs too, for example {"build": {"fast": {"gpu": 3}}}', ["jobs"])],
  ["assign", [[5], { build: { fast: { gpu: 3 } } }], type("[mixed-forms] capacities is a list, but jobs has names\n" +
    '  = help: name the capacities too, for example {"gpu": 5}', ["capacities"])],
  ["assign", [new Map([["gpu", 5]]), {}], type("[not-an-object] capacities is a Map, but names must be the keys of a plain object\n" +
    "  = help: pass Object.fromEntries(capacities)", ["capacities"])],
  ["assign", [hole, []], type("[missing-item] capacities[1] is missing\n  = found: a gap in the array", ["capacities", 1])],
  ["assign", [[1, 1], [[0, 1]]], { ...type("[not-a-list] jobs[0][0] must be a list of loads, not 0\n" +
    "  = help: a job is a list of options, and an option a list of loads, such as [[3, 0], [0, 2]]\n\n" +
    "[not-a-list] jobs[0][1] must be a list of loads, not 1\n" +
    "  = help: a job is a list of options, and an option a list of loads, such as [[3, 0], [0, 2]]", ["jobs", 0, 0]) }],
  // The missing load of jobs[1][0] is not mentioned until the types are right.
  ["assign", [[5.5, 4], [[[3, null]], [[2]]]], type("[not-an-integer] capacities[0] must be an integer, not 5.5\n\n" +
    "[not-an-integer] jobs[0][0][1] must be an integer, not null", ["capacities", 0])],
  ["assign", [[1], [[[null], [null], [undefined]]]], { ...type("[not-an-integer] jobs[0][0][0] must be an integer, not null\n" +
    "  and 1 more load has the same mistake\n\n[not-an-integer] jobs[0][2][0] must be an integer, not undefined", ["jobs", 0, 0, 0]), omitted: 1 }],
  ["assign", [[1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7], []], { ...type(
    [1.1, 1.2, 1.3, 1.4, 1.5].map((n, i) => `[not-an-integer] capacities[${i}] must be an integer, not ${n}`).join("\n\n") +
    "\n\nand 2 more mistakes", ["capacities", 0]), omitted: 2 }],
  ["assign", [[1], [[[1]]], { maxWrok: 1 }], type('[unknown-option] assign has no option "maxWrok"\n' +
    '  = guess: did you mean "maxWork"?', null)],
  ["assign", [[1], [], { maxWork: "9" }], type('[option-type] maxWork must be an integer, not the text "9"', ["maxWork"])],
  ["assign", [[5], [], { positiveGrading: [1.5] }],
    type("[not-an-integer] positiveGrading[0] must be an integer, not 1.5", ["positiveGrading", 0])],
  ["assign", [[5], [], { positiveGrading: 5 }],
    type("[not-a-list] positiveGrading must be a list of integers, not 5", ["positiveGrading"])],
  ["assign", [[5], [], { positiveGrading: { gpu: 1 } }], type("[mixed-forms] positiveGrading has names, " +
    "but capacities is a list\n  = help: give a list with one weight for each capacity, in the same order", ["positiveGrading"])],
  // Capacities of neither form are the only mistake of form.
  ["assign", [5, [[[1]]], { positiveGrading: { a: 1 } }],
    type("[not-a-list] capacities must be a list of integers or named integers, not 5", ["capacities"])],
  ["assign", [null, { j: { o: { a: 1 } } }, { positiveGrading: { a: 1 } }],
    type('[not-an-object] capacities must be an object of integers, not null\n  = help: such as {"gpu": 5}', ["capacities"])],
  ["assign", [{ gpu: 5 }, {}, { positiveGrading: [1] }], type("[mixed-forms] positiveGrading is a list, " +
    'but capacities has names\n  = help: name the weights too, for example {"gpu": 1}', ["positiveGrading"])],
  ["assign", [[1], [], null], type("[not-an-object] options must be an object, not null", ["options"])],
  ["select", [1, ONE, { check: "no" }], type('[option-type] check must be true or false, not the text "no"', ["check"])],
  ["select", [5, [[[3, 5]]]], type("[pair-shape] groups[0][0] must be a { cost, value } object, not a list\n" +
    "  = help: an option names its numbers, such as { cost: 3, value: 5 }", ["groups", 0, 0])],
  ["select", [5, [{ cost: 3, value: 5 }]], type("[not-a-list] groups[0] must be a list of options, not an object\n" +
    "  = help: for items to take or leave, put each in a list of its own: [[{ cost: 3, value: 5 }], [{ cost: 4, value: 6 }]]", ["groups", 0])],
  ["select", ["5", ONE], type('[not-a-list] budget must be an integer or a list of integers, not the text "5"', ["budget"])],
  ["smt", [5], type("[not-a-string] script must be text, not 5", ["script"])],
  ["reachable", ["p(x) :- e(x).", { e: ["home"] }], type('[not-a-tuple] facts["e"][0] must be a tuple of labels, not the text "home"\n' +
    '  = help: write ["home"] for one label', ["facts", "e", 0])],
  ["reachable", ["p(x) :- e(x).", { e: [["home"], [1]] }], type('[mixed-labels] facts mixes text and integer labels: "home" and 1\n' +
    "  = expected: labels that are all text or all integers", ["facts"])],
  ["reachable", ["p(x) :- e(x).", { e: [[true]] }], type('[not-a-label] facts["e"][0][0] must be text or an integer, not true', ["facts", "e", 0, 0])],
  ["reachable", ["p(x) :- e(x).", { e: [[5n]] }], type('[not-a-label] facts["e"][0][0] must be text or a number, not 5n\n' +
    "  = help: write large labels as text", ["facts", "e", 0, 0])],
  ["reachable", ["p(x) :- e(x).", { e: [{ tuple: ["home"], cost: 1 }] }], type('[costs-form] facts["e"] gives costs, but reachable takes tuples alone\n' +
    '  = expected: a list of labels for each tuple, such as ["home"]', ["facts", "e"])],
  ["leastCosts", ["p(x) :- e(x).", { e: [["home"]] }], type('[costs-form] facts["e"] lists tuples without costs\n' +
    '  = expected: a cost for each tuple, such as {"tuple": ["home"], "cost": 0}', ["facts", "e"])],
  ["assign", [{ gpu: 5 }, { t: [{ gpu: 1 }] }], type('[mixed-forms] jobs["t"] is a list, but jobs has names' + NAMED_JOBS, ["jobs", "t"])],
  ["assign", [{ gpu: 5 }, { t: { a: [1] } }], type('[mixed-forms] jobs["t"]["a"] is a list, but jobs has names' + NAMED_JOBS, ["jobs", "t", "a"])],
  ["assign", [{ gpu: 5 }, { build: { gpu: 3 } }], type('[not-an-object] jobs["build"]["gpu"] must be an object of loads, not 3' + NAMED_JOBS, ["jobs", "build", "gpu"])],
  ["assign", [{ gpu: 5 }, 5], type("[not-an-object] jobs must be an object of jobs, not 5" + NAMED_JOBS, ["jobs"])],
  ["assign", [new Machine(), {}], type("[not-an-object] capacities is an object of a class, but names must be the keys of a plain object\n" +
    "  = help: pass { ...capacities }", ["capacities"])],
  ["select", [5, { g: [{ cost: 1, value: 1 }] }], type('[mixed-forms] groups["g"] is a list, but groups has names\n' +
    '  = help: name the options too, for example {"small": { cost: 3, value: 5 }, "large": { cost: 4, value: 6 }}', ["groups", "g"])],
  ["select", [5, { tent: [3, 5] }], type('[mixed-forms] groups["tent"] is a list, but groups has names' + ONE_OPTION, ["groups", "tent"])],
  ["select", [5, { tent: { cost: 3, value: 5 } }], type('[not-an-object] groups["tent"] must be an object of options, not a { cost, value } object' + ONE_OPTION, ["groups", "tent"])],
  ["select", [5, ONE, new Map([["check", false]])], type("[not-an-object] options is a Map, but names must be the keys of a plain object\n" +
    "  = help: pass Object.fromEntries(options)", ["options"])],
  ["assign", [[1], [], Object.create({ maxWork: 1 })], type("[not-an-object] options is an object of a class, but names must be the keys of a plain object\n" +
    "  = help: pass { ...options }", ["options"])],
  ["select", [5, [[{ cost: 1, value: -(2 ** 53) }]]], type('[inexact-number] groups[0][0]["value"] is -9007199254740992, which JavaScript may have rounded\n' +
    "  = help: numbers below -9007199254740991 must be bigints, such as -9007199254740993n", ["groups", 0, 0, "value"])],
  ["reachable", ["p(x) :- e(x).", [["home"]]], type('[not-an-object] facts must be an object, not a list\n' +
    '  = expected: an object of relations, such as { road: [["home", "mall"]] }', ["facts"])],
  // Contradictions, from the package.
  ["select", [2, SUMS], input(NEEDS_BIGINT)],
  ["select", [2, LATER_SUMS], input(NEEDS_BIGINT)],
  ["assign", [{ gpu: 5 }, { t: { a: { gpuu: 0 } } }], input('[unknown-resource] jobs["t"]["a"] uses "gpuu", which is not a capacity\n' +
    '  = expected: "gpu"\n  = guess: did you mean "gpu"?', ["jobs", "t", "a"])],
  // Two names are equally near, so none is guessed.
  ["assign", [{ gpa: 5, gpb: 5 }, { t: { a: { gpc: 1 } } }], input('[unknown-resource] jobs["t"]["a"] uses "gpc", which is not a capacity\n' +
    '  = expected: "gpa" or "gpb"', ["jobs", "t", "a"])],
  ["assign", [{}, { t: { a: { gpu: 1 }, b: { gpu: 1 } } }], input('[unknown-resource] jobs["t"]["a"] uses "gpu", which is not a capacity\n' +
    "  and 1 more option has the same mistake", ["jobs", "t", "a"], { omitted: 1 })],
  ["assign", [{ aa: 1, bb: 1, cc: 1, dd: 1, ee: 1, ff: 1, gg: 1 }, { t: { a: { xyz: 1 } } }], input(
    '[unknown-resource] jobs["t"]["a"] uses "xyz", which is not a capacity\n  = expected: "aa", "bb", "cc", "dd", "ee" or 2 others', ["jobs", "t", "a"])],
  ["assign", [{ gpu: 5, cpu: 4 }, { build: { fast: { gpuu: 3 } } }], input('[unknown-resource] jobs["build"]["fast"] uses "gpuu", which is not a capacity\n' +
    '  = expected: "gpu" or "cpu"\n  = guess: did you mean "gpu"?', ["jobs", "build", "fast"])],
  ["assign", [[1], [], { maxWork: -1 }], input("[option-range] maxWork is -1, but it must be 0 or more", ["maxWork"])],
  ["assign", [[5, 5], [[[2, 0], [0, 1]]], { positiveGrading: [1] }], input("[weight-count] positiveGrading has 1 weight, " +
    "but there are 2 capacities\n  = expected: one weight for each capacity", ["positiveGrading"])],
  ["assign", [[5, 5], [[[2, 0], [0, 1]]], { positiveGrading: [1, 1] }], input("[grading] positiveGrading gives jobs[0][1] " +
    "the total 1, but jobs[0][0] 2\n  = expected: the same total of weight times load for every option\n" +
    "  = help: leave it out; it only changes speed", ["positiveGrading"])],
  ["assign", [{ gpu: 5, cpu: 5 }, { job: { fast: { gpu: 1 } } }, { positiveGrading: { cpu: 0, gpu: 1 } }],
    input('[number-range] positiveGrading["cpu"] is 0, but a weight must be from 1 to 4294967295', ["positiveGrading", "cpu"])],
  ["assign", [{ gpu: 5, cpu: 5, disk: 1 }, {}, { positiveGrading: { gpu: 1 } }],
    input('[weight-count] positiveGrading has no weight for "cpu" or "disk"\n  = expected: one weight for each capacity',
      ["positiveGrading"])],
  ["assign", [{ gpu: 5, cpu: 4 }, {}, { positiveGrading: { gpuu: 1, cpu: 1 } }],
    input('[unknown-resource] positiveGrading has a weight for "gpuu", which is not a capacity\n' +
      '  = expected: "gpu" or "cpu"\n  = guess: did you mean "gpu"?', ["positiveGrading"])],
  ["assign", [{ a: 5, b: 5 }, {}, { positiveGrading: { a: 1, c: 1 } }],
    input('[unknown-resource] positiveGrading has a weight for "c", which is not a capacity\n' +
      '  = expected: "a" or "b"\n\n[weight-count] positiveGrading has no weight for "b"\n' +
      "  = expected: one weight for each capacity", ["positiveGrading"])],
  ["select", [5, [[{ csot: 3, value: 5 }]]], input('[missing-field] groups[0][0] has no "cost"\n  = expected: a { cost, value } object\n' +
    '  = guess: did you mean "cost" where it has "csot"?', ["groups", 0, 0])],
  ["select", [5, [[{ load: 3, value: 5 }]]], input('[missing-field] groups[0][0] has no "cost"\n  = expected: a { cost, value } object', ["groups", 0, 0])],
  ["smt", ["\uFEFF(check-sat)"], input("[unexpected-character] script starts with a byte order mark\n" +
    '  = help: leave it out: script.replace("\\uFEFF", "")', null, { line: 1, column: 1 })],
  ["smt", ["problem.smt2"], input("[command-shape] script is the name of a file, not its text\n" +
    '  = found: "problem.smt2"\n  = help: read the file first, in Node with readFileSync(path, "utf8")', null, { line: 1, column: 1 })],
  ["smt", ["\n my file.smt2\n"], input("[command-shape] script is the name of a file, not its text\n" +
    '  = found: "my file.smt2"\n  = help: read the file first, in Node with readFileSync(path, "utf8")', null, { line: 2, column: 2 })],
  ["smt", ["(check-sat)\n\u{1f600} \ud800"], input("[not-text] script contains half of a surrogate pair at line 2, column 3", null, { line: 2, column: 3 })],
  // A line of a script ends at a line feed, a carriage return or both.
  ...["\n", "\r", "\r\n"].map((end) => ["smt", [`(check-sat)${end}${end}\u{1f600} \ud800`],
    input("[not-text] script contains half of a surrogate pair at line 3, column 3", null, { line: 3, column: 3 })]),
  ["smt", ["\r\r\n my file.smt2\r"], input("[command-shape] script is the name of a file, not its text\n" +
    '  = found: "my file.smt2"\n  = help: read the file first, in Node with readFileSync(path, "utf8")', null, { line: 3, column: 2 })],
  ["select", [1, [[{ cost: 1, value: BIG }]]], input("[bigint-needed] a total value is 9007199254740993, which a JavaScript number cannot hold exactly\n" +
    "  = help: pass { bigint: true }")],
  ["smt", [`(declare-const x Int)(assert (= x ${BIG}))(check-sat)`], input(
    "[bigint-needed] the value of `x` in checks[0] is 9007199254740993, which a JavaScript number cannot hold exactly\n" +
    "  = help: pass { bigint: true }", null, { output: "sat\n" })],
  // Mistakes and limits, from the solver, at the caller's names.
  ["assign", [[5, 4], [[[3, 0]], [[2]]]], input("[load-count] jobs[1][0] has 1 load, but there are 2 capacities\n" +
    "  = found: [2]\n  = expected: one load for each capacity", ["jobs", 1, 0])],
  ["assign", [{ 'a "b"': 5, cpu: 1 }, { build: { "x{0}\ny": { cpu: 1, 'a "b"': -1 } } }], input(
    '[number-range] jobs["build"]["x{0}U+000Ay"]["a \\"b\\""] is -1, but a load must be from 0 to 4294967295',
    ["jobs", "build", "x{0}\ny", 'a "b"'])],
  ["assign", [{ gpu: -5 }, {}], input('[number-range] capacities["gpu"] is -5, but a capacity must be from 0 to 4294967295', ["capacities", "gpu"])],
  ["select", [1, { site: { small: { cost: -1, value: 1 } } }], input(
    '[number-range] groups["site"]["small"] costs -1, but a cost must be from 0 to 4294967295', ["groups", "site", "small"])],
  ["select", [5, { a: { b: { cost: 1, value: 1 } }, c: { d: { cost: 1, value: [2, 3] } } }], input(
    '[value-count] groups["c"]["d"] has 2 values, but groups["a"]["b"] has 1\n  = found: [2, 3]\n' +
    "  = expected: the same number of values in every option", ["groups", "c", "d"])],
  ["select", [[], ONE], input("[no-budget] budget is an empty list\n  = expected: one budget, or a list with at least one", ["budget"])],
  ["reachable", ["dist(y) :- dist(x), raod(x, y).", { road: [["a", "b"]], dist: [["a"]] }], input(
    "[unknown-relation] `raod` has no facts and no rule derives it\n  --> rules, line 1, column 21\n  |\n" +
    "1 | dist(y) :- dist(x), raod(x, y).\n  |                     ^^^^ always empty\n  = guess: did you mean `road`, which is in the facts?",
    null, { line: 1, column: 21 })],
  ["smt", ["(check-sat)(declare-const x Real)"], {
    name: "ErgodisUnsupportedError", code: "unsupported-type", path: null, output: "sat\n", line: 1, column: 29,
  }],
  // Six units of capacity have room for three jobs of two, so counting units
  // does not show that two jobs are the most. A limit of 0 stops at the first
  // layer, whose two transitions are counted. The options of a job are tried in
  // ascending order of their loads, so the first job takes the second capacity.
  ["assign", [...LIMITED, { maxWork: 0 }], {
    name: "ErgodisLimitError", code: "max-work", limit: "max-work", value: 0, path: null,
    message: "[max-work] stopped at maxWork, 0; the best plan found assigns 2 of 3 jobs\n" +
      "  = help: work on a finished assignment shows how much a similar problem takes",
    best: { assigned: 2, allAssigned: false, choices: [1, 0, null], totalLoads: [2, 2], work: 2 },
    atMost: 3,
  }],
  ["assign", [{ a: 3, b: 3 },
    Object.fromEntries(["x", "y", "z"].map((job) => [job, { p: { a: 2 }, q: { b: 2 } }])), { maxWork: 0 }], {
    name: "ErgodisLimitError", code: "max-work", best: {
      assigned: 2, allAssigned: false, choices: { x: "q", y: "p", z: null }, totalLoads: { a: 2, b: 2 }, work: 2,
    },
  }],
  ["select", [1, { big: Object.fromEntries(Array.from({ length: 256 }, (_, i) => [`o${i}`, ONE[0][0]])) }], {
    name: "ErgodisLimitError", limit: "options-per-group", value: 255, path: ["groups", "big"],
    message: '[options-per-group] groups["big"] has 256 options, but a group can have at most 255',
  }],
];

const pick = (from, like) => Object.fromEntries(Object.keys(like).map((key) => [key, from[key]]));

/** Run every case through one solver; return what differs, as text. */
export async function differences(solver) {
  const shown = (value) => JSON.stringify(value, (_, one) => (typeof one === "bigint" ? `${one}n` : one));
  const wrong = [];
  const compare = (what, found, expected) => {
    if (shown(found) !== shown(expected)) wrong.push(`${what}: ${shown(found)}, not ${shown(expected)}`);
  };
  for (const [what, call, args, expected] of answers) {
    const before = shown(args);
    const result = await solver[call](...args);
    if (typeof result.relation === "function") {
      compare(what, Object.fromEntries(Object.keys(expected).map((name) => [name, result.relation(name)])), expected);
    } else if (call === "assign") {
      const { work, ...rest } = result;
      compare(what, rest, expected);
      compare(`${what}, its work`, Number.isSafeInteger(work), true);
    } else {
      compare(what, result, expected);
    }
    compare(`${what}, its arguments`, shown(args), before);
  }
  for (const [call, args, like] of mistakes) {
    const expected = { omitted: 0, output: "", line: null, column: null, ...like };
    const found = await (async () => solver[call](...args))().catch((error) => error);
    compare(`${call} ${shown(args)}`.slice(0, 120), pick(found, expected), expected);
  }
  return wrong;
}
