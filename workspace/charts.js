// Shared data loading, formatting and SVG charts for the design lab.
// Charts read colour from CSS custom properties, so every theme restyles them.

export const THEMES = [
  ['instrument', 'Instrument', 'Graphite and amber'],
  ['paper', 'Paper', 'Warm paper, ink and vermilion'],
  ['observatory', 'Observatory', 'Indigo night and sodium light'],
  ['slate', 'Slate', 'Cool slate and cobalt'],
];

export const PAPER_ACCENTS = [['prussian', 'Prussian blue'], ['umber', 'Umber'], ['plum', 'Plum'], ['ink', 'Ink only']];

/** Theme from ?theme=, else the system scheme: Paper when light, Instrument
    when dark. Paper's accent comes from ?accent=. */
export function applyTheme() {
  const params = new URLSearchParams(location.search);
  const fallback = matchMedia('(prefers-color-scheme: dark)').matches ? 'instrument' : 'paper';
  const theme = THEMES.some(([id]) => id === params.get('theme')) ? params.get('theme') : fallback;
  document.documentElement.dataset.theme = theme;
  const accent = params.get('accent');
  if (PAPER_ACCENTS.some(([id]) => id === accent)) document.documentElement.dataset.accent = accent;
  return theme;
}

export function themeSwitcher(current, onChange) {
  const group = el('div', {class: 'seg', role: 'radiogroup', 'aria-label': 'Theme'});
  for (const [id, label] of THEMES) {
    const button = el('button', {type: 'button', role: 'radio', 'aria-checked': String(id === current)}, label);
    button.addEventListener('click', () => {
      for (const b of group.children) b.setAttribute('aria-checked', String(b === button));
      document.documentElement.dataset.theme = id;
      const url = new URL(location.href); url.searchParams.set('theme', id); history.replaceState(null, '', url);
      onChange?.(id);
    });
    group.append(button);
  }
  return group;
}

export function el(tag, attributes = {}, ...children) {
  const node = document.createElementNS(tag === 'svg' || attributes.svg ? 'http://www.w3.org/2000/svg' : 'http://www.w3.org/1999/xhtml', tag);
  for (const [key, value] of Object.entries(attributes)) if (key !== 'svg' && value !== undefined) node.setAttribute(key, value);
  for (const child of children.flat()) if (child !== null && child !== undefined) node.append(child);
  return node;
}
const svg = (tag, attributes = {}, ...children) => el(tag, {...attributes, svg: true}, ...children);

export const fmt = {
  int: n => Number(n).toLocaleString('en-US'),
  pct: (n, digits = 1) => `${(n * 100).toFixed(digits)}%`,
  compact: n => Intl.NumberFormat('en-US', {notation: 'compact', maximumFractionDigits: 1}).format(n),
  short: hash => String(hash).slice(0, 8),
};

/** The live run when there is one, else the most recent run with a ledger. */
export async function loadRun() {
  const {runs} = await (await fetch('/ergodis/api/runs', {cache: 'no-store'})).json();
  const ordered = [...runs.filter(r => r.live), ...runs.filter(r => !r.live && r.ledger_bytes > 0).reverse()];
  for (const run of ordered) {
    const response = await fetch(`/campaign/${encodeURIComponent(run.id)}/payload`, {cache: 'no-store'});
    if (response.ok) return {run, runs, payload: await response.json()};
  }
  throw Error('No native run with campaign evidence was found.');
}

/** A named run and its campaign payload. */
export async function loadRunById(id) {
  const [runsResponse, payloadResponse] = await Promise.all([fetch('/ergodis/api/runs', {cache: 'no-store'}), fetch(`/campaign/${encodeURIComponent(id)}/payload`, {cache: 'no-store'})]);
  if (!payloadResponse.ok) throw Error(`This run has no campaign evidence (HTTP ${payloadResponse.status}).`);
  const {runs} = await runsResponse.json();
  return {run: runs.find(r => r.id === id) ?? {id, live: false}, runs, payload: await payloadResponse.json()};
}

