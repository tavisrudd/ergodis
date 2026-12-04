// Synthesized capacity theorems, drawn from a fleet race's own result: each
// proved bound's region on the pool-size grid, its lineage (the same form with
// successively better parameters), the compiled upper envelope (which proved
// bounds stay active and which are dominated), and the discovered job classes.
// Every region is recomputed with the lab's own admission functions.

import {admitBound} from '/ergodis/capacity-reduction.mjs';
import {admitCover, coverFormula} from '/ergodis/cover-theorems.mjs';

const SVG = 'http://www.w3.org/2000/svg';
const count = n => Number(n).toLocaleString('en-US');
const esc = s => String(s).replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const SHORT = ['CPU', 'GPU', 'Transfer'];

function svgRoot(w, h, label) {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', `0 0 ${w} ${h}`); svg.setAttribute('role', 'img'); svg.setAttribute('aria-label', label);
  const node = (name, attrs, text, parent = svg) => { const e = document.createElementNS(SVG, name); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); if (text !== undefined) e.textContent = text; parent.append(e); return e; };
  return {svg, node};
}

/** Grid cells as capacities, in the race's query order (x-major). */
export function gridCells(raw) {
  return raw.grid.x.flatMap(x => raw.grid.y.map(y => [x, y, raw.grid.fixed]));
}

/** The discovery events that carry a proposal, paired with their proved receipts.
 * The runner appends one receipt per non-refuted proposal, in discovery order. */
export function provedVersions(raw) {
  const events = raw.discovery.filter(e => e.status !== 'rejected');
  if (events.length !== (raw.live_evidence ?? []).length) return null;
  const map = new Map();
  events.forEach((e, i) => {
    const receipt = raw.live_evidence[i], p = receipt.proposal;
    const cover = p.kind === 'partition-resource-cover.v1';
    if (cover && coverFormula(p) !== e.formula) throw Error('Proposal order does not match the discovery record');
    map.set(e.key, {event: e, receipt, cover, bound: cover ? admitCover(raw.model, p) : admitBound(raw.model, raw.target, p)});
  });
  return map;
}

/** Cells a proved bound excludes on its own (not just the ones it reached first). */
export function regionOf(raw, version, cells = gridCells(raw)) {
  const out = new Set();
  cells.forEach((c, i) => { if (version.bound.upper(c) < raw.target) out.add(i); });
  return out;
}

/** The equation of a bound, typeset from its proposal. */
export function equationHTML(raw, version) {
  const p = version.receipt.proposal;
  if (version.cover) return mathify(coverFormula(p));
  const terms = p.weights.map((w, k) => w ? `${w === 1 ? '' : `${w}·`}${SHORT[k]}` : null).filter(Boolean);
  return `${terms.map(esc).join(' + ')} ≥ ${count(p.required)} <span class="eq-note">needed for ${count(raw.target)} jobs</span>`;
}
/** A discovered formula in the flyout's plain form: no zero terms, no coefficient 1,
 * · for multiplication, thousands separators, and the floor forms unchanged. */
export function formulaText(text) {
  const m = String(text).match(/^(.*\d+ × \w+.*) ≥ (\d+)$/);
  if (m) {
    const terms = m[1].split(' + ').map(t => t.match(/^(\d+) × (\w+)$/)).filter(Boolean).filter(([, c]) => Number(c)).map(([, c, name]) => `${c === '1' ? '' : `${c}·`}${name}`);
    return `${terms.join(' + ')} ≥ ${count(m[2])}`;
  }
  return plainCover(text);
}
function plainCover(text) {
  let t = String(text).replace(/completed jobs/g, 'jobs').replace(/ \/ /g, '/');
  const m = t.match(/^(.*≤ )\((.*)\)$/);
  if (m) { let depth = 0, whole = true; for (const ch of m[2]) { depth += ch === '(' ? 1 : ch === ')' ? -1 : 0; if (depth < 0) { whole = false; break; } } if (whole && depth === 0) t = m[1] + m[2]; }
  return t;
}
export function mathify(text) {
  return esc(plainCover(text));
}

/** The lineage of a bound: its ancestors by parent key, oldest first, refuted ones included. */
export function lineage(raw, key) {
  const byKey = new Map(raw.discovery.map(e => [e.key, e]));
  const chain = [];
  // A parent carried over from an earlier run is recorded under a receipt key; match it by family and genome.
  const carried = parent => raw.discovery.find(e => e.origin === 'retained' && (e.formula?.startsWith('Resource weights') ? 'weight' : 'cover') === parent.split(':')[0] && e.genome.join(',') === parent.split(':')[1]);
  for (let e = byKey.get(key); e; e = e.parent ? byKey.get(e.parent) ?? carried(e.parent) : null) chain.unshift(e);
  return chain;
}

/** When each admitted bound switched in, from the samples that record it. */
export function admissionTimes(raw) {
  const times = new Map();
  for (const s of raw.samples) if (s.reduction?.evidence) times.set(s.reduction.evidence, s.elapsed_s);
  return times;
}

function gridFrame(raw, cell, label, draw) {
  const xs = raw.grid.x, ys = raw.grid.y, ny = ys.length, L = 46, B = 34, T = 8;
  const w = L + xs.length * cell + 8, h = T + ny * cell + B;
  const {svg, node} = svgRoot(w, h, label);
  const at = i => ({x: L + Math.floor(i / ny) * cell, y: T + (ny - 1 - (i % ny)) * cell});
  draw({node, at, ny, nx: xs.length});
  node('text', {x: L, y: h - 18, class: 'pane-tick'}, `${xs[0]}`);
  node('text', {x: L + xs.length * cell, y: h - 18, 'text-anchor': 'end', class: 'pane-tick'}, `${xs.at(-1)}`);
  node('text', {x: L + xs.length * cell / 2, y: h - 4, 'text-anchor': 'middle', class: 'pane-tick'}, 'CPU slots');
  node('text', {x: L - 6, y: T + ny * cell, 'text-anchor': 'end', class: 'pane-tick'}, `${ys[0]}`);
  node('text', {x: L - 6, y: T + 9, 'text-anchor': 'end', class: 'pane-tick'}, `${ys.at(-1)}`);
  node('text', {x: 10, y: T + ny * cell / 2, class: 'pane-tick', transform: `rotate(-90 10 ${T + ny * cell / 2})`, 'text-anchor': 'middle'}, 'GPU slots');
  return svg;
}

