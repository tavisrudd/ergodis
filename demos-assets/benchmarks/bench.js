// Benchmarks: every comparison from the maintained comparison data, grouped
// by problem family. Wins, losses and the summary are computed by the same
// functions the claim blocks use (kit/claims.js), from the rows each chart
// draws, so a verdict cannot disagree with the chart beside it.
import { BENCHMARK_ORDER as ORDER, FAMILIES, loadComparisons, compareRow, summariseGroup, tallyResults, groupVerdict, incompleteLine, solverFamily, measured, formatMs, formatRatio } from '/ergodis/demos-assets/kit/claims.js';
import { drawChart } from '/ergodis/core/scaling-chart.js';
import { bindChartTooltips } from '/ergodis/core/chart-tooltip.js';

const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const WORDS = ['no', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten', 'eleven', 'twelve'];
const spell = n => WORDS[n] ?? n.toLocaleString('en-US');

// Groups shown, in reading order within each family. The process-clock access
// scaling is superseded here by the operation-clock measurement of the same
// inputs; claim blocks can still cite it.

// The setup shared by the three structured SAT groups, one paragraph each.
const SAT_METHOD = [
  'Every distinct parity and clique formula that the two Ergodis examples decide in the SAT-benchmarks and sat-shortcut-challenge collections at pinned revisions: 71 formulas in 11 collections, three rotated rounds per file on one pinned CPU, 300 s wall limit, baselines at default options.',
  'Ergodis is timed inside its process from before the file read to the complete certificate in memory; there is no dense SAT certificate form, so its clock stops before JSON output. Each baseline reports its own process CPU time from process start, parsing included, to 10 ms.',
  'Times are geometric means over the files both decide whose baseline reading is not 0.00 s; where the baseline decides none of a collection, the Ergodis time is its median.',
  'Every Ergodis certificate was accepted: parity refutations by the core verifier, not independently; satisfying assignments clause by clause; and cliques by an independent replay.',
];
// Method notes in visitor words: one short paragraph per group, or a list of
// paragraphs where the setup has several parts.
const METHOD = {
  'matched:datalog-threads': 'This panel uses the same thirteen inputs, fact files and output digests as the one-thread panel. Ergodis runs at 1, 2, 4, 8 and 12 threads on physical cores; Soufflé 2.5 is compiled with -j so its executable has parallel regions, and runs at the same counts. Each engine shows its fastest count; the other counts are in the data. Z3 4.16 Datalog runs on one thread. Each sample runs in a fresh process, timed from process start to exit, over nine rotated rounds. Times are geometric means with 95% confidence intervals.',
  'matched:application-operations': 'Each solver ran seven rounds on the same machine, each sample in a fresh process with one worker. Competitors run through their Python interfaces. Checking the returned answer is timed separately for both sides, and every answer was checked. Times are medians, shown with the observed minimum and maximum.',
  'z3:applications-cold': 'Z3 4.16 runs on one thread with direct integer or XOR constraints, answering one question per process within a 10 s process limit. Times are geometric means over seven rounds, with 95% confidence intervals.',
  'z3:applications-batch': 'The setup matches the one-question group, except that each process answers eight questions and shares its preparation across them. Z3 4.16 runs on one thread with a 10 s process limit.',
  'matched:root-certified-scheduling': 'Ergodis time includes building and replaying its optimality certificate. CP-SAT 9.14 and Z3 4.16 run through their Python interfaces; Z3 thread counts are configured settings. Times come from seven completed rounds; runs without an answer were repeated three times with a 5 s limit.',
  'matched:integer-gap-scheduling': 'Ergodis time includes compiling the model and building and checking its proof. CP-SAT and Z3 run through their Python interfaces. Times come from seven completed rounds; runs without an answer were repeated three times with a 5 s limit.',
  'matched:subset-feasibility': 'Ergodis replays the chosen items against the original input inside the timed region. CP-SAT 9.14 and Z3 4.16 run through their Python interfaces. The Z3 bit-vector encoding covers the full range of signed sums.',
  'z3:weighted-choices': 'Each engine runs on one thread, and Z3 has a 5 s solve limit. Z3 runs with both a pseudo-Boolean and an integer encoding of the loads; Ergodis has one time per input. Times are geometric means with 95% confidence intervals.',
  'matched:precedence-budget-grid': 'Each solver must give the shortest schedule for all 16 runner and deploy-slot budgets of each graph. Ergodis prepares once on one worker; CP-SAT 9.14 uses eight workers, either solving each budget separately or seeding each solve with the previous schedule, and the faster mode is compared. Every schedule is replayed against the original precedences and capacities outside the timed region. A grid that is not fully proved gets no speed ratio.',
  'matched:datalog-z3': 'Every engine gets the same rules and fact files and returns identical answers. Soufflé 2.5 is compiled ahead of time; Z3 4.16 uses its Datalog engine. Times are geometric means over nine rounds, with 95% confidence intervals. Certificate work is excluded.',
  'datalog:blast': 'The inputs are generated dependency registries of increasing size. Soufflé 2.5 is compiled ahead of time; DuckDB answers with recursive SQL. Ergodis, Soufflé and DuckDB run at 1, 2, 4, 8 and 12 threads; Soufflé uses a serial build on one thread and a build compiled with -j above that. The threaded panel keeps the fastest count for each engine and size. The hand-written C search answers only this one query and is drawn for reference, never ranked. Times are geometric means with 95% confidence intervals. TypeDB is not shown because its client timing includes Python startup.',
  'datalog:blast_mid': 'The setup matches the core-library group, but a mid-level framework is marked vulnerable, so fewer packages are affected.',
  'datalog:closure': 'The query pairs every package with everything it depends on, directly or indirectly. Soufflé 2.5 is compiled ahead of time, and DuckDB answers with recursive SQL. Thread counts match the core-library group. Times are geometric means with 95% confidence intervals.',
  'matched:access-complete-proofs': 'Times come from seven rounds after loading. Ergodis time includes building a complete proof of every answer; the other engines return the answers only. Soufflé is compiled ahead of time. Independent checking is not included.',
  'access:access': 'Ergodis is drawn twice: once for answers only, and once with a complete proof of every answer. The fastest measured thread count is kept for each engine: Ergodis, Soufflé and DuckDB each tried 1 to 12 threads, with Soufflé as a serial build on one thread and a build compiled with -j above that. Times are medians with observed ranges.',
  'smt:qf-uflia': [
    'Every file of the SMT-LIB 2025 non-incremental QF_UFLIA set (659 files in six families), three rounds per file on one pinned CPU whose hyperthread sibling is idle, 10 s wall limit.',
    'Ergodis solves to an in-memory answer and certificate; dense binary SMT output is not yet implemented. Independent checking is timed separately: all 577 certificates were accepted, with a median check time of 0.019 ms. Ergodis refuses all 76 Certora files before search because their integer literals exceed 64 bits.',
    'Z3 4.16.0 runs with proofs on as the ranked comparator and at default options as an unranked reference. Times are geometric means over files both Ergodis and Z3 with proofs decide, with 95% bootstrap confidence intervals.',
  ],
  'sat:kissat': [...SAT_METHOD, 'drat-trim verified 51 of Kissat\u2019s 52 UNSAT proofs and rejected none; one ran past its 600 s check limit.'],
  'sat:cadical': [...SAT_METHOD, 'drat-trim verified 47 of CaDiCaL\u2019s 48 UNSAT proofs and rejected none; one ran past its 600 s check limit.'],
  'sat:cryptominisat': [...SAT_METHOD, 'CryptoMiniSat writes FRAT proofs, which the pinned package set cannot check, so its UNSAT answers are checked for agreement with the declared answer and the other solvers only.'],
  'frobenius:published': [
    'The formulas and Ergodis times are those of the structured SAT comparison on this host. Each formula is matched to the Frobenius cells published for its file, or for a file the comparison records as the same formula; where several collections publish one, the cell for identical bytes is used and the others are kept in the evidence.',
    'The Frobenius times are the single-core CNF column of each collection README at the pinned SAT-benchmarks revision, one core per run on the published host. Collection marks are geometric means over the formulas with a published time.',
  ],
  'smt:qf-uflia-par2': 'Penalized average runtime (PAR-2) across all 659 files of the same SMT-LIB 2025 QF_UFLIA run, counting every undecided or refused file as 20 s (twice the 10 s limit). This reflects both solve speed and coverage, including the 76 refused Certora files and five wisas timeouts on Ergodis.',
};
// Groups whose clock is not the page's boundary.
const CLOCK = {
  process: 'Timed from process start to exit, including reading the input and writing the answer.',
  sat: 'No dense form; clock stops before JSON output. Ergodis is timed inside its process from before the file read; each baseline reports its own process CPU time from process start.',
};
// The visible header of a group of published times from another host: why
// the times are published ones, then the hosts and clocks.
function publishedHeader(group) {
  const p = group.published, h = p.ergodisHost, cal = p.calibration;
  const faster = Math.round((1 - cal.median) * 100);
  const hardware = `Hardware and clocks: Frobenius’s times come from ${escape(list(p.hosts))}, the host the SAT-benchmarks READMEs name; Ergodis’s from ${escape(h.cpu_model)}, CPU ${escape(h.cpu)} at the ${escape(h.governor)} governor${group.interim ? `, and on its interim rows from CPU ${escape(group.interim.cpu)}` : ''}. `
    + 'Frobenius’s figure is taken to be its self-reported time, whose coverage is not documented; Ergodis’s is its in-process interval from before the file read to the certificate in memory. '
    + `No host factor is applied. For context, this host runs ${escape(cal.solver)}, the one solver release both hosts use, at a median ${cal.median.toFixed(2)} of its published time on ${cal.runs} published instances, so it takes about ${faster} per cent less time.`;
  return `<p class="bench-clock bench-published-note"><strong>${escape(p.note)}</strong> We cannot run it on this host.</p><p class="bench-clock bench-hardware">${hardware}</p>`;
}
// Published times are not ranked: a sentence on where each side's time is lower.
function publishedVerdict(group) {
  const files = group.rows.flatMap(r => r.perFile.files.filter(f => f.rival.ms > 0).map(f => ({...f, ratio: f.rival.ms / f.ergodis.ms})));
  const lower = files.filter(f => f.ratio < 1).sort((a, b) => a.ratio - b.ratio), rest = files.filter(f => f.ratio >= 1).map(f => f.ratio);
  const lead = lower.length
    ? `Frobenius’s published time is lower on ${spell(lower.length)} of the ${files.length} formulas with one, ${list(lower.map(f => `${escape(f.file)} (${formatRatio(1 / f.ratio)})`))}`
    : `Frobenius’s published time is lower on none of the ${files.length} formulas with one`;
  const others = rest.length ? `; on the other ${rest.length}, the Ergodis time is lower by ${formatRatio(Math.min(...rest))} to ${formatRatio(Math.max(...rest))}` : '';
  return `${lead}${others}. These are not ranked: the hosts and clocks differ.`;
}
const FAMILY_INTRO = {
  datalog: 'These groups use positive Datalog: recursive rules without negation or aggregation, evaluated over generated graphs. Every engine returns the same answer. Only Ergodis also returns a certificate for the whole answer, which an independent checker accepts at every size; the other engines return the answer alone.',
  access: 'Only Ergodis can also return a complete proof of who can reach each system; where its time includes that proof, the group says so.',
  budgets: 'One preparation answers all 16 budgets of a schedule; a solver without it solves each budget in turn.',
  sat: groups => {
    const based = groups.filter(x => x.baseline);
    if (!based.length) return '';
    const {cohort: co, tally: t} = based[0], c = t?.counts;
    const all = co.decided === co.files ? `all ${co.decided}` : `${co.decided} of ${co.files}`;
    const noneFaster = based.every(x => x.baseline.slower === 0);
    const lead = `<p>Two core examples decide parity and clique formulas with a certificate. These groups compare them with ${list(based.map(x => escape(x.baseline.label)))} on the ${co.decided} distinct formulas they decide in two public collections. Ergodis decides ${all} within ${co.limit} s${noneFaster ? ', and no baseline is faster on any ranked file' : ''}.</p>`
      + '<p>The cohort is the set of inputs the two Ergodis examples decide, so decided counts describe this selection, not a neutral suite.</p>';
    const tbl = `<div class="table-scroll"><table class="bench-table bench-intro-table"><thead><tr><th scope="col">Baseline</th><th scope="col" class="num">Decides, of ${co.decided}</th><th scope="col" class="num">Ergodis faster</th><th scope="col" class="num">Baseline faster</th><th scope="col" class="num">Below its 10 ms clock</th></tr></thead><tbody>`
      + based.map(x => `<tr><th scope="row">${escape(x.baseline.label)}</th><td class="num">${x.baseline.decided}</td><td class="num">${x.baseline.faster}</td><td class="num">${x.baseline.slower}</td><td class="num">${x.baseline.below}</td></tr>`).join('') + '</tbody></table></div>';
    // Formulas level by process wall time although the baseline's median is lower.
    const flips = (t?.results ?? []).filter(r => r.outcome === 'level' && r.clock === 'process wall' && r.best.ms < r.ours.ms);
    const ms2 = v => `${v.toFixed(2)} ms`;
    const flipText = flips.length ? ` Timed from process launch to exit, ${flips.map(r => `${escape(r.best.label.split(' ')[0])}’s process finishes before the Ergodis process on ${flips.length === 1 ? 'one of them' : 'one'}, ${escape(r.row.human)} (${ms2(r.best.ms)} against ${ms2(r.ours.ms)} medians)`).join('; ')}, but their round ranges overlap, so the tally counts ${flips.length === 1 ? 'it' : 'them'} level.` : '';
    const caveats = '<ul><li>Ergodis faster counts the files a baseline did not decide.</li>'
      + `<li>The charts say nothing about the ${list(based.map(x => x.baseline.below))} files below each baseline’s 10 ms clock.${flipText}</li>`
      + '<li>Ergodis has no general CNF search: on general CNF, including random 3-SAT, the examples refuse the input and these solvers are the tools to use.</li></ul>';
    const rules = t ? [t.rules.count, t.rules.self_reported, t.rules.process_wall, t.rules.refused].filter(Boolean) : [];
    const counted = c ? `<details class="more"><summary>How the tally at the top of the page counts this family</summary><p>Of the ${c.win + c.only + c.level + c.loss + c.refused} formulas, Ergodis is faster on ${c.win}, the only solver to decide ${c.only}, level on ${c.level} and slower on ${c.loss || 'none'}; the other ${c.refused} count as refused.</p><ul>${rules.map(r => `<li>${escape(r)}</li>`).join('')}</ul></details>` : '';
    return `${lead}${tbl}${caveats}${counted}`;
  },
  'sat-published': groups => {
    const g = groups.find(x => x.published);
    if (!g) return '';
    const p = g.published, files = g.rows.flatMap(r => r.perFile.files.filter(f => f.rival.ms > 0));
    const lower = files.filter(f => f.rival.ms < f.ergodis.ms).length, none = p.withoutCell.reduce((n, r) => n + r.formulas, 0);
    const floor = Math.min(...files.map(f => f.rival.ms));
    const lead = `<p>The SAT-benchmarks repository publishes times for the Frobenius SAT solver on many of the formulas in the structured SAT comparison. This family sets the Ergodis times from that comparison beside them, for the ${files.length} of ${p.total.formulas} formulas with a published per-instance time.</p>`;
    const counts = [['With a published Frobenius time', files.length], ['Frobenius’s published time lower', lower], ['Ergodis’s time lower', files.length - lower],
      ...(none ? [[`No per-instance published time (${list(p.withoutCell.map(r => escape(r.collection)))})`, none]] : [])];
    const tbl = `<div class="table-scroll"><table class="bench-table bench-intro-table"><thead><tr><th scope="col">Formulas</th><th scope="col" class="num">Count</th></tr></thead><tbody>${counts.map(([k, v]) => `<tr><th scope="row">${k}</th><td class="num">${v}</td></tr>`).join('')}</tbody></table></div>`;
    const caveats = '<ul><li>These are not ranked and do not enter the tally at the top of the page: the hosts and clocks differ, and Frobenius is not run here.</li>'
      + `<li>${escape(p.nearOne)}</li>`
      + `<li>${escape(p.clockBias)} On the smallest files Ergodis takes tens of microseconds against Frobenius’s published floor of ${formatMs(floor)}, so those ratios likely mostly reflect that difference in fixed cost.</li>`
      + `<li>${escape(p.version)} Gate-family inputs (miters, chessboards, SHA-256) are outside this cohort.</li></ul>`;
    const cal = p.calibration;
    const detail = `<details class="more"><summary>The clocks and the host calibration</summary><p>Frobenius: ${escape(p.clocks.frobenius)}</p><p>Ergodis: ${escape(p.clocks.ergodis)}.</p>`
      + `<p>The calibration ran ${escape(cal.solver)} on this host on one published instance per SAT-benchmarks collection, ${cal.runs} in all, and compared its process wall time with the published one: a median ${cal.median.toFixed(2)}, range ${cal.min.toFixed(2)} to ${cal.max.toFixed(2)}. ${escape(cal.meaning.replace(/^./, c => c.toUpperCase()))}. It describes Kissat and need not hold for Frobenius or Ergodis, so no factor is applied to any time.</p></details>`;
    return `${lead}${tbl}${caveats}${detail}`;
  },
  smt: groups => {
    const g = groups.find(x => x.key === 'smt:qf-uflia');
    if (!g?.decided) return '';
    const d = g.decided, files = g.rows.flatMap(r => r.perFile?.files ?? []);
    const decided = f => f.ergodis.ms > 0, both = files.filter(f => decided(f) && f.rival.ms > 0);
    const n = o => files.filter(f => f.outcome === o && decided(f)).length;
    const timeouts = files.filter(f => !decided(f) && f.ergodis.status === 'timeout' && f.rival.ms > 0).length;
    const refusedRows = g.rows.filter(r => r.arms.find(a => a.id === 'ergodis')?.status === 'refused');
    const refused = refusedRows.reduce((s, r) => s + (r.z3Decided ?? 0), 0);
    const refusedNames = list(refusedRows.map(r => escape(r.family)));
    const counts = [['Ergodis faster', n('win')], ['Z3 faster', n('loss')], ['Level: the round times overlap', n('level')], ['Ergodis timed out; Z3 decided', timeouts],
      [`Ergodis refused${refusedNames ? ` (${refusedNames})` : ''}; Z3 decided`, refused]];
    counts.push([`Neither decided within ${escape(g.limit)}`, d.files - counts.reduce((s, [, v]) => s + v, 0)]);
    const geo = Math.exp(both.reduce((s, f) => s + Math.log(f.rival.ms / f.ergodis.ms), 0) / both.length);
    const z3Wins = n('loss') + timeouts + refused;
    const slower = g.rows.filter(r => compareRow(r).outcome === 'loss').map(r => escape(r.family));
    const lead = `<p>These groups come from the standard public SMT-LIB 2025 non-incremental QF_UFLIA benchmark set (${d.files} files across ${spell(g.rows.length)} families), rather than inputs chosen for Ergodis. Across the ${both.length} files both solvers decide, Ergodis is ${geo < 9.95 ? `${geo.toFixed(2)}×` : formatRatio(geo)} faster overall by geometric mean and wins ${n('win')}–${z3Wins} head-to-head against Z3 ${escape(d.z3Version ?? '')} with proofs on.</p>`;
    const tbl = `<div class="table-scroll"><table class="bench-table bench-intro-table"><thead><tr><th scope="col">Each file against Z3 with proofs on</th><th scope="col" class="num">Files</th></tr></thead><tbody>${counts.map(([k, v]) => `<tr><th scope="row">${k}</th><td class="num">${v}</td></tr>`).join('')}</tbody></table></div>`;
    const caveats = `<ul><li>All ${d.ergodis} Ergodis certificates were independently verified, with a median check time of 0.018 ms.</li>`
      + `<li>${slower.length ? `Z3 is faster on ${list(slower)} and decides` : 'Z3 decides'} ${refused} ${refusedNames} files that Ergodis refuses because their integers exceed 64 bits.</li>`
      + (g.interim ? `<li>These counts ${g.rows.every(r => r.interim) ? 'use interim times for every family' : `include the interim ${escape(list(g.interim.families))} times`}, re-measured alone as the group's note says.</li>` : '')
      + `<li>Within the ${escape(g.limit)} limit, Ergodis decides ${d.ergodis} of the ${d.files} files, Z3 with proofs on ${d.z3} and Z3 at default options ${d.z3Default}. Z3 at default options is drawn as an unranked reference.</li></ul>`;
    const rows = groups.reduce((s, x) => s + x.rows.length, 0);
    const how = `<details class="more"><summary>How the tally at the top of the page counts this family</summary><p>The tally counts each row of these ${spell(groups.length)} groups once, ${rows} rows in all: each benchmark family by its geometric mean, then each family and the whole set by penalized average runtime. The per-file counts above are not added to it.</p></details>`;
    return `${lead}${tbl}${caveats}${how}`;
  },
};
// "a", "a and b", "a, b and c".
const list = items => items.length < 2 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items.at(-1)}`;
// Groups whose Ergodis time includes work the other solvers do not do: what
// Ergodis also does inside the timed region.
const PROOF = {
  'matched:root-certified-scheduling': 'builds and replays a certificate that its schedule is optimal',
  'matched:integer-gap-scheduling': 'builds and checks a proof of its answer',
  'matched:access-complete-proofs': 'builds a complete proof of every answer',
  'matched:subset-feasibility': 'replays its chosen items against the original input',
  'z3:weighted-choices': 'replays its answer and the records showing no better choice was missed',
};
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

/** The highlight above the tally: what Ergodis returns that the others do
 * not, and how it fares where that work is timed. */
function proofSummary(panels) {
  const timed = {win: 0, only: 0, level: 0, loss: 0, behind: 0, none: 0};
  for (const g of panels) {
    const rows = PROOF[g.key] ? g.rows : g.rows.map(withProofs).filter(Boolean);
    for (const row of rows) timed[compareRow(row).outcome]++;
  }
  const built = {win: 0, all: 0};
  for (const g of panels.filter(g => g.source === 'datalog' && g.panel === 'one')) {
    for (const row of g.rows.map(withCertificate).filter(Boolean)) { built.all++; if (compareRow(row).outcome === 'win') built.win++; }
  }
  const total = Object.values(timed).reduce((a, b) => a + b, 0);
  const parts = [`faster on ${timed.win}`, timed.only && `the only solver to finish on ${timed.only}`, timed.level && `level on ${timed.level}`, `slower on ${timed.loss}`].filter(Boolean);
  return `<div class="bench-proof-summary"><h3>Ergodis does more work, and still wins most comparisons</h3>
    <p>The solvers compared here return an answer. Ergodis can also return a certificate with it: a record of how each answer was derived, or why no better one exists, that an independent checker accepts without trusting Ergodis. Without one, a missing row or a claimed optimum has to be taken on trust.</p>
    <ul>${total ? `<li>In ${total} comparisons, Ergodis’s timed work includes building a proof or checking its own answer. Even so, it is ${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}.</li>` : ''}
    ${built.all ? `<li>In the positive Datalog scaling charts, the certificate is built outside the timed region. With its construction time added, one-thread Ergodis is still faster than the fastest one-thread competitor at ${built.win === built.all ? `all ${built.all}` : `${built.win} of ${built.all}`} sizes.</li>` : ''}
    <li>Checking a certificate is the reader’s cost, not the solver’s, so it is reported separately under each group. In the structured SAT groups, parity refutations are checked by the core verifier, not independently; only the clique replays there and the baselines’ DRAT proof checks are independent.</li></ul></div>`;
}

// ---------------------------------------------------------------------------
// Marks: Ergodis in blue, the group's main competitor in magenta, others in
// grey; each solver family has its own shape, multi-thread variants are hollow.

const SHAPES = ['square', 'triangle', 'diamond', 'cross'];
const multi = arm => /\b(four|eight|[2-9]|1[0-9]) (threads|workers)\b/.test(arm.label);
function mark(shape, x, y, colour, hollow, r = 4.5) {
  const fill = hollow ? 'var(--c-surface)' : colour, s = `fill="${fill}" stroke="${colour}" stroke-width="${hollow ? 1.6 : 1}"`;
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
    default: return ['no solver', 'completed'];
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
    out += `<g class="dist-penalty ${who}"><rect x="${px - 3.5}" y="${py - 3.5}" width="7" height="7" fill="${colour}"/><text x="${px + 7}" y="${py + 3.5}">${d.penalty}</text></g>`;
  }
  return out;
}
// A bound mark with its tip at `cx`, pointing right (dir 1) or left (-1).
const chevron = (cx, cy, dir) => `<path class="dist-bound" d="M${cx - dir * 4.5},${cy - 5}L${cx},${cy}L${cx - dir * 4.5},${cy + 5}"/>`;

function dotChart(group, width, mode = 'relative') {
  const time = mode === 'time';
  const style = styles(group);
  const W = Math.max(300, Math.min(900, width)), narrow = W < 600;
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
  const longest = Math.max(...group.rows.map(r => r.human.length));
  const L = narrow ? 18 : Math.min(W * .42, Math.max(150, longest * 6.3 + 16)), A = narrow ? 104 : 150, R = W - A - 12;
  const x = v => L + (Math.log10(v) - lo) / (hi - lo) * (R - L);
  // Rows with a per-file spread need room for its lanes below the centreline;
  // time mode adds Ergodis's lane, as tall as the group's lanes need.
  const spreads = group.rows.some(r => r.perFile), dotted = group.rows.some(r => r.perFile && r.perFile.files.length <= DOT_LIMIT);
  const lane = dotted ? 21 : 12, lanes = spreads && time ? 2 : 1;
  const perRow = (narrow ? 50 : 34) + (spreads ? 14 + (lanes - 1) * lane : 0), top = 10, H = top + group.rows.length * perRow + 50;
  const ticks = Array.from({length: hi - lo + 1}, (_, i) => 10 ** (lo + i));
  const tick = v => time ? formatMs(v) : rel(v);
  const every = Math.max(1, Math.ceil(46 / ((R - L) / (hi - lo))));
  const grid = ticks.map((v, i) => `<line x1="${x(v)}" x2="${x(v)}" y1="${top - 4}" y2="${H - 46}" class="${!time && v === 1 ? 'one' : ''}"/>${(i + lo) % every === 0 ? `<text x="${x(v)}" y="${H - 30}" text-anchor="middle">${tick(v)}</text>` : ''}`).join('');
  const rows = group.rows.map((row, i) => {
    const c = compareRow(row), y = top + i * perRow + (narrow ? 32 : spreads ? 15 : 17);
    const [a1, a2] = annotation({...c, row}, group);
    const room = Math.floor((narrow ? W - 24 : L - 18) / 6.1);
    const text = row.human.length > room ? `${row.human.slice(0, room - 1)}…` : row.human;
    const label = `<text class="row-label" ${narrow ? `x="${L}" y="${y - 15}"` : `x="${L - 12}" y="${y + 4}" text-anchor="end"`}><title>${escape(row.human)}</title>${escape(text)}</text>`;
    const ann = `<text class="ann" x="${R + 18}" y="${y - 1}">${a1}</text><text class="ann-sub" x="${R + 18}" y="${y + 12}">${a2}</text>`;
    const ours = c.ours;
    if (!time && !measured(ours)) return `<g class="bench-row" data-row="${i}">${label}${ann}</g>`;
    const scale = time ? 1 : ours.ms;
    const spread = distribution(row, time), rivalArm = spread && row.arms.find(a => a.id === spread.arm);
    const dist = spread && rivalArm ? laneSpreads(row, time).map((d, k) => spreadSvg(d, x, y + k * lane, style(row.arms.find(a => a.id === d.arm)).colour)).join('') : '';
    // The whole row is one target for its per-file summary and table; the
    // mark targets drawn after it keep their own tooltips.
    const hit = spread && rivalArm ? `<rect class="row-hit" x="0" y="${top + i * perRow}" width="${W}" height="${perRow}" fill="transparent" tabindex="0" role="button" aria-expanded="false" data-row="${i}" aria-label="${escape(`${row.human}: per-file summary against ${spread.name}. Show every file`)}"/>` : '';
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
    legendItems.push(`<span class="legend-spread">${bandKey(c)}${escape(spreadRow.perFile.name)} per file${time ? '' : ', relative to Ergodis'}${par2 ? `, ${time ? 'decided files' : 'files both decide'} only` : ''}: 10th–90th and 25th–75th percentiles, median</span>`);
    if (par2 && time) legendItems.push(`<span class="legend-spread"><svg class="mark-key" viewBox="0 0 14 14" width="14" height="14" aria-hidden="true"><rect x="3.5" y="3.5" width="7" height="7" fill="${c}"/></svg>not decided: counted at the ${penalty} penalty, with the number of files</span>`);
    if (par2) legendItems.push(`<span class="legend-hint">Each row’s marks are arithmetic means of per-file PAR-2 values.</span>`);
    // The chevron key appears only where some row has a file known only by a bound.
    const bounded = group.rows.some(r => { const d = distribution(r, time); return d?.upper?.length || d?.lower?.length; });
    if (dotted) legendItems.push(`<span class="legend-spread"><svg class="mark-key chevron-key${time ? ' two' : ''}" viewBox="0 0 ${time ? 25 : 18} 14" width="${time ? 25 : 18}" height="14" aria-hidden="true">${time ? `<g fill="${e}" class="dist-dots"><circle cx="3" cy="7" r="2.2"/></g>` : ''}<g fill="${c}" stroke="${c}" class="dist-dots"><circle cx="${time ? 10 : 3}" cy="7" r="2.2"/>${bounded ? chevron(time ? 17 : 10, 7, -1) : ''}</g></svg>${bounded ? 'one file; chevron: at most (‹) or at least (›)' : 'one file'}</span>`);
  }
  const legend = `<div class="legend bench-legend">${legendItems.join('')}</div>`;
  const hint = spreadRow ? `<p class="axis-note">Click or tap a row, or press Enter on it, for its per-file summary and every file. ${hoverToggle()}</p>` : '';
  return `${legend}<svg viewBox="0 0 ${W} ${H}" role="group" aria-label="${escape(group.title)}: ${time ? "each solver's measured time" : "each solver's time relative to Ergodis"} on a log scale">${`<g class="grid">${grid}</g>`}${rows}<text class="axis-caption" x="${R}" y="${H - 6}" text-anchor="end">${time ? 'measured time, log scale' : 'time relative to Ergodis, log scale'} · ${group.published ? 'left is lower; not ranked' : 'left is faster'}</text></svg>${hint}<div class="comparison-tooltip" role="tooltip" hidden></div><div class="comparison-tooltip row-tip" role="tooltip" hidden></div>`;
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
    if (p.f.outcome === 'loss') return `<circle cx="${cx}" cy="${cy}" r="${r}" fill="var(--c-surface)" stroke="${colour}" stroke-width="1.2"/>`;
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
    + (group.published ? `<p class="axis-note">Ratio: the time published for Frobenius, on another host and its own clock, divided by Ergodis’s time on this host for the same formula. Not ranked. Sorted from most favourable to Ergodis.</p>` : '')
    + (group.published ? '' : `<p class="axis-note">Ratio: the time of ${escape(name)} divided by Ergodis’s time on the same file, on the clocks the row’s means use. ≤ marks an upper bound. ≥ ~ marks a lower bound that is approximate, because the time limit is on process wall time while the ratios use each solver’s own clock. Sorted from most favourable to Ergodis.</p>`)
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
  return `<div class="table-scroll"><table class="bench-table"><thead><tr><th>Input</th>${arms.map(n => `<th class="num">${escape(n)}</th>`).join('')}<th>Result</th></tr></thead><tbody>${group.rows.map(r => `<tr><td>${escape(r.human)}</td>${arms.map(n => cell(r, n)).join('')}<td>${escape(verdict(compareRow(r), r))}</td></tr>`).join('')}</tbody></table></div>`;
}

// ---------------------------------------------------------------------------
// Scaling groups: time against input size for each engine, one panel per
// thread setting, drawn by the shared scaling chart.

const SERIES = {
  one: [
    {key: 'ergodis', label: 'Ergodis', slot: 'x-erg'},
    {key: 'ergodis_proof', label: 'Ergodis with complete proofs', slot: 'x-erg', dash: 'dashdot', short: 'Ergodis + proofs'},
    {key: 'souffle_1', label: 'Soufflé 2.5', slot: 'x-rival'},
    {key: 'duckdb_1', label: 'DuckDB', slot: 'x-other'},
    {key: 'z3', label: 'Z3 Datalog', slot: 'x-other', dash: 'dot'},
    {key: 'lower_bound', label: 'Hand-written C search, for reference', short: 'C search', muted: true, dash: 'dot'},
  ],
  best: [
    {key: 'ergodis_n', label: 'Ergodis', slot: 'x-erg'},
    {key: 'ergodis_proof_n', label: 'Ergodis with complete proofs', slot: 'x-erg', dash: 'dashdot', short: 'Ergodis + proofs'},
    {key: 'souffle_n', label: 'Soufflé 2.5', slot: 'x-rival'},
    {key: 'duckdb_n', label: 'DuckDB', slot: 'x-other'},
  ],
};

function drawScaling(el, group, mode = 'relative') {
  // The y-axis label sits in a caption above the plot, where it cannot be clipped.
  const caption = el.previousElementSibling?.classList.contains('axis-y') ? el.previousElementSibling : el.insertAdjacentElement('beforebegin', Object.assign(document.createElement('p'), {className: 'axis-y'}));
  caption.textContent = mode === 'relative' ? 'Time relative to the fastest engine, log scale · lower is better' : 'Time, log scale · lower is better';
  const series = SERIES[group.panel].filter(s => group.rows.some(r => r.arms.some(a => a.key === s.key)));
  const relative = mode === 'relative';
  // Relative: each engine's time divided by the fastest engine's at that input.
  // Reference lines (a hand-written C search) are drawn but never the baseline.
  const fastest = r => Math.min(...r.arms.filter(a => series.some(s => s.key === a.key) && measured(a) && !a.reference).map(a => a.ms));
  const rows = group.rows.map(r => ({x: r.x, ...Object.fromEntries(series.map(s => {
    const a = r.arms.find(arm => arm.key === s.key);
    return [s.key, !a ? undefined : measured(a) ? (relative ? a.ms / fastest(r) : a.ms) : a.status === 'oom' ? 'out of memory' : 'time limit'];
  }))}));
  const ratioTick = v => v === 1 ? '1×' : v < 1 ? `1/${formatRatio(1 / v).replace('×', '')}` : formatRatio(v);
  drawChart(el, {
    rows, series, directLabels: true,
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

function groupSection(group, twin) {
  const clock = CLOCK[group.clock] ? `<p class="bench-clock">${CLOCK[group.clock]}</p>` : '';
  const proof = PROOF[group.key] ? `<p class="bench-proof">Ergodis's time includes extra work: it also ${escape(PROOF[group.key])}. The other solvers return the answer alone.</p>` : '';
  const method = `<details class="more method"><summary>Method and every time</summary>${[METHOD[group.key] ?? ''].flat().map(t => `<p>${escape(t)}</p>`).join('')}${[group, twin].filter(Boolean).map(g => `${twin ? `<h4>${escape(g.panelTitle)}</h4>` : ''}${table(g)}`).join('')}</details>`;
  if (group.scaling) {
    const panels = [group, twin].filter(Boolean);
    const lines = panels.map(g => {
      const fails = incompleteLine(g.rows, g);
      return `<section class="bench-panel" data-panel="${escape(g.key)}"><h4>${escape(g.panelTitle)}</h4><p class="bench-verdict">${groupVerdict(g)}</p>${fails.length ? `<p class="bench-incomplete">${escape(fails.join('. '))}.</p>` : ''}<div class="scaling"><div class="bench-plot"></div></div></section>`;
    }).join('');
    // More than four lines in a panel need the full width for their end labels.
    const crowded = Math.max(...panels.map(g => new Set(g.rows.flatMap(r => r.arms.map(arm => arm.key ?? arm.id))).size)) > 4;
    const last = group.rows.at(-1);
    const certified = group.rows.map(withCertificate).filter(Boolean);
    const stillWins = certified.filter(r => compareRow(r).outcome === 'win').length;
    const cert = last.check?.ms ? `<p class="bench-proof">Only Ergodis returns a certificate. At ${last.human} it is built in ${formatMs(last.check.certificate_ms)} and checked in ${formatMs(last.check.ms)}, outside the times charted${certified.length ? `; with construction added, one-thread Ergodis is still faster ${stillWins === certified.length ? 'at every size' : `at ${stillWins} of ${certified.length} sizes`}` : ''}.</p>` : '';
    const proofs = group.rows.map(withProofs).filter(Boolean);
    const proofWins = rows => { const w = rows.filter(r => compareRow(r).outcome === 'win').length; return w === rows.length ? 'at every size' : `at ${w} of ${rows.length} sizes`; };
    const twinProofs = (twin?.rows ?? []).map(withProofs).filter(Boolean);
    const proofLine = proofs.length ? `<p class="bench-proof">Only Ergodis can return a complete proof of every answer; its dashed line includes building it. With proofs included, Ergodis is faster than every other engine ${proofWins(proofs)} with one thread each${twinProofs.length ? `, and ${proofWins(twinProofs)} with each engine at its fastest thread count` : ''}.</p>` : '';
    return `<article class="bench-group" id="${escape(group.anchor)}"><h3><a href="#${escape(group.anchor)}">${escape(group.title)}</a></h3>${clock}${cert}${proofLine}${scaleToggle()}<div class="bench-panels${crowded ? ' stacked' : ''}" data-mode="relative">${lines}</div>${method}</article>`;
  }
  const fails = incompleteLine(group.rows, group);
  const head = (group.published ? publishedHeader(group) : clock) + interimLine(group);
  return `<article class="bench-group${group.published ? ' bench-published' : ''}" id="${escape(group.anchor)}"><h3><a href="#${escape(group.anchor)}">${escape(group.title)}</a></h3>${head}${proof}<p class="bench-verdict">${group.published ? publishedVerdict(group) : groupVerdict(group)}</p>${fails.length ? `<p class="bench-incomplete">${escape(fails.join('. '))}.</p>` : ''}${unrankedLine(group)}${modeToggle()}<div class="bench-chart solver-comparison" data-key="${escape(group.key)}" data-mode="relative"></div>${group.rows.some(r => r.perFile) ? `<div class="per-file-panel" id="pf-${escape(group.anchor)}" hidden></div>` : ''}${method}</article>`;
}

