// Benchmarks: every comparison from the maintained comparison data, grouped
// by problem family. Wins, losses and the summary are computed by the same
// functions the claim blocks use (kit/claims.js), from the rows each chart
// draws, so a verdict cannot disagree with the chart beside it.
import { BENCHMARK_ORDER as ORDER, FAMILIES, loadComparisons, compareRow, summariseGroup, tallyResults, groupVerdict, incompleteLine, solverFamily, measured, formatMs, formatRatio } from '/ergodis/demos-assets/kit/claims.js';
import { term, markTerms } from '/ergodis/demos-assets/kit/term.js';
import { drawChart } from '/ergodis/core/scaling-chart.js';
import { bindChartTooltips } from '/ergodis/core/chart-tooltip.js';

const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const WORDS = ['no', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten', 'eleven', 'twelve'];
const spell = n => WORDS[n] ?? n.toLocaleString('en-US');

// "a", "a and b", "a, b and c".
const list = items => items.length < 2 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items.at(-1)}`;

// How every time was measured, said once on its own page.
const METHOD_PAGE = '/ergodis/demos/benchmark-method';

// What each comparison asks the solvers to do, in a sentence or two, with the
// one condition a reader needs to read its numbers correctly.
const ABOUT = {
  'matched:application-operations': 'Four problems in storage repair, scheduling and ' + term('qc-ldpc', 'error-correcting codes') + ', each against a standard solver for its kind. The times include building the model, through Python for the other solvers.',
  'z3:applications-cold': 'Six problems of the same sort, with a limit of 10 s. Each run answers one question, and its time includes starting the program.',
  'z3:applications-batch': 'The same six problems and limit, with eight questions answered in each run.',
  'matched:root-certified-scheduling': 'Schedule 18 demands on shared resources and prove that no schedule is better.',
  'matched:integer-gap-scheduling': 'The same task with 12, 18 and 24 demands whose loads make the best schedule ' + term('integer-gap', 'harder to prove') + '.',
  'matched:subset-feasibility': 'Choose some of 40 numbers so that they add up to an exact total.',
  'matched:second-solve': 'The problems of the two comparisons above, timed on the second solve in a program that is already running. They are not counted again in the totals.',
  'capacity:selection': 'Choose ' + term('knapsack', 'at most one option from each family') + ' for the highest score within one capacity.',
  'z3:weighted-choices': 'Three problems with repeated or graded weights. Two of them appear twice, once for each way of stating them to Z3, which had 5 s for each.',
  'matched:precedence-budget-grid': 'Find the shortest rollout schedule for each of 16 limits on build runners and deploy slots. Ergodis prepares once for all 16; CP-SAT solves them in turn, with 5 s for each.',
  'matched:datalog-z3': 'Find paths, triangles and other patterns in generated graphs.',
  'matched:datalog-threads': 'The same 13 inputs on up to 12 threads, except for Z3, which ran on one.',
  'datalog:blast': 'Find every package that depends, directly or not, on a vulnerable core library.',
  'z3-scaling:blast': 'The same question and sizes in a separate run beside Z3, whose Datalog engine uses one thread. It is not counted in the totals.',
  'datalog:blast_mid': 'The same question for a framework that fewer packages depend on.',
  'datalog:closure': 'List everything that each package depends on, directly or not.',
  'matched:access-complete-proofs': 'Find who can reach each system through nested groups. Ergodis also builds a proof of every answer.',
  'access:access': 'The same audit for six sizes of organisation, answers only.',
  'smt:qf-uflia': 'Each row averages the formulas of one family that both solvers decide.',
  'smt:qf-uflia-par2': 'The average time per formula when each undecided one counts as 20 s, twice the limit. Z3 is ahead over the whole set because it decides more formulas.',
};

// Phrases in the groups' titles that stand for an established name.
const TITLE_TERMS = {
  'matched:subset-feasibility': {'Subset sum': 'subset-sum'},
  'smt:qf-uflia-par2': {'penalty for undecided formulas': 'par-2'},
};
// The SAT collections, by the first word of their rows' labels.
const COLLECTIONS = {
  'aloul-dac02-bench': 'aloul', 'dense-solver-public': 'dense-solver-public', 'dense-solver-synthetic-php': 'dense-solver-php',
  'f2-frobenius-circulants': 'circulants', 'pretolani-pret': 'pretolani', 'satlib-dimacs-dubois': 'dubois', 'satlib-dimacs-phole': 'phole',
  'shortcut-tier1-php': 'sat-shortcut-challenge', 'shortcut-tier1-tseitin': 'sat-shortcut-challenge', 'tseitin-expanders': 'tseitin', 'vlsat-2': 'vlsat-2',
};
const rowTitle = label => { const name = /^[\w-]+/.exec(label)?.[0]; return markTerms(label, COLLECTIONS[name] ? {[name]: COLLECTIONS[name]} : {}); };

// The files of the SMT-LIB comparison, counted by how each ended against Z3
// with proofs on.
function smtCounts(group) {
  const files = group.rows.flatMap(r => r.perFile?.files ?? []);
  const decided = f => f.ergodis.ms > 0, both = files.filter(f => decided(f) && f.rival.ms > 0);
  const n = o => files.filter(f => f.outcome === o && decided(f)).length;
  const refusedRows = group.rows.filter(r => r.arms.find(a => a.id === 'ergodis')?.status === 'refused');
  const counts = {total: group.decided.files, both: both.length, win: n('win'), loss: n('loss'), level: n('level'),
    timeouts: files.filter(f => !decided(f) && f.ergodis.status === 'timeout' && f.rival.ms > 0).length,
    refused: refusedRows.reduce((s, r) => s + (r.z3Decided ?? 0), 0), refusedFiles: refusedRows.reduce((s, r) => s + r.files, 0),
    refusedNames: list(refusedRows.map(r => escape(r.family))),
    mean: Math.exp(both.reduce((s, f) => s + Math.log(f.rival.ms / f.ergodis.ms), 0) / both.length)};
  return {...counts, neither: counts.total - counts.win - counts.loss - counts.level - counts.timeouts - counts.refused};
}

const introTable = (head, rows) => `<div class="table-scroll"><table class="bench-table bench-intro-table"><thead><tr>${head.map((h, i) => `<th scope="col"${i ? ' class="num"' : ''}>${h}</th>`).join('')}</tr></thead><tbody>${rows.map(([name, ...values]) => `<tr><th scope="row">${name}</th>${values.map(v => `<td class="num">${v}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
const INTERIM = `<a href="${METHOD_PAGE}#interim">interim</a>`;

// A family's introduction, for the families whose groups share something a
// reader must know first.
const FAMILY_INTRO = {
  datalog: () => `<p>${term('datalog', 'Datalog')} rules derive new facts from known ones: if A depends on B and B depends on C, then A depends on C. Every engine returned the same answers. Ergodis can also build a ${term('certificate', 'certificate')} of its answer, which the charts leave out.</p>`,
  smt: groups => {
    const g = groups.find(x => x.key === 'smt:qf-uflia');
    if (!g?.decided) return '';
    const d = g.decided, c = smtCounts(g), mean = c.mean < 9.95 ? `${c.mean.toFixed(2)}×` : formatRatio(c.mean);
    return `<p>${term('smt-lib', 'SMT-LIB')} is the public collection used to test solvers of this kind. These are its ${d.files} single-question formulas about ${term('qf-uflia', 'integers and unspecified functions')}. Within ${escape(g.limit)}, Ergodis decides ${d.ergodis}; Z3 decides ${d.z3} with ${term('proofs-on', 'proofs on')} and ${d.z3Default} without. On the ${c.both} that both decide, Ergodis is ${mean} faster by ${term('geometric-mean', 'geometric mean')} than Z3 with proofs on.</p>`
      + `<p>Ergodis refused the ${c.refusedFiles} ${c.refusedNames} formulas, whose integers exceed 64 bits.${g.rows.every(r => r.interim) ? ` All Ergodis times here are ${INTERIM}.` : ''}</p>`
      + introTable(['Formula by formula', 'Count'], [['Ergodis faster', c.win], ['Z3 faster', c.loss], ['Level', c.level], ['Ergodis timed out; Z3 decided', c.timeouts], [`Ergodis refused (${c.refusedNames}); Z3 decided`, c.refused], ['Neither decided', c.neither]]);
  },
  sat: groups => {
    const based = groups.filter(x => x.baseline);
    if (!based.length) return '';
    const {cohort, tally} = based[0];
    const unbeaten = tally?.counts.loss === 0 && based.every(g => g.baseline.slower === 0);
    const collections = new Set(based.flatMap(g => [...g.rows.map(r => r.label.split(' ')[0]), ...g.unranked.byCollection.map(c => c.family)])).size;
    return `<p>A SAT problem asks whether yes-or-no choices can meet a list of conditions. Ergodis decides two kinds, ${term('parity-formula', 'parity')} and ${term('clique-formula', 'clique')} formulas. These are the ${cohort.decided} it decides in ${spell(collections)} ${term('sat-benchmarks', 'public collections')}, so they are not a neutral sample${tally?.counts ? `; it refused the other ${tally.counts.refused}` : ''}. For other SAT problems, use one of the solvers below.</p>`
      + `<p>Each solver had ${cohort.limit} s per formula${unbeaten ? ', and no other solver is faster on any ranked file' : ''}. Each row of a chart averages one collection.${groups.some(g => g.interim) ? ` Rows marked ${INTERIM} await a full rerun.` : ''}</p>`
      + introTable(['Solver', `Decides, of ${cohort.decided}`, 'Ergodis faster or alone', 'Ergodis slower', `<a href="${METHOD_PAGE}#sat">Not ranked</a>`], based.map(({baseline: b}) => [term(solverFamily({label: b.label}).toLowerCase(), solverFamily({label: b.label})), b.decided, b.faster, b.slower, b.below]));
  },
  'sat-published': groups => {
    const g = groups.find(x => x.published);
    if (!g) return '';
    const p = g.published, files = g.rows.flatMap(r => r.perFile.files.filter(f => f.rival.ms > 0)).length;
    return `<p>${term('frobenius', 'Frobenius')} is a SAT solver that we cannot run. These are its times as published in the SAT-benchmarks repository, for ${files} of the ${p.total.formulas} formulas above. They come from <a href="${METHOD_PAGE}#frobenius">another machine and another clock</a>, so they are not ranked and do not count in the totals.</p>`;
  },
};
// Published times are not ranked: a sentence on where each side's time is lower.
function publishedVerdict(group) {
  const files = group.rows.flatMap(r => r.perFile.files.filter(f => f.rival.ms > 0).map(f => ({...f, ratio: f.rival.ms / f.ergodis.ms})));
  const lower = files.filter(f => f.ratio < 1).sort((a, b) => a.ratio - b.ratio), rest = files.filter(f => f.ratio >= 1).map(f => f.ratio);
  const lead = `Frobenius’s published time is lower on ${spell(lower.length)} of the ${files.length} formulas${lower.length ? `: ${list(lower.map(f => `${escape(f.file)} (${formatRatio(1 / f.ratio)})`))}` : ''}.`;
  return `${lead}${rest.length ? ` On the other ${rest.length}, Ergodis’s time is lower by ${formatRatio(Math.min(...rest))} to ${formatRatio(Math.max(...rest))}.` : ''}`;
}

// Groups whose Ergodis time includes building a proof or checking its own
// answer, which the other solvers do not do.
const PROOF = new Set(['matched:root-certified-scheduling', 'matched:integer-gap-scheduling', 'matched:access-complete-proofs', 'matched:subset-feasibility', 'z3:weighted-choices']);
// A row with the "with complete proofs" Ergodis arm standing in for Ergodis.
const withProofs = row => {
  const proof = row.arms.find(a => a.key?.startsWith('ergodis_proof'));
  return proof && {...row, arms: row.arms.filter(a => a.id !== 'ergodis' && a !== proof).concat({...proof, id: 'ergodis', self: false})};
};
// A one-thread Datalog row with the certificate's construction added to Ergodis's time.
const withCertificate = row => {
  const extra = row.check?.certificate_ms;
  if (typeof extra !== 'number') return null;
  return {...row, arms: row.arms.map(a => a.id === 'ergodis' && measured(a) ? {...a, ms: a.ms + extra, interval: a.interval?.map(v => v + extra)} : a)};
};
// How many of these rows Ergodis wins, as "at every size" or "at 3 of 6 sizes".
const winsAt = rows => { const w = rows.filter(r => compareRow(r).outcome === 'win').length; return w === rows.length ? 'at every size' : `at ${w} of ${rows.length} sizes`; };

/** The section below the charts on how Ergodis fares where its time includes
 * a proof or a check that the other solvers do not make. Its title says that
 * Ergodis wins most of them only while it is faster, or alone in finishing, on
 * more than half. */
function proofSummary(panels) {
  const timed = {win: 0, only: 0, level: 0, loss: 0, behind: 0, none: 0};
  for (const g of panels) {
    const rows = PROOF.has(g.key) ? g.rows : g.rows.map(withProofs).filter(Boolean);
    for (const row of rows) timed[compareRow(row).outcome]++;
  }
  const total = Object.values(timed).reduce((a, b) => a + b, 0);
  const parts = [`faster on ${timed.win}`, timed.only && `the only solver to finish on ${timed.only}`, timed.level && `level on ${timed.level}`, `slower on ${timed.loss}`].filter(Boolean);
  return `<section class="bench-proof-summary" id="more-work"><h2>${timed.win + timed.only > total / 2 ? 'Ergodis does more work, and still wins most comparisons' : 'Where Ergodis also builds a proof'}</h2>
    ${total ? `<p>In ${total} comparisons, Ergodis’s time includes building a proof or checking its own answer, which the other solvers do not do. There it is ${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}.</p>` : ''}
    <p><a href="${METHOD_PAGE}#certificates">How each proof was checked</a></p></section>`;
}

// ---------------------------------------------------------------------------
// Marks: Ergodis in blue, the group's main competitor in rust, others in
// grey; each solver family has its own shape, multi-thread variants are hollow.

const SHAPES = ['square', 'triangle', 'diamond', 'cross'];
const multi = arm => /\b(four|eight|[2-9]|1[0-9]) (threads|workers)\b/.test(arm.label);
function mark(shape, x, y, colour, hollow, r = 4.5) {
  const fill = hollow ? 'var(--c-ground)' : colour, s = `fill="${fill}" stroke="${colour}" stroke-width="${hollow ? 1.6 : 1}"`;
  switch (shape) {
    case 'square': return `<rect x="${x - r * .85}" y="${y - r * .85}" width="${r * 1.7}" height="${r * 1.7}" rx="1" ${s}/>`;
    case 'triangle': return `<path d="M${x},${y - r * 1.05}L${x + r},${y + r * .8}L${x - r},${y + r * .8}Z" ${s}/>`;
    case 'diamond': return `<path d="M${x},${y - r * 1.1}L${x + r * 1.1},${y}L${x},${y + r * 1.1}L${x - r * 1.1},${y}Z" ${s}/>`;
    case 'cross': return `<path d="M${x - r},${y - r}L${x + r},${y + r}M${x + r},${y - r}L${x - r},${y + r}" stroke="${colour}" stroke-width="2"/>`;
    default: return `<circle cx="${x}" cy="${y}" r="${r}" ${s}/>`;
  }
}
const markSvg = (style) => `<svg class="mark-key" viewBox="0 0 14 14" width="14" height="14" aria-hidden="true">${mark(style.shape, 7, 7, style.colour, style.hollow, 4.5)}</svg>`;

function styles(group) {
  const families = [];
  const bestCount = new Map();
  for (const row of group.rows) {
    for (const arm of row.arms) if (arm.id !== 'ergodis' && !arm.self && !families.includes(solverFamily(arm))) families.push(solverFamily(arm));
    const best = compareRow(row).best;
    if (best) bestCount.set(solverFamily(best), (bestCount.get(solverFamily(best)) ?? 0) + 1);
  }
  const rival = group.rival ?? [...bestCount].sort((a, b) => b[1] - a[1])[0]?.[0] ?? families[0];
  // Within a family the first completed variant is filled, later ones hollow.
  const variants = new Map();
  for (const row of group.rows) for (const arm of row.arms) if (measured(arm) && arm.id !== 'ergodis') {
    const f = solverFamily(arm), list = variants.get(f) ?? [];
    if (!list.includes(arm.label)) variants.set(f, [...list, arm.label].sort((a, b) => multi({label: a}) - multi({label: b})));
  }
  const of = arm => arm.id === 'ergodis'
    ? {shape: 'circle', colour: 'var(--bx-ergodis)', hollow: false}
    : {shape: SHAPES[families.indexOf(solverFamily(arm)) % SHAPES.length], colour: solverFamily(arm) === rival ? 'var(--bx-rival)' : 'var(--bx-other)', hollow: arm.published || (variants.get(solverFamily(arm)) ?? []).indexOf(arm.label) > 0};
  return of;
}

// ---------------------------------------------------------------------------
// The dot chart: one row per input, competitor time divided by Ergodis time
// on a log axis, so a mark right of the Ergodis line is a solver slower than
// Ergodis and a mark left of it is faster.

// A row of published times states their ratio, not a verdict.
function annotation(c, group) {
  if (group?.published) return measured(c.ours) ? [rel(c.row.arms.find(a => a.published).ms / c.ours.ms), 'published ÷ Ergodis'] : ['–', ''];
  const vs = c.best ? escape(solverFamily(c.best)) : '';
  switch (c.outcome) {
    case 'win': return [`${formatRatio(c.ratio)} faster`, `than ${vs}`];
    case 'loss': return [`${formatRatio(c.ratio)} slower`, `than ${vs}`];
    case 'level': return ['level', `with ${vs}`];
    case 'only': return ['only Ergodis', 'finished'];
    case 'behind': return c.ours?.status === 'refused' ? ['Ergodis', 'refused'] : ['Ergodis', 'did not finish'];
    default: return ['no solver', 'proved it all'];
  }
}

// ---------------------------------------------------------------------------
// Per-file spread of an aggregated row: the primary competitor's time on each
// file, relative to Ergodis's on the same file (or measured, in time mode),
// over the files whose Ergodis time the row's mean uses. A competitor reading
// below its clock resolution gives only an upper bound, and one at the time
// limit only a lower bound; those files are drawn as bound marks and kept out
// of the quantiles. Files Ergodis did not decide, and competitor results with
// neither a time nor a bound, are counted, not drawn.

const DOT_LIMIT = 36, BAND_MIN = 5;
function quantile(sorted, q) {
  const at = (sorted.length - 1) * q, i = Math.floor(at), f = at - i;
  return i + 1 < sorted.length ? sorted[i] + f * (sorted[i + 1] - sorted[i]) : sorted[i];
}
// Computed once per row and mode: drawing, the axis range, the summary and
// the table all read the same result.
const distributions = new WeakMap();
function distribution(row, time) {
  const pf = row.perFile;
  if (!pf) return null;
  const cached = distributions.get(row) ?? {};
  if (!(time in cached)) { cached[time] = spreadOf(pf, time); distributions.set(row, cached); }
  return cached[time];
}
function spreadOf(pf, time) {
  if (pf.penalty_ms > 0) return time ? par2Lane(pf, 'rival') : par2Ratios(pf);
  const points = [], upper = [], lower = [];
  let ergodisOff = 0, rivalOff = 0;
  for (const f of pf.files) {
    if (!(f.ergodis.ms > 0)) { ergodisOff++; continue; }
    const scale = time ? 1 : f.ergodis.ms, r = f.rival;
    if (r.ms > 0) points.push({f, v: r.ms / scale});
    else if (r.at_most_ms > 0) upper.push({f, v: r.at_most_ms / scale});
    else if (r.at_least_ms > 0) lower.push({f, v: r.at_least_ms / scale});
    else rivalOff++;
  }
  return {arm: pf.arm, name: pf.name, total: pf.files.length, points, upper, lower, ergodisOff, rivalOff,
    ...quantiles(points), dots: pf.files.length <= DOT_LIMIT};
}
// Quantiles of the logarithms, matching the log axis and the geometric mean,
// and whether there are enough points for a band.
function quantiles(points) {
  const logs = points.map(p => Math.log(p.v)).sort((a, b) => a - b);
  const q = logs.length ? Object.fromEntries([['p10', .1], ['p25', .25], ['p50', .5], ['p75', .75], ['p90', .9]].map(([k, v]) => [k, Math.exp(quantile(logs, v))])) : null;
  return {q, band: logs.length >= BAND_MIN};
}
// Penalized-average (PAR-2) rows. The row's value is the arithmetic mean of
// per-file PAR-2 values: a file's time when decided, the penalty otherwise.
// A penalty is not a time, so bands and quantiles cover decided files only,
// and penalized files are counted and drawn as one penalty mark per lane in
// time mode. In relative mode a file decided by one side only gives a bound
// against the time limit: at most the competitor's time over the limit
// where only it decided, at least the limit over Ergodis's time where only
// Ergodis did. A file neither decided has no ratio and is counted.
function par2Ratios(pf) {
  const points = [], upper = [], lower = [];
  let neither = 0;
  for (const f of pf.files) {
    const e = f.ergodis.ms > 0, r = f.rival.ms > 0;
    if (e && r) points.push({f, v: f.rival.ms / f.ergodis.ms});
    else if (e) lower.push({f, v: pf.limit_ms / f.ergodis.ms});
    else if (r) upper.push({f, v: f.rival.ms / pf.limit_ms});
    else neither++;
  }
  return {arm: pf.arm, name: pf.name, total: pf.files.length, points, upper, lower, ergodisOff: 0, rivalOff: 0, neither,
    par2: true, ...quantiles(points), dots: pf.files.length <= DOT_LIMIT};
}
// One side's own per-file times on a PAR-2 row, with its penalized files counted.
function par2Lane(pf, side) {
  const points = pf.files.filter(f => f[side].ms > 0).map(f => ({f, v: f[side].ms}));
  return {arm: side === 'ergodis' ? 'ergodis' : pf.arm, name: side === 'ergodis' ? 'Ergodis' : pf.name, total: pf.files.length,
    points, upper: [], lower: [], penalty: pf.files.length - points.length, penaltyMs: pf.penalty_ms, par2: true,
    ...quantiles(points), dots: pf.files.length <= DOT_LIMIT};
}
// In time mode, Ergodis's own per-file times over the files it decided, with
// the same quantile and dot rules; the files it did not decide are counted.
const ergodisSpreads = new WeakMap();
function ergodisSpread(row) {
  const pf = row.perFile;
  if (!pf) return null;
  if (!ergodisSpreads.has(row) && pf.penalty_ms > 0) ergodisSpreads.set(row, par2Lane(pf, 'ergodis'));
  if (!ergodisSpreads.has(row)) {
    const points = pf.files.filter(f => f.ergodis.ms > 0).map(f => ({f, v: f.ergodis.ms}));
    ergodisSpreads.set(row, {arm: 'ergodis', name: 'Ergodis', total: pf.files.length, points, upper: [], lower: [],
      off: pf.files.length - points.length, ...quantiles(points), dots: pf.files.length <= DOT_LIMIT});
  }
  return ergodisSpreads.get(row);
}
// The spreads a row draws in a mode, lane by lane: in time mode Ergodis's
// first, then the competitor's; in relative mode the competitor's ratios only.
const laneSpreads = (row, time) => !row.perFile ? [] : time ? [ergodisSpread(row), distribution(row, true)] : [distribution(row, false)];
// The values a row's spread draws, so the axis covers them.
const spreadValues = d => !d ? [] : [...(d.band ? [d.q.p10, d.q.p90] : []), ...(d.dots ? [...d.points, ...d.upper, ...d.lower].map(p => p.v) : []), ...(d.penalty ? [d.penaltyMs] : [])];

// The spread sits in lanes below the row's centreline, which keeps only the
// mean marks and their interval whiskers: the band first, the dots below it.
const BAND_LANE = 13, DOT_LANE = 23;
function spreadSvg(d, x, y, colour) {
  if (!d) return '';
  let out = '';
  const who = d.arm === 'ergodis' ? 'ergodis' : 'rival';
  if (d.band) {
    const by = y + BAND_LANE;
    out += `<g class="dist-band ${who}" fill="${colour}"><rect class="dist-outer" x="${x(d.q.p10)}" y="${by - 1}" width="${Math.max(1, x(d.q.p90) - x(d.q.p10))}" height="2"/>`
      + `<rect class="dist-inner" x="${x(d.q.p25)}" y="${by - 3.5}" width="${Math.max(1, x(d.q.p75) - x(d.q.p25))}" height="7" rx="2"/>`
      + `<line class="dist-median" x1="${x(d.q.p50)}" x2="${x(d.q.p50)}" y1="${by - 5}" y2="${by + 5}" stroke="${colour}"/></g>`;
  }
  if (d.dots) {
    const sy = y + DOT_LANE;
    out += `<g class="dist-dots ${who}" fill="${colour}" stroke="${colour}">`
      + d.points.map(p => `<circle cx="${x(p.v)}" cy="${sy}" r="2.2"/>`).join('')
      // Chevrons point the way the true value lies: left for "at most", right for "at least".
      + d.upper.map(p => chevron(x(p.v), sy, -1)).join('')
      + d.lower.map(p => chevron(x(p.v), sy, 1)).join('')
      + '</g>';
  }
  // Penalized files: one square at the penalty, with their count beside it.
  if (d.penalty) {
    const px = x(d.penaltyMs), py = y + BAND_LANE;
    out += `<g class="dist-penalty ${who}"><rect x="${px - 3.5}" y="${py - 3.5}" width="7" height="7" fill="${colour}"/><text x="${px - 8}" y="${py + 4.5}" text-anchor="end">${d.penalty}</text></g>`;
  }
  return out;
}
// A bound mark with its tip at `cx`, pointing right (dir 1) or left (-1).
const chevron = (cx, cy, dir) => `<path class="dist-bound" d="M${cx - dir * 4.5},${cy - 5}L${cx},${cy}L${cx - dir * 4.5},${cy + 5}"/>`;

// Text measurement for chart layout, in the fonts bench.css sets on each part.
const brush = document.createElement('canvas').getContext('2d');
const textWidth = (text, font) => { brush.font = font; return brush.measureText(text).width; };
function fonts() {
  const root = getComputedStyle(document.documentElement), serif = root.getPropertyValue('--c-font'), mono = root.getPropertyValue('--c-mono');
  const size = name => root.getPropertyValue(`--c-fs-${name}`);
  return {label: `${size('small')} ${serif}`, result: `600 ${size('small')} ${serif}`, sub: `${size('meta')} ${serif}`, tick: `${size('label')} ${mono}`};
}
// Text broken at spaces into at most two lines of `room` pixels; the second
// ends in an ellipsis where the text is longer still.
function wrapText(text, room, font) {
  if (textWidth(text, font) <= room) return [text];
  const words = text.split(' ');
  let first = words.shift();
  while (words.length && textWidth(`${first} ${words[0]}`, font) <= room) first += ` ${words.shift()}`;
  let rest = words.join(' ');
  if (rest && textWidth(rest, font) > room) { while (textWidth(`${rest}…`, font) > room) rest = rest.slice(0, -1); rest += '…'; }
  return [first, rest].filter(Boolean);
}

function dotChart(group, width, mode = 'relative') {
  const time = mode === 'time';
  const style = styles(group);
  const W = Math.max(240, Math.min(1280, width)), narrow = W < 640;
  const arms = [...new Map(group.rows.flatMap(r => r.arms).filter(a => !a.self && measured(a)).map(a => [a.label, a])).values()]
    .sort((a, b) => (b.id === 'ergodis') - (a.id === 'ergodis'));
  // Relative: each time divided by Ergodis's on the same input. Time: measured times.
  const values = time ? [] : [1];
  for (const row of group.rows) {
    const ours = row.arms.find(a => a.id === 'ergodis');
    if (!time && !measured(ours)) continue;
    const scale = time ? 1 : ours.ms;
    for (const a of row.arms) if (measured(a) && !a.self) values.push(a.ms / scale, ...(a.interval ?? []).map(v => v / scale));
    for (const d of laneSpreads(row, time)) values.push(...spreadValues(d));
  }
  if (!values.length) values.push(1);
  let lo = Math.floor(Math.log10(Math.min(...values))), hi = Math.ceil(Math.log10(Math.max(...values)));
  if (!time) { lo = Math.min(-1, lo); hi = Math.max(1, hi); } else if (hi <= lo) hi = lo + 1;
  const verdicts = group.rows.map(row => { const c = compareRow(row); return {c, ann: annotation({...c, row}, group)}; });
  // Text is measured, so labels wrap or clear each other at any width. Wide
  // charts are ruled rows: label, plot, result. Narrow ones stack the label
  // and the result above a full-width plot.
  const type = fonts();
  const A = narrow ? 0 : 20 + Math.ceil(Math.max(...verdicts.map(v => Math.max(textWidth(v.ann[0], type.result), textWidth(v.ann[1], type.sub)))));
  const room = narrow ? W : Math.min(W * .36, Math.ceil(Math.max(...group.rows.map(r => textWidth(r.human, type.label)))));
  const labels = group.rows.map(r => wrapText(r.human, room, type.label));
  const tick = v => time ? formatMs(v) : rel(v);
  const ticks = Array.from({length: hi - lo + 1}, (_, i) => 10 ** (lo + i));
  const tickRoom = Math.max(...ticks.map(v => textWidth(tick(v), type.tick)));
  const L = narrow ? Math.ceil(tickRoom / 2) : room + 24 + Math.ceil(tickRoom / 2), R = W - Math.max(A, Math.ceil(tickRoom / 2));
  const x = v => L + (Math.log10(v) - lo) / (hi - lo) * (R - L);
  // Rows with a per-file spread need room for its lanes below the centreline;
  // time mode adds Ergodis's lane, as tall as the group's lanes need.
  const spreads = group.rows.some(r => r.perFile), dotted = group.rows.some(r => r.perFile && r.perFile.files.length <= DOT_LIMIT);
  const lane = dotted ? 21 : 12, below = spreads ? (dotted ? 33 : 24) + (time ? lane : 0) : narrow ? 16 : 21;
  // The centreline's depth in each row: under its label and result where they stack.
  // A result too long for one line of a small phone takes two.
  const split = verdicts.map(({ann: [a1, a2]}) => narrow && textWidth(`${a1} `, type.result) + textWidth(a2, type.sub) > W);
  const above = labels.map((l, i) => narrow ? 18 + (l.length + split[i]) * 18 + 17 : 21);
  const top = 1, tops = [top];
  for (const depth of above) tops.push(tops.at(-1) + depth + below);
  // A phone may need two lines for the axis caption.
  const caption = wrapText(`${time ? 'measured time, log scale' : 'time relative to Ergodis, log scale'} · ${group.published ? 'left is lower; not ranked' : 'left is faster'}`, W, type.sub);
  const bottom = tops.at(-1), H = bottom + 50 + (caption.length - 1) * 18;
  const every = Math.max(1, Math.ceil((tickRoom + 12) / ((R - L) / (hi - lo))));
  // Narrow charts break the grid at each row's text.
  const spans = narrow ? above.map((depth, i) => [tops[i] + depth - 11, tops[i + 1]]) : [[top, bottom]];
  const rules = tops.map(y => `<line class="rule" x1="0" x2="${W}" y1="${y}" y2="${y}"/>`).join('');
  const grid = rules + ticks.map((v, i) => spans.map(([y1, y2]) => `<line x1="${x(v)}" x2="${x(v)}" y1="${y1}" y2="${y2}" class="${!time && v === 1 ? 'one' : ''}"/>`).join('') + ((i + lo) % every === 0 ? `<text x="${x(v)}" y="${bottom + 19}" text-anchor="middle">${tick(v)}</text>` : '')).join('');
  const rows = group.rows.map((row, i) => {
    const {c, ann: [a1, a2]} = verdicts[i], y = tops[i] + above[i], text = labels[i];
    const first = narrow ? tops[i] + 18 : y + 5 - (text.length - 1) * 9;
    const label = `<text class="row-label" x="0" y="${first}"><title>${escape(row.human)}</title>${text.map((line, k) => `<tspan x="0" y="${first + k * 18}">${escape(line)}</tspan>`).join('')}</text>`;
    const ann = narrow ? `<text class="ann" x="0" y="${first + text.length * 18}">${a1} <tspan class="ann-sub"${split[i] ? ' x="0" dy="18"' : ''}>${a2}</tspan></text>`
      : `<text class="ann" x="${W}" y="${y - 3}" text-anchor="end">${a1}</text><text class="ann-sub" x="${W}" y="${y + 12}" text-anchor="end">${a2}</text>`;
    const ours = c.ours;
    if (!time && !measured(ours)) return `<g class="bench-row" data-row="${i}">${label}${ann}</g>`;
    const scale = time ? 1 : ours.ms;
    const spread = distribution(row, time), rivalArm = spread && row.arms.find(a => a.id === spread.arm);
    const dist = spread && rivalArm ? laneSpreads(row, time).map((d, k) => spreadSvg(d, x, y + k * lane, style(row.arms.find(a => a.id === d.arm)).colour)).join('') : '';
    // The whole row is one target for its per-file summary and table; the
    // mark targets drawn after it keep their own tooltips.
    const hit = spread && rivalArm ? `<rect class="row-hit" x="0" y="${tops[i]}" width="${W}" height="${tops[i + 1] - tops[i]}" fill="transparent" tabindex="0" role="button" aria-expanded="false" data-row="${i}" aria-label="${escape(`${row.human}: per-file summary against ${spread.name}. Show every file`)}"/>` : '';
    const marks = row.arms.filter(a => measured(a) && !a.self).sort((a, b) => (a.id === 'ergodis') - (b.id === 'ergodis')).map(a => {
      const v = a.ms / scale, st = style(a), cx = x(v);
      const whisker = a.interval && (time || a.id !== 'ergodis') ? `<line class="whisker" x1="${x(a.interval[0] / scale)}" x2="${x(a.interval[1] / scale)}" y1="${y}" y2="${y}" stroke="${st.colour}"/>` : '';
      const ratio = a.id === 'ergodis' || !measured(ours) ? '' : a.published ? `Published time ÷ Ergodis time: ${rel(a.ms / ours.ms)}, not ranked`
        : a.ms > ours.ms ? `Ergodis ${formatRatio(a.ms / ours.ms)} faster` : `${formatRatio(ours.ms / a.ms)} faster than Ergodis`;
      const range = a.interval ? `${group.interval === 'observed range' ? 'Observed range' : '95% interval'} ${formatMs(a.interval[0])}–${formatMs(a.interval[1])}` : '';
      return `${whisker}${mark(st.shape, cx, y, st.colour, st.hollow)}<circle class="chart-hit" cx="${cx}" cy="${y}" r="12" fill="transparent" tabindex="0" role="img" data-solver="${escape(a.label)}" data-time="${escape(formatMs(a.ms))}" data-stat="${group.statistic}" data-ratio="${escape(ratio)}" data-input="${escape(row.human)}" data-range="${escape(range)}" aria-label="${escape(`${row.human}: ${a.label} ${formatMs(a.ms)}${ratio ? `, ${ratio}` : ''}`)}"/>`;
    }).join('');
    // Everything in the row's group belongs to the row, so hovering or
    // clicking its label, band or dots reaches the row's summary and table.
    return `<g class="bench-row" data-row="${i}">${hit}${label}${ann}${dist}${marks}</g>`;
  }).join('');
  let legendItems;
  if (arms.length <= 6) {
    legendItems = arms.map(a => `<span>${markSvg(style(a))}${escape(a.label)}</span>`);
  } else {
    const byFamily = new Map();
    for (const a of arms) {
      const f = a.id === 'ergodis' ? 'Ergodis' : solverFamily(a);
      const entry = byFamily.get(f) ?? {arm: a, count: 0};
      entry.count++;
      byFamily.set(f, entry);
    }
    legendItems = [...byFamily].map(([family, {arm, count}]) => {
      const st = {...style(arm), hollow: false};
      const suffix = count > 1 ? ` (${count} settings)` : '';
      return `<span>${markSvg(st)}${escape(family)}${suffix}</span>`;
    });
    legendItems.push(`<span class="legend-hint">hover any mark for encoding &amp; budget</span>`);
  }
  const spreadRow = group.rows.find(r => r.perFile);
  if (spreadRow) {
    const c = style(spreadRow.arms.find(a => a.id === spreadRow.perFile.arm)).colour, e = 'var(--bx-ergodis)';
    const bandKey = colour => `<svg class="mark-key wide" viewBox="0 0 30 14" width="30" height="14" aria-hidden="true"><g fill="${colour}"><rect class="dist-outer" x="1" y="6" width="28" height="2"/><rect class="dist-inner" x="8" y="3" width="13" height="8" rx="2"/><line class="dist-median" x1="13" x2="13" y1="1" y2="13" stroke="${colour}"/></g></svg>`;
    // Lanes in drawing order: Ergodis's own times first in time mode.
    if (time) legendItems.push(`<span class="legend-spread">${bandKey(e)}Ergodis per file</span>`);
    const par2 = spreadRow.perFile.penalty_ms > 0, penalty = par2 ? formatMs(spreadRow.perFile.penalty_ms) : '';
    legendItems.push(`<span class="legend-spread">${bandKey(c)}${escape(spreadRow.perFile.name)} per ${par2 ? `file ${time ? 'it decides' : 'both decide'}` : 'file'}, spread</span>`);
    if (par2 && time) legendItems.push(`<span class="legend-spread"><svg class="mark-key" viewBox="0 0 14 14" width="14" height="14" aria-hidden="true"><rect x="3.5" y="3.5" width="7" height="7" fill="${c}"/></svg>not decided: counted at the ${penalty} penalty, with the number of files</span>`);
    // The chevron key appears only where some row has a file known only by a bound.
    const bounded = group.rows.some(r => { const d = distribution(r, time); return d?.upper?.length || d?.lower?.length; });
    if (dotted) legendItems.push(`<span class="legend-spread"><svg class="mark-key chevron-key${time ? ' two' : ''}" viewBox="0 0 ${time ? 25 : 18} 14" width="${time ? 25 : 18}" height="14" aria-hidden="true">${time ? `<g fill="${e}" class="dist-dots"><circle cx="3" cy="7" r="2.2"/></g>` : ''}<g fill="${c}" stroke="${c}" class="dist-dots"><circle cx="${time ? 10 : 3}" cy="7" r="2.2"/>${bounded ? chevron(time ? 17 : 10, 7, -1) : ''}</g></svg>${bounded ? 'one file, or a bound (‹ ›)' : 'one file'}</span>`);
  }
  const legend = `<div class="legend bench-legend">${legendItems.join('')}</div>`;
  const hint = spreadRow ? `<p class="axis-note">Select a row to see every file. ${hoverToggle()}</p>` : '';
  return `${legend}<svg viewBox="0 0 ${W} ${H}" role="group" aria-label="${escape(group.title)}: ${time ? "each solver's measured time" : "each solver's time relative to Ergodis"} on a log scale">${`<g class="grid">${grid}</g>`}${rows}<text class="axis-caption" text-anchor="end">${caption.map((line, i) => `<tspan x="${narrow ? W : R}" y="${bottom + 42 + i * 18}">${line}</tspan>`).join(' ')}</text></svg>${hint}<div class="comparison-tooltip" role="tooltip" hidden></div><div class="comparison-tooltip row-tip" role="tooltip" hidden></div>`;
}

// ---------------------------------------------------------------------------
// A row's per-file summary on hover or focus, and its table of every file on
// click or Enter. The table holds every value the summary shows.

// One ratio notation for axis ticks, summaries and tables: 3.4× above parity, 1/8.2 below.
// A ratio that rounds to one reads 1× on either side.
const rel = v => v >= 1 || formatRatio(1 / v) === '1×' ? formatRatio(Math.max(v, 1)) : `1/${formatRatio(1 / v).replace('×', '')}`;
const plural = (n, one, many = `${one}s`) => `${n.toLocaleString('en-US')} ${n === 1 ? one : many}`;

/** Per-file ratios sorted from most favourable to Ergodis to least, on a log
 * axis with a hairline at parity. Each file's mark follows its outcome under
 * the comparison's own rule: filled where Ergodis is faster, a ring where it
 * is slower, a dash where the two are level. */
function sparkline(d, colour, plain = false) {
  const pts = [...d.points].sort((a, b) => b.v - a.v);
  if (!pts.length) return '';
  const W = 290, H = 84, L = 56, R = 6, T = 7, B = 7;
  const lmax = Math.log10(Math.max(pts[0].v, 1)), lmin = Math.log10(Math.min(pts.at(-1).v, 1)), span = lmax - lmin || 1;
  const y = v => T + (lmax - Math.log10(v)) / span * (H - T - B);
  const step = (W - L - R) / pts.length, r = pts.length > 60 ? 1.7 : 2.5;
  const dots = pts.map((p, i) => {
    const cx = L + (i + .5) * step, cy = y(p.v);
    if (plain || p.f.outcome === 'win') return `<circle cx="${cx}" cy="${cy}" r="${r}" fill="${colour}"/>`;
    if (p.f.outcome === 'loss') return `<circle cx="${cx}" cy="${cy}" r="${r}" fill="var(--c-ground)" stroke="${colour}" stroke-width="1.2"/>`;
    return `<line class="spark-level" x1="${cx - r - 1}" x2="${cx + r + 1}" y1="${cy}" y2="${cy}" stroke="${colour}"/>`;
  }).join('');
  const labels = [[1, 'one'], [pts[0].v, 'end'], [pts.at(-1).v, 'end']].filter(([v], i) => i === 0 || Math.abs(y(v) - y(1)) > 11)
    .map(([v]) => `<text x="${L - 5}" y="${y(v) + 3.5}" text-anchor="end">${rel(v)}</text>`).join('');
  return `<svg class="spark" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" aria-hidden="true"><line class="spark-one" x1="${L}" x2="${W - R}" y1="${y(1)}" y2="${y(1)}"/>${labels}${dots}</svg>`;
}

const ERGODIS_STATUS = {refused: 'refused', timeout: 'did not finish', finding: 'had a finding', unconfirmed: 'was not confirmed by its checked run',
  rejected: 'had a certificate rejected', crash: 'crashed', untimed: 'returned no time', 'not run': 'was not run', 'no-check-sat': 'had no query to answer'};
// Why a file was not decided, as a table cell says it beside its penalty.
const STATUS_WORDS = {refused: 'refused', timeout: 'timed out', finding: 'finding', unconfirmed: 'not confirmed', rejected: 'rejected', crash: 'crashed', untimed: 'no time', 'not run': 'not run'};
const ergodisStatus = status => `Ergodis ${ERGODIS_STATUS[status] ?? status}`;
function rowTip(group, row, style, mode) {
  const d = distribution(row, false), arm = row.arms.find(a => a.id === d.arm), name = d.name;
  const outcomes = {win: 0, loss: 0, level: 0};
  for (const f of row.perFile.files) if (f.outcome in outcomes) outcomes[f.outcome]++;
  const sorted = d.points.map(p => p.v).sort((a, b) => a - b);
  const lines = [];
  // Quartiles of fewer files than the band needs would mislead; list the ratios instead.
  if (d.band) lines.push(`${plural(d.points.length, 'file')} with a ratio: median ${rel(d.q.p50)}, quartiles ${rel(d.q.p25)} to ${rel(d.q.p75)}, range ${rel(sorted[0])} to ${rel(sorted.at(-1))}.`);
  else if (sorted.length) lines.push(`${plural(sorted.length, 'file')} with a ratio: ${sorted.map(rel).join(', ')}.`);
  if (group.published) lines.push(`Frobenius’s published time is lower on ${d.points.filter(p => p.v < 1).length} of these files; not ranked, because the hosts and clocks differ.`);
  else lines.push(`Ergodis is faster on ${outcomes.win}, slower on ${outcomes.loss} and level on ${outcomes.level}.`);
  // Time mode draws each solver's own per-file times; give their medians, with quartiles where a band is drawn.
  if (mode === 'time') {
    const times = [ergodisSpread(row), distribution(row, true)].filter(t => t.q)
      .map(t => `${t.name} ${formatMs(t.q.p50)}${t.band ? ` (quartiles ${formatMs(t.q.p25)} to ${formatMs(t.q.p75)})` : ''}`);
    if (times.length) lines.push(`Median time per file${d.par2 ? ', decided files only' : ''}: ${times.join('; ')}.`);
  }
  if (d.par2) {
    const pf = row.perFile, penalty = formatMs(pf.penalty_ms), limit = formatMs(pf.limit_ms);
    const [ep, rp] = [ergodisSpread(row).penalty, distribution(row, true).penalty];
    lines.push(ep || rp ? `Not decided, so counted at the ${penalty} penalty: ${plural(ep, 'file')} for Ergodis, ${plural(rp, 'file')} for ${name}.` : 'Both decided every file, so no penalty enters this row.');
    if (d.upper.length) lines.push(`${plural(d.upper.length, 'file')} decided by ${name} only: the ratio is at most its time over the ${limit} limit.`);
    if (d.lower.length) lines.push(`${plural(d.lower.length, 'file')} decided by Ergodis only: the ratio is at least about the ${limit} limit over Ergodis’s time.`);
    if (d.neither) lines.push(`${plural(d.neither, 'file')} decided by neither: no ratio.`);
    lines.push(`The row’s marks are arithmetic means of per-file PAR-2 values, each undecided file counted at ${penalty}; bands and quartiles cover decided files only.`);
  }
  if (!d.par2 && d.upper.length) lines.push(`${plural(d.upper.length, 'file')} with only an upper bound: the clock of ${name} reads 0.00 s.`);
  if (!d.par2 && d.lower.length) lines.push(`${plural(d.lower.length, 'file')} with only a lower bound: ${name} reached the ${group.limit} wall-clock limit, so its time is at least about ${group.limit}.`);
  const off = new Map();
  if (!d.par2) for (const f of row.perFile.files) if (!(f.ergodis.ms > 0)) off.set(f.ergodis.status, (off.get(f.ergodis.status) ?? 0) + 1);
  for (const [status, n] of off) lines.push(`${ergodisStatus(status)} on ${plural(n, 'file')}, not drawn.`);
  if (d.rivalOff) lines.push(`${name} has no time or bound on ${plural(d.rivalOff, 'file')}, not drawn.`);
  const spark = sparkline(d, style(arm).colour, Boolean(group.published));
  const key = group.published ? 'Each dot is one file: above the line the Ergodis time is lower, below it Frobenius’s published time.' : `Filled: Ergodis faster · ring: ${escape(name)} faster · dash: level, where the round times overlap`;
  const plot = spark ? `<div class="tooltip-input">Each file’s time for ${escape(name)} relative to Ergodis, log scale</div>${spark}<p class="spark-key">${key}</p>` : `<div class="tooltip-input">No file has a ratio against ${escape(name)}.</div>`;
  return `<strong class="tooltip-solver">${escape(row.human)}</strong>${plot}${lines.map(l => `<small>${escape(l)}</small>`).join('')}<small class="spark-hint">Click the row or press Enter to open or close its table of every file.</small>`;
}

function fileTable(group, row) {
  const d = distribution(row, false), name = d.name;
  const value = new Map([...d.points.map(p => [p.f, ['', p.v]]), ...d.upper.map(p => [p.f, ['≤ ', p.v]]), ...d.lower.map(p => [p.f, ['≥ ~', p.v]])]);
  const files = [...row.perFile.files].sort((a, b) => (value.get(b)?.[1] ?? -Infinity) - (value.get(a)?.[1] ?? -Infinity) || a.file.localeCompare(b.file));
  const pen = row.perFile.penalty_ms;
  const time = e => e.ms > 0 ? formatMs(e.ms) : pen ? `penalty ${formatMs(pen)} (${STATUS_WORDS[e.status] ?? e.status})` : e.status === 'below-resolution' ? `reads 0.00 s (at most ${formatMs(e.at_most_ms)})` : e.status === 'timeout' ? `timed out at the ${group.limit} wall-clock limit` : e.status;
  const result = f => group.published ? (!(f.rival.ms > 0) ? '–' : f.rival.ms < f.ergodis.ms ? `${name} time lower` : 'Ergodis time lower')
    : f.outcome === 'win' ? 'Ergodis faster' : f.outcome === 'loss' ? `${name} faster` : f.outcome === 'level' ? 'level' : !(f.ergodis.ms > 0) ? ergodisStatus(f.ergodis.status) : f.rival.status === 'below-resolution' ? 'not ranked: below the clock' : '–';
  const body = files.map(f => { const v = value.get(f); return `<tr><th scope="row">${escape(f.file)}</th><td class="num">${escape(time(f.ergodis))}</td><td class="num">${escape(time(f.rival))}</td><td class="num">${v ? escape(v[0] + rel(v[1])) : '–'}</td><td>${escape(result(f))}</td></tr>`; }).join('');
  return `<div class="per-file-head"><h4>Every file: ${escape(row.human)}</h4><button type="button" class="per-file-close">Close</button></div>`
    + (pen ? `<p class="axis-note">PAR-2 value: a file’s time when decided, else the ${escape(formatMs(pen))} penalty. Ratios use decided times only; a file decided by one side gives a bound against the ${escape(formatMs(row.perFile.limit_ms))} limit.</p>` : '')
    + (group.published ? `<p class="axis-note">Ratio: the time published for Frobenius, from another machine and clock, divided by Ergodis’s time. Not ranked.</p>` : '')
    + (group.published ? '' : `<p class="axis-note">Ratio: the time of ${escape(name)} divided by Ergodis’s time. ≤ marks an upper bound, and ≥ ~ an approximate lower bound for a run stopped at the time limit.</p>`)
    + `<div class="table-scroll per-file-scroll"><table class="bench-table"><thead><tr><th scope="col">File</th><th scope="col" class="num">Ergodis</th><th scope="col" class="num">${escape(name)}</th><th scope="col" class="num">Ratio</th><th scope="col">Result</th></tr></thead><tbody>${body}</tbody></table></div>`;
}

// The row summary follows the pointer only when the reader turns it on: on a
// phone, hover-driven popups open under the finger while scrolling.
const HOVER_KEY = 'ergodis.benchmarks.rowSummaryOnHover';
let hoverSummary = (() => { try { return localStorage.getItem(HOVER_KEY) === 'on'; } catch { return false; } })();
const hoverToggle = () => `<button type="button" class="hover-toggle" aria-pressed="${hoverSummary}">Summary on hover</button>`;
function setHoverSummary(on) {
  hoverSummary = on;
  try { localStorage.setItem(HOVER_KEY, on ? 'on' : 'off'); } catch { /* storage unavailable: the choice lasts for this page */ }
  for (const b of document.querySelectorAll('.hover-toggle')) b.setAttribute('aria-pressed', String(on));
  if (!on) for (const tip of document.querySelectorAll('.row-tip')) tip.hidden = true;
}

function bindRows(chart, group) {
  const svg = chart.querySelector(':scope > svg'), tip = chart.querySelector('.row-tip'), panel = document.getElementById(`pf-${group.anchor}`);
  if (!svg || !tip || !panel || !svg.querySelector('.row-hit')) return;
  const style = styles(group);
  let hideTimer;
  const hide = () => { clearTimeout(hideTimer); tip.hidden = true; };
  const show = (hit, event) => {
    clearTimeout(hideTimer);
    if (tip.hidden || tip.dataset.row !== hit.dataset.row) { tip.innerHTML = rowTip(group, group.rows[+hit.dataset.row], style, chart.dataset.mode); tip.dataset.row = hit.dataset.row; }
    tip.hidden = false;
    const box = hit.getBoundingClientRect();
    const [left, top] = event?.clientX ? [event.clientX + 16, event.clientY + 16] : [box.left + box.width * .4, box.bottom + 6];
    tip.style.left = `${Math.max(8, Math.min(innerWidth - tip.offsetWidth - 8, left))}px`;
    tip.style.top = `${Math.max(8, top + tip.offsetHeight > innerHeight - 8 ? (event?.clientY ?? box.top) - tip.offsetHeight - 12 : top)}px`;
  };
  // A row's target, from any element drawn in the row: its label, band, dots or the target itself.
  const rowOf = target => { const row = target.closest?.('[data-row]'); return row && svg.querySelector(`.row-hit[data-row="${row.dataset.row}"]`); };
  const pointer = event => {
    if (!hoverSummary) return;
    if (event.target.closest('.chart-hit')) return hide();
    const hit = rowOf(event.target);
    if (hit) show(hit, event); else hide();
  };
  const sync = () => {
    for (const h of svg.querySelectorAll('.row-hit')) {
      const open = !panel.hidden && panel.dataset.row === h.dataset.row;
      h.setAttribute('aria-expanded', String(open)); h.setAttribute('aria-controls', panel.id); h.classList.toggle('selected', open);
    }
  };
  const toggle = hit => {
    if (!panel.hidden && panel.dataset.row === hit.dataset.row) { panel.hidden = true; delete panel.dataset.row; }
    else { panel.innerHTML = fileTable(group, group.rows[+hit.dataset.row]); panel.hidden = false; panel.dataset.row = hit.dataset.row; }
    sync();
  };
  svg.addEventListener('pointermove', pointer);
  svg.addEventListener('pointerover', pointer);
  svg.addEventListener('pointerleave', () => { if (hoverSummary) hideTimer = setTimeout(hide, 120); });
  svg.addEventListener('focusin', event => { const hit = event.target.closest('.row-hit'); if (hit) show(hit); else hide(); });
  svg.addEventListener('focusout', hide);
  // A click opens the row's table and its summary beside the pointer; a second click closes both.
  svg.addEventListener('click', event => {
    if (event.target.closest('.chart-hit')) return;
    const hit = rowOf(event.target);
    if (!hit) return hide();
    toggle(hit);
    if (panel.hidden) hide(); else show(hit, event);
  });
  svg.addEventListener('keydown', event => {
    const hit = event.target.closest?.('.row-hit');
    if (hit && (event.key === 'Enter' || event.key === ' ')) { event.preventDefault(); toggle(hit); }
    if (event.key === 'Escape') hide();
  });
  panel.onclick = event => {
    if (!event.target.closest('.per-file-close')) return;
    const row = panel.dataset.row;
    panel.hidden = true; delete panel.dataset.row; sync();
    chart.querySelector(`.row-hit[data-row="${row}"]`)?.focus();
  };
  sync();
}

function renderTip(el, t) {
  const d = t.dataset;
  el.innerHTML = `<strong class="tooltip-solver">${escape(d.solver)}</strong><div class="tooltip-value"><b>${escape(d.time)}</b><span>${escape(d.stat)}</span></div>${d.ratio ? `<p class="tooltip-ratio">${escape(d.ratio)}</p>` : ''}<div class="tooltip-input">${escape(d.input)}</div>${d.range ? `<small>${escape(d.range)}</small>` : ''}`;
}

function table(group) {
  const nameOf = a => a.id === 'ergodis' ? 'Ergodis' : group.scaling ? a.label.replace(/, (one|two|four|eight|\w+) threads?$/, '') : a.label;
  const arms = [...new Set(group.rows.flatMap(r => r.arms.map(nameOf)))].sort((a, b) => (b === 'Ergodis') - (a === 'Ergodis'));
  const cell = (row, name) => {
    const a = row.arms.find(arm => nameOf(arm) === name);
    if (!a) return '<td>–</td>';
    if (measured(a)) return `<td class="num">${formatMs(a.ms)}${a.interval ? `<small>${formatMs(a.interval[0])}–${formatMs(a.interval[1])}</small>` : ''}${group.scaling && a.threads > 1 ? `<small>${spell(a.threads)} threads</small>` : ''}</td>`;
    return `<td class="status">${escape(a.budgets ? `${a.budgets[1]} of 16 budgets proved` : a.status === 'refused' ? 'refused (>64-bit)' : a.status === 'bounded' ? 'no optimum within limit' : a.status === 'timeout' ? 'time limit' : a.status === 'oom' ? 'out of memory' : String(a.status).startsWith('not run') ? 'not run' : a.status)}</td>`;
  };
  const verdict = (c, row) => annotation({...c, row}, group).join(' ');
  return `<div class="table-scroll"><table class="bench-table"><thead><tr><th>Input</th>${arms.map(n => `<th class="num">${escape(n)}</th>`).join('')}<th>Result</th></tr></thead><tbody>${group.rows.map(r => `<tr><td>${rowTitle(r.human)}</td>${arms.map(n => cell(r, n)).join('')}<td>${escape(verdict(compareRow(r), r))}</td></tr>`).join('')}</tbody></table></div>`;
}

// ---------------------------------------------------------------------------
// Scaling groups: time against input size for each engine, one panel per
// thread setting, drawn by the shared scaling chart. Every engine keeps one
// marker shape, so its line is known without its colour.

const SERIES = {
  one: [
    {key: 'ergodis', shape: 'circle', label: 'Ergodis', slot: 'x-erg'},
    {key: 'ergodis_proof', shape: 'ring', label: 'Ergodis with complete proofs', slot: 'x-erg', dash: 'dashdot', short: 'Ergodis + proofs'},
    {key: 'souffle_1', shape: 'square', label: 'Soufflé 2.5', slot: 'x-rival'},
    {key: 'duckdb_1', shape: 'triangle', label: 'DuckDB', slot: 'x-other'},
    {key: 'z3', shape: 'diamond', label: 'Z3 Datalog', slot: 'x-other', dash: 'dot'},
    {key: 'lower_bound', shape: 'cross', label: 'Hand-written C search, for reference', short: 'C search', muted: true, dash: 'dot'},
  ],
  best: [
    {key: 'ergodis_n', shape: 'circle', label: 'Ergodis', slot: 'x-erg'},
    {key: 'ergodis_proof_n', shape: 'ring', label: 'Ergodis with complete proofs', slot: 'x-erg', dash: 'dashdot', short: 'Ergodis + proofs'},
    {key: 'souffle_n', shape: 'square', label: 'Soufflé 2.5', slot: 'x-rival'},
    {key: 'duckdb_n', shape: 'triangle', label: 'DuckDB', slot: 'x-other'},
    {key: 'z3_n', shape: 'diamond', label: 'Z3 Datalog', slot: 'x-other', dash: 'dot'},
  ],
};

function drawScaling(el, group, mode = 'relative') {
  // The y-axis label sits in a caption above the plot, where it cannot be clipped.
  const caption = el.previousElementSibling?.classList.contains('axis-y') ? el.previousElementSibling : el.insertAdjacentElement('beforebegin', Object.assign(document.createElement('p'), {className: 'axis-y'}));
  caption.textContent = mode === 'relative' ? 'Relative to the fastest, log scale · lower is faster' : 'Time, log scale · lower is faster';
  const series = SERIES[group.panel].filter(s => group.rows.some(r => r.arms.some(a => a.key === s.key)));
  const relative = mode === 'relative';
  // Relative: each engine's time divided by the fastest engine's at that input.
  // Reference lines (a hand-written C search) are drawn but never the baseline.
  const fastest = r => Math.min(...r.arms.filter(a => series.some(s => s.key === a.key) && measured(a) && !a.reference).map(a => a.ms));
  const rows = group.rows.map(r => ({x: r.x, ...Object.fromEntries(series.map(s => {
    const a = r.arms.find(arm => arm.key === s.key);
    return [s.key, !a ? undefined : measured(a) ? (relative ? a.ms / fastest(r) : a.ms) : a.status === 'oom' ? 'out of memory' : String(a.status).startsWith('not run') ? 'not run' : 'time limit'];
  }))}));
  const ratioTick = v => v === 1 ? '1×' : v < 1 ? `1/${formatRatio(1 / v).replace('×', '')}` : formatRatio(v);
  drawChart(el, {
    // A phone has no room for names at the line ends; the legend carries them.
    rows, series, directLabels: el.clientWidth >= 500,
    ...(relative ? {yFormat: ratioTick, baseline: 1} : {}),
    label: `${group.title}, ${group.panelTitle.toLowerCase()}: time against input facts for ${series.map(s => s.label).join(', ')}`,
    valueFormat: (v, row, s) => {
      if (typeof v !== 'number') return String(v);
      const r = group.rows.find(gr => gr.x === row.x), a = r.arms.find(arm => arm.key === s.key);
      return `${relative ? `${formatRatio(v)} the fastest · ${formatMs(a.ms)}` : formatMs(v)}${a?.threads > 1 ? ` · ${spell(a.threads)} threads` : ''}`;
    },
  });
}

// ---------------------------------------------------------------------------

// Groups where a solver failed on inputs that another one finished, which the
// verdict against the fastest does not show. Elsewhere the verdict, the
// introduction or the table of times says it.
const UNFINISHED = new Set(['matched:root-certified-scheduling', 'matched:integer-gap-scheduling', 'matched:second-solve', 'capacity:selection']);
// Which solvers did not finish, under a group's verdict. A list too long for a
// line or two folds away under its first reason, worded as the short lines
// are: the solvers that reason names, then the reason.
function incomplete(fails, rows) {
  if (!fails.length) return '';
  const text = `${fails.join('. ')}.`, first = text.length > 320 && /^([^:]+): ([^;:.]+);/.exec(text);
  if (!first) return `<p class="bench-incomplete">${escape(text)}</p>`;
  const solvers = [...new Set(rows.flatMap(r => r.arms).filter(a => !measured(a)).map(solverFamily))].filter(f => first[1].includes(f));
  return `<details class="more bench-incomplete"><summary>${escape(`${list(solvers)}: ${first[2]}`)}</summary><p>${escape(text)}</p></details>`;
}

// What the figures in a group's table are.
function statistic(group) {
  if (group.statistic === 'PAR-2') return 'Average times, with each undecided formula counted as 20 s.';
  if (group.source === 'sat') return 'Geometric means over the formulas both solvers decide. Where the other solver decides none, the Ergodis time is a median.';
  const mean = group.statistic === 'mean' ? 'Geometric means' : 'Medians';
  return `${mean}${!group.interval ? '' : group.interval === 'observed range' ? ', with the lowest and highest time measured' : ', with 95% confidence intervals'}.`;
}

function groupSection(group, twin) {
  const about = ABOUT[group.key] ? `<p class="bench-about">${ABOUT[group.key]}</p>` : '';
  const times = `<details class="more method"><summary>All times</summary><p>${statistic(group)} <a href="${METHOD_PAGE}">How they were measured</a></p>${[group, twin].filter(Boolean).map(g => `${twin ? `<h4>${escape(g.panelTitle)}</h4>` : ''}${table(g)}`).join('')}</details>`;
  const title = `<h3>${markTerms(group.title, TITLE_TERMS[group.key], text => `<a href="#${escape(group.anchor)}">${escape(text)}</a>`)}</h3>`;
  if (group.scaling) {
    const lines = [group, twin].filter(Boolean).map(g => `<section class="bench-panel" data-panel="${escape(g.key)}"><h4>${escape(g.panelTitle)}</h4><p class="bench-verdict">${groupVerdict(g)}</p><div class="scaling"><div class="bench-plot"></div></div></section>`).join('');
    const certified = group.rows.map(withCertificate).filter(Boolean);
    const proofs = group.rows.map(withProofs).filter(Boolean), twinProofs = (twin?.rows ?? []).map(withProofs).filter(Boolean);
    const note = proofs.length ? `With a proof of every answer (the dashed line), Ergodis is faster ${winsAt(proofs)} on one thread${twinProofs.length ? ` and ${winsAt(twinProofs)} at the fastest thread counts` : ''}.`
      : certified.length ? `${group.family === 'datalog' ? 'Only Ergodis returns a certificate for the whole answer. ' : ''}With the time to build the certificate included, Ergodis is faster ${winsAt(certified)} on one thread.` : '';
    return `<article class="bench-group" id="${escape(group.anchor)}">${title}${about}${scaleToggle()}<div class="bench-panels" data-mode="relative">${lines}</div>${note ? `<p class="bench-proof">${note}</p>` : ''}${times}</article>`;
  }
  const fails = UNFINISHED.has(group.key) ? incompleteLine(group.rows, group) : [];
  return `<article class="bench-group${group.published ? ' bench-published' : ''}" id="${escape(group.anchor)}">${title}${about}<p class="bench-verdict">${group.published ? publishedVerdict(group) : groupVerdict(group)}</p>${incomplete(fails, group.rows)}${modeToggle()}<div class="bench-chart solver-comparison" data-key="${escape(group.key)}" data-mode="relative"></div>${group.rows.some(r => r.perFile) ? `<div class="per-file-panel" id="pf-${escape(group.anchor)}" hidden></div>` : ''}${times}</article>`;
}

function summary(shown) {
  const panels = shown.flatMap(([g, t]) => [g, t].filter(Boolean));
  const tally = {win: 0, loss: 0, level: 0, only: 0, behind: 0, none: 0};
  // Families measured both ways get a row per thread setting.
  const SPLIT = new Set(['datalog', 'access']);
  const threaded = g => g.key.endsWith('@threads') || g.key === 'matched:datalog-threads';
  const rowKey = g => SPLIT.has(g.family) ? `${g.family}:${threaded(g) ? 'threads' : 'one'}` : g.family;
  const rowOrder = FAMILIES.flatMap(f => SPLIT.has(f.id) ? [{id: f.id, f, title: f.title, parent: true}, {id: `${f.id}:one`, f, title: 'One thread', child: true}, {id: `${f.id}:threads`, f, title: 'With threads', child: true}] : [{id: f.id, f, title: f.title}]);
  const byFamily = new Map(rowOrder.map(r => [r.id, {...tally}]));
  const losses = [], levels = [], formulaLevels = new Map();
  const twins = new Map(shown.filter(([, t]) => t).map(([g, t]) => [g, t]));
  // The one-thread Datalog panel's threaded counterpart is its own group, matched by row label.
  const datalogOne = shown.find(([g]) => g.key === 'matched:datalog-z3')?.[0], datalogThreads = shown.find(([g]) => g.key === 'matched:datalog-threads')?.[0];
  if (datalogOne && datalogThreads) twins.set(datalogOne, {rows: datalogThreads.rows.map(r => ({...r, x: r.label}))});
  // How a one-thread loss fares with each engine at its fastest thread count.
  const withThreads = (g, row) => {
    if (threaded(g)) return '';
    const t = twins.get(g);
    if (!t) return g.family === 'datalog' ? ' Not yet measured with threads.' : '';
    const twinRow = t.rows.find(r => r.x === (g.scaling ? row.x : row.label));
    if (!twinRow) return '';
    const c = compareRow(twinRow);
    return c.outcome === 'win' ? ` With each engine at its fastest thread count, Ergodis is ${formatRatio(c.ratio)} faster.` : c.outcome === 'loss' ? ` With threads, ${escape(c.best.label)} is still ${formatRatio(c.ratio)} faster.` : c.outcome === 'level' ? ' With threads, the two are level.' : '';
  };
  // Formulas the structured SAT examples refuse are listed as one line per family, not one each.
  const refusedFormulas = new Map();
  for (const {g, r} of tallyResults(panels)) {
    tally[r.outcome]++; byFamily.get(rowKey(g))[r.outcome]++; if (SPLIT.has(g.family)) byFamily.get(g.family)[r.outcome]++;
    const where = g.tally ? FAMILIES.find(f => f.id === g.family).title : `${g.title}${g.scaling ? `, ${g.panelTitle.toLowerCase()}` : ''}`;
    if (r.refusedFormula) refusedFormulas.set(g, (refusedFormulas.get(g) ?? 0) + 1);
    else if (r.outcome === 'loss' || r.outcome === 'behind') losses.push({g, r, where});
    if (r.outcome === 'level') (g.tally ? formulaLevels.set(g, [...(formulaLevels.get(g) ?? []), r]) : levels.push({g, r, where}));
  }
  const total = Object.values(tally).reduce((a, b) => a + b, 0);
  const parts = [`faster on ${tally.win}`, tally.only && `the only solver to finish on ${tally.only}`, tally.level && `level on ${tally.level}`, `slower on ${tally.loss}`].filter(Boolean);
  const refusedTotal = [...refusedFormulas.values()].reduce((a, b) => a + b, 0);
  const allRefused = tallyResults(panels).every(({r}) => r.outcome !== 'behind' || r.ours?.status === 'refused');
  const rest = [tally.behind && `It ${allRefused ? 'refused' : 'refused or did not finish'} ${tally.behind}${refusedTotal ? `, of which ${refusedTotal} are SAT formulas of kinds it does not handle` : ''}.`,
    tally.none && `On ${spell(tally.none)}, no solver proved the full answer.`].filter(Boolean).join(' ');
  // SMT-LIB enters the table by family, which hides its losses on single formulas.
  const smt = panels.find(g => g.key === 'smt:qf-uflia' && g.decided), c = smt && smtCounts(smt);
  const single = c ? `<p>The table counts SMT-LIB by family. Formula by formula, Z3 is faster on ${c.loss} of the ${c.total} and decides ${c.timeouts + c.refused} that Ergodis does not.</p>` : '';
  const lead = `<div class="bench-lead"><p>Across ${total} comparisons, Ergodis is ${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}. ${rest}</p>${single}</div>`;
  const counting = `<p class="bench-counting" id="times"><a href="${METHOD_PAGE}">How the times were measured and counted</a></p>`;
  const rows = rowOrder.map(r => ({...r, t: byFamily.get(r.id)})).filter(({t}) => Object.values(t).some(Boolean));
  // Faster in green, only finisher in big bold green, level in blue, slower in red; zeros muted.
  // Losses and ties link to their lists below the charts.
  const LISTS = {loss: 'losses', level: 'levels'};
  const cell = (n, kind) => `<td class="num${n ? ` tally-${kind}` : ' tally-zero'}">${n && LISTS[kind] ? `<a href="#${LISTS[kind]}">${n}</a>` : n}</td>`;
  const tbl = `<div class="table-scroll"><table class="bench-table bench-tally"><thead><tr><th>Problem family</th><th class="num">Faster</th><th class="num">Only finisher</th><th class="num">Level</th><th class="num">Slower</th>${tally.behind ? '<th class="num">Refused</th>' : ''}</tr></thead><tbody>${rows.map(({f, t, title, child}) => `<tr${child ? ' class="tally-child"' : ''}><td>${child ? escape(title) : `<a href="#family-${f.id}">${escape(title)}</a>`}</td>${cell(t.win, 'win')}${cell(t.only, 'only')}${cell(t.level, 'level')}${cell(t.loss, 'loss')}${tally.behind ? cell(t.behind, 'loss') : ''}</tr>`).join('')}</tbody></table></div>`;
  // Descriptive row names read mid-sentence in lower case; benchmark family and
  // file names (SMT-LIB and SAT rows) are proper names and keep their case.
  const rowName = (g, human) => g.source === 'smt' || g.source === 'sat' ? human
    : human.charAt(0).toLowerCase() + human.slice(1);
  const item = ({g, r, where}, text, follow = '') => `<li>${text} ${g.scaling ? 'at' : 'on'} ${escape(rowName(g, r.row.human))} <a href="#${escape(g.tally ? `family-${g.family}` : g.anchor)}">(${escape(where)})</a>.${follow}</li>`;
  const familyLink = g => `<a href="#family-${g.family}">(${escape(FAMILIES.find(f => f.id === g.family).title)})</a>`;
  const refusedItems = [...refusedFormulas].map(([g, n]) => `<li>The structured SAT examples do not decide ${n} other formulas in the collections they draw from; each counts as refused ${familyLink(g)}.</li>`).join('');
  // Structured SAT formulas that are level: one line naming them.
  const formulaLevelItems = [...formulaLevels].map(([g, rs]) => {
    const wall = rs.every(r => r.clock === 'process wall');
    const top = Math.max(...rs.flatMap(r => [r.ours.ms, r.best.ms]));
    return `<li>${spell(rs.length).replace(/^./, c => c.toUpperCase())} structured SAT ${rs.length === 1 ? 'formula is' : 'formulas are'} level${wall ? ` by process wall time, each finishing within ${Math.ceil(top)} ms of launch` : ''}: ${rs.map(r => escape(r.row.human)).join(', ')} ${familyLink(g)}.</li>`;
  }).join('');
  const lossList = losses.length || refusedItems ? `<details class="more" id="losses"><summary>Where it loses</summary><ul class="bench-losses">${refusedItems}${losses.map(x => x.r.outcome === 'behind' ? item(x, `Ergodis ${x.r.ours?.status === 'refused' ? 'refused' : 'did not finish'} while ${escape(x.r.best.label)} took ${formatMs(x.r.best.ms)}`) : item(x, `${escape(x.r.best.label)}${x.r.best.label.includes(',') ? ',' : ''} is ${formatRatio(x.r.ratio)} faster`, withThreads(x.g, x.r.row))).join('')}</ul></details>` : '';
  const levelList = levels.length || formulaLevelItems ? `<details class="more" id="levels"><summary>Level within the measured spread</summary><ul class="bench-losses">${levels.map(x => item(x, `Ergodis and ${escape(x.r.best.label)}: ${formatMs(x.r.ours.ms)} against ${formatMs(x.r.best.ms)}`)).join('')}${formulaLevelItems}</ul></details>` : '';
  return {top: `<h2>Where Ergodis wins and where it loses</h2>${lead}${tbl}${counting}`, detail: `${proofSummary(panels)}${lossList}${levelList}`};
}

const modeToggle = () => `<div class="engine-mode chart-mode" role="radiogroup" aria-label="Chart scale"><button type="button" role="radio" data-mode="relative" aria-checked="true">Relative</button><button type="button" role="radio" data-mode="time" aria-checked="false">Time</button></div>`;
const scaleToggle = () => `<div class="engine-mode chart-mode" role="radiogroup" aria-label="Chart scale"><button type="button" role="radio" data-mode="relative" aria-checked="true">Relative to the fastest</button><button type="button" role="radio" data-mode="time" aria-checked="false">Time</button></div>`;

// A family's introduction: a paragraph or two, then any table.
function intro(id, groups) {
  const body = FAMILY_INTRO[id]?.(groups);
  return body ? `<div class="eg-fit"><div class="bench-intro">${body}</div></div>` : '';
}

async function main() {
  const all = await loadComparisons();
  const byKey = new Map(all.map(g => [g.key, g]));
  const shown = ORDER.filter(k => byKey.has(k)).map(k => [byKey.get(k), byKey.get(`${k}@threads`) ?? null]);
  const missing = ORDER.filter(k => !byKey.has(k));
  if (missing.length) console.warn('Benchmarks: comparison groups unavailable', missing);
  const overview = shown.length ? summary(shown) : {top: '<h2>Where Ergodis wins and where it loses</h2><p class="bench-loading">Comparison data is unavailable.</p>', detail: ''};
  document.getElementById('summary').innerHTML = overview.top;
  document.getElementById('summary-detail').innerHTML = overview.detail;
  const families = FAMILIES.filter(f => shown.some(([g]) => g.family === f.id));
  document.getElementById('toc').innerHTML = families.map(f => `<a href="#family-${f.id}">${escape(f.title)}</a>`).join('');
  document.getElementById('families').innerHTML = families.map(f => `<section class="part bench-family" id="family-${f.id}"><h2>${escape(f.title)}</h2>${intro(f.id, shown.filter(([g]) => g.family === f.id).map(([g]) => g))}${shown.filter(([g]) => g.family === f.id).map(([g, t]) => groupSection(g, t)).join('')}</section>`).join('');

  const charts = [...document.querySelectorAll('.bench-chart')];
  const draw = () => {
    for (const el of charts) {
      const g = byKey.get(el.dataset.key);
      el.innerHTML = dotChart(g, el.clientWidth, el.dataset.mode);
      bindChartTooltips(el, {tooltipFor: () => el.querySelector('.comparison-tooltip'), render: renderTip});
      bindRows(el, g);
    }
    for (const el of document.querySelectorAll('.bench-panel')) drawScaling(el.querySelector('.bench-plot'), byKey.get(el.dataset.panel), el.closest('.bench-panels')?.dataset.mode);
  };
  // Labels are laid out from measured text, so the fonts come first.
  const {label, result, tick} = fonts();
  await Promise.all([label, result, tick].map(f => document.fonts.load(f))).catch(() => {});
  draw();
  // Relative / Time: each toggle switches the chart right after it.
  // A summary opened by a click closes on scroll or on a click outside its rows.
  addEventListener('scroll', () => { if (!hoverSummary) for (const tip of document.querySelectorAll('.row-tip')) tip.hidden = true; }, {capture: true, passive: true});
  document.addEventListener('click', event => {
    if (!event.target.closest?.('.bench-chart svg [data-row]')) for (const tip of document.querySelectorAll('.row-tip')) tip.hidden = true;
    const h = event.target.closest('.hover-toggle');
    if (h) { setHoverSummary(h.getAttribute('aria-pressed') !== 'true'); return; }
    const b = event.target.closest('.chart-mode [data-mode]');
    if (!b) return;
    const toggle = b.parentElement, chart = toggle.nextElementSibling;
    for (const x of toggle.children) x.setAttribute('aria-checked', String(x === b));
    chart.dataset.mode = b.dataset.mode;
    if (chart.classList.contains('bench-panels')) {
      for (const el of chart.querySelectorAll('.bench-panel')) drawScaling(el.querySelector('.bench-plot'), byKey.get(el.dataset.panel), chart.dataset.mode);
      return;
    }
    if (chart.chartRedraw) { chart.chartRedraw(); return; }
    const g = byKey.get(chart.dataset.key);
    chart.innerHTML = dotChart(g, chart.clientWidth, chart.dataset.mode);
    bindChartTooltips(chart, {tooltipFor: () => chart.querySelector('.comparison-tooltip'), render: renderTip});
    bindRows(chart, g);
  });
  let width = document.getElementById('families').clientWidth, timer;
  new ResizeObserver(() => {
    const w = document.getElementById('families').clientWidth;
    if (w === width) return;
    width = w; clearTimeout(timer); timer = setTimeout(draw, 80);
  }).observe(document.getElementById('families'));
  // A link to a closed disclosure, or to something inside one, opens it.
  const reveal = () => {
    const target = location.hash && document.getElementById(decodeURIComponent(location.hash.slice(1)));
    if (!target) return;
    for (let d = target.closest('details'); d; d = d.parentElement?.closest('details')) d.open = true;
    target.scrollIntoView();
  };
  addEventListener('hashchange', reveal);
  // A repeated click leaves the hash as it is, so no hashchange follows.
  document.addEventListener('click', event => { if (event.target.closest?.('a[href^="#"]')?.hash === location.hash) reveal(); });
  reveal();
  document.body.dataset.ready = 'true';
}

main().catch(error => { console.error('Benchmarks failed to render', error); document.body.dataset.ready = 'error'; });
