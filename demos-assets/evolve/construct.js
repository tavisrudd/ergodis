// "Discover a construction": from the row-orthogonality constraints of an
// n × n sign table alone, Evolve proposes factorizations of the two axes,
// refutes families that cannot work, searches the few parameters of one that
// can, and checks the answer against every original equation. Runs the lab's
// parameterization module live, records the timeline, then replays it.

import {ModuleSession} from '/ergodis/application-client.js';
import {sourceExample, verifyOriginal, CLOCK_SCOPE} from '/ergodis/parameterization-view.mjs';

const enc = new TextEncoder(), dec = new TextDecoder();
const SPEEDS = [[1, 'Real time'], [1 / 10, '1/10'], [1 / 30, '1/30'], [1 / 100, '1/100']];
const RAW_SIGN_LIMIT = 24; // the module's raw-sign witness search refuses larger inputs

/** The sparse row-orthogonality source for an n × n table (the lab's own form). */
export function sparseSource(n) {
  if (n === 8) return sourceExample('tensor-eight');
  if (n === 16) return sourceExample('tensor-sixteen');
  const equations = [];
  for (let a = 0; a < n; a++) for (let b = a + 1; b < n; b++) equations.push(Array.from({length: n}, (_, c) => ({variables: [a * n + c, b * n + c], coefficient: '1'})));
  return {sparse: {variables: n * n, equations}};
}

export async function openSession(source) {
  const session = new ModuleSession('parameterization', 'sign-polynomial-source.v1', {});
  await session.prepare(enc.encode(JSON.stringify(source)), 4 * 1024 * 1024);
  await session.markReady();
  const call = async (name, data) => JSON.parse(dec.decode(await session.executeReadout(name, enc.encode(JSON.stringify(data)), 1, undefined, 4 * 1024 * 1024)));
  return {session, call};
}

/** Discovery, then the witness search over discovered families in order; every step timed. */
export async function discover(n, call) {
  const t0 = performance.now(), at = () => (performance.now() - t0) / 1000;
  const discovery = await call('discover-array', {shape: [n, n], budget: 128, policy: 'prime-axis-partitions.v1'});
  const steps = [{kind: 'proposed', t: at(), families: discovery.accepted.length}];
  let solution = null, certificate = null;
  const rejections = [];
  for (const [index, candidate] of discovery.accepted.entries()) {
    if (candidate.program.parameters > RAW_SIGN_LIMIT) continue;
    const start = at();
    const r = await call('array-witness', {certificate: candidate, budget: 1048576});
    if (r.rejection_certificate) { rejections.push({candidate: index, proof: r.rejection_certificate}); steps.push({kind: 'refuted', t: at(), start, index, rule: r.rejection_certificate.rule, program: candidate.program}); }
    else if (r.lifted_assignment !== null) { solution = r; certificate = candidate; steps.push({kind: 'found', t: at(), start, index, visited: r.visited, program: candidate.program}); break; }
    else steps.push({kind: 'exhausted', t: at(), start, index, program: candidate.program});
  }
  if (!solution) throw Error('No construction was found within the discovery budget.');
  return {discovery, steps, solution, certificate, rejections, clock_scope: CLOCK_SCOPE, seconds: at()};
}

/**
 * Whether a family is a Kronecker product of 2 × 2 factors: every parameter
 * must occupy exactly the cells where one row bit and one column bit take fixed
 * values, the row bits and column bits must pair up one to one, and each entry
 * must be the product of one parameter from each pair.
 */
export function kroneckerFactors(program, n) {
  const k = Math.log2(n);
  if (!Number.isInteger(k) || program.outputs.length !== n * n || program.outputs.some(o => o.negative || o.parameters.length !== k)) return null;
  const support = new Map();
  program.outputs.forEach((o, i) => { for (const p of o.parameters) { if (!support.has(p)) support.set(p, []); support.get(p).push(i); } });
  const roles = new Map();
  for (const [p, cells] of support) {
    if (cells.length !== n * n / 4) return null;
    let found = null;
    for (let a = 0; a < k && !found; a++) for (let b = 0; b < k && !found; b++) {
      const r0 = Math.floor(cells[0] / n), c0 = cells[0] % n, u = (r0 >> a) & 1, v = (c0 >> b) & 1;
      if (cells.every(i => ((Math.floor(i / n) >> a) & 1) === u && (((i % n) >> b) & 1) === v)) found = {a, b, u, v};
    }
    if (!found) return null;
    roles.set(p, found);
  }
  const pairs = new Map();
  for (const [p, role] of roles) { const key = `${role.a}:${role.b}`; if (!pairs.has(key)) pairs.set(key, {a: role.a, b: role.b, cells: {}}); pairs.get(key).cells[`${role.u}${role.v}`] = p; }
  const list = [...pairs.values()];
  if (list.length !== k || new Set(list.map(x => x.a)).size !== k || new Set(list.map(x => x.b)).size !== k || list.some(x => Object.keys(x.cells).length !== 4)) return null;
  const factors = list.sort((x, y) => y.a - x.a).map(x => [[x.cells['00'], x.cells['01']], [x.cells['10'], x.cells['11']]]);
  // Aligned: row bit j pairs with column bit j, so the factors nest as square blocks.
  factors.aligned = list.every(x => x.a === x.b);
  return factors;
}

