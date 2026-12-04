// Share immutable compiled code, never an instance, memory, or solver state.
// Disposable workers still release their own heaps after every offline action.
let pending;
export async function prepareOfflineModule() {
  const deadline = performance.now() + 30000;
  const module = await compiledCoreModule();
  const remainingMs = deadline - performance.now();
  if (remainingMs <= 0) throw Error('Offline action timed out during engine loading');
  return { module, remainingMs };
}
export function compiledCoreModule() {
  if (pending) return pending;
  const controller = new AbortController();
  let timer;
  const load = async () => {
    const response = await fetch(new URL('./pkg/ergodis_wasm_bg.wasm', import.meta.url), { signal: controller.signal });
    if (!response.ok) throw Error(`Engine download failed (${response.status})`);
    if (response.headers.get('content-type')?.split(';')[0].trim() === 'application/wasm' && WebAssembly.compileStreaming) {
      return WebAssembly.compileStreaming(response);
    }
    return WebAssembly.compile(await response.arrayBuffer());
  };
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(() => { controller.abort(); reject(Error('Engine loading timed out')); }, 30000);
  });
  const attempt = Promise.race([load(), timeout]).finally(() => clearTimeout(timer));
  pending = attempt;
  attempt.catch(() => { if (pending === attempt) pending = undefined; });
  return attempt;
}
