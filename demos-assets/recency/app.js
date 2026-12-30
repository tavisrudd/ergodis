// Before the advisory: DuckDB tests recency signals against known advisories,
// Ergodis checks a policy of concerns across every dependency chain with a
// certificate, the page attributes a project's concerns to its direct
// dependencies, and one exact allocation table answers every upgrade budget.

import {DatabaseClient} from '/ergodis/sbom-workbench-assets/database-client.js';
import {source, greedy} from '/ergodis/sbom-workbench-assets/model.js';
import {DatalogClient} from '/ergodis/core/datalog-client.js';
import {AllocationClient} from '/ergodis/core/allocation-client.js';
import {$, el, fmt, ms, figures, table, within, checks, Picker} from '/ergodis/demos-assets/real-dependencies/ui.js';
import { highlight } from '/ergodis/core/highlight.js';

const FLAGS = {deprecated: 1, dormant: 2, fresh: 4, young_package: 8, stale: 16};
const LABELS = {all: 'All dated entries', deprecated: 'Deprecated', dormant: 'Dormant', fresh: 'Fresh', young_package: 'Young package', stale: 'Stale'};
const CHANGE_STEP = 50, DEFAULT_BUDGET = [256, 2];
const state = {db: null, loaded: null, mask: FLAGS.deprecated, result: null, snapshot: null, plan: null, surface: null, search: null, allocation: null, busy: false};
const html = document.documentElement;
// Structural outcomes for automated page checks; no imported text.
window.recencyPrototype = state;

const plural = (n, one, many = `${one}s`) => `${fmt(n)} ${n === 1 ? one : many}`;
const pct = x => `${(100 * x).toFixed(1)}%`;
const times = x => `${x.toFixed(1)} times`;
const day = t => t >= 0 ? new Date(t * 1000).toISOString().slice(0, 10) : 'unknown';
const tags = f => Object.entries(FLAGS).filter(([, bit]) => f & bit).map(([k]) => LABELS[k].toLowerCase()).join(', ');
const chosen = () => [...$('policy').querySelectorAll('input:checked')].map(i => i.value);

const rootPicker = new Picker({
  input: $('root-search'), list: $('root-suggestions'), count: $('root-count'), noun: 'project versions', limit: 4,
  key: row => row.id,
  haystack: row => `${row.repository} ${row.release}`,
  render: row => [`${row.repository} · ${row.release}`, `${plural(row.flagged, 'concern')} · dated ${day(row.as_of)}`],
  onPick: row => attribute(row.id),
});

function fail(error, id = 'lead') {
  $(id).textContent = `The analysis stopped: ${error?.message ?? error}. Reload the page to try again.`;
  html.dataset.recencyState = 'error';
}

function busy(on) {
  state.busy = on;
  for (const input of $('policy').querySelectorAll('input')) input.disabled = on;
}

// Load, then step 1: how each signal relates to known advisories.

async function load() {
  html.dataset.recencyState = 'loading';
  try {
    state.db = new DatabaseClient({workerURL: new URL('./database-worker.js', import.meta.url)});
    const began = performance.now();
    state.db.worker.addEventListener('message', ({data}) => {
      if (data.stage && html.dataset.recencyState === 'loading') $('lead').textContent = `${data.stage}… (${((performance.now() - began) / 1000).toFixed(0)} s)`;
    });
    state.loaded = await within(state.db.call('load'), 180, 'loading did not finish');
    const t = state.loaded.totals, rates = state.loaded.rates, base = rates.find(r => r.signal === 'all');
    const ratio = k => rates.find(r => r.signal === k).advisory_rate / base.advisory_rate, w = state.loaded.within;
    figures('figures', [['Projects', fmt(t.repositories)], ['Project versions', fmt(t.snapshots)], ['Package version entries', fmt(t.components)], ['Dependency links', fmt(t.edges)]]);
    $('lead').textContent = `Loaded ${fmt(t.repositories)} projects at ${fmt(t.snapshots)} versions: ${fmt(t.components)} package version entries and ${fmt(t.edges)} dependency links, with publish dates for ${fmt(t.dated)} entries.`;
    $('rates-answer').textContent = `Deprecated versions match a known advisory ${times(ratio('deprecated'))} as often as the average entry. Old versions do not, across packages: stale entries match ${times(ratio('stale'))} as often, and dormant packages ${times(ratio('dormant'))}. `
      + `Within one package, age does tell: where a package's oldest and newest pinned versions match at different rates, the oldest matches more often in ${fmt(w.older)} of ${fmt(w.older + w.newer)} packages. `
      + 'Dormant and fresh code point at threats an advisory cannot show: abandonment, takeover and hijacked releases.';
    table('rates', rates.map(r => ({signal: LABELS[r.signal], entries: fmt(r.entries), 'share of dated entries': r.signal === 'all' ? '100%' : pct(r.entries / base.entries),
      'match an advisory': pct(r.advisory_rate), 'compared with all': r.signal === 'all' ? '' : times(ratio(r.signal))})),
      {numeric: ['entries', 'share of dated entries', 'match an advisory', 'compared with all'], caption: 'Advisory matches are exact package versions from OSV, queried in 2026; older versions have had longer to collect advisories.'});
    for (const input of $('policy').querySelectorAll('input')) input.onchange = () => run();
    await run();
  } catch (error) { fail(error); }
}