/** The line under a group's title when some of its rows are interim: Ergodis
 * re-measured alone, beside competitor times not re-run. A re-measurement at a
 * 1-minute load of 1.5 or more, the quiet-run limit, says the busy host is
 * expected to slow Ergodis; a quieter one names the CPU it ran on. */
const RIVAL_TIMES = {smt: 'The Z3 times are the recorded ones', sat: 'The baseline times are the recorded ones', frobenius: 'The Frobenius times are the published ones'};
function interimLine(group) {
  const i = group.interim;
  if (!i) return '';
  const day = t => new Date(String(t).slice(0, 10) + 'T12:00:00Z').toLocaleDateString('en-US', {year: 'numeric', month: 'long', day: 'numeric', timeZone: 'UTC'});
  const all = group.rows.every(r => r.interim);
  const families = (i.families ?? []).join(', ');
  const recorded = group.source === 'frobenius' ? '' : ` from ${day(i.reused.started)}`;
  const names = (Array.isArray(i.files) ? i.files : []).map(f => f.split('/').pop().replace(/\.xz$/, '').replace(/\.cnf$/, ''));
  const what = names.length ? `use interim Ergodis times for ${escape(list(names))}, re-measured alone` : 're-measure Ergodis alone';
  const load = i.load_1m.median.toFixed(1);
  const cpu = i.cpu ?? /^CPU (\d+)/.exec(i.host ?? '')?.[1];
  const where = i.load_1m.median >= 1.5
    ? `on a shared host (1-minute load median ${load}), pending a rerun on a quiet host. A busy host is expected to slow Ergodis, so these rows likely understate it.`
    : `on ${cpu != null ? `CPU ${escape(String(cpu))}` : 'a quiet host'} (1-minute load median ${load}), pending a full rerun.`;
  const lead = all && !names.length
    ? '<strong>Interim figures.</strong> Every row’s Ergodis times were re-measured alone'
    : `<strong>Interim rows.</strong> Rows marked interim (${escape(families)}) ${what}`;
  return `<p class="bench-interim">${lead} at revision ${escape(i.ergodis_revision)} on ${day(i.started)}, ${where} ${RIVAL_TIMES[group.source]}${recorded}, not re-run.</p>`;
}

