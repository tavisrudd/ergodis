// npm tab: DuckDB matches an advisory, Ergodis returns the checked affected
// set, then Ergodis chooses upgrades under a two-axis budget and compares the
// exact choice with cheapest-first. Database, model and engine code are the
// npm workbench's and the core's, used by import.

import {DatabaseClient} from '/ergodis/sbom-workbench-assets/database-client.js';
import {source, greedy} from '/ergodis/sbom-workbench-assets/model.js';
import {DatalogClient} from '/ergodis/core/datalog-client.js';
import {AllocationClient} from '/ergodis/core/allocation-client.js';
import {$, el, fmt, ms, figures, table, distanceBars, within, schemaCards, checks, tabs, Picker} from './ui.js';

const CHANGE_STEP = 50, NONE = 0xffffffff;
const DEFAULT_BUDGET = [256, 2];
const state = {db: null, loaded: null, exposure: null, plan: null, surface: null, search: null, busy: false};
const html = document.documentElement;
// Structural outcomes for automated page checks; no imported text.
window.realDependenciesNpm = state;

const SCHEMA = {
  snapshots: 'One row per project version, each with its own dependency graph',
  components: 'One row per package version in a graph, including the project version itself',
  edges: 'Dependent → dependency, by package version row',
  findings: 'Exact package versions matched to advisories',
  advisories: 'Display titles, separate from the matching evidence',
  affected: 'The checked Ergodis result, joined back into DuckDB',
};

const describe = row => row.title || `Known vulnerability in ${row.package}`;
const repoOf = id => state.loaded.snapshots[id].repository;
const releaseOf = id => state.loaded.snapshots[id].release;
const plural = (n, one, many = `${one}s`) => `${fmt(n)} ${n === 1 ? one : many}`;

const advisoryPicker = new Picker({
  input: $('npm-search'), list: $('npm-suggestions'), count: $('npm-search-count'), noun: 'advisories', limit: 5,
  key: row => row.advisory,
  haystack: row => `${row.advisory} ${row.title} ${row.package}`,
  render: row => [describe(row), `${row.advisory} · ${row.package} · ${plural(Number(row.snapshots), 'project version')}`],
  onPick: row => run(row.advisory),
});

const rootPicker = new Picker({
  input: $('npm-root-search'), list: $('npm-root-suggestions'), count: $('npm-root-count'), noun: 'project versions', limit: 4,
  key: row => row.id,
  haystack: row => `${row.repository} ${row.release}`,
  render: row => [`${row.repository} · ${row.release}`, distanceLabel(row.shortest_distance)],
  onPick: row => explain(row.id),
});

function distanceLabel(d) {
  return d === 0 ? 'Matches the advisory itself' : d > 0 ? `${plural(d, 'dependency link')} to a match` : 'No path to a match';
}

function fail(id, error) {
  $(id).textContent = `The analysis stopped: ${error?.message ?? error}. Reload the page or choose another advisory.`;
  html.dataset.npmState = 'error';
}

function busy(on) {
  state.busy = on;
  advisoryPicker.setDisabled(on);
  for (const id of ['npm-apply', 'npm-force', 'npm-minimum']) $(id).disabled = on;
}

// The scenario: every root project starts at its earliest recorded version.
function baselines() {
  const first = new Map();
  for (const s of state.loaded.snapshots) {
    const current = first.get(s.repository);
    if (!current || s.release.localeCompare(current.release, undefined, {numeric: true}) < 0) first.set(s.repository, s);
  }
  return [...first.values()].map(s => s.id);
}

async function load() {
  html.dataset.npmState = 'loading';
  try {
    state.db = new DatabaseClient();
    state.loaded = await within(state.db.call('load'), 180, 'loading did not finish');
    const t = state.loaded.totals;
    schemaCards('npm-schema', state.loaded.schema.map(x => ({...x, columns: x.columns})), SCHEMA);
    advisoryPicker.setItems(state.loaded.advisories);
    $('npm-lead').textContent = `Loaded ${fmt(t.repositories)} root projects at ${fmt(t.snapshots)} versions, ${fmt(t.components)} package version entries. Tracing the most widespread advisory…`;
    const first = state.loaded.advisories[0];
    if (!first) throw Error('No advisory matches the loaded graphs');
    advisoryPicker.selected = first.advisory; advisoryPicker.draw();
    await run(first.advisory);
  } catch (error) { fail('npm-lead', error); }
}

