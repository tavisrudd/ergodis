// How it is solved: the index of four families, then the selected family's
// story, layer stepper and, on the layer that runs it, the compiled kernel.
// Routing is #family/step (1-based), the same form as the walkthrough's.
import {loadFamilies, FAMILIES, esc, storyHtml, stepNav, layerPanel, ensureStyles} from '/ergodis/demos-assets/kit/how.js';
import {highlight} from '/ergodis/core/highlight.js';

const $ = id => document.getElementById(id);
const fmt = n => typeof n === 'number' ? n.toLocaleString('en-US') : String(n);
let families = [], family, step = 0, engineer = true, engTab = 'fields', repairSource = 'repair-30';

// ---------------------------------------------------------------- routing

function fromHash() {
  const [id, num] = decodeURIComponent(location.hash.slice(1)).split('/');
  family = families.find(f => f.id === id) ?? families[0];
  const n = Math.trunc(Number(num));
  step = Math.max(0, Math.min(family.layers.length - 1, Number.isFinite(n) && n > 0 ? n - 1 : 0));
  return Boolean(families.find(f => f.id === id));
}
const writeHash = () => history.replaceState(null, '', `#${family.id}/${step + 1}`);

// ---------------------------------------------------------------- index

function renderCards() {
  $('cards').innerHTML = families.map(f => `<article class="hw-card" data-family="${esc(f.id)}">
      <h3><a href="#${esc(f.id)}/1">${esc(f.meta.label)}</a></h3>
      <p>${esc(f.story.title)}</p>
    </article>`).join('');
}

// ---------------------------------------------------------------- family

function render() {
  for (const card of document.querySelectorAll('.hw-card')) card.toggleAttribute('data-selected', card.dataset.family === family.id);
  $('family-q').textContent = family.question;
  $('family-result').textContent = family.result;
  $('family-referent').textContent = family.meta.referent;
  $('family-demos').innerHTML = `Try larger inputs in ${family.meta.demos.map(([href, title]) => `<a href="${href}">${esc(title)}</a>`).join(' and ')}.`;
  $('family-story').innerHTML = storyHtml(family, 'h3', {bare: true});
  renderLayer();
}

function renderLayer() {
  const k = family.meta.kernelStep;
  $('stepper').innerHTML = stepNav(family, step).replace(`data-how-step="${k}"`, `data-how-step="${k}" data-kernel`) + layerPanel(family, step);
  renderHood();
  if (engineer) renderEngineer();
}

function renderHood() {
  const k = family.meta.kernelStep, kernelLink = `<a href="#${family.id}/${k + 1}">layer ${k + 1}, ${esc(family.layers[k].title.toLowerCase())}</a>`;
  if (step < k) $('hood').innerHTML = `<p>This layer runs once, before any question. The compiled kernel runs at ${kernelLink}.</p>`;
  else if (step > k) $('hood').innerHTML = `<p>This layer runs after the answer, to state it in the terms of the original problem. The compiled kernel runs at ${kernelLink}.</p>`;
  else renderComputation();
}

// ---------------------------------------------------------------- kernels

const PLAIN_CHECKS = {
  composition: 'Your browser compiles this layer and compares all 16 possible answers with the recorded tables.',
  repair: 'Your browser compares every answer and refusal with the recorded result from Rust.',
  css: 'Your browser compares the search at each size with the result from Rust, and tests each error it finds on the original code.',
  rules: 'Your browser compares the status of every package with a separate search of the dependencies, and with the result from Rust.',
};

let artifactsPromise;
const artifacts = () => (artifactsPromise ??= fetch('/ergodis/walkthrough-assets/kernel-artifacts.json').then(r => { if (!r.ok) throw Error(`HTTP ${r.status}`); return r.json(); }).then(d => d.models).catch(e => { artifactsPromise = null; throw e; }));
const checks = new Map();
function verify(name) {
  if (!checks.has(name)) checks.set(name, (async () => {
    const models = await artifacts(), model = models[name];
    if (!model) throw Error('kernel missing from the recorded artifacts');
    const {prepareKernel, checkKernel} = await import('/ergodis/walkthrough-assets/kernel-runtime.js');
    return {model, detail: checkKernel(await prepareKernel(model))};
  })().catch(e => { checks.delete(name); throw e; }));
  return checks.get(name);
}

