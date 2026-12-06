// Evolve in action: curated races, each the same exact search with and without
// Evolve. Each race runs live at full speed in the lab's own runners while its
// timeline (samples, proved shortcuts, finishes) is recorded; the chart replays
// that recording at a slowed pace that never runs ahead of what was measured.
// Every number shown is measured time.

import {CssBreakpointController} from '/ergodis/css-breakpoint.mjs';
import {formatElapsedTime} from '/ergodis/evolve-progress.mjs';
import {renderPublishedBenchmark} from '/ergodis/race-ui.mjs';
import {certificateInventory, verifyCertificates} from '/ergodis/proof-certificates.mjs';
import {formatMs, formatRatio} from '/ergodis/demos-assets/kit/claims.js';
import {sha256} from '/ergodis/vendor/noble-hashes/sha2.js';
import {openPane, closePane, boundPicture, joinPicture, orbitPicture, describeMove, mapEquation, counterexample, counterexamplePicture, factorTiles, matrixCanvas} from '/ergodis/demos-assets/evolve/pane.js';
import {provedVersions, regionOf, equationHTML, lineage, admissionTimes, lineagePicture, envelope, envelopePicture, classPicture, classEquations, gridCells, mathify, formulaText} from '/ergodis/demos-assets/evolve/theorems.js';
import {symmetricCorrelationSource} from '/ergodis/hadamard-source.mjs';
import {constructMarkup, runConstruct, kroneckerFactors, sparseSource, openSession, discover} from '/ergodis/demos-assets/evolve/construct.js';
import {verifyOriginal} from '/ergodis/parameterization-view.mjs';
import {reductionRace, reductionPane} from '/ergodis/demos-assets/evolve/reduction.js';

const count = n => Number(n).toLocaleString('en-US');
const compact = n => {
  const v = Number(n);
  for (const [size, word] of [[1e12, 'trillion'], [1e9, 'billion'], [1e6, 'million']]) if (v >= size) return `${Number((v / size).toPrecision(v / size < 10 ? 2 : 3))} ${word}`;
  return count(v);
};
const spell = n => ['zero', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine'][n] ?? count(n);
const cap1 = s => s.charAt(0).toUpperCase() + s.slice(1);
// Race times use one format everywhere, so a time reads the same in every place.
const seconds = formatElapsedTime;
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text !== undefined) e.textContent = text; return e; };
const hash = value => Array.from(sha256(new TextEncoder().encode(JSON.stringify(value))), x => x.toString(16).padStart(2, '0')).join('');
const SPEEDS = [[1, 'Real time'], [1 / 3, '1/3'], [1 / 10, '1/10'], [1 / 30, '1/30'], [1 / 100, '1/100']];
const speedName = s => s === 1 ? 'real time' : `1/${Math.round(1 / s)} speed`;

// ---------------------------------------------------------------------------
// Race recording: what the runners report, in measured seconds.

function recorder() {
  return {
    arms: {evolved: {points: [], finish: null}, baseline: {points: [], finish: null}},
    events: [], setupMs: null,
    point(arm, x, y, avoided) { this.arms[arm].points.push({x, y, avoided}); },
    setPoints(arm, points) { this.arms[arm].points = points; },
    event(e) { if (!this.events.some(o => o.key === e.key)) this.events.push(e); this.events.sort((a, b) => a.t - b.t); },
    finish(arm, t, done) { this.arms[arm].finish = {t, done}; },
    /** The latest measured time every unfinished arm has reached. */
    frontier() {
      const open = Object.values(this.arms).filter(a => !a.finish);
      if (!open.length) return Math.max(...Object.values(this.arms).map(a => a.finish.t));
      return Math.min(...open.map(a => a.points.at(-1)?.x ?? -1));
    },
    started() { return Object.values(this.arms).some(a => a.points.length); },
    end() { return Object.values(this.arms).every(a => a.finish) ? Math.max(...Object.values(this.arms).map(a => a.finish.t)) : Infinity; },
  };
}

// ---------------------------------------------------------------------------
// The races.

function hadamardRace(order, opts) {
  return {
    kind: 'hadamard', clockScope: 'Current runs time the complete matrix output, but not JSON conversion or independent checking. Saved records keep the timing boundary they were recorded with', order, ...opts,
    chart: {title: 'Candidates checked', yScale: 'log', yMax: 1e11, yTicks: [0, 1e3, 1e6, 1e9, 1e11], xMin: 0.001, xMax: opts.cap ?? 10},
    avoidedLabel: 'candidates ruled out without checking them',
    async run(rec, signal) {
      const {runHadamardRace} = await import('/ergodis/hadamard-runner.mjs');
      return runHadamardRace(order / 4, {signal, timeLimitMs: (this.cap ?? 90) * 1000, onProgress: p => {
        if (Number.isFinite(p.setup_ms)) rec.setupMs = p.setup_ms;
        rec.point(p.arm, p.seconds, Number(p.state.tested), Number(p.state.pruned));
        if (p.promotion) rec.event({key: 'join', kind: 'join', data: {join: p.promotion, total: Number(p.state.total), blockOrder: order / 4}, arm: p.arm, t: p.promotion.seconds, y: Number(p.state.tested),
          title: 'Proved: match rows in pairs',
          text: `Proved safe and switched in at ${seconds(p.promotion.seconds)}: the condition is an exact sum over four rows, so Evolve splits it into two pairs and only joins pairs whose sums fit together, instead of checking every combination.`});
        if (p.finished || (p.state.state && p.state.state !== 'running')) rec.finish(p.arm, p.seconds, p.state.state === 'found');
      }});
    },
    summarise(raw) {
      const ev = raw.results.find(r => r.arm === 'evolved'), bl = raw.results.find(r => r.arm === 'baseline');
      return {
        arms: {evolved: {t: ev.seconds, done: ev.state.state === 'found'}, baseline: {t: bl.seconds, done: bl.state.state === 'found'}},
        doneText: 'found a matrix',
        payoffTail: ev.events.length ? `One proved shortcut ruled out ${compact(ev.state.pruned)} candidates without checking them.` : '',
        shortcuts: {proposed: ev.events.length, refuted: 0, safe: ev.events.length, used: ev.events.length},
        matrix: (ev.state.matrix ? ev : bl).state.matrix,
      };
    },
    claims(raw) {
      const n = raw.order, joins = raw.results.reduce((k, r) => k + r.events.length, 0);
      return [`Every entry of the ${n} × ${n} matrix is +1 or −1, and every two rows are orthogonal: HHᵀ = ${n}I.`,
        joins ? 'The pair-matching shortcut was rechecked against the original equations.' : null];
    },
  };
}

let catalog = null;
async function loadBenchmark(id, name) {
  catalog ??= fetch('/ergodis/published-benchmarks.json').then(r => { if (!r.ok) throw Error('The published benchmarks could not be loaded.'); return r.json(); });
  const c = await catalog, b = c.benchmarks.find(x => x.id === id);
  return {model: b.inputs[0].model, context: {...b, name, inputs: b.inputs.map(({model, ...rest}) => rest), selected_direction: 'Z-type logical errors',
    license: c.license, license_text: c.license_text, notice_text: c.notice_text, notice_url: c.notice_url, license_url: c.license_url}};
}

function codeRace(benchmark, qubits, opts) {
  return {
    kind: 'code', clockScope: 'Current runs time the complete support and orbit-premise output, but not JSON conversion or independent checking. Saved records keep the timing boundary they were recorded with', benchmark, qubits, radius: 20, ...opts,
    chart: {title: 'Starting qubits still to search', yScale: 'log', yMax: qubits, yTicks: [0, 1, 10, 100, qubits], xMin: 0.0005, xMax: opts.cap ?? 1},
    avoidedLabel: 'starting qubits skipped as equivalent',
    async run(rec, signal) {
      const {model} = await loadBenchmark(this.benchmark, this.codeName);
      rec.model = model;
      const {runCssDistanceRace} = await import('/ergodis/css-runner.mjs');
      const prior = this.prior?.(model) ?? null;
      this.lastPrior = prior;
      const raw = await runCssDistanceRace(model, {signal, radius: this.radius, timeLimitMs: (this.cap ?? 90) * 1000, priorKnowledge: prior, breakpoint:this.breakpoint??null, onProgress: p => {
        if (Number.isFinite(p.setup_ms)) rec.setupMs = p.setup_ms;
        const s = p.state;
        rec.point(p.arm, p.seconds, s.roots_pending, s.coordinates - s.representatives);
        if (p.event) {
          const {previous_representatives: before, representatives: after} = p.event;
          rec.event({key: `sym${p.event.receipt.epoch}`, kind: 'symmetry', epoch: p.event.receipt.epoch, data: {images: p.event.receipt.proposal.images, anchors: p.event.receipt.anchors, before: p.event.previous_representatives, after: p.event.representatives}, arm: p.arm, t: p.event.seconds, y: s.roots_pending,
            title: `Proved: symmetry, ${before} → ${after}`,
            text: `${p.event.preparation?'Rechecked and installed before the race':'Proved safe and switched in at '+seconds(p.event.seconds)}: the code looks the same after moving its qubits this way, so starting qubits it maps onto each other have the same answer. ${before} starting qubits become ${after}${after === 1 ? '; one is enough' : ''}.`});
        }
        if (s.complete || ['time limit reached', 'stopped by user'].includes(s.stop_reason)) rec.finish(p.arm, p.seconds, s.complete);
      }});
      // Carried proposals are checked during preparation. Accepted reductions
      // appear as events; rejected or redundant proposals remain in the list.
      if (this.agent) {
        const pts = rec.arms.evolved.points, first = (pts.find(q => q.x > 0) ?? pts[0])?.x ?? 0;
        const at = Math.min(first, ...rec.events.map(e => e.t));
        const key = images => JSON.stringify(images);
        // The check takes conjectures in the order given, so each verdict follows the one before it.
        let after = at;
        this.chosen.forEach((c, i) => {
          const status = raw.proposals[i]?.status, images = key(Array.from({length: 144}, (_, j) => c.images(j)));
          if (status === 'admitted') {
            const ev = raw.results.find(r => r.arm === 'evolved').events.find(e => key(e.receipt.proposal.images) === images);
            const e = ev && rec.events.find(x => x.key === `sym${ev.receipt.epoch}`);
            if (e) after = e.t;
            if (e) Object.assign(e, {conj: c.id, verdict: 'proved', title: 'Your conjecture: proved',
              text: `Your conjecture “${c.label}” ${ev.preparation?'was checked and installed before the race':'was proved safe and switched in at '+seconds(e.t)}: ${ev.previous_representatives} starting qubits became ${ev.representatives}.`});
          } else if (status === 'checked-no-gain') {
            rec.event({key: `nogain-${c.id}`, kind: 'nogain', arm: 'evolved', t: after + 1e-7 * (i + 1), y: this.qubits, conj: c.id, verdict: 'nogain', title: 'Proved, nothing to save',
              text: `Your conjecture “${c.label}” was proved safe, but the symmetries already in use cover it, so there was nothing left for it to save.`});
          } else if (status === 'rejected') {
            rec.event({key: `refuted-${c.id}`, kind: 'refuted', arm: 'evolved', t: after + 1e-7 * (i + 1), y: this.qubits, refuted: true, conj: c.id, verdict: 'refuted', title: 'Your conjecture: refuted',
              text: `Your conjecture “${c.label}” was refuted before the search could use it: it turns at least one parity check into a pattern the code does not check. It could not change the answer.`});
          }
        });
      }
      return raw;
    },
    summarise(raw) {
      const ev = raw.results.find(r => r.arm === 'evolved'), bl = raw.results.find(r => r.arm === 'baseline');
      const status = k => raw.proposals.filter(p => p.status === k).length, late = raw.late_knowledge.length;
      const d = ev.state.distance, k = ev.events.length;
      return {
        arms: {evolved: {t: ev.seconds, done: ev.state.complete}, baseline: {t: bl.seconds, done: bl.state.complete}},
        doneText: d == null ? `no error up to ${raw.radius}` : `distance ${d}`,
        payoffTail: k ? `The ${qubits} starting qubits fall into ${ev.state.representatives === 1 ? 'one group' : `${ev.state.representatives} groups`} under ${spell(k)} proved ${k === 1 ? 'symmetry' : 'symmetries'}, so ${ev.state.representatives === 1 ? 'one is' : `${ev.state.representatives} are`} enough. The distance is ${d ?? `more than ${raw.radius}`}.` : `The distance is ${d ?? `more than ${raw.radius}`}.`,
        shortcuts: {proposed: raw.proposals.filter(p => p.status !== 'discovery-unavailable').length + late, refuted: status('rejected'), safe: status('admitted') + status('checked-no-gain') + late, used: k},
        published: {radius: raw.radius, arms: [[ev, 'with Evolve'], [bl, 'without Evolve']].map(([r, label]) => ({label, seconds: r.seconds, complete: r.state.complete,
          result: r.state.complete ? (r.state.distance == null ? `> ${raw.radius}` : String(r.state.distance)) : (r.state.distance == null ? 'unresolved' : `≤ ${r.state.distance}`),
          witness: r.state.complete && r.state.distance != null, symmetries: r.arm === 'evolved' ? r.events.length : 0}))},
      };
    },
    claims(raw, result) {
      const ev = raw.results.find(r => r.arm === 'evolved'), d = ev.state.distance, k = ev.events.length;
      const exact = result.claims.find(c => c.startsWith('Minimum distance independently recomputed'));
      return [d != null ? `The weight-${d} logical error was replayed against the original parity checks: no check sees it, yet it changes the stored information.` : null,
        k ? (k === 1 ? 'The symmetry used was rebuilt and rechecked against the code.' : `Each of the ${k} symmetries used was rebuilt and rechecked against the code.`) : null,
        exact ? 'The distance was also recomputed independently from the structure of the code.' : null];
    },
  };
}

