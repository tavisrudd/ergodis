// Claim blocks: one generated sentence comparing Ergodis with the strongest
// completed competitor, read from the maintained comparison data. Ratios,
// winners and losses are computed here, never typed on a page.
//
// Markup: <div class="claim" data-claim="SOURCE:GROUP" data-row="ROW"
//              data-relation="same|related" data-note="optional sentence">
//
// Supported sources (prefix before the colon; no prefix means `matched`):
//
//   matched:GROUP   /core/matched-solver-comparisons.json, GROUP is a group
//                   id such as `application-operations`. data-row selects a
//                   row by its data label or its human label.
//   z3:GROUP        /core/matched-z3-comparisons.json. Its groups have no ids,
//                   so GROUP is the slug of the title: `applications-cold`,
//                   `applications-batch`, `weighted-choices` (the Datalog
//                   group duplicates matched:datalog-z3 and is not exposed).
//   datalog:QUERY   /core/datalog-scaling.json, QUERY one of `blast`,
//                   `blast_mid`, `closure`, `access`. data-row is an
//                   input-fact count; the default is the largest size. The
//                   block states the one-thread and best-thread-count results.
//   access:access   /core/access-operation-comparison.json, the access audit
//                   scaling with operation timings; rows as for datalog.
//   sat:BASELINE    /core/sat-structured-comparison.json, BASELINE one of
//                   `kissat`, `cadical`, `cryptominisat`; data-row is a
//                   collection label.
//   matched:second-solve  the `-warm` groups of the matched data as one
//                   group: the same inputs solved again in a running
//                   process. Shown on the Benchmarks page, never tallied.
//   z3-scaling:QUERY  /core/datalog-z3-scaling.json, separate runs of the
//                   datalog:QUERY inputs beside Z3. Never tallied.
//   frobenius:published  /core/sat-frobenius-published.json: Ergodis on this
//                   host beside Frobenius's published times from another
//                   host. Shown on the Benchmarks page, never tallied.
//
// The same normalised groups drive the Benchmarks page, which imports
// loadComparisons(), compareRow() and summariseGroup() from this module.

