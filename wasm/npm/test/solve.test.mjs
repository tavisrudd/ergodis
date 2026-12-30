// Runs inside a project that installed the packed package.
import assert from "node:assert/strict";
import { execFileSync, execSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import * as ergodis from "ergodis";
import { ErgodisWorker } from "ergodis/worker";
import { differences } from "./cases.mjs";

const { assign, ErgodisError, ErgodisInputError, ErgodisTypeError, leastCosts, reachable, select, smt } = ergodis;
const packageRoot = new URL("../node_modules/ergodis/", import.meta.url);

const readme = readFileSync(new URL("README.md", packageRoot), "utf8");

test("following the README in an empty directory gives the first solve", () => {
  const project = new URL("../", import.meta.url);
  const packed = readdirSync(project).find((name) => /^ergodis-.*\.tgz$/.test(name));
  const directory = mkdtempSync(join(tmpdir(), "ergodis-readme-"));
  try {
    const [page] = readme.split("## Assign jobs");
    const file = page.match(/Save this as\s+`([^`]+)`/)[1];
    let printed;
    for (const [, language, text] of page.matchAll(/```(\w+)\n(.*?)```/gs)) {
      if (language === "js") {
        writeFileSync(join(directory, file), text);
        continue;
      }
      // Only the package's source differs: the packed file, not the registry.
      const commands = text.replace("npm install ergodis",
        `npm install --offline "${new URL(packed, project).pathname}"`);
      printed = execSync(commands, { cwd: directory, encoding: "utf8" });
    }
    assert.equal(printed, `${page.match(/^console\.log\(.*\); \/\/ (.*)$/m)[1]}\n`);
  } finally {
    rmSync(directory, { recursive: true });
  }
});

test("README examples print the results they show", () => {
  const blocks = [...readme.matchAll(/```js\n(.*?)```/gs)].map((match) => match[1]);
  assert.ok(blocks.some((block) => block.includes("ergodis/worker")));
  assert.ok(blocks.length >= 6);
  for (const block of blocks) {
    const shown = block.split("\n").flatMap((line) =>
      line.match(/^console\.log\(.*\); \/\/ (.*)$/)?.[1] ?? line.match(/^\/\/ (.*)$/)?.[1] ?? []);
    assert.ok(shown.length > 0, block);
    const file = new URL("readme-example.mjs", import.meta.url);
    writeFileSync(file, block);
    const printed = execFileSync(process.execPath, [file.pathname], { encoding: "utf8" });
    assert.deepEqual(printed.trimEnd().split("\n"), shown);
  }
});

test("the programs that show the types also run", () => {
  const printed = inNode('globalThis.wide = true;\nawait import("./usage.mts");');
  assert.match(printed, /^3 true /);
  assert.match(printed, /\[ 'sat' \] x = 7\n/);
  assert.match(printed, /0 1\n1 2\n$/);
});

test("the package loads with require and carries its licences", () => {
  const loaded = createRequire(import.meta.url)("ergodis");
  assert.equal(loaded.assign, assign);
  const files = readdirSync(packageRoot);
  for (const name of ["LICENSE", "THIRD-PARTY-NOTICES.txt", "COPYRIGHT-library.html", "README.md"]) {
    assert.ok(files.includes(name), name);
  }
  const manifest = JSON.parse(readFileSync(new URL("package.json", packageRoot), "utf8"));
  const core = readFileSync(join(process.env.ERGODIS_FIXTURES, "Cargo.toml"), "utf8");
  assert.equal(manifest.version, core.match(/^version = "(.*)"$/m)[1]);
  assert.equal(manifest.dependencies, undefined);
});

/**
 * Run `use` with a Worker that is a stand-in for the browser's: it runs the
 * packed Worker script, and its messages arrive later.
 */
async function withWorker(use) {
  const { default: script } = await import(new URL("worker-script.js", packageRoot));
  globalThis.Worker = class {
    constructor() {
      globalThis.Worker.latest = this;
      const post = (data) => setTimeout(() => this.onmessage({ data }));
      this.receive = new Function("postMessage", `let onmessage; ${script} return onmessage;`)(post);
    }
    postMessage(data) { this.receive({ data }); }
    terminate() {}
    ref() { this.held = true; }
    unref() { this.held = false; }
  };
  try { return await use(new ErgodisWorker()); } finally { delete globalThis.Worker; }
}

test("every case gives its answer or error from the module", async () => {
  assert.deepEqual(await differences(ergodis), []);
});

test("every case gives the same answer or error from the Worker client", async () => {
  assert.deepEqual(await withWorker(differences), []);
});

test("every error is an ErgodisError with complete diagnostics", () => {
  assert.throws(() => assign([5, 4], [[[3, 0]], [[2]]]), (error) => {
    assert.ok(error instanceof ErgodisInputError && error instanceof ErgodisError);
    assert.deepEqual(error.diagnostics, [{
      code: "load-count", message: "jobs[1][0] has 1 load, but there are 2 capacities",
      place: { type: "path", keys: ["jobs", 1, 0] }, label: null, found: "[2]",
      expected: "one load for each capacity", related: [], help: null,
    }]);
    assert.match(error.stack, /^ErgodisInputError: \[load-count\] /);
    return true;
  });
  assert.throws(() => smt("(declare-const count Int)\n(assert (> cuont 1))"), ({ diagnostics: [mistake] }) => {
    const { place, label, related, help } = mistake;
    assert.deepEqual(place, { type: "span", source: "script", line: 2, column: 12, endLine: 2, endColumn: 17 });
    assert.equal(label, "no constant or function has this name");
    assert.deepEqual(related[0].place,
      { type: "span", source: "script", line: 1, column: 16, endLine: 1, endColumn: 21 });
    assert.deepEqual(help, { text: "did you mean `count`?", certain: false, replacement: "count" });
    return true;
  });
});

test("every catalogue entry of the command has the same words here", async () => {
  const { smt: operation } = await import(new URL("operations.js", packageRoot));
  const fixture = readFileSync(join(process.env.ERGODIS_FIXTURES, "tests/fixtures/error_catalogue.txt"), "utf8");
  const entries = fixture.split("=== ").slice(1);
  assert.ok(entries.length > 0);
  const spelled = { max_work: "maxWork", check: "check: false" };
  for (const entry of entries) {
    const [, approved, json] = entry.match(/\n--- text\n(.*)\n--- json\n(.*?)(?:\n--- stdout\n.*)?$/s);
    const report = JSON.parse(json);
    // The package always sends a JSON document, so no reply points into one.
    if (report.diagnostics[0].place?.source === "input") continue;
    let expected = approved.replace(/^error(\[[^\]]*\]):/gm, "$1");
    for (const { option } of report.diagnostics.filter(({ option }) => option)) {
      const flag = option === "check" ? "--no-check" : `--${option.replaceAll("_", "-")}`;
      expected = expected.replaceAll(flag, spelled[option] ?? option);
    }
    assert.throws(() => operation("").read(`{"error":${json}}`), (error) => {
      assert.equal(error.message, expected);
      assert.equal(error.name, { input: "ErgodisInputError", type: "ErgodisTypeError", limit: "ErgodisLimitError",
        unsupported: "ErgodisUnsupportedError", fault: "ErgodisError" }[report.kind]);
      assert.equal(error.output, report.output);
      return true;
    });
  }
});

test("a reply that cannot be read is one clear fault", async () => {
  const { smt: operation } = await import(new URL("operations.js", packageRoot));
  const { read } = operation("");
  const error = (details) => JSON.stringify({ error: {
    kind: "input", diagnostics: [{ code: "a", message: "b", place: null, related: [], help: null }],
    omitted: 0, value: null, output: "", ...details,
  } });
  for (const reply of [undefined, "", "{}", '{"answer":{"output":"","checks":[{"answer":"maybe"}]}}',
    error({ kind: "other" }), error({ diagnostics: [] }),
    error({ diagnostics: [{ code: "a", message: "b", place: { source: "other", line: 1, column: 1 }, related: [] }] })]) {
    assert.throws(() => read(reply), {
      name: "ErgodisError", code: "unexpected-reply",
      message: /^\[unexpected-reply\] the solver gave a reply that this package cannot read\n/,
    }, reply);
  }
});

test("functions applied to numerals are decided without a clock", () => {
  // These take the class whose two searches take turns. The module has no
  // clock, and a read of it traps, so this test, which runs the module
  // itself, guards against such a read; the Rust test of these scripts runs
  // natively and cannot.
  for (const assertion of ["(= (f 1) 3)", "(= (f 0) 0)", "(> (f (+ 1 1)) 3)"]) {
    const script = `(declare-fun f (Int) Int)(assert ${assertion})(check-sat)`;
    assert.deepEqual(smt(script).answers, ["sat"], script);
  }
  const contradiction = "(declare-fun f (Int) Int)(assert (= (f 1) 3))(assert (= (f 1) 4))(check-sat)";
  assert.deepEqual(smt(contradiction).answers, ["unsat"]);
});

test("a relation is looked up by its exact name", () => {
  const rules = "dist(y) :- dist(x), road(x, y).";
  const result = leastCosts(rules, { road: [], dist: [{ tuple: ["home"], cost: 0 }] });
  assert.deepEqual(result.relation("road"), []);
  assert.throws(() => result.relation("dits"), (error) => {
    assert.ok(error instanceof ErgodisInputError);
    assert.equal(error.message, '[unknown-relation] the result has no relation "dits"\n' +
      '  = expected: "dist" or "road"\n  = guess: did you mean "dist"?');
    return true;
  });
  assert.throws(() => result.relation("constructor"), ErgodisInputError);
  assert.throws(() => result.relation(5), ErgodisTypeError);
  // Changing a returned list does not change the result.
  result.relation("dist")[0].tuple.push("more");
  assert.deepEqual(result.relation("dist"), [{ tuple: ["home"], cost: 0 }]);
});

test("a rule result carries its program, its labels, and its rule for each fact on request", () => {
  const closure = reachable("p(x) :- e(x).", { e: [["a"], ["b"]] });
  assert.equal(closure.program.domain, 2);
  assert.deepEqual(closure.labels, ["a", "b"]);
  assert.deepEqual(reachable("p(x) :- e(x).", { e: [[7], [3]] }).labels, [3, 7]);
  assert.equal(closure.certificate.witnesses, undefined);
  const supported = reachable("p(x) :- e(x).", { e: [["a"]] }, { support: true });
  assert.ok(Array.isArray(supported.certificate.witnesses));
});

test("a closure over a few hundred labels", () => {
  const rules = "path(x, y) :- edge(x, y). path(x, z) :- path(x, y), edge(y, z).";
  // Two rings, so a node reaches exactly the nodes of its own ring.
  const sizes = [200, 100];
  const edges = [];
  const expected = [];
  for (const [ring, size] of sizes.entries()) {
    const start = ring * sizes[0];
    for (let from = 0; from < size; from++) {
      edges.push([start + from, start + (from + 1) % size]);
      for (let to = 0; to < size; to++) {
        const steps = (to - from + size) % size || size;
        expected.push({ tuple: [start + from, start + to], cost: 2 * steps });
      }
    }
  }
  const closure = reachable(rules, { edge: edges }, { support: true });
  assert.deepEqual(closure.relation("path"), expected.map(({ tuple }) => tuple));
  const least = leastCosts(rules, { edge: edges.map((tuple) => ({ tuple, cost: 2 })) });
  assert.deepEqual(least.relation("path"), expected);
});

test("a later change of the arguments does not change a Worker's answer", () => withWorker(async (solver) => {
  const jobs = { build: { fast: { gpu: 1 } } };
  const capacities = { gpu: 1 };
  const answer = solver.assign(capacities, jobs);
  delete jobs.build;
  capacities.cpu = 1;
  const { choices, totalLoads } = await answer;
  assert.deepEqual([choices, totalLoads], [{ build: "fast" }, { gpu: 1 }]);
}));

test("calls after terminate and calls it stopped say so", () => withWorker(async (solver) => {
  const stopped = {
    name: "ErgodisError", code: "terminated",
    message: "[terminated] the solver was stopped by terminate() before it answered",
  };
  const unfinished = solver.smt("(check-sat)");
  solver.terminate();
  await assert.rejects(unfinished, stopped);
  await assert.rejects(solver.smt("(check-sat)"), stopped);
}));

/** Run a script beside this file in a new Node process and return its output. */
function inNode(script, flags = [], options = {}) {
  const file = new URL("child.mjs", import.meta.url);
  writeFileSync(file, script);
  return execFileSync(process.execPath, [...flags, file.pathname], { encoding: "utf8", ...options });
}

test("a solver that cannot start is a typed error, and the next call tries again", () => {
  const attempt = `
    import { assign } from "ergodis";
    const attempt = () => {
      try { return assign([1], [[[1]]]).assigned; } catch (error) { return String(error).split("\\n")[0]; }
    };`;
  const failure = /^ErgodisError: \[solver-stopped\] the solver stopped before it answered$/m;
  assert.match(inNode(`${attempt}console.log(attempt());`, ["--wasm-max-mem-pages=10"]), failure);
  const [first, second] = inNode(`${attempt}
    const { Instance } = WebAssembly;
    WebAssembly.Instance = function () { throw new RangeError("no memory"); };
    console.log(attempt());
    WebAssembly.Instance = Instance;
    console.log(attempt());`).split("\n");
  assert.match(first, failure);
  assert.equal(second, "1");
});

test("the Worker client says why it cannot start a Worker", () => {
  const start = (setup) => inNode(`${setup}
    const { ErgodisWorker } = await import("ergodis/worker");
    try { new ErgodisWorker(); } catch (error) { console.log(error.name, JSON.stringify(error.message)); }`);
  const refused = (message, found) => "ErgodisUnsupportedError " + JSON.stringify(`[no-worker] ${message}\n` +
    (found ? `  = found: ${found}\n` : "") + '  = help: import the functions from "ergodis" instead') + "\n";
  assert.equal(start("delete process.getBuiltinModule;"),
    refused("ErgodisWorker needs Node 20.16 or 22.3 or later"));
  assert.equal(start('Object.defineProperty(globalThis, "process", { value: undefined });'),
    refused("ErgodisWorker needs a browser or Node"));
  assert.equal(start(`
    delete process.getBuiltinModule;
    globalThis.Worker = class { constructor() { throw new TypeError("classic workers are not supported"); } };`),
  refused("ErgodisWorker could not start a Worker", "classic workers are not supported"));
  const permission = process.allowedNodeEnvironmentFlags.has("--permission") ? "--permission" : "--experimental-permission";
  const file = new URL("child.mjs", import.meta.url);
  writeFileSync(file, `
    const { ErgodisWorker } = await import("ergodis/worker");
    try { new ErgodisWorker(); } catch (error) { console.log(error.name, error.code, error.diagnostics[0].found !== null); }`);
  assert.equal(execFileSync(process.execPath, [permission, "--allow-fs-read=*", file.pathname], { encoding: "utf8" }),
    "ErgodisUnsupportedError no-worker true\n");
});

test("a Web Worker that cannot start gives way to a worker thread", () => {
  const printed = inNode(`
    const made = [], revoked = [];
    const { createObjectURL, revokeObjectURL } = URL;
    URL.createObjectURL = (blob) => { made.push(createObjectURL(blob)); return made.at(-1); };
    URL.revokeObjectURL = (url) => { revoked.push(url); revokeObjectURL(url); };
    globalThis.Worker = class { constructor() { throw new TypeError("not this kind of Worker"); } };
    const { ErgodisWorker } = await import("ergodis/worker");
    const solver = new ErgodisWorker();
    console.log((await solver.assign([1], [[[1]], [[1]]])).assigned, made.length, revoked.join() === made.join());
    solver.terminate();`);
  assert.equal(printed, "1 1 true\n");
});

test("an idle Web Worker that can be unreferenced is held only while a call waits", () => withWorker(async (solver) => {
  const worker = globalThis.Worker.latest;
  assert.equal(worker.held, false);
  const answer = solver.smt("(check-sat)");
  assert.equal(worker.held, true);
  await answer;
  assert.equal(worker.held, false);
}));

test("every case gives the same answer or error from a worker thread", async () => {
  const solver = new ErgodisWorker();
  try {
    assert.deepEqual(await differences(solver), []);
    // Calls sent together each get their own answer.
    const jobs = Array(4).fill([[1]]);
    const plans = await Promise.all([3, 1, 2].map((capacity) => solver.assign([capacity], jobs)));
    assert.deepEqual(plans.map(({ assigned }) => assigned), [3, 1, 2]);
  } finally {
    solver.terminate();
  }
});

/** An SMT-LIB script with far more work than a test waits for: 12 pigeons in 11 holes. */
function pigeons() {
  const holes = 11;
  let script = "(set-logic QF_UFLIA)";
  for (let pigeon = 0; pigeon <= holes; pigeon++) {
    script += `(declare-const p${pigeon} Int)(assert (and (>= p${pigeon} 0) (< p${pigeon} ${holes})))`;
    for (let other = 0; other < pigeon; other++) script += `(assert (not (= p${pigeon} p${other})))`;
  }
  return `${script}(check-sat)`;
}

test("terminate stops a worker thread's solve and rejects every unfinished call", async () => {
  const solver = new ErgodisWorker();
  const stopped = {
    name: "ErgodisError", code: "terminated",
    message: "[terminated] the solver was stopped by terminate() before it answered",
  };
  let ticks = 0;
  const timer = setInterval(() => { ticks += 1; }, 10);
  const solving = solver.smt(pigeons());
  const queued = solver.assign([1], [[[1]]]);
  await new Promise((resolve) => setTimeout(resolve, 500));
  solver.terminate();
  clearInterval(timer);
  await assert.rejects(solving, stopped);
  await assert.rejects(queued, stopped);
  await assert.rejects(solver.smt("(check-sat)"), stopped);
  assert.ok(ticks > 10, "the main thread stayed responsive");
  // A thread still solving would use about a second of processor time here.
  await new Promise((resolve) => setTimeout(resolve, 200));
  const before = process.cpuUsage();
  await new Promise((resolve) => setTimeout(resolve, 1000));
  const { user, system } = process.cpuUsage(before);
  assert.ok(user + system < 500_000, `${user + system} microseconds of processor time`);
});

test("a worker thread keeps Node running only while a call waits", () => {
  const printed = inNode(`
    import { ErgodisWorker } from "ergodis/worker";
    const solver = new ErgodisWorker();
    setTimeout(async () => console.log((await solver.assign([1], [[[1]], [[1]]])).assigned), 100);
    new ErgodisWorker();`, [], { timeout: 30_000 });
  assert.equal(printed, "1\n");
});

test("a worker thread that fails ends every call", () => {
  const printed = inNode(`
    const { Worker } = process.getBuiltinModule("node:worker_threads");
    const threads = { Worker: class extends Worker {
      constructor(source, options) { super("throw new Error('no thread here')", options); }
    } };
    process.getBuiltinModule = () => threads;
    const { ErgodisWorker } = await import("ergodis/worker");
    const solver = new ErgodisWorker();
    for (const call of [solver.smt("(check-sat)"), new Promise((resolve) => setTimeout(resolve, 500))
      .then(() => solver.smt("(check-sat)"))]) {
      await call.catch((error) => console.log(error.name, JSON.stringify(error.message)));
    }`);
  const failed = 'ErgodisError "[solver-stopped] the solver stopped before it answered\\n  = found: no thread here"\n';
  assert.equal(printed, failed + failed);
});

test("the solver answers again after a call that ran out of memory", () => {
  const printed = inNode(`
    import { reachable, smt } from "ergodis";
    const label = "x".repeat(30_000_000);
    try { reachable("p(x) :- e(x).", { e: [[label]] }); } catch (error) { console.log(error.name, error.code); }
    console.log(smt("(check-sat)").answers);`, ["--wasm-max-mem-pages=600"]);
  assert.equal(printed, "ErgodisError solver-stopped\n[ 'sat' ]\n");
});

test("memory that the engine refuses to select is a limit", () => {
  const printed = inNode(`
    import { select } from "ergodis";
    const groups = Array(10).fill([{ cost: 1, value: 1 }, { cost: 950_000, value: 9 }]);
    try { select(1_900_000, groups, { check: false }); }
    catch (error) { console.log(error.name, error.limit, error.value, error.message.split("\\n")[0]); }
    console.log(select(5, [[{ cost: 3, value: 5 }]]).cost);`, ["--wasm-max-mem-pages=600"]);
  // Two layers of 1,900,001 cells of 16 bytes, ten rows of a byte a cell,
  // twenty options of 24 bytes and ten groups of 8.
  const needed = 1_900_001 * (2 * 16 + 10) + 20 * 24 + 10 * 8;
  assert.equal(printed, "ErgodisLimitError memory null " +
    `[memory] the system refused the memory for the table, which needs ${needed} bytes\n3\n`);
});

test("an instance is kept between calls, but not after it stopped or grew large", () => {
  const printed = inNode(`
    import { smt } from "ergodis";
    const { Instance } = WebAssembly;
    let made = 0, fail = false;
    WebAssembly.Instance = function (module) {
      made += 1;
      const { exports } = new Instance(module);
      return { exports: { ...exports, solve() { if (fail) throw new Error("stopped"); return exports.solve(); } } };
    };
    const ask = (script) => { try { smt(script); } catch { } console.log(made); };
    ask("(check-sat)"); ask("(check-sat)");
    fail = true; ask("(check-sat)"); fail = false;
    ask("(check-sat)");
    ask(";" + " ".repeat(70_000_000)); ask("(check-sat)");`);
  assert.deepEqual(printed.trimEnd().split("\n"), ["1", "1", "1", "2", "2", "3"]);
});

test("an assignment that needs the longer search keeps its instance", () => {
  // 40 jobs for three equal hosts, which the first depth-first search does not decide.
  const loads = [
    [8, 22], [5, 51], [3, 31], [9, 23], [13, 61], [2, 9], [3, 10], [4, 26], [2, 63], [7, 17],
    [15, 64], [8, 45], [8, 12], [4, 51], [8, 10], [4, 1], [1, 2], [12, 32], [11, 31], [13, 62],
    [14, 61], [2, 19], [9, 55], [2, 41], [16, 50], [2, 54], [1, 41], [7, 7], [12, 26], [7, 41],
    [10, 39], [8, 56], [7, 43], [8, 43], [4, 51], [16, 56], [7, 42], [1, 24], [8, 51], [5, 29],
  ];
  const jobs = loads.map(([cpu, ram]) => [0, 2, 4].map((host) => {
    const load = [0, 0, 0, 0, 0, 0];
    [load[host], load[host + 1]] = [cpu, ram];
    return load;
  }));
  const printed = inNode(`
    import { assign } from "ergodis";
    const { Instance } = WebAssembly;
    let made = 0;
    WebAssembly.Instance = function (module) { made += 1; return new Instance(module); };
    for (let call = 0; call < 2; call += 1) assign([79, 403, 79, 403, 79, 403], ${JSON.stringify(jobs)});
    console.log(made);`);
  assert.equal(printed, "1\n");
});

test("an assignment that is refused memory gives its best plan", () => {
  // The module's memory section gets a maximum of 40 MiB. The third layer of the search
  // has up to a million states with 65 loads each.
  const printed = inNode(`
    import { assign } from "ergodis";
    const number = (value) => value < 128 ? [value] : [value % 128 + 128, ...number(value >> 7)];
    const read = (bytes, at) => {
      let value = 0, shift = 0;
      for (;; shift += 7) {
        const byte = bytes[at++];
        value += (byte & 127) << shift;
        if (byte < 128) return [value, at];
      }
    };
    const { Module } = WebAssembly;
    WebAssembly.Module = function (bytes) {
      for (let at = 8; at < bytes.length;) {
        const [size, start] = read(bytes, at + 1);
        if (bytes[at] === 5) {
          const [least] = read(bytes, start + 2);
          const section = [1, 1, ...number(least), ...number(640)];
          const [before, after] = [bytes.subarray(0, at), bytes.subarray(start + size)];
          return new Module(Uint8Array.from([...before, 5, section.length, ...section, ...after]));
        }
        at = start + size;
      }
    };
    let seed = 1;
    const load = () => (seed = seed * 48271 % 2147483647) % 20 + 1;
    const list = (length, make) => Array.from({ length }, make);
    const jobs = list(10, () => list(100, () => list(65, load)));
    try {
      assign(list(65, () => 60), jobs);
    } catch ({ name, limit, value, best, atMost }) {
      const totals = list(65, () => 0);
      let assigned = 0;
      best.choices.forEach((choice, job) => {
        if (choice === null) return;
        assigned += 1;
        jobs[job][choice].forEach((load, index) => { totals[index] += load; });
      });
      const right = String(totals) === String(best.totalLoads) && Math.max(...totals) <= 60
        && assigned === best.assigned && assigned >= 2 && assigned <= atMost;
      console.log(name, limit, value, right);
    }
    console.log(assign([1], [[[1]]]).assigned);`);
  assert.equal(printed, "ErgodisLimitError memory null true\n1\n");
});

test("a long list grows the memory in few steps", () => {
  // V8 collects its whole heap after a number of growths, so many small steps
  // show as many full collections: over 50 here, against about 5.
  const printed = inNode(`
    import { assign } from "ergodis";
    const jobs = Array.from({ length: 500_000 }, (_, i) => [[i % 5, 1], [1, i % 5], [2, 2]]);
    console.log("assigned", assign([1000, 1000], jobs).assigned);`, ["--trace-gc"]);
  // Every option adds at least 1 to the loads, whose total is at most 2,000, and
  // the first options [0, 1] and second options [1, 0] of 2,000 jobs reach it.
  assert.match(printed, /^assigned 2000$/m);
  const collections = printed.match(/Mark-Compact/g)?.length ?? 0;
  assert.ok(collections < 25, `${collections} full collections`);
});

test("each call that waits in the Worker gets its own answer", () => withWorker(async (solver) => {
  const jobs = Array(4).fill([[1]]);
  const plans = await Promise.all([3, 1, 2].map((capacity) => solver.assign([capacity], jobs)));
  assert.deepEqual(plans.map(({ assigned }) => assigned), [3, 1, 2]);
}));

test("a Worker that fails ends every call", () => withWorker(async (solver) => {
  const failed = {
    name: "ErgodisError", code: "solver-stopped",
    message: "[solver-stopped] the solver stopped before it answered\n  = found: blocked by the page",
  };
  const unfinished = solver.smt("(check-sat)");
  const rejected = assert.rejects(unfinished, failed);
  globalThis.Worker.latest.onerror({ preventDefault() {}, message: "blocked by the page" });
  await rejected;
  await assert.rejects(solver.smt("(check-sat)"), failed);
}));