function fleetRaceFor({workload, target, structural = true, steps = 25, extras = null, compileNote = false, classNote = false, learn = false}) {
  return {
  kind: 'fleet', clockScope: 'The times include the complete dense output, but not JSON conversion or checking', speed: 1 / 30, extras, learn, fleetOptions: {workload, target, structural, steps},
  chart: {title: 'Unanswered pool sizes', yScale: 'linear', yMax: 625, yTicks: [0, 125, 250, 375, 500, 625], xMin: 0.001, xMax: 1},
  avoidedLabel: 'pool sizes answered without solving them',
  async run(rec, signal) {
    const response = await fetch('/ergodis/workloads.json', {signal});
    if (!response.ok) throw Error('The workload could not be loaded.');
    const model = (await response.json()).find(w => w.id === workload).input;
    const {runReductionComparison} = await import('/ergodis/evolve-runner.mjs');
    const {readTrace} = await import('/ergodis/evolve-progress.mjs');
    let receipts = [];
    const take = (trace, baseline) => {
      // A carried-over weight bound is recorded without its required capacity, so its
      // formula is rebuilt from the exclusion receipt that cites it.
      const formula = evidence => {
        const d = trace.discovery?.find(e => e.evidence === evidence), r = (trace.evidence ?? receipts).find(x => x.sha256 === evidence);
        if (d?.formula && !d.formula.startsWith('Resource weights')) return d.formula;
        if (r?.weights) return `${r.weights.map((w, k) => `${w} × ${['CPU', 'GPU', 'Transfer'][k]}`).join(' + ')} ≥ ${r.required}`;
        return d?.formula;
      };
      const carried = evidence => trace.discovery?.find(e => e.evidence === evidence)?.origin === 'retained';
      for (const [raw, arm] of [[trace, 'evolved'], [baseline, 'baseline']]) {
        if (!raw) continue;
        const t = readTrace(raw);
        rec.setPoints(arm, t.samples.map(s => ({x: s.elapsed_s, y: Number(s.remaining), avoided: Number(s.eliminated)})));
        if(arm==='evolved')rec.events=rec.events.filter(e=>e.kind!=='bound');
        if (arm === 'evolved') for (const s of t.samples) if (s.newly_eliminated > 0n && s.reduction && !['answer-reuse', 'representation-switch'].includes(s.reduction.kind)) {
          const f = formula(s.reduction.evidence);
          const ft = f && formulaText(f);
          const old = carried(s.reduction.evidence);
          rec.event({key: s.reduction.evidence, kind: 'bound', formula: f, carried: old, arm, t: s.elapsed_s, y: Number(s.remaining), title: ft ? `${old ? 'Carried over' : 'Proved'}: ${ft}` : 'Proved: a bound',
            text: `${old ? `Carried over from run ${(this.runIndex ?? 2) - 1}, rechecked and switched in at` : 'Proved safe and switched in at'} ${seconds(s.elapsed_s)}${ft ? `: ${ft}` : ''}. It answers ${count(s.newly_eliminated)} pool ${s.newly_eliminated === 1n ? "size" : "sizes"} at once, without solving ${s.newly_eliminated === 1n ? "it" : "them"}.`});
        }
        const last = t.samples.at(-1);
        if (raw.solve_complete || raw.complete || last?.remaining === 0n) rec.finish(arm, raw.solve_elapsed_s ?? last.elapsed_s, true);
      }
      rec.setupMs = Math.max(trace.setup_ms ?? 0, baseline?.setup_ms ?? 0);
    };
    // The runner's controller shares this thread, so progress is read at most
    // every 150 ms (the trace is cumulative) to keep page work out of its times.
    let pending = null, timer = null;
    const onProgress = ({trace, baseline, evidence}) => { if (evidence) receipts = evidence; pending = {trace, baseline}; timer ??= setTimeout(() => { timer = null; take(pending.trace, pending.baseline); }, 150); };
    const raw = await runReductionComparison(model, {signal, target: target ?? model.query.target, steps, structural, onProgress, phaseTimings: new URL(location.href).searchParams.has('race-timing'), ...(this.prior ? {priorKnowledge: this.prior, continueDiscovery: false, compiled: Boolean(this.compiled)} : {})}).finally(() => clearTimeout(timer));
    take(raw, raw.baseline);
    return raw;
  },
  summarise(raw) {
    const last = raw.samples.at(-1), total = Number(raw.initial_states);
    const status = k => raw.discovery.filter(e => e.status === k).length, used = status('admitted');
    const ruled = Number(last?.eliminated ?? 0), build = raw.query_domain?.build_ms;
    const shared = Number.isFinite(build) && build / 1000 > 0.4 * raw.solve_elapsed_s;
    return {
      arms: {evolved: {t: raw.solve_elapsed_s, done: Boolean(raw.solve_complete)}, baseline: {t: raw.baseline.solve_elapsed_s, done: Boolean(raw.baseline.complete ?? raw.baseline.solve_complete)}},
      doneText: 'every pool size answered',
      payoffTail: raw.warm_start ? learnedPayoff(raw, this.runIndex ?? 2) : `${used ? `${cap1(spell(used))} proved ${used === 1 ? 'shortcut' : 'shortcuts'} answered ${count(ruled)} of ${count(total)} pool sizes without solving them.` : ''}${classNote && raw.structure_evidence ? ` The ${count(raw.model.families.length)} jobs fall into ${spell(raw.structure_evidence.distinct_blocks)} load types, found from the jobs themselves.` : ''}${compileNote && raw.bound_compilation ? ` The ${count(raw.bound_compilation.admitted_rules)} bounds proved safe compile to ${spell(raw.bound_compilation.active_rules)} that are tightest somewhere; every other one is dominated.` : ''}${shared ? ' Both sides first build the same capacity table, so the time saved is far smaller than the solving saved.' : ''}`,
      shortcuts: {proposed: raw.discovery.length, refuted: status('rejected'), safe: used + status('checked-no-gain'), used},
    };
  },
  claims(raw) {
    const excluded = (raw.evidence ?? []).reduce((n, e) => n + e.excluded_indices.length, 0), witnesses = raw.witness_evidence?.length ?? 0;
    return [`Each of the ${count(excluded)} pool sizes answered by a shortcut was rechecked against the shortcut that answered it.`,
      witnesses ? `${count(witnesses)} schedules found by the search were replayed against the original jobs.` : null];
  },
  };
}
const fleetRace = fleetRaceFor({workload: 'inference-288', target: 240});

/** The payoff of a run that started from an earlier run's compiled bounds. */
function learnedPayoff(raw, run) {
  if(!raw.warm_start.discovery_enabled)return `The run rechecked ${spell(raw.warm_start.rechecked_rules)} retained bounds, with discovery switched off. Full source witnesses are checked in every run.`;
  const fresh = raw.discovery.filter(e => e.origin !== 'retained'), better = fresh.filter(e => e.status === 'admitted');
  const proved = fresh.filter(e => e.status === 'checked-no-gain').length, refuted = fresh.filter(e => e.status === 'rejected').length;
  const solved = raw.queries?.length ?? 0, feasible = (raw.queries ?? []).filter(q => q.scheduled >= raw.target).length;
  const head = `Run ${run} started from the ${spell(raw.warm_start.rechecked_rules)} bounds run ${run - 1} compiled, rechecked each before use, and kept discovering.`;
  return better.length
    ? `${head} It proved ${spell(better.length)} new ${better.length === 1 ? 'bound' : 'bounds'} that rule out more; the lineage in each flyout marks them “run ${run}”.`
    : `${head} It checked ${count(fresh.length)} new proposals (${count(proved)} proved, ${count(refuted)} refuted) and none ruled out anything the carried bounds had not: no better parameters this time. Of the ${count(solved)} pool sizes it still had to solve, ${count(feasible)} can run ${count(raw.target)} jobs, so no bound can rule them out; ${solved - feasible ? `the other ${count(solved - feasible)} fall short, but no proposal it checked proved that` : 'none were left for a bound to remove'}.`;
}
const theoremsRace = fleetRaceFor({workload: 'discovery-192', target: 160, compileNote: true, learn: true, extras: [['All bounds together', 'envelope']]});
const loadTypesRace = fleetRaceFor({workload: 'compute-216', target: 108, structural: false, compileNote: true, classNote: true, extras: [['The load types', 'classes'], ['All bounds together', 'envelope']]});

// The visitor plays the agent: conjectured symmetries of the 144-qubit code go
// into the Evolve thread at the start of the race, with Evolve's own discovery
// off. The race's checker proves or refutes each one before it can be used.
const GRID = 72, COLUMNS = 12;
const CONJECTURES = [
  {id: 'row', label: 'Shift every qubit one step along its row of the code’s grid', images: i => Math.floor(i / GRID) * GRID + Math.floor((i % GRID) / COLUMNS) * COLUMNS + ((i % COLUMNS) + 1) % COLUMNS, checked: true},
  {id: 'column', label: 'Shift every qubit one row down the grid', images: i => Math.floor(i / GRID) * GRID + ((i % GRID) + COLUMNS) % GRID},
  {id: 'list', label: 'Shift every qubit one place along the numbered list of all 144', images: i => (i + 1) % 144, checked: true},
  {id: 'halves', label: 'Swap the two halves of the code', images: i => (i + GRID) % 144},
  {id: 'pair', label: 'Swap qubits 0 and 1, leave the rest', images: i => i === 0 ? 1 : i === 1 ? 0 : i},
];
const agentRace = {
  ...codeRace('css-qdist-144', 144, {speed: 1 / 100, codeName: 'The 144-qubit bivariate bicycle code'}),
  agent: true,
  selected() { return CONJECTURES.filter(c => this.panel?.querySelector(`input[value="${c.id}"]`)?.checked); },
  prior(model) {
    const source = hash(model), chosen = this.selected();
    this.chosen = chosen;
    const events = chosen.map((c, i) => {
      const body = {source_sha256: source, proposal: {kind: 'coordinate-permutation.v1', images: Array.from({length: 144}, (_, j) => c.images(j))}, anchors: [], epoch: i + 1};
      return {receipt: {...body, sha256: hash(body)}};
    });
    return {kind: 'css-distance-race', source_sha256: source, results: [{arm: 'evolved', events}], late_knowledge: []};
  },
};

