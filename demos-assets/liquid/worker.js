// Module Web Worker for QF_UFLIA refinement-type checking, CDCL(T) SMT-LIB2
// execution, and independent solver-free verification.
import init, { checkUfidlJson, verifyUfidlJson, runSmtLib } from '/ergodis/core/pkg/ergodis_wasm.js';

let ready = null;

async function ensureReady() {
  if (!ready) {
    const t0 = performance.now();
    ready = init().then(() => ({ loadMs: performance.now() - t0 }));
  }
  return ready;
}

self.onmessage = async ({ data }) => {
  const { id, kind, vcJson, script } = data;
  try {
    const firstLoad = !ready;
    const { loadMs } = await ensureReady();

    if (kind === 'smt') {
      const t0 = performance.now();
      const output = runSmtLib(script);
      const solveMs = performance.now() - t0;
      self.postMessage({
        id,
        result: {
          output,
          firstLoad,
          loadMs: firstLoad ? loadMs : 0,
          solveMs,
        },
      });
      return;
    }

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
