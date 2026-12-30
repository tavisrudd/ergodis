// Check a shortcut: the four-rack stripe with a try-it repair builder, an
// animated scan of plans, three shortcut checks, and the shrink-and-compile
// step. Engine work runs in the core campaign session, the core repair worker
// and the composition compiler worker; this file holds only the page logic.
import { CampaignSessionClient } from '/ergodis/core/session-client.js';
import { RepairClient } from '/ergodis/core/repair-model.js';
import { CHECK_BUDGET, KINDS, LABELS, LOST_BLOCK, PLANS, RACKS, SHORTCUTS, campaignSpec, compositionRequest, fragment, replay } from '/ergodis/core/shortcut-model.js';
import { compileComposition } from '/ergodis/shortcut-alt-assets/compiler-client.js';
import { highlight } from '/ergodis/core/highlight.js';
import { proposeShortcuts } from './propose.js';

const $ = id => document.getElementById(id);
const ROWS = 13, TARGET = [...LOST_BLOCK, 0, 0, 0, 0, 0];
const count = n => Number(n).toLocaleString('en-US');
const plural = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;
const ms = v => v < 0.01 ? `${v.toFixed(4)} ms` : v < 1 ? `${v.toFixed(3)} ms` : v < 100 ? `${v.toFixed(1)} ms` : `${Math.round(v)} ms`;
const kindName = kind => KINDS[kind].name.toLowerCase();
const shortName = ({ rack, kind }) => `${KINDS[kind].key} on rack ${rack + 1}`;
const planKey = plan => plan.reads.map(r => `${r.rack}:${r.kind}`).join(',');
const segment = r => r < 8 ? 'k-block' : r < 12 ? 'k-neighbour' : 'k-global';
const rowName = r => r < 8 ? `Lost-block bit ${r + 1}` : r < 12 ? `Neighbour bit ${r - 7}` : 'Check bit';
const strip = bits => `<span class="strip">${bits.map((bit, r) => `${r === 8 || r === 12 ? '<b></b>' : ''}<i class="${segment(r)}" data-on="${bit}"></i>`).join('')}</span>`;
const sleep = t => new Promise(resolve => setTimeout(resolve, t));
const reduceMotion = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
const COLUMNS = Array.from({ length: RACKS }, (_, rack) => KINDS.map((_, kind) => fragment(rack, kind)));

// Plan index i reads LABELS[(i >> 4r) & 15] on rack r.
const choicesOf = index => Array.from({ length: RACKS }, (_, rack) => LABELS[(index >> (4 * rack)) & 15].values);
const masks = COLUMNS.map(columns => LABELS.map(label => label.values.reduce((m, read, kind) => read ? m ^ columns[kind].reduce((a, b, r) => a | (b << r), 0) : m, 0)));
const targetMask = TARGET.reduce((a, b, r) => a | (b << r), 0);
let validRepairs = 0;
for (let i = 0; i < PLANS; i++) {
  let xor = 0; for (let rack = 0; rack < RACKS; rack++) xor ^= masks[rack][(i >> (4 * rack)) & 15];
  if (xor === targetMask) validRepairs++;
}
$('fig-valid').textContent = count(validRepairs);
const planFromReads = reads => replay(Array.from({ length: RACKS }, (_, rack) => KINDS.map((_, kind) => reads.some(r => r.rack === rack && r.kind === kind) ? 1 : 0)));
const OPTIMUM = planFromReads([{ rack: 1, kind: 2 }, { rack: 3, kind: 2 }]);

// Render a four-rack stripe diagram into targetId. In the first section its
// fragments are buttons the visitor toggles.
function renderStripe(targetId, reads = [], { interactive = false, excluded = -1 } = {}) {
  const read = new Set(reads.map(({ rack, kind }) => `${rack}:${kind}`));
  const tag = interactive ? 'button' : 'div';
  $(targetId).innerHTML = Array.from({ length: RACKS }, (_, rack) => `<div class="rack"><h3>Rack ${rack + 1}</h3>${KINDS.map((k, kind) => {
    const on = read.has(`${rack}:${kind}`);
    const attrs = interactive ? ` type="button" data-rack="${rack}" data-kind="${kind}" aria-pressed="${on}" aria-label="${KINDS[kind].name} on rack ${rack + 1}"` : '';
    return `<${tag} class="frag"${attrs} data-read="${on}" data-excluded="${kind === excluded}"><span>${k.key}${kind === excluded ? '×' : ''}</span>${strip(fragment(rack, kind))}</${tag}>`;
  }).join('')}</div>`).join('');
}