// Reuse the construction found at 16 × 16: the same Kronecker family of 2 × 2
// factors is proposed at 128 × 128 and the resulting matrix is checked against
// every row-orthogonality equation at that size. The structure-discovery module
// cannot take a source this large, so the page builds the instantiation and
// checks it with the lab's independent Gram check; the plain arm is the
// Hadamard search of the first race, with Evolve, at the same order.
function reuseRace(order, opts) {
  const k = Math.log2(order);
  return {
    kind: 'reuse', clockScope: 'The times include JSON conversion', order, ...opts,
    armLabels: {evolved: 'Reusing the construction', baseline: 'Search without it'},
    chart: {title: 'Verified matrix yet? The reused family counts only once it is re-checked at the new size', yScale: 'linear', yMax: 1, yTicks: [0, 1], yLabels: {0: 'verified', 1: 'not yet'}, left: 76, xMin: 0.0005, xMax: opts.cap},
    avoidedLabel: 'signs fixed by the reused construction, all checked',
    async discovery(signal) {
      const cached = this.construct.lastRun;
      if (cached?.factors) return {run: cached.run, factors: cached.factors, cached: true};
      const opened = await openSession(sparseSource(16));
      signal.addEventListener('abort', () => opened.session.close(), {once: true});
      try { const run = await discover(16, opened.call); return {run, factors: kroneckerFactors(run.certificate.program, 16), cached: false}; }
      finally { opened.session.close(); }
    },
    async run(rec, signal) {
      const found = await this.discovery(signal);
      if (signal.aborted) throw new DOMException('Cancelled', 'AbortError');
      if (!found.factors) throw Error('The 16 × 16 family is not a Kronecker product of 2 × 2 factors, so it cannot be reused this way.');
      const {run, factors} = found;
      // Timed: build the proposal at the new size, then check every row pair.
      const t0 = performance.now(), at = () => (performance.now() - t0) / 1000;
      const sign = p => run.solution.assignment[p] ? -1 : 1;
      const tiles = factors.map(f => f.map(row => row.map(sign)));
      const chosen = Array.from({length: k}, (_, j) => tiles[j % tiles.length]);
      rec.point('evolved', 0, 1, 0);
      rec.event({key: 'proposed', kind: 'reuse-proposed', data: {factors: chosen, order}, arm: 'evolved', t: at(), y: 1, title: 'Proposed: reuse the family',
        text: `Proposed: reuse the 16 × 16 family as a product of ${spell(k)} 2 × 2 factors (${order} = 2^${k}). It is a proposal, not an assumption: nothing is used until it is checked at ${order} × ${order}.`});
      const matrix = new Array(order * order);
      for (let r = 0; r < order; r++) for (let c = 0; c < order; c++) {
        let v = 1;
        for (let j = 0; j < k; j++) { const bit = k - 1 - j; v *= chosen[j][(r >> bit) & 1][(c >> bit) & 1]; }
        matrix[r * order + c] = v;
      }
      const built = at();
      const {verifyHadamard} = await import('/ergodis/hadamard-runner.mjs');
      verifyHadamard(matrix, order);
      const checked = at();
      rec.event({key: 'checked', kind: 'reuse-checked', data: {factors: chosen, matrix, order}, arm: 'evolved', t: checked, y: 0, title: `Checked: HHᵀ = ${order}I`,
        text: `Checked at ${order} × ${order} in ${seconds(checked - built)}: every one of the ${count(order * (order - 1) / 2)} row pairs is orthogonal, so HHᵀ = ${order}I. The proposal is now proved for this size.`});
      rec.point('evolved', checked, 0, order * order);
      rec.finish('evolved', checked, true);
      // The plain arm: the first race's Hadamard search, with Evolve, at the same order.
      const {runHadamardRace} = await import('/ergodis/hadamard-runner.mjs');
      const plain = await runHadamardRace(order / 4, {signal, single: true, legacyBoundary: true, timeLimitMs: this.cap * 1000, onProgress: p => {
        if (Number.isFinite(p.setup_ms)) rec.setupMs = p.setup_ms;
        rec.point('baseline', p.seconds, p.state.state === 'found' ? 0 : 1, 0);
        if (p.finished) rec.finish('baseline', p.seconds, p.state.state === 'found');
      }});
      const plainArm = plain.results[0];
      return {kind: 'construction-reuse', clock_scope: 'clock includes JSON', order, matrix, factors: chosen, source_family: {certificate: run.certificate, assignment: run.solution.assignment, cached: found.cached},
        reuse: {build_s: built, check_s: checked - built, total_s: checked}, plain: {seconds: plainArm.seconds, state: plainArm.state.state, tested: plainArm.state.tested, setup_ms: plain.setup_ms}};
    },
    summarise(raw) {
      const done = raw.plain.state === 'found';
      return {
        arms: {evolved: {t: raw.reuse.total_s, done: true}, baseline: {t: raw.plain.seconds, done}},
        doneText: 'verified matrix',
        payoffTail: `The family found at 16 × 16 was reused as a proposal and re-checked at ${raw.order} × ${raw.order}; building it took ${seconds(raw.reuse.build_s)} and checking every row pair ${seconds(raw.reuse.check_s)}.`,
        shortcuts: null,
        matrix: raw.matrix,
      };
    },
    certificates(raw) { return 2; },
    async verify(raw) {
      const opened = await openSession(sparseSource(16));
      try { await opened.call('check-array', {certificate: raw.source_family.certificate, assignment: raw.source_family.assignment}); } finally { opened.session.close(); }
      const {verifyHadamard} = await import('/ergodis/hadamard-runner.mjs');
      verifyHadamard(raw.matrix, raw.order);
      return {claims: []};
    },
    claims(raw) {
      return ['The 16 × 16 family and its solution were rechecked by the structure-discovery module.',
        `Every entry of the ${raw.order} × ${raw.order} matrix is +1 or −1, and every two rows are orthogonal: HHᵀ = ${raw.order}I. This check is independent of the proposal.`];
    },
  };
}

const RACES = [
  {id: 'hadamard-84', card: ['Build an 84 × 84 Hadamard matrix', 'Seconds without Evolve, a blink with it'],
    framing: 'A Hadamard matrix is a square of +1s and −1s in which every two rows agree in exactly half their positions; such matrices underlie error-correcting codes and signal design. This construction has 46 billion candidates, and almost none of them work.',
    race: hadamardRace(84, {speed: 1 / 30})},
  {id: 'hadamard-104', card: ['Go to 104 × 104', 'Unresolved at 20 s without Evolve'],
    framing: 'The same question at order 104, where the candidates run into the trillions. The plain search gets a 20-second cap.',
    race: hadamardRace(104, {speed: 1 / 3, cap: 20})},
  {id: 'construct', card: ['Discover a construction', 'From equations alone to a 16 × 16 design'],
    framing: 'Fill a 16 × 16 table with +1s and −1s so that every two rows are orthogonal. That is 256 unknown signs, 120 equations and about 10^77 possible assignments. Evolve looks for a small family of tables that can work, refutes the ones that cannot, and checks its answer against every original equation.',
    race: {kind: 'construct', size: 16, ladder: [4, 8, 16], speed: 1 / 30}},
  {id: 'reuse', card: ['Use the construction at 128 × 128', 'A discovered family, reused and re-checked'],
    framing: 'Take the family Evolve found for the 16 × 16 table, a product of 2 × 2 factors, and propose it at 128 × 128. The larger matrix is checked against every orthogonality equation at the new size; the family is reused as a proposal, not assumed. The other side runs the Hadamard search from the first race at the same order, with a 20-second cap. This construction only reaches orders that are powers of two; order 84 is not one, which is why Evolve has to discover a different structure in <a href="?race=hadamard-84" data-goto="hadamard-84">the first race</a>.',
    race: reuseRace(128, {speed: 1 / 100, cap: 20})},
  {id: 'code-144', card: ['Measure a 144-qubit quantum code', 'Against published solvers'],
    framing: 'A quantum code’s distance is the fewest qubit errors that can corrupt the stored information without any check noticing. Proving it means ruling out every lighter error. This is the 144-qubit bivariate bicycle code, proposed for long-lived quantum memory.',
    race: codeRace('css-qdist-144', 144, {speed: 1 / 100, codeName: 'The 144-qubit bivariate bicycle code'})},
  {id: 'code-288', card: ['Measure a 288-qubit quantum code', 'No published solver finished'],
    framing: 'The same question for the 288-qubit bivariate bicycle code. In the published benchmark, no solver configuration finished within its two-hour timeout. The plain search here gets a 25-second cap.',
    race: codeRace('css-qdist-288', 288, {speed: 1 / 10, cap: 25, codeName: 'The 288-qubit bivariate bicycle code'})},
  {id: 'fleet', card: ['Size CPU and GPU pools', '625 scheduling problems at once'],
    framing: 'Each of 288 inference jobs can run on a CPU or a GPU worker. Which of 625 pool sizes, 25 CPU sizes by 25 GPU sizes, can run at least 240 of them? Every pool size is its own scheduling problem.',
    race: fleetRace},
  {id: 'theorems', card: ['Synthesize theorems', 'Interlocking bounds, tightened as it runs'],
    framing: 'Which mixes of CPU and GPU slots can run at least 160 of 192 mixed jobs? Evolve proves inequalities about the jobs themselves and tightens their coefficients generation by generation. Each proved inequality rules out a slice of the 625 pool sizes.',
    race: theoremsRace},
  {id: 'load-types', card: ['Collapse jobs into load types', '216 jobs, three kinds, one budget surface'],
    framing: 'The same question for 216 CPU or GPU jobs and a target of 108. Evolve notices that the jobs come in only a few load types, and proves bounds that answer most pool sizes without solving them.',
    race: loadTypesRace},
  {id: 'access-equivalent', card: ['Reduce an access audit', 'Equivalent accounts, proved from the facts'],
    framing: 'The question is who can reach what in an organisation of 51,707 accounts with nested groups and roles. Answering it takes a Datalog evaluation that derives 340,346 rows, with a certificate that the core checker verifies. Evolve proposes which argument positions hold an entity, the check refutes the ones a rule would break, and Ergodis evaluates accounts with the same memberships and roles only once. The result is expanded back into a certificate over the original facts and checked like any other.',
    race: reductionRace('equivalent', {speed: 1 / 10, cap: 4})},
  {id: 'access-symmetric', card: ['Find symmetric teams', '50,000 people through a handful of units'],
    framing: 'The question is who can reach which of 34 tools in a company of 50,000 people. The company has 1,187 teams across six departments, with team managers, engineers on call and contractors, and each department’s role issues its working tools on top of the company’s. Plain evaluation derives every person’s access, about 860,000 rows. Evolve renames groups, roles and tools to find people who become identical once their teams and departments are matched. The check proves each match as a map, in both directions, on the person’s cone of groups, roles and tools. Ergodis evaluates only the representatives, then expands the result to a certificate over the original facts and checks it like any other. Both sides pay for every step, including the search. Running the race again reuses the admitted reduction, which stays bound to these facts. The reduction pays off on a first query because many teams here share one shape of access; with few repeated teams, the search would cost more than it saves.',
    race: reductionRace('symmetric', {speed: 1 / 10, cap: 4, model: '/ergodis/demos-assets/evolve/company-model.js'})},
  {id: 'agent', card: ['Be the agent', 'Propose shortcuts; watch them checked'],
    framing: 'Some of these statements about the 144-qubit code are true symmetries and some are not. Evolve’s own discovery is switched off, so the Evolve side can only use what you propose, and only once the check has proved it.',
    race: agentRace},
];

