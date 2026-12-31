// The front page: a carousel of examples (examples.js) and a measured strip
// that the claim module works out from the comparison data.
//
// Neither may delay the page: their code and data are fetched once the page has
// loaded and the reader comes near them, and a solver only when one is asked to run.

const $ = id => document.getElementById(id);
const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const count = n => n.toLocaleString('en-US');
const WORDS = ['no', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten', 'eleven', 'twelve'];
const spell = n => WORDS[n] ?? count(n);

// ---------------------------------------------------------------------------
// Measured strip: a few selected rows, each computed by the claim module from
// the same data the Benchmarks page draws. Losses stay in; what Ergodis refused
// or did not finish is in the small line.

const STRIP = [
  {key: 'matched:datalog-z3', problem: 'Recursive questions about graphs, one thread'},
  {key: 'smt:qf-uflia', problem: 'Logic formulas from SMT-LIB, by family'},
  {key: 'sat:kissat', problem: 'SAT formulas with a structure that Ergodis knows'},
  {key: 'capacity:selection', problem: 'Best selection within one capacity'},
  {key: 'access:access', largest: true, problem: g => `Access audit, ${g.rows.at(-1).human}, one thread`},
  {key: 'matched:application-operations', row: '100,000 cloud repairs', problem: 'Batches of 100,000 cloud repairs'},
  {key: 'matched:precedence-budget-grid', problem: g => `Every budget of a rollout schedule, ${spell(g.rows.length)} graphs`},
];

function stripRow(spec, groups, { compareRow, summariseGroup, solverFamily, formatMs, formatRatio }) {
  const group = groups.find(g => g.key === spec.key);
  if (!group) { console.warn(`Measured strip: no comparison group "${spec.key}"`); return ''; }
  const link = `/ergodis/demos/benchmarks#${escape(group.anchor)}`;
  const problem = typeof spec.problem === 'function' ? spec.problem(group) : spec.problem;
  let result, detail;
  const row = spec.largest ? group.rows.at(-1) : spec.row ? group.rows.find(r => r.label === spec.row) : null;
  if (row) {
    const c = compareRow(row), vs = c.best ? escape(solverFamily(c.best)) : '';
    result = c.outcome === 'win' ? `<strong>${formatRatio(c.ratio)} faster</strong> than ${vs}`
      : c.outcome === 'loss' ? `<strong class="loss">${formatRatio(c.ratio)} slower</strong> than ${vs}`
      : c.outcome === 'level' ? `<strong>Level</strong> with ${vs}` : c.outcome === 'only' ? '<strong>Only Ergodis finished</strong>' : 'No completed comparison';
    detail = c.best && c.ours ? `${formatMs(c.ours.ms)} against ${formatMs(c.best.ms)}` : '';
  } else {
    const s = summariseGroup(group), n = group.rows.length;
    const bits = [];
    if (s.wins.length) bits.push(`<strong>faster on ${s.wins.length === n ? `all ${spell(n)}` : `${spell(s.wins.length)} of ${spell(n)}`}</strong> (${formatRatio(s.winRange[0])} to ${formatRatio(s.winRange[1])})`);
    if (s.only.length) bits.push(`only finisher on ${spell(s.only.length)}`);
    if (s.level.length) bits.push(`level on ${spell(s.level.length)}`);
    if (s.losses.length) bits.push(`<strong class="loss">slower on ${spell(s.losses.length)}</strong> (up to ${formatRatio(s.lossRange[1])})`);
    if (s.none.length) bits.push(`no full answer from any solver on ${spell(s.none.length)}`);
    const rivals = [...new Set(s.results.filter(r => r.best).map(r => solverFamily(r.best)))];
    result = bits.join(', ');
    const behind = s.behind.length ? `Ergodis ${s.behind.every(r => r.ours?.status === 'refused') ? 'refused' : 'has not finished on'} ${spell(s.behind.length)}` : '';
    detail = [rivals.length ? `Fastest other solver: ${rivals.map(escape).join(' or ')}` : '', behind].filter(Boolean).join('. ');
  }
  return `<li><span class="m-problem">${escape(problem)}</span><span class="m-result">${result}${detail ? `<small>${detail}</small>` : ''}</span><a class="m-link" href="${link}" aria-label="${escape(problem)}: all results">Results</a></li>`;
}

async function measured() {
  const claims = await import('/ergodis/demos-assets/kit/claims.js');
  const groups = await claims.loadComparisons();
  const rows = STRIP.map(spec => stripRow(spec, groups, claims)).filter(Boolean);
  $('measured').innerHTML = rows.length ? `<ol class="measured-list">${rows.join('')}</ol>` : '<p class="idea-note">Comparison unavailable.</p>';
}

/** Show the examples one at a time, with a tab for each and buttons to step. */
function carousel() {
  const root = document.querySelector('.carousel'), tabs = root.querySelector('.carousel-tabs'), step = root.querySelector('.carousel-step');
  const slides = [...root.querySelectorAll('.slide')];
  const show = (at, focus) => {
    const chosen = (at + slides.length) % slides.length;
    slides.forEach((slide, i) => {
      slide.classList.toggle('on', i === chosen);
      tabs.children[i].setAttribute('aria-selected', String(i === chosen));
      tabs.children[i].tabIndex = i === chosen ? 0 : -1;
    });
    if (focus) tabs.children[chosen].focus();
  };
  // Opening an example solves it at once; its button then goes on from there.
  const open = (at, focus) => {
    show(at, focus);
    const slide = slides[current()];
    if (!slide.classList.contains('ran')) act('run', keyOf(slide));
  };
  const current = () => slides.findIndex(slide => slide.classList.contains('on'));
  const keyOf = slide => slide.id.slice('slide-'.length);
  root.addEventListener('click', event => { if (event.target.closest('.run')) act('press', keyOf(event.target.closest('.slide'))); });
  root.addEventListener('change', event => act('choose', keyOf(event.target.closest('.slide'))));
  slides.forEach((slide, i) => {
    const title = slide.querySelector('h3'), tab = document.createElement('button');
    Object.assign(tab, {type: 'button', id: `tab-${slide.id}`, textContent: title.textContent});
    tab.setAttribute('role', 'tab'); tab.setAttribute('aria-controls', slide.id);
    tab.addEventListener('click', () => open(i));
    tabs.append(tab);
    slide.setAttribute('role', 'tabpanel');
  });
  tabs.addEventListener('keydown', event => {
    const move = {ArrowRight: 1, ArrowLeft: -1}[event.key];
    if (move) { event.preventDefault(); open(current() + move, true); }
  });
  step.addEventListener('click', event => { const button = event.target.closest('[data-step]'); if (button) open(current() + Number(button.dataset.step)); });
  root.querySelector('.slides').classList.add('live');
  tabs.hidden = step.hidden = false;
  show(0);
}
carousel();

const loaded = document.readyState === 'complete' ? Promise.resolve() : new Promise(resolve => addEventListener('load', resolve, {once: true}));
/** Call `start` once, after the page has loaded, when `element` is near the window. */
function whenNear(element, start) {
  const watch = new IntersectionObserver(entries => {
    if (!entries.some(entry => entry.isIntersecting)) return;
    watch.disconnect();
    loaded.then(start);
  }, {rootMargin: '300px'});
  watch.observe(element);
}
let examples;
/** The examples' code, with its pictures drawn when it arrives. */
const ready = () => examples ??= import('/ergodis/demos-assets/start/examples.js').then(module => { module.draw(); return module; });
/** Pass an action on to an example, however early the reader asks for it. */
async function act(action, key) {
  if (!examples) document.querySelector(`#slide-${key} .wasm output`).textContent = 'Loading…';
  try { await (await ready())[action](key); }
  catch (error) { examples = undefined; fail(`slide-${key}`, error); }
}

const fail = (id, error) => {
  console.warn(`Start panel ${id} failed`, error);
  const place = $(id)?.querySelector('.wasm output') ?? $(id);
  if (place) place.textContent = 'Could not load. Please try again.';
};
whenNear(document.querySelector('.carousel'), () => ready().catch(error => console.warn('The examples did not load', error)));
whenNear($('measured'), () => {
  import('/ergodis/demos-assets/start/highlights.js').then(module => module.showTally()).catch(error => fail('tally', error));
  measured().catch(error => fail('measured', error));
});
document.body.dataset.ready = 'true';
