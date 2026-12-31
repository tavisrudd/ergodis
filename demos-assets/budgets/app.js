// Every budget at once: two worked inputs on one budget map. The repair
// scene prepares a capacity table for 240 repairs and reads every network and
// disk-time budget from it; the rollout scene plans every runner and deploy
// slot budget for a fix rollout whose tasks come from a certified affected set.
// Both replay every plan here before showing it.

import {AllocationClient} from '/ergodis/core/allocation-client.js';
import {CLASSES, MAXIMA as REPAIR_MAX, STEPS, budgets as repairBudgets, columns as R_COLS, rows as R_ROWS, source, summarize} from '/ergodis/core/budget-model.js';
import {DatalogClient} from '/ergodis/core/datalog-client.js';
import {PACKAGES, dependents, packageId, packageName, readCertificate} from '/ergodis/core/blast-model.js';
import {DEFAULT_SERVICES, DEFAULT_TEAMS, MAXIMA as ROLL_MAX, RolloutClient, SEARCH_TASKS, SERVICE_STEPS, STATE_CAPACITY, TEAM_STEPS, budgets as rolloutBudgets, forward, longestChain, lowerBound, readySchedule, replay, rollouts, surfaceInput, teams} from '/ergodis/core/rollout-model.js';
import {offerPackages, ranking} from '/ergodis/demos-assets/kit/packages.js';
import {drawBudgetMap} from './budget-map.js';