// ---------------------------------------------------------------------------
// The replay chart: measured time on a logarithmic axis, drawn up to a cursor.

const SVG = 'http://www.w3.org/2000/svg';
function recordedSeries(rec) {
  const history=(rec.history??[]).filter(r=>r.seriesKind!==rec.seriesKind),colour=kind=>kind==='compiled'?'var(--eg-d3)':kind==='learned'?'var(--eg-d4)':'var(--eg-d1)';
  if(!history.length)return [{record:rec,arm:'baseline',label:'Search without Evolve',color:'var(--race-control)',opacity:1},{record:rec,arm:'evolved',label:rec.seriesKind==='compiled'?'Compiled shortcuts':rec.seriesKind==='learned'?'Learned shortcuts':'First Evolve race',color:colour(rec.seriesKind),opacity:1}];
  return [{record:history[0],arm:'baseline',label:'Search without Evolve',color:'var(--race-control)',opacity:.33},...history.map(record=>({record,arm:'evolved',label:record.seriesKind==='compiled'?'Compiled shortcuts':record.seriesKind==='learned'?'Learned shortcuts':'First Evolve race',color:colour(record.seriesKind),opacity:.33})),{record:rec,arm:'evolved',label:rec.seriesKind==='compiled'?'Compiled shortcuts':'Learned shortcuts',color:colour(rec.seriesKind),opacity:1}];
}

function drawChart(host, rec, cursor, cfg, speedText) {
  const series=recordedSeries(rec);
  const W = Math.max(300, Math.round(host.clientWidth || 640)), narrow = W < 560, H = narrow ? 300 : 282, L = cfg.left ?? 54, R = 18, T = 28, B = narrow ? 64 : 46;
  const pw = W - L - R, ph = H - T - B;
  const xmax = Math.max(...series.map(s=>s.record.end()<Infinity?s.record.end():0),cfg.xMax, rec.end() < Infinity ? rec.end() : 0, rec.frontier() > 0 ? rec.frontier() : 0);
  const xmin = cfg.xMin, lx = Math.log10(xmax / xmin);
  const X = t => L + pw * Math.min(1, Math.max(0, Math.log10(Math.max(t, xmin) / xmin) / lx));
  const Y = cfg.yScale === 'log' ? v => T + ph - ph * Math.log10(1 + Math.max(0, v)) / Math.log10(1 + cfg.yMax) : v => T + ph - ph * Math.max(0, v) / cfg.yMax;
  // One persistent SVG per chart: the base layer is redrawn every frame, while
  // shortcut rings live in their own layer and persist, so hover, focus and
  // clicks survive the redraw.
  let svg = host._svg;
  if (!svg || !host.contains(svg)) {
    svg = document.createElementNS(SVG, 'svg');
    host._base = document.createElementNS(SVG, 'g'); host._ringLayer = document.createElementNS(SVG, 'g');
    svg.append(host._base, host._ringLayer); host._rings = new Map(); host._svg = svg;
    host.replaceChildren(svg);
  }
  svg.setAttribute('viewBox', `0 0 ${W} ${H}`); svg.setAttribute('role', 'group');
  svg.setAttribute('aria-label', `${cfg.title} over measured time, with and without Evolve`);
  const base = host._base; base.replaceChildren();
  host._onRing = cfg.onRing;
  const node = (name, attrs, text) => { const e = document.createElementNS(SVG, name); for (const [k, v] of Object.entries(attrs)) if (v != null) e.setAttribute(k, v); if (text !== undefined) e.textContent = text; base.append(e); return e; };
  const fmtY = v => v >= 1e3 ? new Intl.NumberFormat('en-US', {notation: 'compact', maximumFractionDigits: 0}).format(v) : String(v);
  for (const v of cfg.yTicks) { const y = Y(v); node('line', {x1: L, x2: W - R, y1: y, y2: y, class: 'grid'}); node('text', {x: L - 8, y: y + 4, 'text-anchor': 'end', class: 'tick'}, cfg.yLabels?.[v] ?? fmtY(v)); }
  let lastLabel = -Infinity;
  for (let e = Math.ceil(Math.log10(xmin)); e <= Math.floor(Math.log10(xmax)); e++) {
    const t = 10 ** e, x = X(t);
    node('line', {x1: x, x2: x, y1: T + ph, y2: T + ph + 5, class: 'axis'});
    if (x - lastLabel > 46) { node('text', {x, y: T + ph + 18, 'text-anchor': 'middle', class: 'tick'}, t < 1 ? `${t * 1000} ms` : `${t} s`); lastLabel = x; }
  }
  if (W < 560) { node('text', {x: L, y: H - 22, class: 'tick'}, 'Measured time, logarithmic'); node('text', {x: L, y: H - 4, class: 'speed'}, speedText); }
  else { node('text', {x: L, y: H - 6, class: 'tick'}, 'Measured time, logarithmic'); node('text', {x: W - R, y: H - 6, 'text-anchor': 'end', class: 'speed'}, speedText); }
  // The cap is drawn only once a shown arm has stopped at it unresolved.
  const capHit = cfg.cap && series.some(({record, arm}) => { const f = record.arms[arm].finish; return f && !f.done && (record !== rec || f.t <= cursor); });
  if (capHit) { const x = X(cfg.cap); node('line', {x1: x, x2: x, y1: T - 6, y2: T + ph, class: 'cap'}); node('text', {x: x - 4, y: T + ph - 6, 'text-anchor': 'end', class: 'tick'}, `${cfg.cap} s cap`); }
  for (const {record,arm,color,opacity} of series) {
    const a = record.arms[arm],time=record===rec?cursor:Infinity,pts=a.points.filter(p=>p.x<=time);
    if (!pts.length) continue;
    const stop=Math.min(time,a.finish&&a.finish.t<=time?a.finish.t:time);
    let d = `M${X(pts[0].x).toFixed(1)},${Y(pts[0].y).toFixed(1)}`;
    for (const p of pts.slice(1)) d += `H${X(p.x).toFixed(1)}V${Y(p.y).toFixed(1)}`;
    d += `H${X(stop).toFixed(1)}`;
    node('path', {d, class: `series ${arm}`,style:`stroke:${color};opacity:${opacity}`,'data-series':arm==='baseline'?'baseline':record.seriesKind??'evolved'});
  }
  const allMarkers=series.filter(s=>s.arm==='evolved').flatMap((s,i)=>s.record.events.filter(e=>s.record!==rec||e.t<=cursor).map(e=>({...e,key:i+':'+e.key,sourceKey:e.key,opacity:s.opacity,_record:s.record})));
  const fired=[];
  for(const event of allMarkers){
    const near=fired.find(p=>p._record===event._record&&Math.hypot(X(p.t)-X(event.t),Y(p.y)-Y(event.y))<22);
    if(near){near.clusterCount=(near.clusterCount??1)+1;}
    else fired.push({...event,clusterCount:1});
  }
  const shown = new Set();
  fired.forEach((e, i) => {
    let ring = host._rings.get(e.key);
    if (!ring) {
      ring = document.createElementNS(SVG, 'g');
      ring.setAttribute('tabindex', '0'); ring.setAttribute('role', 'button');
      for (const [cls, r] of [['event-hit', 13], ['event-ring', 7]]) { const c = document.createElementNS(SVG, 'circle'); c.setAttribute('r', r); c.setAttribute('class', cls); ring.append(c); }
      const num = document.createElementNS(SVG, 'text'); num.setAttribute('y', 3.5); num.setAttribute('text-anchor', 'middle'); num.setAttribute('class', 'event-num'); ring.append(num);
      const open = () => { host._selected = ring._event.key; markSelected(host); host._onRing?.({...ring._event,key:ring._event.sourceKey??ring._event.key}, ring); };
      ring.addEventListener('click', open);
      ring.addEventListener('keydown', ev => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); open(); } });
      host._rings.set(e.key, ring); host._ringLayer.append(ring);
    }
    ring._event = e; shown.add(e.key);ring.style.opacity=e.opacity??1;
    ring.setAttribute('transform', `translate(${X(e.t).toFixed(1)},${Y(e.y).toFixed(1)})`);
    ring.setAttribute('class', `event${e.refuted ? ' refuted' : ''}${host._selected === e.key ? ' selected' : ''}`);
    ring.setAttribute('aria-label', `${e.clusterCount>1?e.clusterCount+' shortcuts near this point':e.title}. Show the proof`);
    const marker=e.clusterCount>1?String(e.clusterCount):'•';if(ring.lastChild.textContent!==marker)ring.lastChild.textContent=marker;
  });
  for (const [key, ring] of host._rings) if (!shown.has(key)) { ring.remove(); host._rings.delete(key); }
  // The latest shortcut's label sits in its own band above the plot, so it never
  // covers rings or lines. The only vertical marks are the arms' finish lines.
  const latest=allMarkers.filter(e=>e._record===rec).at(-1);
  if (latest) {
    const x = X(latest.t), y = Y(latest.y), labelY = T - 14;
    const width = Math.min(W - L - R, latest.title.length * (narrow ? 6.2 : 6.8));
    node('text', {x: L, y: labelY, class: 'callout', textLength: latest.title.length * 6.8 > W - L - R ? width : null, lengthAdjust: 'spacingAndGlyphs'}, latest.title);
  }
  for (const {record,arm,color,opacity} of series) {
    const f = record.arms[arm].finish;
    if (!f || record===rec&&f.t>cursor) continue;
    const x = X(f.t);
    node('line', {x1: x, x2: x, y1: T - 4, y2: T + ph, class: `finish ${arm}`,style:`stroke:${color};opacity:${opacity}`});

  }
  if (cursor < rec.end() && cursor > 0) {
    const x = X(cursor);
    node('line', {x1: x, x2: x, y1: T, y2: T + ph, class: 'cursor'});
  }
}

function markSelected(host) {
  for (const [key, ring] of host._rings ?? []) ring.classList.toggle('selected', key === host._selected);
}

// ---------------------------------------------------------------------------
// Panels.

let busy = false;
const panels = new Map();

