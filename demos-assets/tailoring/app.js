// What a tailored search can still answer: one ledger of questions against
// four levels of the four-rack stripe. The visitor picks the shortcut applied
// at level 2 and what the level 4 table is prepared for; each cell's mark is
// derived from what that level's representation keeps. Exact solves run in the
// core repair worker, shortcut checks in the core campaign session, and the
// fewest-reads table comes from the composition compiler when it fits; the
// other tables, listing and replay are page logic.
import { CampaignSessionClient } from '/ergodis/core/session-client.js';
import { RepairClient } from '/ergodis/core/repair-model.js';
import { CHECK_BUDGET, KINDS, LABELS, LOST_BLOCK, PLANS, RACKS, SHORTCUTS, campaignSpec, compositionRequest, fragment, replay } from '/ergodis/core/shortcut-model.js';
import { compileComposition } from '/ergodis/shortcut-alt-assets/compiler-client.js';

const $ = id => document.getElementById(id);
const ROWS = 13, G = 2, N = 3, NO_REPAIR = 0xffffffff;
const count = n => Number(n).toLocaleString('en-US');
const plural = (n, word) => `${count(n)} ${word}${n === 1 ? '' : 's'}`;
const time = v => v < 0.001 ? `${(v * 1e6).toFixed(0)} ns` : v < 0.1 ? `${(v * 1000).toFixed(v < 0.01 ? 2 : 1)} µs` : v < 10 ? `${v.toFixed(2)} ms` : `${Math.round(v)} ms`;
const bytes = n => n < 1024 ? `${n} bytes` : `${(n / 1024).toFixed(1)} KB`;
const median = xs => [...xs].sort((a, b) => a - b)[xs.length >> 1];
const bitsText = bits => bits.slice(0, 8).join('');
const toMask = bits => bits.reduce((m, b, r) => m | (b << r), 0);
const WORDS = ['Zero', 'One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven', 'Eight', 'Nine', 'Ten', 'Eleven', 'Twelve', 'Thirteen'];

// The questions' targets and cost settings.
const BLOCK = [...LOST_BLOCK, 0, 0, 0, 0, 0];
const blockOf = bits8 => [...bits8, 0, 0, 0, 0, 0];
const NEIGHBOUR_RACK = 1, NEIGHBOUR_ROW = 8 + NEIGHBOUR_RACK;
const BLOCK_AND_NEIGHBOUR = BLOCK.map((b, r) => r === NEIGHBOUR_ROW ? 1 : b);
const UNIT = values => values.reduce((a, b) => a + b, 0);
const G3 = values => UNIT(values) + 2 * values[G];
const perKind = cost => KINDS.map((_, kind) => cost(KINDS.map((_, k) => k === kind ? 1 : 0)));
let otherPattern = [1, 1, 1, 0, 1, 1, 0, 0];
// The plan question 6 asks about: the cheapest repair plus rack 2's neighbour parity.
const ASKED_PLAN = Array.from({ length: RACKS }, (_, rack) => [0, 0, rack === 1 || rack === 3 ? 1 : 0, rack === 1 ? 1 : 0]);
const ASKED_INDEX = ASKED_PLAN.reduce((i, values, rack) => i | (LABELS.findIndex(l => l.values.join() === values.join()) << (4 * rack)), 0);

// Fragment and per-rack choice masks over the 13 bits; a plan index holds one label index per rack in 4 bits.
const fragMask = Array.from({ length: RACKS }, (_, rack) => KINDS.map((_, kind) => toMask(fragment(rack, kind))));
const choiceMask = fragMask.map(f => LABELS.map(label => label.values.reduce((m, read, kind) => read ? m ^ f[kind] : m, 0)));
const labelAt = (i, rack) => (i >> (4 * rack)) & 15;
const planXor = (i, masks = choiceMask) => masks.reduce((x, m, rack) => x ^ m[labelAt(i, rack)], 0);
const planReplay = i => replay(Array.from({ length: RACKS }, (_, rack) => LABELS[labelAt(i, rack)].values));
const planCounts = i => KINDS.map((_, kind) => Array.from({ length: RACKS }, (_, rack) => LABELS[labelAt(i, rack)].values[kind]).reduce((a, b) => a + b, 0));

const kindName = kind => KINDS[kind].name.toLowerCase();
function describe(reads) {
  const byKind = KINDS.map((_, kind) => reads.filter(r => r.kind === kind).map(r => r.rack + 1));
  const racks = list => list.length === 1 ? `rack ${list[0]}` : `racks ${list.slice(0, -1).join(', ')} and ${list.at(-1)}`;
  return byKind.map((list, kind) => list.length ? `${kindName(kind)} on ${racks(list)}` : '').filter(Boolean).join('; ');
}
const costOf = (reads, cost) => { const c = perKind(cost); return reads.reduce((a, r) => a + c[r.kind], 0); };
const planKey = plan => plan.reads.map(r => `${r.rack}${r.kind}`).join('.');

// The shortcut applied at level 2, and what it lets level 3 drop.
const SHORTCUT_ORDER = [N, G, 1];
function shortcutState(kind) {
  const keep = label => !label.values[kind];
  const allowed = LABELS.map((_, i) => i).filter(i => keep(LABELS[i]));
  // Rows some allowed choice can still set; every other row is always zero once the shortcut holds.
  const active = Array.from({ length: ROWS }, (_, r) => r).filter(r => choiceMask.some(masks => allowed.some(i => (masks[i] >> r) & 1)));
  const project = mask => active.reduce((key, row, i) => key | (((mask >> row) & 1) << i), 0);
  const plans = [];
  for (let i = 0; i < PLANS; i++) if ([0, 1, 2, 3].every(rack => keep(LABELS[labelAt(i, rack)]))) plans.push(i);
  return { kind, title: SHORTCUTS.find(s => s.kind === kind).title, keep, allowed, active, project,
    dropped: Array.from({ length: ROWS }, (_, r) => r).filter(r => !active.includes(r)),
    masks: choiceMask.map(masks => masks.map(project)), plans, check: null };
}
const STATES = new Map(SHORTCUT_ORDER.map(kind => [kind, shortcutState(kind)]));
let S = STATES.get(N);
let TARGET = 'fewest';
const trusted = () => S.check && S.check.outcome !== 'Admitted';

