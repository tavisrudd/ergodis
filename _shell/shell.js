// Workspace navigation: a left rail on wide screens, a top bar with a drawer
// on narrow ones. It renders in a shadow root so page styles and the rail's
// styles cannot affect each other; colours come from the shared tokens, which
// inherit into the shadow tree.
const SECTION_ORDER = ['campaigns', 'demos', 'docs', 'examples', 'library'];

const STYLE = `
:host { all: initial; font: 14px/1.45 var(--eg-font); color: var(--eg-text); }
* { box-sizing: border-box; }
a { color: inherit; text-decoration: none; }
button { font: inherit; color: inherit; }
:focus-visible { outline: 2px solid var(--eg-accent); outline-offset: 2px; border-radius: 4px; }
.rail { position: fixed; inset: 0 auto 0 0; width: var(--eg-rail, 236px); z-index: 2147483000; display: flex; flex-direction: column;
  background: var(--eg-bg); border-right: 1px solid var(--eg-border); overflow-y: auto; overscroll-behavior: contain; }
.brand { display: flex; align-items: center; height: 52px; padding: 0 22px; flex: none; font: 650 17px/1 var(--eg-font); letter-spacing: -.02em; }
.rail .brand { border-bottom: 1px solid var(--eg-border); }
.brand svg { flex: none; }
.rail nav { padding: 8px 12px 16px; display: grid; gap: 0; }
.rail nav > section { padding: 16px 0 14px; }
.rail nav > section + section { border-top: 1px solid var(--eg-border); }
h2 { font: 650 11px/1 var(--eg-font); letter-spacing: .09em; text-transform: uppercase; color: var(--eg-text); margin: 0 10px 9px; }
h2 a:hover { color: var(--eg-accent); }
h2 a[aria-current="page"] { color: var(--eg-accent); }
li.group { padding: 8px 0 2px; }
li.group:first-child { padding-top: 0; }
.group-label { display: block; padding: 0 10px 4px; font-size: 11.5px; font-weight: 500; color: var(--eg-muted); text-decoration: none; }
a.group-label:hover { color: var(--eg-accent); }
ul.grouped { margin: 0 0 0 10px; padding-left: 4px; border-left: 1px solid var(--eg-border); }
ul.grouped li a { padding: 4px 10px; font-size: 13px; }
ul.grouped li a[aria-current="page"]::before { left: -5px; }
ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 1px; }
li a { position: relative; display: flex; align-items: center; gap: 9px; padding: 6px 10px; border-radius: 6px; color: var(--eg-text-2); font-size: 13.5px; }
li a:hover { background: var(--eg-surface-2); color: var(--eg-text); }
li a[aria-current="page"] { color: var(--eg-text); font-weight: 600; }
li a[aria-current="page"]::before { content: ""; position: absolute; left: -12px; top: 7px; bottom: 7px; width: 2px; border-radius: 1px; background: var(--eg-accent); }
.foot { margin-top: auto; padding: 14px 22px 18px; border-top: 1px solid var(--eg-border); display: grid; gap: 12px; }
.warn { display: flex; gap: 8px; align-items: flex-start; color: var(--eg-warn); font-size: 12.5px; background: none; border: 0; padding: 0; text-align: left; cursor: pointer; }
.warnings { display: grid; gap: 8px; font-size: 12px; color: var(--eg-text-2); margin: 0; padding: 0; list-style: none; }
.warnings[hidden] { display: none; }
.top { position: fixed; top: 0; left: var(--eg-rail, 236px); right: 0; height: 52px; z-index: 2147483000; display: flex; align-items: center; gap: 12px;
  padding: 0 14px 0 28px; background: color-mix(in srgb, var(--eg-bg) 92%, transparent); backdrop-filter: blur(8px); border-bottom: 1px solid var(--eg-border); }
.crumbs { display: flex; align-items: center; gap: 8px; min-width: 0; font-size: 13px; color: var(--eg-muted); white-space: nowrap; overflow: hidden; }
.crumbs a:hover { color: var(--eg-text); }
.crumbs .here { color: var(--eg-text); font-weight: 550; overflow: hidden; text-overflow: ellipsis; }
.crumbs .mono { font: 12.5px var(--eg-mono); }
.crumbs .sep { color: var(--eg-border-2); }
.top .brand, .top .menu { display: none; }
.prefs { margin-left: auto; display: flex; align-items: center; gap: 10px; flex: none; }
.seg { display: inline-flex; border: 1px solid var(--eg-border-2); border-radius: 7px; padding: 2px; gap: 2px; }
.seg button { border: 0; background: none; padding: 3px 8px; border-radius: 5px; cursor: pointer; color: var(--eg-text-2); font-size: 12px; }
.seg button[aria-checked="true"] { background: var(--eg-text); color: var(--eg-bg); }
.accents { display: inline-flex; gap: 7px; }
.accents button { width: 16px; height: 16px; border-radius: 50%; border: 2px solid var(--eg-bg); box-shadow: 0 0 0 1px var(--eg-border-2); cursor: pointer; padding: 0; }
.accents button[aria-checked="true"] { box-shadow: 0 0 0 2px var(--eg-text); }
.accents[hidden] { display: none; }
.scrim { display: none; }
@media (max-width: 999px) {
  .top { left: 0; padding: 0 10px 0 6px; }
  .top .brand { display: flex; height: auto; padding: 0 10px; font-size: 16px; }
  .top .menu { display: block; border: 1px solid var(--eg-border-2); background: none; border-radius: 7px; padding: 6px 12px; cursor: pointer; font-size: 13px; }
  .crumbs { display: none; }
  .prefs .accents { display: none; }
  .rail { transform: translateX(-100%); transition: transform .2s ease; top: 52px; }
  .rail .brand { display: none; }
  .rail.open { transform: none; box-shadow: 0 0 40px rgba(0,0,0,.25); }
  .scrim.open { display: block; position: fixed; inset: 52px 0 0 0; z-index: 2147482999; background: rgba(0,0,0,.28); }
}
@media (prefers-reduced-motion: reduce) { .rail { transition: none; } }
`;

