// The build also embeds this file's text in the Worker's script, so it has no
// imports and one export.

/** Memory an idle instance may keep; WebAssembly memory never shrinks. */
const KEPT_BYTES = 64 << 20;

/** Return a function that passes one JSON request to the base64 module. */
export function createEngine(base64) {
  let module, solver;
  return (request) => {
    module ??= new WebAssembly.Module(Uint8Array.from(atob(base64), (c) => c.charCodeAt(0)));
    try {
      solver ??= new WebAssembly.Instance(module).exports;
      const { memory, reserve, solve, reply } = solver;
      const input = new TextEncoder().encode(request);
      const address = reserve(input.length) >>> 0;
      new Uint8Array(memory.buffer, address, input.length).set(input);
      const length = solve() >>> 0;
      const text = new TextDecoder().decode(new Uint8Array(memory.buffer, reply() >>> 0, length));
      if (memory.buffer.byteLength > KEPT_BYTES) solver = undefined;
      return text;
    } catch (error) {
      // An instance that stopped part way cannot answer again.
      solver = undefined;
      return JSON.stringify({ error: { kind: "fault", omitted: 0, value: null, output: "", diagnostics: [{
        code: "solver-stopped", message: "the solver stopped before it answered", place: null,
        label: null, found: error.message, expected: null, related: [],
        help: { text: "did the system run out of memory?", certain: false, replacement: null },
      }] } });
    }
  };
}
