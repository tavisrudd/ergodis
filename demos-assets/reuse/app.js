// Prepare once, recover anywhere. Part one compiles the four-rack stripe into
// a lookup kernel, fills a table of the cheapest repair for all 256 lost-block
// patterns, replays each one, solves each again from scratch and reports the
// break-even point. Part two grows the model to many independent stripes with
// racks offline, prepares one table per distinct layout and races the prepared
// lookups against fresh exact solves of every stripe.

import {compileComposition} from '/ergodis/shortcut-alt-assets/compiler-client.js';
import {RepairClient} from '/ergodis/core/repair-model.js';
import {compositionRequest} from '/ergodis/core/shortcut-model.js';

const $ = id => document.getElementById(id);
const count = n => n.toLocaleString('en-US');
const plural = (n, word) => `${count(n)} ${word}${n === 1 ? '' : 's'}`;
const time = value => value < .01 ? `${(value * 1000).toFixed(1)} µs` : value < 1 ? `${(value * 1000).toFixed(0)} µs` : value < 10 ? `${value.toFixed(1)} ms` : `${count(Math.round(value))} ms`;
const UNREACHABLE = 0xffffffff;

const data = await (await fetch('/ergodis/shortcut-alt-assets/data.json')).json();
const SRC = data.source, KINDS = SRC.kinds, ROWS = SRC.target.length;
const queryOf = (mask, rows = ROWS) => Array.from({length: rows}, (_, row) => row < 8 ? (mask >> row) & 1 : 0);
const describeReads = reads => reads.length ? reads.map(r => `${KINDS[r.kind].key} on rack ${r.rack + 1}`).join(' + ') : 'nothing to read';

/** A stripe's composition source over the racks still available; `width` racks per stripe. */
function stripeSource(available, width) {
  const rows = 9 + width;
  return {schema: 'labelled-composition.v1', field: {kind: 'prime', order: 2},
    inner: {rows: 4, cols: 1, entries: SRC.labels.map(label => ({label: label.values, cost: label.cost}))},
    outer_blocks: available.map(rack => ({rows, cols: 4, data: Array.from({length: rows}, (_, row) => Array.from({length: 4}, (_, kind) =>
      row < 8 ? SRC.columns[rack % 4][kind][row] : row === rows - 1 ? Number(kind === 2) : Number(kind === 3 && row === 8 + rack))).flat()}))};
}

/** Compile a source into a lookup kernel: exact cost and plan for every target the proof covers. */
async function prepare(source, zeroRows, onProgress) {
  const result = await compileComposition(source, {zeroRows, onProgress});
  const started = performance.now();
  const instance = await WebAssembly.instantiate(await WebAssembly.compile(new Uint8Array(result.emitted.wasm)));
  return {source, result, instance, ms: result.compile_ms + result.artifact_ms + performance.now() - started};
}

/** Replay chosen reads against the original source; throws unless they rebuild `target`. */
function replay(source, available, choices, target) {
  const rows = source.outer_blocks[0].rows, xor = Array(rows).fill(0), reads = [];
  choices.forEach((label, block) => label.forEach((bit, kind) => {
    if (!bit) return;
    reads.push({rack: available[block], kind});
    for (let row = 0; row < rows; row++) xor[row] ^= source.outer_blocks[block].data[row * 4 + kind];
  }));
  if (xor.some((bit, row) => bit !== target[row])) throw Error('A prepared repair does not rebuild the block');
  return {cost: reads.length, reads};
}

/** Look one target up in a prepared kernel and replay the plan it names. */
function lookup(kernel, available, target) {
  const {emitted} = kernel.result, kept = new Set(emitted.active_rows);
  if (target.some((bit, row) => bit && !kept.has(row))) return null;
  const key = emitted.active_rows.reduce((k, row, bit) => k | (target[row] << bit), 0);
  const cost = kernel.instance.exports.cost(key) >>> 0, index = kernel.instance.exports.plan(key) >>> 0;
  if (cost === UNREACHABLE) return null;
  const blocks = kernel.source.outer_blocks.length;
  const choices = Array.from({length: blocks}, (_, block) => Array.from({length: 4}, (_, kind) =>
    emitted.plan_encoding === 'packed-labels' ? (index >>> (block * 4 + 3 - kind)) & 1 : (emitted.witnesses[index][Math.floor((block * 4 + kind) / 8)] >>> ((block * 4 + kind) % 8)) & 1));
  const answer = replay(kernel.source, available, choices, target);
  if (answer.cost !== cost) throw Error('A prepared cost disagrees with its plan');
  return answer;
}

