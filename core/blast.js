import { LADDER, LAYERS, PACKAGES, chain, density, dependents, layerOf, packageId, packageName, reach, readCertificate, waves } from './blast-model.js';
import { DatalogClient, sourceForm } from './datalog-client.js';
import { renderEngines } from './engines.js';
import { ladder } from './ladder.js';
import { DEFAULT_SERVICES, DEFAULT_TEAMS, MAXIMA, RolloutClient, SEARCH_TASKS, SERVICE_STEPS, STATE_CAPACITY, TEAM_STEPS, budgets, direct, forward, lowerBound, longestChain, readySchedule, replay, rollouts, surfaceInput, teams } from './rollout-model.js';

const $ = id => document.getElementById(id);
const ms = value => value < 10 ? `${value.toFixed(1)} ms` : `${Math.round(value).toLocaleString('en-US')} ms`;
const count = n => n.toLocaleString('en-US');
const plural = (n, word) => `${count(n)} ${word}${n === 1 ? '' : 's'}`;
const hex = id => typeof id === 'string' ? id : Array.from(id, b => b.toString(16).padStart(2, '0')).join('');
const short = id => `${hex(id).slice(0, 16)}…`;
const size = bytes => bytes >= 1 << 20 ? `${(bytes / (1 << 20)).toFixed(1)} MiB` : `${Math.round(bytes / 1024).toLocaleString('en-US')} KiB`;
const CELLS = 40;

/** Show `text` in the status line only if a step is still running after 200 ms. */
function slow(text) {
  const timer = setTimeout(() => { $('blast-status').textContent = text(); }, 200);
  return () => clearTimeout(timer);
}

const client = new DatalogClient();
const planner = new RolloutClient();
window.addEventListener('pagehide', () => { client.close(); planner.close(); });
let registry, reverse, offset, teamList, state, queue = Promise.resolve();
const serial = task => (queue = queue.then(task, task));
const pkgName = id => packageName(registry, id);
const layerName = id => LAYERS[layerOf(registry, id)].one;
const lookup = name => packageId(registry, name);

async function load() {
  let fraction = 0;
  const done = slow(() => `Generating a registry of ${count(PACKAGES)} packages in a worker… ${Math.round(100 * fraction)}%`);
  const { dataset, generateMs } = await client.generate({ module: './blast-model.js', fn: 'ecosystem', args: [PACKAGES] }, progress => {
    fraction = progress.fraction;
    if ($('blast-status').textContent.startsWith('Generating')) $('blast-status').textContent = `Generating a registry of ${count(PACKAGES)} packages in a worker… ${Math.round(100 * fraction)}%`;
  });
  done();
  registry = dataset;
  reverse = dependents(registry.total, registry.edges);
  offset = forward(registry.total, registry.edges);
  teamList = teams(registry, reverse, TEAM_STEPS.at(-1));
  $('team-libraries').textContent = `${teamList[0].libraries.length} libraries built on it`;
  const deps = registry.edges.length / 2;
  $('intro-packages').textContent = count(registry.total);
  $('intro-edges').textContent = `${count(deps)} dependencies`;
  $('limit-rows').textContent = `${count(registry.total)} rows, one per package`;
  // The most depended-on packages, for suggestions.
  const fanIn = id => reverse.offset[id + 1] - reverse.offset[id];
  const ranked = (layer, n) => {
    const ids = [];
    for (let id = registry.starts[layer]; id < registry.starts[layer] + registry.counts[layer]; id++) ids.push(id);
    return ids.sort((a, b) => fanIn(b) - fanIn(a)).slice(0, n);
  };
  const popular = [0, 1, 2, 3, 4].flatMap(layer => ranked(layer, [60, 400, 600, 600, 0][layer])).sort((a, b) => fanIn(b) - fanIn(a));
  $('package-names').innerHTML = popular.map(id => `<option value="${pkgName(id)}"></option>`).join('');
  const suggested = [[ranked(0, 1)[0], 'core library'], [ranked(2, 3)[2], 'framework'], [ranked(3, 12)[11], 'plugin'], [teamList[0].libraries[0], 'the team’s library']];
  $('suggested').innerHTML = suggested.map(([id, kind]) => `<button type="button" class="chip" data-id="${id}">${pkgName(id)}<small>${kind}</small></button>`).join('');
  return { generateMs, first: suggested[0][0] };
}