// Step 2: the policy as rules, evaluated with a certificate and checked.

function rules(names) {
  return [...names.map(n => `concern(P) :- ${n}(P).`), 'concern(P) :- depends(P, Q), concern(Q).'].join('\n');
}

async function run() {
  if (state.busy) return;
  const names = chosen();
  $('rules').innerHTML = highlight(rules(names.length ? names : ['…']), 'datalog');
  if (!names.length) { $('carry-answer').textContent = 'Choose at least one concern.'; return; }
  const mask = names.reduce((m, n) => m | FLAGS[n], 0);
  busy(true); state.mask = mask; state.result = null;
  html.dataset.recencyState = 'running';
  $('carry-answer').textContent = 'Ergodis is following every dependency chain and checking the result…';
  const datalog = new DatalogClient();
  try {
    const input = await state.db.call('source', {bit: mask});
    const seeds = input.seeds.length, links = input.edges.length / 2;
    const answer = await datalog.evaluate(source(input.total, input.edges, input.seeds));
    const checked = await datalog.check();
    if (!checked.accepted || !checked.confirmed) throw Error('The certificate checker refused the result');
    const omitted = await datalog.check({omitted: answer.certificate.rules.length - 1});
    if (omitted.accepted) throw Error('The checker accepted a certificate with a missing derivation');
    const result = state.result = await state.db.call('check', {bit: mask, certificate: answer.certificate});
    const inv = result.inventory, carrying = inv.filter(r => r.carrying), direct = inv.reduce((a, r) => a + r.direct, 0), directCarrying = inv.reduce((a, r) => a + r.direct_carrying, 0);
    $('carry-answer').textContent = `${plural(seeds, 'package version entry is a concern', 'package version entries are concerns')}; through ${fmt(directCarrying)} of ${fmt(direct)} direct dependencies they reach ${fmt(carrying.length)} of ${fmt(inv.length)} project versions. `
      + `Ergodis evaluated the rules over ${fmt(links)} dependency links in ${ms(answer.evaluateMs)}, and the certificate check took ${ms(checked.checkMs)} on this device, so changing the policy gives a new proved answer at once.`;
    figures('carry-figures', [['Concerns', fmt(seeds), true], ['Entries depending on one', fmt(result.carrying - seeds)], ['Project versions reached', `${fmt(carrying.length)} of ${fmt(inv.length)}`],
      ['Direct dependencies bringing one in', `${fmt(directCarrying)} of ${fmt(direct)}`], ['Rules evaluated', ms(answer.evaluateMs)]]);
    checks('checks', [
      [true, `The independent checker accepted the certificate for ${plural(result.carrying, 'entry', 'entries')} that are or depend on a concern.`],
      [true, 'The checker rejected a copy with one derivation removed.'],
      [true, 'A separate breadth-first traversal found exactly the same set.'],
      [true, 'Every per-dependency count agrees with the checked set, and every chain shown stays inside it.'],
    ]);
    const ranked = [...inv].sort((a, b) => b.flagged - a.flagged || a.repository.localeCompare(b.repository));
    rootPicker.setItems(ranked, state.snapshot);
    $('attribution').hidden = false;
    await attribute(state.snapshot ?? ranked[0].id);
    await choose();
    html.dataset.recencyState = 'ready';
  } catch (error) { fail(error, 'carry-answer'); }
  finally { datalog.close?.(); busy(false); }
}

// Step 3: which direct dependencies bring a project's concerns in.

