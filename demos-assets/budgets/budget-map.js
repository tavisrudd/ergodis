// One budget map for every two-resource surface on the Demos pages: a grid of
// budgets shaded by how good each answer is, labelled axis
// ticks, optional level lines with labels, optional numbers in large cells,
// and a selection that follows the pointer, a tap or the arrow keys.
//
// Cells are addressed (c, r): c counts columns left to right, r counts rows
// bottom to top. The caller supplies what each cell shows; the map knows
// nothing about repairs or rollouts.

const escape = text => String(text ?? '').replace(/[&<>"]/g, ch => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[ch]);
const pct = value => `${(100 * value).toFixed(3)}%`;

/**
 * Draw a budget map into `el` and return a handle with `select(c, r)`.
 *
 * Options:
 * - columns, rows: grid size.
 * - shade(c, r): 0..1, the share of accent colour; 1 is the best answer.
 * - text(c, r): optional string drawn in the cell (only for small grids).
 * - gap(c, r): optional; a true value draws a dashed outline (an answer
 *   given as a range rather than one exact value).
 * - levels: optional [{label, inside(c, r)}]; each draws the boundary of the
 *   cells where `inside` holds, with its label.
 * - xTicks, yTicks: [{at, label}] with `at` a column or row index.
 * - xTitle, yTitle, legend: {low, high} labels for the shade ramp.
 * - describe(c, r): accessible name of a cell.
 * - onSelect(c, r): called when the selection changes.
 * - pin: when true, pointer movement previews and a click pins; when false
 *   only clicks select.
 */
export function drawBudgetMap(el, options) {
  const {columns, rows, shade, text, gap, levels = [], xTicks = [], yTicks = [], xTitle, yTitle, legend, describe, onSelect, pin = false} = options;
  const y = r => rows - 1 - r;
  let cells = '', marks = '', labels = '';
  for (let r = 0; r < rows; r++) for (let c = 0; c < columns; c++) {
    const s = Math.max(0, Math.min(1, shade(c, r)));
    cells += `<rect x="${c}" y="${y(r)}" width="1.02" height="1.02" style="fill:color-mix(in oklab, var(--c-accent) ${Math.round(6 + 88 * s)}%, var(--c-surface-2))"/>`;
    if (gap?.(c, r)) marks += `<rect class="bmap-gap" x="${c + .1}" y="${y(r) + .1}" width=".8" height=".8"/>`;
    const t = text?.(c, r);
    if (t != null) labels += `<span class="bmap-cell-text"${s > .55 ? ' data-dark' : ''} style="left:${pct((c + .5) / columns)};top:${pct((y(r) + .5) / rows)}">${escape(t)}</span>`;
  }
  // Level lines: the edges between a cell inside the level and one outside.
  let lines = '';
  for (const level of levels) {
    let d = '';
    const inside = (c, r) => c >= 0 && r >= 0 && c < columns && r < rows && level.inside(c, r);
    for (let r = 0; r < rows; r++) for (let c = 0; c < columns; c++) {
      if (!inside(c, r)) continue;
      if (c > 0 && !inside(c - 1, r)) d += `M${c} ${y(r)}v1`;
      if (r > 0 && !inside(c, r - 1)) d += `M${c} ${y(r) + 1}h1`;
    }
    if (!d) continue;
    lines += `<path class="bmap-level" d="${d}"/>`;
    // Label the line where it crosses the diagonal from the origin.
    let at = null;
    for (let t = 0; t <= 1 && !at; t += 1 / (2 * Math.max(columns, rows))) {
      const c = Math.min(columns - 1, Math.floor(t * columns)), r = Math.min(rows - 1, Math.floor(t * rows));
      if (inside(c, r)) at = [c, r];
    }
    if (at) labels += `<span class="bmap-level-label" style="left:${pct((at[0] + .5) / columns)};top:${pct((y(at[1]) + .5) / rows)}">${escape(level.label)}</span>`;
  }
  const tick = (list, axis, size) => list.map(({at, label}) => `<span style="${axis === 'x' ? 'left' : 'bottom'}:${pct((at + .5) / size)}">${escape(label)}</span>`).join('');
  el.classList.add('bmap');
  el.innerHTML = `
    <div class="bmap-y-title">${escape(yTitle)}</div>
    <div class="bmap-y-ticks" aria-hidden="true">${tick(yTicks, 'y', rows)}</div>
    <div class="bmap-plot" tabindex="0" role="application" aria-roledescription="budget map" style="aspect-ratio:${columns}/${rows}">
      <svg viewBox="0 0 ${columns} ${rows}" preserveAspectRatio="none" aria-hidden="true">${cells}${lines}${marks}<rect class="bmap-mark" width="1" height="1" visibility="hidden"/></svg>
      ${labels}
    </div>
    <div></div><div></div>
    <div class="bmap-x-ticks" aria-hidden="true">${tick(xTicks, 'x', columns)}</div>
    <div></div><div></div>
    <div class="bmap-x-title">${escape(xTitle)}</div>
    ${legend ? `<div></div><div></div><div class="bmap-legend"><span>${escape(legend.low)}</span><i aria-hidden="true"></i><span>${escape(legend.high)}</span></div>` : ''}`;
  const plot = el.querySelector('.bmap-plot'), mark = el.querySelector('.bmap-mark');
  let current = [0, 0], pinned = false;
  function select(c, r, announce = true) {
    c = Math.max(0, Math.min(columns - 1, c)); r = Math.max(0, Math.min(rows - 1, r));
    current = [c, r];
    mark.setAttribute('x', c); mark.setAttribute('y', y(r)); mark.setAttribute('visibility', 'visible');
    plot.setAttribute('aria-label', describe ? describe(c, r) : `column ${c + 1}, row ${r + 1}`);
    if (announce) onSelect?.(c, r);
  }
  const cellAt = event => {
    const box = plot.getBoundingClientRect();
    const c = Math.floor((event.clientX - box.left) / box.width * columns), rTop = Math.floor((event.clientY - box.top) / box.height * rows);
    return c >= 0 && c < columns && rTop >= 0 && rTop < rows ? [c, rows - 1 - rTop] : null;
  };
  plot.addEventListener('pointermove', event => {
    if (!pin || pinned || event.pointerType === 'touch') return;
    const at = cellAt(event);
    if (at && (at[0] !== current[0] || at[1] !== current[1])) select(...at);
  });
  plot.addEventListener('click', event => {
    const at = cellAt(event);
    if (!at) return;
    if (pin) pinned = !(pinned && at[0] === current[0] && at[1] === current[1]);
    select(...at);
  });
  plot.addEventListener('keydown', event => {
    const step = {ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1]}[event.key];
    if (!step) return;
    event.preventDefault();
    pinned = true;
    select(current[0] + step[0], current[1] + step[1]);
  });
  return {select, get current() { return current.slice(); }};
}