function el(tag, attributes = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(attributes)) if (value !== undefined && value !== null) node.setAttribute(key, value);
  for (const child of children.flat()) if (child !== null && child !== undefined) node.append(child);
  return node;
}

const BASE_PATH = "/ergodis";
const stripBase = p => (BASE_PATH && p.startsWith(BASE_PATH) ? (p.slice(BASE_PATH.length) || '/') : p);
const withBase = p => (BASE_PATH && p.startsWith('/') && !p.startsWith(BASE_PATH + '/') && p !== BASE_PATH ? BASE_PATH + p : p);
const here = () => stripBase(location.pathname).replace(/^\/_assets\/[0-9a-f]+/, '').replace(/\/index\.html$/, '').replace(/\/+$/, '') || '/';
const routePattern = route => new RegExp('^' + route.replace(/[.*+?^$()|[\]\\]/g, '\\$&').replace(/\\?\{[a-z_]+\\?\}/gi, '[^/]+') + '$');
function isCurrent(route) {
  const path = here();
  if (route === '/') return path === '/';
  return path === route || path === route.replace(/\.html$/, '') || (route.endsWith('/') && path === route);
}

function storage(key, value) {
  try {
    if (value === undefined) return localStorage.getItem(key);
    if (value === null) localStorage.removeItem(key); else localStorage.setItem(key, value);
  } catch { /* storage unavailable: the choice lasts for this page only */ }
  return null;
}

function themeControls() {
  const root = document.documentElement;
  const mode = () => root.dataset.egTheme ?? 'auto';
  const theme = el('div', {class: 'seg', role: 'radiogroup', 'aria-label': 'Theme'});
  const accents = el('div', {class: 'accents', role: 'radiogroup', 'aria-label': 'Accent'});
  const sync = () => {
    for (const b of theme.children) b.setAttribute('aria-checked', String(b.dataset.value === mode()));
    for (const b of accents.children) b.setAttribute('aria-checked', String(b.dataset.value === (root.dataset.egAccent ?? 'prussian')));
  };
  for (const [value, label] of [['auto', 'Auto'], ['paper', 'Light'], ['instrument', 'Dark']]) {
    const b = el('button', {type: 'button', role: 'radio', 'data-value': value, title: value === 'auto' ? 'Follow the system setting' : `${label} theme`}, label);
    b.addEventListener('click', () => {
      if (value === 'auto') { delete root.dataset.egTheme; storage('ergodis.theme', null); } else { root.dataset.egTheme = value; storage('ergodis.theme', value); }
      sync();
    });
    theme.append(b);
  }
  for (const [value, label, colour] of [['prussian', 'Prussian blue', '#1d4d87'], ['umber', 'Umber', '#955816'], ['plum', 'Plum', '#7e3261']]) {
    const b = el('button', {type: 'button', role: 'radio', 'data-value': value, 'aria-label': `${label} accent`, title: `${label} accent`, style: `background:${colour}`});
    b.addEventListener('click', () => {
      if (value === 'prussian') { delete root.dataset.egAccent; storage('ergodis.accent', null); } else { root.dataset.egAccent = value; storage('ergodis.accent', value); }
      sync();
    });
    accents.append(b);
  }
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', sync);
  sync();
  return el('div', {class: 'prefs', role: 'group', 'aria-label': 'Appearance'}, accents, theme);
}

