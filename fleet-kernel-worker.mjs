// One single-threaded owner for a plain, data-reduction or emitted-kernel arm.
import {instantiateKernel} from './fused-kernel-host.mjs';
import {admitFleetKnowledge, hashBytes, replayFleetWitness} from './fleet-kernel-plan.mjs';

const encoder = new TextEncoder(), decoder = new TextDecoder();
const words = values => {
  const bytes = new Uint8Array(values.length * 4), view = new DataView(bytes.buffer);
  values.forEach((value, i) => view.setUint32(i * 4, value, true));
  return bytes;
};
const pair = (a, b) => { const bytes = new Uint8Array(a.length + b.length); bytes.set(a); bytes.set(b, a.length); return bytes; };

export async function prepareFleetArm(request) {
  const {ModuleProvider} = await import(request.providerHost ?? '/ergodis/core/module-host.js');
  const began = performance.now();
  const provider = await ModuleProvider.load(request.manifest, request.payload, 16 << 20);
  const loadMs = performance.now() - began;
  const call = (operation, handle, input, capacity = 16 << 20) => {
    const result = provider.call(operation, handle, input, capacity);
    if (result.status) throw Error(`Fleet provider operation ${operation} refused with status ${result.status}`);
    return result.output;
  };
  const handle = bytes => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getBigUint64(0, true);
  function open(model) {
    const plan = handle(call(1, 0n, encoder.encode(JSON.stringify(model)), 8));
    try { return {plan, workspace: handle(call(2, plan, words([256]), 8))}; }
    catch (error) { call(4, plan, new Uint8Array(), 0); throw error; }
  }
  function close(run) {
    call(4, run.workspace, new Uint8Array(), 0);
    call(4, run.plan, new Uint8Array(), 0);
  }
  const source = open(request.model);
  const setupMs = performance.now() - began;
  let kernel = null, knowledge = null, compilation = null, preparation = null, activeResources = null;
  async function prepare() {
    if (preparation) return preparation;
    const start = performance.now();
    if (request.arm !== 'plain') knowledge = admitFleetKnowledge(request.model, request.target, request.spec, request.priorKnowledge);
    const families = knowledge?.families ?? request.model.families;
    activeResources = request.model.capacities.map((_, r) => {
      const first = families[0]?.[0]?.[r];
      if (first > 0 && families.every(f => f.every(o => o[r] === first))) return null;
      return families.reduce((sum, f) => sum + Math.max(0, ...f.map(o => o[r])), 0);
    });
    const admitted = performance.now();
    if (request.arm === 'kernel') {
      const input = pair(words([34]), encoder.encode(JSON.stringify({maxima: request.maxima, target: request.target, spec_sha256: request.spec, bounds: knowledge.bounds, structure: knowledge.structure})));
      const emitted = JSON.parse(decoder.decode(call(3, source.workspace, input)));
      const emissionEnd = performance.now();
      if (emitted.schema !== 'fleet-compiled-kernel.v1' || emitted.manifest.refused.length) throw Error('Native and controller admissions do not agree');
      const bytes = Uint8Array.from(emitted.wasm);
      if (hashBytes(bytes) !== emitted.manifest.kernel_sha256) throw Error('Emitted kernel digest mismatch');
      const expected = [...knowledge.bounds.map(r => r.sha256), ...(knowledge.structure ? [knowledge.structure.sha256] : [])].sort();
      const actual = emitted.manifest.reductions.map(r => r.certificate.receipt_sha256).sort();
      if (JSON.stringify(expected) !== JSON.stringify(actual)) throw Error('Learned arms do not use the same reduction subset');
      kernel = await instantiateKernel(bytes, emitted.manifest);
      compilation = {...emitted.manifest, omitted_reductions: knowledge.omitted, receipt_bodies: [...knowledge.bounds, ...(knowledge.structure ? [knowledge.structure] : [])]};
      preparation = {admission_ms: admitted - start, emission_ms: emissionEnd - admitted, ...kernel.timings, setup_ms: performance.now() - start};
    } else preparation = {admission_ms: admitted - start, emission_ms: 0, compile_ms: 0, instantiate_ms: 0, setup_ms: admitted - start};
    return preparation;
  }
  function query(capacities, target = request.target) {
    if (!preparation) throw Error('Fleet arm has not admitted its inputs');
    if (kernel) return kernel.run(capacities, target);
    const start = performance.now();
    let upper = request.model.families.length, selected = null;
    if (knowledge) for (const rule of knowledge.rules) {
      const next = rule.upper(capacities);
      if (next < upper) { upper = next; selected = rule; }
    }
    const boundMs = performance.now() - start;
    if (upper < target) return {status: 'excluded', upper, trials: '0', witness: [], timing: {bound_ms: boundMs, prepare_ms: 0, execution_ms: 0, extraction_ms: 0}};
    const cells = capacities.reduce((product, capacity, r) => activeResources[r] !== null && activeResources[r] > capacity ? product * BigInt(capacity + 1) : product, 1n);
    if (cells * BigInt(request.model.families.length + 1) > 16000000n) return {status: 'workspace-budget'};
    const began = performance.now();
    const families = knowledge?.families ?? request.model.families;
    const run = open({...request.model, families, capacities});
    const prepared = performance.now();
    try {
      const execute = bytes => JSON.parse(decoder.decode(call(3, run.workspace, bytes)));
      let state = execute(words([20, 1, target]));
      if (state.state === 'yielded' && selected) state = execute(pair(words([22, 1, 1]), encoder.encode(JSON.stringify(selected.proposal))));
      while (state.state === 'yielded') state = execute(words([21, 1, 0x7fffffff]));
      const executed = performance.now();
      if (state.state !== 'complete' || state.representation !== 'exact-load') throw Error(`Fleet data arm did not complete the declared general search: ${JSON.stringify(state)}`);
      const witness = state.result.assignment.map(({demand, loads}) => {
        const option = families[demand].findIndex(candidate => candidate.every((x, r) => x === loads[r]));
        if (option < 0) throw Error('Provider witness does not belong to its source');
        return [demand, knowledge?.lift[demand][option] ?? option];
      });
      return {status: 'complete', scheduled: state.result.scheduled, upper: state.upper, trials: state.work_units, witness,
        timing: {bound_ms: boundMs, prepare_ms: prepared - began, execution_ms: executed - prepared, extraction_ms: performance.now() - executed}};
    } finally { close(run); }
  }
  async function run(queries, {progress = () => {}, signal} = {}) {
    const start = performance.now();
    await prepare();
    const answers = [], checks = {witness_ms: 0};
    for (let i = 0; i < queries.length; i++) {
      if (signal?.aborted) throw new DOMException('Fleet race stopped', 'AbortError');
      const queryStart = performance.now();
      const answer = query(queries[i]);
      answer.query_ms = performance.now() - queryStart;
      if (!['complete', 'excluded', 'workspace-budget'].includes(answer.status)) throw Error(`Fleet query did not complete: ${answer.status}`);
      const check = performance.now();
      replayFleetWitness(request.model, queries[i], answer);
      checks.witness_ms += performance.now() - check;
      answers.push(answer);
      progress({arm: request.arm, completed: answers.length, total: queries.length, elapsed_ms: performance.now() - start, preparation, compilation});
    }
    return {arm: request.arm, answers, preparation, compilation, checks, elapsed_ms: performance.now() - start, load_ms: loadMs, initial_setup_ms: setupMs};
  }
  return {prepare, query, run, get compilation() { return compilation; }, close() { close(source); provider.close(); }};
}

if (typeof self !== 'undefined' && typeof document === 'undefined') {
  let owner;
  self.onmessage = async ({data}) => {
    try {
      if (data.op === 'prepare') { owner = await prepareFleetArm(data); self.postMessage({type: 'ready', arm: data.arm}); }
      else if (data.op === 'run') {
        const result = await owner.run(data.queries, {progress: value => self.postMessage({type: 'progress', ...value})});
        self.postMessage({type: 'done', result});
      } else throw Error('Unknown fleet worker operation');
    } catch (error) { self.postMessage({type: 'error', error: error.message}); }
  };
}