const levelName = li => ['Original', 'Shortcut', `${WORDS[S.active.length]} bits`, 'Compiled table'][li];
const levelShort = li => ['Original', 'Shortcut', `${WORDS[S.active.length]} bits`, 'Table'][li];
function droppedText() {
  if (!S.dropped.length) return 'This shortcut leaves every bit able to change, so nothing can be dropped; this level is the same as level 2.';
  const block = S.dropped.filter(r => r < 8), neighbours = S.dropped.filter(r => r >= 8 && r < 12), check = S.dropped.includes(12);
  const parts = [
    block.length ? `lost-block bit${block.length > 1 ? 's' : ''} ${block.map(r => r + 1).join(' and ')}` : '',
    neighbours.length === 4 ? 'the four neighbour bits' : neighbours.length ? `${neighbours.length} neighbour bits` : '',
    check ? 'the global check bit' : ''].filter(Boolean);
  const many = S.dropped.length > 1, text = parts.join(' and ');
  const tail = block.length ? `; no lost block with ${block.length > 1 ? 'those bits' : 'that bit'} set can be rebuilt here` : '';
  return `${text[0].toUpperCase()}${text.slice(1)} ${many ? 'are' : 'is'} always zero now, so the solver stops tracking ${many ? 'them' : 'it'}${tail}.`;
}

// Engines.
const composer = new RepairClient(), sessions = new CampaignSessionClient();
window.addEventListener('pagehide', () => { composer.close(); sessions.close(); });

/** Exact solve at level 1, 2 or 3: the composition solver over that level's choices and bits. */
async function solve(level, target, cost = UNIT) {
  const request = compositionRequest(level === 1 ? () => true : S.keep);
  for (const entry of request.inner.entries) entry.cost = cost(entry.label.data);
  request.target.data = [...target];
  if (level === 3) {
    if (target.some((bit, r) => bit && !S.active.includes(r))) throw Error('this level cannot express the target');
    for (const block of request.outer_blocks) { block.data = S.active.flatMap(r => block.data.slice(r * KINDS.length, (r + 1) * KINDS.length)); block.rows = S.active.length; }
    request.target = { rows: S.active.length, cols: 1, data: S.active.map(r => target[r]) };
  }
  const runs = [];
  for (let i = 0; i < 3; i++) runs.push(await composer.compose(request));
  const { result } = runs[0];
  if (!result.feasible) return { clock_scope: 'clock includes JSON', feasible: false, ms: median(runs.map(r => r.solve_ms)), steps: result.transitions_examined };
  const plan = replay(result.local_labels.map(label => label.data));
  if (plan.xor.some((bit, r) => bit !== target[r]) || costOf(plan.reads, cost) !== result.cost) throw Error('a returned repair does not replay on the stripe');
  return { clock_scope: 'clock includes JSON', feasible: true, cost: result.cost, plan, ms: median(runs.map(r => r.solve_ms)), steps: result.transitions_examined };
}

/** Every repair a level holds, cheapest first, by listing its plans. */
function list(level, target) {
  const plans = level === 1 ? null : S.plans, masks = level === 3 ? S.masks : choiceMask;
  const want = level === 3 ? S.project(toMask(target)) : toMask(target);
  const total = plans ? plans.length : PLANS;
  const started = performance.now(), found = [];
  for (let n = 0; n < total; n++) {
    const i = plans ? plans[n] : n;
    let xor = 0, cost = 0;
    for (let rack = 0; rack < RACKS; rack++) { const l = labelAt(i, rack); xor ^= masks[rack][l]; cost += LABELS[l].cost; }
    if (xor === want) found.push({ i, cost });
  }
  const ms = performance.now() - started;
  found.sort((a, b) => a.cost - b.cost || a.i - b.i);
  const repairs = found.map(({ i }) => planReplay(i));
  if (repairs.some(p => p.xor.some((bit, r) => bit !== target[r]))) throw Error('a listed repair does not replay on the stripe');
  return { repairs, ms, steps: total };
}

/** The shortcut check for one lost block and cost setting. */
async function check(kind, target, cost = UNIT) {
  await sessions.ready();
  const spec = campaignSpec(kind);
  spec.problem.target = [...target];
  spec.problem.labels = LABELS.map(({ values }) => ({ values, cost: cost(values) }));
  const id = `tailoring-${crypto.randomUUID()}`;
  await sessions.create(id, spec);
  const started = performance.now();
  const transition = (await sessions.apply(id, { command: 'Check', budget: CHECK_BUDGET })).response.transition;
  const ms = performance.now() - started;
  let counter = null;
  if (transition.outcome === 'Refuted') {
    counter = replay(transition.snapshot.refutation.choices.map(index => LABELS[index].values));
    if (!counter.repairs || !counter.reads.some(r => r.kind === kind)) throw Error('a counterexample does not replay');
  }
  return { outcome: transition.outcome, ms, steps: PLANS, counter };
}
async function checkedSafe(target, cost) {
  const c = await check(S.kind, target, cost);
  if (c.outcome !== 'Admitted') throw Error('the shortcut was not proved safe for this question');
  return c;
}

// Level 4 tables. Every variant is keyed by the level 3 bits and checked against exhaustive search.
function exhaustive(cost) {
  const keys = 1 << S.active.length, best = new Uint32Array(keys).fill(NO_REPAIR);
  const c = perKind(cost);
  for (const i of S.plans) {
    const key = S.project(planXor(i)), v = planCounts(i).reduce((a, n, k) => a + n * c[k], 0);
    if (v < best[key]) best[key] = v;
  }
  return best;
}
function timed(fn) {
  const reps = 50000, t0 = performance.now();
  let sink = 0;
  for (let i = 0; i < reps; i++) sink ^= fn();
  return { ms: (performance.now() - t0) / reps, sink };
}