const CORE = '/ergodis/core/';
const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const count = n => Number(n).toLocaleString('en-US');
const WORDS = ['zero', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten', 'eleven', 'twelve'];
const spell = n => WORDS[n] ?? count(n);

/** Milliseconds as µs, ms or s with about three significant figures. */
export function formatMs(ms) {
  const compact = v => v < 10 ? String(Number(v.toFixed(2))) : v < 100 ? String(Number(v.toFixed(1))) : Math.round(v).toLocaleString('en-US');
  return ms < 1 ? `${compact(ms * 1000)} µs` : ms < 1000 ? `${compact(ms)} ms` : `${compact(ms / 1000)} s`;
}
/** A speed ratio: one decimal below 10, whole numbers above. */
export function formatRatio(r) {
  return r >= 9.95 ? `${Math.round(r).toLocaleString('en-US')}×` : `${(Math.round(r * 10) / 10).toFixed(1).replace(/\.0$/, '')}×`;
}

// ---------------------------------------------------------------------------
// Human labels. The data uses fixture labels; visitors see these.

const GROUPS = {
  'application-operations': {family: 'applications', title: 'Application problems, one solver each', problem: 'one application problem per row, each against the standard solver for its kind'},
  'root-certified-scheduling': {family: 'scheduling', title: 'Scheduling 18 demands, proved optimal', problem: 'scheduling 18 demands on shared resources, proved optimal'},
  'integer-gap-scheduling': {family: 'scheduling', title: 'Harder schedules, proved optimal', problem: 'scheduling demands whose loads leave integer gaps, proved optimal'},
  'capacity-selection': {family: 'scheduling', title: 'Best selection within one capacity', problem: 'choosing at most one option per family for the best score within one capacity (a multiple-choice knapsack), proved optimal'},
  'subset-feasibility': {family: 'scheduling', title: 'Subset sum over 40 numbers', problem: 'choosing a subset of 40 items that hits an exact total'},
  'second-solve': {family: 'scheduling', title: 'The same problems solved again in one process', problem: 'a second solve of the same problem in a process that is already running'},
  'precedence-budget-grid': {family: 'budgets', title: 'Shortest rollout schedule for all 16 budgets', problem: 'the shortest schedule for every one of 16 runner and slot budgets'},
  'datalog-z3': {family: 'datalog', title: 'Graph questions on one thread', problem: 'recursive questions about generated graphs', clock: 'process'},
  'datalog-threads': {family: 'datalog', title: 'Graph questions at the fastest thread counts', problem: 'recursive questions about generated graphs', clock: 'process'},
  'access-complete-proofs': {family: 'access', title: 'Access audit at 10,000 accounts', problem: 'auditing who can reach a system through nested groups'},
  'z3:applications-cold': {family: 'applications', title: 'Application problems against Z3, one question per run', problem: 'one application problem per row, solved once', clock: 'process'},
  'z3:applications-batch': {family: 'applications', title: 'Application problems against Z3, eight questions per run', problem: 'one application problem per row, eight questions in one run', clock: 'process'},
  'z3:weighted-choices': {family: 'scheduling', title: 'Repeated and graded choices against Z3', problem: 'choices with repeated or graded weights', clock: 'operation'},
  'datalog:blast': {family: 'datalog', title: 'Who is affected when a core library is vulnerable', problem: 'every package affected by a vulnerable core library', clock: 'process'},
  'z3-scaling:blast': {family: 'datalog', title: 'Who is affected, against Z3', problem: 'every package affected by a vulnerable core library', clock: 'process'},
  'datalog:blast_mid': {family: 'datalog', title: 'Who is affected when a framework is vulnerable', problem: 'every package affected by a vulnerable framework', clock: 'process'},
  'datalog:closure': {family: 'datalog', title: 'Every transitive dependency of every package', problem: 'the transitive dependencies of every package', clock: 'process'},
  'datalog:access': {family: 'access', title: 'Access audit as the organisation grows, timed from process start', problem: 'who can reach each system through nested groups', clock: 'process'},
  'access:access': {family: 'access', title: 'Access audit as the organisation grows', problem: 'who can reach each system through nested groups'},
  'smt:qf-uflia': {family: 'smt', title: 'SMT-LIB formulas against Z3, by family', problem: 'every file of the SMT-LIB 2025 QF_UFLIA set, decided with a checked certificate', unit: 'families'},
  'sat:kissat': {family: 'sat', title: 'Structured SAT against Kissat', problem: 'parity and clique formulas the Ergodis examples decide, each with a checked certificate', unit: 'collections'},
  'sat:cadical': {family: 'sat', title: 'Structured SAT against CaDiCaL', problem: 'parity and clique formulas the Ergodis examples decide, each with a checked certificate', unit: 'collections'},
  'sat:cryptominisat': {family: 'sat', title: 'Structured SAT against CryptoMiniSat', problem: 'parity and clique formulas the Ergodis examples decide, each with a checked certificate', unit: 'collections'},
  'frobenius:published': {family: 'sat-published', title: 'Frobenius’s published times, by collection', problem: 'parity and clique formulas the Ergodis examples decide, beside the times published for Frobenius on another host', unit: 'collections'},
  'smt:qf-uflia-par2': {family: 'smt', title: 'Average time with a penalty for undecided formulas', problem: 'penalized average runtime across all 659 SMT-LIB 2025 QF_UFLIA files, counting every timeout or refusal as 20 s', unit: 'rows'},
};

export const FAMILIES = [
  {id: 'applications', title: 'Selected applications'},
  {id: 'scheduling', title: 'Scheduling and exact choices'},
  {id: 'budgets', title: 'Rollout schedules for every budget'},
  {id: 'datalog', title: 'Recursive questions about graphs'},
  {id: 'access', title: 'Access audit'},
  {id: 'smt', title: 'SMT-LIB formulas'},
  {id: 'sat', title: 'Structured SAT formulas'},
  {id: 'sat-published', title: 'Structured SAT against published Frobenius times'},
];

const Z3_SLUGS = {'Applications, one cold query': 'applications-cold', 'Applications, eight queries per process': 'applications-batch', 'Repeated and graded choices, one cold query': 'weighted-choices'};

const DATALOG_ROWS = {
  'affected dag': n => `Affected packages, ${count(n)}-package graph`,
  'closure dense': n => `Transitive closure, dense graph, ${count(n)} nodes`,
  'closure sparse': n => `Transitive closure, sparse graph, ${count(n)} nodes`,
  'samegen dense': n => `Same-generation pairs, two parents each, ${count(n)} nodes`,
  'samegen sparse': n => `Same-generation pairs in a tree, ${count(n)} nodes`,
  'tri3 deg32': n => `Triangle listing, 32 edges per node, ${count(n)} nodes`,
  'triangle deg32': n => `Triangles, 32 edges per node, ${count(n)} nodes`,
  'triangle dense': n => `Triangles, dense graph, ${count(n)} nodes`,
  'triangle powerlaw': n => `Triangles, power-law graph, ${count(n)} nodes`,
  'triangle sparse': n => `Triangles, 16 edges per node, ${count(n)} nodes`,
};
const WEIGHTED_ROWS = {W1: 'Subset sum, six repeated weights', W2: 'Graded schedule, equal loads', W3: '4,000 demands of six types'};
const SEEDS = {41: 'instance 1', 73: 'instance 2', 109: 'instance 3'};

/** The visitor label for a row's fixture label. */
export function humanRow(label) {
  let m;
  if ((m = /^rollout-(\d+)x(\d+) \((\d+) tasks\)$/.exec(label))) return `${m[1]} ${+m[1] === 1 ? 'team' : 'teams'} × ${m[2]} services, ${m[3]} tasks`;
  if ((m = /^random-(\d+)-\d+ \((\d+) tasks\)$/.exec(label))) return `Random dependencies, ${m[2]} tasks`;
  if ((m = /^layered-(\d+)x(\d+)-\d+ \((\d+) tasks\)$/.exec(label))) return `${m[1]} layers of ${m[2]} tasks, ${m[3]} tasks`;
  if ((m = /^(.+), (\d+)$/.exec(label)) && DATALOG_ROWS[m[1]]) return DATALOG_ROWS[m[1]](+m[2]);
  if ((m = /^(W\d) — (pseudo-Boolean|integer)$/.exec(label))) return `${WEIGHTED_ROWS[m[1]] ?? m[1]}, Z3 ${m[2]}`;
  if ((m = /^18 demands, larger loads, seed (\d+)$/.exec(label))) return `18 demands, heavier loads, ${SEEDS[m[1]] ?? 'another instance'}`;
  if (label === '18 demands, original random loads') return '18 demands, random loads';
  if (label === '40 items, original subset') return '40 items';
  if (label === 'Repair DAG, 63 tasks') return 'Repair schedule, 63 dependent tasks';
  if (label === 'QC-LDPC, lift 50,000' || label === 'Graph-code search, lift 50,000') return 'Sparse code search, lift 50,000';
  if (label === '10,000 accounts · 13,313 input facts') return '10,000 accounts, 13,313 input facts';
  return label;
}

const NUMBER_WORDS = {1: 'one', 4: 'four', 8: 'eight'};
/** The visitor label for a competitor or Ergodis arm. */
export function humanArm(label) {
  return String(label)
    .replace(/^Z3 pb\b/, 'Z3 pseudo-Boolean').replace(/^Z3 int\b/, 'Z3 integer').replace(/^Z3 fd\b/, 'Z3 finite-domain').replace(/^Z3 bv\b/, 'Z3 bit-vector')
    .replace(/(\d+)-thread budget/, (_, n) => `${NUMBER_WORDS[n] ?? n} ${+n === 1 ? 'thread' : 'threads'}`)
    .replace(/(one|eight)-thread budget/, (_, n) => `${n} ${n === 'one' ? 'thread' : 'threads'}`)
    .replace(/, (\d+) (workers?)\b/, (_, n, w) => `, ${NUMBER_WORDS[n] ?? n} ${w}`)
    .replace(/^Ergodis, (checked proof|checked witness|one preparation)$/, 'Ergodis');
}
/** The solver family an arm belongs to, for one-line summaries. */
export function solverFamily(arm) {
  const l = arm.label.replace(/^(?:Python|C\+\+)\s+/i, '');
  for (const name of ['Ergodis', 'CP-SAT', 'Z3', 'Soufflé', 'DuckDB', 'HiGHS', 'CryptoMiniSat', 'Kissat', 'CaDiCaL', 'TypeDB']) if (l.startsWith(name)) return name;
  if (/max-flow/i.test(l)) return 'OR-Tools max-flow';
  if (/C search/.test(l)) return 'C search';
  return l;
}

// ---------------------------------------------------------------------------
// Loading and normalising. Every group becomes
// {key, anchor, source, family, title, problem, clock, statistic, note, rows}
// with rows {label, human, x?, arms:[{id, label, status, ms, interval, note,
// self, reference, budgets}]}. `self` marks Ergodis variants that are not
// competitors; `reference` marks a hand-written baseline drawn for context.

const cache = new Map();
function fetchJson(name) {
  if (!cache.has(name)) cache.set(name, fetch(CORE + name).then(r => { if (!r.ok) throw Error(`${name}: HTTP ${r.status}`); return r.json(); }));
  return cache.get(name);
}

const anchorOf = key => key.replace(/^matched:/, '').replace(/[:_]/g, '-');
function meta(key) {
  const id = key.replace(/^matched:/, '');
  return GROUPS[id] ?? {family: 'applications', title: id, problem: id};
}

function statusText(arm, group) {
  if (arm.budgets) return 'did not prove every budget within its time limit';
  const note = String(arm.note || '');
  if (/no optimum proved within (5 s|five seconds)/i.test(note)) return 'no optimum proved within 5 s';
  if (arm.status === 'bounded') return group.limit ? `no optimum proved within ${group.limit}` : 'no optimum proved within its time limit';
  if (arm.status === 'timeout') return group.processLimit ? `did not finish within ${group.processLimit}` : 'did not finish within its time limit';
  if (arm.status === 'oom') return 'ran out of memory';
  if (String(arm.status).startsWith('not run')) return 'not run after failing on a smaller input';
  return note || arm.status;
}

function normaliseMatched(data) {
  const groups = data.groups.map(matchedGroup), warm = groups.filter(g => g.id.endsWith('-warm'));
  if (!warm.length) return groups;
  // The inputs are those of the first solves, so the tallies leave them out.
  const key = 'matched:second-solve', kind = {'integer-gap-scheduling-warm': 'Schedule, ', 'subset-feasibility-warm': 'Subset sum, '};
  return [...groups, {...warm[0], key, id: 'second-solve', anchor: anchorOf(key), ...meta(key), clock: 'operation', excluded: true,
    rows: warm.flatMap(g => g.rows.map(r => ({...r, human: `${kind[g.id] ?? ''}${r.human}`})))}];
}
function matchedGroup(g) {
  const key = `matched:${g.id}`, m = meta(key);
  const geometric = /^Geometric/.test(g.statistic || '');
  return {
    key, id: g.id, anchor: anchorOf(key), source: 'matched', ...m, clock: m.clock ?? 'operation',
    statistic: geometric ? 'mean' : 'median', interval: geometric ? '95% confidence interval' : 'observed range',
    note: g.note, statisticNote: g.statistic, limit: '5 s',
    rows: g.rows.map(r => ({label: r.label, human: humanRow(r.label), arms: r.arms.map(a => ({
      id: a.id, label: humanArm(a.label), status: a.status, ms: a.ms, interval: a.interval, note: a.note,
      self: a.id !== 'ergodis' && a.id.startsWith('ergodis'), budgets: a.status !== 'ok' && Array.isArray(a.budgets_proved) ? a.budgets_proved : null,
      checking: a.checking_ms_separate,
    }))})),
  };
}

// "10-second process limit" or "process limit 15 seconds" in a group note.
function processLimit(note) {
  const m = /(\d+)-second process limit|process limit (\d+) seconds/.exec(note ?? '');
  return m ? `${m[1] ?? m[2]} s` : undefined;
}

function normaliseZ3(data) {
  return data.groups.filter(g => Z3_SLUGS[g.title]).map(g => {
    const key = `z3:${Z3_SLUGS[g.title]}`, m = meta(key);
    return {
      key, id: key, anchor: anchorOf(key), source: 'z3', ...m, statistic: 'mean', interval: '95% confidence interval',
      note: g.note, limit: '5 s', processLimit: processLimit(g.note),
      rows: g.rows.map(r => ({label: r.label, human: humanRow(r.label), arms: [
        {id: 'ergodis', label: 'Ergodis', ...r.ergodis, status: r.ergodis.status ?? 'ok'},
        {id: 'z3', label: 'Z3, one thread', ...r.z3, status: r.z3.status ?? 'ok'},
      ]})),
    };
  });
}

// A row's per-file entries in one shape: each file with Ergodis's and the
// primary competitor's time (`ms`, or null) and status, the competitor's
// bound when it has no time (`at_most_ms` below its clock resolution,
// `at_least_ms` at the time limit), and Ergodis's `outcome` against it by the
// rule the row's counts use, where that rule ranks one. `arm` names the
// competitor's arm and `name` the competitor in running text. `penalty_ms`,
// on penalized-average (PAR-2) rows, is the value an undecided file counts at.
// Rows re-measured for Ergodis only, beside recorded competitor times and
// pending a full rerun, carry `interim` in the data; their visitor label says so right after
// the row's name, where a long label is not cut off, and the group carries the
// data's `interim` record for the line under its title.
function interimLabel(label, interim) {
  if (!interim) return label;
  const m = /^([^ (]+)( \(.*)?$/.exec(label);
  return m ? `${m[1]}, interim${m[2] ?? ''}` : `${label}, interim`;
}
function perFile(entries, arm, key, name, extra = {}) {
  if (!entries?.length) return undefined;
  return {arm, name, ...extra, files: entries.map(e => ({file: e.file, ergodis: e.ergodis, rival: e[key], outcome: e.outcome}))};
}

// SMT-LIB QF_UFLIA benchmark family groups: decided-file geometric means with
// 95% confidence intervals, plus PAR-2 across all 659 files (20 s penalty for
// timeouts and refusals). Z3 at default options is drawn as an unranked reference.
// The data lists every file once per family (`per_file`); family rows with
// a ratio and every PAR-2 row read it against Z3 with proofs on, the total
// PAR-2 row over all families.
function normaliseSmt(data) {
  const arm = (id, label, a, reference = false) => ({id, label, status: a?.status ?? 'ok', ms: a?.ms, interval: a?.interval, note: a?.note, reference, checking: a?.checking_ms_separate});
  const files = data.per_file ?? {};
  const familyFiles = r => r.both > 0 ? perFile(files[r.family], 'z3', 'z3', 'Z3 with proofs on') : undefined;
  const par2Files = r => perFile(r.family === 'All' ? Object.values(files).flat() : files[r.family], 'z3', 'z3', 'Z3 with proofs on',
    {penalty_ms: data.par2_penalty_ms, limit_ms: data.limit_s * 1000});
  const mapRows = (rows, filesOf) => (rows ?? []).map(r => ({label: r.label, human: interimLabel(r.label, r.interim), interim: Boolean(r.interim), family: r.family, files: r.files, both: r.both, z3Decided: r.z3_decided, perFile: filesOf(r), arms: [
    arm('ergodis', 'Ergodis', r.ergodis),
    arm('z3', 'Z3, proofs on', r.z3),
    ...(r.z3_default ? [arm('z3_default', 'Z3 at default options', r.z3_default, true)] : []),
  ]}));
  const groups = [];
  if (data.rows?.length) {
    const key = 'smt:qf-uflia', m = meta(key);
    groups.push({
      key, id: key, anchor: anchorOf(key), source: 'smt', ...m, clock: 'operation', statistic: 'mean', interval: '95% confidence interval',
      note: data.note, limit: `${data.limit_s} s`, processLimit: `${data.limit_s} s`, interim: data.interim ?? null,
      decided: {files: data.files, ergodis: data.ergodis_decided, z3: data.z3_proofs_decided, z3Default: data.z3_default_decided, z3Version: /\d+\.\d+\.\d+/.exec(data.z3_version ?? '')?.[0]},
      rows: mapRows(data.rows, familyFiles),
    });
  }
  if (data.par2_rows?.length) {
    const key = 'smt:qf-uflia-par2', m = meta(key);
    groups.push({
      key, id: key, anchor: anchorOf(key), source: 'smt', ...m, clock: 'operation', statistic: 'PAR-2', interval: null,
      note: data.note, interim: data.interim ?? null, limit: `${data.limit_s} s`, processLimit: `${data.limit_s} s`,
      rows: mapRows(data.par2_rows, par2Files),
    });
  }
  return groups;
}

// Structured SAT, one group per baseline: a row per collection with the
// geometric means over the files both decide whose baseline reading is above
// its 10 ms clock, so the row's ratio is the summary's. A collection the
// baseline decides none of shows Ergodis's median and the baseline's time
// limit. Files below the clock are not ranked; `unranked` carries their
// microsecond re-measurement for a sentence beside the chart. These rows are
// for display: each collection appears once per baseline, so the tallies
// count the data's per-formula list instead (`tally`, shared by the three
// groups and counted once), in which each formula is ranked against its
// fastest baseline and each formula the examples refuse counts as refused.
function satTally(data) {
  const t = data.tally;
  if (!t) return null;
  const rivals = (data.baselines ?? []).map(b => ({label: b.label}));
  const results = t.formulas.map(f => {
    const row = {label: f.path, human: interimLabel(f.name, f.interim)};
    if (f.outcome === 'refused') return {row, outcome: 'behind', ours: {status: 'refused'}, best: null, ratio: null, rivals: [], refusedFormula: true};
    const ours = {id: 'ergodis', label: 'Ergodis', status: 'ok', ms: f.ergodis_ms};
    const best = f.baseline ? {id: f.baseline, label: f.baseline_label, status: 'ok', ms: f.baseline_ms} : null;
    const ratio = best && (f.outcome === 'win' || f.outcome === 'loss') ? Math.max(ours.ms, best.ms) / Math.min(ours.ms, best.ms) : null;
    return {row, outcome: f.outcome, ours, best, ratio, rivals, clock: f.clock};
  });
  return {key: 'sat', counts: t.counts, rules: t.rules, results};
}
function normaliseSat(data) {
  const tally = satTally(data);
  return (data.baselines ?? []).map(b => {
    const key = `sat:${b.id}`, m = meta(key);
    return {
      key, id: key, anchor: anchorOf(key), source: 'sat', ...m, clock: 'sat', statistic: 'mean', interval: null, tally, interim: data.interim ?? null,
      note: data.cohort, limit: `${data.limit_s} s`, processLimit: `${data.limit_s} s`,
      cohort: {files: data.files, decided: data.ergodis_decided, limit: data.limit_s},
      baseline: {label: b.label, decided: b.decided, faster: b.ergodis_faster, slower: b.baseline_faster, below: b.below_resolution},
      unranked: {name: b.label.split(' ')[0], files: b.below_resolution, collections: b.below_resolution_collections, resolved: b.resolved?.total, byCollection: b.resolved?.rows ?? []},
      rows: b.rows.map(r => ({label: r.label, human: interimLabel(r.label, r.interim), interim: Boolean(r.interim), files: r.files, perFile: perFile(r.per_file, b.id, 'baseline', b.label), arms: [
        {id: 'ergodis', label: 'Ergodis', status: 'ok', ms: r.ergodis.ms},
        {id: b.id, label: b.label, status: r.baseline.status ?? 'ok', ms: r.baseline.ms},
      ]})),
    };
  });
}

// Structured SAT beside Frobenius's published times. Frobenius is not
// available to us, so its times are the ones the SAT-benchmarks repository
// publishes, from another host and on its own self-reported clock. One group,
// a row per collection with a published time: Ergodis and Frobenius at their
// geometric means over those files, so the row's ratio is the mean of the
// per-file ratios, and every file's two times. The Frobenius arm is a
// reference, never a competitor, and the group is `excluded` from the tallies.
export const PUBLISHED_FROBENIUS = 'Frobenius (published, other host)';
function normaliseFrobenius(data) {
  const key = 'frobenius:published', m = meta(key);
  const rival = f => f.frobenius_ms > 0 ? {ms: f.frobenius_ms, status: 'published'}
    : {ms: null, status: 'timeout', at_least_ms: f.frobenius_at_least_ms};
  return [{
    key, id: key, anchor: anchorOf(key), source: 'frobenius', ...m, clock: 'published', statistic: 'mean', interval: null, excluded: true, interim: data.interim ?? null,
    published: {note: data.note, hosts: data.published_hosts, ergodisHost: data.ergodis_host, clocks: data.clocks, calibration: data.calibration,
      clockBias: data.clock_bias, version: data.version, nearOne: data.near_one,
      total: data.total, withoutCell: data.rows.filter(r => !r.published).map(r => ({collection: r.collection, formulas: r.formulas}))},
    rows: data.rows.filter(r => r.published > 0).map(r => ({label: r.collection, human: interimLabel(r.collection, r.interim), interim: Boolean(r.interim), files: r.published,
      perFile: {arm: 'frobenius', name: 'Frobenius (published)', files: r.per_file.filter(f => f.status !== 'no per-instance cell' && f.status !== 'other bytes only')
        .map(f => ({file: f.file, ergodis: {ms: f.ergodis_ms, status: 'decided'}, rival: rival(f)}))},
      arms: [
        {id: 'ergodis', label: 'Ergodis', status: 'ok', ms: r.ergodis_geomean_ms},
        {id: 'frobenius', label: PUBLISHED_FROBENIUS, status: 'ok', ms: r.frobenius_geomean_ms, reference: true, published: true},
      ]})),
  }];
}

const CAPACITY_ARMS = {cbc: 'CBC (OR-Tools 9.14), one thread', 'cp-sat': 'CP-SAT (OR-Tools 9.14), one worker'};
function normaliseCapacity(data) {
  const key = 'capacity:selection', m = meta('capacity-selection');
  const rivalArm = (id, e) => {
    const ok = e && e.optimal_runs === e.runs && e.runs > 0;
    return {id, label: CAPACITY_ARMS[id], status: ok ? 'ok' : 'timeout', ms: ok ? e.model_build_ms + e.solve_ms : undefined,
      note: ok ? '' : `no optimum proved within ${e.limit_s} s`};
  };
  return [{
    key, id: key, anchor: 'capacity-selection', source: 'capacity', ...m, clock: 'operation', statistic: 'median', interval: null,
    note: 'Families have two to four options each unless a row says one option each. Ergodis prepares one table that answers every budget; its time is that preparation plus one budget. CBC and CP-SAT answer one budget per solve; their time is model build plus solve. With one option per family, CBC uses fewer instructions than Ergodis on all three inputs, also where it takes longer.',
    rows: Object.values(data.rows).map(r => {
      const e = r.ergodis;
      const ours = e && typeof e.new_ms === 'number'
        ? {id: 'ergodis', label: 'Ergodis', status: 'ok', ms: e.new_ms + e.build_ms + e.first_query_us / 1000}
        : {id: 'ergodis', label: 'Ergodis', status: 'refused', note: 'refused: the table would exceed the workspace limit'};
      const single = /^(knapsack|orders)-/.test(r.instance);
      const shape = {uncorrelated: ', uncorrelated', strongly_correlated: ', strongly correlated'}[r.shape] ?? '';
      const divisor = r.unit > 1 ? `, loads ÷${r.unit}` : r.families > 1000 ? ', no common divisor' : '';
      const scores = r.k > 1 ? `, ${spell(r.k)} scores` : '';
      const human = single
        ? `${count(r.families)} ${r.shape === 'orders' ? 'orders' : 'items'}, one option each${shape}${scores}`
        : `${count(r.families)} families, capacity ${count(r.capacity)}${shape}${divisor}${scores}`;
      return {label: r.instance, human, arms: [ours, rivalArm('cbc', r.cbc), rivalArm('cp-sat', r['cp-sat'])]};
    }),
  }];
}

const SCALING_ARMS = {
  one: {ergodis: 'Ergodis', souffle_1: 'Soufflé 2.5, one thread', duckdb_1: 'DuckDB, one thread', z3: 'Z3 Datalog, one thread', lower_bound: 'Hand-written C search, one thread', ergodis_proof: 'Ergodis with complete proofs'},
  best: {ergodis_n: 'Ergodis', souffle_n: 'Soufflé 2.5', duckdb_n: 'DuckDB', z3_n: 'Z3 Datalog, one thread', ergodis_proof_n: 'Ergodis with complete proofs'},
};
/** The Ergodis and Z3 runs of the separate Z3 comparison, as scaling groups.
 * Z3's Datalog engine has one thread, so both panels show the same Z3 times. */
function z3ScalingGroups(data) {
  const queries = Object.fromEntries(Object.entries(data.queries).filter(([q]) => GROUPS[`z3-scaling:${q}`]).map(([q, block]) => [q, {...block, rows: block.rows.map(r => ({...r,
    engines: {ergodis: r.engines.ergodis_z3, ergodis_n: r.engines.ergodis_z3_n, z3: r.engines.z3, z3_n: r.engines.z3}}))}]));
  return scalingGroups({...data, queries}, 'z3-scaling', 'mean').map(g => ({...g, excluded: true, ...(g.panel === 'best' ? {panelTitle: `Ergodis on ${[...new Set(g.rows.map(r => r.arms.find(a => a.id === 'ergodis').threads))].map(spell).join(' or ')} threads, Z3 on one`} : {})}));
}
function scalingGroups(data, source, statistic) {
  return Object.entries(data.queries ?? {}).flatMap(([query, block]) => {
    const rows = (block.rows ?? []).filter(r => r.engines).sort((a, b) => a.facts - b.facts);
    if (!rows.length) return [];
    return ['one', 'best'].map(panel => {
      const base = `${source}:${query}`, m = meta(base);
      const key = panel === 'one' ? base : `${base}@threads`;
      return {
        key, id: key, base, panel, anchor: anchorOf(base), source, ...m, clock: m.clock ?? 'operation',
        title: m.title, panelTitle: panel === 'one' ? 'One thread each' : 'Each engine at its fastest measured thread count',
        statistic, interval: statistic === 'mean' ? '95% confidence interval' : 'observed range',
        note: data.clock || data.proof_note || '', scaling: true,
        rows: rows.map(r => ({label: `${count(r.facts)} input facts`, human: `${count(r.facts)} input facts`, x: r.facts, derived: r.derived,
          certified: r.proof_verified === true || typeof r.engines.ergodis_check?.ms === 'number',
          check: r.engines.ergodis_check,
          arms: Object.entries(SCALING_ARMS[panel]).filter(([k]) => r.engines[k]).map(([k, label]) => {
            const e = r.engines[k];
            const ms = typeof e.ms === 'number' ? e.ms : undefined;
            const interval = typeof e.ms_lo === 'number' ? [e.ms_lo, e.ms_hi] : typeof e.range_lo === 'number' ? [e.range_lo, e.range_hi] : undefined;
            const self = k.startsWith('ergodis_proof');
            return {id: k === 'ergodis_n' ? 'ergodis' : k, key: k, label: label + (panel === 'best' && e.threads ? `, ${e.threads === 1 ? 'one thread' : `${spell(e.threads)} threads`}` : ''),
              status: ms !== undefined ? 'ok' : e.status, ms, interval, self, reference: k === 'lower_bound', threads: e.threads};
          })})),
      };
    });
  });
}

/** The comparison groups the Benchmarks page shows, in order; a key's
 * `@threads` twin, when present, is shown and counted with it. */
export const BENCHMARK_ORDER = [
  'matched:application-operations', 'z3:applications-cold', 'z3:applications-batch',
  'matched:root-certified-scheduling', 'matched:integer-gap-scheduling', 'matched:subset-feasibility', 'matched:second-solve', 'capacity:selection', 'z3:weighted-choices',
  'matched:precedence-budget-grid',
  'matched:datalog-z3', 'matched:datalog-threads', 'datalog:blast', 'z3-scaling:blast', 'datalog:blast_mid', 'datalog:closure',
  'matched:access-complete-proofs', 'access:access',
  'smt:qf-uflia', 'smt:qf-uflia-par2',
  'sat:kissat', 'sat:cadical', 'sat:cryptominisat',
  'frobenius:published',
];

/** The results the tallies count for each group, in order: a group's compared
 * rows, or the per-formula list it shares with other groups (`tally`), which
 * is counted with the first group that carries it. An `excluded` group, such
 * as published times from another host or a second solve of counted inputs,
 * counts nothing. */
export function tallyResults(groups) {
  const seen = new Set();
  return groups.filter(g => !g.excluded).flatMap(g => {
    if (!g.tally) return summariseGroup(g).results.map(r => ({g, r}));
    if (seen.has(g.tally.key)) return [];
    seen.add(g.tally.key);
    return g.tally.results.map(r => ({g, r}));
  });
}

/** Outcome counts over every comparison the Benchmarks page counts in its
 * tally, how many of those are formulas the structured SAT examples do not
 * decide (untimed, counted as refused), and the competitor families measured. */
export async function benchmarkTally() {
  const byKey = new Map((await loadComparisons()).map(g => [g.key, g]));
  const groups = BENCHMARK_ORDER.flatMap(key => [byKey.get(key), byKey.get(`${key}@threads`)]).filter(Boolean);
  const tally = {win: 0, loss: 0, level: 0, only: 0, behind: 0, none: 0};
  const rivals = new Set();
  let refusedFormulas = 0;
  for (const {r} of tallyResults(groups)) {
    tally[r.outcome]++;
    if (r.refusedFormula) refusedFormulas++;
    for (const arm of r.rivals) rivals.add(solverFamily(arm));
  }
  return {tally, total: Object.values(tally).reduce((a, b) => a + b, 0), refusedFormulas, rivals: [...rivals]};
}

/** Every comparison as normalised groups, keyed by claim key. */
export async function loadComparisons() {
  const sources = [
    ['matched-solver-comparisons.json', normaliseMatched],
    ['matched-z3-comparisons.json', normaliseZ3],
    ['datalog-scaling.json', d => scalingGroups(d, 'datalog', 'mean')],
    ['datalog-z3-scaling.json', z3ScalingGroups],
    ['access-operation-comparison.json', d => scalingGroups(d, 'access', 'median')],
    ['capacity-selection-comparison.json', normaliseCapacity],
    ['smtlib-z3-comparison.json', normaliseSmt],
    ['sat-structured-comparison.json', normaliseSat],
    ['sat-frobenius-published.json', normaliseFrobenius],
  ];
  const settled = await Promise.allSettled(sources.map(([name, fn]) => fetchJson(name).then(fn)));
  const groups = [];
  settled.forEach((s, i) => s.status === 'fulfilled' ? groups.push(...s.value) : console.warn(`Comparison data unavailable: ${sources[i][0]}`, s.reason));
  return groups;
}

// ---------------------------------------------------------------------------
// Comparison of one row. Outcomes: `win`, `loss`, `level` (the stated
// intervals overlap), `only` (Ergodis completed and no competitor did),
// `behind` (a competitor completed and Ergodis did not), `none`.

export const measured = arm => arm && arm.status === 'ok' && Number.isFinite(arm.ms) && arm.ms > 0;
const overlap = (a, b) => a.interval && b.interval && a.interval[0] <= b.interval[1] && b.interval[0] <= a.interval[1];

export function compareRow(row) {
  const ours = row.arms.find(a => a.id === 'ergodis');
  const rivals = row.arms.filter(a => a.id !== 'ergodis' && !a.self && !a.reference);
  const done = rivals.filter(measured).sort((a, b) => a.ms - b.ms);
  const best = done[0] ?? null;
  const incomplete = rivals.filter(a => !measured(a));
  let outcome;
  if (measured(ours) && best) outcome = overlap(ours, best) ? 'level' : ours.ms < best.ms ? 'win' : 'loss';
  else if (measured(ours)) outcome = rivals.length ? 'only' : 'none';
  else outcome = best ? 'behind' : 'none';
  const ratio = measured(ours) && best ? Math.max(ours.ms, best.ms) / Math.min(ours.ms, best.ms) : null;
  return {ours, best, ratio, outcome, incomplete, rivals};
}

/** One line per solver family whose runs did not finish, e.g. "Z3: no optimum proved within 5 s in all six settings". */
export function incompleteLine(rows, group) {
  const families = new Map();
  for (const row of rows) {
    const {rivals} = compareRow(row);
    for (const arm of rivals) {
      const f = solverFamily(arm);
      if (!families.has(f)) families.set(f, {arms: new Set(), failedRows: 0, rows: 0, statuses: new Set(), partial: new Set()});
      families.get(f).arms.add(arm.label);
    }
    const byFamily = new Map();
    for (const arm of rivals) { const f = solverFamily(arm); byFamily.set(f, [...(byFamily.get(f) ?? []), arm]); }
    for (const [f, arms] of byFamily) {
      const e = families.get(f); e.rows++;
      const failed = arms.filter(a => !measured(a));
      if (failed.length === arms.length) { e.failedRows++; failed.forEach(a => e.statuses.add(statusText(a, group))); }
      else failed.forEach(a => { e.partial.add(a.label); e.statuses.add(statusText(a, group)); });
    }
  }
  const lines = [];
  for (const [f, e] of families) {
    if (!e.failedRows && !e.partial.size) continue;
    const status = [...e.statuses].join('; ');
    const settings = e.arms.size > 1 ? (e.failedRows ? ` in ${e.arms.size === 2 ? 'both' : `all ${spell(e.arms.size)}`} settings` : '') : '';
    const where = rows.length === 1 ? '' : e.failedRows === rows.length ? ' on every input' : e.failedRows ? ` on ${spell(e.failedRows)} of ${spell(rows.length)} inputs` : '';
    if (e.failedRows) lines.push(`${f}: ${status}${settings}${where}`);
    else {
      const byPrefix = new Map();
      for (const label of e.partial) { const [head, ...rest] = label.split(', '); byPrefix.set(head, [...(byPrefix.get(head) ?? []), rest.join(', ')]); }
      lines.push(`${[...byPrefix].map(([head, tails]) => tails.filter(Boolean).length ? `${head}, ${tails.join(' and ')}` : head).join('; ')}: ${status}`);
    }
  }
  return lines;
}

/** Counts of outcomes over a group's rows, plus the win ratio range. */
export function summariseGroup(group) {
  const results = group.rows.map(row => ({row, ...compareRow(row)}));
  const by = outcome => results.filter(r => r.outcome === outcome);
  const wins = by('win'), losses = by('loss'), level = by('level'), only = by('only'), behind = by('behind'), none = by('none');
  const range = list => list.length ? [Math.min(...list.map(r => r.ratio)), Math.max(...list.map(r => r.ratio))] : null;
  return {results, wins, losses, level, only, behind, none, winRange: range(wins), lossRange: range(losses)};
}

// ---------------------------------------------------------------------------
// Sentences.

const ratioRange = ([lo, hi]) => formatRatio(lo) === formatRatio(hi) ? formatRatio(lo) : `${formatRatio(lo)} to ${formatRatio(hi)}`;
const lower = s => s.charAt(0).toLowerCase() + s.slice(1);

/** The verdict for one compared row, as HTML. */
export function rowVerdict(c, group) {
  const name = c.best ? escape(c.best.label.replace(/^Python (.+), budget (\d+)$/, (_, solver, n) => `${solver}, ${NUMBER_WORDS[n] ?? n} ${+n === 1 ? 'thread' : 'threads'}`)) : '';
  switch (c.outcome) {
    case 'win': return `<strong>Ergodis is ${formatRatio(c.ratio)} faster</strong> than ${name}: ${formatMs(c.ours.ms)} against ${formatMs(c.best.ms)}.`;
    case 'loss': return `<strong>${name}${name.includes(',') ? ',' : ''} is ${formatRatio(c.ratio)} faster</strong> than Ergodis: ${formatMs(c.best.ms)} against ${formatMs(c.ours.ms)}.`;
    case 'level': return `<strong>Level with ${name}</strong>: ${formatMs(c.ours.ms)} against ${formatMs(c.best.ms)}. Their measured ranges overlap.`;
    case 'only': return `<strong>Only Ergodis finished</strong>, in ${formatMs(c.ours.ms)}.`;
    case 'behind': return c.ours?.status === 'refused'
      ? `<strong>Ergodis refused</strong> (${escape(c.ours.note || 'unsupported input')}); ${name} took ${formatMs(c.best.ms)}.`
      : `<strong>Ergodis did not finish</strong>; ${name} took ${formatMs(c.best.ms)}.`;
    default: {
      if (!c.ours?.budgets) return 'No completed comparison on this input.';
      const rival = c.rivals.filter(a => a.budgets).sort((a, b) => b.budgets[1] - a.budgets[1])[0];
      return `<strong>No solver proved every budget</strong>: Ergodis proved ${c.ours.budgets[1]} of 16${rival ? `, ${escape(solverFamily(rival))} at best ${rival.budgets[1]}` : ''}.`;
    }
  }
}

/** The verdict across a whole group, as HTML. */
export function groupVerdict(group) {
  const s = summariseGroup(group);
  const n = group.rows.length;
  const plural = group.unit ?? 'inputs';
  if (n === 1) return s.none.length ? 'No completed comparison.' : rowVerdict(s.results[0], group);
  if (s.none.length === n) return 'No completed comparison.';
  if (s.wins.length === n) return `Ergodis is faster on all ${spell(n)} ${plural} (${ratioRange(s.winRange)}).`;
  // The first count names the inputs it is out of.
  const parts = [], on = k => parts.length ? `on ${spell(k)}` : `on ${spell(k)} of ${spell(n)} ${plural}`;
  if (s.wins.length) parts.push(`faster ${on(s.wins.length)} (${ratioRange(s.winRange)})`);
  if (s.only.length) parts.push(`the only solver to finish ${on(s.only.length)}`);
  if (s.level.length) parts.push(`level ${on(s.level.length)}`);
  if (s.losses.length) parts.push(`slower ${on(s.losses.length)} (${ratioRange(s.lossRange)})`);
  const sentences = [];
  if (parts.length) sentences.push(`Ergodis is ${parts.length < 2 ? parts[0] : `${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}`}.`);
  if (s.behind.length) sentences.push(`${parts.length ? 'It' : 'Ergodis'} ${s.behind.every(r => r.ours?.status === 'refused') ? 'refused' : 'did not finish'} ${spell(s.behind.length)}.`);
  if (s.none.length) sentences.push(`On ${spell(s.none.length)}, no solver proved the full answer.`);
  return sentences.join(' ');
}

function claimRow(group, wanted) {
  if (!wanted) return null;
  const w = wanted.trim().toLowerCase();
  if (group.scaling) {
    if (w === 'largest') return group.rows.at(-1);
    const n = Number(w.replace(/[, ]/g, ''));
    return group.rows.find(r => r.x === n) ?? null;
  }
  return group.rows.find(r => r.label.toLowerCase() === w || r.human.toLowerCase() === w) ?? null;
}

function renderClaim(el, groups) {
  const raw = el.dataset.claim.trim();
  const key = raw.includes(':') ? raw : `matched:${raw}`;
  const related = el.dataset.relation === 'related';
  const group = groups.find(g => g.key === key);
  el.classList.add('claim-block');
  if (!group) {
    console.warn(`Claim block: no comparison group "${raw}"`);
    el.innerHTML = '<p class="claim-missing">Comparison unavailable.</p>';
    return;
  }
  const link = `/ergodis/demos/benchmarks#${escape(group.anchor)}`;
  const relation = related ? `<p class="claim-relation">Measured on a related problem, not on the example above.</p>` : '';
  const note = el.dataset.note ? `<p class="claim-note">${escape(el.dataset.note)}</p>` : '';
  let body;
  if (group.scaling) {
    const threads = groups.find(g => g.key === `${key}@threads`);
    const row = claimRow(group, el.dataset.row) ?? group.rows.at(-1);
    if (el.dataset.row && !claimRow(group, el.dataset.row)) console.warn(`Claim block: no row "${el.dataset.row}" in "${raw}"; using the largest size`);
    const trow = threads?.rows.find(r => r.x === row.x);
    const lines = [[group, row, 'One thread each'], ...(trow ? [[threads, trow, 'Each engine at its best thread count']] : [])]
      .map(([g, r, label]) => `<li><span class="claim-panel">${label}.</span> ${rowVerdict(compareRow(r), g)}</li>`).join('');
    const fails = incompleteLine([row], group);
    body = `<p class="claim-lead">${escape(group.title)}, ${escape(row.human)}${row.derived ? `, ${count(row.derived)} derived` : ''}.</p><ul class="claim-lines">${lines}</ul>${fails.length ? `<p class="claim-incomplete">${escape(fails.join('. '))}.</p>` : ''}`;
  } else {
    const row = claimRow(group, el.dataset.row);
    if (el.dataset.row && !row) console.warn(`Claim block: no row "${el.dataset.row}" in "${raw}"; summarising the group`);
    if (row) {
      const c = compareRow(row);
      const fails = incompleteLine([row], group);
      body = `<p class="claim-lead">${escape(group.title)}: ${escape(lower(row.human))}.</p><p class="claim-verdict">${rowVerdict(c, group)}</p>${fails.length ? `<p class="claim-incomplete">${escape(fails.join('. '))}.</p>` : ''}`;
    } else {
      const fails = incompleteLine(group.rows, group);
      body = `<p class="claim-lead">${escape(group.title)}.</p><p class="claim-verdict">${groupVerdict(group)}</p>${fails.length ? `<p class="claim-incomplete">${escape(fails.join('. '))}.</p>` : ''}`;
    }
  }
  el.innerHTML = `${relation}${body}${note}<p class="claim-link"><a href="${link}">All results and method</a></p>`;
  el.dataset.claimReady = 'true';
}

const STYLE = `
.claim-block { border-top: 1px solid var(--c-border); padding-top: .8rem; max-width: 80ch; font-size: var(--c-fs-small); line-height: 1.45; color: var(--c-text-2); }
.claim-block p { margin: 0; }
.claim-block p + p, .claim-block ul + p, .claim-block p + ul { margin-top: .3rem; }
.claim-block .claim-lead { color: var(--c-text); }
.claim-block strong { color: var(--c-text); font-weight: 600; }
.claim-block ul.claim-lines { margin: .3rem 0 0; padding-left: 1rem; }
.claim-block .claim-panel { color: var(--c-muted); }
.claim-block .claim-relation { font-size: var(--c-fs-meta); color: var(--c-muted); }
.claim-block .claim-incomplete, .claim-block .claim-note { font-size: var(--c-fs-meta); color: var(--c-muted); }
.claim-block .claim-link { font-size: var(--c-fs-meta); }
.claim-block .claim-link a { color: var(--c-accent); }
.claim-missing { color: var(--c-muted); font-size: var(--c-fs-small); }
`;
function installStyle() {
  if (document.getElementById('demos-claim-style')) return;
  const style = document.createElement('style');
  style.id = 'demos-claim-style';
  style.textContent = STYLE;
  document.head.append(style);
}

/** Fill every `[data-claim]` element under `root`. */
export async function hydrateClaims(root = document) {
  const blocks = [...root.querySelectorAll('[data-claim]')];
  if (!blocks.length) return;
  installStyle();
  let groups = [];
  try { groups = await loadComparisons(); } catch (error) { console.warn('Comparison data unavailable', error); }
  for (const el of blocks) {
    try { renderClaim(el, groups); }
    catch (error) { console.warn(`Claim block "${el.dataset.claim}" failed`, error); el.innerHTML = '<p class="claim-missing">Comparison unavailable.</p>'; }
  }
}