/** The run a page belongs to: /runs/RUN or a run view, matched on the exact
    {run} segment. */
function runOf(nav, runs, path) {
  const ids = [path.match(/^\/runs\/([^/]+)$/)?.[1]];
  for (const view of nav.run_views) {
    const names = [...view.route.matchAll(/\{([a-z_]+)\}/gi)].map(m => m[1]);
    const pattern = new RegExp('^' + view.route.replace(/[.*+?^$()|[\]\\]/g, '\\$&').replace(/\\?\{[a-z_]+\\?\}/gi, '([^/]+)') + '$');
    const match = path.match(pattern);
    if (match) ids.push(match[names.indexOf('run') + 1]);
  }
  return runs.find(r => ids.some(id => id && decodeURIComponent(id) === r.id));
}

/** A run opens on its first view (the report, when a site provides one);
    the status and ledger page is the fallback. */
function runHref(nav, run) {
  const view = nav.run_views[0];
  return view ? view.route.replace('{run}', encodeURIComponent(run.id)) : `/ergodis/runs/${encodeURIComponent(run.id)}`;
}

/** Where the page sits: section and page, or run and view. */
function crumbs(nav, run) {
  const path = here(), parts = [];
  if (path === '/') parts.push(el('span', {class: 'here'}, 'Home'));
  else if (run) {
    parts.push(el('a', {href: '/ergodis/sections/campaigns'}, 'Campaigns'), el('span', {class: 'sep'}, '/'), el('a', {href: '/ergodis/runs/'}, 'Native runs'), el('span', {class: 'sep'}, '/'));
    const view = nav.run_views.find(v => routePattern(v.route).test(path));
    if (view) parts.push(el('a', {href: runHref(nav, run), class: 'mono'}, run.id), el('span', {class: 'sep'}, '/'), el('span', {class: 'here'}, view.title));
    else parts.push(el('a', {href: runHref(nav, run), class: 'mono'}, run.id), el('span', {class: 'sep'}, '/'), el('span', {class: 'here'}, 'Status and ledger'));
  } else {
    for (const section of nav.sections) {
      const page = section.pages.find(p => isCurrent(p.route));
      if (page) { parts.push(el('a', {href: withBase(`/ergodis/sections/${section.id}`)}, section.title), el('span', {class: 'sep'}, '/'), el('span', {class: 'here'}, page.title)); break; }
    }
    const sectionId = path.match(/^\/sections\/([a-z]+)$/)?.[1];
    const section = nav.sections.find(s => s.id === sectionId);
    if (section) parts.push(el('span', {class: 'here'}, section.title));
    if (!parts.length) parts.push(el('span', {class: 'here'}, document.title.replace(/\s*·\s*Ergodis$/, '')));
  }
  return el('nav', {class: 'crumbs', 'aria-label': 'Breadcrumb'}, parts);
}

