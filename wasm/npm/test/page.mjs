// Bundled into a page. Sets `results` to a promise of what differs from the cases.
import * as ergodis from "ergodis";
import { ErgodisWorker } from "ergodis/worker";
import { differences } from "./cases.mjs";

/** Terminate a solve that has far more work than the test waits for. */
async function terminated() {
  const solver = new ErgodisWorker();
  let ticks = 0;
  const timer = setInterval(() => { ticks += 1; }, 10);
  const holes = 11;
  let script = "(set-logic QF_UFLIA)";
  for (let pigeon = 0; pigeon <= holes; pigeon++) {
    script += `(declare-const p${pigeon} Int)(assert (and (>= p${pigeon} 0) (< p${pigeon} ${holes})))`;
    for (let other = 0; other < pigeon; other++) script += `(assert (not (= p${pigeon} p${other})))`;
  }
  const solve = solver.smt(`${script}(check-sat)`).then(() => "finished", (error) => error.code);
  await new Promise((resolve) => setTimeout(resolve, 500));
  solver.terminate();
  clearInterval(timer);
  const after = await solver.smt("(check-sat)").catch((error) => error.code);
  return { solve: await solve, after, responsive: ticks > 10 };
}

async function run() {
  const worker = new ErgodisWorker();
  const direct = await differences(ergodis);
  const inWorker = await differences(worker);
  // Requests sent together must each get their own reply.
  const together = await Promise.all([1, 2, 3].map((n) =>
    worker.assign([n], Array(4).fill([[1]])).then((p) => p.assigned)));
  worker.terminate();
  return { direct, inWorker, together, terminated: await terminated() };
}

globalThis.results = run();
