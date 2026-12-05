// Demos tour: the track list, chapter navigation and hydration of the
// shared blocks every Demos page uses.
//
// A page includes `<nav data-tour></nav>` near its top and
// `<footer data-tour-next></footer>` at its end; both are filled from the
// tour's tracks by matching location.pathname. Blocks marked `[data-claim]`
// and `details[data-how]` are hydrated by claims.js and how.js when present.
//
// The tracks come from the workspace navigation: every page in the Demos
// section, in navigation order, with consecutive pages of one group forming a
// track. The server merges the core's pages with any site's pages there, so
// chapters added by a site extension join the same tour. Without a server,
// TRACKS below is the tour.

export const TRACKS = [
  {id: 'start', title: 'Start here', chapters: [
    {route: '/demos', title: 'What Ergodis is for', idea: 'What Ergodis answers, why it exists and where it sits among solvers.'},
  ]},
  {id: 'storage', title: 'Storage repair', chapters: [
    {route: '/demos/repair', title: 'Rebuild a lost block', idea: 'Read plans multiply with every disk, but the exact search grows only linearly.'},
    {route: '/demos/shortcut', title: 'Check a shortcut', idea: 'A shortcut is proved safe or refuted with a counterexample.'},
    {route: '/demos/budgets', title: 'Every budget at once', idea: 'One preparation answers every budget exactly.'},
    {route: '/demos/reuse', title: 'Prepare once, recover anywhere', idea: 'Prepared answers serve every later failure.'},
  ]},
  {id: 'proof', title: 'Datalog over graphs', chapters: [
    {route: '/demos/affected', title: 'Who is affected', idea: 'Ergodis finds every affected package and certifies that the rest are safe.'},
    {route: '/demos/access', title: 'Who can get in', idea: 'Ergodis computes exact access lists, and a certificate proves who cannot get in.'},
    {route: '/demos/real-dependencies', title: 'On real dependency data', idea: 'The same proof runs on real npm and Debian graphs.'},
  ]},
  {id: 'evolve', title: 'Discovered shortcuts', chapters: [
    {route: '/demos/evolve', title: 'Evolve in action', idea: 'Evolve finds and proves shortcuts during the solve.'},
  ]},
  {id: 'quantum', title: 'Quantum error correction', chapters: [
    {route: '/demos/decoding', title: 'What happened?', idea: 'Decode detector events into the likeliest fault.'},
    {route: '/demos/code-distance', title: 'How strong is the code?', idea: 'Find the smallest undetectable logical error.'},
    {route: '/demos/circuit-distance', title: 'How strong is the circuit?', idea: 'Prove no small set of faults goes undetected.'},
  ]},
  {id: 'further', title: 'Going further', chapters: [
    {route: '/demos/how-it-works', title: 'How it is solved', idea: 'Follow each problem family layer by layer, down to the compiled kernel.'},
    {route: '/demos/tailoring', title: 'What a tailored search can still answer', idea: 'Each tailoring step keeps some questions and rules others out.'},
    {route: '/demos/performance', title: 'Performance engineering', idea: 'See the rules that keep search loops fast, each backed by a measurement.'},
    {route: '/demos/benchmarks', title: 'Benchmarks', idea: 'See every comparison, wins and losses alike, timed under one rule.'},
    {route: '/demos/play', title: 'Player vs SRE bot', idea: 'Break the storage; a bot repairs it with prepared answers.'},
  ]},
];

const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const BASE_PATH = "/ergodis";
const stripBase = p => (BASE_PATH && p.startsWith(BASE_PATH) ? (p.slice(BASE_PATH.length) || '/') : p);
const here = () => {
  let p = stripBase(location.pathname).replace(/\/index\.html$/, '').replace(/\/+$/, '') || '/';
  if (p === '/') return '/demos';
  return p;
};

let current = TRACKS;