// ---------------------------------------------------------------------------
// Part one: one stripe, every lost-block pattern.

let table = null, mask = 0b00111111;
const FOUR = [0, 1, 2, 3];

async function prepareTable() {
  $('t-status').textContent = 'Compiling the stripe into a lookup kernel…';
  const kernel = await prepare(stripeSource(FOUR, 4), FOUR.map(rack => 8 + rack), text => { $('t-status').textContent = text; });
  const filling = performance.now();
  const answers = [];
  for (let m = 0; m < 256; m++) {
    const answer = lookup(kernel, FOUR, queryOf(m));
    if (!answer) throw Error('A lost-block pattern has no repair');
    answers.push(answer);
  }
  const prepareMs = kernel.ms + performance.now() - filling;
  // Time lookups as a recovery controller would use them: look up and replay.
  const rounds = 8, started = performance.now();
  for (let k = 0; k < rounds; k++) for (let m = 0; m < 256; m++) lookup(kernel, FOUR, queryOf(m));
  const lookupMs = (performance.now() - started) / (rounds * 256);
  $('t-prepare').textContent = time(prepareMs);
  $('t-lookup').textContent = time(lookupMs);
  table = {kernel, answers, prepareMs, lookupMs};
  renderTable();
  $('t-result').hidden = false;

  // Solve every pattern again from scratch and compare.
  $('t-status').textContent = 'Solving every pattern again from scratch…';
  const composer = new RepairClient();
  try {
    await composer.compose(compositionRequest());
    const times = [];
    for (let m = 0; m < 256; m++) {
      const request = compositionRequest();
      request.target.data = queryOf(m);
      const {result, solve_ms} = await composer.compose(request);
      if (result.cost !== answers[m].cost) throw Error('A fresh solve disagrees with the prepared table');
      times.push(solve_ms);
      if ((m & 15) === 15) $('t-progress').style.width = `${100 * (m + 1) / 256}%`;
    }
    times.sort((a, b) => a - b);
    const freshMs = times[128];
    const saved = freshMs - lookupMs, even = saved > 0 ? Math.ceil(prepareMs / saved) : null;
    $('t-fresh').textContent = time(freshMs);
    $('t-even').textContent = even === null ? 'never' : count(even);
    $('t-breakeven').innerHTML = even === null
      ? 'Here a fresh solve is as fast as a lookup, so preparing never pays off.'
      : `Preparing cost <strong>${time(prepareMs)}</strong>. Each failure answered from the table instead of solved saves about <strong>${time(saved)}</strong>, so the table has paid for itself after <strong>${plural(even, 'failure')}</strong>.`;
    $('t-status').textContent = 'All 256 prepared repairs replay, and each matches a fresh exact solve.';
  } finally { composer.close(); }
}

