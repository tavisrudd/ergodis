import './hardening.js';
import { showMinimalRepair } from './access-repair.js';
import { ACCOUNTS, CATEGORIES, EDITS, LADDER, RESOURCES, TYPES, allowedBy, categoryNames, readCertificate, replayAccess, route, searchFix, source } from './access-model.js';
import { DatalogClient, hex, sourceForm } from './datalog-client.js';
import { CUT, INFINITY, AccessWorker, STEPS, SYSTEMS, TARGET, cheapestRoute, costs, dijkstra, source as escalationSource } from './escalation-model.js';
import { renderEngines } from './engines.js';
import { highlightAll } from './highlight.js';
import { ladder } from './ladder.js';

const $ = id => document.getElementById(id);
highlightAll();
const ms = value => value < 10 ? `${value.toFixed(1)} ms` : `${Math.round(value).toLocaleString('en-US')} ms`;
const count = n => n.toLocaleString('en-US');
const plural = (n, word, many = `${word}s`) => `${count(n)} ${n === 1 ? word : many}`;
const short = id => `${hex(id).slice(0, 16)}…`;
const escape = text => String(text).replace(/[&<>"]/g, c => `&${{ '&': 'amp', '<': 'lt', '>': 'gt', '"': 'quot' }[c]};`);
const size = bytes => bytes >= 1 << 20 ? `${(bytes / (1 << 20)).toFixed(1)} MiB` : `${Math.round(bytes / 1024).toLocaleString('en-US')} KiB`;
const MODEL = './access-model.js';

let org, src, state, system = 0, policy = new Set(RESOURCES[0].policy), selected;
const name = id => org.names[id];
const client = new DatalogClient();
window.addEventListener('pagehide', () => client.close());
let queue = Promise.resolve();
const serial = task => (queue = queue.then(task, task));

$('systems').innerHTML = RESOURCES.map((r, i) => `<button type="button" class="chip" data-system="${i}">${r.name}</button>`).join('');

async function generate() {
  let fraction = 0;
  const show = () => { $('audit-status').textContent = `Generating an organisation of ${count(ACCOUNTS)} accounts in a worker… ${Math.round(100 * fraction)}%`; };
  const timer = setTimeout(show, 200);
  const { dataset } = await client.generate({ module: MODEL, fn: 'organisation', args: [ACCOUNTS] }, progress => { fraction = progress.fraction; if ($('audit-status').textContent.startsWith('Generating')) show(); });
  clearTimeout(timer);
  org = dataset;
  src = source(org);
  $('intro-accounts').textContent = count(org.users);
  $('intro-depth').textContent = count(org.depth);
  $('limit-rows').textContent = `${count(org.maxRows)} rows`;
}

async function evaluate() {
  $('audit-status').textContent = `Evaluating the rules over ${count(org.users)} accounts…`;
  const result = await client.evaluate({ build: { module: MODEL, fn: 'workerSource' } });
  const read = readCertificate(org, src, result.certificate);
  // Independent replay: walking the group nesting upwards from every account
  // must give exactly the certified access rights.
  const replay = replayAccess(org);
  for (let i = 0; i < replay.length; i++) if ((read.access[i] >= 0) !== (replay[i] === 1)) throw Error('The group walk disagrees with the certificate');
  const summary = Object.fromEntries(result.summary.relations.map(r => [r.name, r.tuples]));
  if (summary.can_access !== read.counts.can_access || summary.member !== read.counts.member) throw Error('The certificate and the evaluation disagree on the count');
  state = { result, read, summary };
  $('fig-evaluate').textContent = ms(result.evaluateMs);
  $('limit-bytes').textContent = size(result.sourceBytes);
  $('audit-status').textContent = `${plural(result.certificate.fact_count, 'fact')} in, and the rules derive ${count(summary.member)} group memberships and ${count(summary.can_access)} access rights in ${result.summary.rounds} rounds. A separate walk of the group nesting on this page finds the same access rights.${result.firstLoad ? ` The Datalog module downloaded and started in ${ms(result.moduleMs)}.` : ''}`;
  render();
  $('check').disabled = false;
}

function render() {
  for (const chip of $('systems').children) chip.setAttribute('aria-pressed', String(Number(chip.dataset.system) === system));
  $('policy').innerHTML = CATEGORIES.map(c => `<button type="button" class="chip" data-category="${c.key}" aria-pressed="${policy.has(c.key)}">${c.name}</button>`).join('');
  if (!state) return;
  const position = system, resource = org.resources[system], spec = RESOURCES[system], R = org.resources.length;
  const allowed = allowedBy(policy), access = state.read.access;
  const all = new Uint32Array(CATEGORIES.length), can = new Uint32Array(CATEGORIES.length);
  let reach = 0;
  const routes = new Map();
  for (let u = 0; u < org.users; u++) {
    const hit = access[u * R + position] >= 0, mask = org.categories[u];
    if (hit) reach++;
    for (let c = 0; c < CATEGORIES.length; c++) if (mask & (1 << c)) { all[c]++; if (hit) can[c]++; }
    if (hit && !allowed(org, u)) routes.set(u, route(src, state.read, u, resource));
  }
  const violators = [...routes.keys()].sort((a, b) => routes.get(b).groups.length - routes.get(a).groups.length || name(a).localeCompare(name(b)));
  $('fig-reach').textContent = count(reach);
  $('fig-violations').textContent = count(violators.length);
  $('fig-unable').textContent = count(org.users - reach);
  $('categories').innerHTML = `<tr><th>Accounts</th><th class="num">All</th><th class="num">Can reach</th><th class="num">Cannot</th></tr>${CATEGORIES.map((c, i) => `<tr${policy.has(c.key) ? ' class="allowed"' : can[i] ? ' class="breach"' : ''}><td>${c.name}${policy.has(c.key) ? ' <b class="tag admitted">allowed</b>' : ''}</td><td class="num">${count(all[i])}</td><td class="num">${count(can[i])}</td><td class="num">${count(all[i] - can[i])}</td></tr>`).join('')}`;
  $('violators-heading').textContent = violators.length ? `${plural(violators.length, 'violation')} of the policy` : 'No violations';
  const shown = violators.slice(0, 40);
  $('violators').innerHTML = violators.length
    ? `<ul class="violator-list">${shown.map(u => { const r = routes.get(u); return `<li><button type="button" data-user="${u}"><span class="who">${escape(name(u))}</span><span class="kind">${TYPES[org.type[u]]}</span><span class="via">${r.groups.length ? `via ${r.groups.map(name).join(' → ')}` : 'role assigned directly'} · ${name(r.role)}</span></button></li>`; }).join('')}</ul>${violators.length > shown.length ? `<p class="status">and ${plural(violators.length - shown.length, 'more')}.</p>` : ''}`
    : `<p class="chain-note">Nobody outside the policy can reach the ${spec.name.toLowerCase()}. The certificate check below proves it, not just this list.</p>`;
  selected = violators.includes(selected) ? selected : violators[0];
  explain(selected, routes.get(selected));
  state.violators = violators; state.routes = routes;
}

function explain(user, r) {
  for (const button of $('violators').querySelectorAll('button')) button.setAttribute('aria-pressed', String(Number(button.dataset.user) === user));
  if (user === undefined) { $('route').innerHTML = '<p class="chain-note">No violation to explain for this system and policy.</p>'; return; }
  const resource = org.resources[system];
  const nodes = [[name(user), TYPES[org.type[user]], 'from']];
  const links = [];
  r.groups.forEach((g, i) => { links.push(i ? 'nested in' : 'member of'); nodes.push([name(g), 'Group', '']); });
  links.push(r.groups.length ? 'which holds the role' : 'holds the role directly');
  nodes.push([name(r.role), 'Role', '']);
  links.push('which grants');
  nodes.push([name(resource), 'System', 'hit']);
  $('route').innerHTML = `<ol class="steps">${nodes.map(([label, kind, cls], i) => `${i ? `<li class="link" aria-hidden="true">${links[i - 1]}</li>` : ''}<li class="node${cls ? ` ${cls}` : ''}"><span class="pkg">${escape(label)}</span><span class="layer">${kind}</span></li>`).join('')}</ol>
    <p class="chain-note">${plural(r.groups.length ? r.groups.length + 2 : 2, 'step')}, each checked against the input facts: ${r.groups.length ? `${r.groups.length > 1 ? 'one membership, then nesting facts' : 'one membership'}, ` : ''}a role assignment and a grant. The policy does not allow ${categoryNames(org.categories[user]).map(n => n.toLowerCase()).join(' or ')}.</p>`;
}

async function check() {
  $('check').disabled = true;
  $('verdict').innerHTML = '<p class="status">Checking…</p>';
  const { read, result, violators } = state, R = org.resources.length;
  const checked = await client.check();
  // Hide the first violator, or, with none, the first account that can reach it.
  let hiddenUser = violators[0];
  for (let u = 0; hiddenUser === undefined && u < org.users; u++) if (read.access[u * R + system] >= 0) hiddenUser = u;
  const rejected = await client.check({ omitted: read.access[hiddenUser * R + system] });
  const reason = rejected.refusal?.detail ?? rejected.refusal?.reason ?? JSON.stringify(rejected.refusal);
  let reach = 0;
  for (let u = 0; u < org.users; u++) if (read.access[u * R + system] >= 0) reach++;
  $('verdict').innerHTML = checked.accepted ? `<p class="verdict-line"><b class="tag admitted">Accepted</b>The access lists for all eight systems are exact. ${plural(reach, 'account')} can reach the ${RESOURCES[system].name.toLowerCase()}, and the other ${count(org.users - reach)} cannot.</p>
    <dl class="figures">
      <div><dt>derivations checked</dt><dd>${count(read.rules.length)}</dd></div>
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
    <p class="status">Keep the program, the certificate and this record with the audit. Anyone can later check the certificate again and compare the new record field by field, as this page just did in ${ms(checked.replayMs)}; a record from different code or a different certificate does not replay.</p>
    <p class="verdict-line forged"><b class="tag ${rejected.accepted ? '' : 'refuted'}">${rejected.accepted ? 'Accepted' : 'Rejected'}</b><span>A copy that hides <strong>${escape(name(hiddenUser))}</strong>, claiming they cannot reach the ${RESOURCES[system].name.toLowerCase()}${rejected.accepted ? ', was accepted' : `: <code>${escape(reason)}</code>`}, in ${ms(rejected.checkMs)}.</span></p>`
    : `<p class="verdict-line"><b class="tag refuted">Rejected</b>${escape(JSON.stringify(checked.refusal))}</p>`;
  if (checked.accepted && checked.confirmed && !rejected.accepted) document.documentElement.dataset.checked = 'true';
  $('check').disabled = false;
}

// Fix it with the smallest change: Evolve proposes edit sets, and every one
// is evaluated with the required-access rule and its certificate checked, on
// a small pool of workers that each hold the organisation.
const POOL = Math.max(1, Math.min(3, (navigator.hardwareConcurrency || 2) - 1));
let fixClients = [];
window.addEventListener('pagehide', () => fixClients.forEach(c => c.close()));
const idle = [], waiting = [];
const acquire = () => idle.length ? Promise.resolve(idle.pop()) : new Promise(resolve => waiting.push(resolve));
const release = worker => { const next = waiting.shift(); if (next) next(worker); else idle.push(worker); };
const describeEdits = edits => edits.length ? edits.map(i => EDITS[i].label).join('; ') : 'No edits: the organisation as it is';
const lostText = ([u, x]) => {
  const role = org.categories[u] & (1 << CATEGORIES.findIndex(c => c.key === 'oncall')) ? 'on-call' : TYPES[org.type[u]].toLowerCase();
  return `${role} account <strong>${escape(name(u))}</strong> loses the ${name(x).toLowerCase()}`;
};
const requiredCount = () => org.required.length / 2;

function reason(trial) {
  if (trial.fixed) return `No account outside the policy reaches the production database, and all ${count(requiredCount())} required rights are kept.`;
  const parts = [];
  if (trial.violators.length) {
    const u = trial.violators[0], r = route(trial.src, trial.read, u, org.resources[0]);
    parts.push(`<strong>${escape(name(u))}</strong> still reaches it ${r.groups.length ? `via ${r.groups.map(name).join(' → ')}` : 'directly'} · ${name(r.role)}${trial.violators.length > 1 ? `, and ${plural(trial.violators.length - 1, 'other violator')}` : ''}`);
  }
  if (trial.lost.length) parts.push(`${lostText(trial.lost[0])}${trial.lost.length > 1 ? `, and ${plural(trial.lost.length - 1, 'other required right')}` : ''}`);
  return `${parts.join('; ')}.`;
}

async function findFix() {
  fixClients = Array.from({ length: POOL }, () => new DatalogClient());
  idle.push(...fixClients);
  await Promise.all(fixClients.map(c => c.generate({ module: MODEL, fn: 'organisation', args: [ACCOUNTS], reply: false })));
  const started = performance.now();
  const rows = [];
  $('fix-status').textContent = `Searching on ${plural(POOL, 'worker')}: Evolve proposes edit sets, each is evaluated and its certificate checked…`;
  const search = await searchFix(org, {
    evaluate: async edits => {
      const worker = await acquire();
      try {
        const result = await worker.evaluate({ build: { module: MODEL, fn: 'workerSource', args: [edits] } });
        return { src: source(org, edits), result, checked: await worker.check({ replay: false }) };
      } finally { release(worker); }
    },
    propose: request => recursive.propose(request),
  }, trial => {
    rows.push(`<li data-fixed="${trial.fixed}"><div class="trial-head"><b class="tag ${trial.fixed ? 'admitted' : 'refuted'}">${trial.fixed ? 'Fixed' : 'Rejected'}</b><span class="edits">${escape(describeEdits(trial.edits))}</span></div><p>${reason(trial)}</p><small>${trial.origin} · certificate checked in ${ms(trial.checked.checkMs)}</small></li>`);
    $('fix-trials-list').innerHTML = rows.join('');
    $('fix-trials').textContent = count(rows.length);
  });
  const searchMs = performance.now() - started;
  fixClients.forEach(c => c.close());
  const singlesFixed = search.singles.filter(t => t.fixed).length;
  $('fix-singles').textContent = `${singlesFixed} of ${search.singles.length}`;
  $('fix-ms').textContent = ms(searchMs);
  if (!search.fixes.length) { $('fix-status').textContent = 'No fix among the edit sets tried.'; return; }
  // Among the smallest fixes, prefer the one that removes the fewest other rights.
  const before = search.baseline.read.access, R = org.resources.length;
  const smallest = search.fixes.filter(t => t.edits.length === search.fixes[0].edits.length);
  const diff = trial => {
    const after = trial.read.access, removed = [], added = [];
    for (let k = 0; k < before.length; k++) {
      if (before[k] >= 0 && after[k] < 0) removed.push(k); else if (before[k] < 0 && after[k] >= 0) added.push(k);
    }
    return { removed, added };
  };
  const best = smallest.map(t => ({ t, ...diff(t) })).sort((a, b) => a.removed.length - b.removed.length)[0];
  const fix = best.t;
  $('fix-edits').textContent = count(fix.edits.length);
  const bySystem = new Map();
  for (const k of best.removed) { const x = org.resources[k % R]; if (!bySystem.has(x)) bySystem.set(x, []); bySystem.get(x).push(Math.floor(k / R)); }
  const kinds = users => { const c = new Map(); for (const u of users) c.set(TYPES[org.type[u]], (c.get(TYPES[org.type[u]]) ?? 0) + 1); return [...c].map(([k, n]) => { const [kind, from] = k.split(', '); return `${count(n)} ${kind.toLowerCase()}${n === 1 ? '' : 's'}${from ? ` from ${from}` : ''}`; }).join(', '); };
  $('fix-best').innerHTML = `<h3 class="subhead">Evolve’s fix</h3>
    <ol class="fix-edits">${fix.edits.map(i => `<li><span class="minus" aria-hidden="true">−</span><code>${EDITS[i].relation}(${EDITS[i].tuple.join(', ')})</code><small>${EDITS[i].label}</small></li>`).join('')}</ol>
    <p class="verdict-line"><b class="tag admitted">Accepted</b><span>The checker accepted this edit set's certificate in ${ms(fix.checked.checkMs)}: no violator reaches the production database and all ${count(requiredCount())} required rights are kept.</span></p>
    <h3 class="subhead">What changes</h3>
    <ul class="diff">${[...bySystem].map(([x, users]) => `<li><span class="minus" aria-hidden="true">−</span><span><strong>${name(x)}</strong>: ${plural(users.length, 'access right')} removed (${kinds(users)})</span></li>`).join('')}<li><span class="plus" aria-hidden="true">+</span><span>${best.added.length ? `${plural(best.added.length, 'access right')} added` : 'No access right added'}</span></li></ul>
    <p class="status">${smallest.length > 1 ? `${plural(smallest.length, `${fix.edits.length}-edit fix`, `${fix.edits.length}-edit fixes`)} were found; this one removes the fewest access rights. ` : ''}Every single edit among the eight was evaluated and checked, and none fixes the policy, so no fix from these candidates is smaller. Evolve's search is not claimed to cover larger edit sets.</p>`;
  $('fix-status').textContent = `${plural(search.trials.length, 'edit set')} evaluated and checked; Evolve made ${count(search.proposals)} proposals. No single edit fixes it: each either leaves a violator or takes away a required right.`;
  if (!singlesFixed && search.singles.length === EDITS.length) document.documentElement.dataset.fixed = String(fix.edits.length);
}

// The cheapest route, defined recursively.
const recursive = new AccessWorker();
window.addEventListener('pagehide', () => recursive.close());
const initial = STEPS.map(s => s.hours);
let weights = initial.slice(), snapshot, previous;
const list = names => names.map((n, i) => i ? n.toLowerCase() : n).join(', ').replace(/, ([^,]*)$/, ' and $1');
const hours = v => v >= INFINITY ? 'unreachable' : `${v} h`;

function renderCosts(work, updateMs) {
  const cost = costs(snapshot.certificate);
  const replay = dijkstra(weights);
  if (cost.some((v, i) => v !== replay[i])) throw Error('Dijkstra on this page disagrees with the certified costs');
  const scale = Math.max(...cost.filter(v => v < INFINITY), ...(previous ?? []).filter(v => v < INFINITY));
  $('costs').innerHTML = SYSTEMS.map((system, i) => {
    const was = previous?.[i], changed = was !== undefined && was !== cost[i];
    return `<div class="cost-row${i === TARGET ? ' target' : ''}"${changed && cost[i] > was ? ' data-changed' : ''}><span class="name">${system}</span><span class="bar"><span style="width:${Math.max(2, 100 * cost[i] / scale)}%"></span></span><span class="value">${hours(cost[i])}${changed ? ` <s>${hours(was)}</s>` : ''}</span></div>`;
  }).join('');
  const path = cheapestRoute(cost, weights, TARGET);
  $('esc-route').innerHTML = `<ol class="steps">${path.map((node, i) => {
    const step = i ? STEPS.find(s => s.from === path[i - 1] && s.to === node) : null;
    return `${step ? `<li class="link" aria-hidden="true">${step.how}, ${step.hours} h</li>` : ''}<li class="node${node === TARGET ? ' hit' : ''}"><span class="pkg">${SYSTEMS[node]}</span><span class="layer">${cost[node]} h</span></li>`;
  }).join('')}</ol>`;
  $('esc-target').textContent = hours(cost[TARGET]);
  $('esc-update').textContent = ms(updateMs);
  $('esc-work').textContent = count(work.product_checks);
  const rose = previous ? SYSTEMS.filter((_, i) => cost[i] > previous[i]) : [];
  const cycle = ['Bastion host', 'Deploy key'].every(n => rose.includes(n));
  const cut = weights[CUT] >= INFINITY;
  $('esc-status').textContent = snapshot.work.kind === 'fresh'
    ? `Every system's cheapest effort, evaluated and verified in ${ms(updateMs)}. Dijkstra's algorithm on this page gives the same values.`
    : `${cut ? 'Key rotated: the runbook step is removed' : 'Key restored'}, update ${snapshot.sequence} ${work.kind === 'retraction' ? 'recomputed from the facts' : 'propagated from the changed step'} and was verified before it committed. ${rose.length ? `${list(rose)} became more expensive.${cycle ? ' The bastion host and the deploy key reach each other, yet neither keeps the other\'s old cost.' : ''}` : 'Every cost is back to its original value.'} Dijkstra on this page agrees.`;
  $('cut').textContent = cut ? 'Restore the deploy key in the wiki' : 'Rotate the deploy key pasted in the wiki';
}

async function escalate() {
  const { snapshot: first, ms: took } = await recursive.create(escalationSource(weights));
  snapshot = first;
  renderCosts(snapshot.work, took);
  $('cut').disabled = false;
}

async function toggleCut() {
  $('cut').disabled = true;
  const step = STEPS[CUT], old = weights[CUT], value = old >= INFINITY ? initial[CUT] : INFINITY;
  previous = costs(snapshot.certificate);
  const { snapshot: next, ms: took } = await recursive.replace({ schema: 1, expected_sequence: snapshot.sequence, expected_source: snapshot.certificate.source_id, relation: 'step', tuple: [step.from, step.to], expected_old: old, value });
  snapshot = next;
  weights[CUT] = value;
  renderCosts(snapshot.work, took);
  $('cut').disabled = false;
}

const failed = (id, error) => { $(id).textContent = `Could not run: ${error.message ?? error}`; };
$('systems').addEventListener('click', event => {
  const chip = event.target.closest('[data-system]');
  if (!chip) return;
  system = Number(chip.dataset.system);
  policy = new Set(RESOURCES[system].policy);
  selected = undefined;
  render();
});
$('policy').addEventListener('click', event => {
  const key = event.target.closest('[data-category]')?.dataset.category;
  if (!key) return;
  if (policy.has(key)) policy.delete(key); else policy.add(key);
  render();
});
$('violators').addEventListener('click', event => {
  const user = event.target.closest('[data-user]')?.dataset.user;
  if (user === undefined) return;
  selected = Number(user);
  explain(selected, state.routes.get(selected));
});
$('check').addEventListener('click', () => serial(check).catch(error => { $('verdict').innerHTML = `<p class="status">Could not check: ${escape(error.message)}</p>`; $('check').disabled = false; }));
$('cut').addEventListener('click', () => toggleCut().catch(error => { failed('esc-status', error); $('cut').disabled = false; }));

const runLadder = ladder({
  module: MODEL, generate: 'organisation', source: 'workerSource', sizes: LADDER, unit: 'accounts',
  measure: result => ({ x: result.certificate.fact_count, derived: result.certificate.rules.length }),
});

render();
const escalation = escalate();
const audit = serial(async () => { await generate(); await evaluate(); });
const results = await Promise.allSettled([audit, escalation]);
if (results[0].status === 'rejected') failed('audit-status', results[0].reason);
if (results[1].status === 'rejected') failed('esc-status', results[1].reason);
if (results[0].status === 'fulfilled') results.push(...await Promise.allSettled([(async () => { await findFix(); await showMinimalRepair(org, $('minimal-repair')); })()]));
if (results[2]?.status === 'rejected') { failed('fix-status', results[2].reason); failed('minimal-repair', results[2].reason); }
if (results.length === 3 && results.every(r => r.status === 'fulfilled')) document.documentElement.dataset.ready = 'true';
if (results[0].status === 'fulfilled') runLadder();
renderEngines($('engines'), 'access');
