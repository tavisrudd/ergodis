import { help, problem } from "./errors.js";
import * as operations from "./operations.js";
import module from "./module.js";
import script from "./worker-script.js";

export {
  ErgodisError, ErgodisInputError, ErgodisLimitError, ErgodisTypeError, ErgodisUnsupportedError,
} from "./errors.js";

/**
 * The solver in a Web Worker, or in a worker thread in Node: the same
 * functions, each returning a promise.
 */
export class ErgodisWorker {
  #worker;
  #waiting = [];
  #stopped;

  constructor() {
    // The Worker answers in order, so the oldest request owns each reply.
    const reply = (data) => {
      this.#waiting.shift()?.resolve(data);
      if (this.#waiting.length === 0) this.#worker.busy(false);
    };
    const fail = (found) => this.#stop("solver-stopped", "the solver stopped before it answered", { found });
    // Node is looked up at run time, so that bundles for a browser do not include it.
    const threads = globalThis.process?.getBuiltinModule?.("node:worker_threads");
    const starts = [];
    if (typeof Worker !== "undefined") starts.push(() => inBrowser(reply, fail));
    if (threads) starts.push(() => inNode(threads, reply, fail));
    let refused;
    for (const start of starts) {
      try {
        this.#worker = start();
        break;
      } catch (error) {
        refused = error;
      }
    }
    if (!this.#worker) {
      const message = refused ? "ErgodisWorker could not start a Worker"
        : globalThis.process?.versions?.node ? "ErgodisWorker needs Node 20.16 or 22.3 or later"
        : "ErgodisWorker needs a browser or Node";
      throw problem("unsupported", "no-worker", message, {
        ...(refused && { found: String(refused.message ?? refused) }),
        ...help('import the functions from "ergodis" instead'),
      });
    }
    this.#worker.post(module);
  }

  assign(...input) { return this.#run(operations.assign, input); }
  select(...input) { return this.#run(operations.select, input); }
  smt(...input) { return this.#run(operations.smt, input); }
  reachable(...input) { return this.#run(operations.reachable, input); }
  leastCosts(...input) { return this.#run(operations.leastCosts, input); }

  /** Stop the Worker at once; unfinished calls reject with `ErgodisError`. */
  terminate() { this.#stop("terminated", "the solver was stopped by terminate() before it answered"); }

  async #run(operation, input) {
    if (this.#stopped) throw this.#stopped();
    const { request, read } = operation(...input);
    const reply = await new Promise((resolve, reject) => {
      this.#waiting.push({ resolve, reject });
      this.#worker.busy(true);
      this.#worker.post(request);
    });
    return read(reply);
  }

  #stop(code, message, details) {
    this.#stopped ??= () => problem("fault", code, message, details);
    this.#worker.terminate();
    for (const { reject } of this.#waiting.splice(0)) reject(this.#stopped());
  }
}

/** A Web Worker that runs the packed script from a blob URL. */
function inBrowser(reply, fail) {
  const url = URL.createObjectURL(new Blob([script], { type: "text/javascript" }));
  let worker;
  try {
    worker = new Worker(url);
  } catch (error) {
    URL.revokeObjectURL(url);
    throw error;
  }
  worker.onmessage = ({ data }) => {
    URL.revokeObjectURL(url);
    reply(data);
  };
  worker.onerror = (event) => {
    event.preventDefault();
    URL.revokeObjectURL(url);
    fail(event.message || "the browser could not start the Worker");
  };
  // Where a Worker can be unreferenced, as in Bun, an idle one leaves the process free to exit.
  worker.unref?.();
  return {
    post: (data) => worker.postMessage(data),
    busy: (waiting) => (waiting ? worker.ref?.() : worker.unref?.()),
    terminate: () => worker.terminate(),
  };
}

/**
 * A Node worker thread that runs the packed script, which reads `onmessage`
 * events and calls `postMessage` as in a Web Worker. The thread keeps the
 * process alive only while a call waits for its answer.
 */
function inNode(threads, reply, fail) {
  const source = `const { parentPort } = process.getBuiltinModule("node:worker_threads");
const onmessage = ((postMessage) => { let onmessage; ${script}; return onmessage; })(
  (data) => parentPort.postMessage(data));
parentPort.on("message", (data) => onmessage({ data }));`;
  const worker = new threads.Worker(source, { eval: true });
  worker.on("message", reply);
  worker.on("error", (error) => fail(error.message));
  worker.on("exit", (code) => fail(`the worker thread exited with code ${code}`));
  worker.unref();
  return {
    post: (data) => worker.postMessage(data),
    busy: (waiting) => (waiting ? worker.ref() : worker.unref()),
    terminate: () => { worker.terminate(); },
  };
}
