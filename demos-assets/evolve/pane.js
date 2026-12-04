// The shortcut pane: a flyout on the right that shows one reduction from a
// race, drawn from that reduction's own data in the race result (its proposal,
// its bound, its permutation, its counterexample). Nothing here is illustrative:
// when the data cannot support a picture, the pane shows words only.

import {coordinateOrbits, createCssSymmetryChecker} from '/ergodis/css-discovery.mjs';

const SVG = 'http://www.w3.org/2000/svg';
const count = n => Number(n).toLocaleString('en-US');
const compact = n => {
  const v = Number(n);
  for (const [size, word] of [[1e12, 'trillion'], [1e9, 'billion'], [1e6, 'million']]) if (v >= size) return `${Number((v / size).toPrecision(v / size < 10 ? 2 : 3))} ${word}`;
  return count(v);
};
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text !== undefined) e.textContent = text; return e; };
function svgRoot(w, h, label) {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', `0 0 ${w} ${h}`); svg.setAttribute('role', 'img'); svg.setAttribute('aria-label', label);
  const node = (name, attrs, text) => { const e = document.createElementNS(SVG, name); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); if (text !== undefined) e.textContent = text; svg.append(e); return e; };
  return {svg, node};
}

// ---------------------------------------------------------------------------
// Pictures.

/** Fleet bound: the CPU × GPU grid of pool sizes, shaded by which bound removed each. */
export function boundPicture(raw, evidenceIndex) {
  const xs = raw.grid.x, ys = raw.grid.y, ny = ys.length, owner = new Map();
  raw.evidence.forEach((e, k) => { for (const i of e.excluded_indices) owner.set(i, k); });
  const cell = 11, L = 46, B = 34, T = 8, w = L + xs.length * cell + 8, h = T + ny * cell + B;
  const {svg, node} = svgRoot(w, h, 'Grid of CPU by GPU pool sizes, shaded by the bound that answered each');
  const at = (xi, yi) => ({x: L + xi * cell, y: T + (ny - 1 - yi) * cell});
  for (let xi = 0; xi < xs.length; xi++) for (let yi = 0; yi < ny; yi++) {
    const k = owner.get(xi * ny + yi), {x, y} = at(xi, yi);
    node('rect', {x: x + .5, y: y + .5, width: cell - 1, height: cell - 1, class: k === evidenceIndex ? 'cell-this' : k !== undefined && k < evidenceIndex ? 'cell-earlier' : k !== undefined ? 'cell-later' : 'cell-open'});
  }
  // The boundary of this bound's region: edges between its cells and the rest.
  const mine = (xi, yi) => xi >= 0 && yi >= 0 && xi < xs.length && yi < ny && owner.get(xi * ny + yi) === evidenceIndex;
  let d = '';
  for (let xi = 0; xi < xs.length; xi++) for (let yi = 0; yi < ny; yi++) {
    if (!mine(xi, yi)) continue;
    const {x, y} = at(xi, yi);
    if (!mine(xi - 1, yi)) d += `M${x},${y}v${cell}`;
    if (!mine(xi + 1, yi)) d += `M${x + cell},${y}v${cell}`;
    if (!mine(xi, yi + 1)) d += `M${x},${y}h${cell}`;
    if (!mine(xi, yi - 1)) d += `M${x},${y + cell}h${cell}`;
  }
  node('path', {d, class: 'bound-edge'});
  node('text', {x: L, y: h - 18, class: 'pane-tick'}, `${xs[0]}`);
  node('text', {x: L + xs.length * cell, y: h - 18, 'text-anchor': 'end', class: 'pane-tick'}, `${xs.at(-1)}`);
  node('text', {x: L + xs.length * cell / 2, y: h - 4, 'text-anchor': 'middle', class: 'pane-tick'}, 'CPU slots');
  node('text', {x: L - 6, y: T + ny * cell, 'text-anchor': 'end', class: 'pane-tick'}, `${ys[0]}`);
  node('text', {x: L - 6, y: T + 9, 'text-anchor': 'end', class: 'pane-tick'}, `${ys.at(-1)}`);
  node('text', {x: 10, y: T + ny * cell / 2, class: 'pane-tick', transform: `rotate(-90 10 ${T + ny * cell / 2})`, 'text-anchor': 'middle'}, 'GPU slots');
  return svg;
}

