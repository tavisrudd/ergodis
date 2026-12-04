import { AllocationClient } from './allocation-client.js';
import { CLASSES, MAXIMA, budgets, columns, heatmapSvg, rows, source, summarize } from './budget-model.js';

const $ = id => document.getElementById(id);
const ms = value => value < 10 ? `${value.toFixed(1)} ms` : `${Math.round(value)} ms`;
const { input, owner } = source();
const cells = budgets();

$('job-table').innerHTML = `<tr><th>Repair</th><th>Count</th><th>Ways to run it (network GB, disk minutes)</th></tr>${CLASSES.map(c => `<tr><td>${c.name}</td><td class="num">${c.count}</td><td>${c.ways.map(([name, net, disk]) => `${name} <span class="muted">(${net}, ${disk})</span>`).join(' · ')}</td></tr>`).join('')}`;
$('max-x').textContent = MAXIMA[0];
$('budget-status').textContent = 'Ready. Preparing builds one exact table, then answers all of the budgets from it.';

let answers = [], locked = 0, prepared = false;
function select(index) {
  const answer = answers[index], [net, disk] = cells[index];
  const { counts, used } = summarize(answer.choices, owner);
  $('selection').innerHTML = `<h3>${answer.scheduled} of ${owner.length} repairs</h3>
    <p>Budget: ${net} GB of network transfer and ${disk} minutes of disk time. No plan finishes more.</p>
    <table class="methods"><tr><th>Repair</th>${['Local', 'Mixed', 'Remote'].map(w => `<th class="num">${w}</th>`).join('')}<th class="num">Skipped</th></tr>
    ${CLASSES.map((c, i) => `<tr><td>${c.name}</td>${['Local rebuild', 'Mixed', 'Remote copy'].map(w => { const k = c.ways.findIndex(([name]) => name === w); return `<td class="num">${k < 0 ? '–' : counts[i].ways[k]}</td>`; }).join('')}<td class="num">${counts[i].skipped}</td></tr>`).join('')}</table>
    <div class="usage">${[['Network', used[0], MAXIMA[0], 'GB'], ['Disk time', used[1], MAXIMA[1], 'min']].map(([name, value, cap, unit]) => `<div><span>${name}: ${value} of ${cap} ${unit} used</span><span class="bar"><span style="width:${cap ? Math.min(100, 100 * value / cap) : 0}%"></span></span></div>`).join('')}</div>
    <p class="badge">Plan replayed: it fits both budgets and finishes ${answer.scheduled} repairs.</p>`;
  const mark = $('heatmap').querySelector('.mark');
  mark.setAttribute('x', index % columns); mark.setAttribute('y', rows - 1 - Math.floor(index / columns));
  mark.setAttribute('visibility', 'visible');
}

$('build').addEventListener('click', async () => {
  $('build').disabled = true;
  $('build').textContent = 'Preparing…';
  $('progress').style.width = '0';
  $('budget-status').textContent = 'Building the table in your browser…';
  const client = new AllocationClient({ onProgress: p => { $('progress').style.width = `${100 * (p.phase === 'build' ? p.completed_jobs / p.total_jobs : 1)}%`; } });
  try {
    await client.prepare(input);
    const { result } = await client.surface(cells);
    answers = result.answers;
    prepared = true;
    $('progress').style.width = '100%';
    $('fig-budgets').textContent = answers.length.toLocaleString('en-US');
    $('fig-build').textContent = ms(result.build_ms);
    $('fig-query').textContent = ms(result.query_output_ms);
    $('fig-checked').textContent = result.witnesses_verified ? 'All' : 'Failed';
    $('budget-status').textContent = `One table, ${answers.length.toLocaleString('en-US')} exact answers. Each came with its own plan, replayed against its budget.`;
    const { max, svg } = heatmapSvg(answers);
    $('heatmap').innerHTML = svg;
    $('ramp').style.background = 'linear-gradient(to right, color-mix(in oklab, var(--c-accent) 8%, var(--c-surface-2)), var(--c-accent))';
    $('ramp-max').textContent = `${max} repairs`;
    $('surface-section').hidden = false;
    const map = $('heatmap').querySelector('svg');
    const pick = event => {
      const cell = event.target.closest('rect.cell');
      if (cell) select(Number(cell.dataset.i));
    };
    map.addEventListener('pointermove', event => { if (!locked) pick(event); });
    // A click pins the selected budget; a second click releases it.
    map.addEventListener('click', event => { locked ^= 1; pick(event); });
    select(cells.findIndex(([x, y]) => x === 150 && y === 224));
    document.documentElement.dataset.ready = 'true';
  } catch (error) {
    $('budget-status').textContent = `Could not prepare the table: ${error.message}`;
  } finally { client.close(); $('build').disabled = false; $('build').textContent = prepared ? 'Prepare again' : 'Prepare'; }
});
$('build').click();
