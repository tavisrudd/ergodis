import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import test from "node:test";

const path = (name) => fileURLToPath(new URL(name, import.meta.url));
const skip = spawnSync("tsc", ["--version"]).error ? "tsc is not installed" : false;

// The suite needs one compiler. ERGODIS_OLDEST_TSC names another, the oldest that
// the package supports, for the programs that every compiler must accept.
const compilers = ["tsc", process.env.ERGODIS_OLDEST_TSC].filter(Boolean);

function check(files, module, resolution, lib, flags = ["--exactOptionalPropertyTypes"], compiler = "tsc") {
  return spawnSync(compiler, [
    "--noEmit", "--strict", ...flags, "--noUncheckedIndexedAccess",
    "--target", "es2022", "--lib", lib, "--module", module, "--moduleResolution", resolution,
    ...files.map(path),
  ], { encoding: "utf8", cwd: path(".") });
}

function compile(files, module, resolution, lib = "es2022") {
  const { status, stdout } = check(files, module, resolution, lib);
  assert.equal(status, 0, stdout);
}

for (const [module, resolution] of [
  ["node20", "node16"], ["nodenext", "nodenext"], ["esnext", "bundler"],
]) {
  test(`a strict project compiles with module ${module}`, { skip }, () => {
    compile(["usage.mts"], module, resolution, "es2022,dom");
  });

  test(`every README example compiles with module ${module}`, { skip }, () => {
    const readme = readFileSync(new URL("../node_modules/ergodis/README.md", import.meta.url), "utf8");
    const files = [...readme.matchAll(/```[jt]s\n(.*?)```/gs)].map(([, text], index) => {
      writeFileSync(path(`readme-${index}.mts`), text);
      return `readme-${index}.mts`;
    });
    assert.ok(files.length >= 7);
    compile(files, module, resolution, "es2022,dom");
  });
}

for (const [module, resolution] of [["node20", "node16"], ["nodenext", "nodenext"]]) {
  test(`a CommonJS file compiles with module ${module}`, { skip }, () => {
    writeFileSync(path("commonjs.cts"),
      'import { assign } from "ergodis";\nexport const assigned: number = assign([1], []).assigned;\n');
    compile(["commonjs.cts"], module, resolution);
  });
}

for (const compiler of compilers) {
  test(`functions around the package compile with ${compiler}`, { skip }, () => {
    const { status, stdout } = check(["wrappers.mts"], "nodenext", "nodenext", "es2022,dom", undefined, compiler);
    assert.equal(status, 0, stdout);
  });
}