/** Hadamard pair join: the candidate funnel, every number from the race result. */
export function joinPicture(rows) {
  const w = 360, rowH = 46, h = rows.length * rowH + 8, L = 8, max = Math.log10(Math.max(...rows.map(r => r.value), 10));
  const {svg, node} = svgRoot(w, h, 'Candidates before and after the pair join, on a logarithmic scale');
  rows.forEach((r, i) => {
    const y = 4 + i * rowH, len = Math.max(4, (w - 2 * L) * Math.log10(Math.max(1, r.value) + 1) / (max + 0.0001));
    node('text', {x: L, y: y + 12, class: 'pane-label'}, r.label);
    node('rect', {x: L, y: y + 18, width: len, height: 14, class: r.cls ?? 'bar'});
    node('text', {x: Math.min(L + len + 6, w - 4), y: y + 30, 'text-anchor': L + len + 6 > w - 70 ? 'end' : 'start', class: 'pane-value'}, compact(r.value));
  });
  return svg;
}

/** The torus layout of a bivariate bicycle code: two halves of `rows` × 12 qubits.
 * The layout is used only when the shift along a row and the shift down a column
 * both pass the code's symmetry check; otherwise qubits are drawn in index order. */
const layouts = new WeakMap();
function layoutOf(model) {
  if (layouts.has(model)) return layouts.get(model);
  const n = model.physical[0].length, half = n / 2, cols = 12, check = createCssSymmetryChecker(model);
  const perm = f => ({kind: 'coordinate-permutation.v1', images: Array.from({length: n}, (_, i) => f(i))});
  let torus = Number.isInteger(half / cols);
  try {
    check(perm(i => Math.floor(i / half) * half + Math.floor((i % half) / cols) * cols + ((i % cols) + 1) % cols));
    check(perm(i => Math.floor(i / half) * half + ((i % half) + cols) % half));
  } catch { torus = false; }
  const layout = torus
    ? {torus, n, cols, rows: half / cols, place: i => ({block: Math.floor(i / half), r: Math.floor((i % half) / cols), c: i % cols})}
    : {torus, n, cols: Math.ceil(Math.sqrt(n)), rows: Math.ceil(n / Math.ceil(Math.sqrt(n))), place: i => ({block: 0, r: Math.floor(i / Math.ceil(Math.sqrt(n))), c: i % Math.ceil(Math.sqrt(n))})};
  layouts.set(model, layout);
  return layout;
}

function qubitGrid(model, paint, label) {
  const lay = layoutOf(model), cell = lay.rows > 8 ? 9 : 12, gap = 14, blocks = lay.torus ? 2 : 1;
  const w = blocks * lay.cols * cell + (blocks - 1) * gap + 4, h = lay.rows * cell + 20;
  const {svg, node} = svgRoot(w, h, label);
  for (let i = 0; i < lay.n; i++) {
    const p = lay.place(i), x = 2 + p.block * (lay.cols * cell + gap) + p.c * cell, y = 2 + p.r * cell;
    paint(i, x, y, cell, node);
  }
  if (lay.torus) for (const [b, name] of [[0, 'left half'], [1, 'right half']]) node('text', {x: 2 + b * (lay.cols * cell + gap), y: h - 4, class: 'pane-tick'}, name);
  return {svg, torus: lay.torus};
}

/** Code symmetry: qubits coloured by orbit after this symmetry joins the earlier ones. */
export function orbitPicture(model, generators, anchors) {
  const n = model.physical[0].length, groups = coordinateOrbits(n, generators), owner = new Array(n);
  groups.forEach((g, k) => g.forEach(i => { owner[i] = k; }));
  const reps = new Set(anchors), shades = groups.length;
  const {svg, torus} = qubitGrid(model, (i, x, y, cell, node) => {
    const k = owner[i], o = shades <= 1 ? .7 : .3 + .7 * (k % 12) / Math.min(11, shades - 1);
    node('rect', {x: x + .5, y: y + .5, width: cell - 1, height: cell - 1, class: 'qubit', 'fill-opacity': o.toFixed(2)});
    if (reps.has(i)) node('circle', {cx: x + cell / 2, cy: y + cell / 2, r: cell * .3, class: 'rep'});
  }, `The ${n} qubits coloured by orbit; marked qubits are the starting qubits still searched`);
  return {svg, torus, orbits: groups.length};
}

