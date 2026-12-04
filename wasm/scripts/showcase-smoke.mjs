import { hardeningSmoke } from './hardening-smoke.mjs';
import { accessRepairChecks, refusedAccessRepair } from './access-repair-smoke.mjs';

// Load each "What Ergodis does" page, wait for its live results, and check
// the solved values the page shows.
// The two combined competitor panels each have a
// verdict that names every per-size winner, one winner cell per size and a
// rule at the fastest time.
const ENGINE_PANELS = `
    const panels = [...document.querySelectorAll('#engines .engine-panel')];
    const operation = document.querySelector('#engines').dataset.cohort === 'current';
    if (operation) assert(text('engines-summary').startsWith('Historical cohort.'), 'historical access cohort');
    else assert(text('engines-summary').startsWith('Ergodis refresh with October 2026 controls.') && text('engines-source').includes('December 3, 2026') && text('engines-source').includes('October 2026'), 'dated scaling cohorts');
    if (operation) {
      assert(panels.length === 2, 'operation engine panels');
      for (const panel of panels) {
        assert(/has the lowest measured median|are level/.test(panel.querySelector('.engine-verdict').textContent), 'operation median verdict');
        assert(panel.querySelectorAll('.winners li').length === engineRows - 1, 'operation winner rows');
        assert(panel.querySelector('.legend').firstElementChild.textContent.startsWith('Ergodis'), 'operation Ergodis first');
        assert(panel.querySelector('svg line.baseline'), 'operation fastest rule');
      }
      assert(panels[0].querySelector('svg').getAttribute('aria-label').includes('Z3') && !panels[1].querySelector('svg').getAttribute('aria-label').includes('Z3'), 'Z3 has one measured thread mode');
      assert(document.querySelector('#engines .engine-proof').textContent.includes('independent checking is separate'), 'operation proof boundary');
    } else {
    assert(panels.length === 4, 'engine panels ' + panels.length);
    for (const panel of panels.slice(0, 2)) {
      const verdict = panel.querySelector('.engine-verdict').textContent, cells = [...panel.querySelectorAll('.winners li')];
      assert(/ is fastest | are level /.test(verdict), 'engine verdict ' + verdict);
      assert(cells.length === engineRows - 1, 'engine winners ' + cells.length);
      assert(cells.every(cell => cell.dataset.winner || cell.dataset.completed), 'completed engine outcomes');
      for (const name of new Set(cells.map(cell => cell.dataset.winner).filter(name => name && name !== 'level'))) assert(verdict.includes(name + ' is fastest'), 'verdict omits ' + name + ': ' + verdict);
      for (const cell of cells.filter(cell => cell.dataset.completed)) assert(cell.textContent.includes('completes') && /[\\d,.]+ (ms|s)/.test(cell.textContent) && !cell.textContent.includes('ahead'), 'completed result hidden or ranked ' + cell.textContent);
      assert(panel.querySelector('svg line.baseline'), 'fastest rule');
      assert(verdict.endsWith('Only Ergodis also returns a checked certificate.'), 'certificate qualifier ' + verdict);
      assert(!/Z3/.test(panel.querySelector('svg').getAttribute('aria-label')), 'Z3 is a separate cohort');
      assert(panel.querySelector('svg path.line.muted') && panel.querySelector('svg text.direct.muted')?.textContent === 'C search', 'grey C reference');
      const legend = panel.querySelector('.legend').textContent;
      assert(legend.includes('Soufflé') && legend.includes('DuckDB') && !legend.includes('Z3'), 'combined competitor legend ' + legend);
      assert(panel.querySelector('.legend').firstElementChild.textContent.startsWith('Ergodis'), 'Ergodis first');
    }
    for (const panel of panels.slice(2)) assert(/Z3/.test(panel.querySelector('svg').getAttribute('aria-label')), 'separate Z3 panels');
    assert(document.querySelectorAll('#engines-table td.fastest').length >= 2 * (engineRows - 1), 'fastest cells');
    const proof = document.querySelector('#engines .engine-proof')?.textContent ?? '';
    assert(/Only Ergodis also returns a certificate/.test(proof) && /checking it takes [\\d,.]+ (ms|s)/.test(proof) && /times below cover the answer alone/.test(proof), 'certificate line ' + proof);
    }`;