function render(host, nav, runs) {
  const root = host.shadowRoot ?? host.attachShadow({mode: 'open'});
  root.replaceChildren(el('style', {}, STYLE));
  const path = here();
  const onRun = runOf(nav, runs, path);
  const sections = [...nav.sections].sort((a, b) => SECTION_ORDER.indexOf(a.id) - SECTION_ORDER.indexOf(b.id));
  const list = el('nav', {'aria-label': 'Workspace'});
  for (const section of sections) {
    // Run pages belong to Native runs; runs themselves are listed on that page.
    // Pages under a group nest in their own list beneath the group label.
    const items = [];
    let groupList = null, group;
    for (const page of section.pages) {
      const link = el('li', {}, el('a', {href: withBase(page.route), title: page.summary,
        'aria-current': isCurrent(page.route) || (page.route === '/ergodis/runs/' && onRun) ? 'page' : undefined}, page.title));
      if (!page.group) { items.push(link); groupList = null; group = undefined; continue; }
      if (page.group !== group) {
        groupList = el('ul', {class: 'grouped'});
        // A group label links to its heading on the section page.
        const slug = page.group.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
        items.push(el('li', {class: 'group'}, el('a', {class: 'group-label', href: withBase(`/ergodis/sections/${section.id}#${slug}`)}, page.group), groupList));
        group = page.group;
      }
      groupList.append(link);
    }
    list.append(el('section', {}, el('h2', {}, el('a', {href: withBase(`/ergodis/sections/${section.id}`), 'aria-current': path === `/ergodis/sections/${section.id}` ? 'page' : undefined}, section.title)), el('ul', {}, items)));
  }
  const foot = el('div', {class: 'foot'});
  if (nav.warnings.length) {
    const details = el('ul', {class: 'warnings', hidden: ''}, nav.warnings.map(w => el('li', {}, w.replaceAll('`', ''))));
    const toggle = el('button', {class: 'warn', type: 'button', 'aria-expanded': 'false'}, '⚠', ` ${nav.warnings.length} setup ${nav.warnings.length === 1 ? 'issue' : 'issues'}`);
    toggle.addEventListener('click', () => { details.hidden = !details.hidden; toggle.setAttribute('aria-expanded', String(!details.hidden)); });
    foot.append(toggle, details);
  }
  const rail = el('aside', {class: 'rail', id: 'rail', 'aria-label': 'Workspace navigation'}, el('a', {class: 'brand', href: withBase('/')}, 'ergodis'), list, foot.childElementCount ? foot : null);
  const scrim = el('div', {class: 'scrim'});
  const menu = el('button', {class: 'menu', type: 'button', 'aria-expanded': 'false', 'aria-controls': 'rail'}, 'Menu');
  const setOpen = open => { rail.classList.toggle('open', open); scrim.classList.toggle('open', open); menu.setAttribute('aria-expanded', String(open)); };
  menu.addEventListener('click', () => setOpen(!rail.classList.contains('open')));
  scrim.addEventListener('click', () => setOpen(false));
  document.addEventListener('keydown', event => { if (event.key === 'Escape') setOpen(false); });
  root.append(el('header', {class: 'top'}, menu, el('a', {class: 'brand', href: withBase('/')}, 'ergodis'), crumbs(nav, onRun), themeControls()), scrim, rail);
}

const CACHE_KEY = 'ergodis.shell';
function cached() {
  try { return JSON.parse(sessionStorage.getItem(CACHE_KEY)); } catch { return null; }
}

/** Draw the shell at once from the last navigation this tab saw, then
    refresh it from the server; the rail never starts empty. */
async function mount() {
  if (window.top !== window || document.querySelector('ergodis-shell')) return;
  const host = document.createElement('ergodis-shell');
  const previous = cached();
  if (previous) { render(host, previous.nav, previous.runs); document.body.prepend(host); }
  let nav, runs = [];
  try {
    const [navResponse, runsResponse] = await Promise.all([fetch('/ergodis/api/nav', {cache: 'no-store'}), fetch('/ergodis/api/runs', {cache: 'no-store'})]);
    if (!navResponse.ok) throw Error('navigation unavailable');
    nav = await navResponse.json();
    if (runsResponse.ok) runs = (await runsResponse.json()).runs;
  } catch {
    if (!previous) document.documentElement.classList.remove('eg-shell');
    return;
  }
  const fresh = JSON.stringify({nav: {...nav, revision: undefined}, runs: runs.map(r => [r.id, r.live, r.problem])});
  const stale = !previous || JSON.stringify({nav: {...previous.nav, revision: undefined}, runs: previous.runs.map(r => [r.id, r.live, r.problem])}) !== fresh;
  try { sessionStorage.setItem(CACHE_KEY, JSON.stringify({nav, runs})); } catch { /* the next page fetches again */ }
  if (stale) render(host, nav, runs);
  if (!host.isConnected) document.body.prepend(host);
  window.ergodisShell = {nav, runs};
}

if (document.body) mount();
else document.addEventListener('DOMContentLoaded', mount, {once: true});