function proof(plan, { label = 'Lost block, other bits zero', rows = true } = {}) {
  const pad = '<span class="pad"></span>';
  const reads = rows ? plan.reads.map(r => `<span>${shortName(r)}</span>${strip(fragment(r.rack, r.kind))}${pad}`).join('') + '<span class="rule"></span>' : '';
  const ok = plan.xor.every((bit, r) => bit === TARGET[r]);
  return `<div class="xor proof">${reads}<span class="result">XOR of the reads</span><span class="result">${strip(plan.xor)}</span>${pad}<span class="target">${label}</span><span class="target">${strip(TARGET)}</span><span class="match" data-ok="${ok}">${ok ? '✓ matches' : '✗ differs'}</span></div>`;
}

// Section 1: the fragment anatomy and the try-it repair builder.
$('anatomy-bits').innerHTML = fragment(0, 2).map((bit, r) => `${r === 8 || r === 12 ? '<b></b>' : ''}<i class="${segment(r)}" data-on="${bit}"></i>`).join('');
let mine = [];
function renderTry() {
  renderStripe('stripe-try', mine, { interactive: true });
  const plan = planFromReads(mine);
  const wrong = plan.xor.filter((bit, r) => bit !== TARGET[r]).length;
  const verdict = !mine.length ? 'Nothing read yet.'
    : plan.repairs ? `A valid repair with ${plural(mine.length, 'read')}.${mine.length > OPTIMUM.reads.length ? ' Can you find a cheaper one?' : ' That is the cheapest possible.'}`
    : `${plural(mine.length, 'read')}; ${plural(wrong, 'bit')} still wrong.`;
  $('try-proof').innerHTML = `${proof(plan, { rows: false })}<p class="try-verdict" data-ok="${plan.repairs}" role="status">${verdict}</p>`;
  $('racks-key-try').textContent = 'Outlined fragments are read.';
}
$('stripe-try').addEventListener('click', event => {
  const button = event.target.closest('button.frag');
  if (!button) return;
  const rack = Number(button.dataset.rack), kind = Number(button.dataset.kind);
  const at = mine.findIndex(r => r.rack === rack && r.kind === kind);
  if (at >= 0) mine.splice(at, 1); else mine.push({ rack, kind });
  mine.sort((a, b) => a.rack - b.rack || a.kind - b.kind);
  renderTry();
  $('stripe-try').querySelector(`[data-rack="${rack}"][data-kind="${kind}"]`)?.focus();
});
$('try-best').addEventListener('click', () => { mine = [...OPTIMUM.reads]; renderTry(); });
$('try-clear').addEventListener('click', () => { mine = []; renderTry(); });
renderTry();

// Section 2: an animated scan of the first plans in index order.
let scanTimer = null, scanIndex = 0, scanValid = 0;
function stopScan() { clearTimeout(scanTimer); scanTimer = null; $('scan-run').textContent = 'Watch the first 48 plans'; }
function scanFrame() {
  const plan = replay(choicesOf(scanIndex++));
  if (plan.repairs) scanValid++;
  renderStripe('stripe-scan', plan.reads);
  $('scan-count').textContent = scanIndex;
  $('scan-proof').innerHTML = proof(plan, { label: 'Required' });
  $('scan-status').textContent = `${plural(plan.reads.length, 'read')}: ${plan.repairs ? 'a valid repair' : 'misses'}.`;
  if (scanIndex < 48) { scanTimer = setTimeout(scanFrame, reduceMotion() ? 40 : 140); return; }
  stopScan();
  $('scan-status').textContent = `The search tried 48 plans and found ${scanValid ? plural(scanValid, 'repair') : 'no repairs'}. Only ${validRepairs} of all 65,536 plans are repairs, and a plain search must try every plan to know which is cheapest.`;
}
$('scan-run').addEventListener('click', () => {
  if (scanTimer) { stopScan(); $('scan-status').textContent = 'Paused.'; return; }
  scanIndex = 0; scanValid = 0; $('scan-run').textContent = 'Pause'; scanFrame();
});
{
  const first = replay(choicesOf(0));
  renderStripe('stripe-scan', first.reads);
  $('scan-count').textContent = '0';
  $('scan-proof').innerHTML = proof(first, { label: 'Required' });
  $('scan-status').textContent = '';
  $('racks-key-scan').textContent = 'Outlined fragments are read in the current plan.';
}