function renderTable() {
  const costs = table.answers.map(a => a.cost), most = Math.max(...costs);
  const bins = Array.from({length: most + 1}, (_, c) => costs.filter(x => x === c).length);
  const tallest = Math.max(...bins), current = table.answers[mask].cost;
  $('hist').innerHTML = `<div class="hist-bars">${bins.map((n, c) => `<button type="button" data-cost="${c}" aria-pressed="${c === current}" aria-label="${plural(n, 'pattern')} need ${plural(c, 'read')}"${n ? '' : ' disabled'}><span class="hist-n">${n}</span><i style="height:${(100 * n / tallest).toFixed(1)}%"></i></button>`).join('')}</div>
    <div class="hist-axis">${bins.map((_, c) => `<span>${c}</span>`).join('')}</div><p class="hist-title">reads</p>`;
  $('bits').innerHTML = Array.from({length: 8}, (_, b) => `<button type="button" data-bit="${b}" aria-pressed="${(mask >> b) & 1 ? 'true' : 'false'}" aria-label="Bit ${b + 1}">${(mask >> b) & 1}</button>`).join('');
  const t0 = performance.now(), answer = lookup(table.kernel, FOUR, queryOf(mask)), took = performance.now() - t0;
  $('t-answer').innerHTML = `<p class="pick-cost">${plural(answer.cost, 'read')}</p><p>${describeReads(answer.reads)}.</p><p class="badge">Replayed: these reads XOR to exactly the lost bits. Looked up in ${time(took)}.</p>`;
}
$('hist').addEventListener('click', event => {
  const bar = event.target.closest('button[data-cost]');
  if (!bar || !table) return;
  const want = Number(bar.dataset.cost), start = (mask + 1) % 256;
  for (let k = 0; k < 256; k++) { const m = (start + k) % 256; if (table.answers[m].cost === want) { mask = m; break; } }
  renderTable();
});
$('bits').addEventListener('click', event => {
  const bit = event.target.closest('button[data-bit]');
  if (!bit || !table) return;
  mask ^= 1 << Number(bit.dataset.bit);
  renderTable();
  $('bits').querySelector(`[data-bit="${bit.dataset.bit}"]`).focus();
});

// ---------------------------------------------------------------------------
// Part two: many stripes, racks offline.

let racks = 4, running = false;
const offline = new Set();
const width = () => racks === 4 ? 4 : 8;
const stripes = () => racks / width();
const TILE = 128, ROW = 32;
const tiled = () => racks > 512;

function renderRacks(reads = new Set(), lost = new Set()) {
  const grid = $('s-grid');
  document.querySelectorAll('[data-racks]').forEach(b => { b.setAttribute('aria-pressed', String(Number(b.dataset.racks) === racks)); b.disabled = running; });
  $('s-size').textContent = `${count(racks)} racks · ${count(4 * racks)} fragments · ${plural(stripes(), 'independent stripe')} of ${width()} racks`;
  $('s-offline').textContent = offline.size ? `${plural(offline.size, 'rack')} offline` : 'Every rack is online';
  $('s-restore').disabled = running || !offline.size;
  $('s-random').disabled = running;
  $('s-hint').textContent = tiled()
    ? 'Each tile is 128 racks. Click a tile to take its next rack offline; hold Alt and click to strike all 128.'
    : 'Click a rack to take it offline, click again to restore it. Hold Alt and click to strike a whole row.';
  if (tiled()) {
    grid.style.setProperty('--cols', 32);
    grid.className = 'rack-grid tiles';
    grid.innerHTML = Array.from({length: racks / TILE}, (_, t) => {
      const first = t * TILE, down = [...offline].filter(r => r >= first && r < first + TILE).length;
      const read = [...reads].some(r => r >= first && r < first + TILE);
      return `<button type="button" class="rack${down ? ' off' : ''}${read ? ' read' : ''}" data-tile="${t}" aria-label="Racks ${first + 1} to ${first + TILE}, ${down} offline"><b>${down || ''}</b></button>`;
    }).join('');
  } else {
    grid.style.setProperty('--cols', Math.min(racks, racks <= 16 ? 8 : ROW));
    grid.className = `rack-grid${racks > 16 ? ' dense' : ''}`;
    grid.innerHTML = Array.from({length: racks}, (_, r) => {
      const stripe = Math.floor(r / width());
      return `<button type="button" class="rack${offline.has(r) ? ' off' : ''}${lost.has(stripe) ? ' lost' : ''}" data-rack="${r}" aria-pressed="${offline.has(r)}" aria-label="Rack ${r + 1}, ${offline.has(r) ? 'offline' : 'online'}">${racks <= 16 ? `<b>${r + 1}</b>` : ''}${[0, 1, 2, 3].map(k => `<i class="${['k-local', 'k-local', 'k-global', 'k-neighbour'][k]}${reads.has(`${r}:${k}`) ? ' k-read' : ''}"></i>`).join('')}</button>`;
    }).join('');
  }
  grid.setAttribute('aria-label', `${count(racks)} racks, ${offline.size} offline`);
}
function changed() { $('s-result').hidden = true; $('s-status').textContent = ''; renderRacks(); }

