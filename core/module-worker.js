import init from "./pkg/ergodis_wasm.js";
import {inspectManifest, ModuleProvider} from "./module-host.js";
import {executionLoop} from "./execution-loop.js";
function errorDetail(error, operation) {
  if (error?.failure) return {kind:'provider_refusal',operation,status:error.failure.status,diagnostic:error.failure.diagnostic};
  return {kind:'host_fault',operation,message:String(error)};
}
let engineReady;
let activeLoop = false;
let wake;
function scheduleExecution(task) {
  if (!wake) {
    wake = new MessageChannel();
    wake.port1.onmessage = () => { const next = wake.tasks.shift(); if(next) pending = pending.then(next); };
    wake.tasks = [];
  }
  wake.tasks.push(task); wake.port2.postMessage(0);
}
const generation = crypto.randomUUID();
const providers = new Map();
let next = 1;
// Serialize operations across async initialization; each instance has one owner.
let pending = Promise.resolve();
self.onmessage = ({data}) => {
  pending = pending.then(async () => {
    const operationStarted = performance.now();
    try {
      let result, compilationMs;
      if (data.op === "inspect") result = inspectManifest(data.manifest);
      else if (data.op === "load") {
        engineReady ??= init();
        await engineReady; // The same canonical core artifact as other hosts.
        const provider = await ModuleProvider.load(data.manifest, data.bytes, data.capacity, data.ioLimit);
        const handle = next++; providers.set(handle, provider);
        result = {handle, generation, descriptor: provider.descriptor};
      } else {
        if (data.generation !== generation) throw Error("stale host generation");
        const provider = providers.get(data.provider);
        if (!provider) throw Error("stale provider");
        if (data.op === "close") { provider.close(); providers.delete(data.provider); result = null; }
        else if (data.op === "reserve-io") result = provider.reserveIo(data.capacity);
        else if (data.op === "clock") result = performance.timeOrigin + performance.now();
        else if (data.op === "execute-loop") {
          if (activeLoop) throw Error("Execution loop already active");
          const readout = provider.descriptor.execution_contract?.readouts.find(r => r.id === new DataView(data.input.buffer, data.input.byteOffset, data.input.byteLength).getUint32(0, true));
          const checkpointVersion = ({"execution-checkpoint.le.v1":1,"search-progress.le.v1":2})[readout?.output_format];
          if (!checkpointVersion || readout.output_stride !== 64 || readout.effect !== "advance") throw Error("Provider does not declare advancing checkpoints");
          if (!(data.input instanceof Uint8Array) || data.input.length !== 12 || !Number.isSafeInteger(data.maxBatch) || data.maxBatch < 1 || data.maxBatch > 65536 || !Number.isFinite(data.hz) || data.hz <= 0 || data.hz > 12) throw Error("Invalid execution loop request");
          const input = data.input.slice(), words = new DataView(input.buffer);
          words.setUint32(8, Math.min(256, data.maxBatch), true);
          activeLoop = true;
          executionLoop({
            hz: data.hz, schedule: scheduleExecution, startImmediately: true, checkpointVersion,
            step: () => provider.callWithDiagnostic(3, data.handle, input, 64),
            adapt: ms => words.setUint32(8, Math.max(1, Math.min(data.maxBatch, words.getUint32(8, true) * 4, Math.floor(words.getUint32(8, true) * 12 / ms))), true),
            publish: ({result, error, terminal, history}) => {
              if (terminal) activeLoop = false;
              const message = {id: data.id, progress: !terminal, completedAt: performance.timeOrigin + performance.now(), operationMs: performance.now() - operationStarted};
              if (error) { message.error = String(error); message.error_detail = errorDetail(error,3); }
              else message.result = result;
              if (history) { for (let i = 0; i < history.times.length; i++) history.times[i] += performance.timeOrigin; message.history = history; }
              self.postMessage(message, error ? [] : [result.output.buffer, ...(history ? [history.times.buffer, history.bytes.buffer] : [])]);
            }
          });
          return;
        }
        else if (data.op === "call") {
          const started = data.operation === 1 ? performance.now() : null;
          result = provider.callWithDiagnostic(data.operation, data.handle, data.input, data.capacity);
          if (started !== null) compilationMs = performance.now() - started;
        }
        else throw Error("unsupported host operation");
      }
      // ModuleProvider.call already copied the reusable WASM output region into
      // an owned snapshot. Transfer that snapshot instead of cloning it again.
      // Never transfer/detach WebAssembly.Memory itself.
      self.postMessage({id: data.id, result, compilationMs, operationMs: performance.now() - operationStarted, completedAt: performance.timeOrigin + performance.now()}, data.op === "call" ? [result.output.buffer] : []);
    } catch (error) { self.postMessage({id: data.id, error: String(error), error_detail: errorDetail(error,data.operation)}); }
  });
};