async function mark(vulnerable) {
  $('check').disabled = true;
  $('verdict').innerHTML = '';
  delete document.documentElement.dataset.checked;
  $('pick').value = pkgName(vulnerable);
  for (const chip of document.querySelectorAll('.chip')) chip.setAttribute('aria-pressed', String(Number(chip.dataset.id) === vulnerable));
  $('blast-status').textContent = `Evaluating the rules with ${pkgName(vulnerable)} vulnerable…`;
  const result = await client.evaluate({ build: { module: './blast-model.js', fn: 'workerSource', args: [vulnerable] } });
  const read = readCertificate(registry.total, result.certificate);
  const affected = read.tuples.length;
  // Independent replay: a breadth-first search over the reversed edges must
  // find exactly the certified set.
  const distance = reach(registry.total, reverse, vulnerable);
  const evaluated = result.summary.relations.find(relation => relation.name === 'affected').tuples;
  for (let id = 0; id < registry.total; id++) {
    if ((distance[id] >= 0) !== (read.derivation[id] >= 0)) throw Error(`The graph search disagrees about ${pkgName(id)}`);
  }
  if (evaluated !== affected) throw Error('The certificate and the evaluation disagree on the count');
  state = { vulnerable, result, read, distance };
  $('fig-affected').textContent = count(affected);
  $('fig-safe').textContent = count(registry.total - affected);
  $('fig-load').textContent = ms(result.loadMs);
  $('fig-evaluate').textContent = ms(result.evaluateMs);
  $('limit-bytes').textContent = size(result.sourceBytes);
  $('limit-packages').textContent = count(Math.floor(8 * (1 << 20) / (result.sourceBytes / registry.total) / 1000) * 1000);
  renderField();
  renderWaves();
  $('blast-status').textContent = `${pkgName(vulnerable)} reaches ${plural(affected, 'package')} of ${count(registry.total)}, in ${result.summary.rounds} evaluation rounds. A separate graph search on this page finds the same set.${result.firstLoad ? ` The Datalog module downloaded and started in ${ms(result.moduleMs)}.` : ''}`;
  // Explain the package with the longest chain.
  let deepest = vulnerable;
  distance.forEach((d, id) => { if (d > distance[deepest]) deepest = id; });
  explain(deepest);
  $('check').disabled = false;
  state.planned = plan().catch(planFailed);
}

// The rollout: tasks from the certified set, every budget planned in a
// worker, every plan replayed here.
const BUDGETS = budgets();
let rolloutState, selected = [2, 2];
const services = () => SERVICE_STEPS[Number($('services').value)];
const teamCount = () => TEAM_STEPS[Number($('teams').value)];
const budgetName = ([runners, slots]) => `${plural(runners, 'runner')} and ${plural(slots, 'deploy slot')}`;
const planFailed = error => { if (error.name !== 'AbortError') $('rollout-status').textContent = `Could not plan: ${error.message ?? error}`; };
let planRequest = 0;

