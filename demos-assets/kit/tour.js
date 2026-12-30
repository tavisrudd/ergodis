// Demos tour: the track list, chapter navigation and hydration of the
// shared blocks every Demos page uses.
//
// A page ends with `<footer data-tour-next></footer>`, filled with the link to
// the next chapter by matching location.pathname in the tour's tracks. Blocks
// marked `[data-claim]` and `details[data-how]` are hydrated by claims.js and
// how.js when present.
//
// The tracks come from the workspace navigation: every page in the Demos
// section, in navigation order, with consecutive pages of one group forming a
// track. The server merges the core's pages with any site's pages there, so
// chapters added by a site extension join the same tour. Without a server,
// TRACKS below is the tour; keep it in step with the Demos pages in site.json.

export const TRACKS = [
  {id: 'demos', title: 'Demos', chapters: [
    {route: '/demos', title: 'Demos', idea: 'What to expect, where to start and every demo by kind of problem.'},
  ]},
  {id: 'storage', title: 'Storage repair', chapters: [
    {route: '/demos/repair', title: 'Rebuild a lost block', idea: 'Find the fewest fragments to read when a disk fails.'},
    {route: '/demos/shortcut', title: 'Check a shortcut', idea: 'See which of three shortcuts lose a valid repair.'},
    {route: '/demos/budgets', title: 'Every budget at once', idea: 'See how much work fits in each budget of two resources.'},
    {route: '/demos/reuse', title: 'Prepare once, recover anywhere', idea: 'Count the failures it takes to repay preparing every repair in advance.'},
    {route: '/storage-placement', title: 'Where to place the shards', idea: 'Compare 32 ways to spread eight shards over racks, each checked against 136 failures.'},
  ]},
  {id: 'proof', title: 'Datalog over graphs', chapters: [
    {route: '/demos/affected', title: 'Who is affected', idea: 'Mark a package as vulnerable and find every package that depends on it.'},
    {route: '/demos/access', title: 'Who can get in', idea: 'List who can reach each system in a company with nested groups.'},
    {route: '/core/access.html', title: 'Harden a company\'s access', idea: 'Search every plan of up to three changes for the smallest one that slows an attacker down enough.'},
    {route: '/demos/real-dependencies', title: 'On real dependency data', idea: 'Trace a published security advisory through npm projects and the Debian archive.'},
    {route: '/sbom-workbench', title: 'Plan npm upgrades', idea: 'Choose projects and starting versions, then find the upgrades that remove the most exposure within a budget.'},
    {route: '/demos/recency', title: 'Spot risky dependencies early', idea: 'Combine deprecated, stale, dormant and fresh releases into a policy, and find what it flags.'},
    {route: '/demos/pyret-wasm', title: 'Ergodis from Pyret', idea: 'Find which parts of a program a value can reach, from the Pyret language.'},
    {route: '/demos/liquid', title: 'Liquid refinement types', idea: 'Find out whether a program keeps the promises written in its types.'},
  ]},
  {id: 'evolve', title: 'Discovered shortcuts', chapters: [
    {route: '/demos/evolve', title: 'Evolve in action', idea: 'Races in which Ergodis finds shortcuts while it solves.'},
    {route: '/demos/evolve-smt', title: 'Evolve on SMT problems', idea: 'Races on logic and arithmetic problems, with and without discovered shortcuts.'},
    {route: '/evolve', title: 'More Evolve races', idea: 'Scheduling, repair, quantum code and matrix problems, each raced with and without discovered shortcuts.'},
    {route: '/live-fit', title: 'Find a shortcut during a solve', idea: 'One capacity problem solved twice at once, with and without looking for shortcuts.'},
  ]},
  {id: 'quantum', title: 'Quantum error correction', chapters: [
    {route: '/demos/decoding', title: 'What happened?', idea: 'Work out the likeliest fault behind the alarms of a quantum code.'},
    {route: '/demos/code-distance', title: 'How strong is the code?', idea: 'Find the fewest errors that change a quantum code’s data unnoticed.'},
    {route: '/demos/circuit-distance', title: 'How strong is the circuit?', idea: 'Ask whether five faults can fool the circuit that runs a quantum code.'},
    {route: '/demos/quantum-verification', title: 'Does the code do its job?', idea: 'Decide whether a quantum code notices or repairs every error up to a given size.'},
  ]},
  {id: 'further', title: 'Going further', chapters: [
    {route: '/demos/how-it-works', title: 'How it is solved', idea: 'Follow four kinds of problem from the question to the code that runs.'},
    {route: '/demos/tailoring', title: 'What a tailored search can still answer', idea: 'Make one search faster in three steps and see which questions it can no longer answer.'},
    {route: '/demos/performance', title: 'Performance engineering', idea: 'For software engineers: how Ergodis keeps its search loops fast, with a measurement for each rule.'},
    {route: '/demos/benchmarks', title: 'Benchmarks', idea: 'Ergodis and other solvers timed on the same problems, wins and losses.'},
    {route: '/applications', title: 'Try your own workload', idea: 'Open a file or pick a ready-made workload, change its limits and ask a question about it.'},
    {route: '/demos/play', title: 'Player vs SRE bot', idea: 'Break the storage faster than a bot can repair it.'},
  ]},
];

const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);
const BASE_PATH = "/ergodis";
const stripBase = p => (BASE_PATH && p.startsWith(BASE_PATH) ? (p.slice(BASE_PATH.length) || '/') : p);
const here = () => {
  let p = stripBase(location.pathname).replace(/\/index\.html$/, '').replace(/\/+$/, '') || '/';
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

/** The chapter after `path` in tour order, crossing into the next track. Pages
 * outside /demos end without a next-chapter link, so the tour passes them by. */
export function nextChapter(path = here(), tracks = current) {
  const all = tracks.flatMap(track => track.chapters.map(chapter => ({track, chapter})))
    .filter(({chapter}) => /^\/demos(\/|$)/.test(chapter.route));
  const at = all.findIndex(entry => entry.chapter.route === path);
  return at >= 0 ? all[at + 1] ?? null : null;
}

function renderNext(el, path) {
  const next = nextChapter(path);
  el.classList.add('tour-next');
  if (!next) { el.innerHTML = `<a href="/ergodis/demos"><span class="tour-next-label">Back to</span><strong>All demos <span aria-hidden="true">→</span></strong></a>`; return; }
  const label = locate(path)?.track === next.track ? 'Next chapter' : `Next: ${escape(next.track.title)}`;
  el.innerHTML = `<a href="/ergodis${escape(next.chapter.route)}"><span class="tour-next-label">${label}</span><strong>${escape(next.chapter.title)} <span aria-hidden="true">→</span></strong><em>${escape(next.chapter.idea)}</em></a>`;
}

/** Fill the next-chapter link and hydrate shared blocks under `root`. */
export async function hydrate(root = document) {
  await tourTracks;
  const path = here();
  for (const el of root.querySelectorAll('[data-tour-next]')) renderNext(el, path);
  const tasks = [];
  if (root.querySelector('code[class*="language-"]')) tasks.push(import('/ergodis/core/highlight.js').then(({highlightAll}) => {
    highlightAll(root);
    for (const pre of root.querySelectorAll('pre.rules:not(:has(.code-lang))')) {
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