async function compileFewest(cost) {
  const started = performance.now();
  const kept = LABELS.filter(S.keep);
  const input = { schema: 'labelled-composition.v1', field: { kind: 'prime', order: 2 },
    inner: { rows: KINDS.length, cols: 1, entries: kept.map(label => ({ label: label.values, cost: cost(label.values) })) },
    outer_blocks: Array.from({ length: RACKS }, (_, rack) => ({ rows: ROWS, cols: KINDS.length, data: BLOCK.flatMap((_, row) => KINDS.map((_, kind) => fragment(rack, kind)[row])) })) };
  let emitted;
  try { ({ emitted } = await compileComposition(input)); }
  catch (error) {
    if (S.active.length <= 12) throw error;
    return pageFewest(cost, started, `The Ergodis compiler refused this table: its tables hold at most 12 tracked bits and this one needs ${S.active.length}, so this page built it from every plan.`);
  }
  if (emitted.active_rows.join(',') !== S.active.join(',')) throw Error('the compiled bit layout differs from the level 3 state');
  const costs = new Uint32Array(emitted.costs), best = exhaustive(cost);
  for (let key = 0; key < best.length; key++) if (costs[key] !== best[key]) throw Error('the compiled table disagrees with exhaustive search');
  if (!trusted()) originalCheck(costs, cost);
  const exports = (await WebAssembly.instantiate(await WebAssembly.compile(new Uint8Array(emitted.wasm)))).exports;
  return { target: 'fewest', builtBy: 'ergodis', cost, entries: costs.length, bytes: costs.length * 8, ms: performance.now() - started,
    lookup(target) {
      const key = S.project(toMask(target));
      const { ms } = timed(() => exports.cost(key) ^ exports.plan(key));
      const c = exports.cost(key) >>> 0;
      return { cost: c, plans: c === NO_REPAIR ? [] : [exports.plan(key) >>> 0], ms, steps: '2 table loads' };
    } };
}
// The proved-safe case also matches the original problem for all 256 lost-bit patterns.
function originalCheck(costs, cost) {
  const c = perKind(cost), best = new Uint32Array(256).fill(NO_REPAIR);
  for (let i = 0; i < PLANS; i++) {
    const xor = planXor(i);
    if (xor >>> 8) continue;
    if (![0, 1, 2, 3].every(rack => S.keep(LABELS[labelAt(i, rack)]))) throw Error('a repair reads the banned fragments');
    best[xor] = Math.min(best[xor], planCounts(i).reduce((a, n, k) => a + n * c[k], 0));
  }
  for (let q = 0; q < 256; q++) if (costs[S.project(q)] !== best[q]) throw Error('the table disagrees with the original problem');
}
function pageFewest(cost, started = performance.now(), note = '') {
  const keys = 1 << S.active.length, c = perKind(cost);
  const costs = new Uint32Array(keys).fill(NO_REPAIR), plans = new Uint32Array(keys);
  for (const i of S.plans) {
    const key = S.project(planXor(i)), v = planCounts(i).reduce((a, n, k) => a + n * c[k], 0);
    if (v < costs[key]) { costs[key] = v; plans[key] = i; }
  }
  const best = exhaustive(cost);
  for (let key = 0; key < keys; key++) if (costs[key] !== best[key]) throw Error('the table disagrees with exhaustive search');
  if (!trusted()) originalCheck(costs, cost);
  return { target: 'fewest', builtBy: 'page', note, cost, entries: keys, bytes: costs.byteLength + plans.byteLength, ms: performance.now() - started,
    lookup(target) {
      const key = S.project(toMask(target));
      const { ms } = timed(() => costs[key] ^ plans[key]);
      return { cost: costs[key], plans: costs[key] === NO_REPAIR ? [] : [plans[key]], ms, steps: '2 table loads' };
    } };
}
function pageAll(cost) {
  const started = performance.now(), keys = 1 << S.active.length, c = perKind(cost);
  const buckets = Array.from({ length: keys }, () => []);
  for (const i of S.plans) buckets[S.project(planXor(i))].push({ i, v: planCounts(i).reduce((a, n, k) => a + n * c[k], 0) });
  const costs = new Uint32Array(keys).fill(NO_REPAIR), offsets = new Uint32Array(keys + 1), pool = [];
  buckets.forEach((plans, key) => {
    offsets[key] = pool.length;
    if (!plans.length) return;
    const least = Math.min(...plans.map(p => p.v));
    costs[key] = least;
    for (const p of plans) if (p.v === least) pool.push(p.i);
  });
  offsets[keys] = pool.length;
  const plans = Uint16Array.from(pool), best = exhaustive(cost);
  for (let key = 0; key < keys; key++) if (costs[key] !== best[key]) throw Error('the table disagrees with exhaustive search');
  if (!trusted()) originalCheck(costs, cost);
  return { target: 'all', builtBy: 'page', cost, entries: keys, stored: plans.length, bytes: costs.byteLength + offsets.byteLength + plans.byteLength, ms: performance.now() - started,
    lookup(target) {
      const key = S.project(toMask(target)), from = offsets[key], to = offsets[key + 1];
      const { ms } = timed(() => { let s = costs[key]; for (let j = offsets[key]; j < offsets[key + 1]; j++) s ^= plans[j]; return s; });
      return { cost: costs[key], plans: Array.from(plans.subarray(from, to)), ms, steps: `${3 + to - from} table loads` };
    } };
}
function pageCosts() {
  const started = performance.now(), keys = 1 << S.active.length;
  const buckets = Array.from({ length: keys }, () => new Map());
  for (const i of S.plans) {
    const counts = planCounts(i), bucket = buckets[S.project(planXor(i))], id = counts.join();
    if (!bucket.has(id)) bucket.set(id, { i, counts });
  }
  const offsets = new Uint32Array(keys + 1), counts = [], plans = [];
  buckets.forEach((bucket, key) => {
    offsets[key] = plans.length;
    const all = [...bucket.values()];
    // Keep a count vector unless another one is no larger on every kind.
    for (const a of all) if (!all.some(b => b !== a && b.counts.every((n, k) => n <= a.counts[k]))) { counts.push(...a.counts); plans.push(a.i); }
  });
  offsets[keys] = plans.length;
  const vectors = Uint8Array.from(counts), planIds = Uint16Array.from(plans);
  const minimise = (key, c) => {
    let least = NO_REPAIR, at = -1;
    for (let j = offsets[key]; j < offsets[key + 1]; j++) {
      const v = vectors[4 * j] * c[0] + vectors[4 * j + 1] * c[1] + vectors[4 * j + 2] * c[2] + vectors[4 * j + 3] * c[3];
      if (v < least) { least = v; at = j; }
    }
    return { least, at };
  };
  for (const cost of [UNIT, G3]) {
    const best = exhaustive(cost), c = perKind(cost);
    for (let key = 0; key < keys; key++) if (minimise(key, c).least !== best[key]) throw Error('the table disagrees with exhaustive search');
  }
  return { target: 'costs', builtBy: 'page', cost: null, entries: keys, stored: planIds.length, bytes: offsets.byteLength + vectors.byteLength + planIds.byteLength, ms: performance.now() - started,
    lookup(target, cost = UNIT) {
      const key = S.project(toMask(target)), c = perKind(cost);
      const { ms } = timed(() => minimise(key, c).least);
      const { least, at } = minimise(key, c);
      return { cost: least, plans: at < 0 ? [] : [planIds[at]], ms, steps: `${offsets[key + 1] - offsets[key]} cost sums` };
    } };
}
async function buildTable(target, cost = UNIT) {
  if (target === 'fewest') return compileFewest(cost);
  if (target === 'all') return pageAll(cost);
  return pageCosts();
}
const tables = new Map();
async function tableFor(cost = UNIT) {
  const key = `${S.kind}:${TARGET}:${TARGET === 'costs' ? '' : cost === UNIT ? 'unit' : 'g3'}`;
  if (!tables.has(key)) tables.set(key, await buildTable(TARGET, cost));
  return tables.get(key);
}
/** One lookup, with every returned plan replayed on the stripe. */
function looked(table, target, cost = UNIT) {
  const r = table.lookup(target, cost);
  const plans = r.plans.map(planReplay);
  if (plans.some(p => p.xor.some((bit, row) => bit !== target[row]) || costOf(p.reads, cost) !== r.cost)) throw Error('a table plan does not replay on the stripe');
  return { ...r, feasible: r.cost !== NO_REPAIR, plans };
}