/** Facts the screens show, derived once from the campaign payload. */
export function summarize({run, payload}) {
  const weighted = payload.batch.rows.reduce((sum, row) => sum + row.weight, 0);
  const outcomes = [...payload.outcomes].sort((a, b) => b.correct - a.correct);
  const best = outcomes[0];
  const operators = Object.entries(payload.operators).sort((a, b) => b[1] - a[1]);
  const discovery = payload.discovery.map(d => ({x: d.tested, y: d.classes, generation: d.generation}));
  const status = payload.responses?.status ?? {};
  const evolve = payload.responses?.['evolve-status']?.summary ?? {};
  return {
    id: run.id, live: run.live, problem: payload.manifest.problem, runId: payload.manifest.run_id,
    title: payload.demo?.workload ?? payload.manifest.problem, question: payload.demo?.question ?? '',
    authority: payload.demo?.authority ?? '', epoch: status.epoch, rowCount: payload.batch.rows.length,
    fieldCount: payload.batch.fields.length, tested: payload.lineageTotal, classes: payload.outcomeTotal,
    weighted, best, bestShare: best ? best.correct / weighted : 0, outcomes, operators, discovery,
    generations: Object.keys(payload.generations).length, reduction: payload.reduction,
    ledger: [...payload.ledger].reverse(), maxCandidates: payload.responses?.['evolve-start']?.max_candidates,
    perfect: evolve.perfect, fields: payload.batch.fields, rows: payload.batch.rows,
  };
}

let tooltip;
function tip() {
  tooltip ??= document.body.appendChild(el('div', {class: 'tip', role: 'status', hidden: ''}));
  return tooltip;
}
export function showTip(event, html) {
  const t = tip(); t.innerHTML = html; t.hidden = false;
  const pad = 14, w = t.offsetWidth, h = t.offsetHeight;
  t.style.left = `${Math.min(innerWidth - w - 8, event.clientX + pad)}px`;
  t.style.top = `${Math.max(8, event.clientY - h - pad)}px`;
}
export function hideTip() { if (tooltip) tooltip.hidden = true; }

function niceTicks(max, count = 4) {
  const raw = max / count, step = 10 ** Math.floor(Math.log10(raw)), unit = [1, 2, 2.5, 5, 10].map(m => m * step).find(s => s >= raw);
  return Array.from({length: Math.floor(max / unit) + 1}, (_, i) => i * unit);
}

/** Single-series step line with crosshair, tooltip, optional markers along
    the top (for example generation boundaries) and a direct end label. */