// Each call has one mistake, and the error must start at the text after `^`.
const mistakes = [
  "select(8, [[{ cost: 3, ^vaule: 5 }]]);",
  "select(8, { app: { small: { cost: 3, ^vaule: 5 } } });",
  'select(8, [[{ ^cost: "3", value: 5 }]]);',
  'select(8, { app: { small: { ^cost: "3", value: 5 } } });',
  "select(8, [[{ cost: 3, value: 5 }], [^{ cost: 4 }]]);",
  'select(^"8", [[{ cost: 3, value: 5 }]]);',
  "select([5, 8], [[{ cost: 3, value: 5 }]], { ^chek: false });",
  "await new ErgodisWorker().select(8, [[{ cost: 3, ^vaule: 5 }]]);",
  "select(5, ^7);",
  "select(5, ^() => 1);",
  'reachable("p(x) :- e(x).", { e: [["a"]] }, { ^suport: true });',
  'reachable("p(x) :- e(x).", { e: [[1]] }, { ^suport: true });',
  'reachable("p(x) :- e(x).", { e: [["home", ^true]] });',
  'reachable("p(x) :- e(x).", { e: [^"home"] });',
  'reachable(^5, { e: [["home"]] });',
  'leastCosts("p(x) :- e(x).", { e: [^{ tuple: ["a"] }] });',
  'leastCosts("p(x) :- e(x).", { e: [{ tuple: ["a"], ^cots: 1 }] });',
  'leastCosts("p(x) :- e(x).", { e: [{ tuple: ["a"], ^cost: "1" }] });',
  'leastCosts("p(x) :- e(x).", { e: [{ tuple: ["a"], cost: 1 }] }, { ^suport: true });',
  'await new ErgodisWorker().reachable("p(x) :- e(x).", { e: [["a"]] }, { ^suport: true });',
  'await new ErgodisWorker().leastCosts("p(x) :- e(x).", { e: [^{ tuple: ["a"] }] });',
  "assign({ gpu: 1 }, ^5);",
  "assign({ gpu: 1 }, ^new Date());",
  "assign({ gpu: 1 }, ^new Map([['a', 1]]));",
  "assign({ gpu: 1 }, ^() => 1);",
  "assign({ gpu: 1 }, ^[[[1]]]);",
  "assign(^() => 1, {});",
  "assign([1], ^5);",
  "assign([1], ^{ a: { b: { gpu: 1 } } });",
  "assign({ gpu: 1 }, { ^a: new Machine() });",
  "assign({ gpu: 1 }, { ^a: 3 });",
  "assign({ gpu: 1 }, { a: { ^b: 3 } });",
  'assign({ gpu: 1 }, { a: { b: { ^gpu: "1" } } });',
  "assign({ gpu: 1 }, { a: { b: { gpu: 1, ^cpuu: 1 } } });",
  "assign({ gpu: 1 }, { a: { ^b: texts } });",
  "assign({ gpu: 1 }, { a: { b: { ^gpu: undefined } } });",
  'assign({ gpu: 1 }, { a: { b: { ^gpu: new Map([["a", 1]]).get("a") } } });',
  "assign({ gpu: 1 }, { a: { b: [^1] } });",
  "assign({ gpu: 1 }, { ^a: [{ gpu: 1 }] });",
  "assign({ gpu: 1 }, ^misnamed);",
  "await new ErgodisWorker().assign({ gpu: 1 }, ^5);",
  'reachable("p(x, y) :- e(x, y).", { e: [["a", ^1]] });',
  'reachable("p(x, y) :- e(x, y).", { e: [["a", "b"], [^1, "b"]] });',
  'reachable("p(x) :- e(x).", ^() => 1);',
  'reachable("p(x) :- e(x).", ^new Map([["e", [["a"]]]]));',
  'leastCosts("p(x, y) :- e(x, y).", { e: [{ tuple: ["a", ^1], cost: 1 }] });',
  'await new ErgodisWorker().reachable("p(x, y) :- e(x, y).", { e: [["a", ^1]] });',
  "select(1, [[{ cost: 1, value: [1, 2, 3, 4, ^5] }]]);",
  "select(1, { g: { o: { cost: 1, value: [1, 2, 3, 4, ^5] } } });",
  "select(1, { g: ^() => ({ cost: 1, value: 1 }) });",
  'select(1, { ^g: new Map([["o", { cost: 1, value: 1 }]]) });',
];

for (const [name, flags] of [["with", ["--exactOptionalPropertyTypes"]], ["without", []]]) {
  test(`a mistake in an argument is reported where it is, ${name} exactOptionalPropertyTypes`, { skip }, () => {
    const lines = [
      'import { assign, leastCosts, reachable, select } from "ergodis";',
      'import { ErgodisWorker } from "ergodis/worker";',
      "class Machine { fast = { gpu: 1 }; start() {} }",
      'const texts: Record<string, string> = { gpu: "1" };',
      "const misnamed = { a: { b: { gpu: 1, cpuu: 1 } } };",
    ];
    const expected = mistakes.map((text, index) =>
      `mistakes.mts(${lines.length + index + 1},${text.indexOf("^") + 1})`);
    writeFileSync(path("mistakes.mts"), [...lines, ...mistakes.map((text) => text.replace("^", ""))].join("\n"));
    const { stdout } = check(["mistakes.mts"], "nodenext", "nodenext", "es2022", flags);
    const found = [...stdout.matchAll(/^(mistakes\.mts\(\d+,\d+\)): error/gm)].map(([, place]) => place);
    assert.deepEqual(found, expected, stdout);
    const at = (text) => expected[mistakes.findIndex((mistake) => mistake.includes(text))];
    const explained = (text, reason) => assert.ok(stdout.split("\n").some((line) =>
      line.startsWith(at(text)) && line.includes(reason)), `${text}: ${reason}\n${stdout}`);
    explained('^gpu: "1"', "Type 'string' is not assignable to type 'number | bigint'");
    explained("^gpu: undefined", "Type 'undefined' is not assignable to type 'number | bigint'");
    explained("^cpuu", "cpuu is not a capacity");
    explained("}, ^5", "named capacities need jobs with names");
    explained("^[[[1]]]", "named capacities need jobs with names");
    explained("^suport", "Did you mean to write 'support'?");
    explained("^{ tuple", "Property 'cost' is missing");
    explained('"a", ^1]] });', "Type 'number' is not assignable to type 'string'");
  });
}