// Scene 3: the three checks, run as soon as the page loads. Every card has
// the same shape: verdict, rationale, proof, cost bars.
const RATIONALE = {
  2: 'Seems safe: repair locally, keep global parity for emergencies.',
  1: 'Seems safe: one local parity per rack should do.',
  3: 'Seems safe: those fragments belong to another stripe.',
};
function compare(shortcutCost, best) {
  const width = cost => `${Math.max(8, 100 * cost / Math.max(shortcutCost, best))}%`;
  return `<div class="usage compare">
    <div><span>Best repair with the shortcut: <strong>${plural(shortcutCost, 'read')}</strong></span><span class="bar"><span class="${shortcutCost > best ? 'worse' : ''}" style="width:${width(shortcutCost)}"></span></span></div>
    <div><span>True minimum: <strong>${plural(best, 'read')}</strong></span><span class="bar"><span style="width:${width(best)}"></span></span></div></div>`;
}

const sessions = new CampaignSessionClient(), composer = new RepairClient();
window.addEventListener('pagehide', () => { stopScan(); sessions.close(); composer.close(); });
const checked = { full: null, safe: null, checkMs: 0 };

async function runChecks() {
  await sessions.ready();
  const full = (await composer.compose(compositionRequest())).result;
  const optimum = replay(full.local_labels.map(label => label.data));
  if (!optimum.repairs || optimum.reads.length !== OPTIMUM.reads.length) throw Error('the returned optimum does not replay');
  checked.full = full;
  const cards = [], used = new Map();
  let refuted = 0;
  for (const shortcut of SHORTCUTS) {
    const id = `shortcut-${shortcut.kind}-${crypto.randomUUID()}`;
    const spec = campaignSpec(shortcut.kind);
    await sessions.create(id, spec);
    const started = performance.now();
    const check = (await sessions.apply(id, { command: 'Check', budget: CHECK_BUDGET })).response.transition;
    const checkMs = performance.now() - started;
    checked.checkMs += checkMs;
    const kept = (await composer.compose(compositionRequest(label => !label.values[shortcut.kind]))).result;
    let tag, verdict, caption, shown, note = '';
    if (check.outcome === 'Refuted') {
      refuted++;
      const witness = replay(check.snapshot.refutation.choices.map(index => LABELS[index].values));
      if (!witness.repairs || !witness.reads.some(r => r.kind === shortcut.kind)) throw Error('a counterexample does not replay');
      // The cheapest repair is the most telling counterexample when the shortcut forbids it.
      const cheapestForbidden = optimum.reads.some(r => r.kind === shortcut.kind);
      shown = cheapestForbidden ? optimum : witness;
      const shared = used.get(planKey(shown));
      used.set(planKey(shown), shortcut.title.toLowerCase());
      if (shared) note = `<p class="scene-note">The same repair also refutes “${shared}”.</p>`;
      tag = '<b class="tag refuted">Refuted</b>';
      verdict = kept.cost > full.cost
        ? `It loses the cheapest repair, so a repair takes ${kept.cost} reads instead of ${full.cost}.`
        : 'It loses a valid repair, although not the cheapest one here.';
      caption = cheapestForbidden ? 'The cheapest repair, which it forbids' : 'A valid repair it forbids';
    } else if (check.outcome === 'Admitted') {
      const solved = (await sessions.apply(id, { command: 'Execute' })).response.transition.snapshot.result;
      shown = replay(solved.local_labels);
      if (!shown.repairs || solved.coverage !== 'CompleteFiniteProblem' || solved.cost !== full.cost) throw Error('the proved-safe solve does not cover the full problem');
      checked.safe = { kind: shortcut.kind, parameters: spec.initial_candidate.parameters, solved, checkMs };
      tag = '<b class="tag admitted">Proved safe</b>';
      verdict = `Every valid repair survives: ${count(PLANS)} plans become ${count(solved.retained_labels ** RACKS)}, with the same ${solved.cost}-read answer.`;
      caption = 'The cheapest repair, still allowed';
    } else {
      cards.push(`<article class="check"><h3><b class="tag">Not checked</b> ${shortcut.title}</h3><p class="verdict">The check did not finish, so the shortcut is not used.</p></article>`);
      continue;
    }
    cards.push(`<article class="check" data-outcome="${check.outcome}">
      <div><h3>${tag} ${shortcut.title}</h3>
      <p class="verdict">${verdict}</p>
      <p class="why">${RATIONALE[shortcut.kind] ?? shortcut.why}</p>
      ${compare(kept.cost, full.cost)}</div>
      <div><p class="proof-caption">${caption}: ${shown.reads.map(shortName).join(' + ')}</p>
      ${proof(shown)}${note}</div>
    </article>`);
    $('checks').innerHTML = cards.join('');
  }
  $('fig-verdicts').textContent = `${refuted} of ${SHORTCUTS.length}`;
  $('fig-check').textContent = `${Math.round(checked.checkMs)} ms`;
  $('check-status').textContent = `Each was checked against all ${count(PLANS)} plans.`;
}

