// "Against other engines at scale": whole-process times measured outside the
// browser, read from datalog-scaling.json. The section leads with the engine
// that is fastest at each size, written from the data, then draws two panels
// (every engine on one thread, and every engine at its fastest thread count)
// with time relative to the fastest engine at each size, so the fastest sits
// on the bottom rule and a lead or a loss reads as distance from it. A toggle
// shows the absolute times instead; the table gives every measurement. The
// section stays hidden when the file is absent or holds no rows for the query.
import { drawChart, formatCount, formatMs, formatRatio } from './scaling-chart.js';

// `threaded` series run at their fastest measured thread count. `name` is the
// engine as the verdicts and the per-size winners name it.
const ENGINES = [
  { key: 'ergodis', name: 'Ergodis', label: 'Ergodis (one thread)', short: 'Ergodis', slot: 1 },
  { key: 'ergodis_default_bound', name: 'Ergodis', label: 'Ergodis (one thread, default row reservation)', short: 'Ergodis, default', slot: 1, dash: 'dashdot' },
  { key: 'ergodis_n', name: 'Ergodis', label: 'Ergodis (all threads)', short: 'Ergodis', slot: 1, threaded: true },
  { key: 'ergodis_proof', name: 'Ergodis + proofs', label: 'Ergodis + proofs (one thread)', short: 'Ergodis + proofs', slot: 1, dash: 'dashdot' },
  { key: 'ergodis_proof_n', name: 'Ergodis + proofs', label: 'Ergodis + proofs (all threads)', short: 'Ergodis + proofs', slot: 1, dash: 'dashdot', threaded: true },
  { key: 'ergodis_check', name: 'Ergodis', label: 'Ergodis certificate check', short: 'check', slot: 1, dash: 'dot' },
  { key: 'lower_bound', name: 'C search', label: 'Hand-written C search (one thread, answer-only)', short: 'C search', slot: 5 },
  { key: 'souffle_1', name: 'Soufflé', label: 'Soufflé 2.5 (one thread)', short: 'Soufflé', slot: 2 },
  { key: 'souffle_n', name: 'Soufflé', label: 'Soufflé 2.5 (all threads)', short: 'Soufflé', slot: 2, threaded: true },
  { key: 'duckdb_1', name: 'DuckDB', label: 'DuckDB recursive SQL (one thread)', short: 'DuckDB', slot: 3 },
  { key: 'duckdb_n', name: 'DuckDB', label: 'DuckDB recursive SQL (all threads)', short: 'DuckDB', slot: 3, threaded: true },
  { key: 'typedb', name: 'TypeDB', label: 'TypeDB 3.13 recursive functions (all threads)', short: 'TypeDB', slot: 4, threaded: true },
  { key: 'ergodis_z3', name: 'Ergodis', label: 'Ergodis, Z3 cohort (one thread)', short: 'Ergodis', slot: 1 },
  { key: 'ergodis_z3_n', name: 'Ergodis', label: 'Ergodis, Z3 cohort (all threads)', short: 'Ergodis', slot: 1, threaded: true },
  { key: 'z3', name: 'Z3', label: 'Z3 4.16 Datalog (one thread)', short: 'Z3', slot: 6 },
];
// The two comparisons. Each names the engines that compete for fastest; the
// hand-written C search answers only this one query, so it is drawn as a
// reference and never counted as the fastest engine.
const PANELS = [
  { id: 'one', title: 'One thread each', engines: ['ergodis', 'souffle_1', 'duckdb_1', 'z3'] },
  { id: 'threads', title: 'Each engine at its fastest measured thread count', engines: ['ergodis_n', 'souffle_n', 'duckdb_n', 'typedb', 'z3'] },
];
const Z3_PANELS = [
  { id: 'z3-one', title: 'Z3 comparison, one thread each', engines: ['ergodis_z3', 'z3'], z3Cohort: true },
  { id: 'z3-threads', title: 'Z3 comparison, Ergodis parallel', engines: ['ergodis_z3_n', 'z3'], z3Cohort: true },
];
const REFERENCE = 'lower_bound';
const RELATIVE_TICKS = [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 20, 50];
const RELATIVE_CAP = RELATIVE_TICKS.at(-1);
const count = n => n.toLocaleString('en-US');
const escape = text => String(text).replace(/[&<>"]/g, c => `&${{ '&': 'amp', '<': 'lt', '>': 'gt', '"': 'quot' }[c]};`);
const STATUS = { 'timing-pending': 'Timing refresh pending', timeout: 'timed out', oom: 'out of memory', error: 'failed' };
// An arm that failed at a smaller size of the query is not run at the larger
// ones; the chart leaves those sizes out and the table says so.
const notRun = status => String(status).startsWith('not run');
const statusText = status => notRun(status) ? (String(status).includes('oom') ? 'not run after smaller input exhausted memory' : 'not run after failing at a smaller size') : STATUS[status] ?? status;
const value = engine => engine === undefined || (typeof engine.ms !== 'number' && notRun(engine.status)) ? undefined
  : typeof engine.ms === 'number' ? engine.ms : STATUS[engine.status] ?? engine.status;
const ratio = formatRatio;
const timed = engine => typeof engine?.ms === 'number';
// Two measurements are level when their 95 per cent intervals overlap.
const level = (a, b) => typeof a.ms_hi === 'number' && typeof b.ms_lo === 'number' && a.ms_hi >= b.ms_lo;
const list = items => items.length < 2 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items.at(-1)}`;

/** The engines a row's threaded variant ran with, for labels. */
const threads = (rows, key) => [...new Set(rows.map(row => row.engines[key]?.threads).filter(Boolean))];

/**
 * The fastest engine of `keys` at each row: `{ best, names, lead }`, where
 * `names` holds every engine level with the fastest (one name when it is
 * clear of the rest) and `lead` is the next engine's time over the fastest.
 * Rows where fewer than two engines finished are `null`.
 */
function winners(rows, keys) {
  return rows.map(row => {
    const timedKeys = keys.filter(k => timed(row.engines[k])).sort((a, b) => row.engines[a].ms - row.engines[b].ms);
    if (timedKeys.length < 2) return null;
    const best = timedKeys[0], fastest = row.engines[best];
    const tied = timedKeys.filter(k => k === best || level(fastest, row.engines[k]));
    const names = [...new Set(tied.map(k => ENGINES.find(e => e.key === k).name))];
    return { best, ms: fastest.ms, names, lead: row.engines[timedKeys[1]].ms / fastest.ms };
  });
}

/** The sizes at `indices` of `rows`, as runs: "at 1,420 facts", "from 66,094 facts upward". */
function sizes(rows, indices) {
  if (indices.length === rows.length) return 'at every size';
  const runs = [];
  for (const i of indices) (runs.at(-1)?.at(-1) === i - 1 ? runs.at(-1) : runs[runs.push([]) - 1]).push(i);
  const facts = i => `${count(rows[i].facts)} facts`;
  return list(runs.map(run => run.length === 1 ? `at ${facts(run[0])}`
    : run.at(-1) === rows.length - 1 ? `from ${facts(run[0])} upward`
    : run[0] === 0 ? `up to ${facts(run.at(-1))}`
    : `from ${count(rows[run[0]].facts)} to ${facts(run.at(-1))}`));
}

/** One or two sentences naming the fastest engine at each size of a panel. */
function verdict(rows, win) {
  const measured = rows.map((_, i) => i).filter(i => win[i]);
  const groups = new Map();
  for (const i of measured) {
    const key = win[i].names.length > 1 ? `level:${win[i].names.join(' and ')}` : win[i].names[0];
    groups.set(key, [...(groups.get(key) ?? []), i]);
  }
  const all = (key, idx) => idx.length === measured.length && measured.length === rows.length;
  const ordered = [...groups].sort(([a], [b]) => (b === 'Ergodis') - (a === 'Ergodis') || a.startsWith('level:') - b.startsWith('level:'));
  const parts = ordered.map(([key, idx]) => {
    const where = all(key, idx) ? 'at every size' : sizes(rows, idx);
    if (key.startsWith('level:')) return `${key.slice(6)} are level within the measured spread ${where}`;
    const leads = idx.map(i => win[i].lead), low = Math.min(...leads), high = Math.max(...leads);
    const by = all(key, idx) ? `, ${ratio(low) === ratio(high) ? ratio(low) : `${ratio(low)} to ${ratio(high)}`} ahead of the next engine` : '';
    return `${key} is fastest ${where}${by}`;
  });
  const text = parts.join('; ');
  return `${text.charAt(0).toUpperCase()}${text.slice(1)}.`;
}

/** Where the hand-written C search is faster than every engine of the panel. */
function referenceNote(rows, win) {
  const idx = rows.map((row, i) => i).filter(i => win[i] && timed(rows[i].engines[REFERENCE]));
  if (!idx.length) return '';
  const ahead = idx.filter(i => rows[i].engines[REFERENCE].ms < win[i].ms && !level(rows[i].engines[REFERENCE], rows[i].engines[win[i].best]));
  if (!ahead.length) return 'The fastest engine is level with or ahead of the C search written for this one query at every size.';
  const behind = idx.filter(i => !ahead.includes(i) && rows[i].engines[REFERENCE].ms > win[i].ms && !level(rows[i].engines[REFERENCE], rows[i].engines[win[i].best]));
  const rest = ahead.length === idx.length ? '' : behind.length ? `; the fastest engine is faster ${sizes(rows, behind)}${behind.length + ahead.length < idx.length ? ' and level with it elsewhere' : ''}` : '; the fastest engine is level with it at the other sizes';
  return `The C search written for this one query is faster than every engine ${ahead.length === idx.length ? 'at every size' : sizes(rows, ahead)}${rest}.`;
}

/**
 * What Ergodis returns beyond the answer, with its cost at the largest size.
 * The timed runs return the answer alone for every engine; the certificate is
 * built and checked in separate processes.
 */
function proofLine(rows) {
  const last = rows.at(-1), check = last.engines.ergodis_check;
  const build = typeof check.certificate_ms === 'number' ? `building it takes ${formatMs(check.certificate_ms)} and ` : '';
  return `Only Ergodis also returns a certificate for the whole answer: the rule and premises behind every derived fact, and a closed-world record that no rule derives anything more. An independent checker confirms it at every size. At the largest size, ${count(last.facts)} input facts, ${build}checking it takes ${formatMs(check.ms)}. The times below cover the answer alone, for every engine.`;
}

function summarise(rows, series, operation = false, singleThreadFastest = false, splitZ3 = false) {
  const last = rows.at(-1);
  const parts = [];
  const label = key => series.find(s => s.key === key)?.label ?? ENGINES.find(e => e.key === key).label;
  for (const key of ['ergodis', 'ergodis_n']) {
    if (!series.some(engine => engine.key === key)) continue;
    const ours = last.engines[key];
    if (!timed(ours)) continue;
    const faster = [], slower = [], failed = [];
    for (const e of series.filter(s => PANELS.find(p => p.engines[0] === key).engines.includes(s.key) && s.key !== key && !(operation && key === 'ergodis_n' && s.key === 'z3'))) {
      const theirs = last.engines[e.key];
      if (!theirs) continue;
      if (!timed(theirs)) failed.push(`${e.label} ${statusText(theirs.status)}`);
      else if (theirs.ms >= ours.ms) faster.push(`${ratio(theirs.ms / ours.ms)} faster than ${e.label}`);
      else slower.push(`${ratio(ours.ms / theirs.ms)} slower than ${e.label}`);
    }
    const at = key === 'ergodis' ? `At the largest size, ${count(last.facts)} input facts and ${count(last.derived)} derived, ${label(key)}` : label(key);
    parts.push(`${at} took ${formatMs(ours.ms)}${faster.length ? `: ${faster.join('; ')}` : ''}${slower.length ? `${faster.length ? '; ' : ': '}${slower.join('; ')}` : ''}.${failed.length ? ` ${failed.join('; ')}.` : ''}`);
  }
  const memory = series.filter(s => s.key !== 'ergodis_check').map(s => [s, last.engines[s.key]?.rss_mib]).filter(([, m]) => typeof m === 'number');
  if (memory.length > 1) parts.push(`Peak memory at that size: ${memory.map(([s, m]) => `${s.label} ${count(Math.round(m))} MiB`).join('; ')}.`);
  const cpu = series.filter(s => s.threaded).map(s => [s, last.engines[s.key]]).filter(([, e]) => typeof e?.cpu_ms === 'number' && typeof e?.ms === 'number');
  if (cpu.length) parts.push(`CPU time at that size, which counts every thread: ${cpu.map(([s, e]) => `${s.label} ${formatMs(e.cpu_ms)} (${(e.cpu_ms / e.ms).toFixed(1)} per wall second)`).join('; ')}.`);
  parts.push(operation && singleThreadFastest ? 'One thread had the lowest measured median for every engine among its measured thread counts. Ratios use medians; observed ranges are not confidence intervals.' : operation ? 'The second panel selects the lowest measured operation median from each engine’s measured thread counts, including one thread. Ratios use medians; observed ranges are not confidence intervals. Z3 4.16 Datalog has no threaded mode and appears only in the one-thread panel.' : 'The threaded scaling panel uses each engine’s fastest measured count. Individual 95 per cent intervals describe each arm. Ratios divide reported means across cohorts.');
  if (splitZ3) parts.push('The two Z3 panels use Ergodis’s separate fixed-count cohort. Z3 runs on one thread in both.');
  if (series.some(s => s.key === 'typedb')) parts.push('TypeDB operation timing needs a refresh: its historical client clock includes Python startup, so it has no timing point or speed ratio.');
  return parts.join(' ');
}

/** A completed arm remains visible when its comparator fails. */
function completion(row, series) {
  const completed = series.filter(s => !s.reference && timed(row.engines[s.key]));
  if (completed.length !== 1) return null;
  const arm = completed[0];
  const missing = series.filter(s => !s.reference && s.key !== arm.key)
    .map(s => `${s.name}: ${row.engines[s.key] ? statusText(row.engines[s.key].status) : 'not run'}`);
  return { name: arm.name, ms: row.engines[arm.key].ms, missing: missing.join('; ') };
}

/** The per-size winners of a panel as a row of cells: size above, fastest engine below. */
function winnerStrip(rows, win, series, certified) {
  const slotOf = name => series.find(s => s.name === name && !s.reference)?.slot;
  const cells = rows.map((row, i) => {
    const w = win[i];
    const completed = !w && completion(row, series);
    const body = completed ? `<span class="who">${escape(completed.name)} completes</span><small>${formatMs(completed.ms)}</small><small>${escape(completed.missing)}</small>`
      : !w ? '<span class="who none">–</span>'
      : w.names.length > 1 ? `<span class="who">Level</span><small>${w.names.map(escape).join(', ')}</small>`
      : `<span class="who">${certified && w.names[0] === 'Ergodis' ? `<span class="check-key" style="--s:var(--c-s${slotOf(w.names[0])})" title="Also returns a checked certificate">✓</span>` : `<i class="key" style="--s:var(--c-s${slotOf(w.names[0])})"></i>`}${escape(w.names[0])}</span><small>${ratio(w.lead)} ahead</small>`;
    return `<li data-completed="${escape(completed?.name ?? '')}" data-winner="${escape(w ? (w.names.length > 1 ? 'level' : w.names[0]) : '')}"><span class="size">${formatCount(row.facts)}</span>${body}</li>`;
  });
  return `<ol class="winners" style="--n:${rows.length}" aria-label="Completed results and fastest engines at each size">${cells.join('')}</ol>`;
}

/** Failure and pending clocks are qualifications, not points on the time axis. */
function statusNote(rows, series) {
  const notes = [];
  for (const arm of series.filter(s => !s.reference)) {
    const groups = new Map();
    rows.forEach((row, index) => {
      const measurement = row.engines[arm.key];
      if (!measurement || timed(measurement)) return;
      const status = statusText(measurement.status);
      const pending = status.startsWith('Timing refresh pending');
      const descriptions = pending ? ['Timing refresh pending', ...(status.includes('; historical run: ') ? ['Historical run: ' + status.split('; historical run: ')[1]] : [])] : [status];
      for (const description of descriptions) groups.set(description, [...(groups.get(description) ?? []), index]);
    });
    if (groups.size) notes.push(`${arm.name}: ${[...groups].map(([status, indices]) => `${status} ${sizes(rows, indices)}`).join('; ')}.`);
  }
  return notes.join(' ');
}

/** Fill the section `root` (with #engines-chart, -summary, -source, -table) for `query`. */
export async function renderEngines(root, query, { cohort = 'current' } = {}) {
  let data;
  try {
    const response = await fetch(new URL('./datalog-scaling.json', import.meta.url), { cache: 'no-cache' });
    if (!response.ok) return false;
    data = await response.json();
  } catch { return false; }
  let currentData;
  if (query === 'access') {
    try {
      const response = await fetch(new URL('./access-operation-comparison.json', import.meta.url), { cache: 'no-cache' });
      if (response.ok) currentData = await response.json();
    } catch { /* Retain the historical comparison while operation measurements are unavailable. */ }
  }
  const operation = cohort === 'current' && Boolean(currentData?.queries?.access?.rows?.length);
  if (operation) data = currentData;
  root.dataset.cohort = operation ? 'current' : 'historical';
  const block = data?.queries?.[query], rows = (block?.rows ?? []).filter(row => row.engines).sort((a, b) => a.facts - b.facts);
  if (!rows.length) return false;
  let pairedData;
  try {
    const response = await fetch(new URL('./datalog-z3-scaling.json', import.meta.url), { cache: 'no-cache' });
    if (response.ok && !operation) pairedData = await response.json();
  } catch { /* The original comparison remains usable without the new cohort. */ }
  const pairedRows = new Map((pairedData?.queries?.[query]?.rows ?? []).map(row => [row.facts, row]));
  const sameHashes = (a, b) => a && b && Object.keys(a).length === Object.keys(b).length && Object.entries(a).every(([key, hash]) => b[key] === hash);
  let merged = 0;
  for (const row of rows) {
    const paired = pairedRows.get(row.facts);
    if (data.host_id && data.host_id === pairedData?.host_id && sameHashes(row.input_sha256, paired?.input_sha256) && row.output_sha256 === paired?.output_sha256) {
      Object.assign(row.engines, paired.engines);
      merged++;
    }
    // Historical TypeDB client process clocks include Python startup.
    if (row.engines.typedb) {
      const historical = row.engines.typedb;
      row.engines.typedb = { status: `Timing refresh pending${historical.status ? `; historical run: ${statusText(historical.status)}` : ''}`, threads: historical.threads };
    }
  }
  const singleThreadFastest = operation && query !== 'access' && rows.every(row =>
    [['ergodis', 'ergodis_n'], ['souffle_1', 'souffle_n'], ['duckdb_1', 'duckdb_n']].every(([serial, fastest]) =>
      row.engines[fastest]?.threads === 1 && timed(row.engines[serial]) &&
      row.engines[serial].ms === row.engines[fastest].ms &&
      row.engines[serial].status === row.engines[fastest].status));
  const splitZ3 = merged > 0;
  const series = ENGINES.filter(e => !(singleThreadFastest && e.threaded) && e.key !== 'ergodis_default_bound' && rows.some(row => row.engines[e.key])).map(e => {
    if (operation && e.threaded) return { ...e, label: e.label.replace('(all threads)', '(best measured thread count)') };
    if (!e.threaded) return e;
    const counts = threads(rows, e.key);
    const n = counts.length === 1 ? counts[0] : null;
    return { ...e, label: e.label.replace('(all threads)', n === 1 ? '(one thread)' : n ? `(${n} threads)` : '(best measured thread count)') };
  });
  const $ = id => root.querySelector(`#${id}`);
  root.hidden = false;
  // Every size has a certificate measurement when the checker ran on all of
  // them; the qualifier and the marks appear only then.
  const certified = operation ? rows.every(row => row.proof_verified === true) : rows.every(row => timed(row.engines.ergodis_check));
  const panels = [...PANELS, ...(splitZ3 ? Z3_PANELS : [])].map(panel => {
    const keys = panel.engines.filter(k => series.some(s => s.key === k) && !(k === 'z3' && (
      splitZ3 ? !panel.z3Cohort : operation && query === 'access' && panel.id === 'threads'
    )));
    const win = winners(rows, keys);
    const proofKey = panel.id === 'one' ? 'ergodis_proof' : 'ergodis_proof_n';
    const drawn = [...keys, ...(operation && query === 'access' ? [proofKey] : []), ...(panel.z3Cohort ? [] : [REFERENCE])].map(k => series.find(s => s.key === k)).filter(Boolean)
      .map(s => s.key === REFERENCE ? { ...s, reference: true, muted: true, short: 'C search', label: `${s.label}, reference` }
        : certified && !panel.z3Cohort && (operation ? s.key.startsWith('ergodis_proof') : s.name === 'Ergodis') ? { ...s, short: `${s.short} ✓`, label: `${s.label} ✓` } : s);
    return { ...panel, keys, win, drawn };
  }).filter(p => p.keys.length > 1);
  const chart = $('engines-chart');
  chart.innerHTML = `${operation ? `<p class="engine-proof">${escape(data.proof_note || 'Ergodis pays complete proof recording and original relation output; other engines return the complete can_access answers without proofs. Independent checking is separate.')}</p>` : ''}${certified && !operation ? `<p class="engine-proof"><span class="proof-mark" aria-hidden="true">✓</span><span>${escape(proofLine(rows))}</span></p>` : ''}<div class="engine-mode" role="group" aria-label="Chart scale"><button type="button" data-mode="relative" aria-pressed="true">Relative to the fastest</button><button type="button" data-mode="time" aria-pressed="false">Time</button></div>
    <div class="engine-panels">${panels.map(p => `<section class="engine-panel" data-panel="${p.id}"><h3>${p.title}</h3><p class="engine-verdict">${escape(operation ? verdict(rows, p.win).replaceAll('is fastest', 'has the lowest measured median') : verdict(rows, p.win))}${certified && !operation && !p.z3Cohort ? ' <span class="engine-also">Only Ergodis also returns a checked certificate.</span>' : ''}</p>${winnerStrip(rows, p.win, p.drawn, certified && !operation && !p.z3Cohort)}<div class="engine-plot"></div><p class="engine-statuses">${escape(statusNote(rows, p.drawn))}${operation && query === 'access' && p.id === 'threads' ? ' Z3 4.16 Datalog has no threaded mode.' : ''}</p><p class="engine-reference">${escape(p.z3Cohort ? '' : referenceNote(rows, p.win))}</p></section>`).join('')}</div>`;
  chart.querySelectorAll('[data-cohort]').forEach(button => button.addEventListener('click', () => renderEngines(root, query, { cohort: button.dataset.cohort })));
  const clockLabel = operation ? 'operation time after runtime and input loading' : 'whole-process time';
  const draw = mode => {
    for (const p of panels) {
      const relative = mode === 'relative';
      const relativeCap = operation && query === 'access' ? 20 : RELATIVE_CAP;
      // Relative times above RELATIVE_CAP are drawn as open markers on the top
      // edge, labelled with their ratio, so a far slower engine does not
      // flatten the range where the others compete.
      const points = rows.map((row, i) => {
        const completed = !p.win[i] && completion(row, p.drawn);
        const fastest = p.win[i]?.ms ?? (completed ? completed.ms : undefined);
        const v = s => {
          const raw = value(row.engines[s.key]);
          if (typeof raw !== 'number') return undefined;
          if (!relative) return raw;
          if (!fastest) return undefined;
          return raw / fastest > relativeCap ? ratio(raw / fastest) : raw / fastest;
        };
        return { x: row.facts, row, fastest, comparable: Boolean(p.win[i]), ...Object.fromEntries(p.drawn.map(s => [s.key, v(s)])) };
      });
      const offScale = relative && points.some(point => p.drawn.some(s => typeof point[s.key] === 'string' && point[s.key].endsWith('×')));
      const shown = points.flatMap(point => p.drawn.map(s => point[s.key]).filter(v => typeof v === 'number'));
      const ticks = relative ? operation && query === 'access' ? RELATIVE_TICKS.filter(t => t >= 0.5 && t <= relativeCap) : RELATIVE_TICKS.filter((t, i, all) => (all[i + 1] ?? Infinity) > Math.min(...shown) && (all[i - 1] ?? 0) < (offScale ? RELATIVE_CAP : Math.max(...shown, 2))) : null;
      drawChart(chart.querySelector(`[data-panel="${p.id}"] .engine-plot`), {
        rows: points, series: p.drawn, directLabels: true,
        label: `${p.title}: ${relative ? 'time relative to the fastest engine at each size' : clockLabel} against input facts for ${p.drawn.map(s => s.label).join(', ')}`,
        yLabel: relative ? 'times the fastest engine’s time' : operation ? 'operation time' : clockLabel,
        baseline: relative ? 1 : null, ticks,
        yFormat: relative ? v => v === 1 ? 'fastest' : `${v >= 1 ? count(v) : v}×` : undefined,
        valueFormat: (_v, point, series) => {
          const measurement = point.row.engines[series.key];
          const timing = formatMs(measurement.ms);
          const interval = typeof measurement.range_lo === 'number' ? ` · observed range ${formatMs(measurement.range_lo)}–${formatMs(measurement.range_hi)}` : typeof measurement.ms_lo === 'number' ? ` · ${formatMs(measurement.ms_lo)}–${formatMs(measurement.ms_hi)}` : '';
          const comparison = !point.comparable ? 'completed; comparators incomplete; no speed ratio'
            : measurement.ms === point.fastest ? (operation ? 'fastest measured median' : 'fastest reported mean') : `${ratio(measurement.ms / point.fastest)} the fastest`;
          return `${timing}${interval} · ${comparison}${measurement.threads ? ` · ${measurement.threads} ${measurement.threads === 1 ? 'thread' : 'threads'}${measurement.placement ? ` · ${measurement.placement}` : ''}` : ''}`;
        },
        tooltip: point => `${operation ? '<div>Operation median after runtime and input loading; Answer output for every engine; Ergodis + proofs additionally pays complete proof/export and both original relations. Checking separate.</div>' : ''}<br>${count(point.row.derived)} derived${point.row.nodes ? ` · ${count(point.row.nodes)} nodes` : ''}${p.drawn.filter(arm => point.row.engines[arm.key] && !timed(point.row.engines[arm.key])).map(arm => `<div class="chart-tooltip-row"><span>${escape(arm.name)}</span><b>${escape(statusText(point.row.engines[arm.key].status))}</b></div>`).join('')}`,
      });
    }
  };
  chart.querySelectorAll('[data-mode]').forEach(button => button.addEventListener('click', () => {
    chart.querySelectorAll('[data-mode]').forEach(b => b.setAttribute('aria-pressed', String(b === button)));
    draw(button.dataset.mode);
  }));
  draw('relative');
  const refreshed = !operation && data.native_date;
  const dateFormat = new Intl.DateTimeFormat('en-US', { dateStyle: 'long', timeZone: 'UTC' });
  const monthFormat = new Intl.DateTimeFormat('en-US', { month: 'long', year: 'numeric', timeZone: 'UTC' });
  const summarySeries = splitZ3 ? series.filter(s => !['z3', 'ergodis_z3', 'ergodis_z3_n'].includes(s.key)) : series;
  const controlMonth = refreshed ? monthFormat.format(new Date(data.control_date)) : null;
  const prefix = refreshed ? `Ergodis refresh with ${controlMonth} controls.` : 'Historical cohort.';
  $('engines-summary').textContent = `${prefix} ${summarise(rows, summarySeries, operation, singleThreadFastest, splitZ3)}`;
  const scalingDates = refreshed
    ? `Ergodis was measured on ${dateFormat.format(new Date(data.native_date))}. Scaling controls retain their ${controlMonth} measurements.`
    : 'Historical answer-output comparison from October 2026, before later evaluator changes.';
  const z3Source = splitZ3 && pairedData.measurement_dates
    ? ` The Z3 panels use a separate Ergodis run from ${dateFormat.format(new Date(pairedData.measurement_dates.ergodis))} at fixed thread counts and retain ${monthFormat.format(new Date(pairedData.measurement_dates.z3))} Z3. Data: <code>${escape(pairedData.evidence)}</code> and <code>${escape(pairedData.comparator_evidence)}</code>.`
    : splitZ3 ? ` The Z3 panels use a separate cohort with identical input and output hashes. Data: <code>${escape(pairedData.evidence)}</code>.` : '';
  const scalingSource = `${block.label ? `${escape(block.label)}. ` : ''}${scalingDates} The process clock includes evaluation and the requested relation output. Proof construction and checking are measured separately. The table gives geometric means, individual 95 per cent intervals, peak memory and CPU time. Cross-date ratios divide reported means. Data: <code>${escape(data.evidence ?? 'datalog-scaling.json')}</code>${refreshed ? ` and <code>${escape(data.native_evidence)}</code>` : ''}.${z3Source} TypeDB timing refresh is pending because its historical client clock includes Python startup.`;
  $('engines-source').innerHTML = operation ? `Historical cohort from October 2026, before later evaluator changes. ${escape(block.label || '')}. ${escape(data.clock || '')} Medians with observed minimum–maximum ranges, not confidence intervals. The original scaling inputs retain their recorded operation clocks. Each best-count point selects the lowest confirmed median for that engine and size. Ergodis, Soufflé and DuckDB ran at 1–12 threads. The Ergodis sweep also recorded faster-core SMT placements. Native and peer sweeps are separate, with identical original inputs and outputs. Data: <code>${escape(data.evidence || 'access-operation-comparison.json')}</code>.` : scalingSource;
  // The table marks each panel's fastest engine per size, and names it.
  const fastestKeys = rows.map((_, i) => new Set(panels.flatMap(p => p.win[i] ? p.keys.filter(k => k === p.win[i].best || (timed(rows[i].engines[k]) && level(rows[i].engines[p.win[i].best], rows[i].engines[k]))) : [])));
  const cell = (engine, fastest) => engine === undefined ? '<td class="num">–</td>' : timed(engine)
    ? `<td class="num${fastest ? ' fastest' : ''}">${fastest ? '<span class="tag">fastest</span> ' : ''}${formatMs(engine.ms)}${typeof engine.range_lo === 'number' ? `<br><small>Observed: ${formatMs(engine.range_lo)}–${formatMs(engine.range_hi)}</small>` : typeof engine.ms_lo === 'number' ? `<br><small>${formatMs(engine.ms_lo)}–${formatMs(engine.ms_hi)}</small>` : ''}${typeof engine.rss_mib === 'number' ? `<br><small>${count(Math.round(engine.rss_mib))} MiB</small>` : ''}${typeof engine.cpu_ms === 'number' ? `<br><small>${formatMs(engine.cpu_ms)} CPU</small>` : ''}</td>`
    : `<td class="num">${escape(notRun(engine.status) ? 'not run' : statusText(engine.status))}</td>`;
  const named = (w, row, series) => !w ? (() => {
    const completed = completion(row, series);
    return completed ? `${escape(completed.name)} completes<br><small>${formatMs(completed.ms)}; ${escape(completed.missing)}</small>` : '–';
  })() : w.names.length > 1 ? `Level: ${w.names.map(escape).join(', ')}` : escape(w.names[0]);
  $('engines-table').innerHTML = `<tr><th>Input facts</th><th class="num">Derived</th>${panels.map(p => `<th>Result, ${p.title}</th>`).join('')}${series.map(s => `<th class="num">${s.label}</th>`).join('')}</tr>${rows.map((row, i) => `<tr><td>${count(row.facts)}</td><td class="num">${count(row.derived)}</td>${panels.map(p => `<td class="winner">${named(p.win[i], row, p.drawn)}</td>`).join('')}${series.map(s => cell(row.engines[s.key], fastestKeys[i].has(s.key))).join('')}</tr>`).join('')}`;
  return true;
}