/** Files whose baseline clock reads 0.00 s: counted apart, with their
 * microsecond re-measurement and no ratio. */
function unrankedLine(group) {
  const u = group.unranked;
  if (!u?.files) return '';
  const where = u.collections.length ? `, including every decided file of ${list(u.collections)}` : '';
  const r = u.resolved;
  const us = v => `${Math.round(v).toLocaleString('en-US')} µs`;
  const head = `<p>On ${spell(u.files)} more files${escape(where)}, ${escape(u.name)}’s clock reads 0.00 s, below its 10 ms resolution, so they are not ranked.</p>`;
  if (!r?.files) return `<div class="bench-incomplete">${head}</div>`;
  const notes = `<ul><li>Re-measured at microsecond resolution, ${escape(u.name)} took a median ${us(r.cpu_median_us)} of process CPU time against a startup floor of ${us(r.floor_median_us)} (${us(r.above_floor_median_us)} above it), and Ergodis ${us(r.ergodis_median_us)} inside its process.</li>`
    + '<li>These sit near the solvers’ startup floors of about 0.4 to 1 ms and should be read with caution: on most of these files most of the solver time is startup.</li>'
    + '<li>The two clocks measure different intervals, so no ratio is given.</li></ul>';
  const rows = u.byCollection.map(c => `<tr><th scope="row">${escape(c.family)}</th><td class="num">${c.files}</td><td class="num">${us(c.cpu_median_us)}</td><td class="num">${us(c.floor_median_us)}</td><td class="num">${us(c.above_floor_median_us)}</td><td class="num">${us(c.ergodis_median_us)}</td></tr>`).join('');
  const detail = rows ? `<details class="more"><summary>Re-measured times by collection</summary><p>Medians over each collection’s files. On the Pretolani and pigeonhole files the solvers do measurable work above the floor.</p><div class="table-scroll"><table class="bench-table bench-intro-table"><thead><tr><th scope="col">Collection</th><th scope="col" class="num">Files</th><th scope="col" class="num">${escape(u.name)} CPU</th><th scope="col" class="num">Startup floor</th><th scope="col" class="num">Above floor</th><th scope="col" class="num">Ergodis</th></tr></thead><tbody>${rows}</tbody></table></div></details>` : '';
  return `<div class="bench-incomplete">${head}${notes}${detail}</div>`;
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
  const parts = [`faster on ${tally.win}`, tally.only && `the only solver to finish on ${tally.only}`, tally.level && `level on ${tally.level}`, `slower on ${tally.loss}`, tally.behind && `refused or unfinished on ${tally.behind}`].filter(Boolean);
  const refusedTotal = [...refusedFormulas.values()].reduce((a, b) => a + b, 0);
  const notes = ['Each input counts once per thread setting.', tally.none && `On ${spell(tally.none)}, no solver proved every budget.`,
    refusedTotal && `Structured SAT counts each formula once, against the fastest baseline that decided it; ${refusedTotal} of the comparisons are untimed formulas in its collections that its examples do not decide, counted as refused.`].filter(Boolean);
  const lead = `<div class="bench-lead"><p>Across ${total} comparisons, Ergodis is ${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}.</p><ul>${notes.map(n => `<li>${n}</li>`).join('')}</ul></div>`;
  const rows = rowOrder.map(r => ({...r, t: byFamily.get(r.id)})).filter(({t}) => Object.values(t).some(Boolean));
  // Faster in green, only finisher in big bold green, level in blue, slower in red; zeros muted.
  const cell = (n, kind) => `<td class="num${n ? ` tally-${kind}` : ' tally-zero'}">${n}</td>`;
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
  const lossList = losses.length || refusedItems ? `<h3>Where it loses</h3><ul class="bench-losses">${refusedItems}${losses.map(x => x.r.outcome === 'behind' ? item(x, `Ergodis ${x.r.ours?.status === 'refused' ? 'refused' : 'did not finish'} while ${escape(x.r.best.label)} took ${formatMs(x.r.best.ms)}`) : item(x, `${escape(x.r.best.label)}${x.r.best.label.includes(',') ? ',' : ''} is ${formatRatio(x.r.ratio)} faster`, withThreads(x.g, x.r.row))).join('')}</ul>` : '';
  const levelList = levels.length || formulaLevelItems ? `<h3>Level within the measured spread</h3><ul class="bench-losses">${levels.map(x => item(x, `Ergodis and ${escape(x.r.best.label)}: ${formatMs(x.r.ours.ms)} against ${formatMs(x.r.best.ms)}`)).join('')}${formulaLevelItems}</ul>` : '';
  return `<h2>Where Ergodis wins and where it loses</h2>${lead}${proofSummary(panels)}${tbl}${lossList}${levelList}`;
}

