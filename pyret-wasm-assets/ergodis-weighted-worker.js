// Module Worker for verified min-plus weighted shortest-blame queries via ergodis_wasm.
import init, {
  weightedRouteSource,
  evaluateWeightedJson,
  verifyWeightedRoute,
} from '/ergodis/core/pkg/ergodis_wasm.js';

let ready = null;
const encoder = new TextEncoder();

async function ensureReady() {
  if (!ready) {
    const t0 = performance.now();
    ready = init().then(() => ({ loadMs: performance.now() - t0 }));
  }
  return ready;
}

self.onmessage = async ({ data }) => {
  const { id, op, request } = data;
  try {
    if (op === 'shortest-blame') {
      const firstLoad = !ready;
      const { loadMs } = await ensureReady();
      const { domain, weightedEdges, seeds, maxRows = 4096, maxWork = 1_000_000 } = request;

      const linksText = weightedEdges.map(([u, v, w]) => `${u}\t${v}\t${w}`).join('\n') + '\n';
      const sourcesText = seeds.map(s => `${s}`).join('\n') + '\n';

      const t0 = performance.now();
      const source = weightedRouteSource(domain, encoder.encode(linksText), encoder.encode(sourcesText));
      const produced = JSON.parse(evaluateWeightedJson(source, maxRows, maxWork));
      const evaluateMs = performance.now() - t0;

      const t1 = performance.now();
      const resultBytes = Uint8Array.from(produced.result);
      const envelopeBytes = Uint8Array.from(produced.envelope);
      const costs = verifyWeightedRoute(source, resultBytes, envelopeBytes);
      const verifyMs = performance.now() - t1;

      self.postMessage({
        id,
        result: {
          costs: Array.from(costs, c => (c === 0xffffffff ? null : c)),
          verified: true,
          firstLoad,
          loadMs: firstLoad ? loadMs : 0,
          evaluateMs,
          verifyMs,
          sourceBytes: source.byteLength,
          resultBytes: resultBytes.byteLength,
        },
      });
      return;
    }
    throw new Error(`Unknown worker op: ${op}`);
  } catch (error) {
    self.postMessage({ id, error: error instanceof Error ? error.message : String(error) });
  }
};
