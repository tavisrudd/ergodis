// Rebuild a lost block: the slider, live figures, disk map, XOR proof and the
// plans-versus-steps chart. The model, solver client and worker are the core
// repair modules; this file holds only the page logic.
import { DISK_COUNTS, LOST_BLOCK, RepairClient, formatPower, planExponent, replay, stripe } from '/ergodis/core/repair-model.js';

const $ = id => document.getElementById(id);
const slider = $('disks');
const client = new RepairClient();
window.addEventListener('pagehide', () => client.close());

const bits = values => `<span class="bits">${values.map(bit => `<i data-on="${bit}"></i>`).join('')}</span>`;
const ms = value => value < 1 ? `${value.toFixed(2)} ms` : value < 100 ? `${value.toFixed(1)} ms` : `${Math.round(value)} ms`;
const count = n => n.toLocaleString('en-US');

function renderDisks(fragments, reads) {
  const read = new Set(reads.map(r => `${r.disk}:${r.fragment}`));
  const map = $('disk-map');
  map.classList.toggle('dense', fragments.length > 96);
  map.setAttribute('aria-label', `${fragments.length} surviving disks; ${reads.length} fragments are read, on disks ${[...new Set(reads.map(r => r.disk + 1))].join(', ')}`);
  map.innerHTML = fragments.map((pair, disk) => {
    const used = pair.map((_, j) => read.has(`${disk}:${j}`));
    return `<span class="disk" data-read="${used.some(Boolean)}" title="Disk ${disk + 1}">${pair.map((f, j) => `<span class="fragment" data-read="${used[j]}">${f.map(bit => `<i data-on="${bit}"></i>`).join('')}</span>`).join('')}</span>`;
  }).join('');
}

function renderProof(plan) {
  const pad = '<span class="pad"></span>';
  const rows = plan.reads.map(r => `<span>Disk ${r.disk + 1}, fragment ${r.fragment + 1}</span>${bits(r.bits)}${pad}`).join('');
  const verdict = plan.repairs ? '<span class="match" data-ok="true">✓ matches</span>' : '<span class="match" data-ok="false">✗ differs</span>';
  $('proof').innerHTML = `${rows}<span class="rule"></span><span class="result">XOR of the reads</span><span class="result">${bits(plan.xor)}</span>${pad}<span class="target">Lost block</span><span class="target">${bits(LOST_BLOCK)}</span>${verdict}`;
  $('proof').hidden = false;
  $('proof-note').textContent = plan.repairs
    ? 'Replayed on this page: the XOR of the read fragments equals the lost block.'
    : 'Replay failed: the returned plan does not rebuild the block.';
}

let request = 0;
async function solveSelected() {
  const disks = DISK_COUNTS[Number(slider.value)];
  const mine = ++request;
  $('disks-value').textContent = disks;
  $('edge-disks').textContent = disks;
  $('fig-plans').innerHTML = formatPower(planExponent(disks));
  $('repair-status').textContent = `Finding the cheapest plan for ${disks} disks…`;
  const fragments = stripe(disks);
  try {
    const { result, solve_ms } = await client.solve(fragments);
    if (mine !== request) return;
    if (!result.feasible) { $('repair-status').textContent = 'No set of fragments rebuilds this block.'; return; }
    const plan = replay(fragments, result.local_labels);
    $('fig-steps').textContent = count(result.transitions_examined);
    $('fig-time').textContent = ms(solve_ms);
    $('fig-cost').textContent = result.cost;
    const years = planExponent(disks) - 9 - Math.log10(3.156e7);
    $('repair-status').innerHTML = years > 0
      ? `Listing every plan at a billion per second would take ${formatPower(years)} years.`
      : 'This stripe is small enough to list every plan, but Ergodis does not need to.';
    renderDisks(fragments, plan.reads);
    renderProof(plan);
  } catch (error) { if (mine === request) $('repair-status').textContent = `Could not solve: ${error.message}`; }
}
slider.addEventListener('input', solveSelected);