const $ = id => document.getElementById(id);
const count = n => n.toLocaleString('en-US');
const plural = (n, word) => `${count(n)} ${word}${n === 1 ? '' : 's'}`;
const ms = value => value < 1 ? `${value.toFixed(2)} ms` : value < 10 ? `${value.toFixed(1)} ms` : `${count(Math.round(value))} ms`;
const escape = text => String(text ?? '').replace(/[&<>"]/g, ch => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[ch]);
const SKIP = 0xffffffff;
/** What a map of `budgets` cells would cost a solver that answers one budget per run. */
const solvesLine = budgets => `A solver answers one budget per run: this map would take <strong>${count(budgets)}</strong> separate solves.`;

// Scenes.
const tabs = [...document.querySelectorAll('[role=tab]')];
function show(id) {
  for (const tab of tabs) {
    const on = tab.getAttribute('aria-controls') === `scene-${id}`;
    tab.setAttribute('aria-selected', String(on));
    tab.tabIndex = on ? 0 : -1;
    $(tab.getAttribute('aria-controls')).hidden = !on;
  }
  if (id === 'rollout') startRollout();
}
tabs.forEach((tab, i) => {
  tab.addEventListener('click', () => { const id = tab.id.slice(4); history.replaceState(null, '', id === 'repair' ? location.pathname : `#${id}`); show(id); });
  tab.addEventListener('keydown', event => {
    const step = {ArrowRight: 1, ArrowLeft: -1}[event.key];
    if (!step) return;
    const next = tabs[(i + step + tabs.length) % tabs.length];
    next.focus(); next.click();
  });
});

// ---------------------------------------------------------------------------
// Overnight repairs.

const WAYS = ['Local rebuild', 'Mixed', 'Remote copy'];
const {input, owner} = source();
const repairCells = repairBudgets();
const rIndex = (c, r) => r * R_COLS + c;
let repairAnswers = [], repairMap = null;

$('job-table').innerHTML = `<tr><th>Repair</th><th class="num">Count</th><th>Ways to run it (network GB, disk minutes)</th></tr>${CLASSES.map(c => `<tr><td>${c.name}</td><td class="num">${c.count}</td><td>${c.ways.map(([name, net, disk]) => `${name} <span class="muted">(${net}, ${disk})</span>`).join(' · ')}</td></tr>`).join('')}`;

function repairPlan(c, r) {
  const answer = repairAnswers[rIndex(c, r)], [net, disk] = repairCells[rIndex(c, r)];
  const {counts, used} = summarize(answer.choices, owner);
  const at = (dc, dr) => (c + dc < R_COLS && r + dr < R_ROWS) ? repairAnswers[rIndex(c + dc, r + dr)].scheduled : null;
  const effect = (next, what) => next === null ? `${what}: the largest budget on this map is selected.` : next === answer.scheduled ? `${what}: still ${answer.scheduled}.` : `${what}: ${answer.scheduled} → ${next} repairs.`;
  const missing = [];
  const rowsHtml = CLASSES.map((cls, i) => `<tr><td>${cls.name}</td>${WAYS.map(way => {
    const k = cls.ways.findIndex(([name]) => name === way);
    if (k < 0) { missing.push(`${cls.name.toLowerCase()}s cannot run ${way === 'Mixed' ? 'mixed' : way.toLowerCase()}`); return '<td class="num na" title="Not an option for this repair">n/a</td>'; }
    return `<td class="num">${counts[i].ways[k]}</td>`;
  }).join('')}<td class="num">${counts[i].skipped}</td></tr>`).join('');
  $('r-plan').innerHTML = `<h3>${answer.scheduled} of ${owner.length} repairs</h3>
    <p>No plan finishes more repairs with ${net} GB of network transfer and ${disk} minutes of disk time.</p>
    <div class="whatif"><button type="button" data-dc="1" data-dr="0"${at(1, 0) === null ? ' disabled' : ''}>Add ${STEPS[0]} GB</button><button type="button" data-dc="0" data-dr="1"${at(0, 1) === null ? ' disabled' : ''}>Add ${STEPS[1]} disk minutes</button></div>
    <p class="effect">${effect(at(1, 0), `${STEPS[0]} more GB`)} ${effect(at(0, 1), `${STEPS[1]} more minutes`)}</p>
    <table class="methods"><tr><th>Repair</th><th class="num">Local</th><th class="num">Mixed</th><th class="num">Remote</th><th class="num">Skipped</th></tr>${rowsHtml}</table>
    ${missing.length ? `<p class="footnote">n/a: ${[...new Set(missing)].join('; ')}.</p>` : ''}
    <div class="usage">${[['Network', used[0], net, 'GB'], ['Disk time', used[1], disk, 'min']].map(([name, value, cap, unit]) => `<div><span>${name}: ${value} of ${cap} ${unit} used</span><span class="bar"><span style="width:${cap ? Math.min(100, 100 * value / cap) : 0}%"></span></span></div>`).join('')}</div>
    <p class="badge">Replayed: the plan fits both budgets.</p>`;
}
$('r-plan').addEventListener('click', event => {
  const button = event.target.closest('button[data-dc]');
  if (!button || !repairMap) return;
  const [c, r] = repairMap.current;
  repairMap.select(c + Number(button.dataset.dc), r + Number(button.dataset.dr));
});

function drawRepairMap() {
  const max = Math.max(...repairAnswers.map(a => a.scheduled));
  const value = (c, r) => repairAnswers[rIndex(c, r)].scheduled;
  // Three or four level lines at round numbers below the best answer.
  const step = Math.max(10, Math.round(max / 4 / 10) * 10);
  const levels = Array.from({length: Math.floor((max - 1) / step)}, (_, k) => (k + 1) * step).map(level => ({label: `${level} repairs`, inside: (c, r) => value(c, r) >= level}));
  const ticks = (limit, step, every) => Array.from({length: Math.floor(limit / every) + 1}, (_, k) => ({at: k * every / step, label: String(k * every)}));
  repairMap = drawBudgetMap($('r-map'), {
    columns: R_COLS, rows: R_ROWS, pin: true,
    shade: (c, r) => value(c, r) / Math.max(1, max),
    levels,
    xTicks: ticks(REPAIR_MAX[0], STEPS[0], 60), yTicks: ticks(REPAIR_MAX[1], STEPS[1], 80),
    xTitle: 'Network transfer (GB)', yTitle: 'Disk time (minutes)',
    legend: {low: '0 repairs', high: `${max} repairs`},
    describe: (c, r) => `${repairCells[rIndex(c, r)][0]} GB and ${repairCells[rIndex(c, r)][1]} minutes: ${value(c, r)} repairs`,
    onSelect: repairPlan,
  });
  const start = repairCells.findIndex(([x, y]) => x === 150 && y === 224);
  repairMap.select(start % R_COLS, Math.floor(start / R_COLS));
}

async function prepareRepairs() {
  const button = $('build');
  button.disabled = true; button.textContent = 'Preparing…';
  $('progress').style.width = '0';
  $('r-status').textContent = 'Building the table in your browser…';
  const client = new AllocationClient({onProgress: p => { $('progress').style.width = `${100 * (p.phase === 'build' ? p.completed_jobs / p.total_jobs : 1)}%`; }});
  try {
    await client.prepare(input);
    const {result} = await client.surface(repairCells);
    repairAnswers = result.answers;
    // Replay every plan here as well: each repair at most once, within both budgets.
    let replayed = 0;
    repairAnswers.forEach((answer, i) => {
      const used = [0, 0]; let done = 0;
      answer.choices.forEach((choice, job) => {
        if (choice === SKIP) return;
        const way = CLASSES[owner[job]].ways[choice];
        if (!way) throw Error('A plan names an option that does not exist');
        used[0] += way[1]; used[1] += way[2]; done++;
      });
      if (done === answer.scheduled && used[0] <= repairCells[i][0] && used[1] <= repairCells[i][1]) replayed++;
    });
    $('progress').style.width = '100%';
    $('r-budgets').textContent = count(repairAnswers.length);
    $('r-build').textContent = ms(result.build_ms);
    $('r-query').textContent = ms(result.query_output_ms);
    $('r-checked').textContent = replayed === repairAnswers.length && result.witnesses_verified ? 'All' : `${count(replayed)} of ${count(repairAnswers.length)}`;
    $('r-solves').innerHTML = solvesLine(repairAnswers.length);
    $('r-status').textContent = `One table gives ${count(repairAnswers.length)} exact answers, each with its own plan.`;
    $('r-result').hidden = false;
    drawRepairMap();
    document.documentElement.dataset.ready = 'true';
  } catch (error) {
    $('r-status').textContent = `Could not prepare the table: ${error.message}`;
  } finally {
    client.close();
    button.disabled = false; button.textContent = 'Prepare again';
  }
}
$('build').addEventListener('click', prepareRepairs);

// ---------------------------------------------------------------------------
// Rolling out a fix.

const ROLL_BUDGETS = rolloutBudgets();
const datalog = new DatalogClient();
const planner = new RolloutClient();
addEventListener('pagehide', () => { datalog.close(); planner.close(); });
let world = null, worldLoading = null, rollout = null, rolloutMap = null, planRequest = 0;
const services = () => SERVICE_STEPS[Number($('services').value)];
const teamCount = () => TEAM_STEPS[Number($('teams').value)];
const budgetName = ([runners, slots]) => `${plural(runners, 'runner')} and ${plural(slots, 'deploy slot')}`;
const pkg = id => packageName(world.registry, id);
$('services').max = String(SERVICE_STEPS.length - 1);
$('services').value = String(SERVICE_STEPS.indexOf(DEFAULT_SERVICES));
$('teams').max = String(TEAM_STEPS.length - 1);
$('teams').value = String(TEAM_STEPS.indexOf(DEFAULT_TEAMS));
$('limit-tasks').textContent = count(SEARCH_TASKS);
$('limit-states').textContent = count(STATE_CAPACITY);

/** Generate the package registry, mark the address's package or else the most depended-on core library vulnerable and read its certificate. */
function loadWorld() {
  worldLoading ??= (async () => {
    $('o-status').textContent = `Generating a registry of ${count(PACKAGES)} packages…`;
    const {dataset: registry} = await datalog.generate({module: './blast-model.js', fn: 'ecosystem', args: [PACKAGES]}, progress => {
      $('o-status').textContent = `Generating a registry of ${count(PACKAGES)} packages… ${Math.round(100 * progress.fraction)}%`;
    });
    const reverse = dependents(registry.total, registry.edges);
    const offset = forward(registry.total, registry.edges);
    const teamList = teams(registry, reverse, TEAM_STEPS.at(-1));
    const {ranked, popular} = ranking(registry, reverse);
    const suggested = [[ranked(0, 1)[0], 'core library'], [ranked(2, 3)[2], 'framework'], [ranked(3, 12)[11], 'plugin'], [teamList[0].libraries[0], 'the team’s library']];
    offerPackages({names: $('package-names'), chips: $('suggested'), popular, suggested, nameOf: id => packageName(registry, id)});
    const asked = new URLSearchParams(location.search).get('package');
    return mark({registry, offset, teamList}, (asked ? packageId(registry, asked) : undefined) ?? suggested[0][0]);
  })();
  return worldLoading;
}

/** Mark one package of the registry vulnerable and read which others it affects. */
async function mark({registry, offset, teamList}, vulnerable) {
  $('pick').value = packageName(registry, vulnerable);
  for (const chip of $('suggested').querySelectorAll('.chip')) chip.setAttribute('aria-pressed', String(Number(chip.dataset.id) === vulnerable));
  $('o-status').textContent = 'Finding every affected package…';
  const result = await datalog.evaluate({build: {module: './blast-model.js', fn: 'workerSource', args: [vulnerable]}});
  world = {registry, offset, teamList, vulnerable, read: readCertificate(registry.total, result.certificate)};
  return world;
}

/** Plan the rollout for another vulnerable package, after any choice before it. */
function choose(vulnerable) {
  if (!world) return;
  planRequest++;
  worldLoading = worldLoading.then(loaded => mark(loaded, vulnerable));
  planRollout().catch(planFailed);
}
$('suggested').addEventListener('click', event => {
  const id = event.target.closest('.chip')?.dataset.id;
  if (id !== undefined) choose(Number(id));
});
$('pick').addEventListener('change', () => {
  const id = world ? packageId(world.registry, $('pick').value) : undefined;
  if (id === undefined) $('o-status').textContent = `No package is named “${$('pick').value}”.`;
  else choose(id);
});

let rolloutStarted = false;
function startRollout() {
  if (rolloutStarted || !repairAnswers.length) return;
  rolloutStarted = true;
  planRollout().catch(planFailed);
}
const planFailed = error => { if (error.name !== 'AbortError') $('o-status').textContent = `Could not plan: ${error.message ?? error}`; };

const FIGURES = ['o-budgets', 'o-build', 'o-query', 'o-checked', 'o-proved'];
async function planRollout() {
  const mine = ++planRequest;
  const teamTotal = teamCount(), serviceCount = services();
  $('teams-value').textContent = teamTotal;
  $('services-value').textContent = serviceCount;
  delete document.documentElement.dataset.rollout;
  await loadWorld();
  if (mine !== planRequest) return;
  const {registry, offset, teamList, vulnerable, read} = world;
  const certified = id => read.derivation[id] >= 0;
  const {owned, tasks} = rollouts(registry, offset, teamList.slice(0, teamTotal), serviceCount, certified);
  const rebuilds = tasks.filter(t => t.kind === 'rebuild').length, redeploys = tasks.length - rebuilds;
  for (const id of FIGURES) $(id).textContent = '…';
  $('o-progress').style.width = '0';
  const who = teamTotal === 1 ? "the team's" : `the ${teamTotal} teams'`;
  const what = `${pkg(vulnerable)} is vulnerable. It reaches ${plural(rebuilds, 'package')} of ${who} ${count(owned.length)}, so the rollout has ${plural(tasks.length, 'task')}: ${plural(rebuilds, 'rebuild')} and ${plural(redeploys, 'redeploy')}.`;
  if (!tasks.length) {
    $('o-status').textContent = `${pkg(vulnerable)} is vulnerable, but it reaches none of ${who} ${count(owned.length)} packages. There is nothing to roll out.`;
    for (const id of FIGURES) $(id).textContent = '–';
    $('o-result').hidden = true;
    return;
  }
  $('o-status').textContent = `${what} Planning every budget…`;
  const result = await planner.plan(surfaceInput(tasks), ROLL_BUDGETS, progress => {
    if (mine === planRequest) $('o-progress').style.width = `${Math.min(100, 100 * progress.states / STATE_CAPACITY)}%`;
  });
  if (mine !== planRequest) return;
  $('o-progress').style.width = '0';
  const bounded = result.counters.mode === 'bounds';
  const plans = result.answers.map((answer, i) => {
    const budget = ROLL_BUDGETS[i], [bound, reason] = lowerBound(tasks, budget);
    const ordinary = readySchedule(tasks, budget);
    if (replay(tasks, budget, ordinary)) throw Error('The ready-order schedule failed replay');
    return {budget, ordinary, rounds: answer.slots, lower: answer.lower, batches: answer.batches, bound, reason, problem: verify(tasks, budget, answer, bound)};
  });
  const valid = plans.filter(p => p.problem === null).length;
  const proved = plans.filter(p => p.problem === null && p.lower === p.rounds).length;
  rollout = {tasks, plans, chain: longestChain(tasks), bounded};
  $('o-budgets').textContent = count(plans.length);
  $('o-build').textContent = ms(result.prepareMs);
  $('o-query').textContent = ms(result.lookupMs);
  $('o-checked').textContent = valid === plans.length ? 'All' : `${valid} of ${plans.length}`;
  $('o-proved').textContent = proved === plans.length ? 'All' : `${proved} of ${plans.length}`;
  $('o-solves').innerHTML = solvesLine(plans.length);
  const widest = Math.max(0, ...plans.map(p => p.rounds - p.lower));
  $('o-status').textContent = `${what} ${proved === plans.length ? 'Every plan is proved shortest.' : `${proved} of ${plans.length} plans are proved shortest; the others are within ${plural(widest, 'round')} of shortest.`}`;
  $('o-result').hidden = false;
  drawRolloutMap();
  document.documentElement.dataset.rollout = `${tasks.length}`;
}

/** The problem with one budget's answer, or null. */
function verify(tasks, budget, answer, bound) {
  if (answer.slots === null) return 'no plan';
  const problem = replay(tasks, budget, answer.batches);
  if (problem) return problem;
  if (answer.batches.length !== answer.slots) return 'the round count disagrees with the plan';
  if (bound > answer.slots || answer.lower > answer.slots) return 'a lower bound exceeds the plan';
  if (answer.lower < answer.slots && answer.lower !== bound) return 'the lower bound disagrees with the one recomputed here';
  return null;
}

const planAt = (c, r) => rollout.plans.find(p => p.budget[0] === c + 1 && p.budget[1] === r + 1);

function drawRolloutMap() {
  const {plans} = rollout;
  const most = Math.max(...plans.map(p => p.rounds)), least = Math.min(...plans.map(p => p.rounds));
  const previous = rolloutMap?.current ?? [1, 1];
  rolloutMap = drawBudgetMap($('o-map'), {
    columns: ROLL_MAX[0], rows: ROLL_MAX[1],
    shade: (c, r) => most === least ? .6 : (most - planAt(c, r).rounds) / (most - least),
    text: (c, r) => { const p = planAt(c, r); return p.lower < p.rounds ? `${p.lower}–${p.rounds}` : String(p.rounds); },
    gap: (c, r) => { const p = planAt(c, r); return p.lower < p.rounds; },
    xTicks: Array.from({length: ROLL_MAX[0]}, (_, i) => ({at: i, label: String(i + 1)})),
    yTicks: Array.from({length: ROLL_MAX[1]}, (_, i) => ({at: i, label: String(i + 1)})),
    xTitle: 'Build runners per round', yTitle: 'Deploy slots per round',
    legend: {low: plural(most, 'round'), high: plural(least, 'round')},
    describe: (c, r) => { const p = planAt(c, r); return `${budgetName(p.budget)}: ${plural(p.rounds, 'round')}${p.lower < p.rounds ? `, at least ${p.lower}` : ', shortest'}`; },
    onSelect: rolloutPlan,
  });
  rolloutMap.select(...previous);
}

function rolloutPlan(c, r) {
  const {tasks, chain, bounded} = rollout, p = planAt(c, r), budget = p.budget;
  const label = t => `<span class="task" data-kind="${tasks[t].kind}"${chain.includes(t) ? ' data-chain' : ''} title="${tasks[t].kind === 'rebuild' ? 'Rebuild' : 'Redeploy'} ${escape(pkg(tasks[t].id))}">${escape(pkg(tasks[t].id))}</span>`;
  const schedule = batches => `<ol class="rounds">${batches.map((batch, k) => `<li><span class="round">Round ${k + 1}</span><span class="tasks">${batch.map(label).join('')}</span></li>`).join('')}</ol>`;
  const gap = p.rounds - p.lower;
  const proof = gap
    ? `This plan is within ${plural(gap, 'round')} of shortest: ${bounded ? `the rollout has more than ${SEARCH_TASKS} tasks, too many for the exact search` : 'the search reached its memory limit'}.`
    : p.bound === p.rounds ? 'So this plan is the shortest.' : `The search ruled out every plan shorter than ${plural(p.rounds, 'round')}.`;
  const neighbour = axis => (axis === 0 ? c + 1 < ROLL_MAX[0] : r + 1 < ROLL_MAX[1]) ? planAt(c + (axis === 0), r + (axis === 1)) : null;
  const effect = axis => {
    const next = neighbour(axis), name = axis === 0 ? 'runner' : 'deploy slot';
    if (!next) return `One more ${name}: the largest count on this map is selected.`;
    const exact = p.lower === p.rounds && next.lower === next.rounds;
    return next.rounds === p.rounds
      ? `One more ${name}: still ${plural(p.rounds, 'round')}${exact ? ', and no plan is shorter' : ''}.`
      : `One more ${name}: ${p.rounds} → ${plural(next.rounds, 'round')}.`;
  };
  const ordinary = p.ordinary.length;
  $('o-plan').innerHTML = `<h3>${gap ? `${p.lower}–${p.rounds}` : p.rounds} rounds</h3>
    <p>With ${budgetName(budget)}, no plan can take fewer than ${plural(p.bound, 'round')}: ${escape(p.reason)}. ${proof}</p>
    <div class="whatif"><button type="button" data-dc="1" data-dr="0"${neighbour(0) ? '' : ' disabled'}>Add one runner</button><button type="button" data-dc="0" data-dr="1"${neighbour(1) ? '' : ' disabled'}>Add one deploy slot</button></div>
    <p class="effect">${effect(0)} ${effect(1)}</p>
    <p>${ordinary > p.rounds ? `Starting ready tasks in list order takes ${plural(ordinary, 'round')}.` : 'Starting ready tasks in list order takes the same time here.'} ${chain.length === p.rounds ? `A chain of ${chain.length} tasks must run one after another, so more resources cannot shorten the rollout.` : ''}</p>
    <p class="badge">${p.problem === null ? 'Both schedules replayed: every task runs once, after the tasks it depends on and within the budget.' : `Replay failed: ${escape(p.problem)}.`}</p>`;
  $('o-schedules').innerHTML = `<h3>The two schedules, round by round</h3>
    <div class="task-legend"><span><i data-kind="rebuild"></i>Rebuild</span><span><i data-kind="deploy"></i>Redeploy</span><span>Underlined: the longest chain of tasks that must run one after another</span></div>
    <div class="schedule-pair"><div><h4>Ready tasks in list order: ${plural(ordinary, 'round')}</h4>${schedule(p.ordinary)}</div><div><h4>Ergodis · ${plural(p.rounds, 'round')}</h4>${schedule(p.batches)}</div></div>`;
}
$('o-plan').addEventListener('click', event => {
  const button = event.target.closest('button[data-dc]');
  if (!button || !rolloutMap) return;
  const [c, r] = rolloutMap.current;
  rolloutMap.select(c + Number(button.dataset.dc), r + Number(button.dataset.dr));
});
for (const id of ['teams', 'services']) $(id).addEventListener('input', () => {
  $('teams-value').textContent = teamCount();
  $('services-value').textContent = services();
  if (rolloutStarted) planRollout().catch(planFailed);
});

// Start: the repair table first, then the rollout in the background so the
// second scene is ready when it is opened.
show(location.hash === '#rollout' ? 'rollout' : 'repair');
loadWorld().catch(planFailed);
await prepareRepairs();
startRollout();