async function run(advisory) {
  if (state.busy) return;
  const row = state.loaded.advisories.find(r => r.advisory === advisory);
  busy(true);
  html.dataset.npmState = 'running';
  state.exposure = state.plan = state.surface = state.search = null;
  $('npm-plan').hidden = true; $('npm-waves').hidden = true; $('npm-explain').hidden = true;
  for (const id of ['npm-figures', 'npm-exposure-figures', 'npm-plan-figures']) $(id).replaceChildren();
  $('npm-lead').textContent = 'DuckDB is selecting matches; Ergodis is following the dependency chains and checking the result…';
  $('npm-plan-answer').textContent = 'Waiting for the affected set.';
  try {
    await exposure(advisory, row);
    await choose(advisory);
    lead(row);
    html.dataset.npmState = 'ready';
  } catch (error) { fail('npm-lead', error); }
  finally { busy(false); }
}

async function exposure(advisory, row) {
  const datalog = new DatalogClient();
  try {
    const input = await state.db.call('source', {advisory});
    if (!input.vulnerable.length) throw Error('No package version matches this advisory');
    const edgeCount = input.edges.length / 2, matched = input.vulnerable.length;
    const answer = await datalog.evaluate(source(input.total, input.edges, input.vulnerable));
    const checked = await datalog.check();
    if (!checked.accepted || !checked.confirmed) throw Error('The certificate checker refused the result');
    const omitted = await datalog.check({omitted: answer.certificate.rules.length - 1});
    if (omitted.accepted) throw Error('The checker accepted a certificate with a missing derivation');
    const started = performance.now(), replay = await state.db.call('check', {advisory, certificate: answer.certificate}), traversalMs = performance.now() - started;
    const t = state.loaded.totals, inv = replay.inventory;
    state.exposure = {advisory, ...replay, matched, edges: edgeCount, total: input.total, evaluate_ms: answer.evaluateMs, check_ms: checked.checkMs, rounds: answer.summary.rounds,
      direct: inv.filter(r => r.shortest_distance === 0).length, inherited: inv.filter(r => r.shortest_distance > 0).length,
      repos: new Set(inv.filter(r => r.affected).map(r => r.repository)).size};
    const e = state.exposure;

    $('npm-match').textContent = `DuckDB found ${plural(matched, 'package version entry', 'package version entries')} matching ${advisory} (${row.package}) and passed them to Ergodis with ${fmt(edgeCount)} dependency edges.`;
    schemaCards('npm-schema', await state.db.call('schema'), SCHEMA);
    figures('npm-exposure-figures', [
      ['Affected project versions', `${fmt(e.roots)} of ${fmt(t.snapshots)}`, true],
      ['Affected through dependencies', fmt(e.inherited)],
      ['Affected package version entries', fmt(e.components)],
      ['Ergodis evaluation', ms(e.evaluate_ms)],
      ['Certificate check', ms(e.check_ms)],
    ]);
    distanceBars('npm-distance', e.histogram);
    $('npm-waves').hidden = false;

    // Affected versions with the longest chains first: they make the best explanations.
    const ordered = inv.slice().sort((a, b) => (b.shortest_distance - a.shortest_distance) || a.repository.localeCompare(b.repository));
    const suggested = ordered.filter(r => r.affected).concat(ordered.filter(r => !r.affected));
    rootPicker.setItems(suggested);
    $('npm-explain').hidden = false;
    await explain(suggested[0].id);

    checks('npm-checks', [
      [true, `The independent checker accepted the certificate for ${plural(e.components, 'affected package version entry', 'affected package version entries')}.`],
      [true, 'A copy of the certificate with one derivation removed was rejected.'],
      [true, 'A separate graph traversal finds the same affected set and the same shortest distances.'],
    ]);
    table('npm-timings', [
      {stage: 'DuckDB: select matches and extract the graph', time: ms(input.query_ms)},
      {stage: 'Ergodis: module startup', time: ms(answer.moduleMs)},
      {stage: 'Ergodis: prepare the graph workspace', time: ms(answer.loadMs)},
      {stage: 'Ergodis: evaluate the rules', time: ms(answer.evaluateMs)},
      {stage: 'Ergodis: build the certificate', time: ms(answer.certificateMs)},
      {stage: 'Independent certificate check', time: ms(checked.checkMs)},
      {stage: 'Separate traversal and DuckDB join', time: ms(traversalMs)},
    ], {numeric: ['time']});
  } finally { datalog.close(); }
}

