// Performance engineering in Ergodis: the charts and diagrams. Every number below is copied
// from the tracked source named beside it; charts are redrawn at the width of
// their container so labels stay legible on narrow screens.

const NS = 'http://www.w3.org/2000/svg';
const esc = s => String(s).replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const fmt = (v, d = 0) => v.toLocaleString('en-US', {minimumFractionDigits: d, maximumFractionDigits: d});
const svg = (w, h, body, label = '') => `<svg xmlns="${NS}" viewBox="0 0 ${w} ${h}" width="${w}" height="${h}"${label ? ` aria-label="${esc(label)}"` : ' aria-hidden="true"'}>${body}</svg>`;
const text = (x, y, s, cls = 'lbl', anchor = 'start') => `<text class="${cls}" x="${x}" y="${y}" text-anchor="${anchor}">${esc(s)}</text>`;
const rect = (x, y, w, h, cls, tip = '', r = 3) => `<rect class="${cls}" x="${x}" y="${y}" width="${Math.max(w, 2)}" height="${h}" rx="${r}">${tip ? `<title>${esc(tip)}</title>` : ''}</rect>`;
const circle = (x, y, r, cls, tip = '') => `<circle class="${cls}" cx="${x}" cy="${y}" r="${r}">${tip ? `<title>${esc(tip)}</title>` : ''}</circle>`;

/* Horizontal bars. Each row has a label and one or more bars; on wide
   containers the label sits left of the bars, on narrow ones above them. */
function hbars(w, {rows, max, unit = '', digits = 0, valueText}) {
  const wide = w >= 560, labelW = wide ? 210 : 0, valueW = 92;
  const barH = 14, gap = 4;
  let y = 4, body = '';
  const x0 = labelW, span = w - labelW - valueW;
  for (const row of rows) {
    if (row.head) { y += 6; body += text(0, y + 11, row.head, 'head'); y += 18; continue; }
    if (!wide) { body += text(0, y + 11, row.label); y += 16; }
    const top = y;
    for (const bar of row.bars) {
      const bw = (bar.v / max) * span;
      const shown = valueText ? valueText(bar) : `${fmt(bar.v, digits)}${unit}`;
      body += `<g class="row">${rect(x0, y, bw, barH, bar.cls, `${row.label}: ${bar.tip ?? shown}`)}</g>`;
      body += text(x0 + Math.max(bw, 2) + 6, y + barH - 3, shown, 'val');
      y += barH + gap;
    }
    if (wide) body += text(0, top + (y - top - gap) / 2 + 4, row.label);
    y += 8;
  }
  return svg(w, y, body);
}

/* A linear or log axis mapping a value to x within [x0, x1]. */
function scale(lo, hi, x0, x1, log = false) {
  const f = log ? Math.log10 : v => v;
  return v => x0 + ((f(v) - f(lo)) / (f(hi) - f(lo))) * (x1 - x0);
}
function grid(ticks, x, top, bottom, label = t => t) {
  return `<g class="grid">${ticks.map(t => `<line x1="${x(t)}" x2="${x(t)}" y1="${top}" y2="${bottom}"/>${text(x(t), bottom + 13, label(t), '', 'middle')}`).join('')}</g>`;
}

/* Dot rows on one shared axis, with an optional reference line. */
function dots(w, {rows, lo, hi, ticks, tick, ref, log = false}) {
  const wide = w >= 560, labelW = wide ? 230 : 0;
  const pad = 14, rowH = wide ? 26 : 44;
  const x = scale(lo, hi, labelW + pad, w - pad, log);
  const top = 6, bottom = top + rows.length * rowH;
  let body = grid(ticks, x, top, bottom, tick);
  if (ref != null) body += `<line class="ref" x1="${x(ref)}" x2="${x(ref)}" y1="${top}" y2="${bottom}"/>`;
  rows.forEach((row, i) => {
    const y = top + i * rowH + (wide ? rowH / 2 : 30);
    body += text(wide ? 0 : 0, wide ? y + 4 : y - 15, row.label, row.labelCls ?? 'lbl');
    if (row.band) body += rect(Math.min(x(row.band[0]), x(row.band[1]) - 6), y - 7, Math.max(x(row.band[1]) - x(row.band[0]), 6), 14, 'bar-band', `${row.label}: estimate ${row.bandText}`, 2);
    for (const p of row.points) body += circle(x(p.v), y, 5.5, p.cls ?? 'dot-after', `${row.label}${p.name ? `, ${p.name}` : ''}: ${p.text ?? p.v}`);
  });
  return svg(w, bottom + 22, body);
}