async function plan() {
  if (!state) return;
  const mine = ++planRequest, serviceCount = services(), teamTotal = teamCount(), { vulnerable, read } = state;
  const certified = id => read.derivation[id] >= 0;
  $('services-value').textContent = serviceCount;
  $('teams-value').textContent = teamTotal;
  delete document.documentElement.dataset.rollout;
  const { owned, tasks, safe } = rollouts(registry, offset, teamList.slice(0, teamTotal), serviceCount, certified);
  const rebuilds = tasks.filter(t => t.kind === 'rebuild').length, redeploys = tasks.length - rebuilds;
  $('fig-rebuild').textContent = `${count(rebuilds)} of ${count(owned.length)}`;
  $('fig-rebuild-label').textContent = `of the ${teamTotal === 1 ? "team's" : "teams'"} packages to rebuild`;
  $('fig-redeploy').textContent = count(redeploys);
  for (const id of ['fig-prepare', 'fig-lookup', 'fig-states', 'fig-replayed', 'fig-proved']) $(id).textContent = '…';
  $('rollout-progress').style.width = '0';
  let shown = false;
  const timer = setTimeout(() => { shown = true; $('rollout-status').textContent = `Planning every budget for ${plural(tasks.length, 'task')}…`; }, 200);
  const result = await planner.plan(surfaceInput(tasks), BUDGETS, progress => {
    if (mine !== planRequest) return;
    $('rollout-progress').style.width = `${Math.min(100, 100 * progress.states / STATE_CAPACITY)}%`;
    if (shown) $('rollout-status').textContent = `Searching the budgets the bounds leave open for ${plural(tasks.length, 'task')}… ${count(progress.states)} sets of finished tasks so far.`;
  }).finally(() => clearTimeout(timer));
  if (mine !== planRequest) return;
  $('rollout-progress').style.width = '0';
  const bounded = result.counters.mode === 'bounds', refused = result.refused !== null;
  $('fig-states').textContent = bounded ? 'none' : count(result.counters.states);
  $('fig-prepare').textContent = ms(result.prepareMs);
  const checked = performance.now();
  const plans = result.answers.map((answer, i) => {
    const budget = BUDGETS[i], [bound, reason] = lowerBound(tasks, budget);
    const ordinary=readySchedule(tasks,budget);if(replay(tasks,budget,ordinary))throw Error('Ready-order schedule failed replay');
    return { ordinary, budget, rounds: answer.slots, lower: answer.lower, batches: answer.batches, bound, reason, problem: verify(tasks, budget, answer, bound) };
  });
  const replayMs = performance.now() - checked;
  const valid = plans.filter(p => p.problem === null).length;
  const proved = plans.filter(p => p.problem === null && p.lower === p.rounds).length;
  const widest = Math.max(0, ...plans.map(p => p.rounds - p.lower));
  $('fig-lookup').textContent = ms(result.lookupMs);
  $('fig-replayed').textContent = valid === plans.length ? `All ${plans.length}` : `${valid} of ${plans.length}`;
  $('fig-proved').textContent = proved === plans.length ? `All ${plans.length}` : `${proved} of ${plans.length}`;
  rolloutState = { vulnerable, tasks, plans, chain:longestChain(tasks), after: direct(tasks), bounded, refused };
  const name = pkgName(vulnerable), who = teamTotal === 1 ? "the team's" : `the ${teamTotal} teams'`;
  const replayed = `the page replayed ${valid === plans.length ? 'every plan' : `${valid} of the plans`} in ${ms(replayMs)}`;
  const rest = `${proved} of ${plans.length} plans are proved shortest${proved < plans.length ? `, and the others are within ${plural(widest, 'round')} of shortest` : ''}`;
  const open = result.counters.open_cells;
  const witnessSearch = result.counters.beam_attempts ?? 0;
  const how = bounded
    ? `The ${count(tasks.length)} tasks are more than the ${SEARCH_TASKS} the exact search takes, so each budget gets a checked list schedule, improved by bounded resource-supply priorities where useful, and a proved lower bound, in ${ms(result.prepareMs)}: ${rest}; ${replayed}.`
    : refused
      ? `The search for the budgets the bounds leave open reached more than ${count(STATE_CAPACITY)} sets of finished tasks, the most this page lets it keep, after ${ms(result.prepareMs)}, so each budget keeps its list schedule and lower bound: ${rest}; ${replayed}.`
      : open === 0
        ? witnessSearch
          ? `A bounded search for schedules tried ${count(witnessSearch)} task subsets and found plans matching every lower bound. All ${plans.length} budgets are proved shortest before the exhaustive finished-set search; preparation took ${ms(result.prepareMs)}, and ${replayed}.`
          : `Lower bounds proved all ${plans.length} list schedules shortest, so no search was needed; planning every budget took ${ms(result.prepareMs)}, and ${replayed}.`
        : `Lower bounds proved ${plans.length - open} of the ${plans.length} list schedules shortest; one search of ${count(result.counters.states)} sets of finished tasks settled ${open === 1 ? 'the last one' : `the other ${open}`} in ${ms(result.prepareMs)}, and ${replayed}.`;
  $('rollout-status').textContent = !tasks.length
    ? `${name} reaches none of ${who} ${count(owned.length)} packages: the certificate proves every one of them safe, so there is nothing to roll out.`
    : `${name} reaches ${plural(rebuilds, 'package')} of ${who} ${count(owned.length)}${safe.length ? `; the other ${count(safe.length)} are proved safe` : ''}. ${how}`;
  $('rollout-result').hidden = !tasks.length;
  if (tasks.length) renderMap();
  document.documentElement.dataset.rollout = `${bounded ? 'bounds:' : refused ? 'refused:' : ''}${vulnerable}:${teamTotal}x${serviceCount}`;
}