$('s-grid').addEventListener('click', event => {
  if (running) return;
  const rack = event.target.closest('[data-rack]'), tile = event.target.closest('[data-tile]');
  if (rack) {
    const r = Number(rack.dataset.rack);
    if (event.altKey || event.metaKey) { const first = Math.floor(r / ROW) * ROW; for (let k = first; k < Math.min(racks, first + ROW); k++) offline.add(k); }
    else offline.has(r) ? offline.delete(r) : offline.add(r);
  } else if (tile) {
    const first = Number(tile.dataset.tile) * TILE;
    if (event.altKey || event.metaKey) for (let k = first; k < first + TILE; k++) offline.add(k);
    else { let k = first; while (k < first + TILE && offline.has(k)) k++; if (k < first + TILE) offline.add(k); }
  } else return;
  changed();
});
document.querySelectorAll('[data-racks]').forEach(b => b.addEventListener('click', () => { if (running) return; racks = Number(b.dataset.racks); offline.clear(); changed(); }));
$('s-restore').addEventListener('click', () => { if (!running) { offline.clear(); changed(); } });
$('s-random').addEventListener('click', () => {
  if (running) return;
  for (let k = 0; k < 3 && offline.size < racks; k++) { let r; do r = Math.floor(Math.random() * racks); while (offline.has(r)); offline.add(r); }
  changed();
});

/** Group stripes by which of their racks are online; each group shares one prepared table. */
function layouts() {
  const w = width(), templates = [], byKey = new Map(), list = [];
  for (let s = 0; s < stripes(); s++) {
    const first = s * w, available = Array.from({length: w}, (_, r) => r).filter(r => !offline.has(first + r)), key = available.join(',');
    if (!byKey.has(key)) { byKey.set(key, templates.length); templates.push({available, zeroRows: available.map(r => 8 + r)}); }
    list.push({first, template: byKey.get(key)});
  }
  return {w, templates, stripes: list, target: queryOf(0b00111111, 9 + w)};
}

function recoverAll(ctx) {
  let cost = 0;
  const answers = ctx.stripes.map(stripe => {
    const t = ctx.templates[stripe.template];
    const answer = t.kernel ? lookup(t.kernel, t.available, ctx.target) : null;
    if (answer) for (const read of answer.reads) if (offline.has(stripe.first + read.rack)) throw Error('A repair reads an offline rack');
    if (answer) cost += answer.cost;
    return answer;
  });
  return {answers, cost, recovered: answers.filter(Boolean).length};
}