// The tower kernel is compiled in the browser from the recorded tower tables.
const binaryLabel = label => label.flatMap(v => [v & 1, (v >> 1) & 1]);
const labelKey = label => label[0] | (label[1] << 2);
const childLabels = encoded => [0, 1].map(block => { const b = Array.from({length: 4}, (_, bit) => (encoded >> (block * 4 + 3 - bit)) & 1); return [b[0] + 2 * b[1], b[2] + 2 * b[3]]; });
let towerPromise, towerProgress = '';
function compileTower() {
  towerPromise ??= (async () => {
    const f = families.find(x => x.id === 'composition'), field = (s, n) => f.stages[s].fields.find(([k]) => k === n)?.[1];
    const source = field(0, 'source input'), levels = field(2, 'levels');
    if (source?.field?.degree !== 2 || source.levels?.length !== 2 || !levels) throw Error('unexpected tower shape');
    const child = levels[0], root = levels[1], lower = t => ({rows: 4, cols: 1, entries: t.entries.map(e => ({label: binaryLabel(e.label), cost: e.cost}))});
    const identity = {rows: 4, cols: 4, data: Array.from({length: 16}, (_, i) => Number(Math.floor(i / 4) === i % 4))};
    const input = {schema: 'labelled-composition.v1', field: {kind: 'prime', order: 2}, inner: lower(child.ordinary), target_inner: lower(child.target), target_block: 0, outer_blocks: [identity, identity]};
    const {compileComposition} = await import('/ergodis/shortcut-alt-assets/compiler-client.js');
    const {emitted} = await compileComposition(input, {onProgress: p => { towerProgress = p; const s = document.querySelector('[data-tower-status]'); if (s) s.textContent = p; }});
    if (root.target.entries.length !== 16 || emitted.costs.length !== 16 || emitted.plans.length !== 16) throw Error('unexpected kernel shape');
    const api = (await WebAssembly.instantiate(new Uint8Array(emitted.wasm))).instance.exports;
    const cost = (t, l) => t.entries.find(e => JSON.stringify(e.label) === JSON.stringify(l))?.cost;
    for (const e of root.target.entries) {
      const key = labelKey(e.label), c = api.cost(key) >>> 0, plan = api.plan(key) >>> 0, [a, b] = childLabels(plan);
      if (c !== e.cost || c !== emitted.costs[key] || plan !== emitted.plans[key] || a.some((v, i) => (v ^ b[i]) !== e.label[i]) || cost(child.target, a) + cost(child.ordinary, b) !== c) throw Error('a compiled answer disagreed with the recorded tables');
    }
    const label = source.final_label?.data ?? source.final_label ?? [0, 0];
    return {emitted, api, label, detail: 'All 16 root-label costs and child choices agree with the recorded child tables.'};
  })().catch(e => { towerPromise = null; throw e; });
  return towerPromise;
}