/** The problem with one budget's answer, or null: the plan replays, its round count matches, and both lower bounds hold; a bound short of the plan must be the one recomputed here. */
function verify(tasks, budget, answer, bound) {
  if (answer.slots === null) return 'no plan';
  const problem = replay(tasks, budget, answer.batches);
  if (problem) return problem;
  if (answer.batches.length !== answer.slots) return 'the round count disagrees with the plan';
  if (bound > answer.slots || answer.lower > answer.slots) return 'a lower bound exceeds the plan';
  if (answer.lower < answer.slots && answer.lower !== bound) return 'the lower bound disagrees with the one recomputed here';
  return null;
}

function renderMap() {
  const { plans } = rolloutState;
  const most = Math.max(...plans.map(p => p.rounds ?? 0)), least = Math.min(...plans.map(p => p.rounds ?? Infinity));
  const map = $('budget-map');
  map.style.setProperty('--columns', MAXIMA[0]);
  let html = '';
  for (let slots = MAXIMA[1]; slots >= 1; slots--) {
    html += `<span class="tick">${slots}</span>`;
    for (let runners = 1; runners <= MAXIMA[0]; runners++) {
      const p = plans.find(q => q.budget[0] === runners && q.budget[1] === slots);
      const shade = most === least ? 60 : Math.round(12 + 78 * (most - p.rounds) / (most - least));
      const gap = p.rounds - p.lower;
      html += `<button type="button" style="--shade:${shade}%"${shade > 55 ? ' data-dark' : ''}${gap ? ' data-gap' : ''} data-r="${runners}" data-s="${slots}" aria-pressed="false" aria-label="${budgetName(p.budget)}: ${plural(p.rounds, 'round')}, ${gap ? `within ${plural(gap, 'round')} of shortest` : 'shortest'}">${gap ? `${p.lower}–${p.rounds}` : p.rounds}</button>`;
    }
  }
  html += '<span></span>' + Array.from({ length: MAXIMA[0] }, (_, i) => `<span class="tick">${i + 1}</span>`).join('');
  map.innerHTML = html;
  select(selected);
}