// The proposals: each is a button that shows on the stripe what its check found.
const FROM = { structure: 'Seen in the stripe', given: 'The starting rule', proposed: 'Proposed by Ergodis' };
const proposals = [];
function showProposal(at) {
  const { kind, safe, lost } = proposals[at];
  for (const button of $('proposals').querySelectorAll('button')) button.setAttribute('aria-pressed', String(Number(button.dataset.at) === at));
  renderStripe('stripe-propose', safe ? OPTIMUM.reads : lost.reads, { excluded: kind });
  $('racks-key-propose').textContent = safe
    ? `Without ${KINDS[kind].key}, every repair is still there. The cheapest is outlined.`
    : `The outlined repair needs ${KINDS[kind].key}, so skipping ${KINDS[kind].key} would lose it.`;
}
$('proposals').addEventListener('click', event => {
  const button = event.target.closest('button[data-at]');
  if (button) showProposal(Number(button.dataset.at));
});
$('propose-run').addEventListener('click', async () => {
  $('propose-run').disabled = true;
  proposals.length = 0; $('proposals').innerHTML = '';
  $('propose-status').textContent = 'Checking the first proposal…';
  delete document.documentElement.dataset.proposed;
  try {
    await proposeShortcuts(sessions, async step => {
      proposals.push(step);
      const at = proposals.length - 1, key = KINDS[step.kind].key;
      $('proposals').insertAdjacentHTML('beforeend', `<li><button type="button" data-at="${at}"><b class="tag ${step.safe ? 'admitted' : 'refuted'}">${step.safe ? 'Kept' : 'Discarded'}</b><strong>Skip ${key}</strong><span>${FROM[step.from]}</span><span>${step.safe ? `All ${validRepairs} repairs survive in ${count(step.plans)} plans` : `Loses a ${step.lost.reads.length}-read repair`}</span></button></li>`);
      showProposal(at);
      await sleep(reduceMotion() ? 30 : 700);
    });
    const kept = proposals.filter(p => p.safe).length;
    $('propose-status').textContent = `Ergodis kept ${kept} of ${proposals.length} proposals. Select one to see what its check found.`;
    document.documentElement.dataset.proposed = 'true';
  } catch (error) {
    $('propose-status').textContent = `Could not finish: ${error.message}.`;
  } finally { $('propose-run').textContent = 'Propose again'; $('propose-run').disabled = false; }
});
renderStripe('stripe-propose', []);

// Scene 5: shrink the representation, compile, then race.
function analyze(coordinate, value) {
  const labels = LABELS.filter(label => label.values[coordinate] === value);
  const rows = TARGET.map((_, row) => ({ row, keep: COLUMNS.some(columns => labels.some(label => label.values.reduce((bit, read, kind) => bit ^ (read ? columns[kind][row] : 0), 0))) }));
  return { labels, rows, active: rows.filter(r => r.keep).map(r => r.row) };
}

function renderRepresentation() {
  $('representation-count').textContent = `${ROWS} bits`;
  $('representation-bits').innerHTML = TARGET.map((_, r) => `<i class="representation-bit ${segment(r)}" data-row="${r}" title="${rowName(r)}"></i>`).join('');
}
renderRepresentation();
renderStripe('stripe-compile', []);
const markDropped = active => document.querySelectorAll('#stripe-compile .strip').forEach(s => s.querySelectorAll('i').forEach((bit, r) => bit.classList.toggle('dropped', !active.includes(r))));

