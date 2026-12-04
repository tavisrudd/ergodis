import { bindChartTooltips } from './chart-tooltip.js';
// A log–log line chart for scaling results: one y axis in milliseconds, one
// x axis in input facts, thin lines with markers, a legend, direct labels at
// each series' last point, a crosshair tooltip and a table view. Series
// colours are theme tokens assigned in a fixed order; a dashed series is the
// multi-threaded variant of the solid series of the same hue, a dotted one
// (`dash: 'dot'`) a secondary measure of it, and a dash-dot one
// (`dash: 'dashdot'`) a variant run of it.

const compact = value => value < 10 ? String(Number(value.toFixed(1))) : Math.round(value).toLocaleString('en-US');
const ms = value => value < 1 ? `${compact(value * 1000)} µs` : value < 1000 ? `${compact(value)} ms` : `${compact(value / 1000)} s`;
export const formatMs = ms;
export const formatRatio = value => {
  const rounded = Math.round(value * 10) / 10;
  return `${rounded >= 10 ? Math.round(value).toLocaleString('en-US') : rounded.toFixed(1).replace(/\.0$/, '')}×`;
};
export const ergodisFirst = series => [...series].sort((a, b) => Number(/^(?:ergodis)/i.test(b.label || b.name || b.id || b.key)) - Number(/^(?:ergodis)/i.test(a.label || a.name || a.id || a.key)));

const trim = (v, digits) => String(Number(v.toFixed(digits)));
export const formatCount = n => n >= 1e6 ? `${trim(n / 1e6, n >= 1e7 ? 0 : 1)}M` : n >= 1e3 ? `${trim(n / 1e3, n >= 1e4 ? 0 : 1)}k` : String(n);

const powers = (low, high) => {
  const out = [];
  for (let e = Math.floor(Math.log10(low)); e <= Math.ceil(Math.log10(high)); e++) out.push(10 ** e);
  return out;
};
const swatchClass = s => s.dash === 'dot' ? ' dotted' : s.dash === 'dashdot' ? ' dashdot' : s.dash ? ' dashed' : '';
// A series is drawn in its categorical slot, or with `muted: true` in the
// muted text grey, for a reference that should recede behind the others.
const colour = s => s.muted ? 'var(--c-muted)' : `var(--c-s${s.slot})`;
const DASHES = { dot: '2 4', dashdot: '8 3 2 3' };
const yTick = v => v >= 1000 ? `${v / 1000} s` : `${v} ms`;

/**
 * Draw `rows` into `root`. Each row has `x` (input facts) and, per series
 * key, a value in milliseconds, `undefined` when not measured, or a string
 * status (such as `timeout`) drawn as an open marker on the top edge.
 * `series` is `[{ key, label, slot, dash }]`; `tooltip(row)` returns extra
 * HTML lines for a row. Optional: `yFormat(v)` labels the y ticks and
 * `valueFormat(v, row, s)` the tooltip values (both milliseconds by default),
 * `yLabel` names the y axis at its top, `baseline` draws a stronger
 * horizontal rule at that y value with `baselineLabel` beside it, and
 * `directLabels` forces end-of-line labels on or off (on for at most four
 * series by default). `ticks` replaces the powers of ten on the y axis; the
 * axis then spans exactly those ticks.
 */
