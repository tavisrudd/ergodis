import { mountWalkthroughLinks } from './walkthrough-links.js';
import { formatMs, formatRatio, ergodisFirst } from './scaling-chart.js';
import { bindChartTooltips } from './chart-tooltip.js';

const escape = text => String(text).replace(/[&<>"']/g, character => `&#${character.charCodeAt(0)};`);
const measured = arm => arm.status === 'ok' && Number.isFinite(arm.ms) && arm.ms > 0;
const colour = arm => arm.id === 'ergodis' ? 'var(--c-s1)' : arm.id === 'ergodis-8' ? 'var(--c-s3)' : arm.id.startsWith('duckdb') ? 'var(--c-s3)' : arm.id.startsWith('c-proof') ? 'var(--c-s2)' : arm.id === 'cp-sat-8-hinted' ? 'var(--c-s3)' : arm.id.startsWith('cp-sat') ? (arm.id.includes('-8') ? 'var(--c-s5)' : 'var(--c-s3)') : arm.id.startsWith('z3') ? 'var(--c-s6)' : arm.id.startsWith('souffle') ? 'var(--c-s2)' : arm.id.startsWith('highs') ? 'var(--c-s2)' : arm.id.startsWith('cryptominisat') ? 'var(--c-s5)' : arm.id === 'max-flow' ? 'var(--c-s4)' : 'var(--c-text-2)';
const status = arm => arm.note || ({oom:'out of memory', bounded:'no optimum proved within limit', timeout:'process time limit', pending:'timing refresh pending', 'not-run':'not run after a smaller failure'}[arm.status] ?? arm.status);
const hollow = arm => arm.id.startsWith('z3') && /-8(?:-|$)/.test(arm.id);
const multiple = formatRatio;
function comparison(row, arm) {
  const ours = row.arms.find(candidate => candidate.id === 'ergodis');
  if (!measured(ours || {}) || !measured(arm) || arm.id === 'ergodis') return '';
  if (row.median_selection) return arm.ms >= ours.ms ? `Ergodis has the lower median; ${arm.label} / Ergodis = ${multiple(arm.ms / ours.ms)}` : `${arm.label} has the lower median; Ergodis / control = ${multiple(ours.ms / arm.ms)}`;
  if (arm.ms === ours.ms) return `${arm.label} and Ergodis are level`;
  return arm.ms > ours.ms ? `Ergodis ${multiple(arm.ms / ours.ms)} faster than ${arm.label}` : `${arm.label} ${multiple(ours.ms / arm.ms)} faster than Ergodis`;
}
function pointComparison(row, arm) {
  if (arm.id !== 'ergodis') return comparison(row, arm);
  const best = row.arms.filter(candidate => !candidate.id.startsWith('ergodis') && candidate.eligible !== false && measured(candidate)).sort((a, b) => a.ms - b.ms)[0];
  return best ? comparison(row, best) : '';
}
const proofPaid = (arm, group) => arm.id === 'ergodis' && !Number.isFinite(arm.checking_ms_separate) && /(?:proof|certificate) construction/.test(group.note);
const tooltip = (row, arm, group) => `${arm.label}: ${formatMs(arm.ms)} (${group.statistic.startsWith('Geometric') ? 'geometric mean' : 'median'}). ${pointComparison(row, arm)}. ${row.label}.${arm.interval ? ` ${/95%/.test(group.statistic) ? '95% interval' : 'Observed range'} ${arm.interval.map(formatMs).join('–')}.` : ''}${proofPaid(arm, group) ? ' Proof construction and checking included.' : Number.isFinite(arm.checking_ms_separate) ? ' Checking is separate from this time.' : ''}${arm.note ? ` ${arm.note}` : ''}`;
function renderTooltip(element, target) {
  const tip = target.dataset;
  element.innerHTML = `<strong class="tooltip-solver">${escape(tip.tipSolver)}</strong><div class="tooltip-value"><b>${escape(tip.tipTime)}</b><span>${escape(tip.tipStatistic)}</span></div>${tip.tipRatio ? `<p class="tooltip-ratio">${escape(tip.tipRatio)}</p>` : ''}<div class="tooltip-input">${escape(tip.tipInput)}</div>${tip.tipRange ? `<small>${escape(tip.tipRange)}</small>` : ''}${tip.tipProof === 'true' ? '<small>Proof construction and checking included</small>' : tip.tipCheckingSeparate === 'true' ? '<small>Independent checking timed separately</small>' : ''}${tip.tipNote ? `<small>${escape(tip.tipNote)}</small>` : ''}`;
}

const shortName = arm => arm.id === 'ergodis' ? 'Ergodis' : arm.id === 'ergodis-8' ? 'Ergodis 8' : arm.id.startsWith('c-proof') ? 'C, one worker' : arm.id.startsWith('cp-sat') ? `CP-SAT ${arm.id.includes('-8') ? '8' : '1'}` : arm.id.startsWith('z3') ? 'Z3' : arm.id.startsWith('souffle') ? 'Soufflé' : /HiGHS/.test(arm.label) ? 'HiGHS' : /CryptoMiniSat/.test(arm.label) ? 'CryptoMiniSat' : /max-flow/i.test(arm.label) ? 'OR-Tools flow' : arm.label;
function annotation(row, x, y) {
  const best = row.arms.filter(arm => !arm.id.startsWith('ergodis') && arm.eligible !== false && measured(arm)).sort((a, b) => a.ms - b.ms)[0];
  const ours = row.arms.find(arm => arm.id === 'ergodis');
  if (!measured(ours || {}) || !best) {
    const done = measured(ours || {}) ? ours : best;
    return `<g class="comparison-ratio" data-input="${escape(row.label)}"><text x="${x}" y="${y}" fill="var(--c-text)">${done ? 'completed' : 'incomplete'}</text>${done ? `<text x="${x}" y="${y + 15}" fill="var(--c-muted)">${escape(shortName(done))}</text>` : ''}</g>`;
  }
  const winner = ours.ms <= best.ms ? ours : best, other = winner === ours ? best : ours, factor = other.ms / winner.ms;
  return `<g class="comparison-ratio" data-input="${escape(row.label)}" data-reference="${escape(best.id)}" data-ratio="${factor}" role="img" aria-label="${escape(comparison(row, best))}"><text x="${x}" y="${y}" class="ratio-value" fill="var(--c-text)">${factor === 1 ? 'level' : multiple(factor) + (row.median_selection ? ' median' : '')}</text><text x="${x}" y="${y + 15}" fill="var(--c-muted)">${escape(shortName(winner))}</text><text x="${x}" y="${y + 30}" fill="var(--c-muted)">vs ${escape(shortName(other))}</text></g>`;
}

function chart(group, availableWidth, mode = 'relative') {
  const floor = row => mode === 'relative' ? Math.min(...row.arms.filter(measured).map(arm => arm.ms)) : 1;
  const values = group.rows.flatMap(row => row.arms.filter(measured).flatMap(arm => [arm.ms, ...(arm.interval || [])].map(value => value / floor(row))));
  if (!values.length) return '<p class="status">Corrected operation timings are pending; no speed ranking is shown.</p>';
  const width = Math.max(280, Math.min(920, availableWidth));
  const narrow = width < 720, longest = Math.max(...group.rows.map(row => row.label.length));
  const left = narrow ? 18 : Math.min(width * .35, Math.max(180, longest * 6.8 + 24)), annotationWidth = narrow ? 95 : 145, right = width - annotationWidth - 22;
  const ratioX = right + 30;
  const lower = Math.floor(Math.log10(Math.min(...values))), upper = Math.max(lower + 1, Math.ceil(Math.log10(Math.max(...values))));
  const x = value => left + (Math.log10(value) - lower) / (upper - lower) * (right - left);
  const rowHeight = Math.max(narrow ? 76 : 62, 28 + Math.max(...group.rows.map(row => row.arms.length)) * 8);
  const height = 48 + group.rows.length * rowHeight;
  const arms = ergodisFirst([...new Map(group.rows.flatMap(row => row.arms).map(arm => [arm.id, arm])).values()]);
  const legend = `<div class="legend">${arms.map(arm => `<span><span class="swatch${hollow(arm) ? ' hollow' : ''}" style="--s:${colour(arm)}"></span>${escape(arm.label)}</span>`).join('')}</div>`;
  const ticks = Array.from({length:upper - lower + 1}, (_, index) => 10 ** (lower + index));
  const failures = group.rows.filter(row => row.arms.some(arm => !measured(arm))).map(row => `<li><strong>${escape(row.label)}</strong>: ${row.arms.filter(arm => !measured(arm)).map(arm => `${escape(arm.label)} — ${escape(status(arm))}`).join('; ')}</li>`).join('');
  return `${legend}<svg viewBox="0 0 ${width} ${height}" role="img" aria-label="${escape(group.title)}: ${mode === 'relative' ? 'time relative to the fastest completed solver on each input' : 'completed times'} on a logarithmic scale; lower is faster. Incomplete arms are listed separately.">
    ${ticks.map(value => `<line x1="${x(value)}" x2="${x(value)}" y1="8" y2="${height - 32}" stroke="var(--c-border)"/><text x="${x(value)}" y="${height - 13}" text-anchor="middle" fill="var(--c-muted)">${mode === 'relative' ? multiple(value) : formatMs(value)}</text>`).join('')}
    ${group.rows.map((row, index) => {
      const base = 28 + index * rowHeight, completed = row.arms.filter(measured);
      const limit = Math.floor((narrow ? width - left - 18 : left - 24) / 6.8);
      const label = row.label.length > limit ? row.label.slice(0, limit - 1) + '…' : row.label;
      return `<text x="${narrow ? left : left - 12}" y="${narrow ? base - 10 : base + 12}" text-anchor="${narrow ? 'start' : 'end'}" fill="var(--c-muted)">${escape(label)}</text>${annotation(row, ratioX, base + 5)}${completed.map((arm, position) => {
        const y = base + position * 8;
        return `${arm.interval ? `<line x1="${x(arm.interval[0] / floor(row))}" x2="${x(arm.interval[1] / floor(row))}" y1="${y}" y2="${y}" stroke="${colour(arm)}" opacity=".6"/>` : ''}<circle data-solver="${escape(arm.id)}" data-ms="${arm.ms}" data-tooltip="${escape(tooltip(row, arm, group))}" cx="${x(arm.ms / floor(row))}" cy="${y}" r="4" fill="${hollow(arm) ? 'var(--c-bg)' : colour(arm)}" stroke="${colour(arm)}" stroke-width="${hollow(arm) ? 1.5 : 0}" aria-hidden="true" pointer-events="none"/><circle class="chart-hit" data-solver-hit="${escape(arm.id)}" data-ms="${arm.ms}" data-tip-solver="${escape(arm.label)}" data-tip-time="${escape(formatMs(arm.ms))}" data-tip-statistic="${group.statistic.startsWith('Geometric') ? 'geometric mean' : 'median'}" data-tip-ratio="${escape(pointComparison(row, arm))}" data-tip-input="${escape(row.label)}" data-tip-note="${escape(arm.note || '')}" data-tip-range="${arm.interval ? escape(`${/95%/.test(group.statistic) ? '95% interval' : 'Observed range'}: ${arm.interval.map(formatMs).join('–')}`) : ''}" data-tip-proof="${proofPaid(arm, group)}" data-tip-checking-separate="${Number.isFinite(arm.checking_ms_separate)}" cx="${x(arm.ms / floor(row))}" cy="${y}" r="14" fill="transparent" tabindex="0" role="img" aria-label="${escape(tooltip(row, arm, group))}" aria-describedby="comparison-tooltip-${escape(group.id)}"/>`;
      }).join('')}`;
    }).join('')}</svg><div class="comparison-tooltip" id="comparison-tooltip-${escape(group.id)}" role="tooltip" hidden></div>${failures ? `<ul class="comparison-failures">${failures}</ul>` : ''}`;
}

export async function mountSolverComparisons(root) {
  const response = await fetch('./matched-solver-comparisons.json');
  if (!response.ok) throw Error('Matched solver comparison data is unavailable');
  const data = await response.json();
  let chartWidth = root.clientWidth;
  root.innerHTML = data.groups.map(group => `<section class="solver-comparison" data-comparison="${escape(group.id)}" data-mode="relative"><h3>${escape(group.title)}</h3><div class="comparison-mode" role="group" aria-label="Comparison scale"><button type="button" data-time-mode="relative" aria-pressed="true">Relative</button><button type="button" data-time-mode="time" aria-pressed="false">Time</button></div><div class="solver-chart">${chart(group, chartWidth)}</div><p class="status">${escape(group.note)} ${escape(group.statistic)}. Points show completed times; whiskers show the stated intervals. Incomplete arms have no timing point or speed ratio.</p></section>`).join('');
  void mountWalkthroughLinks(document);
  const observer = new ResizeObserver(() => {
    if (root.clientWidth === chartWidth) return;
    chartWidth = root.clientWidth;
    root.querySelectorAll('.solver-chart').forEach((element, index) => { element.innerHTML = chart(data.groups[index], chartWidth, element.closest('.solver-comparison').dataset.mode); });
  });
  observer.observe(root);
  const hideTooltips = () => root.querySelectorAll('.comparison-tooltip').forEach(element => { element.hidden = true; });
  bindChartTooltips(root, { tooltipFor: target => target.closest('.solver-chart').querySelector('.comparison-tooltip'), render: renderTooltip });
  root.addEventListener('click', event => {
    const button = event.target.closest?.('[data-time-mode]');
    if (button) {
      const panel = button.closest('.solver-comparison');
      panel.dataset.mode = button.dataset.timeMode;
      panel.querySelectorAll('[data-time-mode]').forEach(candidate => candidate.setAttribute('aria-pressed', String(candidate === button)));
      const group = data.groups.find(candidate => candidate.id === panel.dataset.comparison);
      panel.querySelector('.solver-chart').innerHTML = chart(group, chartWidth, panel.dataset.mode);
      hideTooltips();
    }
  });
  return data;
}
