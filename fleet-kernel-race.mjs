import {fleetDomain} from './fleet-kernel-plan.mjs';

export async function runCompiledFleetRace(input, {target, steps = 17, priorKnowledge, structural = false, signal, onProgress = () => {}, onPreparation = () => {}} = {}) {
  if (signal?.aborted) throw new DOMException('Fleet race stopped', 'AbortError');
  const domain = fleetDomain(input, target, steps);
  onPreparation('Loading the fleet provider…');
  const manifestResponse = await fetch('/ergodis/modules/scheduling/manifest.json', {signal});
  if (!manifestResponse.ok) throw Error('Scheduling provider manifest is unavailable');
  const manifest = await manifestResponse.json();
  const payloadResponse = await fetch('/ergodis/modules/scheduling/' + manifest.artifact, {signal});
  if (!payloadResponse.ok) throw Error('Scheduling provider is unavailable');
  const payload = await payloadResponse.arrayBuffer();
  const order = domain.queries.map((_, i) => i);
  if (structural) order.sort((i, j) => domain.queries[i].reduce((n, x, r) => n + Math.abs(x - input.capacities[r]), 0) - domain.queries[j].reduce((n, x, r) => n + Math.abs(x - input.capacities[r]), 0) || i - j);
  const queries = order.map(i => domain.queries[i]);
  const workers = [], results = {}, progress = {};
  let fail;
  const failure = new Promise((_, reject) => { fail = reject; });
  const abort = () => { for (const worker of workers) worker.terminate(); fail(new DOMException('Fleet race stopped', 'AbortError')); };
  signal?.addEventListener('abort', abort, {once: true});
  try {
    const owners = ['plain', 'data', 'kernel'].map(arm => {
      const worker = new Worker(new URL('./fleet-kernel-worker.mjs', import.meta.url), {type: 'module'});
      workers.push(worker);
      let ready, finish;
      const prepared = new Promise(resolve => { ready = resolve; });
      const completed = new Promise(resolve => { finish = resolve; });
      worker.onerror = event => fail(Error(event.message || 'Fleet worker failed'));
      worker.onmessageerror = () => fail(Error('Unreadable fleet worker response'));
      worker.onmessage = ({data}) => {
        if (data.type === 'error') fail(Error(data.error));
        else if (data.type === 'ready') ready();
        else if (data.type === 'progress') { progress[arm] = data; onProgress({progress: {...progress}, results: {...results}}); }
        else if (data.type === 'done') { results[arm] = data.result; finish(data.result); onProgress({progress: {...progress}, results: {...results}}); }
        else fail(Error('Unknown fleet worker response'));
      };
      worker.postMessage({op: 'prepare', arm, model: domain.model, target, maxima: domain.maxima, spec: domain.spec, manifest, payload, priorKnowledge});
      return {worker, prepared, completed};
    });
    await Promise.race([Promise.all(owners.map(owner => owner.prepared)), failure]);
    onPreparation('Running three single-threaded searches…');
    for (const owner of owners) owner.worker.postMessage({op: 'run', queries});
    await Promise.race([Promise.all(owners.map(owner => owner.completed)), failure]);
    for (let i = 0; i < queries.length; i++) {
      const plain = results.plain.answers[i], data = results.data.answers[i], kernel = results.kernel.answers[i];
      if (!['complete', 'workspace-budget'].includes(plain.status)) throw Error('Unexpected plain reference status');
      for (const answer of [data, kernel]) {
        if (plain.status === 'workspace-budget' || answer.status === 'workspace-budget') continue;
        if (answer.status === 'excluded' ? plain.scheduled >= target : answer.scheduled !== plain.scheduled) throw Error('Fleet arms disagree with the plain reference');
      }
      if (data.status !== kernel.status || String(data.trials ?? 0) !== String(kernel.trials ?? 0) || (data.status === 'complete' && data.scheduled !== kernel.scheduled)) throw Error('Compiled and data reductions disagree on work or answer');
      if (data.status === 'complete') {
        const loads = answer => answer.witness.map(([family, option]) => [family, domain.model.families[family][option]]);
        if (JSON.stringify(loads(data)) !== JSON.stringify(loads(kernel))) throw Error('Compiled and data witnesses differ');
      }
    }
    const refusals = Object.fromEntries(Object.entries(results).map(([arm, result]) => [arm, result.answers.filter(a => a.status === 'workspace-budget').length]));
    return {refusals, kind: 'compiled-fleet-race', complete: true, spec_sha256: domain.spec, target, model: domain.model, grid: domain.grid,
      query_count: queries.length, query_order: order, policy: {initialRepresentation: 'general', queryDomain: 'off', discovery: 'off', workers: 3, threads_per_arm: 1, answer_reuse: false},
      timing_scope: 'ready-worker; receipt rechecking, kernel emission/compilation and all query work included; provider loading reported separately', results};
  } finally {
    signal?.removeEventListener('abort', abort);
    for (const worker of workers) worker.terminate();
  }
}

