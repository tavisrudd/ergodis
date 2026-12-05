import { showMinimalRepair } from '/ergodis/core/access-repair.js';
// Who can get in: the four-rule access audit over a generated organisation,
// violations against a policy, the certified route of a violator, the
// independent check with a forged copy, the checked fix search and, in a
// collapsed coda, the recursive cheapest route. Engine code is imported from
// the core.
import { ACCOUNTS, CATEGORIES, EDITS, RESOURCES, TYPES, allowedBy, categoryNames, readCertificate, replayAccess, route, searchFix, source } from '/ergodis/core/access-model.js';
import { DatalogClient } from '/ergodis/core/datalog-client.js';
import { CUT, INFINITY, AccessWorker, STEPS, SYSTEMS, TARGET, cheapestRoute, costs, dijkstra, source as escalationSource } from '/ergodis/core/escalation-model.js';

const $ = id => document.getElementById(id);
const ms = value => value < 10 ? `${value.toFixed(1)} ms` : `${Math.round(value).toLocaleString('en-US')} ms`;
const count = n => n.toLocaleString('en-US');
const plural = (n, word, many = `${word}s`) => `${count(n)} ${n === 1 ? word : many}`;
const escape = text => String(text).replace(/[&<>"]/g, c => `&${{ '&': 'amp', '<': 'lt', '>': 'gt', '"': 'quot' }[c]};`);
const size = bytes => bytes >= 1 << 20 ? `${(bytes / (1 << 20)).toFixed(1)} MiB` : `${Math.round(bytes / 1024).toLocaleString('en-US')} KiB`;
// Model modules are resolved by the worker against the core directory.
const MODEL = './access-model.js';
const TRIALS_SHOWN = 3;

let org, src, state, system = 0, policy = new Set(RESOURCES[0].policy), selected;
const name = id => org.names[id];
const client = new DatalogClient();
// One package worker serves Evolve's proposals and the recursive coda.
const recursive = new AccessWorker();
window.addEventListener('pagehide', () => { client.close(); recursive.close(); });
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
  // Walking the group nesting upwards from every account must give exactly
  // the certified access rights.
  const replay = replayAccess(org);
  for (let i = 0; i < replay.length; i++) if ((read.access[i] >= 0) !== (replay[i] === 1)) throw Error('The group walk disagrees with the certificate');
  const summary = Object.fromEntries(result.summary.relations.map(r => [r.name, r.tuples]));
  if (summary.can_access !== read.counts.can_access || summary.member !== read.counts.member) throw Error('The certificate and the evaluation disagree on the count');
  state = { result, read, summary };
  $('fig-evaluate').textContent = ms(result.evaluateMs);
  $('limit-bytes').textContent = size(result.sourceBytes);
  $('audit-status').textContent = `${plural(result.certificate.fact_count, 'input fact')}, from which the rules derive ${count(summary.member)} group memberships and ${count(summary.can_access)} access rights. A separate walk of the group nesting on this page finds the same access rights.${result.firstLoad ? ` The Datalog module downloaded and started in ${ms(result.moduleMs)}.` : ''}`;
  render();
  $('check').disabled = false;
}

function render() {
  for (const chip of $('systems').children) chip.setAttribute('aria-pressed', String(Number(chip.dataset.system) === system));
  $('policy').innerHTML = CATEGORIES.map(c => `<button type="button" class="chip" data-category="${c.key}" aria-pressed="${policy.has(c.key)}">${c.name}</button>`).join('');
  if (!state) return;
  const resource = org.resources[system], spec = RESOURCES[system], R = org.resources.length;
  const allowed = allowedBy(policy), access = state.read.access;
  const all = new Uint32Array(CATEGORIES.length), can = new Uint32Array(CATEGORIES.length);
  let reach = 0;
  const routes = new Map();
  for (let u = 0; u < org.users; u++) {
    const hit = access[u * R + system] >= 0, mask = org.categories[u];
    if (hit) reach++;
    for (let c = 0; c < CATEGORIES.length; c++) if (mask & (1 << c)) { all[c]++; if (hit) can[c]++; }
    if (hit && !allowed(org, u)) routes.set(u, route(src, state.read, u, resource));
  }
  const violators = [...routes.keys()].sort((a, b) => routes.get(b).groups.length - routes.get(a).groups.length || name(a).localeCompare(name(b)));
  $('fig-reach').textContent = count(reach);
  $('fig-violations').textContent = count(violators.length);
  $('fig-violations').className = violators.length ? 'bad' : 'good';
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
    <p class="chain-note">The route has ${plural(r.groups.length ? r.groups.length + 2 : 2, 'step')}, each checked against the input facts: ${r.groups.length ? `${r.groups.length > 1 ? 'one membership, then nesting facts' : 'one membership'}, ` : ''}a role assignment and a grant. The policy does not allow ${categoryNames(org.categories[user]).map(n => n.toLowerCase()).join(' or ')}.</p>`;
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
  let reach = 0;
  for (let u = 0; u < org.users; u++) if (read.access[u * R + system] >= 0) reach++;
  const what = RESOURCES[system].name.toLowerCase();
  $('verdict').innerHTML = checked.accepted ? `<p class="verdict-line"><b class="tag admitted">Accepted</b><span>The access lists for all eight systems are exact. ${plural(reach, 'account')} can reach the ${what}, and the other ${count(org.users - reach)} are proved unable to.</span></p>
    <dl class="figures">
      <div><dt>derivations checked</dt><dd>${count(read.rules.length)}</dd></div>
      <div><dt>certificate size</dt><dd>${size(result.certificateBytes)}</dd></div>
      <div><dt>to check, in your browser</dt><dd class="accent" id="fig-check">${ms(checked.checkMs)}</dd></div>
      <div><dt>checked a second time</dt><dd id="fig-replay">${checked.confirmed ? 'Same result' : 'Different result'}</dd></div>
    </dl>
    <p class="status">Keep the program and the certificate with the audit, and anyone can check it again later and get the same result.</p>
    <p class="verdict-line forged"><b class="tag ${rejected.accepted ? '' : 'refuted'}">${rejected.accepted ? 'Accepted' : 'Rejected'}</b><span>A forged copy hides <strong>${escape(name(hiddenUser))}</strong>, claiming they cannot reach the ${what}. ${rejected.accepted ? `The checker accepted it in ${ms(rejected.checkMs)}.` : `The checker rejected it in ${ms(rejected.checkMs)}: applying the rules to the claimed lists derives an access right outside them.`}</span></p>`
    : `<p class="verdict-line"><b class="tag refuted">Rejected</b><span>The checker did not accept this certificate.</span></p>`;
  if (checked.accepted && checked.confirmed && !rejected.accepted) document.documentElement.dataset.checked = 'true';
  $('check').disabled = false;
}

// The smallest fix: Evolve proposes edit sets, and every one is evaluated with
// the required-access rule and its certificate checked, on a small pool of
// workers that each hold the organisation.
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
const ORIGINS = { 'as it is': 'starting point', 'exhaustive single edit': 'every single edit is tried' };
const origin = text => ORIGINS[text] ?? text;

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

let trialRows = [], showAll = false;
function renderTrials() {
  const rows = showAll ? trialRows : trialRows.slice(0, TRIALS_SHOWN);
  $('fix-trials-list').innerHTML = rows.join('');
  const more = $('fix-more');
  more.hidden = trialRows.length <= TRIALS_SHOWN;
  more.textContent = showAll ? `Show the first ${TRIALS_SHOWN}` : `Show all ${count(trialRows.length)} edit sets`;
  more.setAttribute('aria-expanded', String(showAll));
}
$('fix-more').addEventListener('click', () => { showAll = !showAll; renderTrials(); });

async function findFix() {
  fixClients = Array.from({ length: POOL }, () => new DatalogClient());
  idle.push(...fixClients);
  await Promise.all(fixClients.map(c => c.generate({ module: MODEL, fn: 'organisation', args: [ACCOUNTS], reply: false })));
  const started = performance.now();
  $('fix-status').textContent = `Searching on ${plural(POOL, 'worker')}: Evolve proposes edit sets, and each is evaluated and its certificate checked…`;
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
    trialRows.push(`<li data-fixed="${trial.fixed}"><div class="trial-head"><b class="tag ${trial.fixed ? 'admitted' : 'refuted'}">${trial.fixed ? 'Fixed' : 'Rejected'}</b><span class="edits">${escape(describeEdits(trial.edits))}</span></div><p>${reason(trial)}</p><small>${escape(origin(trial.origin))} · certificate checked in ${ms(trial.checked.checkMs)}</small></li>`);
    renderTrials();
    $('fix-trials').textContent = count(trialRows.length);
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
    <p class="status">${smallest.length > 1 ? `${plural(smallest.length, `${fix.edits.length}-edit fix`, `${fix.edits.length}-edit fixes`)} were found; this one removes the fewest access rights. ` : ''}Every single edit was evaluated and checked, and none fixes the policy, so no fix from these candidates is smaller.</p>`;
  $('fix-status').textContent = `${plural(search.trials.length, 'edit set')} evaluated and checked. No single edit fixes it: each either leaves a violator or takes away a required right.`;
  if (!singlesFixed && search.singles.length === EDITS.length) document.documentElement.dataset.fixed = String(fix.edits.length);
}

// The one-thread comparison, computed from the same data the claim block reads.
async function oneThread() {
  const data = await (await fetch('/ergodis/core/access-operation-comparison.json', { cache: 'no-cache' })).json();
  const rows = data.queries?.access?.rows ?? [];
  // Rows where Soufflé's median is lower, split by whether the observed ranges overlap.
  const behind = rows.filter(r => r.engines.souffle_1 && r.engines.ergodis && r.engines.souffle_1.ms < r.engines.ergodis.ms);
  if (!behind.length) return;
  const loses = behind.filter(r => r.engines.souffle_1.range_hi < r.engines.ergodis.range_lo);
  const level = behind.filter(r => !loses.includes(r));
  const where = set => {
    const from = Math.min(...set.map(r => r.facts));
    return rows.filter(r => r.facts >= from).every(r => set.includes(r)) ? `from ${count(from)} input facts upward` : `at ${plural(set.length, 'size')} of ${rows.length}`;
  };
  const best = rows.every(r => {
    const others = Object.entries(r.engines).filter(([k]) => !k.startsWith('ergodis')).map(([, v]) => v.ms);
    return r.engines.ergodis_n && r.engines.ergodis_n.ms < Math.min(...others);
  });
  const parts = [
    loses.length ? `Soufflé is faster than Ergodis ${where(loses)}` : '',
    level.length ? `${loses.length ? 'elsewhere ' : ''}Soufflé's median is lower ${where(level)}, but the observed ranges overlap, so the two are level` : '',
  ].filter(Boolean).join('; ');
  $('one-thread').textContent = `When each engine computes answers alone on one thread, ${parts}.${best ? ' With each engine at its best measured thread count, Ergodis has the lowest median at every size.' : ''} Building the complete certificate adds to the Ergodis time.`;
}

// Going further: the cheapest route, defined recursively. Evaluated when opened.
const initial = STEPS.map(s => s.hours);
let weights = initial.slice(), snapshot, previous, escalation;
const list = names => names.map((n, i) => i ? n.toLowerCase() : n).join(', ').replace(/, ([^,]*)$/, ' and $1');
const hours = v => v >= INFINITY ? 'unreachable' : `${v} h`;

function renderCosts(work, updateMs) {
  const cost = costs(snapshot.certificate);
  const replay = dijkstra(weights);
  if (cost.some((v, i) => v !== replay[i])) throw Error('Dijkstra on this page disagrees with the certified costs');
  const scale = Math.max(...cost.filter(v => v < INFINITY), ...(previous ?? []).filter(v => v < INFINITY));
  $('costs').innerHTML = SYSTEMS.map((sys, i) => {
    const was = previous?.[i], changed = was !== undefined && was !== cost[i];
    return `<div class="cost-row${i === TARGET ? ' target' : ''}"${changed && cost[i] > was ? ' data-changed' : ''}><span class="name">${sys}</span><span class="bar"><span style="width:${Math.max(2, 100 * cost[i] / scale)}%"></span></span><span class="value">${hours(cost[i])}${changed ? ` <s>${hours(was)}</s>` : ''}</span></div>`;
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
    ? `Every system's cheapest effort, evaluated and checked in ${ms(updateMs)}. Dijkstra's algorithm on this page gives the same values.`
    : `${cut ? 'Key rotated: the wiki step is removed' : 'Key restored'}, and the update was checked before it committed. ${rose.length ? `${list(rose)} became more expensive.${cycle ? ' The bastion host and the deploy key reach each other, yet neither keeps the other\'s old cost.' : ''}` : 'Every cost is back to its original value.'} Dijkstra on this page agrees.`;
  $('cut').textContent = cut ? 'Restore the deploy key in the wiki' : 'Rotate the deploy key pasted in the wiki';
}

function escalate() {
  escalation ??= (async () => {
    $('esc-status').textContent = 'Evaluating…';
    const { snapshot: first, ms: took } = await recursive.create(escalationSource(weights));
    snapshot = first;
    renderCosts(snapshot.work, took);
    $('cut').disabled = false;
    document.documentElement.dataset.coda = 'ready';
  })().catch(error => failed('esc-status', error));
  return escalation;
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
$('coda').addEventListener('toggle', () => { if ($('coda').open) escalate(); });
if ($('coda').open) escalate();

render();
oneThread().catch(error => console.warn('One-thread comparison unavailable', error));
try {
  await serial(async () => { await generate(); await evaluate(); });
} catch (error) { failed('audit-status', error); }
if (state) {
  try {
    await findFix();
    await showMinimalRepair(org, $('minimal-repair'));
    document.documentElement.dataset.ready = 'true';
  } catch (error) { failed('fix-status', error); failed('minimal-repair', error); }
}