async function animateShrink(analysis) {
  renderRepresentation();
  for (const { row, keep } of analysis.rows) {
    document.querySelectorAll('#stripe-compile .strip').forEach(s => s.querySelectorAll('i').forEach((bit, r) => {
      bit.classList.toggle('inspecting', r === row);
      if (r === row && !keep) bit.classList.add('dropped');
    }));
    const marker = $('representation-bits').querySelector(`[data-row="${row}"]`);
    $('representation-bits').querySelectorAll('.inspecting').forEach(b => b.classList.remove('inspecting'));
    marker.classList.add('inspecting');
    if (!keep) marker.classList.add('dropped');
    $('representation-count').textContent = `${$('representation-bits').querySelectorAll('.representation-bit:not(.dropped)').length} bits`;
    $('shrink-caption').textContent = `${rowName(row)}: ${keep ? 'kept' : 'always zero, dropped'}.`;
    await sleep(reduceMotion() ? 30 : 220);
  }
  $('representation-bits').querySelectorAll('.inspecting').forEach(b => b.classList.remove('inspecting'));
  document.querySelectorAll('#stripe-compile .inspecting').forEach(b => b.classList.remove('inspecting'));
  $('shrink-caption').textContent = `${ROWS} → ${analysis.active.length} tracked bits: a table of ${count(2 ** analysis.active.length)} XOR patterns instead of ${count(2 ** ROWS)}.`;
  return true;
}

let kernel = null, kernelLayer = 'program';
async function compileKernel(analysis, safe) {
  const started = performance.now();
  const { coordinate, value } = safe.parameters;
  const pack = bits => analysis.active.reduce((mask, row, i) => mask | (bits[row] << i), 0);
  const input = { schema: 'labelled-composition.v1', field: { kind: 'prime', order: 2 },
    inner: { rows: KINDS.length, cols: 1, entries: analysis.labels.map(label => ({ label: label.values, cost: label.cost })) },
    outer_blocks: COLUMNS.map(columns => ({ rows: ROWS, cols: KINDS.length, data: TARGET.flatMap((_, row) => columns.map(bits => bits[row])) })) };
  const { emitted } = await compileComposition(input);
  if (emitted.active_rows.join(',') !== analysis.active.join(',')) throw Error('the compiled bit layout differs from the shrink step');
  const costs = new Uint32Array(emitted.costs);
  // Every pattern of lost bits: the compiled minimum must equal an exhaustive search over all plans.
  const best = new Uint32Array(256).fill(0xffffffff);
  for (let i = 0; i < PLANS; i++) {
    let xor = 0, cost = 0, allowed = true;
    for (let rack = 0; rack < RACKS; rack++) { const l = (i >> (4 * rack)) & 15; xor ^= masks[rack][l]; cost += LABELS[l].cost; if (LABELS[l].values[coordinate] !== value) allowed = false; }
    if (xor >>> 8) continue;
    if (!allowed) throw Error('the banned fragments appear in a repair');
    best[xor] = Math.min(best[xor], cost);
  }
  for (let q = 0; q < 256; q++) {
    const bits = TARGET.map((_, r) => r < 8 ? (q >> r) & 1 : 0);
    if (costs[pack(bits)] !== best[q]) throw Error('the compiled table disagrees with exhaustive search');
  }
  const instance = await WebAssembly.instantiate(await WebAssembly.compile(new Uint8Array(emitted.wasm)));
  const solve = query => {
    const key = pack(query), cost = instance.exports.cost(key) >>> 0, encoded = instance.exports.plan(key) >>> 0;
    const plan = replay(Array.from({ length: RACKS }, (_, rack) => LABELS[(encoded >> (4 * rack)) & 15].values));
    if (!plan.xor.every((bit, r) => bit === query[r]) || cost !== plan.reads.length) throw Error('a compiled plan does not replay');
    return { ...plan, cost, key, encoded };
  };
  const answer = solve(TARGET);
  if (answer.cost !== safe.solved.cost) throw Error('the compiled minimum differs from the exact solve');
  return { solve, answer, wat: emitted.wat, mlir: emitted.mlir, active: analysis.active, compileMs: performance.now() - started };
}