function panelMarkup(spec) {
  const r = spec.race;
  return `<section class="race-panel" data-race="${spec.id}" aria-labelledby="t-${spec.id}" hidden>
    <h2 id="t-${spec.id}">${spec.card[0]}</h2>
    <p class="framing">${spec.framing}</p>
    ${r.clockScope ? `<p class="muted race-clock">${r.clockScope}.</p>` : ''}
    ${r.agent ? `<fieldset class="conjectures"><legend>Your conjectures</legend><p class="conj-intro">You play the agent: tick the conjectures to hand to Evolve. They are checked before the timed search starts. Only symmetries proved safe can shorten the search.</p><ul>${CONJECTURES.map(c => `<li><label><input type="checkbox" value="${c.id}"${c.checked ? ' checked' : ''}> <span>${c.label}</span></label><span class="verdict" data-verdict="${c.id}"></span></li>`).join('')}</ul></fieldset>` : ''}
    <div class="race-actions">
      <button class="primary" type="button" data-role="start">Start the race</button>
      <span class="speed-control" role="radiogroup" aria-label="Replay speed" data-role="speeds">${SPEEDS.map(([s, label]) => `<button type="button" role="radio" data-speed="${s}">${label}</button>`).join('')}</span>
      <button type="button" data-role="skip" hidden>Skip to end</button>
      <button type="button" data-role="replay" hidden>Replay</button>
      ${r.learn ? '<button type="button" data-role="learn" hidden>Race again, starting from what it learned</button><button type="button" data-role="compiled" hidden>Race again with compiled shortcuts</button>' : ''}
      <span class="status" data-role="status" role="status"></span>
    </div>
    ${r.kind==='code'?`<fieldset data-role="breakpoint-tools"><legend>Pause a live search</legend>
      <label><input type="checkbox" data-role="pause-on-proposal"> Pause when a symmetry is proposed</label>
      <p data-role="pause-status" role="status">A proposal is checked before it can change the search.</p>
      <textarea data-role="pause-proposal" aria-label="Conjecture to check" rows="3" hidden></textarea>
      <button type="button" data-role="pause-check" hidden>Check conjecture</button>
      <button type="button" data-role="pause-resume" hidden>Resume</button>
      <button type="button" data-role="pause-detach" hidden>Remove breakpoint</button>
      <button type="button" data-role="pause-rearm" hidden>Re-arm</button>
    </fieldset>`:''}
    <div class="live" data-role="live" hidden>
      <div class="arms" data-role="arms"></div>
      <p class="avoided"><strong data-role="avoided">0</strong> <span>${r.avoidedLabel}</span></p>
      <div class="race-chart" data-role="chart"></div>
      <ol class="narration" data-role="narration" aria-live="polite"></ol>
      ${r.extras ? `<p class="extras" data-role="extras" hidden>${r.extras.map(([label, kind]) => `<button type="button" data-extra="${kind}">${label}</button>`).join(' ')}</p>` : ''}
    </div>
    <div class="result" data-role="result" hidden>
      <p class="payoff" data-role="payoff"></p>
      <p class="shortcuts" data-role="shortcuts"></p>
      <p class="status" data-role="setup"></p>
    </div>
    ${['hadamard', 'reuse'].includes(r.kind) ? `<figure class="matrix" data-role="picture" hidden><canvas aria-label="The ${r.order} × ${r.order} matrix found: coloured cells are +1, plain cells −1"></canvas><figcaption data-role="caption"></figcaption></figure>` : ''}
    <details class="proof" data-role="proof"><summary>See the proof</summary>
      <div class="proof-body">
        <p class="proof-line"><span data-role="cert-count">Run the race to produce its certificates.</span> <button type="button" data-role="verify" disabled>Verify</button> <button type="button" data-role="download" disabled>Download</button></p>
        <p class="status" data-role="verify-status" role="status"></p>
        <ul class="proof-claims" data-role="verify-claims"></ul>
        <ol class="cert-shortcuts" data-role="cert-shortcuts" hidden></ol>
      </div>
    </details>
    ${r.kind === 'code' && !r.agent ? '<div class="published-part"><h3>Against published solvers</h3><div class="published" data-role="published"></div></div>' : ''}
  </section>`;
}

const role = (root, name) => root.querySelector(`[data-role="${name}"]`);

function paintMatrix(root, matrix, n) {
  const figure = role(root, 'picture'), canvas = figure.querySelector('canvas');
  canvas.width = n; canvas.height = n;
  const ctx = canvas.getContext('2d'), css = getComputedStyle(document.documentElement);
  const plus = css.getPropertyValue('--eg-d1').trim() || css.getPropertyValue('--c-accent').trim() || '#225899';
  const minus = css.getPropertyValue('--c-surface-2').trim() || '#efebe2';
  for (let r = 0; r < n; r++) for (let c = 0; c < n; c++) { ctx.fillStyle = matrix[r * n + c] === 1 ? plus : minus; ctx.fillRect(c, r, 1, 1); }
  role(root, 'caption').textContent = `Verified HHᵀ = ${n}I · ${count(n * n)} entries · coloured cells are +1, plain cells −1`;
  figure.hidden = false;
}

function proofPanel(root, race, id, raw) {
  const entries = race.certificates ? {length: race.certificates(raw)} : certificateInventory(raw);
  const verify = role(root, 'verify'), download = role(root, 'download'), status = role(root, 'verify-status'), list = role(root, 'verify-claims');
  role(root, 'cert-count').textContent = `${count(entries.length)} ${entries.length === 1 ? 'certificate' : 'certificates'}`;
  status.textContent = ''; status.dataset.state = 'pending'; list.replaceChildren();
  verify.disabled = false; download.disabled = false;
  verify.onclick = async () => {
    verify.disabled = true; status.textContent = 'Checking…'; list.replaceChildren();
    await new Promise(resolve => requestAnimationFrame(resolve));
    const started = performance.now();
    try {
      const result = race.verify ? await race.verify(raw) : await verifyCertificates(raw);
      status.textContent = `All certificates check out, in ${formatMs(performance.now() - started)}, outside the timed race.`;
      status.dataset.state = 'passed';
      list.replaceChildren(...race.claims(raw, result).filter(Boolean).map(text => el('li', null, text)));
    } catch (error) {
      status.textContent = `The check failed: ${error.message}`;
      status.dataset.state = 'failed';
    } finally { verify.disabled = false; }
  };
  download.onclick = () => {
    const url = URL.createObjectURL(new Blob([JSON.stringify(raw, null, 2)], {type: 'application/json'}));
    const a = document.createElement('a'); a.href = url; a.download = `ergodis-evolve-${id}-certificates.json`; a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };
}

async function showPublished(root, race, run) {
  const box = role(root, 'published');
  if (!box) return;
  try {
    const {context} = await loadBenchmark(race.benchmark, race.codeName);
    renderPublishedBenchmark(box, {benchmark: context, radius: run?.radius ?? race.radius, arms: run?.arms ?? [], recorded: false});
    box.removeAttribute('style');
    for (const p of box.querySelectorAll('p.muted')) p.textContent = p.textContent.replace('; its times include problem setup', '; its times are race times, without problem setup');
  } catch (error) {
    box.textContent = 'The published results could not be loaded.';
    console.warn(error);
  }
}

function fillShortcuts(p, {proposed, refuted, safe, used}) {
  p.replaceChildren();
  const part = (n, label) => { const s = el('span'); s.append(el('strong', null, count(n)), ` ${label}`); return s; };
  p.append('Shortcuts: ', part(proposed, 'proposed'), ' · ', part(refuted, 'refuted'), ' · ', part(safe, 'proved safe'), ' · ', part(used, 'used'));
}

function armRows(host, rec, cursor, doneText, labels) {
  host.replaceChildren(...recordedSeries(rec).map(({record,arm,label,color,opacity}) => {
    const a=record.arms[arm],f=a.finish&&(record!==rec||a.finish.t<=cursor)?a.finish:null,row=el('div',`arm ${arm}`);row.style.opacity=opacity;
    const key=el('span',`race-key${arm==='baseline'?' control':''}`,rec.history?label:labels?.[arm]??(arm==='evolved'?'With Evolve':'Without Evolve'));key.style.color=color;
    row.append(key,el('strong',null,f?(f.done?`${seconds(f.t)} · ${doneText}`:`unresolved at ${seconds(f.t)} cap`):rec.started()?`searching · ${seconds(Math.max(0,cursor))}`:'preparing'));return row;
  }));
}

// Replay speed per race: chosen before, during or after a race. Every frame of
// the replay reads it, so a change takes effect at once.
const chosenSpeed = new Map(), recordings = new Map();
let replaying = null;

/** Animate a recording at the chosen speed until it ends; `liveDone` reports
 * whether the live run has finished, `failed` whether it failed. */
function animate(root, race, id, rec, liveDone, failed) {
  const status = role(root, 'status'), chart = role(root, 'chart'), skip = role(root, 'skip');
  const token = {skipped: false};
  replaying = token;
  skip.hidden = false;
  skip.onclick = () => {
    token.skipped = true;
    // Jumping to the live point keeps following it at real time from then on.
    if (!liveDone()) { chosenSpeed.set(id, 1); for (const b of role(root, 'speeds')?.children ?? []) b.setAttribute('aria-checked', String(Number(b.dataset.speed) === 1)); }
  };
  role(root, 'narration').replaceChildren();
  if (race.agent) for (const c of root.querySelectorAll('[data-verdict]')) { const chosen = race.chosen?.some(x => x.id === c.dataset.verdict); c.textContent = chosen ? 'waiting for the check' : ''; c.dataset.state = chosen ? 'waiting' : ''; }
  const evolvedFinish = () => rec.arms.evolved.finish?.t ?? Infinity;
  let cursor = 0, last = null, narrated = 0;
  return new Promise((resolve,reject) => {
    let lastPaint = 0;
    const drawFrame = now => {
      const speed = chosenSpeed.get(id) ?? race.speed;
      const dt = last === null ? 0 : Math.min(0.1, (now - last) / 1000); last = now;
      const frontier = rec.frontier();
      let mode;
      if (!rec.started()) mode = 'preparing';
      else if (token.skipped) { cursor = frontier; mode = 'live'; }
      else if (cursor < evolvedFinish() * 1.15 || speed === 1) { cursor += dt * speed; mode = 'slow'; }
      // After Evolve finishes, compress the long tail, scaled by the chosen
      // speed and never slower than the chosen speed itself.
      else { cursor = Math.max(Math.max(cursor, 1e-4) * 10 ** (dt / 1.2 * Math.min(1, speed / race.speed)), cursor + dt * speed); mode = 'fast'; }
      if (rec.started()) cursor = Math.min(cursor, Math.max(frontier, 0));
      const end = rec.end();
      const done = liveDone() && cursor >= end;
      if (done) cursor = end;
      if (now - lastPaint > 50 || done) {
        lastPaint = now;
        // Before the live run ends there is no end to skip to: jump to the live point.
        skip.textContent = liveDone() ? 'Skip to end' : 'Jump to live';
        const label = done ? 'Replay finished · times are measured' : mode === 'preparing' ? 'Preparing both searches'
          : cursor >= frontier - 1e-9 && mode !== 'slow' ? 'Live, real time · times are measured'
          : mode === 'fast' ? 'Fast-forwarding · times are measured' : `Replayed at ${speedName(speed)} · times are measured`;
        drawChart(chart, rec, cursor, {...race.chart, cap: race.cap, armLabels: race.armLabels, onRing: (e, trigger) => showShortcut(root, race, id ?? race.id, e._record??rec, e, trigger)}, label);
        armRows(role(root, 'arms'), rec, cursor, race.doneText ?? 'done', race.armLabels);
        refreshPane(rec);
        const pts = rec.arms.evolved.points.filter(p => p.x <= cursor);
        role(root, 'avoided').textContent = compact(pts.at(-1)?.avoided ?? 0);
        const fired=rec.events.filter(e=>e.t<=cursor);
        while (narrated < fired.length) {
          const e = fired[narrated++];
          role(root, 'narration').append(narrationItem(root, race, id, rec, e));
          const chip = e.conj && root.querySelector(`[data-verdict="${e.conj}"]`);
          if (chip) { chip.dataset.state = e.verdict; chip.textContent = {proved: `proved safe · switched in at ${seconds(e.t)}`, nogain: 'proved safe · nothing left to save', refuted: 'refuted · could not change the answer'}[e.verdict]; }
        }
        status.textContent = mode === 'preparing' ? 'Preparing both searches…' : '';
      }
      if (done || failed() || replaying !== token) { if (replaying === token) { replaying = null; skip.hidden = true; } resolve(); return; }
      requestAnimationFrame(frame);
    };
    const frame=now=>{try{drawFrame(now);}catch(error){replaying=null;skip.hidden=true;reject(error);}};
    requestAnimationFrame(frame);
  });
}