async function runScale() {
  if (running) return;
  running = true; renderRacks(); $('s-run').disabled = true; $('s-result').hidden = true;
  const ctx = layouts();
  try {
    let prepareMs = 0;
    for (let i = 0; i < ctx.templates.length; i++) {
      const t = ctx.templates[i];
      if (!t.available.length) continue;
      t.source = stripeSource(t.available, ctx.w);
      t.kernel = await prepare(t.source, t.zeroRows, text => { $('s-status').textContent = `Preparing layout ${i + 1} of ${ctx.templates.length}: ${text}`; });
      prepareMs += t.kernel.ms;
      // The fresh solves work on the same shrunken stripe the table was built from.
      const {emitted, status} = t.kernel.result, forced = status.projection.certificate.witnesses[0].coordinate;
      t.projected = {...t.source, inner: {...t.source.inner, entries: t.source.inner.entries.filter(e => e.label[forced] === 0)},
        outer_blocks: t.source.outer_blocks.map(b => ({rows: emitted.active_rows.length, cols: 4, data: emitted.active_rows.flatMap(row => b.data.slice(row * 4, row * 4 + 4))}))};
    }
    const started = performance.now(), prepared = recoverAll(ctx), kernelMs = performance.now() - started;
    const reads = new Set(), lost = new Set();
    prepared.answers.forEach((a, s) => { if (!a) lost.add(s); else for (const read of a.reads) reads.add(`${ctx.stripes[s].first + read.rack}:${read.kind}`); });
    if (tiled()) { reads.clear(); prepared.answers.forEach((a, s) => { if (a) for (const read of a.reads) reads.add(ctx.stripes[s].first + read.rack); }); }
    renderRacks(reads, lost);
    $('s-result').hidden = false;
    $('s-recovered').textContent = `${count(prepared.recovered)} of ${count(ctx.stripes.length)}`;
    $('s-prepare').textContent = time(prepareMs);
    $('s-kernel').textContent = time(kernelMs);
    $('s-fresh').textContent = '…';
    $('s-kernel-bar').style.width = '2px'; $('s-fresh-bar').style.width = '0';
    $('s-breakeven').textContent = '';

    // The same blocks, each solved from scratch.
    const cases = [], which = [];
    ctx.stripes.forEach((stripe, s) => { if (prepared.answers[s]) { cases.push({source: stripe.template, query: stripe.template}); which.push(s); } });
    const sources = ctx.templates.map(t => t.projected ?? null);
    const queries = ctx.templates.map(t => t.kernel ? t.kernel.result.emitted.active_rows.map(row => ctx.target[row]) : []);
    const fresh = cases.length ? await compileComposition(ctx.templates.find(t => t.projected).projected, {jobs: {sources, queries, cases}, onProgress: (text, p) => {
      if (p.completed) { $('s-status').textContent = `Solving from scratch: ${count(p.completed)} of ${plural(p.total, 'stripe')}…`; $('s-fresh-bar').style.width = `${100 * p.completed / p.total}%`; }
    }}) : {answers: [], solve_ms: 0};
    const replayStart = performance.now();
    let cost = 0;
    fresh.answers.forEach((answer, k) => {
      const s = which[k], stripe = ctx.stripes[s], t = ctx.templates[stripe.template];
      if (!answer.reachable || answer.cost !== prepared.answers[s].cost) throw Error('A fresh solve disagrees with the prepared table');
      cost += replay(t.source, t.available, answer.local_labels, ctx.target).cost;
    });
    if (cost !== prepared.cost) throw Error('The two paths disagree on total reads');
    const freshMs = fresh.solve_ms + performance.now() - replayStart, top = Math.max(freshMs, kernelMs);
    $('s-fresh').textContent = time(freshMs);
    $('s-fresh-bar').style.width = `${100 * freshMs / top}%`;
    $('s-kernel-bar').style.width = `max(2px, ${100 * kernelMs / top}%)`;
    const saved = freshMs - kernelMs, even = saved > 0 ? Math.ceil(prepareMs / saved) : null;
    $('s-breakeven').innerHTML = even === null ? 'At this size a fresh solve is as fast as the lookups, so preparing does not pay off.'
      : `Each recovery of every stripe saves <strong>${time(saved)}</strong>. The <strong>${time(prepareMs)}</strong> of preparation for ${plural(ctx.templates.filter(t => t.kernel).length, 'shared layout')} has paid for itself after <strong>${count(even)} ${even === 1 ? 'such recovery' : 'such recoveries'}</strong>.`;
    const lostCount = ctx.stripes.length - prepared.recovered;
    $('s-status').textContent = `Both paths rebuild ${plural(prepared.recovered, 'block')} with ${plural(prepared.cost, 'read')} in total${lostCount ? `; ${plural(lostCount, 'stripe')} lost too many racks to rebuild` : ''}. No repair reads an offline rack.`;
    document.documentElement.dataset.scale = String(racks);
  } catch (error) {
    $('s-status').textContent = `Could not finish: ${error.message}`;
  } finally {
    running = false; $('s-run').disabled = false;
    document.querySelectorAll('[data-racks]').forEach(b => { b.disabled = false; });
    $('s-random').disabled = false; $('s-restore').disabled = !offline.size;
  }
}
$('s-run').addEventListener('click', runScale);

renderRacks();
try {
  await prepareTable();
  document.documentElement.dataset.ready = 'true';
  // Show the four-rack race straight away; larger sizes are the visitor's choice.
  await runScale();
} catch (error) {
  $('t-status').textContent = `Could not prepare the table: ${error.message}`;
}
