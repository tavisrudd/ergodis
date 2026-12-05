// "What Ergodis is for": four small live panels adapted from the core
// overview, a measured strip generated from the comparison data by the claim
// module, and the track map from the tour manifest.
import { RepairClient, formatPower, planExponent, replay, stripe } from '/ergodis/core/repair-model.js';
import { AllocationClient } from '/ergodis/core/allocation-client.js';
import { budgets, heatmapSvg, source } from '/ergodis/core/budget-model.js';
import { CampaignSessionClient } from '/ergodis/core/session-client.js';
import { CHECK_BUDGET, PLANS, SHORTCUTS, campaignSpec, compositionRequest } from '/ergodis/core/shortcut-model.js';
import { PACKAGES, readCertificate } from '/ergodis/core/blast-model.js';
import { DatalogClient } from '/ergodis/core/datalog-client.js';
import { loadComparisons, compareRow, summariseGroup, incompleteLine, solverFamily, formatMs, formatRatio } from '/ergodis/demos-assets/kit/claims.js';
import { tourTracks } from '/ergodis/demos-assets/kit/tour.js';

const $ = id => document.getElementById(id);
const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const ms = value => value < 10 ? `${value.toFixed(1)} ms` : `${Math.round(value)} ms`;
const count = n => n.toLocaleString('en-US');
const WORDS = ['no', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten', 'eleven', 'twelve'];
const spell = n => WORDS[n] ?? count(n);

async function shrink() {
  const disks = 64, fragments = stripe(disks), client = new RepairClient();
  $('shrink-plans').innerHTML = formatPower(planExponent(disks));
  try {
    const { result, solve_ms } = await client.solve(fragments);
    if (!replay(fragments, result.local_labels).repairs) throw Error('the plan did not replay');
    $('shrink-steps').textContent = count(result.transitions_examined);
    $('shrink-time').textContent = ms(solve_ms);
    $('shrink-cost').textContent = result.cost;
  } finally { client.close(); }
}

async function reuse() {
  const client = new AllocationClient();
  try {
    await client.prepare(source().input);
    const { result } = await client.surface(budgets());
    $('reuse-map').innerHTML = heatmapSvg(result.answers).svg;
    const each = 1000 * result.query_output_ms / result.answers.length;
    $('reuse-note').textContent = `Preparation took ${ms(result.build_ms)}; the table then answered ${count(result.answers.length)} budgets at about ${each < 10 ? each.toFixed(1) : Math.round(each)} µs each, and every plan was replayed.`;
  } finally { client.close(); }
}

async function check() {
  const sessions = new CampaignSessionClient(), composer = new RepairClient();
  try {
    await sessions.ready();
    const best = (await composer.compose(compositionRequest())).result.cost;
    const rows = [];
    for (const shortcut of [SHORTCUTS[0], SHORTCUTS[2]]) {
      const id = `demos-start-${crypto.randomUUID()}`;
      await sessions.create(id, campaignSpec(shortcut.kind));
      const { transition } = (await sessions.apply(id, { command: 'Check', budget: CHECK_BUDGET })).response;
      if (transition.outcome === 'Refuted') {
        const kept = (await composer.compose(compositionRequest(label => !label.values[shortcut.kind]))).result.cost;
        rows.push(`<div class="verdict refuted"><b>Refuted</b><span>${escape(shortcut.title)}</span><small>It loses the cheapest repair: trusting it costs ${kept} reads instead of ${best}.</small></div>`);
      } else if (transition.outcome === 'Admitted') {
        rows.push(`<div class="verdict admitted"><b>Proved safe</b><span>${escape(shortcut.title)}</span><small>All ${count(PLANS)} read plans were checked; the search shrinks and gives the same answer.</small></div>`);
      } else rows.push(`<div class="verdict"><b>Unchecked</b><span>${escape(shortcut.title)}</span><small>The check did not finish within its budget.</small></div>`);
    }
    $('check-verdicts').innerHTML = rows.join('');
  } finally { sessions.close(); composer.close(); }
}

async function prove() {
  const client = new DatalogClient();
  try {
    const { dataset: registry } = await client.generate({ module: './blast-model.js', fn: 'ecosystem', args: [PACKAGES] });
    const { certificate } = await client.evaluate({ build: { module: './blast-model.js', fn: 'ladderSource' } });
    const read = readCertificate(registry.total, certificate);
    const checked = await client.check({ replay: false });
    if (!checked.accepted) throw Error('the certificate was rejected');
    $('proof-affected').textContent = count(read.tuples.length);
    $('proof-safe').textContent = count(registry.total - read.tuples.length);
  } finally { client.close(); }
}

// ---------------------------------------------------------------------------
// Measured strip: at most five rows, each computed by the claim module from
// the same data the Benchmarks page draws. Losses stay in.

const STRIP = [
  {key: 'matched:application-operations', row: '100,000 cloud repairs', problem: 'Batch 100,000 cloud repairs, one budget'},
  {key: 'matched:precedence-budget-grid', problem: 'Every budget of a rollout schedule, 18 graphs'},
  {key: 'matched:root-certified-scheduling', problem: 'Schedule 18 demands with an optimality certificate'},
  {key: 'matched:datalog-z3', problem: g => `Recursive rules on ${spell(g.rows.length)} generated graphs, one thread`},
  {key: 'access:access', largest: true, problem: g => `Access audit, ${g.rows.at(-1).human}, one thread`},
];

function stripRow(spec, groups) {
  const group = groups.find(g => g.key === spec.key);
  if (!group) { console.warn(`Measured strip: no comparison group "${spec.key}"`); return ''; }
  const link = `/ergodis/demos/benchmarks#${group.anchor}`;
  const problem = typeof spec.problem === 'function' ? spec.problem(group) : spec.problem;
  let result, detail;
  const row = spec.largest ? group.rows.at(-1) : spec.row ? group.rows.find(r => r.label === spec.row) : null;
  if (row) {
    const c = compareRow(row), vs = c.best ? escape(solverFamily(c.best)) : '';
    result = c.outcome === 'win' ? `<strong>${formatRatio(c.ratio)} faster</strong> than ${vs}`
      : c.outcome === 'loss' ? `<strong class="loss">${formatRatio(c.ratio)} slower</strong> than ${vs}`
      : c.outcome === 'level' ? `<strong>Level</strong> with ${vs}` : c.outcome === 'only' ? '<strong>Only Ergodis finished</strong>' : 'No completed comparison';
    detail = c.best && c.ours ? `${formatMs(c.ours.ms)} against ${formatMs(c.best.ms)}` : '';
  } else {
    const s = summariseGroup(group), n = group.rows.length;
    const bits = [];
    if (s.wins.length) bits.push(`<strong>faster on ${s.wins.length === n ? `all ${spell(n)}` : `${spell(s.wins.length)} of ${spell(n)}`}</strong> (${formatRatio(s.winRange[0])} to ${formatRatio(s.winRange[1])})`);
    if (s.only.length) bits.push(`only finisher on ${spell(s.only.length)}`);
    if (s.level.length) bits.push(`level on ${spell(s.level.length)}`);
    if (s.losses.length) bits.push(`<strong class="loss">slower on ${spell(s.losses.length)}</strong> (up to ${formatRatio(s.lossRange[1])})`);
    const rivals = [...new Set(s.results.filter(r => r.best).map(r => solverFamily(r.best)))];
    result = `${bits.join(', ')}${rivals.length ? `, against ${rivals.map(escape).join(' and ')}` : ''}`;
    detail = incompleteLine(group.rows, group).map(escape).join('. ');
  }
  return `<li><span class="m-problem">${escape(problem)}</span><span class="m-result">${result}${detail ? `<small>${detail}</small>` : ''}</span><a class="m-link" href="${link}" aria-label="${escape(problem)}: all results">Results</a></li>`;
}

async function measured() {
  const groups = await loadComparisons();
  const rows = STRIP.map(spec => stripRow(spec, groups)).filter(Boolean);
  $('measured').innerHTML = rows.length ? `<ol class="measured-list">${rows.join('')}</ol>` : '<p class="idea-note">Comparison unavailable.</p>';
}

async function trackMap() {
  const tracks = await tourTracks;
  $('track-map').innerHTML = tracks.filter(t => !t.chapters.some(c => c.route === '/demos')).map(t => `<li><a href="/ergodis${t.chapters[0].route}"><strong>${escape(t.title)}</strong></a><span>${t.chapters.map(c => `<a href="/ergodis${c.route}">${escape(c.title)}</a>`).join('<i aria-hidden="true"> · </i>')}</span></li>`).join('');
}

const fail = (id, error) => {
  console.warn(`Start panel ${id} failed`, error);
  const el = $(id);
  if (el) el.innerHTML = '<span class="idea-note">Could not run in this browser.</span>';
};
trackMap().catch(error => fail("track-map", error));
await Promise.all([
  measured().catch(error => fail('measured', error)),
  shrink().catch(error => fail('shrink-steps', error)),
  reuse().catch(error => fail('reuse-note', error)),
  check().catch(error => fail('check-verdicts', error)),
  prove().catch(error => fail('proof-affected', error)),
]);
document.body.dataset.ready = 'true';