export function constructMarkup(spec) {
  return `<section class="race-panel construct" data-race="${spec.id}" aria-labelledby="t-${spec.id}" hidden>
    <h2 id="t-${spec.id}">${spec.card[0]}</h2>
    <p class="framing">${spec.framing}</p>
    <div class="race-actions">
      <button class="primary" type="button" data-role="start">Start the discovery</button>
      <span class="speed-control" role="radiogroup" aria-label="Replay speed" data-role="speeds">${SPEEDS.map(([s, label]) => `<button type="button" role="radio" data-speed="${s}">${label}</button>`).join('')}</span>
      <button type="button" data-role="skip" hidden>Skip to end</button>
      <span class="status" data-role="status" role="status"></span>
    </div>
    <div class="live" data-role="live" hidden>
      <p class="avoided"><strong data-role="avoided">0</strong> <span data-role="avoided-label">families proposed</span></p>
      <div class="construct-stage">
        <figure class="sign-grid"><canvas data-role="grid" width="320" height="320" aria-label="The 16 × 16 table of unknown signs"></canvas><figcaption data-role="grid-caption">256 unknown signs</figcaption></figure>
        <div class="construct-side">
          <p class="construct-step" data-role="step" aria-live="polite"></p>
          <div class="factors" data-role="factors" hidden></div>
          <p class="status" data-role="clock"></p>
        </div>
      </div>
    </div>
    <div class="result" data-role="result" hidden>
      <p class="payoff" data-role="payoff"></p>
      <p class="shortcuts" data-role="shortcuts"></p>
      <div class="table-scroll"><table class="ladder" data-role="ladder"></table></div>
      <p class="next-step"><a href="?race=reuse" data-goto="reuse">Use this construction at 128 × 128 →</a></p>
    </div>
    <details class="proof" data-role="proof"><summary>See the proof</summary>
      <div class="proof-body">
        <p class="proof-line"><span data-role="cert-count">Run the discovery to produce its certificates.</span> <button type="button" data-role="verify" disabled>Verify</button> <button type="button" data-role="download" disabled>Download</button></p>
        <p class="status" data-role="verify-status" role="status"></p>
        <ul class="proof-claims" data-role="verify-claims"></ul>
      </div>
    </details>
  </section>`;
}

const token = (name, fallback) => getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback;

/** Paint the table: unknown cells, a candidate family's structure, or verified signs. */
function paintGrid(canvas, n, state) {
  const size = canvas.width, cell = size / n, ctx = canvas.getContext('2d');
  const surface = token('--c-surface-2', '#efebe2'), border = token('--c-border', '#dcd5c7'), text = token('--c-muted', '#736d63');
  const blue = token('--eg-d1', '#225899'), bad = token('--c-bad', '#9a3b2a'), ink = token('--c-text', '#1d1b18');
  ctx.clearRect(0, 0, size, size);
  for (let r = 0; r < n; r++) for (let c = 0; c < n; c++) {
    const i = r * n + c;
    let fill = surface, alpha = 1;
    if (state.signs && i < state.filled) { fill = state.signs[i] ? surface : blue; }
    else if (state.program) { const params = state.program.outputs[i].parameters; const shade = state.shade(params[0]); fill = blue; alpha = 0.15 + 0.75 * shade; }
    ctx.globalAlpha = alpha; ctx.fillStyle = fill; ctx.fillRect(c * cell + 1, r * cell + 1, cell - 2, cell - 2); ctx.globalAlpha = 1;
    if (!state.program && !state.signs) { ctx.fillStyle = text; ctx.font = `${Math.round(cell * 0.55)}px sans-serif`; ctx.textAlign = 'center'; ctx.textBaseline = 'middle'; ctx.fillText('?', c * cell + cell / 2, r * cell + cell / 2 + 1); }
  }
  if (state.blocks) {
    ctx.strokeStyle = ink;
    for (let s = n / 2, w = 2.5; s >= 2; s /= 2, w = Math.max(0.75, w - 0.75)) {
      ctx.lineWidth = w;
      for (let x = s; x < n; x += s) { ctx.beginPath(); ctx.moveTo(x * cell, 0); ctx.lineTo(x * cell, size); ctx.moveTo(0, x * cell); ctx.lineTo(size, x * cell); ctx.stroke(); }
    }
  }
  if (state.refuted) { ctx.strokeStyle = bad; ctx.lineWidth = 4; ctx.strokeRect(2, 2, size - 4, size - 4); }
  ctx.strokeStyle = border; ctx.lineWidth = 1; ctx.strokeRect(0.5, 0.5, size - 1, size - 1);
}

