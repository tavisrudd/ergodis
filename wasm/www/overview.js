import { RepairClient, formatPower, planExponent, replay, stripe } from './repair-model.js';
import { AllocationClient } from './allocation-client.js';
import { budgets, heatmapSvg, source } from './budget-model.js';
import { CampaignSessionClient } from './session-client.js';
import { CHECK_BUDGET, PLANS, SHORTCUTS, campaignSpec, compositionRequest } from './shortcut-model.js';
import { PACKAGES, dependents, reach, readCertificate } from './blast-model.js';
import { DatalogClient } from './datalog-client.js';
import { mountSolverComparisons } from './solver-comparisons.js';
import { comparisonOutcome, solverName, summarizeComparisons } from './overview-data.js';
import { formatMs, formatRatio } from './scaling-chart.js';

const $ = id => document.getElementById(id);
const ms = value => value < 10 ? `${value.toFixed(1)} ms` : `${Math.round(value)} ms`;

async function shrink() {
  const disks = 64, fragments = stripe(disks), client = new RepairClient();
  $('shrink-plans').innerHTML = formatPower(planExponent(disks));
  try {
    const { result, solve_ms } = await client.solve(fragments);
    if (!replay(fragments, result.local_labels).repairs) throw Error('replay failed');
    $('shrink-steps').textContent = result.transitions_examined.toLocaleString('en-US');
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
    const perAnswer = 1000 * result.query_output_ms / result.answers.length;
    $('reuse-note').textContent = `Prepared once in ${ms(result.build_ms)}, then ${result.answers.length.toLocaleString('en-US')} budgets at about ${perAnswer < 10 ? perAnswer.toFixed(1) : Math.round(perAnswer)} µs each, every plan replayed.`;
  } finally { client.close(); }
}

async function check() {
  const sessions = new CampaignSessionClient(), composer = new RepairClient();
  try {
    await sessions.ready();
    const best = (await composer.compose(compositionRequest())).result.cost;
    const rows = [];
    for (const shortcut of [SHORTCUTS[0], SHORTCUTS[2]]) {
      const id = `overview-${crypto.randomUUID()}`;
      await sessions.create(id, campaignSpec(shortcut.kind));
      const { transition } = (await sessions.apply(id, { command: 'Check', budget: CHECK_BUDGET })).response;
      if (transition.outcome === 'Refuted') {
        const kept = (await composer.compose(compositionRequest(label => !label.values[shortcut.kind]))).result.cost;
        rows.push(`<div class="verdict refuted"><b>Refuted</b><span>${shortcut.title}</span><small>It discards valid repairs, including the cheapest: trusting it costs ${kept} reads instead of ${best}.</small></div>`);
      } else if (transition.outcome === 'Admitted') {
        rows.push(`<div class="verdict admitted"><b>Admitted</b><span>${shortcut.title}</span><small>All ${PLANS.toLocaleString('en-US')} read plans checked; the search shrinks 16-fold with the same answer.</small></div>`);
      } else rows.push(`<div class="verdict"><b>Unchecked</b><span>${shortcut.title}</span><small>${String(transition.outcome)}</small></div>`);
    }
    $('check-verdicts').innerHTML = `<p class="status" style="margin:0 0 .2rem">Repairing a lost block from four racks:</p>${rows.join('')}`;
  } finally { sessions.close(); composer.close(); }
}

async function prove() {
  const client = new DatalogClient();
  try {
    const { dataset: registry } = await client.generate({ module: './blast-model.js', fn: 'ecosystem', args: [PACKAGES] });
    const { certificate, evaluateMs } = await client.evaluate({ build: { module: './blast-model.js', fn: 'ladderSource' } });
    const read = readCertificate(registry.total, certificate);
    const vulnerable = read.tuples[read.rules.indexOf(0)];
    const distance = reach(registry.total, dependents(registry.total, registry.edges), vulnerable);
    if (distance.some((d, id) => (d >= 0) !== (read.derivation[id] >= 0))) throw Error('graph search disagrees');
    const checked = await client.check({ replay: false });
    if (!checked.accepted) throw Error('certificate rejected');
    $('proof-packages').textContent = registry.total.toLocaleString('en-US');
    $('proof-affected').textContent = read.tuples.length.toLocaleString('en-US');
    $('proof-safe').textContent = (registry.total - read.tuples.length).toLocaleString('en-US');
    $('proof-evaluate').textContent = ms(evaluateMs);
    $('proof-check').textContent = ms(checked.checkMs);
  } finally { client.close(); }
}

