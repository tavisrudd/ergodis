// How strong is the code: race the exact distance search with and without
// checked coordinate symmetries, draw the witness on the code's own layout,
// and check the witness and symmetries again on request.
import {runCssDistance} from '/ergodis/css-runner.mjs';
import {toricSource, createCssSymmetryChecker} from '/ergodis/css-discovery.mjs';
import {verifyCertificates} from '/ergodis/proof-certificates.mjs';
import {publishedVerdict} from '/ergodis/race-ui.mjs';
import {plot, scheduleChartPaint, formatElapsedTime} from '/ergodis/evolve-progress.mjs';

const $ = id => document.getElementById(id);
const count = n => Number(n).toLocaleString('en-US');
const DIRECTION = 1; // Bit-flip errors: Z-type checks against X-type logical rows, as on How it is solved.
const RADIUS = {'css-qdist-72': 12, 'css-qdist-144': 12};

let catalog = null, model = null, benchmark = null, label = '', layout = null, raw = null;
let controller = null, epoch = 0, witness = new Set(), pinned = null;
const states = {}, finishes = {}, points = [];

const paint = scheduleChartPaint(() => {
  const coords = Math.max(1, ...Object.values(states).map(s => s.coordinates || 1));
  $('chart').replaceChildren(plot(points, {width: Math.max(320, $('chart').clientWidth), timeAxis: true, interpolation: 'step-after', yLabel: 'Starting qubits still to search, logarithmic scale', yScale: 'log', yMax: coords, yTicks: [...new Set([0, 1, 10, 100, coords])].sort((a, b) => a - b), finishes: Object.values(finishes)}));
});

// Layout: bivariate bicycle codes sit on an l × m torus with two qubits per
// cell. The torus is found from the checks themselves: shifting every qubit
// one step along either axis must map each check onto a check.
function torusOf(source) {
  const n = source.physical[0].length, half = n / 2;
  if (!Number.isInteger(half)) return null;
  const rows = new Set(source.physical.map(r => r.flatMap((v, j) => v ? [j] : []).join(',')));
  for (let m = 2; m < half; m++) {
    if (half % m) continue;
    const l = half / m;
    if (l < 2) continue;
    const shift = (j, di, dk) => { const block = Math.floor(j / half), r = j % half, i = Math.floor(r / m), k = r % m; return block * half + ((i + di) % l) * m + (k + dk) % m; };
    const ok = source.physical.every(r => { const s = r.flatMap((v, j) => v ? [j] : []); return [[0, 1], [1, 0]].every(([a, b]) => rows.has(s.map(j => shift(j, a, b)).sort((x, y) => x - y).join(','))); });
    if (ok) return {kind: 'torus', l, m, half, place: j => { const block = Math.floor(j / half), r = j % half; return {x: Math.floor(r / m) + (block ? .5 : 0), y: r % m + (block ? .5 : 0), block}; }, cols: l, rows: m};
  }
  return null;
}
function layoutOf(source, kind) {
  if (kind === 'toric') {
    const size = Math.round(Math.sqrt(source.physical[0].length / 2));
    return {kind: 'toric', cols: size, rows: size, place: j => { const cell = Math.floor(j / 2), axis = j % 2, x = cell % size, y = Math.floor(cell / size); return {x: x + (axis ? 0 : .5), y: y + (axis ? .5 : 0), block: axis}; }};
  }
  const torus = torusOf(source); if (torus) return torus;
  const n = source.physical[0].length, cols = Math.ceil(Math.sqrt(n));
  return {kind: 'grid', cols, rows: Math.ceil(n / cols), place: j => ({x: j % cols, y: Math.floor(j / cols), block: 0})};
}

const checksOf = q => model.physical.flatMap((row, i) => row[q] ? [i] : []);
function neighbours(q) { const set = new Set(); for (const i of checksOf(q)) model.physical[i].forEach((v, j) => { if (v && j !== q) set.add(j); }); return set; }