const CHARTS = {
  // Core BENCHMARKS.md, "Bounded performance evidence": instructions per
  // examined transition, 357 to 61 (perf stat diagnostic) and 62.5 to 51.5
  // (L1 data cache pass).
  levers: w => hbars(w, {max: 357, digits: 1, valueText: b => `${b.v} instructions`, rows: [
    {label: 'Representation changes', bars: [{v: 357, cls: 'bar-before', tip: 'before: about 357'}, {v: 61, cls: 'bar-after', tip: 'after: about 61'}]},
    {label: 'Layout pass', bars: [{v: 62.5, cls: 'bar-before', tip: 'before: about 62.5'}, {v: 51.5, cls: 'bar-after', tip: 'after: about 51.5'}]},
  ]}) + legend([['bar-before', 'before'], ['bar-after', 'after']]),

  // Core evidence/benchmarks.json: orbit_competitors medians (coordinate
  // 1,055.9 us, correlated 4,509.4 us, meet 26.1 us; work 16,645 / 1 / 486;
  // correlated peak_states 85,824), orbit_meet_preallocation (25,909 to
  // 21,445 ns), orbit_split_balance (25,561 to 11,540 ns; work 520 to 128).
  ladder: w => {
    const rows = [
      {label: 'Coordinate search', work: [16645], workText: '16,645 states', time: [1055.9], timeText: '1,056 µs'},
      {label: 'Theorem: correlated residues', work: [1], workText: '1 state', time: [4509.4], timeText: '4,509 µs', loss: true},
      {label: 'Algorithm: meet in the middle', work: [486], workText: '486 assignments', time: [26.1], timeText: '26.1 µs'},
      {label: 'Representation: reserve every table', work: [486, 486], workText: '486 assignments', time: [25.9, 21.4], timeText: '25.9 → 21.4 µs'},
      {label: 'Representation: split by exact cost (skewed input)', work: [520, 128], workText: '520 → 128', time: [25.6, 11.5], timeText: '25.6 → 11.5 µs'},
    ];
    const gap = 18, colW = (w - gap) / 2, barH = 12;
    const wx = scale(1, 100000, 0, colW - 4, true), tx = scale(10, 10000, colW + gap, w - 4, true);
    let body = text(0, 12, 'work per solve (log)', 'head') + text(colW + gap, 12, 'time per solve (log)', 'head');
    let y = 24;
    for (const r of rows) {
      body += text(0, y + 12, r.label, 'lbl');
      const by = y + 18;
      const bars = (vals, x, x0, cls, tip) => `<g>${vals.map((v, i) => rect(x0, by, x(v) - x0, barH, vals.length > 1 && i === 0 ? 'bar-before' : cls)).join('')}<title>${esc(tip)}</title></g>`;
      body += bars(r.work, wx, 0, 'bar-after', `${r.label}: ${r.workText}`) + text(0, by + barH + 13, r.workText, 'val');
      body += bars(r.time, tx, colW + gap, r.loss ? 'bar-loss' : 'bar-after', `${r.label}: ${r.timeText}`) + text(colW + gap, by + barH + 13, r.timeText, 'val');
      y += 58;
    }
    return svg(w, y, body) + legend([['bar-after', 'measured'], ['bar-before', 'before the tuning change'], ['bar-loss', 'slower than the starting point']]);
  },

  // Private measurement report on the three admission changes: estimates
  // 54,500 to 56,400, about 189,000 and about 92,000 instructions; measured
  // savings 82,819, 219,897 and 93,699 (A/B records at 7817627, de35905,
  // 49bbb9a, ASCII cohort, admission stage minus parse stage).
  fermi: w => dots(w, {lo: 0, hi: 240, ticks: [0, 50, 100, 150, 200], tick: t => `${t}k`, rows: [
    {label: 'Hash each name once', band: [54.5, 56.4], bandText: '54.5k to 56.4k', points: [{v: 82.8, text: 'measured 82.8k'}]},
    {label: 'Gate the built-in name walk', band: [188, 190], bandText: 'about 189k', points: [{v: 219.9, text: 'measured 219.9k'}]},
    {label: 'Scan the node pool once', band: [91, 93], bandText: 'about 92k', points: [{v: 93.7, text: 'measured 93.7k'}]},
  ]}) + legend([['bar-band', 'estimate written before the change'], ['dot-after', 'measured']]),

  // Core evidence/benchmarks.json, scheduler_workspace medians.
  workspace: w => hbars(w, {max: 1, valueText: b => b.text, rows: [
    {label: 'Large nonuniform profile', bars: [{v: 1, cls: 'bar-before', text: '205.0 µs'}, {v: 133.26 / 205.01, cls: 'bar-after', text: '133.3 µs (1.54× faster)'}]},
    {label: 'Balanced profile', bars: [{v: 1, cls: 'bar-before', text: '9.48 µs'}, {v: 7.72 / 9.48, cls: 'bar-after', text: '7.72 µs (1.23×)'}]},
    {label: 'Small-state profile', bars: [{v: 1, cls: 'bar-before', text: '12.20 µs'}, {v: 11.07 / 12.20, cls: 'bar-after', text: '11.07 µs (1.10×)'}]},
  ]}) + legend([['bar-before', 'allocating per solve'], ['bar-after', 'reused workspace']]),

  // Private measurement report on the inlined reference: about 15 caller-side,
  // a 24-instruction prologue and an 11-instruction epilogue; measured
  // 31.14 instructions removed per reference (A/B record at 93bb343).
  toll: w => {
    const wide = w >= 560, labelW = wide ? 210 : 0, valueW = 110, span = w - labelW - valueW, max = 52;
    const x = v => labelW + (v / max) * span;
    let y = 4, body = '';
    const row = (label, draw, value) => {
      if (!wide) { body += text(0, y + 11, label); y += 16; }
      else body += text(0, y + 12, label);
      body += draw(y); body += text(x(value.at) + 6, y + 12, value.text, 'val'); y += 30;
    };
    const parts = [[15, 'seg-1', 'caller set-up'], [24, 'seg-2', 'prologue'], [11, 'seg-3', 'epilogue']];
    row('Estimated toll of one call', yy => { let at = 0, s = ''; for (const [v, cls, name] of parts) { s += rect(x(at), yy, x(at + v) - x(at) - 2, 16, cls, `${name}: about ${v} instructions`, 2); at += v; } return s; }, {at: 50, text: 'about 50'});
    row('Removed by inlining, measured', yy => rect(x(0), yy, x(31.14) - x(0), 16, 'bar-after', 'measured: 31.1 instructions per reference'), {at: 31.14, text: '31.1'});
    return svg(w, y, body) + legend([['seg-1', 'caller set-up'], ['seg-2', 'prologue'], ['seg-3', 'epilogue'], ['bar-after', 'measured saving']]);
  },

  // Core BENCHMARKS.md "dense ceiling" paragraph: the old node held the
  // code, a 24-bit parent, an 8-bit depth and the option ID in 16 bytes;
  // the new node is (parent: u32, option: u32), 8 bytes.
  cacheline: w => {
    const bx = (w - 2) / 64, h = 30;
    const short = {'witness code': 'code', parent: 'parent', option: 'option', depth: ''};
    const node = (x0, fields) => {
      let at = x0, s = '';
      for (const [bytes, cls, name] of fields) {
        const segW = bytes * bx - 1;
        s += rect(at, 0, segW, h, cls, `${name}: ${bytes} byte${bytes > 1 ? 's' : ''}`, 1);
        const label = short[name];
        if (label && label.length * 6.2 + 6 < segW) s += text(at + segW / 2, h / 2 + 4, label, `in${cls === 'cell-code' || cls === 'cell-depth' ? '' : ' on-light'}`, 'middle');
        at += bytes * bx;
      }
      return s;
    };
    const before = [[8, 'cell-code', 'witness code'], [3, 'cell-parent', 'parent'], [1, 'cell-depth', 'depth'], [4, 'cell-option', 'option']];
    const after = [[4, 'cell-parent', 'parent'], [4, 'cell-option', 'option']];
    let a = '', b = '';
    for (let i = 0; i < 4; i++) a += `<g transform="translate(${1 + i * 16 * bx},0)">${node(0, before)}</g>`;
    for (let i = 0; i < 8; i++) b += `<g transform="translate(${1 + i * 8 * bx},0)">${node(0, after)}</g>`;
    const sep = n => Array.from({length: n + 1}, (_, i) => `<line x1="${1 + i * (64 / n) * bx}" x2="${1 + i * (64 / n) * bx}" y1="-3" y2="${h + 3}" class="axis"/>`).join('');
    return svg(w, 2 * h + 62,
      text(0, 13, 'before: four 16-byte nodes in one 64-byte line') + `<g transform="translate(0,20)">${a}${sep(4)}</g>` +
      text(0, h + 45, 'after: eight 8-byte nodes') + `<g transform="translate(0,${h + 52})">${b}${sep(8)}</g>`);
  },

  // Private repository, admission A/B records: per-change ratios of the
  // admission stage's own instructions 0.9525, 0.8676, 0.9350; end to end
  // 0.7727 (composed record at 49bbb9a); parse stage 1.000000; parse
  // baseline against itself 0.9999997.
  ab: w => dots(w, {lo: 0.75, hi: 1.01, ref: 1, ticks: [0.75, 0.8, 0.85, 0.9, 0.95, 1], tick: t => t.toFixed(2), rows: [
    {label: 'Hash each name once: 0.9525', points: [{v: 0.9525, text: '0.9525'}]},
    {label: 'Gate the built-in name walk: 0.8676', points: [{v: 0.8676, text: '0.8676'}]},
    {label: 'Scan the node pool once: 0.9350', points: [{v: 0.9350, text: '0.9350'}]},
    {label: 'Product of the three: 0.772675', points: [{v: 0.952507 * 0.867613 * 0.934981, cls: 'dot-before', text: '0.772675'}]},
    {label: 'Measured end to end: 0.772673', points: [{v: 0.772673, text: '0.772673'}]},
    {label: 'Parsing stage, untouched: 1.000000', points: [{v: 1.0, cls: 'dot-before', text: '1.000000'}]},
    {label: 'Baseline against itself: 0.9999997', points: [{v: 0.9999997, cls: 'dot-before', text: '0.9999997'}]},
  ]}),

  // Private keyword-lookup report: the keyword symbol held 9.69% of
  // the control's parse profile; ASCII parse instructions after the rewrite
  // 0.9980 [0.9957, 1.0004] of the control.
  skid: w => hbars(w, {max: 10.5, valueText: b => b.text, rows: [
    {label: 'Share of the parse profile', bars: [{v: 9.69, cls: 'bar-before', text: '9.69%'}]},
    {label: 'Parse instructions saved', bars: [{v: 0.2, cls: 'bar-after', text: '0.2% (−0.04 to 0.43)'}]},
  ]}),

  // Core BENCHMARKS.md, "Why the original L2 frontier loses": peak Pareto
  // states and ns per transition at 8 to 18 demands.
  frontier: w => {
    const pts = [[8, 6192, 5862], [10, 16761, 15500], [12, 28669, 30674], [14, 50277, 48424], [16, 76752, 69008], [18, 111079, 149494]];
    const L = 46, R = w - 12, T = 10, B = 190;
    const x = scale(4000, 150000, L, R, true), y = v => B - ((Math.log10(v) - Math.log10(4000)) / (Math.log10(200000) - Math.log10(4000))) * (B - T);
    let body = grid([5000, 10000, 20000, 50000, 100000], x, T, B, t => `${t / 1000}k`);
    for (const t of [5000, 10000, 20000, 50000, 100000]) body += `<g class="grid"><line x1="${L}" x2="${R}" y1="${y(t)}" y2="${y(t)}"/>${text(L - 6, y(t) + 4, `${t / 1000}k`, '', 'end')}</g>`;
    body += `<path class="link-line" d="${pts.map(([, s, n], i) => `${i ? 'L' : 'M'}${x(s)} ${y(n)}`).join(' ')}"/>`;
    for (const [d, s, n] of pts) body += circle(x(s), y(n), 5.5, 'dot-loss', `${d} demands: ${fmt(s)} frontier states, ${fmt(n)} ns per transition`) + text(x(s) + 8, y(n) + 14, `${d}`, 'muted');
    body += text(R, B + 30, 'peak frontier states (log)', 'muted', 'end') + `<text class="muted" transform="translate(11 ${(T + B) / 2}) rotate(-90)" text-anchor="middle">ns per transition (log)</text>`;
    return svg(w, B + 36, body);
  },

  // Core evidence/benchmarks.json speedups per profile (balanced,
  // large-nonuniform, small-state): scheduler_x86_v3_ab, scheduler_
  // architecture_ab, scheduler_instruction_locality_ab, scheduler_release_
  // profile_ab.
  targets: w => {
    const p = (vals, cls) => vals.map(([name, v]) => ({v, name, cls, text: `${v.toFixed(3)}×`}));
    return dots(w, {lo: 0.84, hi: 1.08, ref: 1, ticks: [0.85, 0.9, 0.95, 1, 1.05], tick: t => `${t.toFixed(2)}×`, rows: [
      {label: 'x86-64-v3 instead of generic (kept)', points: p([['balanced', 1.032], ['large nonuniform', 1.029], ['small-state', 1.055]])},
      {label: 'Host’s newest target', points: p([['balanced', 0.864], ['large nonuniform', 0.86], ['small-state', 0.889]], 'dot-loss')},
      {label: 'Kernel forced out of line (reverted)', points: p([['balanced', 1.018], ['large nonuniform', 0.999], ['small-state', 1.009]], 'dot-before')},
      {label: 'Link-time optimization settings off', points: p([['balanced', 0.991], ['large nonuniform', 0.982], ['small-state', 0.99]], 'dot-loss')},
    ]});
  },
};