function shader(program) {
  const firsts = [...new Set(program.outputs.map(o => o.parameters[0]))].sort((a, b) => a - b);
  return p => firsts.length < 2 ? 0.5 : firsts.indexOf(p) / (firsts.length - 1);
}

const RULES = {PrimitiveMod4: 'one orthogonality equation can never balance: its terms add up to a nonzero multiple of 4'};

/** Run the discovery race in `root`; returns true on success. */
export async function runConstruct(spec, root, h) {
  const {role, seconds, formatMs, count, el, setBusy} = h, token = h.token ?? {cancelled: false};
  // A cancelled run stops at its next await and never writes to the page again.
  const live = value => { if (token.cancelled) throw new DOMException('Cancelled', 'AbortError'); return value; };
  const n = spec.size, start = role(root, 'start'), status = role(root, 'status'), speeds = role(root, 'speeds'), skip = role(root, 'skip');
  const canvas = role(root, 'grid'), step = role(root, 'step'), clock = role(root, 'clock'), avoided = role(root, 'avoided'), avoidedLabel = role(root, 'avoided-label');
  setBusy(true);
  root.dataset.state = 'running';
  start.textContent = 'Discovering…';
  role(root, 'result').hidden = true; role(root, 'live').hidden = false; role(root, 'factors').hidden = true;
  for (const b of ['verify', 'download']) role(root, b).disabled = true;
  role(root, 'cert-count').textContent = 'Run the discovery to produce its certificates.';
  role(root, 'verify-status').textContent = ''; role(root, 'verify-claims').replaceChildren();
  const dpr = Math.min(2, devicePixelRatio || 1); canvas.width = canvas.height = Math.round(320 * dpr);
  paintGrid(canvas, n, {}); step.textContent = 'Preparing…'; avoided.textContent = '0'; avoidedLabel.textContent = 'families proposed';
  spec.session?.session.close(); spec.session = null;

  let skipped = false;
  const speedNow = () => spec.chosenSpeed ?? spec.speed;

  try {
    const source = sparseSource(n), opened = live(await openSession(source));
    spec.session = opened;
    status.textContent = 'Running at full speed…';
    const run = live(await discover(n, opened.call));
    const check0 = performance.now(); verifyOriginal(source, run.solution.lifted_assignment); const verifyMs = performance.now() - check0;
    const factors = kroneckerFactors(run.certificate.program, n);
    status.textContent = '';

    // The size ladder: discovery at every size, the raw-sign search where it runs.
    const ladder = [];
    for (const m of spec.ladder) {
      if (m === n) { ladder.push({n: m, discovery: run.seconds, parameters: run.certificate.program.parameters}); continue; }
      const s = live(await openSession(sparseSource(m)));
      try { const r = await discover(m, s.call); ladder.push({n: m, discovery: r.seconds, parameters: r.certificate.program.parameters}); } finally { s.session.close(); }
      live();
    }
    for (const row of ladder) if (row.n * row.n <= RAW_SIGN_LIMIT) {
      const s = live(await openSession(sourceExample('orthogonal')));
      try { const t = performance.now(), r = await s.call('find-witness', {certificate: null, budget: 65536}); row.plain = {seconds: (performance.now() - t) / 1000, visited: r.visited, found: r.lifted_assignment !== null}; } finally { s.session.close(); }
    }

    // Replay. The proposal step is one measured block, fast-forwarded to at most
    // 1.5 s; each tried family then plays at the chosen speed.
    skip.textContent = 'Skip to end'; skip.hidden = false; skip.onclick = () => { skipped = true; };
    const proposedAt = run.steps[0].t, end = run.seconds;
    let cursor = 0, last = null, refuted = 0, fillStart = null;
    await new Promise(resolve => {
      const frame = now => {
        if (token.cancelled) { resolve(); return; }
        const dt = last === null ? 0 : Math.min(0.1, (now - last) / 1000); last = now;
        const speed = speedNow();
        let label;
        if (skipped) cursor = end;
        else if (cursor < proposedAt) { const rate = Math.max(speed, proposedAt / 1.5); cursor += dt * rate; label = rate > speed ? 'Fast-forwarding the proposal step · times are measured' : null; }
        else cursor += dt * speed;
        cursor = Math.min(cursor, end);
        label ??= cursor >= end ? 'Replay finished · times are measured' : `Replayed at ${speed === 1 ? 'real time' : `1/${Math.round(1 / speed)} speed`} · times are measured`;
        const done = run.steps.filter(s => s.t <= cursor), current = run.steps.find(s => s.kind !== 'proposed' && s.start <= cursor && s.t > cursor) ?? done.at(-1);
        refuted = done.filter(s => s.kind === 'refuted').length;
        const found = done.find(s => s.kind === 'found');
        if (cursor < proposedAt) {
          paintGrid(canvas, n, {}); step.textContent = `Proposing factorizations of the rows and columns, from the ${count(source.sparse.equations.length)} equations alone…`;
          avoided.textContent = '0'; avoidedLabel.textContent = 'families proposed';
        } else if (found) {
          fillStart ??= now;
          const filled = skipped ? n * n : Math.min(n * n, Math.floor((now - fillStart) / 1000 * n * n));
          paintGrid(canvas, n, {signs: run.solution.lifted_assignment, filled, blocks: Boolean(factors?.aligned) && filled >= n * n});
          step.textContent = `Family ${found.index + 1} works: its ${found.program.parameters} parameters have a solution after ${count(found.visited)} tries. Filling in the signs and checking all ${count(source.sparse.equations.length)} original equations.`;
          avoided.textContent = `${count(n * n)} → ${found.program.parameters}`; avoidedLabel.textContent = 'unknowns, after the checked parameterization';
          if (filled >= n * n && (cursor >= end)) { label = 'Replay finished · times are measured'; }
        } else {
          const s = current;
          const program = run.certificate && s && s.program ? s.program : null;
          paintGrid(canvas, n, program ? {program, shade: shader(program), refuted: s.kind === 'refuted' && s.t <= cursor} : {});
          step.textContent = s?.kind === 'refuted' && s.t <= cursor
            ? `Family ${s.index + 1} refuted: ${RULES[s.rule] ?? 'a certificate shows no assignment of its parameters can work'}.`
            : s && s.kind !== 'proposed' ? `Trying family ${s.index + 1}: each entry is a product of ${program.outputs[0].parameters.length} of ${program.parameters} parameters. Shading shows which parameter each entry starts with.`
            : `${run.discovery.accepted.length} candidate families proposed, each a checked map from a few parameters to all ${count(n * n)} signs.`;
          avoided.textContent = count(refuted); avoidedLabel.textContent = `${refuted === 1 ? 'family' : 'families'} refuted by certificate`;
        }
        clock.textContent = `${seconds(cursor)} of ${seconds(end)} measured · ${label}`;
        const filledAll = !found || skipped || (now - fillStart) / 1000 >= 1;
        if (cursor >= end && filledAll) { resolve(); return; }
        requestAnimationFrame(frame);
      };
      requestAnimationFrame(frame);
    });
    live();
    skip.hidden = true;

    // Factor tiles: the accepted family's four 2 × 2 sign factors, when it is one.
    const tiles = role(root, 'factors');
    if (factors) {
      const value = p => run.solution.assignment[p] ? '−' : '+';
      tiles.replaceChildren(...factors.flatMap((f, j) => {
        const t = el('table', 'factor'); t.setAttribute('aria-label', `Factor ${j + 1}`);
        for (const row of f) { const tr = el('tr'); for (const p of row) tr.append(el('td', null, value(p))); t.append(tr); }
        return j ? [el('span', 'kron', '⊗'), t] : [t];
      }));
      tiles.hidden = false;
    }
    role(root, 'grid-caption').textContent = factors
      ? `Verified: every two of the ${n} rows are orthogonal. The table is a Kronecker product of ${spellCount(Math.log2(n))} 2 × 2 sign matrices, the structure behind Sylvester’s classic construction.`
      : `Verified: every two of the ${n} rows are orthogonal.`;
    step.textContent = factors ? `${count(n * n)} unknown signs became ${run.certificate.program.parameters} parameters: ${spellCount(Math.log2(n))} factors of 2 × 2.` : `${count(n * n)} unknown signs became ${run.certificate.program.parameters} parameters.`;
    role(root, 'payoff').textContent = `The times include JSON conversion. From the constraints alone, Evolve proposed ${count(run.discovery.accepted.length)} checked families in ${seconds(proposedAt)}, refuted ${spellCount(refuted)} that could not work, and solved the table with a ${run.certificate.program.parameters}-parameter family at ${seconds(run.seconds)}. Checking the answer against all ${count(source.sparse.equations.length)} equations took ${formatMs(verifyMs)}.`;
    role(root, 'shortcuts').textContent = `Families: ${count(run.discovery.accepted.length)} proposed · ${count(run.steps.length - 1)} tried · ${count(refuted)} refuted · 1 used`;
    const ladderTable = role(root, 'ladder');
    ladderTable.innerHTML = '<thead><tr><th>Table</th><th>Raw sign assignments</th><th>Plain search over raw signs · clock includes JSON</th><th>With Evolve · clock includes JSON</th></tr></thead>';
    const body = el('tbody');
    for (const row of ladder) {
      const tr = el('tr');
      const exp = row.n * row.n, assignments = exp <= 30 ? count(2 ** exp) : `about 10^${Math.round(exp * Math.log10(2))}`;
      tr.append(el('td', null, `${row.n} × ${row.n}`), el('td', null, assignments),
        el('td', null, row.plain ? `${seconds(row.plain.seconds)} · ${count(row.plain.visited)} assignments tried` : `not run: the raw-sign search accepts at most ${RAW_SIGN_LIMIT} signs`),
        el('td', null, `${seconds(row.discovery)} · ${row.parameters} parameters`));
      body.append(tr);
    }
    ladderTable.append(body);
    role(root, 'result').hidden = false;

    // Certificates: every proposed family's map, every refutation, the witness.
    const certs = run.discovery.accepted.length + run.rejections.length + 1;
    role(root, 'cert-count').textContent = `${count(certs)} certificates`;
    const verify = role(root, 'verify'), vstatus = role(root, 'verify-status'), list = role(root, 'verify-claims');
    verify.disabled = false; role(root, 'download').disabled = false;
    verify.onclick = async () => {
      verify.disabled = true; vstatus.textContent = 'Checking…'; list.replaceChildren();
      const t = performance.now();
      try {
        const {call} = spec.session;
        for (const c of run.discovery.accepted) await call('check-array', {certificate: c, assignment: null});
        for (const r of run.rejections) await call('check-array', {certificate: run.discovery.accepted[r.candidate], assignment: null, rejection_certificate: r.proof});
        await call('check-array', {certificate: run.certificate, assignment: run.solution.assignment});
        verifyOriginal(source, run.solution.lifted_assignment);
        vstatus.textContent = `All certificates check out, in ${formatMs(performance.now() - t)}, outside the timed run.`; vstatus.dataset.state = 'passed';
        list.replaceChildren(...[
          `Each of the ${count(run.discovery.accepted.length)} proposed families is a valid map from its parameters to the ${count(n * n)} signs.`,
          `Each of the ${count(run.rejections.length)} refutations was rechecked: no assignment of that family's parameters can satisfy the equations.`,
          `The ${n} × ${n} answer satisfies every one of the ${count(source.sparse.equations.length)} original equations.`,
          factors ? `The accepted family was checked on this page to be a Kronecker product of ${spellCount(Math.log2(n))} 2 × 2 factors.` : null,
        ].filter(Boolean).map(x => el('li', null, x)));
      } catch (error) { vstatus.textContent = `The check failed: ${error.message}`; vstatus.dataset.state = 'failed'; }
      finally { verify.disabled = false; }
    };
    role(root, 'download').onclick = () => {
      const url = URL.createObjectURL(new Blob([JSON.stringify({source, ...run}, null, 2)], {type: 'application/json'}));
      const a = document.createElement('a'); a.href = url; a.download = `ergodis-evolve-${spec.id}-certificates.json`; a.click();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
    };
    spec.lastRun = {run, factors};
    start.textContent = 'Discover again';
    root.dataset.state = 'done';
    return true;
  } catch (error) {
    if (token.cancelled) return false;
    console.error(error);
    status.textContent = `The discovery could not finish: ${error.message}`;
    start.textContent = 'Try again';
    root.dataset.state = 'failed';
    return false;
  } finally {
    if (!token.cancelled) setBusy(false);
  }
}
const spellCount = n => ['none', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine'][n] ?? n.toLocaleString('en-US');