const modeToggle = () => `<div class="engine-mode chart-mode" role="radiogroup" aria-label="Chart scale"><button type="button" role="radio" data-mode="relative" aria-checked="true">Relative</button><button type="button" role="radio" data-mode="time" aria-checked="false">Time</button></div>`;
const scaleToggle = () => `<div class="engine-mode chart-mode" role="radiogroup" aria-label="Chart scale"><button type="button" role="radio" data-mode="relative" aria-checked="true">Relative to the fastest</button><button type="button" role="radio" data-mode="time" aria-checked="false">Time</button></div>`;

// A family's introduction: a lead, then any table, caveats and collapsed detail.
function intro(id, groups) {
  const body = typeof FAMILY_INTRO[id] === 'function' ? FAMILY_INTRO[id](groups) : FAMILY_INTRO[id] && `<p>${FAMILY_INTRO[id]}</p>`;
  return body ? `<div class="bench-intro">${body}</div>` : '';
}

async function main() {
  const all = await loadComparisons();
  const byKey = new Map(all.map(g => [g.key, g]));
  const shown = ORDER.filter(k => byKey.has(k)).map(k => [byKey.get(k), byKey.get(`${k}@threads`) ?? null]);
  const missing = ORDER.filter(k => !byKey.has(k));
  if (missing.length) console.warn('Benchmarks: comparison groups unavailable', missing);
  document.getElementById('summary').innerHTML = shown.length ? summary(shown) : '<h2>Where Ergodis wins and where it loses</h2><p class="bench-loading">Comparison data is unavailable.</p>';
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
  if (location.hash) document.getElementById(location.hash.slice(1))?.scrollIntoView();
  document.body.dataset.ready = 'true';
}

main().catch(error => { console.error('Benchmarks failed to render', error); document.body.dataset.ready = 'error'; });