export async function showCompiledFleetRace(root, input, options) {
  const label = {plain: 'Plain search', data: 'Learned reductions as data', kernel: 'Compiled reductions'};
  root.replaceChildren();
  const title = document.createElement('h3'); title.textContent = 'The same fleet, three ways';
  const policy = document.createElement('p'); policy.textContent = 'Per-query general search · one thread per arm · discovery off · identical learned reductions in the two learned arms. This differs from the default shared capacity surface.';
  const rows = document.createElement('div'); rows.style.cssText = 'display:grid;grid-template-columns:repeat(auto-fit,minmax(190px,1fr));gap:16px';
  const cells = Object.fromEntries(Object.keys(label).map(arm => {
    const row = document.createElement('div'), name = document.createElement('strong'), time = document.createElement('p'), detail = document.createElement('p');
    name.textContent = label[arm]; time.textContent = 'Preparing…'; row.append(name, time, detail); rows.append(row);
    return [arm, {time, detail}];
  }));
  const status = document.createElement('p');
  const evidence = document.createElement('details'), summary = document.createElement('summary'), body = document.createElement('pre');
  summary.textContent = 'Kernel evidence and compilation costs'; evidence.append(summary, body); evidence.hidden = true;
  root.append(title, policy, rows, status, evidence);
  try {
    const raw = await runCompiledFleetRace(input, {...options, onPreparation: text => { status.textContent = text; options.onPreparation?.(text); }, onProgress: update => {
      for (const [arm, value] of Object.entries(update.progress)) {
        cells[arm].time.textContent = `${value.elapsed_ms.toFixed(1)} ms`;
        cells[arm].detail.textContent = `${value.completed} / ${value.total} queries`;
        if (arm === 'kernel' && value.preparation) cells[arm].detail.textContent += ` · compilation ${(value.preparation.emission_ms + value.preparation.compile_ms + value.preparation.instantiate_ms).toFixed(1)} ms`;
      }
      options.onProgress?.(update);
    }});
    for (const [arm, value] of Object.entries(raw.results)) cells[arm].time.textContent = `${value.elapsed_ms.toFixed(1)} ms · finished · ${raw.refusals[arm]} refused`;
    status.textContent = `Both learned arms match answers, search work and source-replayed schedules. All available plain answers agree. Workspace refusals: plain ${raw.refusals.plain}, data ${raw.refusals.data}, compiled ${raw.refusals.kernel}; refused queries have no answer. These concurrent times are one demonstration, not a repeated benchmark.`;
    body.textContent = JSON.stringify({costs: raw.results.kernel.preparation, manifest: raw.results.kernel.compilation}, null, 2); evidence.hidden = false;
    root.compiledFleetResult = raw;
    return raw;
  } catch (error) { status.textContent = error.name === 'AbortError' ? 'Stopped' : error.message; throw error; }
}