async function attribute(snapshot) {
  state.snapshot = snapshot; rootPicker.selected = snapshot; rootPicker.draw();
  const row = state.result.inventory[snapshot];
  const {flagged, rows} = await state.db.call('carriers', {bit: state.mask, snapshot});
  const carrying = rows.filter(r => r.flagged > 0);
  $('carrier-caption').textContent = flagged
    ? `${row.repository} · ${row.release} (dated ${day(row.as_of)}) has ${plural(flagged, 'concern')}; ${fmt(carrying.length)} of its ${plural(rows.length, 'direct dependency', 'direct dependencies')} bring them in. Choose a row to see a shortest chain.`
    : `${row.repository} · ${row.release} has no concerns under this policy.`;
  const shown = carrying.slice(0, 12);
  table('carriers', shown.map(r => ({'direct dependency': `${r.name} @ ${r.version}`, 'concerns beneath': fmt(r.flagged), 'share of the project’s': pct(r.flagged / flagged),
    'entries beneath': fmt(r.reach), 'itself': tags(r.flags) || '—'})), {numeric: ['concerns beneath', 'share of the project’s', 'entries beneath'],
    caption: carrying.length > shown.length ? `The ${shown.length} direct dependencies bringing in the most; ${fmt(carrying.length - shown.length)} more bring in some.` : undefined});
  const body = $('carriers').querySelector('tbody');
  if (body) [...body.rows].forEach((tr, i) => { tr.tabIndex = 0; tr.style.cursor = 'pointer'; tr.onclick = tr.onkeydown = e => { if (e.type === 'click' || e.key === 'Enter') explain(shown[i]); }; });
  if (shown.length) await explain(shown[0]); else { $('path').replaceChildren(); $('path-caption').textContent = ''; }
}

async function explain(row) {
  const nodes = await state.db.call('chain', {bit: state.mask, start: row.component});
  const last = nodes.length - 1;
  $('path-caption').textContent = `A shortest chain from ${row.name} @ ${row.version} to a concern has ${plural(last, 'link')}. Each link is in the original graph and each entry is in the checked set.`;
  $('path').replaceChildren(...nodes.map((n, i) => {
    // Name and role share the grid row; the details take a full-width second line.
    const li = el('li', undefined, i === last ? 'node hit' : 'node'), detail = [`published ${day(n.published)}`];
    if (n.libyear_hundredths > 0) detail.push(`${(n.libyear_hundredths / 100).toFixed(1)} years behind, ${plural(n.behind, 'newer release')}`);
    if (n.flags) detail.push(tags(n.flags));
    const role = i === last ? 'the concern' : i === 0 ? 'direct dependency' : `${plural(last - i, 'link')} from the concern`;
    const more = el('span', detail.join(' · '), 'layer');
    more.style.gridColumn = '1 / -1'; more.style.textAlign = 'left';
    li.append(el('span', `${n.name} @ ${n.version}`, 'pkg'), el('span', role, 'layer'), more);
    return li;
  }));
}

// Step 4: one exact table for every upgrade budget, compared with cheapest-first.

async function choose() {
  const plan = state.plan = await state.db.call('portfolio', {mask: state.mask});
  state.allocation?.close();
  state.allocation = null;
  $('decision').hidden = false;
  if (!plan.jobs.length) {
    $('plan').hidden = true;
    $('plan-answer').textContent = 'No project has a later recorded release that halves its concerns under this policy, so there is nothing to choose.';
    figures('plan-figures', [['Projects that can halve their concerns', '0']]);
    return;
  }
  const allocation = state.allocation = new AllocationClient({timeoutMs: 120000});
  await allocation.prepare(plan.input);
  const grid = [];
  for (let a = 0; a <= plan.maxima[0]; a += 32) for (let b = 0; b <= plan.maxima[1]; b++) grid.push([a, b]);
  const started = performance.now(), {result} = await allocation.surface(grid), surfaceMs = performance.now() - started;
  const gaps = grid.map((c, i) => result.answers[i].scheduled - greedy(plan.jobs, c).scheduled);
  state.surface = {grid, result, surfaceMs, gaps, wins: gaps.filter(g => g > 0).length, maxGap: Math.max(0, ...gaps)};
  await applyBudget([DEFAULT_BUDGET[0], Math.min(DEFAULT_BUDGET[1], plan.maxima[1])]);
  $('plan').hidden = false;
}

async function applyBudget(capacity) {
  const {grid, result} = state.surface, index = grid.findIndex(c => c[0] === capacity[0] && c[1] === capacity[1]);
  const answer = index >= 0 ? result.answers[index] : (await state.allocation.query([capacity])).result.answers[0];
  const replayed = await state.db.call('replay', {answer, capacity});
  state.search = {capacity, answer, replayed, greedy: greedy(state.plan.jobs, capacity).scheduled};
  renderPlan();
}