async function explain(id) {
  const e = state.exposure, row = e?.inventory.find(r => r.id === Number(id));
  if (!row) return;
  const request = state.pathRequest = (state.pathRequest || 0) + 1;
  rootPicker.selected = row.id; rootPicker.draw();
  $('npm-path').replaceChildren();
  if (!row.affected) {
    $('npm-path-caption').textContent = `${row.repository} · ${row.release} has no dependency path to a match. The certificate covers the complete affected set, so its absence is proved for the loaded graph.`;
    return;
  }
  $('npm-path-caption').textContent = 'Following the checked dependency links…';
  try {
    const result = await state.db.call('chain', {root: row.root, advisory: e.advisory, shortest: true});
    if (state.exposure !== e || state.pathRequest !== request) return;
    if (result.chain.length - 1 !== row.shortest_distance) throw Error('Explanation distance disagrees with the traversal');
    const last = result.chain.length - 1, nodes = [];
    result.chain.forEach((node, i) => {
      if (i) nodes.push(el('li', 'depends on', 'link'));
      const li = el('li', undefined, i === last ? 'node hit' : 'node');
      li.append(el('span', i === 0 ? `${row.repository} · ${row.release}` : `${node.component} @ ${node.version}`, 'pkg'),
        el('span', i === last ? 'matches the advisory' : i === 0 ? 'project version' : `${last - i} from the match`, 'layer'));
      nodes.push(li);
    });
    $('npm-path').replaceChildren(...nodes);
    $('npm-path-caption').textContent = `${row.repository} · ${row.release}: ${fmt(row.affected_components)} of ${fmt(row.components)} package versions in its graph are affected. Its shortest chain has ${plural(last, 'link')}; each link is in the original graph and each package version is in the checked set.`;
  } catch (error) { if (state.pathRequest === request) fail('npm-path-caption', error); }
}

// Step 3: one budget table, its map, the selected plan and the what-ifs.

async function choose(advisory) {
  const plan = state.plan = await state.db.call('portfolio', {advisory, baselines: baselines(), noNewAdvisories: false});
  const affected = plan.jobs.length + plan.blocked.length;
  if (!plan.jobs.length) {
    $('npm-plan-answer').textContent = affected
      ? `${plural(affected, 'affected project')} start at an affected version, but none has a recorded newer version without a match. There is nothing to choose.`
      : 'None of the projects starts at an affected version, so no upgrade is needed for this advisory.';
    figures('npm-plan-figures', [['Affected projects at their starting version', fmt(affected)], ['With an upgrade available', '0']]);
    return;
  }
  $('npm-major').max = plan.maxima[1];
  $('npm-change').value = DEFAULT_BUDGET[0] * CHANGE_STEP;
  $('npm-major').value = Math.min(DEFAULT_BUDGET[1], plan.maxima[1]);
  forceOptions();
  const allocation = new AllocationClient({timeoutMs: 120000});
  state.allocation?.close();
  state.allocation = allocation;
  const preparation = await allocation.prepare(plan.input);
  const capacity = [DEFAULT_BUDGET[0], Math.min(DEFAULT_BUDGET[1], plan.maxima[1])];
  const grid = [];
  for (let a = 0; a <= 512; a += 32) for (let b = 0; b <= plan.maxima[1]; b++) grid.push([a, b]);
  const {result} = await allocation.surface(grid);
  state.surface = {plan, grid, result, preparation};
  await applyBudget(capacity);
  $('npm-plan').hidden = false;
}

function cellIndex(capacity) { return state.surface.grid.findIndex(c => c[0] === capacity[0] && c[1] === capacity[1]); }

async function answerFor(capacity) {
  const index = cellIndex(capacity);
  if (index >= 0) return state.surface.result.answers[index];
  return (await state.allocation.query([capacity])).result.answers[0];
}