function select(budget) {
  if (!rolloutState) return;
  selected = budget;
  for (const cell of $('budget-map').querySelectorAll('button')) cell.setAttribute('aria-pressed', String(Number(cell.dataset.r) === budget[0] && Number(cell.dataset.s) === budget[1]));
  const { tasks, plans, after, bounded, chain } = rolloutState;
  const p = plans.find(q => q.budget[0] === budget[0] && q.budget[1] === budget[1]);
  const label = t => `<span class="task" data-kind="${tasks[t].kind}"${chain.includes(t)?' data-critical="true"':''} title="${tasks[t].kind === 'rebuild' ? 'Rebuild' : 'Redeploy'} ${pkgName(tasks[t].id)}${after[t].length ? `, after ${after[t].map(q => `${tasks[q].kind === 'rebuild' ? 'rebuilding' : 'redeploying'} ${pkgName(tasks[q].id)}`).join(', ')}` : ''}">${pkgName(tasks[t].id)}</span>`;
  const gap = p.rounds - p.lower;
  const proof = gap
    ? `This plan is within ${plural(gap, 'round')} of shortest: ${bounded ? `the rollout has more than ${SEARCH_TASKS} tasks, too many for the exact search` : `the search stopped at its limit of ${count(STATE_CAPACITY)} sets of finished tasks`}, so a plan of as few as ${plural(p.lower, 'round')} may exist.`
    : p.bound === p.rounds ? 'This plan meets that bound, so it is the shortest.' : `The search ruled out every shorter plan, so ${plural(p.rounds, 'round')} is the fewest under this budget.`;
  const ordinary=p.ordinary.length,neighbor=(coordinate)=>{const next=budget.slice();next[coordinate]++;return plans.find(q=>q.budget.every((n,i)=>n===next[i]));};
  const resourceText=(coordinate)=>{const next=neighbor(coordinate),name=coordinate===0?'runner':'deployment slot';if(!next)return `The largest ${name} count on this grid is selected.`;const exact=p.lower===p.rounds&&next.lower===next.rounds;return next.rounds===p.rounds?`One more ${name}: still ${p.rounds} rounds. ${exact?'Both plans are proved shortest; this extra resource cannot shorten completion.':'These checked schedules tie; an unresolved optimality gap prevents a stronger claim.'}`:`One more ${name}: ${p.rounds} → ${next.rounds} rounds for the checked schedule. ${exact?'Both values are proved shortest.':'The displayed bounds still apply.'}`;};
  $('extra-runner').disabled=budget[0]===MAXIMA[0];$('extra-slot').disabled=budget[1]===MAXIMA[1];
  const schedule=(batches)=>`<ol class="rounds">${batches.map((batch,r)=>`<li><span class="round">Round ${r+1}</span><span class="tasks">${batch.map(label).join('')}</span></li>`).join('')}</ol>`;
  $('plan-content').innerHTML = `<h3 id="plan-heading">${plural(p.rounds,'round')} with ${budgetName(budget)}</h3>
    <p id="plan-bound">No plan can take fewer than ${plural(p.bound,'round')}: ${p.reason}. ${proof}</p>
    <p id="schedule-comparison">Ready-order scheduling: ${ordinary} rounds. Ergodis: ${p.rounds}. ${ordinary>p.rounds?`A different task order saves ${plural(ordinary-p.rounds,'round')}.`:ordinary===p.rounds?'The schedules tie; the bound below tells us whether a shorter schedule is possible.':'The simple schedule is shorter; the returned Ergodis plan retains its displayed optimality gap.'}</p>
    <p id="resource-effect">${resourceText(0)} ${resourceText(1)}</p>
    <p id="critical-chain">The highlighted dependency chain has ${chain.length} tasks that must run one after another: ${chain.map(t=>pkgName(tasks[t].id)).join(' → ')}. ${chain.length===p.rounds?'This chain alone prevents a faster rollout, regardless of added resources.':'Resource limits can impose a stronger bound than this chain.'}</p>
    <div class="task-legend"><span><i data-kind="rebuild"></i>Rebuild</span><span><i data-kind="deploy"></i>Redeploy</span><span>Underlined: precedence chain</span></div>
    <div class="schedule-comparison"><div data-schedule="ready"><h4>Ready-order schedule · ${ordinary} rounds</h4>${schedule(p.ordinary)}</div><div data-schedule="ergodis"><h4>Ergodis schedule · ${p.rounds} rounds</h4>${schedule(p.batches)}</div></div>
    <p id="plan-replay">${p.problem===null?`Both schedules replayed: every task runs once, after its predecessors, within ${budgetName(budget)}.`:`Replay failed: ${p.problem}.`}</p>
`;
  window.blastDecision={budget:budget.slice(),ordinary,rounds:p.rounds,lower:p.lower,chain:chain.length,neighbors:[neighbor(0)?.rounds??null,neighbor(1)?.rounds??null],valid:p.problem===null};

}

$('extra-runner').onclick=()=>select([Math.min(MAXIMA[0],selected[0]+1),selected[1]]);
$('extra-slot').onclick=()=>select([selected[0],Math.min(MAXIMA[1],selected[1]+1)]);
$('budget-map').addEventListener('click', event => {
  const cell = event.target.closest('button[data-r]');
  if (cell) select([Number(cell.dataset.r), Number(cell.dataset.s)]);
});
$('services').max = String(SERVICE_STEPS.length - 1);
$('services').value = String(SERVICE_STEPS.indexOf(DEFAULT_SERVICES));
$('teams').max = String(TEAM_STEPS.length - 1);
$('teams').value = String(TEAM_STEPS.indexOf(DEFAULT_TEAMS));
$('limit-states').textContent = count(STATE_CAPACITY);
for (const span of document.querySelectorAll('.budget-count')) span.textContent = count(BUDGETS.length);
$('services').addEventListener('input', () => { $('services-value').textContent = services(); plan().catch(planFailed); });
$('teams').addEventListener('input', () => { $('teams-value').textContent = teamCount(); plan().catch(planFailed); });

