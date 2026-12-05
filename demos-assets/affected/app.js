// Who is affected: the two-rule affected set over a generated registry, its
// certificate, an explanation chain, the independent check with a forged copy
// and the in-browser scaling ladder. Engine code is imported from the core.
import { LADDER, LAYERS, PACKAGES, chain, density, dependents, layerOf, packageId, packageName, reach, readCertificate, waves } from '/ergodis/core/blast-model.js';
import { DatalogClient } from '/ergodis/core/datalog-client.js';
import { ladder } from '/ergodis/core/ladder.js';

const $ = id => document.getElementById(id);
const ms = value => value < 10 ? `${value.toFixed(1)} ms` : `${Math.round(value).toLocaleString('en-US')} ms`;
const count = n => n.toLocaleString('en-US');
const plural = (n, word) => `${count(n)} ${word}${n === 1 ? '' : 's'}`;
const size = bytes => bytes >= 1 << 20 ? `${(bytes / (1 << 20)).toFixed(1)} MiB` : `${Math.round(bytes / 1024).toLocaleString('en-US')} KiB`;
const CELLS = 40;
// Model modules are resolved by the worker against the core directory.
const MODEL = './blast-model.js';

const client = new DatalogClient();
window.addEventListener('pagehide', () => client.close());
let registry, reverse, state, queue = Promise.resolve();
const serial = task => (queue = queue.then(task, task));
const pkgName = id => packageName(registry, id);
const layerName = id => LAYERS[layerOf(registry, id)].one;

/** Show `text()` in the status line only if a step is still running after 200 ms. */
function slow(text) {
  const timer = setTimeout(() => { $('blast-status').textContent = text(); }, 200);
  return () => clearTimeout(timer);
}

async function load() {
  let fraction = 0;
  const message = () => `Generating a registry of ${count(PACKAGES)} packages in a worker… ${Math.round(100 * fraction)}%`;
  const done = slow(message);
  const { dataset } = await client.generate({ module: MODEL, fn: 'ecosystem', args: [PACKAGES] }, progress => {
    fraction = progress.fraction;
    if ($('blast-status').textContent.startsWith('Generating')) $('blast-status').textContent = message();
  });
  done();
  registry = dataset;
  reverse = dependents(registry.total, registry.edges);
  $('intro-packages').textContent = count(registry.total);
  const fanIn = id => reverse.offset[id + 1] - reverse.offset[id];
  const ranked = (layer, n) => {
    const ids = [];
    for (let id = registry.starts[layer]; id < registry.starts[layer] + registry.counts[layer]; id++) ids.push(id);
    return ids.sort((a, b) => fanIn(b) - fanIn(a)).slice(0, n);
  };
  const popular = [0, 1, 2, 3].flatMap(layer => ranked(layer, [60, 400, 600, 600][layer])).sort((a, b) => fanIn(b) - fanIn(a));
  $('package-names').innerHTML = popular.map(id => `<option value="${pkgName(id)}"></option>`).join('');
  const suggested = [[ranked(0, 1)[0], 'core library'], [ranked(1, 4)[3], 'foundation'], [ranked(2, 3)[2], 'framework'], [ranked(3, 12)[11], 'plugin']];
  $('suggested').innerHTML = suggested.map(([id, kind]) => `<button type="button" class="chip" data-id="${id}">${pkgName(id)}<small>${kind}</small></button>`).join('');
  return suggested[0][0];
}

async function mark(vulnerable) {
  $('check').disabled = true;
  $('verdict').innerHTML = '';
  delete document.documentElement.dataset.checked;
  $('pick').value = pkgName(vulnerable);
  for (const chip of document.querySelectorAll('.chip')) chip.setAttribute('aria-pressed', String(Number(chip.dataset.id) === vulnerable));
  $('blast-status').textContent = `Evaluating the rules with ${pkgName(vulnerable)} vulnerable…`;
  const result = await client.evaluate({ build: { module: MODEL, fn: 'workerSource', args: [vulnerable] } });
  const read = readCertificate(registry.total, result.certificate);
  const affected = read.tuples.length;
  // A breadth-first search over the reversed edges must find exactly the
  // certified set.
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
  $('blast-status').textContent = `${pkgName(vulnerable)} reaches ${plural(affected, 'package')} of ${count(registry.total)}; the other ${count(registry.total - affected)} are proved safe. A separate graph search on this page finds the same set.${result.firstLoad ? ` The Datalog module downloaded and started in ${ms(result.moduleMs)}.` : ''}`;
  let deepest = vulnerable;
  distance.forEach((d, id) => { if (d > distance[deepest]) deepest = id; });
  explain(deepest);
  $('check').disabled = false;
}