export function drawChart(root, { rows, series, label, tooltip = () => '', yFormat = yTick, valueFormat = v => typeof v === 'number' ? ms(v) : String(v), yLabel = '', baseline = null, baselineLabel = '', directLabels = series.length <= 4, ticks = null }) {
  // Drawn at the container's width up to 640 units, so text keeps its size on a phone.
  const W = Math.max(320, Math.min(640, root.clientWidth || 640)), narrow = W < 500;
  const H = narrow ? 260 : 320, L = 52, R = narrow ? 64 : 118, T = yLabel ? 38 : 14, B = 34;
  const values = rows.flatMap(row => series.map(s => row[s.key]).filter(v => typeof v === 'number' && v > 0));
  if (!rows.length || !values.length) { root.innerHTML = ''; return; }
  const xs = rows.map(row => row.x);
  const yTicks = ticks ?? powers(Math.max(baseline === null ? 0.1 : 1e-3, Math.min(...values, baseline ?? Infinity)), Math.max(...values));
  // The x axis spans the data, padded a little; ticks at the powers of ten inside it.
  const pad = Math.max(0.04, 0.04 * Math.log10(Math.max(...xs) / Math.min(...xs)));
  const [x0, x1] = [Math.log10(Math.min(...xs)) - pad, Math.log10(Math.max(...xs)) + pad], [y0, y1] = [Math.log10(yTicks[0]), Math.log10(yTicks.at(-1))];
  const xTicks = xs.length === 1 ? xs : powers(10 ** x0, 10 ** x1).filter(v => Math.log10(v) >= x0 && Math.log10(v) <= x1);
  const x = v => L + (Math.log10(v) - x0) / (x1 - x0 || 1) * (W - L - R);
  const y = v => T + (1 - (Math.log10(Math.max(v, yTicks[0])) - y0) / (y1 - y0 || 1)) * (H - T - B);
  const points = s => rows.filter(row => typeof row[s.key] === 'number');
  // Direct labels at the last point, nudged apart so they do not overlap;
  // past four series, unless asked for, the legend alone names them.
  // A series that ends on a status marker leaves its name to the legend.
  const endsInStatus = s => rows.some(row => typeof row[s.key] === 'string' && row.x > (points(s).at(-1)?.x ?? -Infinity));
  const ends = !directLabels ? [] : series.filter(s => !endsInStatus(s)).map(s => { const last = points(s).at(-1); return last && { s, at: y(last[s.key]), x: x(last.x) }; }).filter(Boolean).sort((a, b) => a.at - b.at);
  for (let i = 1; i < ends.length; i++) if (ends[i].at - ends[i - 1].at < 13) ends[i].at = ends[i - 1].at + 13;
  // Status labels on the top edge sit above their markers; one that would
  // touch the label before it moves below its marker instead.
  const below = new Set();
  let lastRight = -Infinity;
  for (const { x: at, key, text } of series.flatMap(s => rows.filter(row => typeof row[s.key] === 'string').map(row => ({ x: x(row.x), key: `${s.key} ${row.x}`, text: row[s.key] }))).sort((a, b) => a.x - b.x)) {
    const half = text.length * 3.2;
    if (at - half < lastRight + 4) below.add(key); else lastRight = at + half;
  }
  // Muted reference series are painted first, beneath the others.
  const drawOrder = [...series.filter(s => s.muted), ...series.filter(s => !s.muted)];
  root.innerHTML = `<div class="legend">${ergodisFirst(series).map(s => `<span${s.muted ? ' class="reference"' : ''}><span class="swatch${swatchClass(s)}" style="--s:${colour(s)}"></span>${s.label}</span>`).join('')}</div>
  <div class="chart"><svg viewBox="0 0 ${W} ${H}" role="img" aria-label="${label}">
    <g class="grid">${yTicks.map(v => `<line x1="${L}" x2="${W - R}" y1="${y(v)}" y2="${y(v)}"/>`).join('')}${xTicks.map(v => `<line y1="${T}" y2="${H - B}" x1="${x(v)}" x2="${x(v)}"/>`).join('')}</g>
    ${baseline === null ? '' : `<line class="baseline" x1="${L}" x2="${W - R}" y1="${y(baseline)}" y2="${y(baseline)}"/>${baselineLabel ? `<text class="baseline-label" x="${L + 6}" y="${y(baseline) - 6}">${baselineLabel}</text>` : ''}`}
    <g class="axis">${yTicks.map(v => `<text x="${L - 8}" y="${y(v) + 4}" text-anchor="end">${yFormat(v)}</text>`).join('')}${yLabel ? `<text x="${L - 8}" y="${T - 26}" text-anchor="start" class="y-label">${yLabel}</text>` : ''}
      ${xTicks.map(v => `<text x="${x(v)}" y="${H - 12}" text-anchor="middle">${formatCount(v)}</text>`).join('')}
      <text x="${W - R}" y="${H - 1}" text-anchor="end">input facts, log scale</text></g>
    ${drawOrder.map(s => { const p = points(s); return p.length > 1 ? `<path class="line${s.muted ? ' muted' : ''}" style="--s:${colour(s)}"${s.dash ? ` stroke-dasharray="${DASHES[s.dash] ?? '6 4'}"` : ''} d="${p.map((row, i) => `${i ? 'L' : 'M'}${x(row.x).toFixed(1)},${y(row[s.key]).toFixed(1)}`).join('')}"/>` : ''; }).join('')}
    ${drawOrder.map(s => rows.map(row => typeof row[s.key] === 'number'
      ? `<circle class="dot" style="--s:${colour(s)}" r="4.5" cx="${x(row.x).toFixed(1)}" cy="${y(row[s.key]).toFixed(1)}"/>`
      : typeof row[s.key] === 'string' ? `<g class="status-mark" style="--s:${colour(s)}"><circle r="4.5" cx="${x(row.x).toFixed(1)}" cy="${T}"/><text x="${x(row.x).toFixed(1)}" y="${below.has(`${s.key} ${row.x}`) ? T + 17 : T - 7}" text-anchor="middle">${row[s.key]}</text></g>` : '').join('')).join('')}
    ${ends.map(({ s, at, x: ex }) => `<text class="direct${s.muted ? ' muted' : ''}" x="${ex + 10}" y="${at + 4}">${s.short ?? s.label}</text>`).join('')}
    <line class="crosshair" y1="${T}" y2="${H - B}" visibility="hidden"/>
    <rect class="hit" x="${L}" y="${T}" width="${W - L - R}" height="${H - T - B}" fill="transparent"/>
    ${drawOrder.map(s => rows.map((row, index) => typeof row[s.key] === 'number' || typeof row[s.key] === 'string' ? `<circle class="chart-hit" data-row="${index}" cx="${x(row.x).toFixed(1)}" cy="${(typeof row[s.key] === 'number' ? y(row[s.key]) : T).toFixed(1)}" r="14" fill="transparent" tabindex="0" role="img" aria-label="${row.x.toLocaleString('en-US')} input facts; ${s.label}: ${valueFormat(row[s.key], row, s)}"/>` : '').join('')).join('')}
  </svg><div class="tooltip chart-point-tooltip" role="tooltip" hidden></div></div>`;
  const svg = root.querySelector('svg'), hair = svg.querySelector('.crosshair'), tip = root.querySelector('.tooltip');
  bindChartTooltips(root, {
    tooltipFor: () => tip,
    chooseTarget: event => {
      if (!event.target.closest?.('.hit')) return null;
      const box = svg.getBoundingClientRect(), px = (event.clientX - box.left) * W / box.width;
      const row = rows.reduce((a, b) => Math.abs(x(b.x) - px) < Math.abs(x(a.x) - px) ? b : a);
      return svg.querySelector(`.chart-hit[data-row="${rows.indexOf(row)}"]`);
    },
    render: (element, target) => {
      const row = rows[Number(target.dataset.row)];
      element.innerHTML = `<strong>${row.x.toLocaleString('en-US')} input facts</strong>${ergodisFirst(series).filter(s => row[s.key] !== undefined).map(s => `<div class="chart-tooltip-row"><span><span class="swatch${swatchClass(s)}" style="--s:${colour(s)}"></span>${s.label}</span><b>${valueFormat(row[s.key], row, s)}</b></div>`).join('')}${tooltip(row)}`;
    },
    onShow: target => { const row = rows[Number(target.dataset.row)]; hair.setAttribute('x1', x(row.x)); hair.setAttribute('x2', x(row.x)); hair.setAttribute('visibility', 'visible'); },
    onHide: () => { hair.setAttribute('visibility', 'hidden'); },
  });
}

/**
 * The growth exponent of series `key` over the largest three measured rows,
 * fitted by least squares on a log–log scale: 1 means time grows in
 * proportion to the input. Small inputs are left out because fixed costs
 * dominate them.
 */
export function slope(rows, key) {
  const p = rows.filter(row => typeof row[key] === 'number' && row[key] > 0).slice(-3);
  if (p.length < 2) return null;
  const xs = p.map(row => Math.log(row.x)), ys = p.map(row => Math.log(row[key]));
  const mx = xs.reduce((a, b) => a + b) / xs.length, my = ys.reduce((a, b) => a + b) / ys.length;
  let num = 0, den = 0;
  xs.forEach((v, i) => { num += (v - mx) * (ys[i] - my); den += (v - mx) ** 2; });
  return num / den;
}