/** Tracks from the Demos section of the workspace navigation. */
function tracksFromNav(nav) {
  const pages = nav?.sections?.find(section => section.id === 'demos')?.pages ?? [];
  const tracks = [];
  for (const page of pages) {
    const title = page.group ?? 'Demos';
    if (tracks.at(-1)?.title !== title) tracks.push({id: title.toLowerCase().replace(/[^a-z0-9]+/g, '-'), title, chapters: []});
    tracks.at(-1).chapters.push({route: page.route, title: page.title, idea: page.summary});
  }
  return tracks;
}

/** The tour's tracks: the navigation's Demos section when a server provides
 * one, otherwise TRACKS. Resolves once per page. */
export const tourTracks = (async () => {
  try {
    const response = await fetch('/ergodis/api/nav', {cache: 'no-store'});
    if (response.ok) {
      const tracks = tracksFromNav(await response.json());
      if (tracks.length) current = tracks;
    }
  } catch {}
  return current;
})();

/** The track and chapter index of `path`, or null. */
export function locate(path = here(), tracks = current) {
  for (const track of tracks) {
    const index = track.chapters.findIndex(c => c.route === path);
    if (index >= 0) return {track, index};
  }
  return null;
}

/** The chapter after `path` in tour order, crossing into the next track. */
export function nextChapter(path = here(), tracks = current) {
  const all = tracks.flatMap(track => track.chapters.map(chapter => ({track, chapter})));
  const at = all.findIndex(entry => entry.chapter.route === path);
  return at >= 0 ? all[at + 1] ?? null : null;
}

function renderNav(el, at) {
  const {track, index} = at;
  const chapters = track.chapters.length > 1
    ? `<ol>${track.chapters.map((c, i) => `<li>${i === index ? `<span aria-current="page">${escape(c.title)}</span>` : `<a href="/ergodis${c.route}">${escape(c.title)}</a>`}</li>`).join('')}</ol>`
    : '';
  el.classList.add('tour-nav');
  el.setAttribute('aria-label', `${track.title} chapters`);
  el.innerHTML = `<a class="tour-track" href="/ergodis/sections/demos">${escape(track.title)}</a>${chapters}`;
}

function renderNext(el, path) {
  const next = nextChapter(path);
  el.classList.add('tour-next');
  if (!next) { el.innerHTML = `<a href="/ergodis/sections/demos"><div class="tour-next-body"><span>Back to</span><strong>All demos</strong></div><span class="tour-next-cta" aria-hidden="true">Browse →</span></a>`; return; }
  const label = locate(path)?.track === next.track ? 'Next chapter' : `Next: ${escape(next.track.title)}`;
  el.innerHTML = `<a href="/ergodis${next.chapter.route}"><div class="tour-next-body"><span>${label}</span><strong>${escape(next.chapter.title)}</strong><em>${escape(next.chapter.idea)}</em></div><span class="tour-next-cta" aria-hidden="true">Continue →</span></a>`;
}

/** Fill the tour navigation and hydrate shared blocks under `root`. */
export async function hydrate(root = document) {
  await tourTracks;
  const path = here();
  const at = locate(path);
  for (const el of root.querySelectorAll('[data-tour]')) if (at) renderNav(el, at);
  for (const el of root.querySelectorAll('[data-tour-next]')) renderNext(el, path);
  const tasks = [];
  if (root.querySelector('pre.rules')) tasks.push(import('./highlight.js').then(({highlight}) => {
    for (const pre of root.querySelectorAll('pre.rules')) {
      const code = pre.querySelector('code') ?? pre;
      if (code.dataset.highlighted) continue;
      code.innerHTML = highlight(code.textContent, 'datalog');
      code.dataset.highlighted = 'datalog';
      const tag = document.createElement('span');
      tag.className = 'code-lang'; tag.textContent = 'Datalog';
      pre.prepend(tag);
    }
  }));
  if (root.querySelector('[data-claim]')) tasks.push(import('./claims.js').then(m => m.hydrateClaims(root)));
  if (root.querySelector('[data-how]')) tasks.push(import('./how.js').then(m => m.hydrateHow(root)));
  const results = await Promise.allSettled(tasks);
  for (const r of results) if (r.status === 'rejected') console.warn('Demos kit block failed to load', r.reason);
}

if (!globalThis.__demosTourManual) hydrate();