async function applyBudget(capacity) {
  const plan = state.plan, answer = await answerFor(capacity);
  const replayed = await state.db.call('replay', {answer, capacity});
  const baseline = greedy(plan.jobs, capacity);
  const {grid, result} = state.surface;
  const gaps = grid.map((c, i) => result.answers[i].scheduled - greedy(plan.jobs, c).scheduled);
  state.search = {capacity, answer, replayed, greedy: baseline.scheduled, wins: gaps.filter(g => g > 0).length, cells: grid.length, maxGap: Math.max(0, ...gaps)};
  renderPlan();
}

function renderPlan() {
  const p = state.plan, s = state.search, [changes, majors] = s.capacity;
  figures('npm-plan-figures', [
    ['Upgraded by Ergodis', fmt(s.answer.scheduled), true],
    ['Upgraded cheapest-first', fmt(s.greedy)],
    ['Affected projects with an upgrade', fmt(p.jobs.length)],
    ['Affected projects without one', fmt(p.blocked.length)],
  ]);
  const gap = s.answer.scheduled - s.greedy;
  $('npm-plan-answer').textContent = `With a budget of ${fmt(changes * CHANGE_STEP)} package-version changes and ${plural(majors, 'major-version upgrade')}, Ergodis upgrades ${fmt(s.answer.scheduled)} of ${fmt(p.jobs.length)} affected projects; cheapest-first upgrades ${fmt(s.greedy)}. `
    + (s.wins ? `Across the ${fmt(s.cells)} budgets on the map, the exact choice upgrades more projects at ${fmt(s.wins)}, by up to ${fmt(s.maxGap)}.` : `At every one of the ${fmt(s.cells)} budgets on the map both upgrade the same number of projects; the table still proves that number is the most possible.`);
  $('npm-selected-title').textContent = `${plural(s.answer.scheduled, 'upgrade')} within this budget`;
  $('npm-selected-summary').textContent = gap > 0 ? `That is ${plural(gap, 'more project')} than cheapest-first.` : gap === 0 ? 'That is the same count as cheapest-first.' : '';
  $('npm-usage').replaceChildren(...[[0, 'Package-version changes', CHANGE_STEP], [1, 'Major-version upgrades', 1]].map(([i, label, scale]) => {
    const row = el('div'), bar = el('div', undefined, 'bar'), fill = el('span');
    fill.style.width = `${s.capacity[i] ? 100 * s.replayed.used[i] / s.capacity[i] : 0}%`;
    bar.append(fill);
    row.append(el('span', `${label}: ${fmt(s.replayed.used[i] * scale)} used of ${fmt(s.capacity[i] * scale)}`), bar);
    return row;
  }));
  const rows = s.replayed.selected.map(r => ({project: repoOf(r.before), from: releaseOf(r.before), to: releaseOf(r.after), 'package-version changes': fmt(r.changes), 'new advisories': fmt(r.new_advisories)}));
  table('npm-upgrades', rows, {numeric: ['package-version changes', 'new advisories'], caption: rows.length ? 'Every target has no recorded match for this advisory; each choice was replayed against the original lockfile graphs.' : 'No upgrade fits this budget.'});
  $('npm-budget-status').textContent = '';
  drawMap();
}

function majorTicks() {
  const max = state.plan.maxima[1];
  return [...new Set([0, 1, 2, 3, 4, 8, 16, 32, max].filter(n => n <= max))].sort((a, b) => b - a);
}