export function lineChart(points, {width = 640, height = 230, xLabel, yLabel, color = 'var(--d1)', markers = [], endLabel, area = false} = {}) {
  const m = {t: markers.length ? 26 : 12, r: endLabel ? 86 : 16, b: 30, l: 40}, w = width - m.l - m.r, h = height - m.t - m.b;
  const xMax = Math.max(...points.map(p => p.x)), yMax = Math.max(...points.map(p => p.y)) * 1.06;
  const x = v => m.l + (v / xMax) * w, y = v => m.t + h - (v / yMax) * h;
  let path = '';
  points.forEach((p, i) => { path += i ? `H${x(p.x).toFixed(1)}V${y(p.y).toFixed(1)}` : `M${x(p.x).toFixed(1)},${y(p.y).toFixed(1)}`; });
  const root = svg('svg', {viewBox: `0 0 ${width} ${height}`, width, height, class: 'chart', role: 'img', 'aria-label': `${yLabel} by ${xLabel}`});
  for (const t of niceTicks(yMax)) root.append(svg('line', {x1: m.l, x2: m.l + w, y1: y(t), y2: y(t), class: t ? 'grid' : 'axis'}), svg('text', {x: m.l - 8, y: y(t) + 4, class: 'tick', 'text-anchor': 'end'}, fmt.compact(t)));
  const xt = niceTicks(xMax, 4);
  xt.forEach((t, i) => root.append(svg('text', {x: x(t), y: m.t + h + 18, class: 'tick', 'text-anchor': i ? 'middle' : 'start'}, i === xt.length - 1 ? `${fmt.compact(t)} ${xLabel}` : fmt.compact(t))));
  let lastLabel = -Infinity;
  for (const mk of markers) { const keep = x(mk.x) - lastLabel >= 26; if (keep) lastLabel = x(mk.x); root.append(svg('line', {x1: x(mk.x), x2: x(mk.x), y1: m.t - 6, y2: m.t + h, class: 'marker'})); if (keep) root.append(svg('text', {x: x(mk.x), y: m.t - 10, class: 'marker-label', 'text-anchor': 'middle'}, mk.label)); }
  if (area) root.append(svg('path', {d: `${path}V${m.t + h}H${x(points[0].x)}Z`, fill: color, opacity: .08}));
  root.append(svg('path', {d: path, fill: 'none', stroke: color, 'stroke-width': 2, 'stroke-linejoin': 'round'}));
  const last = points.at(-1);
  root.append(svg('circle', {cx: x(last.x), cy: y(last.y), r: 4, fill: color, stroke: 'var(--bg)', 'stroke-width': 2}));
  if (endLabel) root.append(svg('text', {x: x(last.x) + 10, y: y(last.y) + 4, class: 'end-label'}, endLabel));
  const cross = svg('line', {y1: m.t, y2: m.t + h, class: 'cross', visibility: 'hidden'});
  const dot = svg('circle', {r: 4.5, fill: color, stroke: 'var(--bg)', 'stroke-width': 2, visibility: 'hidden'});
  const hit = svg('rect', {x: m.l, y: m.t, width: w, height: h, fill: 'transparent'});
  root.append(cross, dot, hit);
  hit.addEventListener('pointermove', event => {
    const box = root.getBoundingClientRect(), vx = ((event.clientX - box.left) / box.width * width - m.l) / w * xMax;
    let best = points[0]; for (const p of points) if (p.x <= vx) best = p;
    for (const [node, attrs] of [[cross, {x1: x(best.x), x2: x(best.x)}], [dot, {cx: x(best.x), cy: y(best.y)}]]) { for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v); node.setAttribute('visibility', 'visible'); }
    showTip(event, `<b>${fmt.int(best.y)}</b> ${yLabel}<br><span>after ${fmt.int(best.x)} ${xLabel}${best.generation !== undefined ? ` · generation ${best.generation}` : ''}</span>`);
  });
  hit.addEventListener('pointerleave', () => { cross.setAttribute('visibility', 'hidden'); dot.setAttribute('visibility', 'hidden'); hideTip(); });
  return root;
}

/** Ranked horizontal bars in one hue; labels in text tokens. */
export function barList(rows, {limit = 8, color = 'var(--d1)', unit = ''} = {}) {
  const shown = rows.slice(0, limit), rest = rows.slice(limit).reduce((s, r) => s + r[1], 0);
  if (rest) shown.push(['Other', rest]);
  const max = Math.max(...shown.map(r => r[1]));
  return el('ol', {class: 'bars'}, shown.map(([label, value]) => {
    const item = el('li', {}, el('span', {class: 'bar-label'}, label.replaceAll('-', ' ')), el('span', {class: 'bar-track'}, el('span', {class: 'bar-fill', style: `width:${(value / max * 100).toFixed(1)}%;background:${label === 'Other' ? 'var(--rule-2)' : color}`})), el('span', {class: 'bar-value num'}, fmt.int(value) + unit));
    item.addEventListener('pointermove', event => showTip(event, `<b>${label}</b><br><span>${fmt.int(value)} candidates</span>`));
    item.addEventListener('pointerleave', hideTip);
    return item;
  }));
}

