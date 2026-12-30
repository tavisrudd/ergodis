// The front page's examples: each runs one small problem through the solver's
// WebAssembly build when the reader asks for it, and says how long that took.
// No solver starts before the first click.
import { RepairClient, planExponent, replay, stripe } from '/ergodis/core/repair-model.js';
import { AllocationClient } from '/ergodis/core/allocation-client.js';
import { CLASSES, MAXIMA, STEPS, budgets, columns, rows } from '/ergodis/core/budget-model.js';
import { CampaignSessionClient } from '/ergodis/core/session-client.js';
import { CHECK_BUDGET, PLANS, SHORTCUTS, campaignSpec, compositionRequest } from '/ergodis/core/shortcut-model.js';
import { dependents, packageName, readCertificate } from '/ergodis/core/blast-model.js';
import { DatalogClient } from '/ergodis/core/datalog-client.js';
import { drawBudgetMap } from '/ergodis/demos-assets/budgets/budget-map.js';

const $ = id => document.getElementById(id);
const count = n => n.toLocaleString('en-US');
const ms = value => value < 1 ? `${value.toFixed(2)} ms` : value < 10 ? `${value.toFixed(1)} ms` : `${Math.round(value)} ms`;
const SVG = 'http://www.w3.org/2000/svg';
const shape = (name, attributes, parent) => {
  const node = document.createElementNS(SVG, name);
  for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
  parent?.append(node);
  return node;
};

// Scheduling: every budget of two resources, read off a map.
async function schedule() {
  const waiting = Number($('waiting').querySelector('input:checked').value), usual = CLASSES.reduce((sum, c) => sum + c.count, 0);
  // The same mix of repairs, in the number that the reader chose.
  const families = CLASSES.flatMap(c => Array.from({length: c.count * waiting / usual}, () => c.ways.map(([, net, disk]) => [net, disk])));
  const client = new AllocationClient();
  try {
    await client.prepare({dimensions: 2, families, maxima: MAXIMA});
    const { result } = await client.surface(budgets());
    const cells = budgets(), value = (c, r) => result.answers[r * columns + c].scheduled;
    const best = Math.max(1, ...result.answers.map(a => a.scheduled));
    const ticks = (limit, step, every) => Array.from({length: Math.floor(limit / every) + 1}, (_, k) => ({at: k * every / step, label: String(k * every)}));
    $('budget-map').classList.remove('unsolved');
    const map = drawBudgetMap($('budget-map'), {
      columns, rows, pin: true,
      shade: (c, r) => value(c, r) / best,
      levels: [waiting / 6, waiting / 3, waiting / 2].map(level => ({label: String(level), inside: (c, r) => value(c, r) >= level})),
      xTicks: ticks(MAXIMA[0], STEPS[0], 60), yTicks: ticks(MAXIMA[1], STEPS[1], 80),
      xTitle: 'network transfer (GB) →', yTitle: 'disk time (minutes) →',
      describe: (c, r) => { const [net, disk] = cells[r * columns + c]; return `${net} GB and ${disk} minutes: ${value(c, r)} repairs`; },
      onSelect: (c, r) => {
        const [net, disk] = cells[r * columns + c];
        $('budget-pick').innerHTML = `<span>${net} GB, ${disk} minutes</span><strong>${value(c, r)} repairs</strong>`;
      },
    });
    map.select(240 / STEPS[0], 240 / STEPS[1]);
    return {time: result.build_ms + result.query_output_ms, said: `Solved ${count(cells.length)} schedules`};
  } finally { client.close(); }
}

// Graph rules: a generated registry drawn as one square for each package.
const registrySize = 1000, across = 50;
let graph, turn = 0;
async function registry() {
  graph ??= (async () => {
    const client = new DatalogClient();
    const { dataset } = await client.generate({module: './blast-model.js', fn: 'ecosystem', args: [registrySize]});
    const reverse = dependents(dataset.total, dataset.edges);
    const users = id => reverse.offset[id + 1] - reverse.offset[id];
    const popular = Array.from({length: dataset.total}, (_, id) => id).sort((a, b) => users(b) - users(a));
    return {client, dataset, popular};
  })();
  return graph;
}
function drawPackages() {
  const svg = $('packages');
  if (svg.childElementCount) return;
  for (let id = 0; id < registrySize; id++) shape('rect', {x: (id % across) * 10 + 1, y: Math.floor(id / across) * 10 + 1, width: 8, height: 8, 'data-id': id}, svg);
}
async function affected(chosen) {
  const { client, dataset, popular } = await registry();
  // Without a choice, step through packages that many others use.
  const id = chosen ?? popular[turn++ * 7 % 60];
  const result = await client.evaluate({build: {module: './blast-model.js', fn: 'workerSource', args: [id]}});
  const read = readCertificate(dataset.total, result.certificate);
  const { accepted } = await client.check({replay: false});
  if (!accepted) throw Error('the certificate was rejected');
  [...$('packages').children].forEach((square, at) => { square.setAttribute('class', at === id ? 'root' : read.derivation[at] >= 0 ? 'hit' : ''); });
  const found = read.tuples.length;
  $('packages-said').innerHTML = `<strong>${count(found)}</strong> of ${count(dataset.total)} packages depend on <code>${packageName(dataset, id)}</code>. The certificate proves that the other ${count(dataset.total - found)} do not.`;
  return {time: result.evaluateMs, said: 'Followed every dependency'};
}