function fitVerdict(data) {
  const summary = summarizeComparisons(data.groups);
  const losses = summary.losses.map(loss => `${loss.solver} wins on ${loss.input}`);
  $('fit-verdict').textContent = `Ergodis has the lower reported time in ${summary.wins} of the ${summary.total} ${summary.total === 1 ? 'comparison' : 'comparisons'} with current timings${losses.length ? `; ${losses.join('; ')}` : ''}.${summary.ties ? ` ${summary.ties} ${summary.ties === 1 ? 'comparison is' : 'comparisons are'} tied.` : ''} Each comparison is one input in a current plot against its fastest eligible completed control. Cold, warm, one-thread and fastest-thread cohorts are counted separately. Historical reference plots and mixed-date Datalog plots are excluded.${summary.incomplete ? ` ${summary.incomplete} ${summary.incomplete === 1 ? 'input lacks' : 'inputs lack'} complete timings for both sides and ${summary.incomplete === 1 ? 'has' : 'have'} no speed ratio.` : ''} On the summary rows marked ✓, Ergodis also returns a certificate that an independent checker accepts; each row states whether building and checking are included in its time.`;
  $('fit-verdict').hidden = false;
  datalogComparisons(data);
}
function datalogComparisons(data) {
  const threaded = data?.groups.find(group => group.id === 'datalog-threads');
  const dates = threaded?.measurement_dates;
  for (const row of document.querySelectorAll('#fit-table [data-datalog-input]')) {
    const input = threaded?.rows.find(input => input.label === row.dataset.datalogInput);
    const result = comparisonOutcome(input);
    row.classList.remove('win', 'loss');
    delete row.dataset.faster;
    const winnerPrefix = dates ? 'Mixed dates: ' : threaded?.historical ? 'Historical: ' : '';
    row.querySelector('[data-winner]').textContent = winnerPrefix + result.winner;
    row.cells[2].classList.toggle('faster', Boolean(result.className));
    row.cells[1].textContent = result.best ? solverName(result.best) : 'Soufflé 2.5';
    row.querySelector('[data-ratio]').textContent = result.text ?? `${result.ratio > 1 ? `${formatRatio(result.ratio)} faster; ` : ''}${solverName(result.ours)} ${formatMs(result.ours.ms)} versus ${solverName(result.best)} ${formatMs(result.best.ms)}`;
    const dateFormat = new Intl.DateTimeFormat('en-US', { dateStyle: 'long', timeZone: 'UTC' });
    const monthFormat = new Intl.DateTimeFormat('en-US', { month: 'long', year: 'numeric', timeZone: 'UTC' });
    const timingDates = dates && result.best
      ? `Ergodis was measured on ${dateFormat.format(new Date(dates.ergodis))}. ${solverName(result.best)} retains its ${monthFormat.format(new Date(result.best.id === 'z3' ? dates.z3 : dates.souffle))} measurements. Ratios divide reported means from different dates.`
      : 'Historical cohort from October 2026, before later evaluator changes.';
    row.querySelector('[data-clock]').textContent = result.best ? `${timingDates} Geometric means of native process times at each engine’s fastest measured thread count, including fact reads, evaluation and output. Ergodis also returns a checked certificate; proof construction and checking are separate. See the threaded Datalog plot above.` : 'Ergodis also returns a certificate; proof construction and checking are separate from the evaluator timing.';
    if (result.className) {
      row.classList.add(result.className);
      row.dataset.faster = result.className === 'win' ? 'Ergodis' : solverName(result.best);
      if (result.className === 'win') {
        const mark = document.createElement('span');
        mark.className = 'check-key'; mark.title = 'Also returns a checked certificate'; mark.textContent = ' ✓';
        row.querySelector('[data-winner]').append(mark);
      }
    }
  }
}

const comparisons = mountSolverComparisons($('matched-solver-results')).then(fitVerdict).catch(error => {
  datalogComparisons(null);
  $('matched-solver-results').textContent = error.message;
});

const fail = (id, error) => { $(id).innerHTML = `<p class="status">Could not run: ${String(error.message ?? error)}</p>`; };
await Promise.all([
  comparisons,
  shrink().catch(error => fail('shrink-steps', error)),
  reuse().catch(error => fail('reuse-note', error)),
  check().catch(error => fail('check-verdicts', error)),
  prove().catch(error => fail('proof-affected', error)),
]);
document.documentElement.dataset.ready = 'true';