async function runRace(spec) {
  if (busy) return;
  const {race, id} = spec, root = panels.get(id);
  const start = role(root, 'start'), status = role(root, 'status'), chart = role(root, 'chart'), skip = role(root, 'skip'), speeds = role(root, 'speeds');
  busy = true; for (const p of panels.values()) role(p, 'start').disabled = true;
  const token = {cancelled: false}, controller = new AbortController();
  current = {id, kind: 'race', token, controller};
  root.dataset.state = 'running';
  start.textContent = 'Racing…'; start.hidden = false;
  status.textContent = 'Preparing both searches…';
  role(root, 'result').hidden = true; role(root, 'live').hidden = false;
  role(root, 'picture') && (role(root, 'picture').hidden = true);
  role(root, 'narration').replaceChildren();
  for (const b of ['verify', 'download']) role(root, b).disabled = true;
  role(root, 'cert-count').textContent = 'Run the race to produce its certificates.';
  role(root, 'verify-status').textContent = ''; role(root, 'verify-claims').replaceChildren();
  root.querySelectorAll('.conjectures input').forEach(i => { i.disabled = true; });

  const rec = recorder();
  if(race.kind==='fleet'){rec.history=[...(race.history??[])];rec.seriesKind=race.compiled?'compiled':race.prior?'learned':'evolved';}
  let raw = null, failure = null, finished = false;
  role(root, 'replay').hidden = true;
  if (role(root, 'extras')) role(root, 'extras').hidden = true;
  if (role(root, 'learn')) role(root, 'learn').hidden = true;
  if (role(root, 'compiled')) role(root, 'compiled').hidden = true;
  root.querySelector('[data-compiled-result]')?.remove();
  race.breakpoint=null;
  if(race.kind==='code'&&role(root,'pause-on-proposal').checked){
    const pauseStatus=role(root,'pause-status'),proposal=role(root,'pause-proposal');
    const controls=['pause-check','pause-resume','pause-detach','pause-rearm'];
    let pauseId;
    const host=new CssBreakpointController({plan:{schema:'ergodis-attack-plan-v0',name:'proposal-pause',role:'diagnostic',output:'predicate',program:[{op:'field',name:'pending_proposals'},{op:'const',value:0},{op:'gt'}]},onStatus:s=>{
      if(s.state==='quiescing')pauseStatus.textContent='Waiting for the current search calls to finish…';
      if(s.state==='paused'){
        pauseId=s.pause.id;pauseStatus.textContent=`Paused before admission. Solver work: ${s.solver_work_ms.map(formatMs).join(' / ')}. Inspect the conjecture, check it, then resume.`;
        proposal.value=JSON.stringify(host.pendingProposals()[0]??{},null,2);proposal.hidden=false;
        controls.forEach(k=>role(root,k).hidden=false);
      }
      if(s.state==='resumed'){pauseId=null;pauseStatus.textContent='Search resumed from the held frontier. The breakpoint is disarmed.';role(root,'pause-resume').hidden=true;role(root,'pause-check').hidden=true;}
    }});
    const action=async run=>{try{return await run();}catch(e){pauseStatus.textContent=e.message;}};
    role(root,'pause-check').onclick=()=>action(async()=>{const result=await host.inject(JSON.parse(proposal.value),pauseId);pauseStatus.textContent=`Conjecture: ${result.status}. Search remains held.`;});
    role(root,'pause-resume').onclick=()=>action(()=>host.resume(pauseId));
    role(root,'pause-detach').onclick=()=>action(async()=>{await host.detach();pauseStatus.textContent='Breakpoint removed. An existing hold still needs Resume.';});
    role(root,'pause-rearm').onclick=()=>action(async()=>{await host.rearm();pauseStatus.textContent='Breakpoint armed for the next matching safe point.';});
    race.breakpoint=host;
  }
  const live = race.run(rec, controller.signal).then(r => { raw = r; rec.raw = r; }, e => { failure ??= e; });
  await animate(root, race, id, rec, () => raw || failure, () => !!failure).catch(error=>{failure=error;controller.abort();});
  await live;
  if (token.cancelled) return false;
  try {
    if (failure) throw failure;
    const summary = race.summarise(raw);
    if (race.agent && !race.chosen.length) summary.payoffTail = `${summary.payoffTail} No conjectures were given, so both sides ran the plain search.`;
    const {arms} = summary;
    let head;
    if (arms.evolved.done && arms.baseline.done) {
      const r = arms.baseline.t / arms.evolved.t;
      head = r >= 1.05 ? `With Evolve: ${seconds(arms.evolved.t)} against ${seconds(arms.baseline.t)}, ${formatRatio(r)} sooner.`
        : r <= 1 / 1.05 ? `With Evolve: ${seconds(arms.evolved.t)} against ${seconds(arms.baseline.t)} without, ${formatRatio(1 / r)} slower.`
        : `Both searches took about the same time: ${seconds(arms.evolved.t)} with Evolve, ${seconds(arms.baseline.t)} without.`;
    } else if (arms.evolved.done) head = race.armLabels ? `${race.armLabels.evolved}: ${seconds(arms.evolved.t)}. ${race.armLabels.baseline}: unresolved at the ${seconds(arms.baseline.t)} cap.` : `With Evolve: ${seconds(arms.evolved.t)}. Without Evolve: unresolved at the ${seconds(arms.baseline.t)} cap.`;
    else head = `Neither search finished within ${seconds(arms.evolved.t)}.`;
    if(race.kind==='fleet'&&rec.history?.length){const first=rec.history[0].raw.baseline.solve_elapsed_s,control=raw.baseline.solve_elapsed_s,learned=[...rec.history].reverse().find(r=>r.seriesKind==='learned');head+=` The plain search, rerun as a control, took ${seconds(control)}, against ${seconds(first)} on the first run, a drift of ${((control/first-1)*100).toFixed(1)}%.`;if(race.compiled){head=`With compiled shortcuts, the search took ${seconds(raw.solve_elapsed_s)}${learned?`, against ${seconds(learned.raw.solve_elapsed_s)} when reusing learned shortcuts, so it was ${raw.solve_elapsed_s>learned.raw.solve_elapsed_s?'slower':'faster'} by ${seconds(Math.abs(raw.solve_elapsed_s-learned.raw.solve_elapsed_s))}`:''}. Kernel emission and loading, and the retained proof checks, finish before this race. The times include table construction, witness checks and browser first-use costs. The plain search, rerun as a control, took ${seconds(control)}, against ${seconds(first)} on the first run, a drift of ${((control/first-1)*100).toFixed(1)}%.`; }}
    role(root, 'payoff').textContent = `${head} ${summary.payoffTail}`.trim();
    if (summary.shortcuts) fillShortcuts(role(root, 'shortcuts'), summary.shortcuts); else role(root, 'shortcuts').textContent = '';
    role(root, 'setup').textContent = Number.isFinite(rec.setupMs) ? `Problem setup took ${formatMs(rec.setupMs)} before both searches started and is not counted in these times.` : '';
    role(root, 'result').hidden = false;
    if (summary.matrix) paintMatrix(root, summary.matrix, raw.order);
    if (summary.published) showPublished(root, race, summary.published);
    proofPanel(root, race, id, raw);
    root.querySelector('[data-compiled-evidence]')?.remove();if(raw.compilation){const details=el('details');details.dataset.compiledEvidence='';details.append(el('summary',null,'Compiled kernel evidence'),el('pre',null,JSON.stringify(raw.compilation,null,2)));role(root,'result').append(details);}
    rec.raw = raw;
    if (race.learn) { race.lastRaw = raw; if (role(root, 'compiled')) role(root, 'compiled').hidden = !raw.live_evidence?.length; rec.prevRaw = race.prior ?? null; role(root, 'learn').hidden = false; role(root, 'learn').textContent = 'Race again with learned shortcuts'; }
    refreshPane(rec);
    const extras = role(root, 'extras');
    if (extras) { extras.hidden = false; for (const b of extras.querySelectorAll('[data-extra]')) b.onclick = () => showExtra(root, race, id, rec, b.dataset.extra, b); }
    fillCertList(root, race, id, rec);
    start.textContent = 'Race again';
    root.dataset.state = 'done';
    recordings.set(id, rec);
    if(race.kind==='fleet'){race.history=[...(race.history??[]).filter(r=>r.seriesKind!==rec.seriesKind),{...rec,history:undefined}];finalFrame(root,race,rec);}
    role(root, 'replay').hidden = false;
    finished = true;
  } catch (error) {
    if (token.cancelled) return false;
    console.error(error);
    status.textContent = `The race could not finish: ${error.message}`;
    start.textContent = 'Try again';
    root.dataset.state = 'failed';
  } finally {
    if (!token.cancelled) { current = null; busy = false; for (const p of panels.values()) role(p, 'start').disabled = false; }
    root.querySelectorAll('.conjectures input').forEach(i => { i.disabled = false; });
  }
  return finished;
}

// ---------------------------------------------------------------------------
// Shortcut pane: each numbered ring and narration line opens a picture of that
// reduction, drawn from its data in the race result.

const slug = text => text.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');

/** The certificate entry a shortcut corresponds to, by its label in the proof inventory. */
function certificateLabel(race, rec, e) {
  const raw = rec.raw;
  if (!raw) return null;
  if (e.kind === 'join') return 'Evolve · equality join 1';
  if (e.kind === 'symmetry') { const k = raw.results.find(r => r.arm === 'evolved').events.findIndex(x => x.receipt.epoch === e.epoch); return k >= 0 ? `Evolve · symmetry ${k + 1}` : null; }
  if (e.kind === 'bound') { const k = raw.evidence.findIndex(x => x.sha256 === e.key); return k >= 0 ? `Exclusion ${k + 1}` : null; }
  if (e.kind === 'reuse-proposed') return '16 × 16 family and its solution';
  if (e.kind === 'reuse-checked') return `${raw.order} × ${raw.order} matrix`;
  return null;
}

/** The proof section's list of the certificates behind the shortcuts on the chart. */
function fillCertList(root, race, id, rec) {
  const list = role(root, 'cert-shortcuts');
  if (!list) return;
  const raw = rec.raw, inventory = ['reuse', 'reduction'].includes(race.kind) ? [] : certificateInventory(raw);
  const items = [];
  for (const e of rec.events) {
    const label = certificateLabel(race, rec, e);
    if (!label || items.some(i => i.label === label)) continue;
    if (race.kind !== 'reuse' && !inventory.some(x => x.label === label)) continue;
    const structure = {
      join: 'the pair-join proposal (rows, pairs and memory bound), rechecked against the original equations',
      symmetry: 'the permutation of the qubits and the starting qubits that remain, rebuilt and rechecked against the code',
      bound: 'the bound and the pool sizes it answers, each rechecked against the original jobs',
      'reuse-proposed': 'the accepted 16 × 16 family and its solved parameters, rechecked by the structure-discovery module',
      'reuse-checked': 'the full matrix, checked entry by entry and row pair by row pair',
    }[e.kind] ?? '';
    items.push({label, structure});
  }
  list.replaceChildren(...items.map(({label, structure}) => { const li = el('li'); li.id = `cert-${id}-${slug(label)}`; li.append(el('strong', null, label), structure ? ` · ${structure}` : ''); return li; }));
  list.hidden = !items.length;
}

