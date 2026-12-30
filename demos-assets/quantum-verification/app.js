// Does the code do its job: build a quantum Hoare logic verification
// condition for a stabilizer code in the provider module, decide it, check
// the certificate independently, and show a failing condition's
// counterexample.
import {ModuleSession} from '/ergodis/application-client.js';
import {counterexampleText} from '/ergodis/demos-assets/quantum-verification/counterexample.mjs';
import {formatMs as ms} from '/ergodis/demos-assets/kit/claims.js';

const $ = id => document.getElementById(id);
const enc = new TextEncoder(), dec = new TextDecoder();

// Display names; the module supplies the parameters.
const NAMES = {
  'steane': 'Steane',
  'reed-muller-15': 'Reed–Muller',
  'color-8': '3D color',
  'bb72': 'Bivariate bicycle',
  'honeycomb': 'Honeycomb',
  'carbon': 'Carbon-type',
  'hypergraph-product': 'Hypergraph product',
  'tanner-ii': 'Tanner',
  'gottesman-256': 'Gottesman',
};
const NOTES = {
  'reed-muller-15': 'Transversal T acts as logical T†.',
  'color-8': 'Transversal T and T† on the cube act as logical CCZ.',
  'carbon': 'Built with a fixed permutation of its checks.',
};
const LOGICAL = {'reed-muller-15': 'logical T†', 'color-8': 'logical CCZ'};
// Why the solver left a condition undecided.
const REFUSALS = {
  'non-clifford': 'a gate outside the supported fragment',
  'overflow': 'an exact arithmetic bound was exceeded',
  'radical-limit': 'too many commuting sectors to enumerate',
  'logical-limit': 'too many non-commuting qubit pairs',
  'work-limit': 'the work budget was exceeded',
  'engine-rejected': 'the engine does not accept this instance',
  'engine-limit': 'the engine reached its search limit',
  'term-limit': 'too many terms after translation',
  'parametric': 'classical bits where the solver cannot use them',
  'inconsistent': 'an internal consistency check failed',
};
const ROUTES = {distance: 'exact distance search', engine: 'clause-learning engine', inclusion: 'projector inclusion', exhaustive: 'sector enumeration', blocks: 'exact block elimination', nonpositive: 'no positive term'};

let session = null, codes = [], current = null, busy = false;

function params(c) { return `[[${c.n},${c.k}${c.dx === c.dz ? `,${c.dx}` : ''}]]`; }
function label(c) { return c.id.startsWith('surface-') ? `Surface d = ${c.dx}` : `${NAMES[c.id]} ${params(c)}`; }

async function readout(name, body = null, capacity = 1 << 20) {
  const bytes = body == null ? new Uint8Array() : enc.encode(JSON.stringify(body));
  const out = await session.executeReadout(name, bytes, 1, undefined, capacity);
  return {value: JSON.parse(dec.decode(out)), ms: session.workerOperationMs};
}

function chooseCode(id) {
  current = codes.find(c => c.id === id) ?? codes[0];
  const surface = current.id.startsWith('surface-');
  for (const b of $('codes').querySelectorAll('button')) b.setAttribute('aria-pressed', String(surface ? b.dataset.code === 'surface' : b.dataset.code === current.id));
  $('distance-field').hidden = !surface;
  if (surface) $('distance').value = current.id;
  const props = [['detection', 'Detection'], ['correction', 'Correction']];
  if (current.transversal) props.push(['transversal', `Transversal ${current.transversal}`]);
  const kept = $('property').value;
  $('property').replaceChildren(...props.map(([v, t]) => new Option(t, v)));
  if (props.some(([v]) => v === kept)) $('property').value = kept;
  const d = current.dx === current.dz ? `distance ${current.dx}` : `distance ${current.dx} against X errors and ${current.dz} against Z errors`;
  $('code-note').textContent = `${label(current)}: ${current.n} qubits, ${current.k} logical qubit${current.k === 1 ? '' : 's'}, stated ${d}. ${NOTES[current.id] ?? ''}`.trim();
  propertyChanged(true);
}