// Each layer in runs of packages, most depended-on first, shaded by the share affected.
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
    $('chain').innerHTML = `<p class="chain-note"><b class="tag admitted">Proved safe</b> <strong>${pkgName(id)}</strong> (${layerName(id).toLowerCase()}) has no chain of dependencies to ${pkgName(vulnerable)}. The certificate check below proves that no rule derives it.</p>`;
    return;
  }
  const links = steps.length - 1;
  $('chain').innerHTML = `<ol class="steps">${steps.map((step, i) => `${i ? '<li class="link" aria-hidden="true">depends on</li>' : ''}<li class="node${i === links ? ' hit' : ''}"><span class="pkg">${pkgName(step)}</span><span class="layer">${i === links ? 'Vulnerable · ' : ''}${layerName(step)}</span></li>`).join('')}</ol>
    <p class="chain-note">The chain has ${plural(links, 'dependency link')}, each checked against the dependency list. ${distance[id] === links ? 'No shorter chain exists: a breadth-first search finds the same distance.' : `A breadth-first search finds a chain of ${plural(distance[id], 'link')}.`}</p>`;
}

async function check() {
  $('check').disabled = true;
  $('verdict').innerHTML = '<p class="status">Checking…</p>';
  const { read, result } = state;
  const checked = await client.check();
  const omitted = read.tuples[read.tuples.length - 1];
  const rejected = await client.check({ omitted: read.tuples.length - 1 });
  const affected = read.tuples.length;
  $('verdict').innerHTML = checked.accepted ? `<p class="verdict-line"><b class="tag admitted">Accepted</b><span>The ${plural(affected, 'package')} listed are affected, and the other ${count(registry.total - affected)} are proved safe.</span></p>
    <dl class="figures">
      <div><dt>derivations checked</dt><dd>${count(affected)}</dd></div>
      <div><dt>certificate size</dt><dd>${size(result.certificateBytes)}</dd></div>
      <div><dt>to check, in your browser</dt><dd class="accent" id="fig-check">${ms(checked.checkMs)}</dd></div>
      <div><dt>checked a second time</dt><dd id="fig-replay">${checked.confirmed ? 'Same result' : 'Different result'}</dd></div>
    </dl>
    <p class="verdict-line forged"><b class="tag ${rejected.accepted ? '' : 'refuted'}">${rejected.accepted ? 'Accepted' : 'Rejected'}</b><span>A forged copy leaves out <strong>${pkgName(omitted)}</strong>, claiming it is safe. ${rejected.accepted ? `The checker accepted it in ${ms(rejected.checkMs)}.` : `The checker rejected it in ${ms(rejected.checkMs)}: applying the rules to the claimed set derives a package outside it.`}</span></p>`
    : `<p class="verdict-line"><b class="tag refuted">Rejected</b><span>The checker did not accept this certificate.</span></p>`;
  if (checked.accepted && checked.confirmed && !rejected.accepted) document.documentElement.dataset.checked = 'true';
  $('check').disabled = false;
}

const failed = error => { $('blast-status').textContent = `Could not run: ${error.message ?? error}`; };
const named = (input, then) => {
  const id = packageId(registry, input.value);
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
  // The run's package with the longest chain, else its most depended-on package.
  const from = Number(cell.dataset.from), to = Number(cell.dataset.to);
  let best = from;
  for (let id = from; id < to; id++) if (state.distance[id] > state.distance[best]) best = id;
  explain(best);
});
$('check').addEventListener('click', () => serial(check).catch(error => { $('verdict').innerHTML = `<p class="status">Could not check: ${error.message}</p>`; $('check').disabled = false; }));

const runLadder = ladder({
  module: MODEL, generate: 'ecosystem', source: 'ladderSource', sizes: LADDER, unit: 'packages',
  measure: result => ({ x: result.certificate.fact_count, derived: result.certificate.tuples.length }),
});

try {
  const first = await serial(load);
  await serial(() => mark(first));
  document.documentElement.dataset.ready = 'true';
  runLadder();
} catch (error) { failed(error); }