/** Two-part proportion bar with direct labels. */
export function splitBar(parts) {
  const total = parts.reduce((s, p) => s + p.value, 0);
  const bar = el('div', {class: 'split'}, parts.map(p => {
    const seg = el('span', {style: `flex:${p.value} 0 0;background:${p.color}`});
    seg.addEventListener('pointermove', event => showTip(event, `<b>${p.label}</b><br><span>${fmt.int(p.value)} weighted roots · ${fmt.pct(p.value / total)}</span>`));
    seg.addEventListener('pointerleave', hideTip);
    return seg;
  }));
  const legend = el('div', {class: 'split-legend'}, parts.map(p => el('span', {}, el('i', {style: `background:${p.color}`}), `${p.label} `, el('b', {class: 'num'}, fmt.pct(p.value / total)))));
  return el('div', {}, bar, legend);
}

export function kpi(label, value, note) {
  return el('div', {class: 'kpi'}, el('span', {class: 'kpi-label'}, label), el('b', {class: 'kpi-value num'}, value), note ? el('span', {class: 'kpi-note'}, note) : null);
}

/** Leading classes. Weighted correct is near 100% for all of them, so the
    informative column is the weighted error, drawn against the worst shown. */
export function classTable(outcomes, weighted, limit = 7) {
  const shown = outcomes.slice(0, limit), worst = Math.max(1, ...shown.map(o => o.falsePositive + o.falseNegative));
  const rows = shown.map((o, i) => {
    const errors = o.falsePositive + o.falseNegative;
    return el('tr', {},
      el('td', {class: 'num muted'}, String(i + 1)),
      el('td', {}, el('code', {class: 'expr-inline'}, expression(o.plan))),
      el('td', {class: 'num right'}, fmt.int(o.members)),
      el('td', {class: 'num right'}, String(o.complexity)),
      el('td', {class: 'err'}, el('span', {class: 'inline-bar'}, el('span', {style: `width:${(errors / worst * 100).toFixed(1)}%`})), el('span', {class: 'num'}, errors ? fmt.int(errors) : 'exact')));
  });
  return el('table', {class: 'table'}, el('thead', {}, el('tr', {}, ['', 'Predicate', 'Candidates', 'Ops', 'Weighted error'].map((h, i) => el('th', {class: i === 2 || i === 3 ? 'right' : undefined}, h)))), el('tbody', {}, rows));
}

const OPS = {eq: '=', ne: '≠', lt: '<', le: '≤', gt: '>', ge: '≥', and: '∧', or: '∨', add: '+', sub: '−', mul: '×'};
/** Render a stack program (field, const, binary and unary ops) as infix text. */
export function expression(plan) {
  const stack = [];
  for (const step of plan?.program ?? []) {
    if (step.op === 'field') stack.push(step.name.replaceAll('_', ' '));
    else if (step.op === 'const') stack.push(String(step.value));
    else if (step.op === 'bool') stack.push(String(step.value));
    else if (step.op === 'not') stack.push(`¬(${stack.pop()})`);
    else if (OPS[step.op] && stack.length >= 2) { const b = stack.pop(), a = stack.pop(); stack.push(`(${a} ${OPS[step.op]} ${b})`); }
    else stack.push(step.op);
  }
  return stack.length === 1 ? stack[0].replace(/^\((.*)\)$/, '$1') : (plan?.name ?? '');
}

export function ledgerList(ledger, limit = 6) {
  return el('ol', {class: 'ledger'}, ledger.slice(0, limit).map(e => el('li', {},
    el('span', {class: 'num muted'}, `#${e.seq}`), el('span', {class: 'ledger-kind'}, e.kind), el('span', {class: 'ledger-text'}, e.synopsis), e.plan ? el('span', {class: 'mono muted'}, e.plan) : null)));
}

/** The workspace has no logo mark; kept as a no-op for the design lab. */
export function mark() { return document.createTextNode(''); }

export function tag(kind, text) { return el('span', {class: `tag tag-${kind}`}, text); }