function drawMap() {
  const {grid, result} = state.surface, s = state.search, map = $('npm-map');
  const maximum = Math.max(1, ...result.answers.map(a => a.scheduled)), nodes = [el('span')];
  for (let a = 0; a <= 512; a += 64) nodes.push(el('span', a === 0 ? '0' : `${a * CHANGE_STEP / 1000}k`, 'tick'));
  for (const b of majorTicks()) {
    nodes.push(el('span', b, 'tick row-tick'));
    for (let a = 0; a <= 512; a += 64) {
      const answer = result.answers[grid.findIndex(c => c[0] === a && c[1] === b)], share = 100 * answer.scheduled / maximum;
      const cell = el('button', answer.scheduled);
      cell.type = 'button';
      cell.style.setProperty('--shade', `${share}%`);
      if (share > 55) cell.dataset.dark = '';
      cell.setAttribute('aria-pressed', String(s.capacity[0] === a && s.capacity[1] === b));
      cell.setAttribute('aria-label', `${answer.scheduled} upgrades with ${fmt(a * CHANGE_STEP)} package-version changes and ${b} major-version upgrades`);
      cell.onclick = () => { if (state.busy) return; $('npm-change').value = a * CHANGE_STEP; $('npm-major').value = b; $('npm-apply').click(); };
      nodes.push(cell);
    }
  }
  map.replaceChildren(...nodes);
  $('npm-map-note').textContent = `Select a cell to read its plan. One table built in ${ms(result.build_ms)} answers every budget here; “k” is thousands of changes.`;
}

$('npm-apply').onclick = async () => {
  if (state.busy || !state.surface) return;
  const capacity = [Number($('npm-change').value) / CHANGE_STEP, Number($('npm-major').value)];
  if (capacity.some((v, i) => !Number.isInteger(v) || v < 0 || v > state.plan.maxima[i])) {
    $('npm-budget-status').textContent = `Use 0 to ${fmt(state.plan.maxima[0] * CHANGE_STEP)} package-version changes in steps of ${CHANGE_STEP} and 0 to ${state.plan.maxima[1]} major-version upgrades.`;
    return;
  }
  busy(true); $('npm-map').setAttribute('aria-busy', 'true');
  try { await applyBudget(capacity); resetDecisions(); } catch (error) { fail('npm-budget-status', error); }
  finally { busy(false); $('npm-map').removeAttribute('aria-busy'); }
};

const showView = tabs($('npm-views'), 'view', view => {
  for (const panel of document.querySelectorAll('#npm-plan [data-view-panel]')) panel.hidden = panel.dataset.viewPanel !== view;
});

function resetDecisions() { $('npm-force-result').replaceChildren(); $('npm-minimum-result').replaceChildren(); }

function forceOptions() {
  $('npm-force-project').replaceChildren(...state.plan.jobs.map((job, i) => { const o = el('option', repoOf(job.baseline)); o.value = i; return o; }));
  forceTargets();
}
function forceTargets() {
  const job = state.plan.jobs[Number($('npm-force-project').value)];
  $('npm-force-target').replaceChildren(...(job?.options ?? []).map((o, i) => { const opt = el('option', `${releaseOf(job.baseline)} → ${releaseOf(o.target)}`); opt.value = i; return opt; }));
  $('npm-force-result').replaceChildren();
}
$('npm-force-project').onchange = forceTargets;
$('npm-force-target').onchange = () => $('npm-force-result').replaceChildren();

function decision(id, title, text, facts = []) {
  const host = $(id), dl = el('dl');
  for (const [k, v] of facts) dl.append(el('dt', k), el('dd', v));
  host.replaceChildren(el('strong', title), el('p', text), ...(facts.length ? [dl] : []));
}

$('npm-force').onclick = async () => {
  if (state.busy || !state.search) return;
  busy(true);
  try {
    const p = state.plan, s = state.search, index = Number($('npm-force-project').value), choice = Number($('npm-force-target').value);
    const job = p.jobs[index], option = job.options[choice], label = `${repoOf(job.baseline)}: ${releaseOf(job.baseline)} → ${releaseOf(option.target)}`;
    const remaining = s.capacity.map((n, i) => n - option.loads[i]);
    if (remaining.some(n => n < 0)) {
      decision('npm-force-result', 'This upgrade does not fit the budget.', label, [
        ['Package-version changes needed', `${fmt(option.loads[0] * CHANGE_STEP)} of ${fmt(s.capacity[0] * CHANGE_STEP)}`],
        ['Major-version upgrades needed', `${option.loads[1]} of ${s.capacity[1]}`]]);
      return;
    }
    const rest = p.jobs.filter((_, i) => i !== index);
    let result = {choices: [], scheduled: 0};
    if (rest.length) {
      const client = new AllocationClient();
      try { await client.prepare({dimensions: 2, maxima: p.maxima, families: rest.map(j => j.options.map(o => o.loads))}); result = (await client.surface([remaining])).result.answers[0]; }
      finally { client.close(); }
    }
    const choices = result.choices.slice(); choices.splice(index, 0, choice);
    const replayed = await state.db.call('replay', {answer: {choices, scheduled: result.scheduled + 1}, capacity: s.capacity});
    const before = new Set(s.replayed.selected.map(r => r.before)), after = new Set(replayed.selected.map(r => r.before));
    const lost = [...before].filter(id => !after.has(id)), gained = [...after].filter(id => !before.has(id) && id !== job.baseline);
    const names = ids => ids.length ? ids.map(repoOf).join(', ') : 'None';
    const fewer = s.answer.scheduled - replayed.count;
    decision('npm-force-result',
      fewer > 0 ? `Requiring it means ${plural(fewer, 'fewer project')} can be upgraded.` : !lost.length ? 'It fits without displacing another project.' : 'The same number of projects fits, with different choices.',
      `${label}. The selected plan is unchanged; this plan was replayed against the original graphs.`,
      [['Projects upgraded', `${s.answer.scheduled} → ${replayed.count}`], ['Displaced', names(lost)], ['Newly included', names(gained)]]);
  } catch (error) { fail('npm-force-result', error); }
  finally { busy(false); }
};