// The density grid: each layer in runs of packages, most depended-on first,
// shaded by the share affected.
function renderField() {
  const { distance, vulnerable } = state;
  $('field').innerHTML = density(registry, distance, CELLS).map(({ layer, count: n, affected, hit, size: runs }) => {
    let start = registry.starts[layer];
    const cells = Array.from(hit, (h, cell) => {
      const from = start, share = h / runs[cell];
      start += runs[cell];
      const holds = vulnerable >= from && vulnerable < start;
      return `<i data-from="${from}" data-to="${start}" style="--share:${Math.round(100 * share)}%"${holds ? ' data-s="v"' : ''} title="${LAYERS[layer].name} ${count(from - registry.starts[layer] + 1)}–${count(start - registry.starts[layer])} by popularity: ${count(h)} of ${count(runs[cell])} affected"></i>`;
    }).join('');
    return `<div class="layer"><div class="layer-head"><span>${LAYERS[layer].name}</span><span class="count"><b>${count(affected)}</b> of ${count(n)} affected</span></div><div class="density" style="--cells:${hit.length}">${cells}</div></div>`;
  }).join('');
}

function renderWaves() {
  const counts = waves(state.distance), most = Math.max(...counts);
  $('waves').innerHTML = `<h3 class="subhead">Affected packages by shortest chain</h3><ol class="wave-bars">${counts.map((n, d) => `<li><span class="wave-label">${d ? plural(d, 'link') : 'Vulnerable'}</span><span class="wave-bar"><span style="width:${Math.max(0.5, 100 * n / most)}%"></span></span><span class="wave-value">${count(n)}</span></li>`).join('')}</ol>`;
}

function explain(id) {
  if (!state) return;
  const { vulnerable, read, distance } = state;
  $('explain').value = pkgName(id);
  for (const cell of $('field').querySelectorAll('[data-sel]')) cell.removeAttribute('data-sel');
  for (const cell of $('field').querySelectorAll('i')) if (id >= Number(cell.dataset.from) && id < Number(cell.dataset.to)) cell.setAttribute('data-sel', '');
  if (id === vulnerable) {
    $('chain').innerHTML = `<p class="chain-note"><strong>${pkgName(id)}</strong> is the vulnerable package. The first rule derives <code>affected(${pkgName(id)})</code> from <code>vulnerable(${pkgName(id)})</code>.</p>`;
    return;
  }
  const steps = chain(read, registry.edges, vulnerable, id);
  if (!steps) {
    $('chain').innerHTML = `<p class="chain-note"><b class="tag">Not affected</b> <strong>${pkgName(id)}</strong> (${layerName(id).toLowerCase()}) has no chain of dependencies to ${pkgName(vulnerable)}. The certificate check below proves that no rule derives it.</p>`;
    return;
  }
  const links = steps.length - 1;
  $('chain').innerHTML = `<ol class="steps">${steps.map((step, i) => `${i ? '<li class="link" aria-hidden="true">depends on</li>' : ''}<li class="node${i === links ? ' hit' : ''}"><span class="pkg">${pkgName(step)}</span><span class="layer">${i === links ? 'Vulnerable · ' : ''}${layerName(step)}</span></li>`).join('')}</ol>
    <p class="chain-note">${plural(links, 'dependency link')}, each checked against the dependency list. ${distance[id] === links ? 'No shorter chain exists: a breadth-first search finds the same distance.' : `A breadth-first search finds a chain of ${plural(distance[id], 'link')}.`}</p>`;
}