function propertyChanged(resetBound) {
  const transversal = $('property').value === 'transversal';
  for (const id of ['error-field', 'bound-field']) $(id).hidden = transversal;
  for (const id of ['gate-field', 'logical-field']) $(id).hidden = !transversal;
  if (transversal) {
    $('logical').options[1].textContent = `acts as ${LOGICAL[current.id]}`;
    $('hint').textContent = 'As designed, both conditions hold. With one qubit\'s gate inverted, the gate no longer preserves the code.';
    return;
  }
  const d = $('error').value === 'X' ? current.dx : current.dz;
  const holds = $('property').value === 'detection' ? d - 1 : Math.floor((d - 1) / 2);
  $('bound').max = current.n;
  if (resetBound) $('bound').value = holds;
  const verb = $('property').value === 'detection' ? 'detected' : 'corrected';
  $('hint').textContent = `With stated distance ${d}, every ${$('error').value} error up to weight ${holds} should be ${verb}. Raise the weight to look for one that is not; some codes hold past their stated distance for one error type.`;
}

function request() {
  const code = current.id, p = $('property').value;
  if (p === 'transversal') return {transversal: {code, flipped: $('gate').value === 'flipped', logical: $('logical').value === 'true'}};
  return {[p]: {code, error: $('error').value, bound: Number($('bound').value)}};
}

function describe(r) {
  if (r.transversal) return `transversal ${current.transversal}${r.transversal.flipped ? ', one inverted' : ''}: ${r.transversal.logical ? LOGICAL[current.id] : 'code space'}`;
  const [p, v] = Object.entries(r)[0];
  return `${p}, ${v.error} errors up to weight ${v.bound}`;
}

function drawErrors(cx, n) {
  const errors = new Set(cx.errors), fixes = new Set(cx.corrections);
  const surface = current.id.startsWith('surface-');
  const cols = surface ? current.dx : Math.ceil(Math.sqrt(n)), rows = Math.ceil(n / cols), cell = surface ? 30 : 22, pad = 16;
  const W = cols * cell + 2 * pad, H = rows * cell + 2 * pad;
  let dots = '';
  for (let q = 0; q < n; q++) {
    const x = pad + (q % cols) * cell + cell / 2, y = pad + Math.floor(q / cols) * cell + cell / 2;
    const cls = errors.has(q) && fixes.has(q) ? 'e c' : errors.has(q) ? 'e' : fixes.has(q) ? 'c' : '';
    dots += `<circle class="${cls}" cx="${x}" cy="${y}" r="${cls ? 8 : 5}"><title>Qubit ${q}</title></circle>`;
  }
  $('layout').innerHTML = `<svg viewBox="0 0 ${W} ${H}" style="max-width:${Math.round(W * 1.5)}px" role="img" aria-label="${n} data qubits${surface ? ' on the surface code grid' : ' in index order'}">${dots}</svg>`;
  $('cx-legend').querySelector('.c').parentElement.hidden = !cx.corrections.length;
  $('cx-legend').querySelector('.ec').parentElement.hidden = !cx.errors.some(q => fixes.has(q));
}

function showCounterexample(r, cx) {
  $('counterexample').hidden = !cx;
  if (!cx) return;
  const qec = !r.transversal, {text, state} = counterexampleText(r, cx);
  $('layout').hidden = !qec; $('cx-legend').hidden = !qec; $('state').hidden = qec;
  if (qec) drawErrors(cx, current.n); else $('state').textContent = state;
  $('cx-text').textContent = text;
}