$('npm-minimum').onclick = async () => {
  if (state.busy || !state.search) return;
  busy(true);
  try {
    const p = state.plan, major = state.search.capacity[1], count = p.jobs.length;
    const read = async cost => (await state.allocation.query([[cost, major]])).result.answers[0];
    let high = p.maxima[0];
    if ((await read(high)).scheduled < count) {
      decision('npm-minimum-result', `The major-version budget prevents upgrading all ${count} projects.`, `Even ${fmt(high * CHANGE_STEP)} package-version changes are not enough with ${plural(major, 'major-version upgrade')}. Raise the major-version budget and try again.`);
      return;
    }
    let low = 0;
    while (low < high) { const mid = (low + high) >> 1; if ((await read(mid)).scheduled === count) high = mid; else low = mid + 1; }
    $('npm-change').value = low * CHANGE_STEP;
    await applyBudget([low, major]);
    decision('npm-minimum-result', `${fmt(low * CHANGE_STEP)} package-version changes is the smallest budget that upgrades all ${count}.`,
      `${low ? `${fmt((low - 1) * CHANGE_STEP)} changes cannot upgrade them all. ` : ''}The selected plan now uses this budget.${p.blocked.length ? ` ${plural(p.blocked.length, 'other affected project')} ha${p.blocked.length === 1 ? 's' : 've'} no recorded upgrade without a match and stay${p.blocked.length === 1 ? 's' : ''} affected.` : ''}`);
  } catch (error) { fail('npm-minimum-result', error); }
  finally { busy(false); }
};

function lead(row) {
  const e = state.exposure, s = state.search, t = state.loaded.totals, p = state.plan;
  const reach = `${describe(row)} (${e.advisory}) reaches ${fmt(e.roots)} of ${fmt(t.snapshots)} project versions across ${fmt(e.repos)} of ${fmt(t.repositories)} root projects.`;
  $('npm-lead').textContent = s
    ? `${reach} Within the default budget Ergodis upgrades ${fmt(s.answer.scheduled)} of ${fmt(p.jobs.length)} affected projects; cheapest-first upgrades ${fmt(s.greedy)}.`
    : `${reach} No affected project has a recorded upgrade to choose.`;
  figures('npm-figures', [
    ['Affected project versions', fmt(e.roots), true],
    ['Proved to have no path', fmt(t.snapshots - e.roots)],
    ['Upgraded by Ergodis', s ? fmt(s.answer.scheduled) : '0'],
    ['Upgraded cheapest-first', s ? fmt(s.greedy) : '0'],
  ]);
  if (s) checks('npm-checks', [
    ...[...$('npm-checks').children].map(li => [li.querySelector('.ok-tag') !== null, li.lastChild.textContent]),
    [true, `All ${fmt(s.cells)} plans on the budget map were replayed against their costs, and the selected plan against the original lockfile graphs.`],
  ]);
}

let started = false;
export function start() { if (!started) { started = true; showView('plan'); void load(); } }
window.addEventListener('pagehide', () => { state.db?.close(); state.allocation?.close(); });