async function check() {
  $('check').disabled = true;
  $('verdict').innerHTML = '<p class="status">Checking…</p>';
  const { read, result } = state;
  const checked = await client.check();
  const omitted = read.tuples[read.tuples.length - 1];
  const rejected = await client.check({ omitted: read.tuples.length - 1 });
  const affected = read.tuples.length;
  const reason = rejected.refusal?.detail ?? rejected.refusal?.reason ?? JSON.stringify(rejected.refusal);
  $('verdict').innerHTML = checked.accepted ? `<p class="verdict-line"><b class="tag admitted">Accepted</b>The ${plural(affected, 'package')} listed are affected, and the other ${count(registry.total - affected)} are not.</p>
    <dl class="figures">
      <div><dt>derivations checked</dt><dd>${count(affected)}</dd></div>
      <div><dt>certificate size</dt><dd>${size(result.certificateBytes)}</dd></div>
      <div><dt>to check, in your browser</dt><dd class="accent" id="fig-check">${ms(checked.checkMs)}</dd></div>
      <div><dt>record replayed</dt><dd id="fig-replay">${checked.confirmed ? 'Confirmed' : 'Not confirmed'}</dd></div>
    </dl>
    <dl class="record">
      <div><dt>Program</dt><dd><code>${short(checked.record.source_id)}</code></dd></div>
      <div><dt>Source form</dt><dd id="source-form">${sourceForm(checked.record, result.sourceBytes)}</dd></div>
      <div><dt>Certificate</dt><dd><code>${short(checked.record.certificate)}</code></dd></div>
      <div><dt>Checker</dt><dd><code>${short(checked.record.checker)}</code></dd></div>
    </dl>
    <p class="status">The record names what was checked and which code checked it. Replaying it checks the certificate again and compares the new record field by field, in ${ms(checked.replayMs)} here.</p>
    <p class="verdict-line forged"><b class="tag ${rejected.accepted ? '' : 'refuted'}">${rejected.accepted ? 'Accepted' : 'Rejected'}</b><span>A copy that leaves out <strong>${pkgName(omitted)}</strong>, claiming it is safe${rejected.accepted ? ', was accepted' : `: <code>${reason}</code>`}, in ${ms(rejected.checkMs)}.</span></p>`
    : `<p class="verdict-line"><b class="tag refuted">Rejected</b>${JSON.stringify(checked.refusal)}</p>`;
  if (checked.accepted && checked.confirmed && !rejected.accepted) document.documentElement.dataset.checked = 'true';
  $('check').disabled = false;
}

const failed = error => { $('blast-status').textContent = `Could not run: ${error.message ?? error}`; };
const named = (input, then) => {
  const id = lookup(input.value);
  if (id === undefined) { $('blast-status').textContent = `No package is named "${input.value}".`; return; }
  then(id);
};
$('suggested').addEventListener('click', event => {
  const id = event.target.closest('.chip')?.dataset.id;
  if (id !== undefined) serial(() => mark(Number(id))).catch(failed);
});
$('pick').addEventListener('change', () => named($('pick'), id => serial(() => mark(id)).catch(failed)));
$('explain').addEventListener('change', () => named($('explain'), explain));
$('field').addEventListener('click', event => {
  const cell = event.target.closest('i[data-from]');
  if (!cell || !state) return;
  // The affected package in the run with the longest chain, else the run's
  // most depended-on package.
  const from = Number(cell.dataset.from), to = Number(cell.dataset.to);
  let best = from;
  for (let id = from; id < to; id++) if (state.distance[id] > state.distance[best]) best = id;
  explain(best);
});
$('check').addEventListener('click', () => serial(check).catch(error => { $('verdict').innerHTML = `<p class="status">Could not check: ${error.message}</p>`; $('check').disabled = false; }));

const runLadder = ladder({
  module: './blast-model.js', generate: 'ecosystem', source: 'ladderSource', sizes: LADDER, unit: 'packages',
  measure: result => ({ x: result.certificate.fact_count, derived: result.certificate.tuples.length }),
  note: rows => `The largest registry's prepared source is ${size(rows.at(-1).sourceBytes)}, close to the 8 MiB the module admits.`,
});

try {
  const { first } = await serial(load);
  await serial(() => mark(first));
  await state.planned;
  document.documentElement.dataset.ready = 'true';
  runLadder();
} catch (error) { failed(error); }
renderEngines($('engines'), 'blast');
