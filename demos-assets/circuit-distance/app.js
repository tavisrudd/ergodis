// How strong is the circuit: race a bounded fault search on the full circuit
// model against the same search after a checked retraction, then check the
// retraction and the exclusion again with the separate checker.
import {validateFaultSearch, validateFaultExclusion, validateFaultCompletion, validateFaultProgress} from '/ergodis/fault-result.mjs';
import {ModuleSession, readyWorkerRace, problemSetupTimings} from '/ergodis/application-client.js';
import {createRaceViewScope, raceResultRow} from '/ergodis/race-ui.mjs';
import {plot, scheduleChartPaint, formatElapsedTime} from '/ergodis/evolve-progress.mjs';

const $ = id => document.getElementById(id);
const encode = new TextEncoder(), decode = new TextDecoder(), bytes = v => encode.encode(JSON.stringify(v));
const count = n => Number(n).toLocaleString('en-US');
const CLOCK_SCOPE = 'clock includes JSON';
const ARM = {evolved: 'Checked retraction, then search', baseline: 'Search on the full model'};
const scope = createRaceViewScope();
let controller, sessions = [], last = null;

const sourcePromise = fetch('/ergodis/circuit-source.json').then(r => { if (!r.ok) throw Error('The circuit model is unavailable'); return r.text(); });
sourcePromise.catch(() => {});
const call = (session, name, q = {}, run) => session.executeReadout(name, bytes(q), 1, run, name === 'discover-retraction' ? 8 * 1024 * 1024 : 4096).then(b => JSON.parse(decode.decode(b)));