// Both series are counts on one log10 axis; the step line carries its own
// value so the visitor can read it despite the compressed scale.
function renderChart(rows) {
  const root = $('scaling');
  const W = 640, H = 300, L = 44, R = 92, T = 12, B = 30;
  const maxX = DISK_COUNTS.at(-1), maxY = Math.ceil(Math.max(...rows.map(r => r.plans)) / 20) * 20;
  const x = d => L + (d / maxX) * (W - L - R), y = e => T + (1 - e / maxY) * (H - T - B);
  const ticks = []; for (let e = 0; e <= maxY; e += 20) ticks.push(e);
  const path = key => rows.map((r, i) => `${i ? 'L' : 'M'}${x(r.disks).toFixed(1)},${y(r[key]).toFixed(1)}`).join('');
  const last = rows.at(-1);
  root.innerHTML = `<svg viewBox="0 0 ${W} ${H}" role="img" aria-label="Possible read plans rise to 10 to the ${Math.floor(last.plans)} at ${last.disks} disks while search steps reach only ${count(last.stepCount)}">
    <g class="grid">${ticks.map(e => `<line x1="${L}" x2="${W - R}" y1="${y(e)}" y2="${y(e)}"/>`).join('')}</g>
    <g class="axis">${ticks.map(e => `<text x="${L - 8}" y="${y(e) + 4}" text-anchor="end">10${e ? `<tspan dy="-5" font-size="8">${e}</tspan>` : '⁰'}</text>`).join('')}
      ${rows.map(r => `<text x="${x(r.disks)}" y="${H - 8}" text-anchor="middle">${r.disks}</text>`).join('')}</g>
    <path class="line series-plans" d="${path('plans')}"/><path class="line series-steps" d="${path('steps')}"/>
    ${rows.map(r => `<circle class="dot series-plans" r="4" cx="${x(r.disks)}" cy="${y(r.plans)}"/><circle class="dot series-steps" r="4" cx="${x(r.disks)}" cy="${y(r.steps)}"/>`).join('')}
    <text class="direct series-plans" x="${x(last.disks) + 10}" y="${y(last.plans) + 4}">read plans</text>
    <text class="direct series-steps" x="${x(last.disks) + 10}" y="${y(last.steps) + 4}">search steps</text>
    <text class="direct series-steps value" x="${x(last.disks) - 6}" y="${y(last.steps) - 12}" text-anchor="end">${count(last.stepCount)} steps at ${last.disks} disks</text>
    <line class="crosshair" y1="${T}" y2="${H - B}" visibility="hidden"/>
    <rect x="${L}" y="${T}" width="${W - L - R}" height="${H - T - B}" fill="transparent"/>
  </svg><div class="tooltip" hidden></div>`;
  const svg = root.querySelector('svg'), hair = svg.querySelector('.crosshair'), tip = root.querySelector('.tooltip');
  const show = event => {
    const box = svg.getBoundingClientRect(), scale = W / box.width;
    const px = (event.clientX - box.left) * scale;
    const row = rows.reduce((a, b) => Math.abs(x(b.disks) - px) < Math.abs(x(a.disks) - px) ? b : a);
    hair.setAttribute('x1', x(row.disks)); hair.setAttribute('x2', x(row.disks)); hair.setAttribute('visibility', 'visible');
    tip.innerHTML = `<strong>${row.disks} disks</strong><span class="swatch" style="background:var(--c-muted)"></span>${formatPower(row.plans)} plans<br><span class="swatch" style="background:var(--c-accent)"></span>${count(row.stepCount)} steps · ${ms(row.ms)}`;
    tip.hidden = false;
    tip.style.left = `${Math.max(0, Math.min(x(row.disks) / scale + 12, box.width - 190))}px`; tip.style.top = '8px';
  };
  const target = svg.querySelector('rect');
  target.addEventListener('pointermove', show);
  target.addEventListener('pointerdown', show);
  target.addEventListener('pointerleave', () => { hair.setAttribute('visibility', 'hidden'); tip.hidden = true; });
  $('scaling-table').innerHTML = `<tr><th>Disks</th><th>Possible read plans</th><th>Search steps</th><th>Time</th><th>Fragments read</th></tr>${rows.map(r => `<tr><td>${r.disks}</td><td>${formatPower(r.plans)}</td><td class="num">${count(r.stepCount)}</td><td class="num">${ms(r.ms)}</td><td class="num">${r.cost}</td></tr>`).join('')}`;
}

try {
  await solveSelected();
  const rows = [];
  for (const disks of DISK_COUNTS) {
    const fragments = stripe(disks);
    const { result, solve_ms } = await client.solve(fragments);
    if (!replay(fragments, result.local_labels).repairs) throw Error(`the plan for ${disks} disks does not replay`);
    rows.push({ clock_scope: 'clock includes JSON', disks, plans: planExponent(disks), steps: Math.log10(result.transitions_examined), stepCount: result.transitions_examined, ms: solve_ms, cost: result.cost });
  }
  renderChart(rows);
  document.documentElement.dataset.ready = 'true';
} catch (error) {
  $('scaling').innerHTML = `<p class="status">Could not solve every stripe size: ${error.message}.</p>`;
}