function drawLayout() {
  const n = model.physical[0].length, cell = layout.kind === 'grid' ? 26 : 44, pad = 26;
  const W = layout.cols * cell + pad * 2, H = layout.rows * cell + pad * 2, near = pinned == null ? new Set() : neighbours(pinned);
  let grid = '';
  if (layout.kind !== 'grid') {
    for (let i = 0; i <= layout.cols; i++) grid += `<line x1="${pad + i * cell}" y1="${pad}" x2="${pad + i * cell}" y2="${H - pad}"/>`;
    for (let k = 0; k <= layout.rows; k++) grid += `<line x1="${pad}" y1="${pad + k * cell}" x2="${W - pad}" y2="${pad + k * cell}"/>`;
  }
  let dots = '';
  for (let j = 0; j < n; j++) {
    const p = layout.place(j), cx = pad + p.x * cell + (layout.kind === 'torus' ? cell * .25 : layout.kind === 'grid' ? cell / 2 : 0), cy = pad + p.y * cell + (layout.kind === 'torus' ? cell * .25 : layout.kind === 'grid' ? cell / 2 : 0);
    const cls = [witness.has(j) ? 'w' : p.block ? 'right' : 'left', near.has(j) ? 'near' : '', j === pinned ? 'pinned' : ''].join(' ');
    const r = witness.has(j) ? 8 : 5.5;
    dots += p.block && layout.kind !== 'grid'
      ? `<rect data-q="${j}" class="${cls}" x="${cx - r}" y="${cy - r}" width="${2 * r}" height="${2 * r}" rx="2" tabindex="0" role="button" aria-label="Qubit ${j}${witness.has(j) ? ', in the error' : ''}"/>`
      : `<circle data-q="${j}" class="${cls}" cx="${cx}" cy="${cy}" r="${r}" tabindex="0" role="button" aria-label="Qubit ${j}${witness.has(j) ? ', in the error' : ''}"/>`;
  }
  $('layout').innerHTML = `<svg viewBox="0 0 ${W} ${H}" role="img" aria-label="${n} qubits on the code's layout">${grid}${dots}</svg>`;
  for (const node of $('layout').querySelectorAll('[data-q]')) {
    const q = Number(node.dataset.q);
    node.onmouseenter = node.onfocus = () => inspect(q, true);
    node.onmouseleave = node.onblur = () => inspect(pinned, false);
    node.onclick = () => { pinned = pinned === q ? null : q; drawLayout(); inspect(pinned, false); };
    node.onkeydown = e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); node.onclick(); } };
  }
  $('layout-note').textContent = layout.kind === 'torus'
    ? `The code lives on a ${layout.cols} × ${layout.rows} grid that wraps around at its edges, like a torus. Each cell holds one qubit from each half of the code, and every check touches six qubits in the same pattern, shifted cell by cell.`
    : layout.kind === 'toric' ? `A ${layout.cols} × ${layout.rows} toric code: qubits sit on the edges of a grid that wraps around. Its distance equals the grid size.`
    : 'The qubits are drawn in index order, because the page found no regular layout in these checks.';
  const legend = document.querySelector('.dot-legend');
  legend.querySelector('.left').parentElement.hidden = layout.kind === 'grid';
  legend.querySelector('.right').parentElement.hidden = layout.kind === 'grid';
}

