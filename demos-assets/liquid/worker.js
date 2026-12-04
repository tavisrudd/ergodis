// Module Web Worker for QF_UFIDL refinement-type checking and independent verification.
import init, { checkUfidlJson, verifyUfidlJson } from '/ergodis/core/pkg/ergodis_wasm.js';

let ready = null;

async function ensureReady() {
  if (!ready) {
    const t0 = performance.now();
    ready = init().then(() => ({ loadMs: performance.now() - t0 }));
  }
  return ready;
}

self.onmessage = async ({ data }) => {
  const { id, vcJson } = data;
  try {
    const firstLoad = !ready;
    const { loadMs } = await ensureReady();

    const t0 = performance.now();
    const resultJson = checkUfidlJson(vcJson);
    const solveMs = performance.now() - t0;

    const result = JSON.parse(resultJson);
    let verified = false;
    let verifyMs = 0;
    let verifyError = null;

    if (result.status === 'valid' || result.status === 'invalid') {
      const t1 = performance.now();
      try {
        const v = JSON.parse(verifyUfidlJson(vcJson, resultJson));
        verified = Boolean(v.verified);
      } catch (err) {
        verifyError = String(err);
      }
      verifyMs = performance.now() - t1;
    }

    self.postMessage({
      id,
      result: {
        check: result,
        verified,
        verifyError,
        firstLoad,
        loadMs: firstLoad ? loadMs : 0,
        solveMs,
        verifyMs,
      },
    });
  } catch (err) {
    self.postMessage({ id, error: err instanceof Error ? err.message : String(err) });
  }
};
