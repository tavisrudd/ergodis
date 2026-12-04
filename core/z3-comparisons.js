import { formatMs, formatRatio } from './scaling-chart.js';

const escape = text => String(text).replace(/[&<>"']/g, character => `&#${character.charCodeAt(0)};`);
const status = arm => arm.status === 'oom' ? 'out of memory' : arm.status === 'bounded' ? 'no optimum proved within limit' : arm.status === 'timeout' ? 'process time limit' : arm.status;
const measured = arm => typeof arm.ms === 'number';
const time = arm => measured(arm) ? `${formatMs(arm.ms)} <small>[${arm.interval.map(formatMs).join('–')}]</small>` : escape(status(arm));
const ratio = formatRatio;

function verdict(row) {
  if (!measured(row.z3)) return 'Ergodis completes; Z3 incomplete';
  const first = row.ergodis.ms < row.z3.ms ? row.ergodis : row.z3;
  const second = first === row.ergodis ? row.z3 : row.ergodis;
  if (first.interval[1] >= second.interval[0]) return 'Intervals overlap';
  return `${first === row.ergodis ? 'Ergodis' : 'Z3'} ${ratio(second.ms / first.ms)} faster`;
}

function chart(rows, availableWidth) {
  const complete = rows.filter(row => measured(row.ergodis) && measured(row.z3));
  if (!complete.length) return '';
  const width = Math.max(320, Math.min(740, availableWidth));
  const narrow = width < 600;
  const left = narrow ? 20 : 265, right = width - 25;
  const height = 60 + complete.length * (narrow ? 54 : 36);
  const limit = 10 ** Math.ceil(Math.log10(Math.max(10, ...complete.flatMap(row => [row.ergodis.ms / row.z3.ms, row.z3.ms / row.ergodis.ms]))));
  const x = value => left + Math.log10(value) / Math.log10(limit) * (right - left);
  const ticks = [];
  for (let value = 1; value <= limit; value *= 10) ticks.push(value);
  return `<div class="legend"><span><span class="swatch" style="--s:var(--c-s1)"></span>Ergodis</span><span><span class="swatch" style="--s:var(--c-s6)"></span>Z3</span></div>
    <svg viewBox="0 0 ${width} ${height}" role="img" aria-label="Time relative to the faster engine on each completed input; lower is faster">
    ${ticks.map(value => `<line x1="${x(value)}" x2="${x(value)}" y1="20" y2="${height - 30}" stroke="var(--c-border)"/><text x="${x(value)}" y="${height - 10}" text-anchor="middle" fill="var(--c-muted)">${ratio(value)}</text>`).join('')}
    ${complete.map((row, index) => {
      const y = 36 + index * (narrow ? 54 : 36), floor = Math.min(row.ergodis.ms, row.z3.ms);
      return `<text x="${narrow ? left : left - 12}" y="${narrow ? y - 12 : y + 4}" text-anchor="${narrow ? 'start' : 'end'}" fill="var(--c-muted)">${escape(row.label)}</text><line x1="${x(row.ergodis.ms / floor)}" x2="${x(row.z3.ms / floor)}" y1="${y}" y2="${y}" stroke="var(--c-border)"/>${['ergodis', 'z3'].map((arm, i) => `<circle cx="${x(row[arm].ms / floor)}" cy="${y}" r="4" fill="var(--c-s${i ? 6 : 1})"><title>${escape(row.label)}: ${arm === 'z3' ? 'Z3' : 'Ergodis'} ${formatMs(row[arm].ms)}</title></circle>`).join('')}`;
    }).join('')}</svg>`;
}

export async function mountZ3Comparisons(root) {
  const response = await fetch('./matched-z3-comparisons.json');
  if (!response.ok) throw Error('Matched Z3 comparison data is unavailable');
  const data = await response.json();
  let chartWidth = root.clientWidth;
  root.innerHTML = data.groups.map(group => `<section class="z3-comparison"><h3>${escape(group.title)}</h3><p class="status">${escape(group.note)} Times use geometric means with 95% intervals; memory is median peak resident memory. Each chart ranks its own completed pairs, with the faster engine at 1×. Incomplete rows remain in the table.</p><div class="z3-chart">${chart(group.rows, root.clientWidth)}</div><details><summary>All times, intervals and memory</summary><div class="table-scroll"><table><thead><tr><th>Problem</th><th>Ergodis</th><th>Z3</th><th>Ergodis / Z3 memory</th><th>Result</th></tr></thead><tbody>${group.rows.map(row => `<tr><td>${escape(row.label)}</td><td>${time(row.ergodis)}</td><td>${time(row.z3)}</td><td>${row.ergodis.rss_mib.toFixed(1)} / ${measured(row.z3) ? row.z3.rss_mib.toFixed(1) : '—'} MiB</td><td>${escape(verdict(row))}</td></tr>`).join('')}</tbody></table></div></details></section>`).join('');
  const observer = new ResizeObserver(() => {
    if (root.clientWidth === chartWidth) return;
    chartWidth = root.clientWidth;
    root.querySelectorAll('.z3-chart').forEach((element, index) => {
      element.innerHTML = chart(data.groups[index].rows, chartWidth);
    });
  });
  observer.observe(root);
}