function inspect(q, preview) {
  if (q == null) { $('pin-state').textContent = 'Hover a qubit to inspect it; click to pin it and show its neighbours.'; $('inspect').innerHTML = witness.size ? `<p>The highlighted ${count(witness.size)} qubits form an error that no parity check notices, yet it changes ${count(model.logical.filter(row => [...witness].reduce((p, i) => p ^ row[i], 0)).length)} of the code's ${count(model.logical.length)} logical values.</p>` : ''; return; }
  const p = layout.place(q), checks = checksOf(q), logical = model.logical.filter(row => row[q]).length;
  const where = layout.kind === 'torus' ? `cell ${Math.floor(p.x) + 1}, ${Math.floor(p.y) + 1}, ${p.block ? 'second' : 'first'} half` : layout.kind === 'toric' ? `${p.block ? 'vertical' : 'horizontal'} edge at ${Math.floor(p.x) + 1}, ${Math.floor(p.y) + 1}` : `index ${q}`;
  const hits = witness.size ? checks.map(i => [...witness].filter(j => model.physical[i][j]).length) : [];
  $('pin-state').textContent = preview ? 'Preview. Click to pin this qubit.' : 'Pinned. Click it again to unpin.';
  $('inspect').innerHTML = `<h3>Qubit ${q}${witness.has(q) ? ' <span class="tag-w">in the error</span>' : ''}</h3><dl class="facts"><dt>Place</dt><dd>${where}</dd><dt>Parity checks on it</dt><dd>${checks.length}</dd><dt>Logical values it touches</dt><dd>${logical}</dd>${witness.size ? `<dt>Its checks see</dt><dd>${hits.map(h => `${h} error qubit${h === 1 ? '' : 's'}`).join(', ')}</dd>` : ''}</dl>${witness.size ? '<p class="status">A check notices an error only when an odd number of error qubits sit on it. Every check on a qubit in the error sees an even number.</p>' : ''}`;
}

function resetResult() {
  epoch++; controller?.abort(); controller = null; raw = null; witness = new Set(); pinned = null;
  for (const o of [states, finishes]) for (const k of Object.keys(o)) delete o[k];
  points.length = 0; $('chart').replaceChildren();
  for (const id of ['fig-distance', 'fig-time', 'fig-roots', 'fig-plain']) $(id).textContent = '…';
  $('verify').disabled = true; $('download').disabled = true; $('verification').textContent = 'Find the distance first.'; $('verification').dataset.state = '';
  for (const e of document.querySelectorAll('.proof-halves .d')) e.textContent = 'd';
  $('published').textContent = benchmark ? 'Published solver results for this code appear after the search.' : 'No published results exist for this input.'; $('published-source').replaceChildren();
  $('run').disabled = false; $('stop').hidden = true;
  drawLayout(); inspect(null);
}

function load(source, text, kind = 'bb', bench = null, radius = 12) {
  createCssSymmetryChecker(source);
  model = structuredClone(source); benchmark = bench; label = text; layout = layoutOf(model, kind);
  const n = model.physical[0].length;
  $('radius').max = n; $('radius').value = Math.min(radius, n);
  $('source-label').textContent = `${text}: ${count(n)} qubits, ${count(model.physical.length)} parity checks, ${count(model.logical.length)} logical values.`;
  resetResult();
}

function armSummary(arm) {
  const s = states[arm]; if (!s) return '';
  return s.complete ? `${formatElapsedTime(finishes[arm].seconds)}` : finishes[arm] ? 'stopped' : '…';
}

function figures() {
  const e = states.evolved, b = states.baseline;
  const done = ['evolved', 'baseline'].filter(a => states[a]?.complete && finishes[a]).sort((x, y) => finishes[x].seconds - finishes[y].seconds);
  const s = done.length ? states[done[0]] : e;
  if (s) $('fig-distance').textContent = s.complete ? (s.distance == null ? `> ${raw?.radius ?? $('radius').value}` : String(s.distance)) : s.distance == null ? '…' : `≤ ${s.distance}`;
  $('fig-time').textContent = done.length ? formatElapsedTime(finishes[done[0]].seconds) : '…';
  if (e) $('fig-roots').textContent = `${count(e.representatives ?? e.coordinates)} of ${count(e.coordinates)}`;
  if (b) $('fig-plain').textContent = armSummary('baseline');
}