// Logic: conditions on two whole numbers, drawn on their grid.
const SIDE = 13;
const CONDITIONS = [
  {text: 'x + y = 12', smt: '(= (+ x y) 12)', holds: (x, y) => x + y === 12},
  {text: 'x > 2y', smt: '(> x (* 2 y))', holds: (x, y) => x > 2 * y},
  {text: 'y ≥ 3', smt: '(>= y 3)', holds: (x, y) => y >= 3},
  {text: 'x ≤ 8', smt: '(<= x 8)', holds: (x, y) => x <= 8},
];
const picked = () => CONDITIONS.filter((_, i) => $('conditions').querySelectorAll('input')[i].checked);
function drawGrid() {
  const svg = $('grid'), chosen = picked();
  svg.replaceChildren();
  for (let x = 0; x < SIDE; x++) for (let y = 0; y < SIDE; y++) {
    const held = chosen.filter(c => c.holds(x, y)).length;
    shape('rect', {x: 34 + x * 20, y: (SIDE - 1 - y) * 20 + 1, width: 18, height: 18, class: 'cell', style: `--held:${chosen.length ? held / chosen.length : 0}`}, svg);
  }
  for (let n = 0; n < SIDE; n += 3) {
    shape('text', {x: 43 + n * 20, y: SIDE * 20 + 18, 'text-anchor': 'middle'}, svg).textContent = n;
    shape('text', {x: 24, y: (SIDE - 1 - n) * 20 + 15, 'text-anchor': 'end'}, svg).textContent = n;
  }
  shape('text', {x: 40 + SIDE * 20, y: SIDE * 20 + 18}, svg).textContent = 'x →';
  shape('text', {x: 24, y: -8, 'text-anchor': 'end'}, svg).textContent = '↑ y';
  $('grid-said').textContent = 'The darker a square, the more of the conditions hold there.';
}
let logicWorker, asked = 0;
function runScript(script) {
  logicWorker ??= new Worker('/ergodis/demos-assets/liquid/worker.js', {type: 'module'});
  const id = ++asked;
  return new Promise((resolve, reject) => {
    const answer = ({data}) => {
      if (data.id !== id) return;
      logicWorker.removeEventListener('message', answer);
      if (data.error) reject(Error(data.error)); else resolve(data.result);
    };
    logicWorker.addEventListener('message', answer);
    logicWorker.postMessage({id, kind: 'smt', script});
  });
}
async function decide() {
  drawGrid();
  const bounds = ['x', 'y'].map(v => `(declare-const ${v} Int)(assert (<= 0 ${v} ${SIDE - 1}))`).join('');
  const question = `${bounds}${picked().map(c => `(assert ${c.smt})`).join('')}(check-sat)`;
  const { output, solveMs } = await runScript(question);
  if (/^unsat/.test(output)) {
    $('grid-said').innerHTML = '<strong>No.</strong> These conditions cannot all hold. Untick one and ask again.';
  } else {
    const model = (await runScript(`${question}(get-model)`)).output;
    const value = v => Number(model.match(new RegExp(`define-fun ${v} \\(\\) Int (\\d+)`))?.[1]);
    const [x, y] = [value('x'), value('y')];
    if (!/^sat/.test(output) || !picked().every(c => c.holds(x, y))) throw Error(`unexpected answer ${output}`);
    shape('circle', {cx: 43 + x * 20, cy: (SIDE - 1 - y) * 20 + 10, r: 13, class: 'found'}, $('grid'));
    $('grid-said').innerHTML = `<strong>Yes:</strong> x = ${x} and y = ${y} meet every condition.`;
  }
  return {time: solveMs, said: 'Decided'};
}

// Data recovery: the funnel from every plan to the cheapest one.
async function recover() {
  const disks = Number($('disks').querySelector('input:checked').value), fragments = stripe(disks), client = new RepairClient();
  try {
    const { result, solve_ms } = await client.solve(fragments);
    const plan = replay(fragments, result.local_labels);
    if (!plan.repairs || plan.reads.length !== result.cost) throw Error('the plan did not replay');
    $('recover-steps').textContent = count(result.transitions_examined);
    $('recover-answer').textContent = `Read ${result.cost} fragments`;
    $('recover-squares').replaceChildren();
    for (let k = 0; k < result.cost; k++) shape('rect', {x: 240 - 10 * result.cost + 3 + k * 20, y: 296, width: 14, height: 14}, $('recover-squares'));
    $('funnel').classList.remove('unsolved');
    return {time: solve_ms, said: 'Found the cheapest plan'};
  } finally { client.close(); }
}
function sizeFunnel() {
  const exponent = planExponent(Number($('disks').querySelector('input:checked').value)), whole = Math.floor(exponent);
  $('recover-plans').textContent = `${(10 ** (exponent - whole)).toFixed(1)} × 10`;
  $('recover-power').textContent = whole;
  $('funnel').classList.add('unsolved');
}