// Answers as text; `value` is what is compared with the original problem.
const repairText = (feasible, plan, cost, c) => !feasible ? 'No repair' : `${plural(plan.reads.length, 'read')}${cost === UNIT ? '' : `, cost ${c}`}`;
const answered = (short, answer, detail, costLine, ms, value) => ({ short, answer, detail, costLine, ms, value: String(value) });

async function solved(level, target, cost = UNIT) {
  const r = await solve(level, target, cost);
  const text = repairText(r.feasible, r.plan, cost, r.cost);
  return answered(text, text, r.feasible ? `${describe(r.plan.reads)}.` : '', `${time(r.ms)} · ${plural(r.steps, 'solver step')}`, r.ms, r.feasible ? r.cost : 'none');
}
async function rebuiltSolve(level, target, cost, why) {
  const c = await checkedSafe(target, cost);
  const r = await solve(level, target, cost);
  const text = repairText(r.feasible, r.plan, cost, r.cost);
  return answered(text, text, `${describe(r.plan.reads)}. ${why}`,
    `check ${time(c.ms)} over ${count(c.steps)} plans, then solve ${time(r.ms)} · ${plural(r.steps, 'solver step')}`, c.ms + r.ms, r.cost);
}
async function lookedUp(target) {
  const r = looked(await tableFor(UNIT), target);
  const text = repairText(r.feasible, r.plans[0], UNIT, r.cost);
  return answered(text, text, r.feasible ? `${describe(r.plans[0].reads)}.` : '', `${time(r.ms)} · ${r.steps}`, r.ms, r.feasible ? r.cost : 'none');
}
const cheapestValue = (least, ties) => `${least}|${ties.map(planKey).sort().join(',')}`;
function cheapestAll(level) {
  const r = list(level, BLOCK), least = r.repairs[0].reads.length, ties = r.repairs.filter(p => p.reads.length === least);
  const other = list(level, blockOf(otherPattern)), otherLeast = other.repairs[0]?.reads.length, otherTies = other.repairs.filter(p => p.reads.length === otherLeast);
  const tieNote = otherTies.length > 1
    ? ` For the lost bits ${bitsText(otherPattern)} in question 2, ${otherTies.length} repairs tie at ${plural(otherLeast, 'read')}: ${otherTies.map(p => describe(p.reads)).join(' / ')}.`
    : otherTies.length ? ` The lost bits ${bitsText(otherPattern)} in question 2 also have a single cheapest repair.` : '';
  return answered(`${ties.length} of ${r.repairs.length}`, `${ties.length === 1 ? 'Exactly one' : count(ties.length)} of ${count(r.repairs.length)} valid repairs`,
    `${ties.map(p => describe(p.reads)).join(' / ')}, at ${plural(least, 'read')}.${tieNote}`, `${time(r.ms)} · ${plural(r.steps, 'plan')} listed`, r.ms, cheapestValue(least, ties));
}
async function cheapestFromTable() {
  const r = looked(await tableFor(UNIT), BLOCK);
  return answered(`${r.plans.length} cheapest`, `${r.plans.length === 1 ? 'Exactly one' : count(r.plans.length)} cheapest ${r.plans.length === 1 ? 'repair' : 'repairs'}`,
    `${r.plans.map(p => describe(p.reads)).join(' / ')}, at ${plural(r.cost, 'read')}.`, `${time(r.ms)} · ${r.steps}`, r.ms, cheapestValue(r.cost, r.plans));
}
function secondCheapest(level) {
  const r = list(level, BLOCK), second = r.repairs[1];
  if (!second) return answered('none', 'No second repair', `This level holds only ${plural(r.repairs.length, 'repair')} for the block.`, `${time(r.ms)} · ${plural(r.steps, 'plan')} listed`, r.ms, 'none');
  return answered(plural(second.reads.length, 'read'), plural(second.reads.length, 'read'), `${describe(second.reads)}. The cheapest takes ${plural(r.repairs[0].reads.length, 'read')}.`,
    `${time(r.ms)} · ${plural(r.steps, 'plan')} listed`, r.ms, second.reads.length);
}
function askedPlan(level) {
  const bits = level === 3 ? S.active : Array.from({ length: ROWS }, (_, r) => r);
  const started = performance.now();
  const xor = level === 3 ? planXor(ASKED_INDEX, S.masks) : planXor(ASKED_INDEX), want = level === 3 ? S.project(toMask(BLOCK)) : toMask(BLOCK);
  const ms = performance.now() - started;
  const valid = xor === want;
  const plan = planReplay(ASKED_INDEX);
  const left = plan.xor.map((bit, r) => bit !== BLOCK[r] ? r : -1).filter(r => r >= 0 && bits.includes(r));
  const failure = left.map(r => r >= 8 && r < 12 ? `rack ${r - 7}’s neighbour bit` : r === 12 ? 'the global check bit' : `lost-block bit ${r + 1}`).join(', ');
  return { ...answered(valid ? 'Valid' : 'Not valid', valid ? 'Valid repair' : 'Not a valid repair',
    valid ? 'Its XOR equals the lost block.' : `It rebuilds the lost block but also leaves ${failure} set, so it corrupts the result.`, `${time(ms)} · one replay over ${bits.length} bits`, ms, valid), independent: true };
}
async function costsChanged(table, why) {
  const r = looked(table, BLOCK, G3);
  const text = repairText(r.feasible, r.plans[0], G3, r.cost);
  return answered(text, text, r.feasible ? `${describe(r.plans[0].reads)}. ${why}` : why, `${time(r.ms)} · ${r.steps}`, r.ms, r.feasible ? r.cost : 'none');
}