function published() {
  if (!benchmark) return;
  const ok = r => r.status.includes('{OK}');
  const completed = benchmark.published.results.filter(ok).sort((x, y) => x.seconds - y.seconds), timeouts = benchmark.published.results.filter(r => !ok(r));
  const setup = (raw?.setup_ms ?? 0) / 1000;
  const arms = ['evolved', 'baseline'].filter(a => finishes[a]).map(a => ({label: a === 'evolved' ? 'with checked symmetries' : 'without symmetries', seconds: finishes[a].seconds + setup, complete: Boolean(states[a]?.complete)}));
  $('published').textContent = `${publishedVerdict(completed, timeouts, arms)} ${timeouts.length ? `${count(timeouts.length)} of ${count(benchmark.published.results.length)} published configurations timed out at 7,200 s.` : `All ${count(benchmark.published.results.length)} published configurations finished.`} Ergodis times here include preparing the problem.`;
  const a = document.createElement('a'); a.href = benchmark.published.url; a.target = '_blank'; a.rel = 'noopener'; a.textContent = 'published table';
  const lic = document.createElement('a'); lic.href = catalog.license_url; lic.target = '_blank'; lic.rel = 'noopener'; lic.textContent = 'license';
  $('published-source').replaceChildren(document.createTextNode(`Published results for ${benchmark.name.replaceAll('_', ' ')} from the QDistSAT benchmark: `), a, document.createTextNode(' · '), lic);
}

async function run() {
  if (controller) return;
  resetResult();
  const token = epoch, abort = new AbortController(); controller = abort;
  $('run').disabled = true; $('stop').hidden = false; $('status').textContent = 'Preparing both searches…';
  const radius = Number($('radius').value);
  try {
    const result = await runCssDistance(model, {comparison: true, radius, signal: abort.signal,
      onPreparation: m => { if (token === epoch) $('status').textContent = m; },
      onProgress: p => {
        if (token !== epoch) return;
        states[p.arm] = p.state;
        if (p.state.complete || ['time limit reached', 'stopped by user'].includes(p.state.stop_reason)) finishes[p.arm] = {arm: p.arm, seconds: p.seconds, stopped: !p.state.complete, label: p.arm === 'evolved' ? 'With symmetries' : 'Without symmetries'};
        points.push({x: p.seconds, y: p.state.roots_pending, arm: p.arm, label: p.event ? 'Checked symmetry applied' : undefined, select: p.event ? () => $('check-heading').scrollIntoView({behavior: 'smooth'}) : undefined, markerColor: 'var(--c-text)'});
        $('status').textContent = `Searching: ${count(p.state.roots_solved)} starting qubits done with symmetries, ${Number(p.state.candidates).toLocaleString('en-US')} candidate sets checked.`;
        figures(); paint();
      }});
    if (token !== epoch) return;
    raw = result;
    const best = result.results.filter(r => r.state.complete).sort((a, b) => a.seconds - b.seconds)[0] ?? result.results.find(r => r.arm === 'evolved');
    witness = new Set(best.state.witness ?? []);
    for (const r of result.results) { states[r.arm] = r.state; finishes[r.arm] ??= {arm: r.arm, seconds: r.seconds, stopped: !r.state.complete, label: r.arm === 'evolved' ? 'With symmetries' : 'Without symmetries'}; }
    figures(); paint(); paint.flush();
    const s = best.state;
    for (const e of document.querySelectorAll('.proof-halves .d')) e.textContent = s.distance ?? `more than ${radius}`;
    const symmetries = result.results.find(r => r.arm === 'evolved')?.events?.length ?? 0;
    $('status').textContent = s.complete
      ? (s.distance == null ? `No undetected logical error with up to ${radius} errors exists.` : `Distance ${s.distance}: the search found an undetected logical error of ${s.distance} qubits and proved there is none smaller.${symmetries ? ` It used ${count(symmetries)} checked symmetr${symmetries === 1 ? 'y' : 'ies'}.` : ''}`)
      : 'Stopped before finishing. Only the bound shown is proved.';
    $('verify').disabled = false; $('download').disabled = false; $('verification').textContent = 'Not yet checked here.';
    drawLayout(); inspect(null); published();
    document.body.dataset.ready = 'true';
  } catch (error) {
    if (token === epoch) $('status').textContent = error.name === 'AbortError' ? 'Stopped. Only the bound reached so far is proved.' : `The search failed: ${error.message}`;
  } finally {
    if (token === epoch) { controller = null; $('run').disabled = false; $('stop').hidden = true; }
  }
}