// Shortcuts: one rule of thumb, proved safe or refuted.
async function test() {
  const chosen = SHORTCUTS[Number($('rules').querySelector('input:checked').value)];
  const sessions = new CampaignSessionClient(), composer = new RepairClient();
  try {
    await sessions.ready();
    const id = `front-${crypto.randomUUID()}`;
    await sessions.create(id, campaignSpec(chosen.kind));
    const began = performance.now();
    const { transition } = (await sessions.apply(id, {command: 'Check', budget: CHECK_BUDGET})).response;
    const time = performance.now() - began;
    const best = (await composer.compose(compositionRequest())).result.cost;
    const kept = (await composer.compose(compositionRequest(label => !label.values[chosen.kind]))).result.cost;
    const safe = transition.outcome === 'Admitted';
    if (!safe && transition.outcome !== 'Refuted') throw Error(`the check ended with ${transition.outcome}`);
    $('verdict').className = `rule-verdict ${safe ? 'safe' : 'refuted'}`;
    $('verdict').innerHTML = `<strong>${safe ? 'Proved safe' : 'Refuted'}</strong>
      <dl><div><dt>best plan without the rule</dt><dd>${best} reads</dd></div><div><dt>best plan with it</dt><dd>${kept} reads</dd></div></dl>
      <p>${safe ? `It loses nothing on any of the ${count(PLANS)} read plans, so the search may use it.` : 'It would hide the best plan, so the search may not use it.'}</p>`;
    return {time, said: safe ? 'Checked every plan' : 'Found a plan that it loses'};
  } finally { sessions.close(); composer.close(); }
}

/** Move a set of choices to the next one, and say which it is. */
function following(group) {
  const inputs = [...$(group).querySelectorAll('input')];
  return inputs[(inputs.findIndex(input => input.checked) + 1) % inputs.length];
}
// The sets of conditions that the button steps through.
const SETS = [[0, 1, 2], [0, 1, 2, 3], [0, 1, 3], [0, 2, 3]];
let set = 0;

/** What each example runs, and what its button does once it has run: the button
    always leads to something new, and its label says what. */
const EXAMPLES = {
  budgets: {solve: schedule, label: () => `Now try ${following('waiting').value} repairs`, advance: () => { following('waiting').checked = true; }},
  graphs: {solve: affected, label: () => 'Try another package', advance: () => {}},
  logic: {solve: decide, label: () => 'Try other conditions', advance: () => {
    set = (set + 1) % SETS.length;
    $('conditions').querySelectorAll('input').forEach((input, i) => { input.checked = SETS[set].includes(i); });
  }},
  recovery: {solve: recover, label: () => `Now try ${following('disks').value} disks`, advance: () => { following('disks').checked = true; sizeFunnel(); }},
  evolve: {solve: test, label: () => 'Test the other rule', advance: () => { following('rules').checked = true; }},
};
const settle = () => new Promise(resolve => setTimeout(resolve, 160));

/** Run an example as its controls stand, and report on its status line. */
export async function run(key, ...choice) {
  const slide = $(`slide-${key}`), button = slide.querySelector('.run'), status = slide.querySelector('.wasm output');
  if (button.disabled) return;
  button.disabled = true;
  slide.classList.add('running');
  status.textContent = 'Running…';
  try {
    // The old answer fades first, so a new one is seen to arrive.
    await settle();
    const { time, said } = await EXAMPLES[key].solve(...choice);
    status.textContent = `${said} in ${ms(time)}, in this tab`;
    slide.classList.add('ran');
    slide.dataset.runs = Number(slide.dataset.runs ?? 0) + 1;
    button.textContent = EXAMPLES[key].label();
  } catch (error) {
    console.warn(`Example ${key} failed`, error);
    status.textContent = 'Could not run in this browser.';
  } finally { button.disabled = false; slide.classList.remove('running'); }
}

/** The button: the example as it stands, or the next one once it has run. */
export function press(key) {
  if ($(`slide-${key}`).classList.contains('ran')) EXAMPLES[key].advance();
  return run(key);
}
/** A control was changed: solve what it now says. */
export function choose(key) {
  if (key === 'recovery') sizeFunnel();
  return run(key);
}

/** Draw the unsolved pictures. */
export function draw() {
  drawPackages(); drawGrid(); sizeFunnel();
  $('packages').addEventListener('click', event => { const id = event.target.dataset?.id; if (id) run('graphs', Number(id)); });
}