function legend(items) {
  return `<p class="legend">${items.map(([cls, name]) => `<span><svg width="12" height="12" aria-hidden="true">${cls.startsWith('dot') ? circle(6, 6, 4.5, cls) : rect(0, 1, 12, 10, cls, '', 2)}</svg> ${esc(name)}</span>`).join('')}</p>`;
}

/* Static diagrams with fixed viewBoxes. */
function diagrams() {
  const frames = document.getElementById('frames');
  if (frames) {
    let s = '';
    for (let i = 0; i < 5; i++) s += rect(30, 140 - i * 24, 120, 20, i === 4 ? 'box hot' : 'box', '', 4) + text(90, 154 - i * 24, i === 4 ? 'current call' : 'call frame', 't sm', 'middle');
    s += `<path class="edge" d="M165 140 V30" marker-end="url(#arr)"/>` + text(172, 34, 'grows', 'muted') + text(172, 48, 'per node', 'muted');
    frames.innerHTML = s;
  }
  const array = document.getElementById('array');
  if (array) {
    let s = rect(250, 28, 120, 30, 'box hot', '', 6) + text(310, 47, 'current frame', 't sm', 'middle') + text(310, 74, 'held in registers', 'muted', 'middle');
    for (let i = 0; i < 6; i++) s += rect(250 + i * 20, 104, 18, 30, i < 3 ? 'box hot' : 'box', '', 2);
    s += text(250 + 2.5 * 20, 148, '↑ top', 'muted', 'middle') + text(310, 164, 'presized: parents only', 'muted', 'middle');
    array.innerHTML = s;
  }
  const lanes = document.getElementById('worker-lanes');
  if (lanes) {
    let s = '';
    [20, 80, 140].forEach((y, i) => {
      s += rect(6, y, 92, 34, 'box', '', 6) + text(52, y + 21, `worker ${i + 1}`, 't sm', 'middle');
      s += rect(108, y + 2, 70, 14, 'box', '', 2) + text(143, y + 13, 'inbox', 'muted', 'middle');
      s += rect(108, y + 19, 70, 14, 'box hot', '', 2) + text(143, y + 30, 'publication', 'muted', 'middle');
      s += `<path class="edge" d="M178 ${y + 26} C240 ${y + 26} 260 ${95 + (i - 1) * 8} 298 ${95 + (i - 1) * 8}" marker-end="url(#arr)"/>`;
      s += `<path class="edge" stroke-dasharray="4 3" d="M300 ${78 + i * 3} C250 ${y - 14} 200 ${y - 6} 180 ${y + 8}" marker-end="url(#arr)"/>`;
    });
    lanes.innerHTML = s;
  }
}

function draw() {
  for (const el of document.querySelectorAll('[data-chart]')) {
    const make = CHARTS[el.dataset.chart];
    const w = Math.floor(el.clientWidth);
    if (!make || w < 120 || el.dataset.width === String(w)) continue;
    el.dataset.width = String(w);
    el.innerHTML = make(w);
  }
}

diagrams();
draw();
let pending = 0;
new ResizeObserver(() => { cancelAnimationFrame(pending); pending = requestAnimationFrame(draw); }).observe(document.querySelector('main'));