const PAGES = [
  ['index.html', `
    for (let i = 0; i < 100 && !document.querySelector('#matched-solver-results .solver-comparison'); i++) await new Promise(resolve => setTimeout(resolve, 50));
    const comparisonData = await (await fetch('./matched-solver-comparisons.json')).json();
    assert(document.querySelectorAll('#matched-solver-results .solver-comparison').length === comparisonData.groups.length, 'matched solver groups');
    assert(document.getElementById('matched-solvers-heading').textContent === 'Matched solver comparisons', 'competitor-neutral heading');
    for (const group of comparisonData.groups) {
      const panel = document.querySelector('[data-comparison="' + group.id + '"]');
      if (group.measurement_dates) {
        const status = panel.querySelector('.status').textContent;
        assert(!panel.querySelector('h3').textContent.startsWith('Historical:') && status.includes(group.measurement_dates.ergodis) && status.includes('October 2026'), 'mixed-date cohort label ' + group.id);
      } else if (group.historical) {
        assert(panel.querySelector('h3').textContent.startsWith('Historical:') && panel.querySelector('.status').textContent.includes('before selective static-index sizing'), 'historical cohort label ' + group.id);
      }
      const completed = group.rows.flatMap(row => row.arms.filter(arm => arm.status === 'ok' && arm.ms > 0));
      assert(panel.querySelectorAll('svg circle[data-solver]').length === completed.length, 'completed points ' + group.id);
      assert(panel.querySelectorAll('.comparison-ratio').length === group.rows.length, 'one integrated annotation per input ' + group.id);
      for (const arm of completed) assert([...panel.querySelectorAll('svg circle[data-solver]')].some(point => point.dataset.solver === arm.id && Number(point.dataset.ms) === arm.ms && point.dataset.tooltip.includes(arm.label)), 'measured point and tooltip ' + arm.id);
      for (const row of group.rows) for (const arm of row.arms.filter(arm => arm.status !== 'ok')) assert(panel.textContent.includes(arm.note || (arm.status === 'oom' ? 'out of memory' : arm.status)), 'incomplete outcome ' + arm.id);
    }
    const threadedDates = comparisonData.groups.find(group => group.id === 'datalog-threads').measurement_dates;
    for (const row of document.querySelectorAll('#fit-table [data-datalog-input]')) {
      assert(row.querySelector('[data-winner]').textContent.startsWith('Mixed dates: '), 'mixed-date result label');
      assert(row.querySelector('[data-clock]').textContent.includes(new Intl.DateTimeFormat('en-US', { dateStyle: 'long', timeZone: 'UTC' }).format(new Date(threadedDates.ergodis))) && row.querySelector('[data-clock]').textContent.includes('different dates'), 'mixed-date result clock');
    }
    assert(document.querySelector('[data-comparison="integer-gap-scheduling"] .comparison-ratio').textContent.includes('1.3× median'), 'matched speed multiple highlight');
    assert(document.querySelector('[data-comparison="integer-gap-scheduling"] circle[data-solver="cp-sat-linear-1-cold-native"]').dataset.tooltip.includes('6 ms'), 'exact timing tooltip');
    const scheduling = document.querySelector('[data-comparison="integer-gap-scheduling"]');
    assert(scheduling.querySelectorAll('svg circle[data-solver="cp-sat-1"]').length === 3 && scheduling.querySelectorAll('svg circle[data-solver="cp-sat-8"]').length === 3, 'both CP-SAT configurations plotted');
    assert(scheduling.textContent.includes('independent checking separate') && scheduling.querySelector('.comparison-failures').textContent.includes('bounded:'), 'paid proof boundary and bounded Z3 outcomes');
    assert(/^\\d[\\d,]*$/.test(text('shrink-steps')), 'repair steps ' + text('shrink-steps'));
    assert(text('shrink-cost') === '3', 'repair cost ' + text('shrink-cost'));
    assert(document.querySelectorAll('#reuse-map rect.cell').length === 2856, 'reuse heatmap');
    assert(document.querySelector('.verdict.refuted') && document.querySelector('.verdict.admitted'), 'shortcut verdicts');
    assert(text('proof-packages') === '250,000' && text('proof-affected') === '187,588' && text('proof-safe') === '62,412', 'blast radius ' + text('proof-affected'));
    assert(/ms$/.test(text('proof-check')), 'certificate check ' + text('proof-check'));
    assert([...document.querySelectorAll('#fit-table tr[data-timing-pending]')].every(row => !row.dataset.faster && /pending/.test(row.textContent)), 'pending comparisons carry no speed ranking');
    assert(document.querySelectorAll('#fit-table tr[data-partition-operation]').length === 2 && document.querySelector('#fit-table').textContent.includes('Cold: 10.30 ms versus 13.52 ms') && [...document.querySelectorAll('#fit-table tr[data-partition-operation]')].every(row => row.dataset.faster === 'Ergodis'), 'post-import partition comparisons and checked win');
    const losses = [...document.querySelectorAll('#fit-table tr[data-faster]')].filter(row => row.dataset.faster !== 'Ergodis');
    assert(/^Ergodis has the lower reported time in \\d+ of the \\d+ comparisons with current timings/.test(text('fit-verdict')) && losses.every(row => text('fit-verdict').includes(row.dataset.faster + ' wins on')) && (!document.querySelector('#fit-table tr[data-certificate]') || text('fit-verdict').includes('marked ✓, Ergodis also returns a certificate')), 'comparison verdict ' + text('fit-verdict'));`],
  ['repair.html', `
    assert(text('fig-cost') === '3', 'repair cost ' + text('fig-cost'));
    assert(/equals the lost block/.test(text('proof-note')), 'repair replay ' + text('proof-note'));
    assert(document.querySelectorAll('#scaling-table tr').length === 9, 'scaling table');
    const repair = await import(new URL('repair-model.js', location.href).href);
    const client = new repair.RepairClient();
    try {
      const response = await client.solve(repair.stripe(8));
      assert(response.dense instanceof Uint8Array && response.dense.byteLength > 64, 'repair worker returns dense bytes');
      assert(response.clock_scope === 'dense certificate output', 'repair worker clock boundary');
      const checked = repair.replay(repair.stripe(8), response.result.local_labels);
      assert(checked.repairs && checked.reads.length === response.result.cost, 'dense repair result replays');
    } finally { client.close(); }
  `],
  ['shortcut.html', `
    const outcomes = [...document.querySelectorAll('.check')].map(card => card.dataset.outcome).join(',');
    assert(outcomes === 'Refuted,Refuted,Admitted', 'shortcut outcomes ' + outcomes);
    assert(/5 reads/.test(document.querySelector('.check .compare')?.textContent), 'refuted shortcut cost');
    assert(/global parity on rack 2, global parity on rack 4/.test(text('check-status')), 'cheapest repair');`],
  ['budgets.html', `
    assert(text('fig-budgets') === '2,856', 'budget count ' + text('fig-budgets'));
    assert(text('fig-checked') === 'All', 'budget replay ' + text('fig-checked'));
    assert(/^74 of 240 repairs$/.test(document.querySelector('#selection h3')?.textContent), 'selected budget');`],
  ['blast.html', `
    assert(document.querySelectorAll('#rollout-benchmark-table tr[data-outcome="complete"]').length === 17 && document.querySelectorAll('#rollout-benchmark-table tr[data-outcome="bounds"]').length === 1, 'benchmark proof coverage');
    assert(document.querySelector('#rollout-benchmark').textContent.includes('all 16 budgets on 17 of these 18 graphs'), 'benchmark summary');
    assert(document.querySelector('#rollout-benchmark').textContent.includes('CP-SAT leaves one budget open') && document.querySelector('#rollout-benchmark').textContent.includes('257,801') && document.querySelector('#rollout-benchmark').textContent.includes('Four runners, three deploy slots: 14–15 rounds'), 'current detailed grid outcomes');
    assert(text('fig-affected') === '187,588' && text('fig-safe') === '62,412', 'affected ' + text('fig-affected'));
    assert(/same set/.test(text('blast-status')), 'graph search replay ' + text('blast-status'));
    const chain = [...document.querySelectorAll('#chain .pkg')].map(node => node.textContent);
    assert(chain.length === 11 && chain.at(-1) === 'ansi-core', 'certified chain ' + chain.join(' > '));
    document.getElementById('check').click();
    for (let i = 0; i < 200 && document.documentElement.dataset.checked !== 'true'; i++) await new Promise(resolve => setTimeout(resolve, 50));
    assert(document.documentElement.dataset.checked === 'true', 'certificate check ' + text('verdict'));
    assert(text('fig-replay') === 'Confirmed', 'record replay');
    assert(/^Prepared binary encoding.*finite-boolean-prepared-rules\.v1$/.test(text('source-form')), 'source form ' + text('source-form'));
    assert(/Incomplete/.test(document.querySelector('.verdict-line.forged')?.textContent), 'forged certificate');
    const rollout = () => document.documentElement.dataset.rollout;
    const until = async (done, label) => { for (let i = 0; i < 400 && !done(); i++) await new Promise(resolve => setTimeout(resolve, 50)); assert(done(), label + ' ' + text('rollout-status')); };
    const map = () => [...document.querySelectorAll('#budget-map button')].map(cell => cell.textContent).join(',');
    assert(rollout() === '0:1x6' && text('fig-rebuild') === '13 of 13' && text('fig-redeploy') === '6' && text('fig-states') === '1' && text('fig-proved') === 'All 16', 'rollout ' + text('rollout-status'));
    assert(text('fig-replayed') === 'All 16' && map() === '13,7,5,5,13,7,5,5,13,7,6,6,13,9,9,9' && /no search was needed/.test(text('rollout-status')), 'rollout budgets ' + map());
    assert(text('plan-heading') === '7 rounds with 2 runners and 2 deploy slots' && /^Both schedules replayed/.test(text('plan-replay')) && /meets that bound/.test(text('plan-bound')), 'rollout plan ' + text('plan-heading'));
    assert(document.querySelectorAll('#plan [data-schedule=ergodis] .rounds li').length === 7 && document.querySelectorAll('#plan [data-schedule=ergodis] .task').length === 19, 'rollout rounds');
    const {AllocationClient}=await import('./allocation-client.js');
    const allocationSource={dimensions:2,maxima:[2,1],families:[[[1,0]],[[1,1]]]};
    const unbuilt=new AllocationClient();await unbuilt.prepare(allocationSource);let refused=false;try{await unbuilt.query([[1,0]]);}catch{refused=true;}finally{unbuilt.close();}assert(refused,'query before table build must be refused');
    const prepared=new AllocationClient();try{await prepared.prepare(allocationSource);const built=(await prepared.surface([[1,0]])).result,next=(await prepared.query([[2,1],[0,0]])).result;assert(built.answers[0].scheduled===1 && next.answers[0].scheduled===2 && next.answers[1].scheduled===0 && next.build_ms===0,'read-only surface queries');}finally{prepared.close();}
    assert(window.blastDecision.valid && blastDecision.chain <= blastDecision.lower && blastDecision.lower <= blastDecision.rounds && blastDecision.ordinary >= blastDecision.rounds, 'schedule comparison and bounds');
    assert(text('critical-chain').includes('must run one after another') && text('resource-effect').includes('One more'), 'bottleneck explanation');
    const originalCell=document.querySelector('#budget-map [data-r="2"][data-s="2"]'),originalRect=originalCell.getBoundingClientRect(),originalScroll=window.scrollY;
    document.getElementById('extra-runner').click();
    assert(blastDecision.budget[0]===3 && blastDecision.budget[1]===2 && blastDecision.rounds===6, 'extra runner updates checked plan');
    document.getElementById('extra-slot').click();
    assert(blastDecision.budget[0]===3 && blastDecision.budget[1]===3 && blastDecision.rounds===5, 'extra deployment slot updates checked plan');
    originalCell.click();
    const restoredRect=originalCell.getBoundingClientRect();
    assert(Math.abs(restoredRect.y-originalRect.y)<=1 && Math.abs(window.scrollY-originalScroll)<=1 && blastDecision.budget[0]===2, 'schedule selection must not move the map');
    const services = document.getElementById('services'), teams = document.getElementById('teams');
    const choose = (t, s) => { teams.value = String(t); services.value = String(s); services.dispatchEvent(new Event('input')); };
    choose(0, 5);
    await until(() => rollout() === '0:1x12', 'twelve-service rollout');
    assert(text('fig-states') === '1' && text('fig-replayed') === 'All 16' && text('fig-proved') === 'All 16' && map() === '19,11,8,7,19,11,8,7,19,11,9,9,19,15,15,15', 'twelve-service rollout ' + text('rollout-status'));
    choose(0, 8);
    await until(() => rollout() === '0:1x18', 'eighteen-service rollout');
    assert(text('fig-proved') === 'All 16' && map() === '26,14,10,8,26,14,10,9,26,14,12,12,26,21,21,21', 'eighteen-service rollout ' + text('rollout-status'));
    choose(1, 5);
    await until(() => rollout() === '0:2x12', 'two-team rollout');
    assert(text('fig-rebuild') === '36 of 38' && text('fig-states') === '126,228' && text('fig-replayed') === 'All 16' && text('fig-proved') === 'All 16' && /one search of 126,228 sets of finished tasks settled the last one/.test(text('rollout-status')), 'two-team rollout ' + text('rollout-status'));
    assert(map() === '36,18,13,10,36,18,13,10,36,18,13,13,36,25,25,25', 'two-team budgets ' + map());
    choose(2, 5);
    await until(() => rollout() === 'bounds:0:3x12', 'three-team rollout');
    assert(text('fig-states') === 'none' && text('fig-replayed') === 'All 16' && text('fig-proved') === '15 of 16' && /91 tasks are more than the 63/.test(text('rollout-status')), 'three-team rollout ' + text('rollout-status'));
    assert(map() === '55,28,19,14,55,28,19,14–15,55,28,19,19,55,37,37,37' && document.querySelectorAll('#budget-map button[data-gap]').length === 1, 'three-team budgets ' + map());
    document.querySelector('#budget-map button[data-r="4"][data-s="3"]').click();
    assert(text('plan-heading') === '15 rounds with 4 runners and 3 deploy slots' && /^No plan can take fewer than 14 rounds.*within 1 round of shortest/.test(text('plan-bound')) && !/meets that bound|is the fewest/.test(text('plan-bound')), 'gap plan ' + text('plan-bound'));
    assert(/^Both schedules replayed/.test(text('plan-replay')) && document.querySelectorAll('#plan [data-schedule=ergodis] .rounds li').length === 15, 'gap plan replay');
    document.querySelector('#budget-map button[data-r="2"][data-s="2"]').click();
    choose(0, 2);
    await until(() => rollout() === '0:1x6', 'restored rollout');
    const library = document.querySelectorAll('.chip')[3];
    library.click();
    await until(() => rollout() === library.dataset.id + ':1x6', 'library rollout');
    assert(text('fig-affected') === '76' && text('fig-rebuild') === '4 of 13' && text('fig-redeploy') === '3' && text('fig-replayed') === 'All 16', 'library rollout ' + text('rollout-status'));
    assert(text('plan-heading') === '4 rounds with 2 runners and 2 deploy slots' && /^No plan can take fewer than 4 rounds.*meets that bound/.test(text('plan-bound')), 'library plan ' + text('plan-bound'));
    document.getElementById('check').click();
    for (let i = 0; i < 200 && document.documentElement.dataset.checked !== 'true'; i++) await new Promise(resolve => setTimeout(resolve, 50));
    assert(document.documentElement.dataset.checked === 'true' && /The 76 packages listed are affected/.test(text('verdict')), 'library certificate check ' + text('verdict'));
    for (let i = 0; i < 500 && document.documentElement.dataset.ladder !== 'done'; i++) await new Promise(resolve => setTimeout(resolve, 50));
    const ladder = [...document.querySelectorAll('#ladder-table tr')].slice(1).map(row => row.cells[0].textContent).join(' ');
    assert(document.documentElement.dataset.ladder === 'done' && ladder === '1,000 4,000 16,000 64,000 250,000 340,000', 'scaling ladder ' + ladder + ' ' + text('ladder-status'));
    assert(document.querySelectorAll('#ladder svg circle.dot').length === 3 * 6, 'scaling chart');
    const engineRows = document.querySelectorAll('#engines-table tr').length;
    assert(!document.getElementById('engines').hidden && engineRows > 2 && (/Ergodis \\(\\d+ threads\\)/.test(text('engines-summary')) && /CPU time/.test(text('engines-summary')) || document.querySelector('#engines').dataset.cohort === 'current' && text('engines-summary').includes('best measured thread count')), 'engines section ' + engineRows + ' ' + text('engines-summary'));${ENGINE_PANELS}`],
  ['access.html', `
    assert(text('fig-reach') === '5,086' && text('fig-violations') === '301' && text('fig-unable') === '46,621', 'access audit ' + text('fig-reach'));
    assert(/same access rights/.test(text('audit-status')), 'group walk replay ' + text('audit-status'));
    const route = [...document.querySelectorAll('#route .pkg')].map(node => node.textContent);
    assert(route.length === 6 && route[1] === 'contractors-acme' && route.at(-1) === 'Production database', 'certified route ' + route.join(' > '));
    assert(document.documentElement.dataset.fixed === '2' && text('fix-singles') === '0 of 8' && text('fix-edits') === '2', 'smallest fix ' + text('fix-status'));
    assert(document.querySelectorAll('#fix-best .fix-edits li').length === 2 && /Accepted/.test(text('fix-best')), 'proved fix');
    ${accessRepairChecks()};
    assert(text('esc-target') === '8 h', 'cheapest route ' + text('esc-target'));
    document.getElementById('cut').click();
    for (let i = 0; i < 100 && text('esc-target') === '8 h'; i++) await new Promise(resolve => setTimeout(resolve, 50));
    assert(text('esc-target') === '13 h' && /verified before it committed/.test(text('esc-status')), 'checked retraction ' + text('esc-status'));
    document.getElementById('check').click();
    for (let i = 0; i < 200 && document.documentElement.dataset.checked !== 'true'; i++) await new Promise(resolve => setTimeout(resolve, 50));
    assert(document.documentElement.dataset.checked === 'true', 'certificate check ' + text('verdict'));
    assert(text('fig-replay') === 'Confirmed', 'record replay');
    assert(/^Prepared binary encoding.*finite-boolean-prepared-rules\.v1$/.test(text('source-form')), 'source form ' + text('source-form'));
    assert(/Incomplete/.test(document.querySelector('.verdict-line.forged')?.textContent), 'hidden violator');
    for (let i = 0; i < 500 && document.documentElement.dataset.ladder !== 'done'; i++) await new Promise(resolve => setTimeout(resolve, 50));
    const ladder = [...document.querySelectorAll('#ladder-table tr')].slice(1).map(row => row.cells[0].textContent).join(' ');
    assert(document.documentElement.dataset.ladder === 'done' && ladder === '1,000 3,000 10,000 30,000 90,000', 'scaling ladder ' + ladder + ' ' + text('ladder-status'));
    assert(document.querySelectorAll('#ladder svg circle.dot').length === 3 * 5, 'scaling chart');
    const engineRows = document.querySelectorAll('#engines-table tr').length;
    assert(!document.getElementById('engines').hidden && engineRows > 2 && (/Ergodis \\(\\d+ threads\\)/.test(text('engines-summary')) && /CPU time/.test(text('engines-summary')) || document.querySelector('#engines').dataset.cohort === 'current' && text('engines-summary').includes('best measured thread count')), 'engines section ' + engineRows + ' ' + text('engines-summary'));${ENGINE_PANELS}`],
];