// The ledger. Each cell: mark, a short phrase, and how it runs or why it cannot.
const answers = (run, phrase = '') => ({ mark: 'answers', run, phrase });
const rebuild = (run, phrase) => ({ mark: 'rebuild', run, phrase });
const cannot = (phrase, why, demo = null) => ({ mark: 'cannot', phrase, why, demo });
const QUESTIONS = [
  'Fewest reads for this lost block',
  'Fewest reads for another lost-bit pattern',
  'Every cheapest repair, not just one',
  'The second-cheapest repair',
  'Fewest reads if global parity costs 3 per read',
  'Is this plan a valid repair: global parity on racks 2 and 4, plus neighbour parity on rack 2?',
  `Rebuild this block and rack ${NEIGHBOUR_RACK + 1}’s neighbour-stripe bit with one set of reads`,
];
const tracks = row => S.active.includes(row);
const expressible = target => target.every((bit, r) => !bit || tracks(r));
const untrackedWhy = () => `This pattern sets lost-block bit ${blockOf(otherPattern).findIndex((bit, r) => bit && !tracks(r)) + 1}, which this level no longer tracks because no allowed read can set it.`;
const bans = kind => S.kind === kind;

function cellSpec(qi, li) {
  const safe = !trusted(), ifTrusted = safe ? '' : 'if trusted';
  if (li === 0) return answers([
    () => solved(1, BLOCK), () => solved(1, blockOf(otherPattern)), () => cheapestAll(1), () => secondCheapest(1),
    () => solved(1, BLOCK, G3), () => askedPlan(1), () => solved(1, BLOCK_AND_NEIGHBOUR)][qi]);
  if (li === 1 || li === 2) {
    const level = li + 1;
    switch (qi) {
      case 0: return answers(() => solved(level, BLOCK), li === 1 && safe ? 'proved for this block' : ifTrusted);
      case 1:
        if (level === 3 && !expressible(blockOf(otherPattern))) return cannot('pattern not tracked', untrackedWhy());
        return safe
        ? rebuild(() => rebuiltSolve(level, blockOf(otherPattern), UNIT, level === 2 ? 'The shortcut’s proof covered only the first lost block, so it was checked again for this one.' : 'The shortcut was checked again for this block; dropping the always-zero bits holds for every block whose dropped bits are zero.'), 'proof names one block')
        : answers(() => solved(level, blockOf(otherPattern)), ifTrusted);
      case 2: return answers(() => cheapestAll(level), li === 1 && safe ? 'every repair kept' : ifTrusted);
      case 3: return answers(() => secondCheapest(level), ifTrusted);
      case 4: return safe
        ? rebuild(() => rebuiltSolve(level, BLOCK, G3, level === 2 ? 'The certificate names the read costs, so the check ran again; it never reads costs, so it passed again.' : `The check ran again for the new costs; the ${WORDS[S.active.length].toLowerCase()}-bit state does not depend on costs.`), 'check renewed for new costs')
        : answers(() => solved(level, BLOCK, G3), ifTrusted);
      case 5:
        if (level === 2) return answers(() => askedPlan(2), safe ? 'all 13 bits kept' : '');
        return tracks(NEIGHBOUR_ROW) ? answers(() => askedPlan(3), S.dropped.length ? 'fails on a tracked bit' : '')
          : cannot('neighbour bits dropped', 'The plan fails only on a neighbour bit, and this level no longer tracks those bits.', () => {
            const xor = planXor(ASKED_INDEX, S.masks);
            return xor === S.project(toMask(BLOCK)) ? 'Replayed on the tracked bits it matches, so asking here anyway would wrongly accept it.' : '';
          });
      case 6:
        if (bans(N)) return level === 2
          ? cannot('the reads it needs are banned', 'Only neighbour parity on that rack sets this bit, and the shortcut bans it; its proof covered only results with every neighbour bit zero.', async () => {
            const r = await solve(2, BLOCK_AND_NEIGHBOUR);
            return r.feasible ? '' : 'Asked here anyway, the shortcut’s solver reports that no repair exists: true of its plans, wrong for the stripe.';
          })
          : cannot('the bit is not tracked', 'The neighbour bits were dropped from the state, so this result cannot even be written down.');
        return answers(() => solved(level, BLOCK_AND_NEIGHBOUR), ifTrusted);
    }
  }
  // Level 4: what the table keeps.
  switch (qi) {
    case 0: return answers(() => lookedUp(BLOCK));
    case 1: return expressible(blockOf(otherPattern)) ? answers(() => lookedUp(blockOf(otherPattern)), safe ? 'built for all 256' : ifTrusted)
      : cannot('no key for this pattern', untrackedWhy());
    case 2: return TARGET === 'all' ? answers(() => cheapestFromTable(), 'every tie kept')
      : TARGET === 'fewest' ? cannot('one plan per pattern', 'The table stores one cheapest plan for each pattern and drops the ties, so it cannot say whether another repair costs the same.')
      : cannot('equal read counts merged', 'The table keeps one plan for each mix of read counts by fragment kind, so tied plans with the same mix are merged, and it cannot list every cheapest repair.');
    case 3: return TARGET === 'fewest' ? cannot('only the minimum kept', 'The table keeps only the cheapest cost and plan for each pattern; every other repair is gone.')
      : TARGET === 'all' ? cannot('only cheapest plans kept', 'The table keeps only the cheapest plans for each pattern; every costlier repair is gone.')
      : cannot('beaten plans dropped', 'The table drops every plan that another plan matches or beats on every fragment kind, so a costlier repair survives only by chance.');
    case 4: return TARGET === 'costs'
      ? answers(async () => costsChanged(await tableFor(), 'The table keeps read counts by kind, so the new costs are applied at lookup.'), 'costs are a parameter')
      : rebuild(async () => {
        const stale = looked(await tableFor(UNIT), BLOCK);
        const t = await tableFor(G3);
        const r = await costsChanged(t, stale.feasible ? `The table built for one cost per read still returns ${describe(stale.plans[0].reads)}, which now costs ${costOf(stale.plans[0].reads, G3)}.` : '');
        return { ...r, costLine: `${t.builtBy === 'ergodis' ? 'recompile' : 'rebuild'} and recheck ${time(t.ms)}, then lookup ${r.costLine}`, ms: t.ms + r.ms };
      }, 'costs are baked in');
    case 5: return cannot('no fragment bits kept', 'The table maps a pattern of tracked bits to costs and plans; it holds no fragment contents, so it cannot replay a plan.');
    case 6: return tracks(NEIGHBOUR_ROW) && !bans(N) ? answers(() => lookedUp(BLOCK_AND_NEIGHBOUR), ifTrusted)
      : cannot('no key for this bit', 'The table’s keys cover only the tracked bits.');
  }
}