/** Render a chart at its container's width, re-rendering on resize, so text
    stays at its designed size instead of scaling with the drawing. */
export function responsive(render, minWidth = 300) {
  const box = el('div', {class: 'responsive'});
  let last = 0;
  new ResizeObserver(([entry]) => {
    const width = Math.max(minWidth, Math.floor(entry.contentRect.width));
    if (Math.abs(width - last) < 4) return;
    last = width; box.replaceChildren(render(width));
  }).observe(box);
  return box;
}

/** Cells on the two fields a predicate compares: x against y on log scales,
    coloured by the label the campaign must recover, with the line y = x. */
export function fieldScatter(rows, fields, [a, b], {width = 560, height = 300} = {}) {
  const ia = fields.indexOf(a), ib = fields.indexOf(b);
  const points = rows.map(r => ({x: r.values[ia], y: r.values[ib], excluded: Boolean(r.expected), weight: r.weight, id: r.id}));
  const m = {t: 12, r: 16, b: 38, l: 56}, w = width - m.l - m.r, h = height - m.t - m.b;
  // Logarithmic axes spanning the data: from just below the smallest positive
  // value to the largest; zero values sit on the baseline.
  const values = points.flatMap(p => [p.x, p.y]), positive = values.filter(v => v > 0);
  const max = Math.max(...values, 1), min = Math.max(1, Math.min(...positive, max) / 1.6);
  const scale = v => v <= min ? 0 : Math.log10(v / min) / Math.log10(max * 1.1 / min);
  const x = v => m.l + scale(v) * w, y = v => m.t + h - scale(v) * h;
  const root = svg('svg', {viewBox: `0 0 ${width} ${height}`, width, height, class: 'chart', role: 'img', 'aria-label': `${a} against ${b}`});
  const ticks = [10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000, 50000, 100000].filter(t => t > min && t <= max * 1.1);
  for (const t of ticks) root.append(svg('line', {x1: m.l, x2: m.l + w, y1: y(t), y2: y(t), class: t ? 'grid' : 'axis'}), svg('text', {x: m.l - 8, y: y(t) + 4, class: 'tick', 'text-anchor': 'end'}, fmt.compact(t)), svg('text', {x: x(t), y: m.t + h + 16, class: 'tick', 'text-anchor': 'middle'}, fmt.compact(t)));
  root.append(svg('line', {x1: x(min), y1: y(min), x2: x(max * 1.1), y2: y(max * 1.1), class: 'diagonal'}));
  root.append(svg('line', {x1: m.l, x2: m.l + w, y1: m.t + h, y2: m.t + h, class: 'axis'}));
  root.append(svg('text', {x: m.l + w, y: height - 4, class: 'axis-label', 'text-anchor': 'end'}, a.replaceAll('_', ' ')));
  root.append(svg('text', {x: m.l - 46, y: m.t + 4, class: 'axis-label'}, b.replaceAll('_', ' ')));
  for (const p of [...points].sort((p, q) => Number(p.excluded) - Number(q.excluded))) {
    const dot = svg('circle', {cx: x(p.x), cy: y(p.y), r: p.excluded ? 4.5 : 3.5, fill: p.excluded ? 'var(--accent)' : 'var(--rule-2)', stroke: 'var(--bg)', 'stroke-width': 1.5});
    dot.addEventListener('pointermove', event => showTip(event, `<b>${p.excluded ? 'Excluded' : 'Survivor'}</b> · cell ${p.id}<br><span>${a.replaceAll('_', ' ')} ${fmt.int(p.x)} · ${b.replaceAll('_', ' ')} ${fmt.int(p.y)} · weight ${fmt.int(p.weight)}</span>`));
    dot.addEventListener('pointerleave', hideTip);
    root.append(dot);
  }
  return root;
}

/** Field names a predicate program reads, in order of first use. */
export function planFields(plan) {
  return [...new Set((plan?.program ?? []).filter(step => step.op === 'field').map(step => step.name))];
}