const list = items => items.length < 2 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items.at(-1)}`;
const resolved = state => /^(No|Yes)/.test(state.status);

/** This run's arms beside the recorded solvers, and one sentence counted from both. */
function renderComparison(states, radius) {
  const body = $('comparison-rows');
  for (const row of body.querySelectorAll('tr[data-source=run]')) row.remove();
  const runs = ['evolved', 'baseline'].filter(arm => states[arm]).map(arm => ({arm, ...states[arm], resolved: resolved(states[arm]), terminal: !/^Searching/.test(states[arm].status)}));
  const ordered = [...runs].sort((a, b) => (b.resolved - a.resolved) || (a.resolved ? a.seconds - b.seconds : 0));
  ordered.forEach((r, i) => {
    const tr = document.createElement('tr'); tr.dataset.source = 'run';
    if (r.resolved && i === 0) tr.dataset.first = '';
    for (const value of [`Ergodis, ${ARM[r.arm].toLowerCase()}`, `This run, in your browser · ${CLOCK_SCOPE}`, r.terminal ? `${r.status}, ${formatElapsedTime(r.seconds)}` : r.status]) {
      const td = document.createElement('td'); td.textContent = value; tr.append(td);
    }
    body.insertBefore(tr, body.querySelector('tr[data-solver]'));
  });
  const recorded = [...body.querySelectorAll('tr[data-solver]')];
  const names = [...new Set(recorded.map(r => r.dataset.solver))], limit = Math.max(...recorded.map(r => Number(r.dataset.limit)));
  const best = runs.filter(r => r.resolved).sort((a, b) => a.seconds - b.seconds)[0];
  const others = `${list(names)} were each unresolved at ${limit} s`;
  let text;
  if (best) {
    const what = best.status.startsWith('No') ? `proved that no ${radius} or fewer faults cause an undetected logical error` : `found ${best.status.toLowerCase().replace(/^yes, /, '')}`;
    text = `Only Ergodis answered. ${best.arm === 'evolved' ? 'With the checked retraction, it' : 'Searching the full model, it'} ${what} in ${formatElapsedTime(best.seconds)}.${best.arm === 'evolved' ? ' That time includes finding and checking the retraction, which the search returns for the check above.' : ''} ${others}.`;
  } else {
    text = `${others}${runs.length && runs.every(r => r.terminal) ? '; this run did not answer it either' : runs.length ? '; this run is still searching' : ''}.`;
  }
  $('comparison-verdict').textContent = `${text} The browser times include JSON encoding and decoding.`;
  $('fig-others').textContent = `0 of ${recorded.length}`;
}

function close() { controller?.abort(); for (const s of sessions) s.close(); sessions = []; }

function reset() {
  scope.next(); close(); last = null;
  $('verify').disabled = true; $('download').disabled = true;
  $('results').hidden = true; $('figures').hidden = true; $('stop').hidden = true;
  $('run').disabled = false; $('run').removeAttribute('aria-busy');
  const radius = $('radius').value;
  $('question').textContent = `Can up to ${radius === '1' ? 'one fault' : `${radius} faults`} cause a logical error that no detector sees?`;
  $('sum-reduced').textContent = 'Found during the search';
  $('verification').dataset.state = ''; $('verification').textContent = 'Run the search first.';
  $('status').textContent = 'Ready to search.';
  for (const row of $('comparison-rows').querySelectorAll('tr[data-source=run]')) row.remove();
  $('comparison-verdict').textContent = 'Run the search with five faults to compare this run with the recorded solvers.';
}
for (const id of ['radius', 'limit']) $(id).onchange = reset;

$('stop').onclick = () => {
  scope.next(); close(); $('stop').hidden = true; $('run').disabled = false; $('run').removeAttribute('aria-busy');
  for (const row of $('rows').children) {
    const result = row.querySelector('strong');
    if (result?.textContent.startsWith('Searching')) { result.textContent = 'Stopped, unresolved'; row.lastChild.textContent = ''; }
  }
  $('fig-answer').textContent = 'Open'; $('fig-answer').classList.add('open'); $('fig-time').textContent = 'stopped';
  $('status').textContent = 'Stopped. Partial coverage proves nothing.';
};

function setFigures(states, radius, columns) {
  const best = ['evolved', 'baseline'].map(arm => states[arm] && {arm, ...states[arm]}).filter(s => s && resolved(s)).sort((a, b) => a.seconds - b.seconds)[0];
  const answer = $('fig-answer');
  $('fig-answer-label').textContent = `undetected logical error with up to ${radius} faults`;
  if (best) {
    answer.textContent = best.status.startsWith('No') ? 'None' : 'Found';
    answer.classList.remove('open');
    $('fig-time').textContent = formatElapsedTime(best.seconds);
  } else {
    const searching = Object.values(states).some(s => /^Searching/.test(s.status));
    answer.textContent = searching ? '…' : 'Open'; answer.classList.toggle('open', !searching);
    $('fig-time').textContent = searching ? '…' : 'not answered';
  }
  $('fig-columns').textContent = columns ? count(columns) : '…';
}

$('run').onclick = async () => {
  reset(); const token = scope.current; controller = new AbortController(); const signal = controller.signal;
  const radius = Number($('radius').value), seconds = Number($('limit').value);
  if (!Number.isInteger(radius) || radius < 1 || radius > 8 || !Number.isInteger(seconds) || seconds < 1 || seconds > 120) { $('status').textContent = 'Use 1 to 8 faults and a budget of 1 to 120 seconds.'; return; }
  $('run').disabled = true; $('run').setAttribute('aria-busy', 'true'); $('stop').hidden = false;
  const states = {}, points = [], finishes = [], rows = {};
  let origin = 0, receipt = null, red = null, reducedColumns = null;
  const paint = scheduleChartPaint(() => {
    if (!scope.accepts(token)) return;
    $('workchart').replaceChildren(plot(points.filter(p => p.work != null).map(p => ({...p, y: p.work})), {timeAxis: true, width: Math.max(320, $('workchart').clientWidth), yLabel: 'Candidate sets checked, logarithmic scale', yScale: 'log', finishes}));
    $('chart').replaceChildren(plot(points, {timeAxis: true, interpolation: 'step-after', width: Math.max(320, $('chart').clientWidth), yLabel: 'Roots still to explore, logarithmic scale', yScale: 'log', yMax: Math.max(1, ...points.map(p => p.y)), yTicks: [0, 1, 10, 100, 1000, Math.max(1, ...points.map(p => p.y))], finishes}));
  }, {signal});
  function emit(arm, remaining, status, work, terminal = false, at = null) {
    if (!scope.accepts(token)) return;
    const elapsed = at == null ? (performance.now() - origin) / 1000 : at;
    states[arm] = {remaining, status, work, seconds: elapsed, clock_scope: CLOCK_SCOPE}; points.push({arm, x: elapsed, y: remaining, work});
    if (points.length > 1024) { const kept = points.filter((_, i) => i < 8 || i % 2 === 0 || i > points.length - 8); points.splice(0, points.length, ...kept); }
    rows[arm].result.textContent = status + (terminal ? `, ${formatElapsedTime(elapsed)}` : '');
    rows[arm].detail.textContent = status.startsWith('Time budget') ? (work ? `${count(work)} candidate sets checked before the budget ran out` : '') : `${count(work)} candidate sets checked`;
    if (radius === 5) renderComparison(states, radius);
    setFigures(states, radius, reducedColumns);
    if (terminal) finishes.push({arm, seconds: elapsed, stopped: !resolved(states[arm]), label: arm === 'evolved' ? 'Retraction, then search' : 'Full model'});
    paint(); if (terminal) paint.flush();
  }
  try {
    const raw = await sourcePromise; if (!scope.accepts(token)) return;
    const original = JSON.parse(raw), n = original.faults.length;
    for (let i = 0; i < 2; i++) { const s = new ModuleSession('fault', 'sparse-fault-source.v1', {onPreparation: m => { if (scope.accepts(token)) $('status').textContent = m; }}); s.bindAbort(signal); sessions.push(s); }
    const owned = [...sessions];
    await Promise.all(owned.map(async s => { await s.prepare(encode.encode(raw), 8 * 1024 * 1024); const start = performance.now(); await call(s, 'start-search', {radius, shard: 0, shards: 1, run: 1}); s.problemPreparationMs += performance.now() - start; }));
    if (!scope.accepts(token)) return;
    const gate = readyWorkerRace(2); origin = (await Promise.all(owned.map(s => gate.ready(s))))[0];
    $('rows').replaceChildren();
    for (const arm of ['evolved', 'baseline']) { rows[arm] = raceResultRow(document, arm, ARM.evolved); rows[arm].row.firstChild.textContent = ARM[arm]; $('rows').append(rows[arm].row); }
    const setup = problemSetupTimings(owned);
    $('setup').textContent = `Loading the model and preparing both searches took ${formatElapsedTime(setup.setup_ms / 1000)} before the clock started. Finding and checking the retraction is on the clock.`;
    $('results').hidden = false; $('figures').hidden = false; $('status').textContent = 'Searching…';
    for (const arm of ['baseline', 'evolved']) { points.push({arm, x: 0, y: n, work: 0}); emit(arm, n, 'Searching…', 0); }
    await Promise.all(owned.map(async (s, index) => {
      const arm = index ? 'evolved' : 'baseline'; let remaining = n, work = 0;
      const timer = setTimeout(() => s.close(new DOMException('Time budget reached', 'TimeoutError')), seconds * 1000);
      const solve = async (model, run) => {
        remaining = model.faults.length; emit(arm, remaining, 'Searching…', work);
        if (run) await call(s, 'start-search', {radius, shard: 0, shards: 1, run: 1}, run);
        const input = new Uint8Array(12), v = new DataView(input.buffer); v.setUint32(0, 6, true); v.setUint32(4, 1, true); v.setUint32(8, 256, true);
        const progress = p => {
          validateFaultProgress(p, {run: 1, radius, shard: 0, shards: 1, total: model.faults.length, work, completed: model.faults.length - remaining});
          if (!scope.accepts(token)) return;
          const elapsed = validateFaultCompletion(p.completedAt, performance.timeOrigin, origin) / 1000;
          for (const sample of p.history) {
            if (sample.run !== 1 || sample.radius !== radius || sample.shard !== 0 || sample.shards !== 1 || Number(sample.total_roots) !== model.faults.length) throw Error('Search history binding');
            points.push({arm, x: validateFaultCompletion(sample.completedAt, performance.timeOrigin, origin) / 1000, y: model.faults.length - Number(sample.completed_roots), work: Number(sample.work_units)});
          }
          const checks = Number(p.work_units), left = model.faults.length - Number(p.completed_roots);
          if (!Number.isSafeInteger(checks) || checks < work || left > remaining || left < 0) throw Error('Nonmonotone search progress');
          work = checks; remaining = left; emit(arm, remaining, 'Searching…', work, false, elapsed);
        };
        const done = await s.executeLoop(input, {maxBatch: 65536, run, onProgress: progress}); progress(done);
        const elapsed = validateFaultCompletion(done.completedAt, performance.timeOrigin, origin) / 1000;
        if (elapsed >= seconds) throw new DOMException('Time budget reached', 'TimeoutError');
        clearTimeout(timer); // Computation finished; result retrieval keeps the request watchdog.
        const r = await call(s, 'search-result', {run: 1}, run);
        validateFaultSearch(r, {source: model, sourceHash: run ? receipt.reduced_sha256 : s.inputDigest, radius, shard: 0, shards: 1, budget: Number.MAX_SAFE_INTEGER});
        if (r.run !== 1 || r.candidates !== done.work_units || r.roots !== Number(done.completed_roots) || r.status !== done.verdict) throw Error('Final search checkpoint mismatch');
        if (r.status === 'found') emit(arm, remaining, `Yes, ${r.witness.length} faults`, work, true, elapsed);
        else if (r.status === 'exhausted' && remaining === 0) emit(arm, 0, `No, none with up to ${radius}`, work, true, elapsed);
        else throw Error('Incomplete root accounting');
      };
      try {
        if (index) {
          const p = await call(s, 'discover-retraction');
          if (typeof p.admitted !== 'boolean') throw Error('Invalid discovery response');
          if (p.admitted) {
            if (p.certificate?.source_sha256 !== s.inputDigest) throw Error('Invalid discovery binding');
            receipt = p.certificate; red = p.reduced_json; const model = JSON.parse(red);
            reducedColumns = model.faults.length;
            points.push({arm, x: (performance.now() - origin) / 1000, y: model.faults.length, label: 'Checked retraction applied', select: () => $('check-heading').scrollIntoView({behavior: 'smooth'}), markerRadius: 2.5, markerColor: 'var(--c-text)'});
            await s.withModel(encode.encode(red), run => solve(model, run));
          } else await solve(original);
        } else await solve(original);
      } catch (error) {
        if (!signal.aborted && scope.accepts(token)) { if (error.name !== 'TimeoutError') throw error; emit(arm, remaining, 'Time budget reached, unresolved', work, true); }
      } finally { clearTimeout(timer); }
    }));
    if (!scope.accepts(token)) return;
    last = {raw, red, receipt, radius, states, clock_scope: CLOCK_SCOPE};
    $('status').textContent = 'Finished. Each search reports its own coverage and stop condition.';
    if (receipt) {
      $('sum-source').textContent = `${count(n)} fault columns, ${count(original.detector_count)} detectors`;
      $('sum-reduced').textContent = `${count(receipt.representative_faults.length)} fault columns, ${count(receipt.kept_detectors.length)} detectors`;
      $('sum-claim').textContent = `The fewest faults that cause an undetected logical error is the same in both models, so excluding up to ${radius} in the reduced model excludes them in the circuit`;
      $('verify').disabled = false; $('download').disabled = false;
      $('verification').dataset.state = ''; $('verification').textContent = 'Not yet checked here.';
    } else {
      $('sum-reduced').textContent = 'No retraction was found within its budget, so the full model was searched';
    }
  } catch (error) {
    if (scope.accepts(token)) { $('status').textContent = `The search failed: ${error.message}`; close(); }
  } finally {
    paint(); paint.flush();
    if (scope.accepts(token)) { $('run').disabled = false; $('run').removeAttribute('aria-busy'); $('stop').hidden = true; }
  }
};

$('verify').onclick = async () => {
  if (!last?.receipt) return; const token = scope.current, snapshot = last; $('verify').disabled = true; let checker;
  const out = $('verification'); out.dataset.state = ''; out.textContent = 'Checking…';
  try {
    checker = new ModuleSession('fault', 'sparse-fault-source.v1'); checker.bindAbort(controller.signal); sessions.push(checker);
    await checker.prepare(encode.encode(snapshot.raw), 8 * 1024 * 1024); if (!scope.accepts(token)) return;
    const start = performance.now();
    const checked = await call(checker, 'verify-retraction', {reduced_json: snapshot.red, certificate: snapshot.receipt});
    if (checked.valid !== true || checked.source_sha256 !== checker.inputDigest || checked.reduced_sha256 !== snapshot.receipt.reduced_sha256) throw Error('the retraction does not match the source');
    const result = await checker.withModel(encode.encode(snapshot.red), run => call(checker, 'verify-exclusion', {radius: snapshot.radius, budget: 100_000_000}, run));
    validateFaultExclusion(result, {sourceHash: snapshot.receipt.reduced_sha256, radius: snapshot.radius, roots: snapshot.receipt.representative_faults.length});
    if (!scope.accepts(token)) return;
    if (result.excluded) { out.dataset.state = 'passed'; out.textContent = `Checked in ${formatElapsedTime((performance.now() - start) / 1000)}: the retraction holds for every source column, and no ${snapshot.radius} or fewer faults cause an undetected logical error.`; }
    else { out.dataset.state = 'failed'; out.textContent = 'Not confirmed: the checker found a counterexample or ran out of budget.'; }
  } catch (error) {
    if (scope.accepts(token)) { out.dataset.state = 'failed'; out.textContent = `The check failed: ${error.message}.`; }
  } finally { checker?.close(); if (scope.accepts(token)) $('verify').disabled = false; }
};

$('download').onclick = () => {
  if (!last?.receipt) return;
  const payload = {schema: 'fault-retraction-bundle.v1', source_json: last.raw, reduced_json: last.red, certificate: last.receipt, claimed_radius: last.radius, verification: 'must independently check; downloading grants no authority'};
  const url = URL.createObjectURL(new Blob([JSON.stringify(payload)], {type: 'application/json'})), a = document.createElement('a');
  a.href = url; a.download = 'fault-retraction.json'; a.click(); setTimeout(() => URL.revokeObjectURL(url), 1000);
};

addEventListener('pagehide', close);
reset();