function edgePath(set, at, cell, nx, ny) {
  const has = (xi, yi) => xi >= 0 && yi >= 0 && xi < nx && yi < ny && set.has(xi * ny + yi);
  let d = '';
  for (const i of set) {
    const xi = Math.floor(i / ny), yi = i % ny, {x, y} = at(i);
    if (!has(xi - 1, yi)) d += `M${x},${y}v${cell}`;
    if (!has(xi + 1, yi)) d += `M${x + cell},${y}v${cell}`;
    if (!has(xi, yi + 1)) d += `M${x},${y}h${cell}`;
    if (!has(xi, yi - 1)) d += `M${x},${y + cell}h${cell}`;
  }
  return d;
}

/** Successive versions of one bound overlaid: each version's own region edge, the newest filled. */
export function lineagePicture(raw, regions) {
  const cell = 11;
  return gridFrame(raw, cell, 'Successive versions of the bound on the pool-size grid', ({node, at, nx, ny}) => {
    const last = regions.at(-1)?.set ?? new Set();
    for (let i = 0; i < nx * ny; i++) { const {x, y} = at(i); node('rect', {x: x + .5, y: y + .5, width: cell - 1, height: cell - 1, class: last.has(i) ? 'cell-this' : 'cell-open'}); }
    regions.forEach((r, k) => node('path', {d: edgePath(r.set, at, cell, nx, ny), class: 'lineage-edge', 'stroke-opacity': (0.35 + 0.65 * (k + 1) / regions.length).toFixed(2), 'stroke-width': k === regions.length - 1 ? 2 : 1.2}));
  });
}

/** The compiled envelope: for every pool size, the active bound that is tightest there. */
export function envelope(raw, versions) {
  const cells = gridCells(raw), active = raw.bound_compilation?.active_evidence ?? [];
  const all = [...versions.values()], byHash = new Map(all.map(v => [v.receipt.sha256, v]));
  const act = active.map(h => byHash.get(h)).filter(Boolean);
  const owner = cells.map(c => { let best = -1, bestUpper = Infinity; act.forEach((v, k) => { const u = v.bound.upper(c); if (u < bestUpper) { bestUpper = u; best = k; } }); return {best, upper: bestUpper}; });
  const uppers = new Map(all.map(v => [v, cells.map(c => v.bound.upper(c))]));
  const dominated = all.filter(v => !act.includes(v)).map(v => {
    const mine = uppers.get(v);
    const by = act.find(a => uppers.get(a).every((u, i) => u <= mine[i]));
    return {version: v, by};
  });
  return {cells, active: act, owner, dominated};
}

export function envelopePicture(raw, env) {
  const cell = 11;
  return gridFrame(raw, cell, 'Pool sizes coloured by the active bound that is tightest there', ({node, at, nx, ny}) => {
    const n = Math.max(1, env.active.length);
    for (let i = 0; i < nx * ny; i++) {
      const {x, y} = at(i), o = env.owner[i], answered = o.upper < raw.target;
      node('rect', {x: x + .5, y: y + .5, width: cell - 1, height: cell - 1, class: 'qubit', 'fill-opacity': answered ? (0.25 + 0.75 * (o.best % 12) / Math.max(1, Math.min(11, n - 1))).toFixed(2) : 0.05});
    }
    env.active.forEach((_, k) => {
      const set = new Set(env.owner.flatMap((o, i) => o.best === k && o.upper < raw.target ? [i] : []));
      if (set.size) node('path', {d: edgePath(set, at, cell, nx, ny), class: 'bound-edge thin'});
    });
  });
}

/** The discovered job classes: every job as a square, coloured by its class. */
export function classPicture(raw) {
  const classes = raw.structure_evidence.proposal.classes, n = raw.model.families.length;
  const owner = new Array(n); classes.forEach((c, k) => c.forEach(j => { owner[j] = k; }));
  const cols = Math.min(36, n), cell = 9, rows = Math.ceil(n / cols);
  const {svg, node} = svgRoot(cols * cell + 2, rows * cell + 2, 'Every job, coloured by its discovered class');
  for (let j = 0; j < n; j++) node('rect', {x: 1 + (j % cols) * cell + .5, y: 1 + Math.floor(j / cols) * cell + .5, width: cell - 1, height: cell - 1, class: 'qubit', 'fill-opacity': (0.25 + 0.75 * owner[j] / Math.max(1, classes.length - 1)).toFixed(2)});
  return svg;
}

/** One line per class: its size and the loads its options put on CPU, GPU and transfer. */
export function classEquations(raw) {
  const names = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L'];
  return raw.structure_evidence.proposal.classes.map((c, k) => {
    const options = raw.model.families[c[0]].map(o => o.map((v, r) => v ? `${v === 1 ? '' : `${v}·`}${SHORT[r]}` : null).filter(Boolean).join(' + ') || 'nothing');
    return `<span class="eq-term">${names[k] ?? k + 1}</span> × ${count(c.length)} jobs: ${options.map(esc).join(' <span class="eq-or">or</span> ')}`;
  });
}