function openCertificate(root, id, label) {
  const proof = role(root, 'proof'); proof.open = true;
  const target = document.getElementById(`cert-${id}-${slug(label)}`) ?? proof;
  target.scrollIntoView({block: 'center'});
  target.classList.add('flash'); setTimeout(() => target.classList.remove('flash'), 1600);
}

function narrationItem(root, race, id, rec, e) {
  const li = el('li', `narration-link${e.refuted ? ' refuted' : ''}`, e.text);
  li.tabIndex = 0; li.setAttribute('role', 'button');
  const open = () => { const chart = role(root, 'chart'); chart._selected = e.key; markSelected(chart); showShortcut(root, race, id, rec, e, li); };
  li.addEventListener('click', open);
  li.addEventListener('keydown', ev => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); open(); } });
  return li;
}

/** Panes for a whole race rather than one shortcut: the compiled envelope and the job classes. */
function showExtra(root, race, id, rec, kind, trigger) {
  paneCurrent = null;
  const raw = rec.raw;
  if (!raw) return;
  const content = {certificate: {none: ''}};
  if (kind === 'envelope') {
    const versions = provedVersions(raw), env = envelope(raw, versions), bc = raw.bound_compilation;
    content.title = `${count(bc.admitted_rules)} proved bounds, ${spell(env.active.length)} active`;
    content.when = 'compiled during the run, as each bound was proved';
    content.removed = `${count(env.dominated.length)} dominated`;
    content.equation = `jobs ≤ min(${env.active.map((_, k) => `b<sub>${k + 1}</sub>`).join(', ')})<span class="eq-note">for every pool size, only the tightest proved bound matters</span>`;
    content.picture = envelopePicture(raw, env);
    content.caption = 'Pool sizes shaded by the active bound that is tightest there; edges separate the bounds’ territories. Pale cells are not ruled out by any bound.';
    const active = el('ol', 'lineage');
    env.active.forEach((v, k) => { const li = el('li', 'admitted'); const eq = el('span', 'lineage-eq'); eq.innerHTML = `b<sub>${k + 1}</sub>: ${equationHTML(raw, v)}`; li.append(eq); active.append(li); });
    const dominated = el('ul', 'lineage');
    for (const d of env.dominated.slice(0, 6)) { const li = el('li', 'nogain'); const eq = el('span', 'lineage-eq'); eq.innerHTML = equationHTML(raw, d.version); li.append(eq, ' ', el('span', 'lineage-note', d.by ? `dominated by b${env.active.indexOf(d.by) + 1} at every pool size` : 'dominated by the active bounds together')); dominated.append(li); }
    content.text = [`The run compiled its ${count(bc.admitted_rules)} proved bounds into an upper envelope: at each pool size only the tightest counts, so ${count(env.dominated.length)} of them never decide anything and are dropped.`];
    content.after = [el('h3', 'pane-sub', 'Active bounds'), active, el('h3', 'pane-sub', `Dropped as dominated (${count(env.dominated.length)}${env.dominated.length > 6 ? ', first six shown' : ''})`), dominated];
  } else if (kind === 'classes') {
    const se = raw.structure_evidence, sub = raw.query_domain?.family_substitution;
    content.title = `${count(raw.model.families.length)} jobs, ${spell(se.distinct_blocks)} load types`;
    content.when = 'found from the jobs’ own options before the search';
    content.removed = sub ? `capacity table built over ${count(sub.retained_families)} jobs instead of ${count(sub.original_families)}` : '';
    content.equation = classEquations(raw).join('<br>');
    content.picture = classPicture(raw);
    content.caption = 'Every job as one square, shaded by its load type.';
    content.text = ['Jobs of one type have exactly the same options, so the search can count them instead of telling them apart.'];
    content.certificate = {none: 'Certificate: the class structure is part of the race’s evidence download and is rechecked by Verify.'};
  }
  openPane(content, trigger);
}

// The open pane follows its race: when the run moves on (more samples, the Evolve
// side finishing, the result arriving), the pane is rebuilt in place.
let paneCurrent = null;
const paneStamp = rec => `${Boolean(rec.raw)}|${Boolean(rec.arms.evolved.finish)}|${Math.floor(rec.arms.evolved.points.length / 25)}`;
function refreshPane(rec) {
  const c = paneCurrent, pane = document.querySelector('.shortcut-pane');
  if (!c || c.rec !== rec || !pane || pane.hidden) return;
  if (paneStamp(rec) !== c.stamp) showShortcut(c.root, c.race, c.id, c.rec, c.e, c.trigger);
}

/** Build and open the pane for one shortcut. */
function showShortcut(root, race, id, rec, e, trigger) {
  paneCurrent = {root, race, id, rec, e, trigger, stamp: paneStamp(rec)};
  const raw = rec.raw, label = certificateLabel(race, rec, e);
  const certificate = label ? {label: `${label} (in See the proof)`, open: () => openCertificate(root, id, label)} : {none: e.kind === 'refuted' ? 'No certificate: a refuted conjecture is never used. The counterexample is the reason.' : ''};
  const content = {title: e.title.replace(/^Proved: /, ''), when: `${e.kind === 'refuted' || e.refuted ? 'refuted' : e.kind === 'nogain' ? 'proved' : e.kind === 'reuse-proposed' ? 'proposed' : e.kind === 'reuse-checked' ? 'checked' : 'switched in'} at ${seconds(e.t)} of measured time`, text: [e.text], certificate};
  try {
    const evolved = rec.arms.evolved, done = Boolean(evolved.finish), soFar = done ? '' : ' so far';
    if (e.kind === 'join') {
      // From the join event itself and the Evolve side's samples recorded since.
      const {join, total, blockOrder} = e.data, last = evolved.points.at(-1);
      const tested = Number(last?.y ?? join.tested), pruned = Number(last?.avoided ?? 0), after = Math.max(0, tested - Number(join.tested));
      content.title = 'Match rows in pairs';
      content.removed = `${compact(pruned)} candidates ruled out without checking${soFar}`;
      content.picture = joinPicture([
        {label: 'Quadruples of rows in this family', value: total},
        {label: `Candidates checked one by one before the join`, value: Number(join.tested)},
        {label: 'Row pairs indexed by their sums, per side', value: join.proposal.pairs},
        {label: `Candidates checked after the join${soFar}`, value: after, cls: 'bar accent'},
        ...(done ? [{label: 'Verified matrix', value: 1, cls: 'bar accent'}] : []),
      ]);
      content.caption = `Logarithmic bars; every number is from this run${done ? '' : ', and the run is still going'}.`;
      const targets = symmetricCorrelationSource(blockOrder).targets, zero = targets.every(t => t === 0);
      content.equation = `c(A) + c(B) = ${zero ? '−' : 't − '}(c(C) + c(D))<span class="eq-note">c(·) is a row’s ${spell(join.proposal.width)} correlation sums; ${count(join.sourceRows)} distinct rows${zero ? '; the target is zero in every sum' : ''}</span>`;
      content.text = ['The condition adds the correlation sums of four rows to an exact target. Evolve splits the four into two pairs, indexes every pair by its sum, and joins only pairs whose sums add up to the target, instead of trying every combination.'];
    } else if (e.kind === 'symmetry') {
      // From this event's receipt and the symmetries proved before it.
      const model = rec.model ?? raw?.model, sym = rec.events.filter(x => x.kind === 'symmetry' && x.arm === e.arm && x.epoch <= e.epoch).sort((a, b) => a.epoch - b.epoch);
      const k = sym.indexOf(e), {images, anchors, before, after} = e.data;
      const picture = orbitPicture(model, sym.map(x => x.data.images), anchors);
      content.title = e.conj ? `Your symmetry: ${before} → ${after} starting qubits` : `Symmetry ${k + 1}: ${before} → ${after} starting qubits`;
      { const gone = before - after; content.removed = `${count(gone)} starting ${gone === 1 ? 'qubit' : 'qubits'} no longer searched`; }
      content.picture = picture.svg;
      content.caption = `${picture.torus ? 'Qubits on the code’s wrap-around grid' : 'Qubits in index order'}, shaded by group; a dot marks the one qubit per group still searched (${after} in all).`;
      content.equation = mapEquation(model, images);
      content.text = [describeMove(model, images), 'Qubits of one shade are interchangeable under the symmetries proved so far, so searching from one of them covers the rest.'].filter(Boolean);
    } else if ((e.kind === 'bound') && !raw) {
      content.text.push('The picture appears a moment after the live run finishes: the pool-size grid and the bound regions come with the run’s result.');
    } else if (e.kind === 'refuted') {
      const c = CONJECTURES.find(x => x.id === e.conj), images = Array.from({length: raw.model.physical[0].length}, (_, j) => c.images(j));
      const found = counterexample(raw.model, images);
      content.title = `Refuted: ${c.label.charAt(0).toLowerCase()}${c.label.slice(1)}`;
      content.removed = 'nothing: it was never used';
      if (found) {
        content.picture = counterexamplePicture(raw.model, found);
        content.caption = `Outlined: the qubits ${found.kind === 'check' ? `parity check ${found.index + 1}` : `observable ${found.index + 1}`} touches. Filled: where the move sends them.`;
        content.text = [`After the move, ${found.kind === 'check' ? `parity check ${found.index + 1}` : `observable ${found.index + 1}`} would touch a set of qubits that is not a combination of the code’s ${found.kind === 'check' ? 'checks' : 'checks and observables'}, so the move does not preserve the code. The answer could not change.`];
      }
    } else if (e.kind === 'bound') {
      const k = raw.evidence.findIndex(x => x.sha256 === e.key), entry = raw.evidence[k];
      const earlier = raw.evidence.slice(0, k).reduce((n, x) => n + x.excluded_indices.length, 0);
      content.title = e.formula ? formulaText(e.formula) : 'A proved bound';
      content.removed = `${count(entry.excluded_indices.length)} pool sizes answered without solving`;
      if (e.carried) content.when = `carried over from run ${(race.runIndex ?? 2) - 1}, rechecked and switched in at ${seconds(e.t)} of measured time`;
      content.picture = boundPicture(raw, k);
      content.caption = `Dark: pool sizes this bound answers (${count(entry.excluded_indices.length)}). Light: answered by earlier bounds (${count(earlier)}). Plain: still to solve or answered later.`;
      content.text = [`The bound caps how many jobs a pool size can complete. Every pool size in the dark region falls short of ${raw.target} jobs, so its answer is known without solving it.`];
      const versions = provedVersions(raw), event = raw.discovery.find(x => x.evidence === e.key);
      if (versions && event) {
        content.equation = equationHTML(raw, versions.get(event.key));
        { const t = document.createElement('span'); t.innerHTML = content.equation; t.querySelector('.eq-note')?.remove(); content.title = t.textContent.trim(); }
        const chain = lineage(raw, event.key), times = admissionTimes(raw), cells = gridCells(raw);
        // Across runs: a carried-over bound's history in the run it came from, shown first.
        const run = race.runIndex ?? 1, prevRaw = rec.prevRaw, root0 = chain[0];
        const earlier = root0?.origin === 'retained' && prevRaw ? lineage(prevRaw, `${root0.formula?.startsWith('Resource weights') ? 'weight' : 'cover'}:${root0.genome.join(',')}`) : [];
        const proved = chain.filter(x => versions.has(x.key)).map(x => ({event: x, version: versions.get(x.key), set: regionOf(raw, versions.get(x.key), cells)}));
        if (chain.length + earlier.length > 1) {
          const list = el('ol', 'lineage');
          for (const x of earlier) {
            const li = el('li', x.status === 'rejected' ? 'refuted' : x.status === 'checked-no-gain' ? 'nogain' : 'admitted');
            const eq = el('span', 'lineage-eq'); eq.textContent = formulaText(x.formula ?? 'refuted proposal');
            li.append(eq, ' ', el('span', 'lineage-note', `run ${run - 1} · generation ${x.generation} · ${x.status === 'rejected' ? 'refuted' : x.status === 'admitted' ? `ruled out ${count(x.additional ?? 0)} pool sizes when it arrived` : 'proved, nothing new to remove when it arrived'}`));
            list.append(li);
          }
          let previous = null;
          for (const x of chain) {
            const v = versions.get(x.key), li = el('li', x.status === 'rejected' ? 'refuted' : x.status === 'checked-no-gain' ? 'nogain' : 'admitted');
            const eq = el('span', 'lineage-eq'); eq.innerHTML = v ? equationHTML(raw, v) : mathify(x.formula ?? 'refuted proposal');
            li.append(eq, ' ');
            if (x.status === 'rejected') li.append(el('span', 'lineage-note', `generation ${x.generation} · refuted: ${x.counterexample ? `job ${x.counterexample.job + 1}, option ${x.counterexample.option + 1} (load ${x.counterexample.load.join(', ')}) escapes it` : x.reason ?? 'a counterexample'}`));
            else {
              const size = proved.find(q => q.event === x).set.size, at = times.get(x.evidence);
              const runNote = x.origin === 'retained' ? `carried over into run ${run}, rechecked before use · ` : run > 1 ? `run ${run} · ` : '';
              li.append(el('span', 'lineage-note', `${runNote}generation ${x.generation} · ${x.status === 'admitted' ? `switched in at ${seconds(at ?? 0)}` : 'proved, nothing new to remove when it arrived'} · rules out ${count(size)} pool sizes on its own${previous !== null ? ` (${size - previous >= 0 ? '+' : '−'}${count(Math.abs(size - previous))} against its parent)` : ''}`));
              previous = size;
            }
            list.append(li);
          }
          content.after = [el('h3', 'pane-sub', 'Lineage: the same form, parameters evolving'), list];
          if (proved.length > 1) { content.picture = lineagePicture(raw, proved); content.caption = `Each line is one proved version, oldest faint, newest bold; the filled region is the newest version’s. ${proved.length} versions.`; }
        }
      }
    } else if (e.kind.startsWith('reduction-')) {
      reductionPane(content, e, rec);
    } else if (e.kind === 'reuse-proposed') {
      const raw = e.data;
      content.title = 'Reuse the 16 × 16 family';
      content.removed = `${spell(raw.factors.length)} 2 × 2 factors`;
      content.equation = `H<sub>${raw.order}</sub> = ${raw.factors.map((_, k) => `F<sub>${k + 1}</sub>`).join(' ⊗ ')}<span class="eq-note">each F a 2 × 2 sign matrix, shown below in order</span>`;
      content.picture = factorTiles(raw.factors);
      content.caption = 'The factors proposed at the new size, taken in turn from the four solved at 16 × 16.';
    } else if (e.kind === 'reuse-checked') {
      const raw = e.data;
      content.title = `Checked: HHᵀ = ${raw.order}I`;
      content.removed = `${count(raw.order * (raw.order - 1) / 2)} row pairs orthogonal`;
      content.equation = `H<sub>${raw.order}</sub> = ${raw.factors.map(f => `<span class="eq-matrix">${f.map(r => r.map(v => v === 1 ? '+' : '−').join(' ')).join('<br>')}</span>`).join(' ⊗ ')}`;
      content.picture = matrixCanvas(raw.matrix, raw.order);
      content.caption = `Verified HHᵀ = ${raw.order}I · coloured cells are +1, plain cells −1.`;
    }
  } catch (error) {
    console.warn('Shortcut picture unavailable', error);
    content.picture = null;
  }
  openPane(content, trigger);
}