const MARK = { answers: '●', rebuild: '↻', cannot: '×', wrong: '!' };
const MARK_LABEL = { answers: 'Answers', rebuild: 'Prepare again, then answer', cannot: 'Cannot answer', wrong: 'Wrong if trusted' };
const results = new Map(), truth = new Map();
let selected = null, ready = false, busy = false;
const keyOf = (qi, li) => `${qi}:${li}`;
const markOf = (qi, li) => results.get(keyOf(qi, li))?.wrong ? 'wrong' : cellSpec(qi, li).mark;

function patternControl() {
  return `<span class="pattern" role="group" aria-label="Lost bits for this question">${otherPattern.map((bit, i) => `<button type="button" class="bit" data-bit="${i}" aria-pressed="${bit === 1}" aria-label="Lost bit ${i + 1}">${bit}</button>`).join('')}</span>`;
}

function renderLedger() {
  document.querySelectorAll('[data-level-head]').forEach(th => { th.textContent = `${Number(th.dataset.levelHead) + 1} · ${levelShort(Number(th.dataset.levelHead))}`; });
  $('ledger-body').innerHTML = QUESTIONS.map((q, qi) => `<tr>
    <th scope="row"><span class="qn">${qi + 1}</span><span class="qt">${q}${qi === 1 ? ` ${patternControl()}` : ''}</span></th>
    ${[0, 1, 2, 3].map(li => {
      const cell = cellSpec(qi, li), key = keyOf(qi, li), result = results.get(key), mark = markOf(qi, li);
      const detail = result?.error ? 'failed' : result ? `${result.short}<br>${time(result.ms)}` : cell.phrase;
      return `<td data-level="${levelShort(li)}"><button type="button" class="cell ${mark}" data-key="${key}" aria-pressed="${selected === key}" ${(!ready || busy) && cell.mark !== 'cannot' ? 'disabled' : ''} aria-label="${q}, ${levelName(li)}: ${MARK_LABEL[mark]}">
        <b class="mark ${mark}" aria-hidden="true">${MARK[mark]}</b><span class="cell-text">${detail}</span></button></td>`;
    }).join('')}
  </tr>`).join('');
  renderFigures();
}

// The original problem's answer to a question, for judging a trusted shortcut's answers.
async function truthOf(qi) {
  const id = qi === 1 || qi === 2 ? `${qi}:${otherPattern.join('')}` : `${qi}`;
  if (!truth.has(id)) {
    const known = results.get(keyOf(qi, 0));
    truth.set(id, known && !known.error && known.pattern === otherPattern.join('') ? known : await cellSpec(qi, 0).run());
  }
  return truth.get(id);
}

async function runCell(key, { show = true } = {}) {
  const [qi, li] = key.split(':').map(Number), cell = cellSpec(qi, li);
  if (show) { selected = key; renderLedger(); }
  if (cell.mark === 'cannot') { if (show) await explain(key); return; }
  if (show) $('answer').innerHTML = panel(key, `<p class="status">Asking at level ${li + 1}…</p>`);
  try {
    const result = await cell.run();
    result.pattern = otherPattern.join('');
    if (li > 0) {
      const t = await truthOf(qi);
      result.truth = t.answer;
      result.wrong = t.value !== result.value;
    }
    results.set(key, result);
  } catch (error) { results.set(key, { error: error.message }); }
  renderLedger();
  if (show || selected === key) $('answer').innerHTML = panel(key, body(key));
}

function panel(key, inner) {
  const [qi, li] = key.split(':').map(Number);
  return `<h3><span>${QUESTIONS[qi]}</span><small>Level ${li + 1} · ${levelName(li)}</small></h3>${inner}`;
}

function body(key) {
  const r = results.get(key);
  if (r.error) return `<p class="answer-big">Could not answer</p><p>${r.error}.</p>`;
  const [qi, li] = key.split(':').map(Number), mark = markOf(qi, li);
  const verdict = li === 0 || !trusted() || r.independent ? '' : r.wrong
    ? `<p class="verdict wrong">Wrong if trusted: the original problem’s answer is ${r.truth.toLowerCase()}.</p>`
    : '<p class="verdict">This answer agrees with level 1, but nothing proves it: the shortcut was refuted.</p>';
  return `<p class="answer-big"><b class="mark ${mark}" aria-hidden="true">${MARK[mark]}</b>${r.answer}</p>
    ${r.detail ? `<p>${r.detail}</p>` : ''}${verdict}<p class="answer-cost">${r.costLine}</p>`;
}