function renderPlan() {
  const p = state.plan, s = state.search, f = state.surface, [changes, majors] = s.capacity, gap = s.answer.scheduled - s.greedy;
  figures('plan-figures', [['Upgraded by Ergodis', fmt(s.answer.scheduled), true], ['Upgraded cheapest-first', fmt(s.greedy)], ['Projects that can halve their concerns', fmt(p.jobs.length)], ['Projects that cannot', fmt(p.stuck)]]);
  $('plan-answer').textContent = `Within ${fmt(changes * CHANGE_STEP)} package-version changes and ${plural(majors, 'major-version upgrade')}, Ergodis upgrades ${fmt(s.answer.scheduled)} of ${fmt(p.jobs.length)} projects that can halve their concerns, and the table proves no plan upgrades more; cheapest-first upgrades ${fmt(s.greedy)}. `
    + `One table built in ${ms(f.surfaceMs)} answers all ${fmt(f.grid.length)} budgets on the map. `
    + (f.wins ? `At ${fmt(f.wins)} of them the exact choice upgrades more projects than cheapest-first, by up to ${plural(f.maxGap, 'project')}; at the rest both reach the most possible.` : 'At every one, cheapest-first happens to reach the most possible, but only the table proves it.');
  $('selected-title').textContent = `${plural(s.answer.scheduled, 'upgrade')} within this budget`;
  $('selected-summary').textContent = gap > 0 ? `That is ${plural(gap, 'more project')} than cheapest-first.` : 'That is the same count as cheapest-first.';
  $('usage').replaceChildren(...[[0, 'Package-version changes', CHANGE_STEP], [1, 'Major-version upgrades', 1]].map(([i, label, scale]) => {
    const row = el('div'), bar = el('div', undefined, 'bar'), fill = el('span');
    fill.style.width = `${s.capacity[i] ? 100 * s.replayed.used[i] / s.capacity[i] : 0}%`;
    bar.append(fill);
    row.append(el('span', `${label}: ${fmt(s.replayed.used[i] * scale)} used of ${fmt(s.capacity[i] * scale)}`), bar);
    return row;
  }));
  table('upgrades', s.replayed.selected.map(r => ({project: r.repository, from: r.from, to: r.to, concerns: `${fmt(r.before)} → ${fmt(r.after)}`, 'package-version changes': fmt(r.changes)})),
    {numeric: ['package-version changes'], caption: s.replayed.selected.length ? 'Each upgrade was replayed against the original lockfile graphs: a later release of the same project, at least halving its concerns, within the budget.' : 'No upgrade fits this budget.'});
  drawMap();
}

function drawMap() {
  const {grid, result, gaps} = state.surface, s = state.search, map = $('map'), maxB = state.plan.maxima[1];
  let marked = 0;
  const rows = [...new Set([0, 1, 2, 3, 4, 8, 16, maxB].filter(n => n <= maxB))].sort((a, b) => b - a);
  const maximum = Math.max(1, ...result.answers.map(a => a.scheduled)), nodes = [el('span')];
  map.style.setProperty('--columns', 9);
  for (let a = 0; a <= 512; a += 64) nodes.push(el('span', a === 0 ? '0' : `${a * CHANGE_STEP / 1000}k`, 'tick'));
  for (const b of rows) {
    nodes.push(el('span', b, 'tick row-tick'));
    for (let a = 0; a <= 512; a += 64) {
      const i = grid.findIndex(c => c[0] === a && c[1] === b), answer = result.answers[i], share = 100 * answer.scheduled / maximum;
      const cell = el('button', answer.scheduled);
      cell.type = 'button';
      cell.style.setProperty('--shade', `${share}%`);
      if (share > 55) cell.dataset.dark = '';
      // Budgets where cheapest-first leaves a project behind.
      if (gaps[i] > 0) { cell.style.outline = '2px solid var(--c-accent)'; cell.style.outlineOffset = '-2px'; cell.dataset.exactWins = ''; marked++; }
      cell.setAttribute('aria-pressed', String(s.capacity[0] === a && s.capacity[1] === b));
      cell.setAttribute('aria-label', `${answer.scheduled} upgrades with ${fmt(a * CHANGE_STEP)} package-version changes and ${b} major-version upgrades`);
      cell.onclick = async () => { if (state.busy) return; busy(true); try { await applyBudget([a, b]); } catch (error) { fail(error, 'plan-answer'); } finally { busy(false); } };
      nodes.push(cell);
    }
  }
  map.replaceChildren(...nodes);
  $('map-note').textContent = `Select a cell to read its plan; each is a lookup in the same table. ${marked ? `Outlined cells are budgets where cheapest-first upgrades fewer projects. ` : ''}“k” is thousands of changes.`;
}

load();