export async function showcaseSmoke(webSocketUrl, origin, { onlyPages, accessPageUrl } = {}) {
  const socket = new WebSocket(webSocketUrl);
  await new Promise((resolve, reject) => { socket.addEventListener('open', resolve, { once: true }); socket.addEventListener('error', reject, { once: true }); });
  let sequence = 500;
  const pending = new Map();
  socket.addEventListener('message', ({ data }) => {
    const message = JSON.parse(data);
    const entry = pending.get(message.id);
    if (!entry) return;
    pending.delete(message.id);
    clearTimeout(entry.timer);
    if (message.error) entry.reject(new Error(JSON.stringify(message.error))); else entry.resolve(message.result);
  });
  const send = (method, params = {}) => {
    const id = sequence++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { pending.delete(id); reject(new Error(`showcase smoke timed out: ${method}`)); }, 30_000);
      pending.set(id, { resolve, reject, timer });
      socket.send(JSON.stringify({ id, method, params }));
    });
  };
  try {
    await send('Page.enable');
    const pages = PAGES.filter(([page]) => !onlyPages || onlyPages.includes(page));
    if (accessPageUrl) pages.push([accessPageUrl, accessRepairChecks()]);
    for (const [page, checks] of pages) {
      const url = new URL(page, `${origin}/`).href;
      const navigation = await send('Page.navigate', { url });
      if (navigation.errorText) throw new Error(`${page}: ${navigation.errorText}`);
      const deadline = Date.now() + 20_000;
      let outcome;
      while (Date.now() < deadline) {
        const state = await send('Runtime.evaluate', { returnByValue: true, expression: `({ url: location.href, ready: document.documentElement.dataset.ready })` }).catch(() => null);
        if (state?.result?.value?.url === url && state.result.value.ready === 'true') {
          outcome = await send('Runtime.evaluate', { returnByValue: true, awaitPromise: true, expression: `(async () => {
            const text = id => document.getElementById(id)?.textContent.trim();
            const assert = (value, message) => { if (!value) throw new Error(message); };
            ${checks}
            return true;
          })()` });
          break;
        }
        await new Promise(resolve => setTimeout(resolve, 50));
      }
      if (!outcome) throw new Error(`${page}: live results did not finish`);
      if (outcome.exceptionDetails) throw new Error(`${page}: ${outcome.exceptionDetails.exception?.description ?? outcome.exceptionDetails.text}`);
      if (page === 'access.html' || page === accessPageUrl) {
        console.log(`access-repair-smoke: ${url} named deletions, acceptance, preserved rights and claim limits pass; wrong labels and missing result rejected`);
        if (page === 'access.html') await hardeningSmoke(send);
        await refusedAccessRepair(send, url);
      }
    }
  } finally { socket.close(); }
}