function renderKernel() {
  if (!kernel) return;
  document.querySelectorAll('[data-layer]').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.layer === kernelLayer)));
  const view = $('kernel-view'), a = kernel.answer;
  if (kernelLayer === 'program') {
    view.innerHTML = `<div class="kernel-program">
      <div><span>The 9 tracked lost bits</span><code>${kernel.active.map(r => TARGET[r]).join('')}</code></div>
      <div><span>Packed into a key</span><code>${a.key}</code></div>
      <div><span>Two table loads</span><code>cost[${a.key}] = ${a.cost}</code><code>plan[${a.key}] = 0x${a.encoded.toString(16)}</code></div>
      <div class="kernel-answer"><span>Repair, replayed on the stripe</span><strong>${plural(a.cost, 'read')}</strong><small>${a.reads.map(shortName).join(' + ')}</small></div>
    </div>`;
  } else {
    view.innerHTML = `<p class="scene-note">${kernelLayer === 'wasm' ? 'The module your browser just ran; its data segment holds the cost and plan tables.' : 'The same tables lowered to MLIR, for native compilation through LLVM.'}</p><pre tabindex="0" class="code"></pre>`;
    view.querySelector('pre').innerHTML = kernelLayer === 'wasm' ? highlight(kernel.wat, 'wat') : highlight(kernel.mlir, 'mlir');
  }
}
document.querySelectorAll('[data-layer]').forEach(b => b.addEventListener('click', () => { kernelLayer = b.dataset.layer; renderKernel(); }));

async function race() {
  $('race-run').disabled = true;
  const runs = [];
  for (let i = 0; i < 5; i++) runs.push((await composer.compose(compositionRequest())).solve_ms);
  const unprepared = runs.sort((x, y) => x - y)[2];
  const reps = 2000, t0 = performance.now();
  for (let i = 0; i < reps; i++) kernel.solve(TARGET);
  const prepared = (performance.now() - t0) / reps;
  const top = Math.max(unprepared, prepared);
  $('race-unprepared').textContent = ms(unprepared);
  $('race-prepared').textContent = ms(prepared);
  $('bar-unprepared').style.width = `${100 * unprepared / top}%`;
  $('bar-prepared').style.width = `${Math.max(0.5, 100 * prepared / top)}%`;
  const prep = checked.checkMs + kernel.compileMs, saving = unprepared - prepared;
  $('race-note').textContent = `Both give the same ${kernel.answer.cost}-read repair. The checks and the compile took ${ms(prep)}${saving > 0 ? `, which pays for itself after about ${count(Math.ceil(prep / saving))} failures on this stripe` : ''}. The time from scratch includes converting the problem and the answer for the solver.`;
  $('race').hidden = false;
  $('race-run').disabled = false;
}

let compiling = false;
$('compile-run').addEventListener('click', async () => {
  if (compiling || !checked.safe) return;
  compiling = true; $('compile-run').disabled = true;
  try {
    const { coordinate, value } = checked.safe.parameters;
    const analysis = analyze(coordinate, value);
    renderStripe('stripe-compile', [], { excluded: coordinate });
    $('racks-key-compile').textContent = 'The outlined bit column is being inspected.';
    $('compile-status').textContent = '';
    await animateShrink(analysis);
    $('compile-status').textContent = 'Compiling to WebAssembly…';
    kernel = await compileKernel(analysis, checked.safe);
    renderStripe('stripe-compile', kernel.answer.reads, { excluded: coordinate });
    markDropped(analysis.active);
    $('racks-key-compile').textContent = 'Outlined: the repair the compiled table returns. Struck bits are no longer tracked.';
    $('compile-status').textContent = `Compiled in ${ms(kernel.compileMs)}. Racing…`;
    renderKernel();
    await race();
    $('compile-status').textContent = `Compiled in ${ms(kernel.compileMs)}; the table matches an exhaustive search for all 256 lost-bit patterns.`;
    $('compile-run').hidden = true; $('race-run').hidden = false;
    document.documentElement.dataset.compiled = 'true';
  } catch (error) {
    $('compile-status').textContent = `Could not compile: ${error.message}.`;
  } finally { compiling = false; $('compile-run').disabled = !!kernel; }
});
$('race-run').addEventListener('click', () => { if (kernel) race(); });

try {
  await runChecks();
  $('compile-status').textContent = '';
  $('propose-status').textContent = '';
  $('propose-run').disabled = false;
  $('compile-run').disabled = !checked.safe;
  if (checked.safe) {
    renderStripe('stripe-compile', [], { excluded: checked.safe.kind });
    $('racks-key-compile').textContent = '× marks the banned fragments.';
  }
  document.documentElement.dataset.ready = 'true';
} catch (error) {
  $('check-status').textContent = `Could not check the shortcuts: ${error.message}.`;
  $('propose-status').textContent = 'The checks above did not finish.';
}