/** A move of the qubits described from its images, when it is a plain shift. */
export function describeMove(model, images) {
  const lay = layoutOf(model);
  if (!lay.torus) return null;
  const moves = new Set();
  for (let i = 0; i < lay.n; i++) {
    const a = lay.place(i), b = lay.place(images[i]);
    moves.add(`${b.block - a.block}:${(b.r - a.r + lay.rows) % lay.rows}:${(b.c - a.c + lay.cols) % lay.cols}`);
    if (moves.size > 1) break;
  }
  if (moves.size === 1) {
    const [db, dr, dc] = [...moves][0].split(':').map(Number);
    if (db === 0) return `It shifts every qubit ${dr ? `${dr} row${dr === 1 ? '' : 's'} down` : ''}${dr && dc ? ' and ' : ''}${dc ? `${dc} step${dc === 1 ? '' : 's'} along its row` : ''}, wrapping around the grid.`;
  }
  const swaps = Array.from({length: lay.n}, (_, i) => lay.place(i).block !== lay.place(images[i]).block).every(Boolean);
  return swaps ? 'It exchanges the two halves of the code with a twist, not a plain shift.' : 'It is a more complex rearrangement than a plain shift.';
}

// GF(2) rows as BigInt bit sets, reduced against a pivot basis.
function basisOf(rows) {
  const basis = new Map();
  for (let v of rows) {
    while (v) { const p = v.toString(2).length - 1; if (!basis.has(p)) { basis.set(p, v); break; } v ^= basis.get(p); }
  }
  return basis;
}
const reduce = (v, basis) => { while (v) { const p = v.toString(2).length - 1; if (!basis.has(p)) return v; v ^= basis.get(p); } return 0n; };
const bits = row => row.reduce((a, x, i) => x ? a | (1n << BigInt(i)) : a, 0n);

/** A refuted move: the first check (or observable) whose image the code does not contain. */
export function counterexample(model, images) {
  const n = model.physical[0].length, move = row => row.reduce((a, x, i) => x ? a | (1n << BigInt(images[i])) : a, 0n);
  const physical = basisOf(model.physical.map(bits));
  for (const [k, row] of model.physical.entries()) if (reduce(move(row), physical) !== 0n) return {kind: 'check', index: k, before: row.flatMap((x, i) => x ? [i] : []), after: row.flatMap((x, i) => x ? [images[i]] : [])};
  const combined = basisOf([...model.physical, ...model.logical].map(bits));
  for (const [k, row] of model.logical.entries()) if (reduce(move(row), combined) !== 0n) return {kind: 'observable', index: k, before: row.flatMap((x, i) => x ? [i] : []), after: row.flatMap((x, i) => x ? [images[i]] : [])};
  return null;
}

export function counterexamplePicture(model, found) {
  const before = new Set(found.before), after = new Set(found.after);
  return qubitGrid(model, (i, x, y, cell, node) => {
    node('rect', {x: x + .5, y: y + .5, width: cell - 1, height: cell - 1, class: after.has(i) ? 'qubit-after' : 'qubit-plain'});
    if (before.has(i)) node('rect', {x: x + 1.5, y: y + 1.5, width: cell - 3, height: cell - 3, class: 'qubit-before'});
  }, 'The check before the move, outlined, and its image after the move, filled').svg;
}

/** The reused 2 × 2 factors as small sign tables. */
export function factorTiles(factors) {
  const box = el('div', 'factors pane-factors');
  factors.forEach((f, j) => {
    if (j) box.append(el('span', 'kron', '⊗'));
    const t = el('table', 'factor');
    for (const row of f) { const tr = el('tr'); for (const v of row) tr.append(el('td', null, v === 1 ? '+' : '−')); t.append(tr); }
    box.append(t);
  });
  return box;
}

export function matrixCanvas(matrix, n) {
  const canvas = document.createElement('canvas'); canvas.width = n; canvas.height = n; canvas.className = 'pane-matrix';
  canvas.setAttribute('aria-label', `The ${n} × ${n} matrix: coloured cells are +1, plain cells −1`);
  const ctx = canvas.getContext('2d'), css = getComputedStyle(document.documentElement);
  const plus = css.getPropertyValue('--eg-d1').trim() || '#225899', minus = css.getPropertyValue('--c-surface-2').trim() || '#efebe2';
  for (let r = 0; r < n; r++) for (let c = 0; c < n; c++) { ctx.fillStyle = matrix[r * n + c] === 1 ? plus : minus; ctx.fillRect(c, r, 1, 1); }
  return canvas;
}

// ---------------------------------------------------------------------------
// The flyout itself: one shared element, opened from a ring or a narration line.

