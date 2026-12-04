import init, { executeReductionJson, solveCompositionJson } from "./pkg/ergodis_wasm.js";

await init();
self.postMessage({ type: "ready" });

self.addEventListener("message", ({ data }) => {
  try {
    const result = data.operation === "reduction"
      ? executeReductionJson(data.input)
      : solveCompositionJson(data.input);
    self.postMessage({ type: "result", id: data.id, result });
  } catch (error) {
    self.postMessage({ type: "error", id: data.id, error: String(error) });
  }
});