$('run').onclick = run;
$('stop').onclick = () => controller?.abort();
$('radius').onchange = () => resetResult();
$('verify').onclick = async () => {
  if (!raw) return; const out = $('verification'); $('verify').disabled = true; out.dataset.state = ''; out.textContent = 'Checking…';
  const started = performance.now();
  try {
    const result = await verifyCertificates(raw);
    const symmetries = raw.results.reduce((n, r) => n + (r.events?.length ?? 0), 0);
    const w = [...witness];
    out.dataset.state = 'passed';
    out.textContent = `Checked in ${formatElapsedTime((performance.now() - started) / 1000)}: ${w.length ? `the ${w.length}-qubit witness passes every parity check and changes a logical value, so the distance is at most ${w.length}` : 'no witness was returned'}${symmetries ? `; all ${count(symmetries)} symmetries map the checks onto themselves` : ''}.${result.claims.some(c => /independently recomputed/.test(c)) ? ' The distance was also recomputed independently from the graph of this code.' : ''}`;
  } catch (error) { out.dataset.state = 'failed'; out.textContent = `The check failed: ${error.message}.`; }
  finally { $('verify').disabled = false; }
};
$('download').onclick = () => {
  if (!raw) return;
  const url = URL.createObjectURL(new Blob([JSON.stringify(raw, null, 2)], {type: 'application/json'})), a = document.createElement('a');
  a.href = url; a.download = 'code-distance-evidence.json'; a.click(); setTimeout(() => URL.revokeObjectURL(url), 1000);
};

function choose(id) {
  for (const b of $('examples').querySelectorAll('button')) b.setAttribute('aria-pressed', String(b.dataset.example === id));
  const bench = catalog.benchmarks.find(b => b.id === id);
  const n = bench.inputs[DIRECTION].model.physical[0].length;
  load(bench.inputs[DIRECTION].model, `Bivariate bicycle code, ${n} qubits`, 'bb', bench, RADIUS[id]);
}
for (const b of $('examples').querySelectorAll('button')) b.onclick = () => { if (!controller) { choose(b.dataset.example); run(); } };
$('toric').onchange = () => { const size = Number($('toric').value); if (!size || controller) return; for (const b of $('examples').querySelectorAll('button')) b.setAttribute('aria-pressed', 'false'); load(toricSource(size), 'Generated toric code', 'toric', null, 2 * size); $('status').textContent = 'Ready.'; };
$('model-file').onchange = async () => {
  const file = $('model-file').files[0]; if (!file || controller) return;
  try {
    if (file.size > 4 * 1024 * 1024) throw Error('the file is larger than 4 MiB');
    const source = JSON.parse(await file.text());
    for (const b of $('examples').querySelectorAll('button')) b.setAttribute('aria-pressed', 'false');
    load({schema: 'css-distance.v1', ...source}, 'Your parity checks', 'file', null, 12); $('status').textContent = 'Ready.';
  } catch (error) { $('status').textContent = `This file was not accepted: ${error.message}.`; }
};
addEventListener('resize', () => paint());

try {
  const response = await fetch('/ergodis/published-benchmarks.json');
  if (!response.ok) throw Error('the example codes are unavailable');
  catalog = await response.json();
  choose('css-qdist-72');
  run();
} catch (error) { $('status').textContent = `The page could not start: ${error.message}`; }