async function explain(key) {
  const [qi, li] = key.split(':').map(Number), cell = cellSpec(qi, li);
  let ask = li - 1;
  while (ask > 0 && cellSpec(qi, ask).mark === 'cannot') ask--;
  const button = `<button type="button" class="ask-instead" data-key="${keyOf(qi, ask)}">Ask at level ${ask + 1} · ${levelName(ask)}</button>`;
  const render = demo => panel(key, `<p class="answer-big"><b class="mark cannot" aria-hidden="true">×</b>Cannot answer at this level</p><p>${cell.why}</p>${demo ? `<p>${demo}</p>` : ''}<p>${button}</p>`);
  $('answer').innerHTML = render('');
  if (cell.demo && ready) { const demo = await cell.demo(); if (selected === key) $('answer').innerHTML = render(demo); }
}

$('ledger-body').addEventListener('click', event => {
  const bit = event.target.closest('button.bit');
  if (bit) {
    if (busy) return;
    const i = Number(bit.dataset.bit);
    otherPattern = otherPattern.map((b, j) => j === i ? 1 - b : b);
    if (otherPattern.every(b => b === 0)) otherPattern[i] = 1;
    for (let li = 0; li < 4; li++) { results.delete(keyOf(1, li)); results.delete(keyOf(2, li)); }
    renderLedger();
    return;
  }
  const button = event.target.closest('button.cell');
  if (button && !busy) guarded(() => runCell(button.dataset.key));
});
$('answer').addEventListener('click', event => {
  const button = event.target.closest('button.ask-instead');
  if (button && !busy) guarded(() => runCell(button.dataset.key));
});
async function guarded(work) {
  busy = true; setChips();
  try { await work(); } finally { busy = false; setChips(); renderLedger(); }
}

async function runCells(keys, label) {
  for (const key of keys) {
    const [qi, li] = key.split(':').map(Number);
    if (cellSpec(qi, li).mark === 'cannot') continue;
    $('ledger-status').textContent = `${label}: question ${qi + 1} at level ${li + 1}…`;
    await runCell(key, { show: false });
  }
}
const allKeys = (levels = [0, 1, 2, 3]) => QUESTIONS.flatMap((_, qi) => levels.map(li => keyOf(qi, li)));

$('run-all').addEventListener('click', () => guarded(async () => {
  await runCells(allKeys(), 'Asking');
  $('ledger-status').textContent = `Every answerable cell has been asked, and ${[...results.values()].filter(r => !r.error).length} answered.`;
  document.documentElement.dataset.allRun = 'true';
}));

// Figures, level cards and checked text follow the current choices.
function renderFigures() {
  const at = li => QUESTIONS.filter((_, qi) => cellSpec(qi, li).mark === 'answers').length;
  $('fig-original').textContent = `${at(0)} of ${QUESTIONS.length}`;
  if (trusted()) {
    const right = QUESTIONS.filter((_, qi) => cellSpec(qi, 3).mark === 'answers' && results.has(keyOf(qi, 3)) && !results.get(keyOf(qi, 3)).wrong && !results.get(keyOf(qi, 3)).error).length;
    const pending = QUESTIONS.some((_, qi) => cellSpec(qi, 3).mark === 'answers' && !results.has(keyOf(qi, 3)));
    $('fig-table-label').textContent = 'questions the table answers correctly if trusted';
    $('fig-table').textContent = pending ? '…' : `${right} of ${QUESTIONS.length}`;
  } else {
    $('fig-table-label').textContent = 'questions the compiled table answers as built';
    $('fig-table').textContent = `${at(3)} of ${QUESTIONS.length}`;
  }
  const solve0 = results.get('0:0'), look = results.get('0:3');
  $('fig-solve').textContent = solve0 && !solve0.error ? time(solve0.ms) : '…';
  $('fig-lookup').textContent = look && !look.error ? time(look.ms) : '…';
}

function renderCards() {
  const plans = count(S.plans.length);
  $('size-2').textContent = `${plans} plans · 13 bits`;
  $('size-3').textContent = `${plans} plans · ${S.active.length} bits`;
  $('level-3-name').textContent = `${WORDS[S.active.length]} bits`;
  $('level-3-text').textContent = droppedText();
  const quoted = `“${S.title}”`;
  if (!S.check) $('level-2-text').textContent = `${quoted}, proposed by a human or an agent; checking…`;
  else if (S.check.outcome === 'Admitted') $('level-2-text').textContent = `${quoted}, proposed by a human or an agent and proved safe for this lost block.`;
  else $('level-2-text').innerHTML = `${quoted}, proposed by a human or an agent and <b class="refuted">refuted</b>: the check found a valid repair it throws away, ${describe(S.check.counter.reads)}. Levels 2 to 4 show what trusting it anyway would answer.`;
  const t = tables.get(`${S.kind}:${TARGET}:${TARGET === 'costs' ? '' : 'unit'}`);
  const keys = count(2 ** S.active.length);
  const patterns = S.active.length === 9 ? 'every lost-bit pattern' : `every pattern of the ${S.active.length} tracked bits`;
  const by = t && t.builtBy === 'page' ? (t.note ? ` ${t.note}` : ' Built by this page from every plan, not by the Ergodis compiler.') : '';
  if (TARGET === 'fewest') {
    $('level-4-text').textContent = `The cheapest cost and one cheapest plan for ${patterns}, at these read costs.${by}`;
    $('size-4').textContent = `${keys} entries · 2 table loads${t && (t.builtBy === 'page' || S.kind !== N) ? ` · ${bytes(t.bytes)}` : ''}`;
  } else if (TARGET === 'all') {
    $('level-4-text').textContent = `The cheapest cost and every cheapest plan for ${patterns}, at these read costs.${by}`;
    $('size-4').textContent = t ? `${keys} entries · ${count(t.stored)} plans · ${bytes(t.bytes)}` : `${keys} entries · …`;
  } else {
    $('level-4-text').textContent = `The read counts by fragment kind for ${patterns}, kept for every plan that no other plan beats on every kind, so lookup can minimise any cost per kind.${by}`;
    $('size-4').textContent = t ? `${keys} entries · ${count(t.stored)} count mixes · ${bytes(t.bytes)}` : `${keys} entries · …`;
  }
  $('legend-wrong').hidden = !trusted();
  $('limit-check').textContent = trusted()
    ? 'A refuted shortcut trusted anyway carries no guarantee: an answer that agrees with the original problem does so by luck, for this block and these costs only.'
    : 'A shortcut’s proof names one lost block and one cost setting, so a new block or new costs repeat the check. The check never reads costs, so here it always passes again.';
  $('close-tail').textContent = trusted()
    ? 'The cells marked wrong show the answers a refuted shortcut gives when it is trusted anyway.'
    : 'The last two rows show the wrong answers a tailored search gives when asked anyway.';
  renderChecked(t);
}

