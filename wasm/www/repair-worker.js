import init, { CompositionDenseRequest } from './pkg/ergodis_wasm.js';

const ready = init();
self.onmessage = async ({ data }) => {
  let request;
  try {
    await ready;
    request = new CompositionDenseRequest(data.input);
    const started = performance.now();
    const dense = request.solveDense();
    const solve_ms = performance.now() - started;
    const result = JSON.parse(request.resultJson(dense));
    self.postMessage({ id: data.id, result, dense, solve_ms, clock_scope: 'dense certificate output' }, [dense.buffer]);
  } catch (error) { self.postMessage({ id: data.id, error: String(error) }); }
  finally { request?.free(); }
};
