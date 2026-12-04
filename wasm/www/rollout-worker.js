// Plans a rollout for every budget with the precedence schedule surface:
// one search, reported in steps, then one lookup per budget. Above the
// search's task limit the kernel answers from bounds alone.
import init, { PrecedenceSurfaceKernel } from './pkg/ergodis_wasm.js';

const ready = init();
const STEP = 256, REPORT_MS = 80;

self.onmessage = async ({ data }) => {
  let kernel;
  try {
    const module = await ready;
    const started = performance.now();
    kernel = new PrecedenceSurfaceKernel(data.input);
    const searching = performance.now();
    let reported = searching, refused = null;
    try {
      while (!kernel.advance(STEP)) {
        const now = performance.now();
        if (now - reported > REPORT_MS) { reported = now; self.postMessage({ progress: JSON.parse(kernel.countersJson()) }); }
      }
    } catch (error) { refused = String(error.message ?? error); }
    const searched = performance.now();
    const counters = JSON.parse(kernel.countersJson());
    // Past the state capacity each budget keeps its list schedule and lower bound.
    const answers = data.capacities.map(capacity => JSON.parse(kernel.queryJson(Uint16Array.from(capacity))));
    const looked = performance.now();
    self.postMessage({ result: { refused, counters, answers, wasmHeapBytes: module.memory.buffer.byteLength, setupMs: searching - started, searchMs: searched - searching, prepareMs: searched - started, lookupMs: looked - searched } });
  } catch (error) {
    self.postMessage({ error: String(error.message ?? error) });
  } finally { kernel?.free(); }
};
