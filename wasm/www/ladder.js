// The live scaling ladder shared by the Datalog pages: the same query at a
// ladder of sizes, each generated, evaluated and certificate-checked in its
// own worker, drawn on a log–log chart with a table view. The visitor can
// stop it; stopping terminates the worker.
import { DatalogClient } from './datalog-client.js';
import { drawChart, formatCount, formatMs, slope } from './scaling-chart.js';

const SERIES = [
  { key: 'loadMs', label: 'Load: encode and admit the source', short: 'load', slot: 1 },
  { key: 'evaluateMs', label: 'Evaluate and write the certificate', short: 'evaluate', slot: 2 },
  { key: 'checkMs', label: 'Check the certificate', short: 'check', slot: 3 },
];
const count = n => n.toLocaleString('en-US');

/** How a time grew against the input, in words, from the fitted exponent. */
function growth(rows, key) {
  const k = slope(rows, key);
  if (k === null) return null;
  return k < 0.8 ? 'less than in proportion to the input' : k <= 1.25 ? 'roughly in proportion to the input' : 'faster than the input';
}

/**
 * Run the ladder. `spec` names the model module, its generator `generate`
 * (called with the size) and its worker source builder `source` (called with
 * the generated dataset and `args`), the sizes, a unit noun for the size, and
 * `measure(result)` returning `{ x, derived }` (input facts and derived
 * facts) for a row, and optionally `note(rows)`, a closing sentence.
 * Elements: #ladder, #ladder-table, #ladder-status, #ladder-stop and
 * #ladder-summary.
 */
export function ladder(spec) {
  const $ = id => document.getElementById(id);
  const button = $('ladder-stop');
  let client, rows = [], running = false;
  const render = () => {
    drawChart($('ladder'), {
      rows, series: SERIES,
      label: `Browser time to load, evaluate and check against input facts, ${rows.length} sizes`,
      tooltip: row => `<br>${count(row.size)} ${spec.unit} · ${count(row.derived)} derived · generated in ${formatMs(row.generateMs)}`,
    });
    $('ladder-table').innerHTML = `<tr><th>${spec.unit[0].toUpperCase()}${spec.unit.slice(1)}</th><th class="num">Input facts</th><th class="num">Derived</th><th class="num">Generate</th><th class="num">Load</th><th class="num">Evaluate</th><th class="num">Check</th></tr>${rows.map(row => `<tr><td>${count(row.size)}</td><td class="num">${count(row.x)}</td><td class="num">${count(row.derived)}</td><td class="num">${formatMs(row.generateMs)}</td><td class="num">${formatMs(row.loadMs)}</td><td class="num">${formatMs(row.evaluateMs)}</td><td class="num">${formatMs(row.checkMs)}</td></tr>`).join('')}`;
    const [a, b] = [rows[0], rows.at(-1)];
    if (rows.length >= 3) {
      const evaluate = growth(rows, 'evaluateMs'), check = growth(rows, 'checkMs');
      $('ladder-summary').textContent = `From ${formatCount(a.x)} to ${formatCount(b.x)} input facts, ${Math.round(b.x / a.x).toLocaleString('en-US')} times more, evaluation went from ${formatMs(a.evaluateMs)} to ${formatMs(b.evaluateMs)} and the check from ${formatMs(a.checkMs)} to ${formatMs(b.checkMs)}. Over the largest sizes measured here, evaluation grew ${evaluate} and the check ${check}. Small sizes are dominated by fixed costs, and times vary from run to run and machine to machine.${spec.note ? ` ${spec.note(rows)}` : ''}`;
    }
  };
  const stop = message => {
    client?.close(); client = undefined; running = false;
    button.textContent = 'Run again'; button.disabled = false;
    $('ladder-status').textContent = message;
  };
  async function run() {
    running = true; rows = [];
    button.textContent = 'Stop'; button.disabled = false;
    $('ladder-summary').textContent = '';
    client = new DatalogClient();
    const mine = client;
    try {
      for (const [i, size] of spec.sizes.entries()) {
        const step = `Size ${i + 1} of ${spec.sizes.length}: ${count(size)} ${spec.unit}`;
        $('ladder-status').textContent = `${step}, generating…`;
        const { generateMs } = await mine.generate({ module: spec.module, fn: spec.generate, args: [size], reply: false },
          ({ fraction }) => { $('ladder-status').textContent = `${step}, generating… ${Math.round(100 * fraction)}%`; });
        $('ladder-status').textContent = `${step}, evaluating…`;
        const result = await mine.evaluate({ build: { module: spec.module, fn: spec.source, args: spec.args ?? [] } });
        $('ladder-status').textContent = `${step}, checking…`;
        const checked = await mine.check({ replay: false });
        if (!checked.accepted) throw Error(`The checker refused the certificate at ${count(size)} ${spec.unit}`);
        rows.push({ size, generateMs, sourceBytes: result.sourceBytes, loadMs: result.loadMs, evaluateMs: result.evaluateMs + result.certificateMs, checkMs: checked.checkMs, ...spec.measure(result) });
        render();
      }
      stop(`All ${spec.sizes.length} sizes evaluated and every certificate accepted.`);
      document.documentElement.dataset.ladder = 'done';
    } catch (error) {
      if (client === mine) stop(`Could not run: ${error.message ?? error}`);
    }
  }
  button.addEventListener('click', () => {
    if (running) { const done = rows.length; stop(`Stopped after ${done} of ${spec.sizes.length} sizes.`); }
    else run();
  });
  return run;
}