function renderChecked(t) {
  const c = S.check;
  const tag = $('check-shortcut-tag');
  if (c && c.outcome !== 'Admitted') {
    tag.textContent = 'Refuted'; tag.className = 'no-tag';
    $('check-shortcut').textContent = `“${S.title}” was checked against all ${count(PLANS)} plans for this lost block in ${time(c.ms)}; the valid repair it throws away (${describe(c.counter.reads)}) is replayed on the stripe.`;
  } else {
    tag.textContent = 'Proved safe'; tag.className = 'ok-tag';
    if (c) $('check-shortcut').textContent = `The ${S.kind === N ? 'neighbour-parity' : 'chosen'} shortcut was checked against all ${count(PLANS)} plans for this lost block in ${time(c.ms)}, and is checked again for each new lost block or cost setting.`;
  }
  if (!t) return;
  const tagT = $('check-table-tag');
  tagT.textContent = t.builtBy === 'ergodis' ? 'Compiled' : 'Built';
  if (t.builtBy === 'ergodis' && !trusted()) $('check-table').textContent = `The table was compiled and matched against an exhaustive search for all 256 lost-bit patterns in ${time(t.ms)}, before it was used.`;
  else {
    const who = t.builtBy === 'ergodis' ? 'compiled by Ergodis' : 'built by this page';
    const against = trusted() ? `over the plans the shortcut keeps, for all ${count(t.entries)} patterns of tracked bits` : 'for all 256 lost-bit patterns';
    const costs = t.target === 'costs' ? ' at one cost per read and with global parity at 3' : '';
    $('check-table').textContent = `The table was ${who} and matched against an exhaustive search ${against}${costs} in ${time(t.ms)}, before it was used.`;
  }
  $('limit-page').hidden = t.builtBy !== 'page';
  $('limit-costs').hidden = t.target !== 'costs';
}

// The two choice rows.
function setChips() {
  document.querySelectorAll('[data-shortcut]').forEach(b => { b.setAttribute('aria-pressed', String(Number(b.dataset.shortcut) === S.kind)); b.disabled = busy || !ready; });
  document.querySelectorAll('[data-target]').forEach(b => { b.setAttribute('aria-pressed', String(b.dataset.target === TARGET)); b.disabled = busy || !ready; });
}
function verdictChips() {
  for (const s of STATES.values()) {
    const chip = document.querySelector(`[data-shortcut="${s.kind}"] small`);
    if (chip && s.check) chip.textContent = s.check.outcome === 'Admitted' ? 'proved safe' : 'refuted';
  }
}
async function prepare({ changedShortcut }) {
  $('answer').innerHTML = '';
  selected = null;
  for (const key of [...results.keys()]) {
    const li = Number(key.split(':')[1]);
    if (li === 3 || (changedShortcut && li > 0)) results.delete(key);
  }
  renderCards(); renderLedger();
  if (!S.check) { S.check = await check(S.kind, BLOCK); verdictChips(); }
  renderCards(); renderLedger();
  $('ledger-status').textContent = 'Preparing the table…';
  await tableFor(UNIT);
  renderCards();
  await runCells([0, 1, 2, 3].map(li => keyOf(0, li)), 'Asking');
  if (trusted()) await runCells(allKeys([0, 1, 2, 3]), 'If trusted');
  else await runCells(QUESTIONS.map((_, qi) => keyOf(qi, 3)).filter(k => k !== '0:3'), 'Asking');
  selected = '0:3';
  renderLedger();
  $('answer').innerHTML = panel('0:3', body('0:3'));
  $('ledger-status').textContent = trusted() ? 'Every answerable cell has been asked as if the shortcut were trusted. Select any cell.' : 'Question 1 has been asked at every level, and the table’s column has been refreshed. Select any cell.';
}
document.querySelector('.choices').addEventListener('click', event => {
  const chip = event.target.closest('button.pick');
  if (!chip || busy || !ready || chip.getAttribute('aria-pressed') === 'true') return;
  const changedShortcut = chip.dataset.shortcut !== undefined;
  if (changedShortcut) S = STATES.get(Number(chip.dataset.shortcut)); else TARGET = chip.dataset.target;
  guarded(async () => {
    try { await prepare({ changedShortcut }); document.documentElement.dataset.prepared = `${S.kind}:${TARGET}`; }
    catch (error) { $('ledger-status').textContent = `Could not prepare the levels: ${error.message}.`; }
  });
});

renderCards();
renderLedger();
setChips();

try {
  S.check = await check(S.kind, BLOCK);
  if (S.check.outcome !== 'Admitted') throw Error('the default shortcut was not proved safe');
  verdictChips();
  const table = await tableFor(UNIT);
  ready = true;
  renderCards();
  renderLedger();
  $('check-shortcut').textContent = `The neighbour-parity shortcut was checked against all ${count(PLANS)} plans for this lost block in ${time(S.check.ms)}, and is checked again for each new lost block or cost setting.`;
  $('check-table').textContent = `The table was compiled and matched against an exhaustive search for all 256 lost-bit patterns in ${time(table.ms)}, before it was used.`;
  $('ledger-status').textContent = 'Ready. Asking question 1 at every level…';
  await guarded(async () => {
    for (let li = 0; li < 4; li++) await runCell(keyOf(0, li), { show: false });
  });
  selected = '0:3'; renderLedger();
  $('answer').innerHTML = panel('0:3', body('0:3'));
  $('ledger-status').textContent = 'Question 1 has been asked at every level. Select any cell.';
  $('run-all').disabled = false;
  document.documentElement.dataset.ready = 'true';
  // The other shortcuts' verdicts, for their chips.
  for (const s of STATES.values()) if (!s.check) s.check = await check(s.kind, BLOCK);
  verdictChips();
} catch (error) {
  $('ledger-status').textContent = `Could not prepare the levels: ${error.message}.`;
}