// ---------------------------------------------------------------------------
// Cancellation: choosing another race stops the running one at once.

let current = null; // {id, kind: 'race' | 'replay' | 'construct', token, controller?, rec?, spec?}

/** The finished chart, narration and counters of a recording, drawn at its end. */
function finalFrame(root, race, rec) {
  const end = rec.end();
  drawChart(role(root, 'chart'), rec, end, {...race.chart, cap: race.cap, armLabels: race.armLabels, onRing: (e, trigger) => showShortcut(root, race, race.id, e._record??rec, e, trigger)}, 'Replay finished · times are measured');
  armRows(role(root, 'arms'), rec, end, race.doneText ?? 'done', race.armLabels);
  role(root, 'avoided').textContent = compact(rec.arms.evolved.points.at(-1)?.avoided ?? 0);
  role(root, 'narration').replaceChildren(...rec.events.map(e => narrationItem(root, race, race.id, rec, e)));
  role(root, 'skip').hidden = true;
}

/** Back to the state before the race was started; nothing half-drawn remains. */
function resetPanel(root, race) {
  root.querySelector('[data-compiled-result]')?.remove();
  root.dataset.state = 'cancelled';
  for (const name of ['live', 'result', 'picture', 'skip', 'replay', 'extras', 'learn', 'compiled']) { const e = role(root, name); if (e) e.hidden = true; }
  role(root, 'start').textContent = race.kind === 'construct' ? 'Start the discovery' : 'Start the race';
  role(root, 'status').textContent = '';
  role(root, 'cert-count').textContent = race.kind === 'construct' ? 'Run the discovery to produce its certificates.' : 'Run the race to produce its certificates.';
  for (const b of ['verify', 'download']) role(root, b).disabled = true;
  role(root, 'verify-status').textContent = ''; role(root, 'verify-claims').replaceChildren();
  root.querySelectorAll('.conjectures input').forEach(i => { i.disabled = false; });
  root.querySelectorAll('[data-verdict]').forEach(c => { c.textContent = ''; c.dataset.state = ''; });
  recordings.delete(race.id);
}

function cancelCurrent() {
  const c = current;
  if (!c) return;
  closePane();
  current = null;
  c.token.cancelled = true;
  c.controller?.abort();
  replaying = null;
  const root = panels.get(c.id), race = RACES.find(r => r.id === c.id).race;
  if (c.kind === 'construct') { c.spec.session?.session.close(); c.spec.session = null; }
  if (c.kind === 'replay') finalFrame(root, race, c.rec); else resetPanel(root, race);
  setBusy(false);
}

// ---------------------------------------------------------------------------
// Race cards: one race shown at a time.

const cards = document.getElementById('race-cards'), host = document.getElementById('race-panels');
host.innerHTML = RACES.map(spec => spec.race.kind === 'construct' ? constructMarkup(spec) : panelMarkup(spec)).join('');
function setBusy(value) { busy = value; for (const p of panels.values()) for (const name of ['start', 'learn', 'compiled']) { const button = role(p, name); if (button) button.disabled = value; } }
for (const spec of RACES) {
  const root = host.querySelector(`[data-race="${spec.id}"]`);
  panels.set(spec.id, root);
  spec.race.panel = root;
  spec.race.id = spec.id;
  role(root, 'start').addEventListener('click', () => {
    if (busy) return;
    if (spec.race.kind === 'construct') {
      const token = {cancelled: false};
      current = {id: spec.id, kind: 'construct', token, spec: spec.race};
      runConstruct(spec.race, root, {role, seconds, formatMs, count, el, setBusy, token}).finally(() => { if (current?.token === token) current = null; });
    } else { spec.race.prior = null; spec.race.compiled=false;spec.race.history=[]; spec.race.runIndex = 1; runRace(spec); }
  });
  const card = el('button', 'race-card');
  card.type = 'button'; card.setAttribute('role', 'radio'); card.dataset.race = spec.id;
  card.append(el('strong', null, spec.card[0]), el('span', null, spec.card[1]));
  card.addEventListener('click', () => choose(spec.id, true));
  cards.append(card);
  if (spec.race.kind === 'code' && !spec.race.agent) showPublished(root, spec.race, null);
  role(root, 'learn')?.addEventListener('click', () => {
    if (busy || !spec.race.lastRaw) return;
    spec.race.compiled=false;spec.race.prior = spec.race.lastRaw; spec.race.runIndex = (spec.race.runIndex ?? 1) + 1;
    runRace(spec);
  });
  role(root,'compiled')?.addEventListener('click',()=>{
    if(busy||!spec.race.lastRaw?.live_evidence?.length)return;
    spec.race.compiled=true;spec.race.prior=spec.race.lastRaw;spec.race.runIndex=(spec.race.runIndex??1)+1;runRace(spec);
  });
  const speeds = role(root, 'speeds');
  if (speeds && spec.race.kind === 'construct') {
    const mark = s => { for (const b of speeds.children) b.setAttribute('aria-checked', String(Number(b.dataset.speed) === s)); };
    spec.race.chosenSpeed = spec.race.speed; mark(spec.race.speed);
    for (const b of speeds.children) b.addEventListener('click', () => { const s = Number(b.dataset.speed); spec.race.chosenSpeed = s; mark(s); });
  } else if (speeds) {
    const mark = s => { for (const b of speeds.children) b.setAttribute('aria-checked', String(Number(b.dataset.speed) === s)); };
    chosenSpeed.set(spec.id, spec.race.speed); mark(spec.race.speed);
    for (const b of speeds.children) b.addEventListener('click', () => { const s = Number(b.dataset.speed); chosenSpeed.set(spec.id, s); mark(s); });
    role(root, 'replay').addEventListener('click', async () => {
      const rec = recordings.get(spec.id);
      if (!rec || busy) return;
      setBusy(true); role(root, 'replay').disabled = true;
      const token = {cancelled: false};
      current = {id: spec.id, kind: 'replay', token, rec};
      try { await animate(root, spec.race, spec.id, rec, () => true, () => false); }
      finally { role(root, 'replay').disabled = false; if (!token.cancelled) { current = null; setBusy(false); } }
    });
  }
}
function choose(id, remember) {
  closePane();
  if (current && current.id !== id) cancelCurrent();
  for (const c of cards.children) { const on = c.dataset.race === id; c.setAttribute('aria-checked', String(on)); c.tabIndex = on ? 0 : -1; }
  for (const [key, p] of panels) p.hidden = key !== id;
  if (remember) { const url = new URL(location.href); url.searchParams.set('race', id); history.replaceState(history.state, '', url); }
}
cards.addEventListener('keydown', event => {
  const order = RACES.map(r => r.id), at = order.indexOf(cards.querySelector('[aria-checked="true"]')?.dataset.race);
  const step = {ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1}[event.key];
  if (!step) return;
  event.preventDefault();
  const next = order[(at + step + order.length) % order.length];
  choose(next, true); cards.querySelector(`[data-race="${next}"]`).focus();
});
RACES.find(r => r.id === 'reuse').race.construct = RACES.find(r => r.id === 'construct').race;
document.addEventListener('click', event => {
  const link = event.target.closest('[data-goto]');
  if (!link || !panels.has(link.dataset.goto)) return;
  event.preventDefault();
  choose(link.dataset.goto, true);
  cards.querySelector(`[data-race="${link.dataset.goto}"]`)?.scrollIntoView({block: 'nearest'});
});
const requested = new URLSearchParams(location.search).get('race');
choose(RACES.some(r => r.id === requested) ? requested : RACES[0].id, false);