async function run() {
  if (busy || !session) return;
  busy = true; $('run').disabled = true;
  const r = request();
  for (const id of ['fig-answer', 'fig-route', 'fig-time', 'fig-check']) $(id).textContent = '…';
  $('fig-check').dataset.state = ''; delete document.body.dataset.answer; delete document.body.dataset.check;
  $('counterexample').hidden = true;
  try {
    $('status').textContent = 'Building the condition…';
    const built = await readout('build', r, 4096);
    $('status').textContent = `Deciding a condition on ${built.value.qubits} qubits with ${built.value.bits} classical bits…`;
    const decided = await readout('decide');
    const a = decided.value;
    $('fig-answer').textContent = {unsat: 'holds', sat: 'fails', unknown: 'undecided'}[a.answer];
    $('fig-route').textContent = a.route ? ROUTES[a.route] : `none: ${REFUSALS[a.refusal] ?? a.refusal}`;
    showCounterexample(r, a.counterexample);
    $('status').textContent = 'Checking the certificate…';
    const checked = await readout('check', null, 4096);
    const passed = checked.value.passed;
    $('fig-check').textContent = passed ? 'passed' : `not passed: ${checked.value.reason}`;
    $('fig-check').dataset.state = passed ? 'passed' : 'failed';
    $('fig-time').textContent = `${ms(built.ms)}, ${ms(decided.ms)}, ${ms(checked.ms)}`;
    const verdict = $('fig-answer').textContent;
    if (a.answer === 'unknown') $('status').textContent = 'The solver left this condition undecided.';
    else if (!passed) {
      $('fig-answer').textContent = `${verdict}, not confirmed`;
      $('status').textContent = `The solver answered that the condition ${verdict}, but its certificate did not pass the independent check: ${checked.value.reason}.`;
    } else $('status').textContent = a.answer === 'unsat'
      ? 'The condition holds for every error and state it covers.'
      : 'The condition fails; the counterexample is shown below.';
    const row = document.createElement('tr');
    for (const text of [label(current), describe(r), $('fig-answer').textContent, $('fig-route').textContent, ms(built.ms), ms(decided.ms), `${ms(checked.ms)}, ${passed ? 'passed' : 'failed'}`]) row.append(Object.assign(document.createElement('td'), {textContent: text}));
    $('runs').prepend(row);
    document.body.dataset.answer = a.answer; document.body.dataset.check = passed ? 'passed' : 'failed';
  } catch (error) {
    $('status').textContent = `The run failed: ${error.message}`;
    document.body.dataset.check = 'error';
  } finally {
    busy = false; $('run').disabled = false;
  }
}

function buildChips() {
  const surface = codes.filter(c => c.id.startsWith('surface-')), others = codes.filter(c => !c.id.startsWith('surface-'));
  const chip = (code, title, detail) => Object.assign(document.createElement('button'), {type: 'button', innerHTML: `<strong>${title}</strong><span>${detail}</span>`, onclick: () => { if (!busy) { chooseCode(code === 'surface' ? $('distance').value : code); } }});
  const surfaceChip = chip('surface', 'Surface code', `d = ${surface[0].dx} to ${surface.at(-1).dx}`); surfaceChip.dataset.code = 'surface';
  const field = Object.assign(document.createElement('label'), {id: 'distance-field', className: 'distance', textContent: 'd '});
  const select = Object.assign(document.createElement('select'), {id: 'distance'});
  select.append(...surface.map(c => new Option(String(c.dx), c.id)));
  select.onchange = () => chooseCode(select.value);
  field.append(select);
  $('property').closest('.control-row').prepend(field);
  $('codes').append(surfaceChip, ...others.map(c => { const b = chip(c.id, NAMES[c.id], params(c)); b.dataset.code = c.id; return b; }));
}

$('run').onclick = run;
$('property').onchange = () => propertyChanged(true);
$('error').onchange = () => propertyChanged(true);

try {
  session = new ModuleSession('quantum', 'quantum-condition.v1', {onPreparation: m => { $('status').textContent = m; }});
  await session.prepare(enc.encode('{}'), 1 << 20);
  await session.markReady();
  codes = (await readout('catalog', null, 65536)).value.codes;
  buildChips();
  const q = new URLSearchParams(location.search);
  chooseCode(q.get('code') ?? 'surface-5');
  for (const key of ['property', 'error', 'bound', 'gate', 'logical']) {
    if (!q.has(key)) continue;
    $(key).value = q.get(key);
    if (key === 'property' || key === 'error') propertyChanged(!q.has('bound'));
  }
  if (!q.has('property') && !q.has('error')) { $('error').value = 'Z'; propertyChanged(true); }
  $('run').disabled = false;
  await run();
} catch (error) { $('status').textContent = `The page could not start: ${error.message}`; }