const flowHtml = items => `<div class="hw-flow">${items.map(([k, v]) => `<div><span>${esc(k)}</span><strong>${esc(v)}</strong></div>`).join('')}</div>`;
const statusHtml = (text, state) => `<p class="hw-status" data-state="${state}">${esc(text)}</p>`;
const smallTable = (headers, rows) => `<div class="hw-scroll"><table class="hw-table"><thead><tr>${headers.map(h => `<th scope="col">${esc(h)}</th>`).join('')}</tr></thead><tbody>${rows.map(r => `<tr>${r.map(c => `<td>${esc(c)}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;

function repairAnswers(model) {
  const seen = new Map();
  for (const q of model.queries) if (!seen.has(q.extra)) seen.set(q.extra, q.count);
  return [...seen].map(([extra, count]) => [extra === 4294967295 ? `${fmt(extra)} (largest)` : fmt(extra), count < 0 ? 'refused' : fmt(count)]);
}

function computationCard(id, model) {
  if (id === 'composition') {
    const {api, label} = model, key = labelKey(label), cost = api.cost(key) >>> 0, children = childLabels(api.plan(key) >>> 0);
    return flowHtml([['Question: root label', JSON.stringify(label)], ['Pack into a key', String(key)], ['Load the cost', `${cost} helper blocks`], ['Load the child choices', children.map(c => JSON.stringify(c)).join(' + ')]])
      + code('key = β₀ | (β₁ << 2)\ncost = load(cost_table, key)\nchildren = load(choice_table, key)\nreturn cost, children', 'pseudocode')
      + `<p>Reading two tables answers the question. No search runs here.</p>`;
  }
  if (id === 'repair') {
    const rows = repairAnswers(model), max = Math.max(...model.queries.map(q => Number(q.count)));
    const source = repairSource === 'repair-30'
      ? `Each unit of extra budget repairs one more request, up to ${fmt(max)}.`
      : `The data capacities allow at most ${fmt(max)}, whatever the budget.`;
    return `<div class="scenes hw-source" role="tablist" aria-label="Prepared source">${[['repair-30', '2,000 requests'], ['repair-0', '6 requests']].map(([k, t]) => `<button type="button" role="tab" data-source="${k}" aria-selected="${k === repairSource}">${t}</button>`).join('')}</div>`
      + flowHtml([['Prepared once', `threshold ${fmt(max)}`], ['Question', 'an extra parity budget'], ['Compute', 'min(threshold, capacity + budget)'], ['Answer', 'requests repaired']])
      + `<p>${esc(source)}</p>` + smallTable(['Extra budget', 'Requests repaired'], rows);
  }
  if (id === 'css') {
    return flowHtml([['Prepared once', 'the effects of 72 qubits'], ['Question', 'the largest error to search'], ['Compute', 'grow connected errors'], ['Answer', 'a smallest error, or none of that size']])
      + smallTable(['Qubits, at most', 'Result'], model.queries.map(q => [q.radius, q.distance ? `an error on ${q.distance} qubits` : 'none exists']));
  }
  return flowHtml([['Prepared once', `${model.domain} packages, ${model.edges.length} dependency facts`], ['Question', 'which packages are affected'], ['Compute', 'follow dependents until nothing new is added'], ['Answer', `${model.affected.length} affected, ${model.domain - model.affected.length} not`]])
    + `<p>The kernel follows each dependency once, however many chains there are.</p>`;
}

async function renderComputation() {
  const id = family.id, at = `${id}/${step}`;
  const name = id === 'repair' ? repairSource : id === 'css' ? 'css-0' : 'rules-100';
  $('hood').innerHTML = `<h4 class="hw-sub">Computation</h4><div id="computation">${statusHtml(id === 'composition' ? (towerProgress || 'Compiling the final layer in your browser…') : 'Loading the compiled kernel…', 'busy').replace('<p ', '<p data-tower-status ')}</div>
    <h4 class="hw-sub">What is checked</h4><p>${esc(PLAIN_CHECKS[id])}</p><div id="check-status"></div>`;
  try {
    const result = id === 'composition' ? await compileTower() : await verify(name);
    if (`${family.id}/${step}` !== at || (id === 'repair' && name !== repairSource)) return;
    $('computation').innerHTML = computationCard(id, id === 'composition' ? result : result.model);
    $('check-status').innerHTML = statusHtml(id === 'composition' ? 'Compiled and checked in your browser.' : 'Checked in your browser: the WebAssembly agrees with Rust.', 'ok');
    if (engineer) renderEngineer();
  } catch (e) {
    if (`${family.id}/${step}` !== at) return;
    $('computation').innerHTML = statusHtml(`The compiled kernel could not be loaded: ${e.message}.`, 'bad') + `<button type="button" class="hw-retry">Try again</button>`;
    $('check-status').innerHTML = '';
  }
}

// ---------------------------------------------------------------- engineer view

const ENG_TABS = [['fields', 'Fields'], ['rust', 'Rust'], ['mlir', 'MLIR'], ['wat', 'WebAssembly'], ['checks', 'Checks'], ['times', 'Times']];
// Recorded times exist for the repair kernel only.
const tabsFor = id => ENG_TABS.filter(([k]) => k !== 'times' || id === 'repair');
const guardText = g => g === 'Never' ? 'not needed (overflow proved impossible)' : g === 'Always' ? 'always refuses' : g?.GreaterThan != null ? `refuses budgets above ${fmt(g.GreaterThan)}` : valueText(g);
const valueText = v => typeof v === 'string' ? v : JSON.stringify(v);
// Field values that are rules render as highlighted Datalog.
const ruleOrText = text => /←|:-/.test(String(text)) ? highlight(String(text), 'datalog') : esc(text);
const fieldTable = frame => `<div class="hw-scroll"><table class="hw-table"><thead><tr><th scope="col">Field</th><th scope="col">Value</th><th scope="col">Meaning</th></tr></thead><tbody>${(frame.fields ?? []).map(([n, v, m]) => `<tr><th scope="row"><code>${esc(n)}</code></th><td><code>${ruleOrText(valueText(v))}</code></td><td>${esc(m ?? '')}</td></tr>`).join('')}</tbody></table></div>`;
const entriesTable = t => t?.headers ? `<div class="hw-scroll"><table class="hw-table"><thead><tr>${t.headers.map(h => `<th scope="col">${esc(h)}</th>`).join('')}</tr></thead><tbody>${t.rows.map(r => `<tr>${r.map(c => `<td><code>${esc(valueText(c))}</code></td>`).join('')}</tr>`).join('')}</tbody></table></div>` : '';
const code = (text, lang) => `<pre class="hw-code" tabindex="0">${highlight(text, lang)}</pre>`;

function frameHtml(title, frame) {
  if (!frame) return '';
  const note = frame.note && !/process memory/.test(frame.note) ? `<p class="hw-note">${esc(frame.note)}</p>` : '';
  const raw = Object.fromEntries((frame.fields ?? []).map(([n, v]) => [n, v]));
  return `<h5>${esc(title)}: <code>${esc(frame.representation)}</code></h5>${note}${fieldTable(frame)}${frame.table ? `<p class="hw-note">Representation entries</p>${entriesTable(frame.table)}` : ''}
    <details class="more"><summary>Raw projection</summary>${code(JSON.stringify(raw, null, 2), 'json')}</details>`;
}

async function renderEngineer() {
  const panel = $('engineer-panel'), kernel = step === family.meta.kernelStep, c = family.stages[step].compilation ?? {};
  const tabs = kernel ? tabsFor(family.id) : ENG_TABS.slice(0, 1);
  if (!tabs.some(([k]) => k === engTab)) engTab = 'fields';
  let body = '';
  if (engTab === 'fields') {
    body = `<dl class="hw-defs">${[['Operation', c.operation], ['Reuse', c.reuse], ['Query', c.query]].filter(([, v]) => v).map(([k, v]) => `<div><dt>${k}</dt><dd>${esc(v)}</dd></div>`).join('')}</dl>`
      + (step === 0 ? frameHtml('Input', c.input) : '') + frameHtml('Output', c.output);
  } else body = await kernelSource(engTab);
  if (!engineer) return;
  panel.innerHTML = `<div class="scenes" role="tablist" aria-label="Engineer view">${tabs.map(([k, t]) => `<button type="button" role="tab" data-eng="${k}" aria-selected="${k === engTab}">${t}</button>`).join('')}</div><div class="hw-eng-body">${body}</div>`;
}

/** Recorded times of the prepared repair kernel, by the number of budgets answered per call. */
async function recordedTimes() {
  const response = await fetch('/ergodis/walkthrough-runtime-results.json');
  if (!response.ok) throw Error(`HTTP ${response.status}`);
  const {widths} = await response.json(), ns = median => `${median.ns_per_operation.toFixed(3)} ns`;
  const {cpu_model, rounds} = widths[0].metadata;
  return '<p class="hw-note">The kernel for 2,000 requests, compiled for the processor from Rust and from MLIR. Each time is for one answer, when a call asks for several at once. The MLIR version also checks its inputs.</p>'
    + smallTable(['Answers per call', 'Rust', 'MLIR'], widths.map(w => [w.metadata.batch_size, ns(w.medians.scalar), ns(w.medians.checked)]))
    + `<p class="hw-note">Medians of ${rounds} rounds on one thread of an ${esc(cpu_model.replace(/ w\/.*/, ''))}. Preparing and compiling the kernel are not included. <a href="/ergodis/walkthrough-runtime-results.json">All measurements</a></p>`;
}

async function kernelSource(tab) {
  const id = family.id;
  try {
    if (id === 'composition') {
      const {emitted} = await compileTower();
      if (tab === 'rust') return `<p class="hw-note">Rust rendering of the emitted lookup with its actual constants.</p>` + code(`const COSTS: [u32; 16] = [${emitted.costs.join(', ')}];\nconst PLANS: [u32; 16] = [${emitted.plans.join(', ')}];\n\nfn lookup(label: [u8; 2]) -> Option<(u32, u32)> {\n    if label.iter().any(|&x| x > 3) { return None; }\n    let key = usize::from(label[0]) | (usize::from(label[1]) << 2);\n    Some((COSTS[key], PLANS[key]))\n}`, 'rust');
      if (tab === 'mlir') return `<p class="hw-note">MLIR emitted by the Rust compiler, with the cost and child-choice tables. The browser runs the WebAssembly output.</p>` + code(emitted.mlir, 'mlir');
      if (tab === 'wat') return `<p class="hw-note">Text form of the WebAssembly compiled and checked in this browser.</p>` + code(emitted.wat, 'wat');
      return `<ul class="hw-list"><li>The source uses a GF(4) presentation, target normalization and identity outer maps.</li><li>The compiler emits 16-entry cost and child-choice tables.</li><li>For every entry, the compiled cost equals the recorded root cost, the child labels XOR to the root label, and the child costs sum to the cost.</li><li>The lookup checks the label range on entry.</li></ul>` + statusHtml('All 16 root-label costs and child choices agree with the recorded child tables.', 'ok');
    }
    const name = id === 'repair' ? repairSource : id === 'css' ? 'css-0' : 'rules-100';
    const models = await artifacts(), a = models[name];
    if (!a) throw Error('kernel missing from the recorded artifacts');
    if (tab === 'rust') return `<p class="hw-note">${esc(a.rust_note)}</p>` + code(a.rust, 'rust') + (family.kernel?.implementation ? `<details class="more"><summary>General Rust implementation</summary>${code(family.kernel.implementation, 'rust')}</details>` : '');
    if (tab === 'times') return await recordedTimes();
    if (tab === 'mlir') return `<p class="hw-note">Source-bound MLIR emitted by the Rust compiler and lowered offline to WebAssembly.</p>` + code(a.mlir, 'mlir');
    if (tab === 'wat') return `<p class="hw-note">Text form of the exact WebAssembly binary checked in this browser.</p>` + code(a.wat, 'wat');
    let detail;
    try { detail = (await verify(name)).detail; } catch (e) { detail = `Verification unavailable: ${e.message}`; }
    const items = id === 'repair'
      ? [`Overflow guard, first global parity domain: ${guardText(a.candidate.first)}. Second: ${guardText(a.candidate.second)}. When both would overflow, the first is reported.`, 'Count arithmetic is widened to 64 bits before multiplication and addition.', 'Batch entry checks the source, fixed width, lengths, alignment, bounds and overlap before any write.', 'The page checks SHA-256 file fingerprints of the prepared record and the WebAssembly binary.']
      : id === 'css'
        ? ['Every coordinate is tried as an anchor; connected sets suffice because a smallest harmful set has a connected harmful part.', 'The physical-bit bound rejects a branch only when the remaining columns cannot cancel its syndrome.', 'A result of 0 means complete exclusion, a positive value is the smallest witness, −1 means an invalid query and −2 means the work limit was reached before the search completed.', 'Each witness is replayed to confirm its weight, its zero physical syndrome and its nonzero logical effect.']
        : ['Admission accepts exactly the two positive exposure rules and validates package IDs.', 'Queue insertion marks each package once, so the workspace is bounded by the number of packages.', 'The buffers are checked to be disjoint, aligned and in range before the kernel is called.', 'Every membership is compared with a fresh traversal of the original edges and with Rust.'];
    return `<ul class="hw-list">${items.map(t => `<li>${esc(t)}</li>`).join('')}</ul>` + statusHtml(detail, /unavailable/.test(detail) ? 'bad' : 'ok');
  } catch (e) {
    return statusHtml(`Code could not be loaded: ${e.message}.`, 'bad');
  }
}

// ---------------------------------------------------------------- events

$('cards').addEventListener('click', e => {
  const a = e.target.closest('a[href^="#"]');
  if (!a) return;
  e.preventDefault();
  location.hash = a.getAttribute('href');
  $('family').scrollIntoView({behavior: 'smooth', block: 'start'});
});
$('stepper').addEventListener('click', e => {
  const b = e.target.closest('[data-how-step]');
  if (!b) return;
  step = Number(b.dataset.howStep); writeHash(); renderLayer();
  $('stepper').querySelector(`[data-how-step="${step}"]`)?.focus();
});
$('hood').addEventListener('click', e => {
  const a = e.target.closest('a[href^="#"]');
  if (a) { e.preventDefault(); location.hash = a.getAttribute('href'); return; }
  const s = e.target.closest('[data-source]');
  if (s && s.dataset.source !== repairSource) { repairSource = s.dataset.source; renderComputation(); if (engineer) renderEngineer(); return; }
  if (e.target.closest('.hw-retry')) renderComputation();
});
$('engineer-panel').addEventListener('click', e => {
  const b = e.target.closest('[data-eng]');
  if (b) { engTab = b.dataset.eng; renderEngineer(); }
});
window.addEventListener('hashchange', () => { fromHash(); render(); });

// ---------------------------------------------------------------- start

ensureStyles();
try {
  families = await loadFamilies();
  if (!families.length) throw Error('no families in the recorded data');
  renderCards();
  fromHash();
  $('family').hidden = false;
  render();
} catch (e) {
  $('load-status').hidden = false;
  $('load-status').textContent = `The recorded examples could not be loaded (${e.message}).`;
}