let pane = null;
function ensure() {
  if (pane) return;
  pane = el('aside', 'shortcut-pane'); pane.hidden = true;
  pane.setAttribute('aria-label', 'Shortcut details'); pane.setAttribute('aria-live', 'polite');
  document.addEventListener('keydown', e => { if (e.key === 'Escape' && !pane.hidden) closePane(); });
  document.body.append(pane);
}

export function closePane() {
  if (!pane || pane.hidden) return;
  pane.classList.remove('open'); pane.hidden = true;
  document.body.classList.remove('pane-open');
  for (const ring of document.querySelectorAll('.race-chart .event.selected')) ring.classList.remove('selected');
  for (const chart of document.querySelectorAll('.race-chart')) chart._selected = null;
}

/** Show `content` = {title, when, removed, picture, text, certificate: {label, open} | {none}}.
 * The pane is not modal: the page stays usable beside it, and a second call
 * replaces its content in place. */
export function openPane(content) {
  ensure();
  const close = el('button', 'pane-close', '×'); close.type = 'button'; close.setAttribute('aria-label', 'Close shortcut details'); close.onclick = closePane;
  const head = el('header', 'pane-head');
  head.append(el('h2', null, content.title), close);
  const facts = el('p', 'pane-facts');
  facts.append(...[content.when, content.removed].filter(Boolean).flatMap((x, i) => i ? [' · ', x] : [x]));
  const body = el('div', 'pane-body');
  if (content.picture) { const fig = el('figure', 'pane-picture'); fig.append(content.picture); if (content.caption) fig.append(el('figcaption', null, content.caption)); body.append(fig); }
  if (content.equation) { const eq = el('div', 'pane-eq'); eq.innerHTML = content.equation; body.prepend(eq); }
  for (const t of [].concat(content.text ?? [])) body.append(el('p', null, t));
  for (const node of [].concat(content.after ?? [])) body.append(node);
  const cert = el('p', 'pane-cert');
  if (content.certificate?.open) {
    const a = el('a', null, content.certificate.label); a.href = '#'; a.onclick = e => { e.preventDefault(); content.certificate.open(); };
    cert.append('Certificate: ', a);
  } else cert.textContent = content.certificate?.none ?? '';
  // Updating the same shortcut keeps the reader's scroll position.
  const same = pane.dataset.title === content.title, keep = pane.scrollTop;
  pane.replaceChildren(head, facts, body, cert);
  pane.dataset.title = content.title;
  pane.scrollTop = same ? keep : 0;
  if (pane.hidden) {
    pane.hidden = false; document.body.classList.add('pane-open');
    requestAnimationFrame(() => pane.classList.add('open'));
  }
}

/** A symmetry written as a coordinate map on the wrap-around grid, fitted from its
 * images: (h, i, j) is half h, row i, column j. Returns null when no map of the
 * form (h, i, j) ↦ (h′, ±i + a, ±j + b), possibly exchanging i and j, fits every qubit. */
export function mapEquation(model, images) {
  const lay = layoutOf(model);
  if (!lay.torus) return null;
  const R = lay.rows, C = lay.cols, mod = (v, m) => ((v % m) + m) % m;
  const p0 = lay.place(0), q0 = lay.place(images[0]), flip = q0.block !== p0.block;
  for (const swap of R === C ? [false, true] : [false]) for (const si of [1, -1]) for (const sj of [1, -1]) {
    // Fit offsets from qubit 0, then test every qubit.
    const [ii, jj] = swap ? [p0.c, p0.r] : [p0.r, p0.c];
    const a = mod(q0.r - si * ii, R), b = mod(q0.c - sj * jj, C);
    let ok = true;
    for (let k = 0; k < lay.n && ok; k++) {
      const p = lay.place(k), q = lay.place(images[k]), [x, y] = swap ? [p.c, p.r] : [p.r, p.c];
      ok = (q.block !== p.block) === flip && q.r === mod(si * x + a, R) && q.c === mod(sj * y + b, C);
    }
    if (!ok) continue;
    const term = (s, v, off, m) => `${s < 0 ? '−' : ''}${v}${off ? ` + ${off}` : ''}`;
    const [vi, vj] = swap ? ['j', 'i'] : ['i', 'j'];
    const row = term(si, vi, a, R), col = term(sj, vj, b, C);
    return `(h, i, j) ↦ (${flip ? '1 − h' : 'h'}, ${row}, ${col})<span class="eq-note">rows mod ${R}, columns mod ${C}</span>`;
  }
  return null;
}
