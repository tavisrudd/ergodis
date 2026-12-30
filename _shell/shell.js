// Workspace navigation: a masthead that scrolls away with the page, a row with
// the page's breadcrumbs, and a sidebar listing every section and page. On
// narrow windows the same list opens as a panel from the left. It renders in a
// shadow root so page styles and the shell's styles cannot affect each other;
// colours, type and the space it fills come from the shared tokens, which
// inherit into the shadow tree.
const SECTION_ORDER = ['campaigns', 'demos', 'docs', 'examples', 'library'];
// A static export under a base path prefixes quoted paths but not routes from
// the navigation, so comparisons with routes use patterns.
const BENCHMARKS = /^\/demos\/benchmarks$/;
const SECTION_INDEX = /^\/sections\/([^/]+)$/;
const SOURCE = 'https://github.com/tavisrudd/ergodis';

const STYLE = `
/* The host spans the page, so the sidebar can stay in view all the way down;
   only what it draws takes the pointer. */
:host { all: initial; position: absolute; inset: 0; pointer-events: none; z-index: 2147483000; color: var(--eg-text); font: 400 14px/1.45 var(--eg-mono); }
* { box-sizing: border-box; }
.top, .skip, .tree, .scrim { pointer-events: auto; }
/* The masthead and the breadcrumb row stay in view, smaller once the page has
   scrolled. In a small window the masthead scrolls away instead. The page
   fades out below them, and its own layout never depends on their height. */
.top { position: sticky; top: 0; z-index: 2; background: var(--eg-bg); }
@media (max-width: 999px), (max-height: 520px) { .top { top: calc(-1 * var(--eg-top)); } }
@media (min-width: 1000px) and (min-height: 521px) {
  :host([scrolled]) :is(header, .bar) { height: var(--eg-top-small); }
  :host([scrolled]) .place { height: var(--eg-crumbs-small); font-size: 13px; }
  :host([scrolled]) .bar { font-size: 13px; }
  :host([scrolled]) .brand { font-size: 1.125rem; padding-bottom: .08em; }
}
.top::after { content: ""; position: absolute; inset: 100% 0 auto; height: 12px; background: linear-gradient(var(--eg-bg), transparent); pointer-events: none; }
header { box-sizing: border-box; height: var(--eg-top); border-bottom: 1px solid var(--eg-border); }
a { color: inherit; text-decoration: none; }
a:hover, a[aria-current] { text-decoration: underline; text-underline-offset: .24em; }
a[aria-current] { color: var(--eg-accent); }
button { font: inherit; color: var(--eg-accent); background: none; border: 0; padding: 0; cursor: pointer; white-space: nowrap; }
:focus-visible { outline: 2px solid var(--eg-accent); outline-offset: 4px; }
.frame { width: var(--eg-frame); margin: 0 auto; }
/* Equal outer columns keep the links centred whatever the wordmark's width. */
.bar { display: grid; grid-template-columns: 1fr auto auto 1fr; align-items: baseline; align-content: center; column-gap: clamp(20px, 2.4vw, 32px); height: var(--eg-top); }
.brand { justify-self: start; font: 400 clamp(1.375rem, 1.9vw, 1.5rem)/1 var(--eg-font); letter-spacing: -.025em; padding: 0 .22em .16em; border-bottom: 1.5px solid var(--eg-bad); }
.brand:hover { text-decoration: none; box-shadow: inset 0 -1px var(--eg-bad); }
.sections { display: flex; flex-wrap: wrap; gap: 4px clamp(12px, 2.4vw, 32px); }
.sections a, .source { white-space: nowrap; }
.theme { justify-self: end; }
.theme:hover, .toggle:hover { text-decoration: underline; text-underline-offset: .24em; }
.skip { position: absolute; top: 8px; left: 8px; z-index: 3; padding: .5em .8em; background: var(--eg-accent); color: var(--eg-accent-ink); }
.skip:not(:focus) { clip-path: inset(50%); }
.place { display: grid; grid-template-columns: auto minmax(0, 1fr); column-gap: 28px; align-items: center; height: var(--eg-crumbs); color: var(--eg-muted); }
.crumbs a:hover { color: var(--eg-accent); }
.crumbs .here { color: var(--eg-text); }
.crumbs i { font-style: normal; margin: 0 .55em; }
.toggle { justify-self: start; }
.toggle::before { content: "▸ "; }
.toggle[aria-expanded="true"]::before { content: "▾ "; }

.side { position: absolute; top: calc(var(--eg-top) + var(--eg-crumbs)); bottom: 0; left: calc((100% - var(--eg-frame)) / 2); width: 216px; }
.tree { position: sticky; top: var(--eg-pinned); display: flex; flex-direction: column; max-height: calc(100vh - var(--eg-top) - var(--eg-crumbs)); overflow-y: auto; overscroll-behavior: contain; scrollbar-width: none; padding: 14px 0 16px; }
/* An open section scrolls within the space the section headings leave, so
   every heading stays in view; when several are open in a short window, the
   whole list scrolls. No scrollbar shows: a faded edge says that a section's
   list goes on. */
.section { display: flex; flex-direction: column; flex: 0 1 auto; min-height: 30px; }
.section:has(> .open) { min-height: min(9rem, 30vh); }
.tree > *, .section > .fold { flex-shrink: 0; }
.tree > .section { flex-shrink: 1; }
/* A few links need neither the least height nor a scroller of their own. */
.tree > .section.few { flex-shrink: 0; min-height: 0; }
.scroll { --above: 0px; --below: 0px; padding-right: 8px; overscroll-behavior: contain; scrollbar-width: none;
  mask-image: linear-gradient(transparent, #000 var(--above), #000 calc(100% - var(--below)), transparent); }
.open > .scroll { overflow-y: auto; }
.close { display: none; }
.fold { display: flex; align-items: baseline; justify-content: space-between; }
.section > .fold { padding-right: 8px; }
.fold a:hover { color: var(--eg-accent); }
.fold button { flex: none; width: 24px; height: 24px; color: var(--eg-muted); font-size: 11px; text-align: center; }
.fold button:hover { color: var(--eg-accent); }
.fold button::before { content: "▸"; }
.fold button[aria-expanded="true"]::before { content: "▾"; }
h2 { margin: 0; font: inherit; padding-block: 4px; }
h3 { margin: 0; font: 600 15px/1.3 var(--eg-font); letter-spacing: 0; color: var(--eg-text); }
.section + .section { margin-top: 2px; }
.group { padding-top: 6px; }
.body { display: grid; grid-template-rows: 0fr; visibility: hidden; }
/* Inherited, not visible: an open group stays hidden inside a closed section or panel. */
.body.open { grid-template-rows: minmax(0, 1fr); visibility: inherit; }
.section > .body { min-height: 0; }
.body > div { min-height: 0; overflow: hidden; }
ul:last-child { margin-bottom: 4px; }
ul { list-style: none; margin: 0; padding: 0; }
/* The indent holds the bar that marks the current page. */
li a { display: block; padding: 3px 0 3px 12px; color: var(--eg-muted); font: 400 15px/1.3 var(--eg-font); }
li a:hover { color: var(--eg-text); }
li a[aria-current] { color: var(--eg-accent); text-decoration: none; box-shadow: inset 2px 0 var(--eg-accent); }
.warnings { padding: 0 0 14px; color: var(--eg-warn); font: 400 15px/1.4 var(--eg-font); }
.warnings li + li { margin-top: 6px; }
@media (min-width: 1180px) {
  :host(:not([collapsed])) .place { grid-template-columns: calc(var(--eg-side) - 28px) minmax(0, 1fr); }
  :host([collapsed]) .side { display: none; }
}
@media (max-width: 1179px) {
  .side { position: fixed; inset: 0; width: auto; visibility: hidden; pointer-events: none; }
  .tree { position: absolute; inset: 0 auto 0 0; width: min(340px, 86vw); max-height: none; padding: 20px 14px 20px 22px; background: var(--eg-bg); border-right: 1px solid var(--eg-muted); transform: translateX(-100%); }
  .scrim { position: absolute; inset: 0; background: color-mix(in srgb, var(--eg-bg) 70%, transparent); }
  .close { display: block; align-self: flex-start; margin-bottom: 14px; }
  .close::before { content: "▾ "; }
  :host([drawer]) .side { visibility: visible; z-index: 3; }
  :host([drawer]) .tree { transform: none; }
  li a { font-size: 16px; padding-block: 4px; color: var(--eg-text); }
}
@media (prefers-reduced-motion: no-preference) {
  header, .bar, .place { transition: height .14s ease; }
  .brand { transition: font-size .14s ease; }
  .body { transition: grid-template-rows .14s ease, visibility .14s; }
  :host([moved]) .side { animation: appear .14s ease; }
  @keyframes appear { from { opacity: 0; transform: translateX(-10px); } }
  @media (max-width: 1179px) { :host([moved]) .side { animation: none; } :host([drawer]) .tree { transition: transform .14s ease; } }
}
@media (max-width: 999px) {
  .bar { display: flex; flex-wrap: wrap; gap: 13px 22px; }
  .brand { margin-right: auto; }
  .sections { order: 1; width: 100%; column-gap: clamp(12px, 3.4vw, 26px); }
}
@media (max-width: 699px) {
  /* The trail wraps around the button and keeps every step. */
  .place { display: block; padding-top: 11px; font-size: 13px; line-height: 1.5; }
  .toggle { float: right; margin-left: 16px; font-size: 14px; line-height: 1.35; }
}
/* The folded list, dropped under its button while the pointer is there. */
.find { display: none; width: 100%; margin: 0 0 8px; padding: 7px 9px; border: 1px solid var(--eg-muted); border-radius: 0; background: none; color: var(--eg-text); font: inherit; }
.find::placeholder { color: var(--eg-muted); opacity: 1; }
:host([peek]) .side { display: block; position: fixed; z-index: 3; inset: auto; top: calc(var(--drop) - 8px); left: calc((100% - var(--eg-frame)) / 2); width: min(380px, 92vw); visibility: visible; pointer-events: auto; animation: none; }
:host([peek]) .tree { position: static; width: auto; max-height: calc(100vh - var(--eg-top) - var(--eg-crumbs) - 8px); padding: 14px 14px 12px; background: var(--eg-bg); border: 1px solid var(--eg-border-2); box-shadow: 0 12px 32px color-mix(in srgb, #000 16%, transparent); transform: none; transition: none; }
:host([peek]) :is(.scrim, .close) { display: none; }
:host([peek]) .find { display: block; }
:host([peek]) li a, .menu li a { padding-block: 6px; color: var(--eg-text); }
:host([peek]) li a:is(:hover, :focus-visible, [aria-current]), .menu li a:is(:hover, :focus-visible, [aria-current]) { background: var(--eg-surface); color: var(--eg-accent); text-decoration: none; }
:host([peek]) li a[aria-current], .menu li a[aria-current] { box-shadow: inset 2px 0 var(--eg-bad); }
/* What lies under a breadcrumb, dropped below it in the same way. */
.branch { position: relative; display: inline-block; }
.menu { position: absolute; z-index: 1; top: calc(100% + 6px); left: -14px; box-sizing: border-box; width: min(320px, 92vw); max-height: calc(100vh - var(--eg-top) - var(--eg-crumbs) - 8px); overflow-y: auto; overscroll-behavior: contain; scrollbar-width: none; padding: 12px 14px; background: var(--eg-bg); border: 1px solid var(--eg-border-2); box-shadow: 0 12px 32px color-mix(in srgb, #000 16%, transparent); }
.menu.wide { width: min(600px, 92vw); columns: 2; column-gap: 24px; }
.menu[hidden] { display: none; }
.menu section { break-inside: avoid; padding-bottom: 8px; }
.menu h3 { padding: 4px 0; }
.finding .body { grid-template-rows: minmax(0, 1fr); visibility: inherit; transition: none; }
.finding .fold button, .tree [hidden] { display: none; }
@media (max-width: 439px) { .sections { font-size: 13px; } }
@media (max-width: 379px) { .place { font-size: 12px; } }
@media (pointer: coarse) { li a { padding-block: 8px; } .fold button { width: 36px; height: 36px; } }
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
/** Whether the address is `route`, with or without its file name. */
function isCurrent(route) {
  const path = here();
  if (route === '/') return path === '/';
  return path === route || path === route.replace(/(\/index)?\.html$|\/$/, '');
}

function storage(key, value) {
  try {
    if (value === undefined) return localStorage.getItem(key);
    if (value === null) localStorage.removeItem(key); else localStorage.setItem(key, value);
  } catch { /* storage unavailable: the choice lasts for this page only */ }
  return null;
}

/** One word naming the theme a click selects. Choosing the system's own theme
    clears the saved choice, so the page follows the system again. */
function themeControl() {
  const root = document.documentElement;
  const system = matchMedia('(prefers-color-scheme: dark)');
  const shown = () => root.dataset.egTheme ?? (system.matches ? 'instrument' : 'paper');
  const button = el('button', {class: 'theme', type: 'button'});
  const sync = () => {
    const [mark, name] = shown() === 'paper' ? ['◐', 'Dark'] : ['◑', 'Light'];
    button.replaceChildren(el('span', {'aria-hidden': 'true'}, mark), ` ${name}`);
    button.title = `Switch to the ${name.toLowerCase()} theme`;
  };
  button.addEventListener('click', () => {
    const next = shown() === 'paper' ? 'instrument' : 'paper';
    if (next === (system.matches ? 'instrument' : 'paper')) { delete root.dataset.egTheme; storage('ergodis.theme', null); }
    else { root.dataset.egTheme = next; storage('ergodis.theme', next); }
    sync();
  });
  system.addEventListener('change', sync);
  sync();
  return button;
}

/** Give the masthead the height its links need when they wrap, and keep it for
    the next page, which reserves it before this script runs. */
function fitLinks(links, signal) {
  const fit = () => {
    const extra = links.firstElementChild ? Math.max(0, links.offsetHeight - links.firstElementChild.offsetHeight) : 0;
    document.documentElement.style.setProperty('--eg-links', `${extra}px`);
    storage('ergodis.links', extra ? `${innerWidth} ${extra}` : null);
  };
  const resized = new ResizeObserver(fit);
  resized.observe(links);
  signal.addEventListener('abort', () => resized.disconnect());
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

/** A section's own page: the ungrouped page at /ID when a site has one,
    otherwise the generated list. */
const indexRoute = section => section.landing?.route ?? `/ergodis/sections/${section.id}`;
/** Take each section's own page out of its list; the section's heading leads there. */
const withLanding = section => {
  const landing = section.pages.find(page => !page.group && page.route === `/${section.id}`);
  return {...section, landing, pages: section.pages.filter(page => page !== landing)};
};

/** The anchor of a group's heading on its section page. */
const groupSlug = group => group.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');

/** The section holding the current page, and the page itself. Run pages
    belong to Native runs; the runs themselves are listed on that page. */
function locate(nav, sections, run) {
  for (const section of sections) {
    const page = section.pages.find(p => isCurrent(p.route) || (p.route === '/ergodis/runs/' && run));
    if (page) return {section, page};
  }
  // A page no section lists may still have a place in one.
  const page = (nav.trails ?? []).find(p => isCurrent(p.route)), section = page && sections.find(s => s.id === page.section);
  return section ? {section, page} : {};
}

/** A breadcrumb that shows what lies under it while a mouse is over either;
    the link itself still leads to its page. */
function branch(link, section, group, current, signal) {
  const groups = new Map();
  for (const page of section.pages) if (group === undefined || page.group === group) groups.set(page.group, [...groups.get(page.group) ?? [], page]);
  if (!groups.size) return link;
  const menu = el('div', {class: groups.size > 2 ? 'menu wide' : 'menu', hidden: ''}, [...groups].map(([name, pages]) => {
    const slug = groupSlug(name ?? '');
    return el('section', {}, name && group === undefined ? el('h3', {}, el('a', {href: withBase(`${indexRoute(section)}#${slug}`)}, name)) : null,
      el('ul', {}, pages.map(page => el('li', {}, el('a', {href: withBase(page.route), title: page.summary, 'aria-current': page.route === current.route ? 'page' : undefined}, page.title)))));
  }));
  const box = el('span', {class: 'branch'}, link, menu);
  let timer = 0;
  const later = (open, delay) => { clearTimeout(timer); timer = setTimeout(() => { menu.hidden = !open; }, delay); };
  box.addEventListener('pointerenter', event => { if (event.pointerType === 'mouse') later(true, 90); });
  box.addEventListener('pointerleave', () => later(false, 220));
  box.addEventListener('click', event => { if (event.target.closest('a')) menu.hidden = true; });
  document.addEventListener('keydown', event => { if (event.key === 'Escape') { clearTimeout(timer); menu.hidden = true; } }, {signal});
  signal.addEventListener('abort', () => clearTimeout(timer));
  return box;
}

/** Where the page sits: section, group and page, or run and view. */
function crumbs(nav, run, section, page, index, signal) {
  const path = here(), parts = [];
  const shown = text => el('span', {class: 'here', 'aria-current': 'page'}, text);
  if (run) {
    const view = nav.run_views.find(v => routePattern(v.route).test(path));
    // The section comes from the navigation, which may leave it out.
    if (section) parts.push(el('a', {href: withBase(indexRoute(section))}, section.title));
    parts.push(el('a', {href: '/ergodis/runs/'}, 'Native runs'),
      el('a', {href: runHref(nav, run)}, run.id), shown(view?.title ?? 'Status and ledger'));
  } else if (page) {
    parts.push(branch(el('a', {href: withBase(indexRoute(section))}, section.title), section, undefined, page, signal));
    if (page.group) {
      const slug = groupSlug(page.group);
      parts.push(branch(el('a', {href: withBase(`${indexRoute(section)}#${slug}`)}, page.group), section, page.group, page, signal));
    }
    parts.push(shown(page.title));
  } else if (path !== '/') parts.push(shown(index?.title ?? document.title.replace(/\s*·\s*Ergodis$|^Ergodis\s*·\s*/, '')));
  const separated = parts.flatMap((part, i) => i ? [el('i', {'aria-hidden': 'true'}, '/'), part] : [part]);
  return el('nav', {class: 'crumbs', 'aria-label': 'Breadcrumb'}, separated);
}

// What the reader folded or opened, and how far each section was scrolled, for
// this browsing session. Anything but a record of them counts as nothing saved.
const FOLDS = 'ergodis.nav.folds', SCROLL = 'ergodis.nav.scroll';
function session(key, value) {
  try {
    if (value !== undefined) sessionStorage.setItem(key, JSON.stringify(value));
    else {
      const saved = JSON.parse(sessionStorage.getItem(key));
      if (saved && typeof saved === 'object' && !Array.isArray(saved)) return saved;
    }
  } catch { /* unavailable or unreadable: the list starts at its defaults */ }
  return {};
}

/** Every section and page of the navigation. The section and group holding
    the current page are always open when it loads; each heading links to its index and folds its pages in place. */
function tree(nav, sections, home, current, index) {
  const folds = session(FOLDS);
  let count = 0;
  const fold = (heading, link, id, name, holds, open, content) => {
    const section = heading === 'h2';
    const body = el('div', {class: 'body', id: `fold-${count++}`}, el('div', section ? {class: 'scroll', 'data-section': id} : {}, content));
    const button = el('button', {type: 'button', 'aria-controls': body.id, 'aria-label': `${name} pages`});
    const set = state => { body.classList.toggle('open', state); button.setAttribute('aria-expanded', String(state)); };
    button.addEventListener('click', () => { folds[id] = !body.classList.contains('open'); set(folds[id]); session(FOLDS, folds); });
    set(holds || (folds[id] ?? open));
    return [el('div', {class: 'fold'}, el(heading, {}, link), button), body];
  };
  const blocks = sections.map(section => {
    const groups = new Map();
    for (const page of section.pages) {
      const link = el('li', {}, el('a', {href: withBase(page.route), title: page.summary, 'aria-current': page === current ? 'page' : undefined}, page.title));
      if (groups.has(page.group)) groups.get(page.group).push(link);
      else groups.set(page.group, [link]);
    }
    const lists = [...groups].map(([name, links]) => {
      if (!name) return el('ul', {class: 'group'}, links);
      const slug = groupSlug(name);
      return el('div', {class: 'group'}, fold('h3', el('a', {href: withBase(`${indexRoute(section)}#${slug}`)}, name), `${section.id}/${slug}`, name, section === home && name === current.group, true, el('ul', {}, links)));
    });
    const title = el('a', {href: withBase(indexRoute(section)), 'aria-current': section === index ? 'page' : undefined}, section.title);
    return el('section', {class: section.pages.length < 5 ? 'section few' : 'section'}, fold('h2', title, section.id, section.title, section === home || section === index, false, lists));
  });
  const warnings = nav.warnings.length ? el('ul', {class: 'warnings'}, nav.warnings.map(w => el('li', {}, w.replaceAll('`', '')))) : null;
  const close = el('button', {class: 'close', type: 'button'}, 'Contents');
  const find = el('input', {class: 'find', type: 'search', placeholder: 'Find a page', 'aria-label': 'Find a page', autocomplete: 'off'});
  return el('nav', {class: 'tree', id: 'contents', 'aria-label': 'All pages'}, close, find, warnings, blocks);
}

/** Fade the edges of an open section's list beyond which it goes on. */
function fade(scroller) {
  const above = scroller.scrollTop, below = scroller.scrollHeight - scroller.clientHeight - above;
  scroller.style.setProperty('--above', above > 1 ? '28px' : '0px');
  scroller.style.setProperty('--below', below > 1 ? '44px' : '0px');
}

/** Bring the current page into its section's view, starting from where the
    reader left the list, without scrolling the page. */
function settle(list) {
  const saved = session(SCROLL);
  for (const scroller of list.querySelectorAll('.scroll')) scroller.scrollTop = saved[scroller.dataset.section] ?? 0;
  const link = list.querySelector('li [aria-current]'), scroller = link?.closest('.scroll');
  if (scroller) {
    const box = scroller.getBoundingClientRect(), at = link.getBoundingClientRect();
    if (at.height && (at.top < box.top + 40 || at.bottom > box.bottom - 50)) scroller.scrollTop += at.top - box.top - box.height / 3;
    // The whole list scrolls too when its open sections do not fit.
    const outer = list.getBoundingClientRect(), now = link.getBoundingClientRect();
    if (now.bottom > outer.bottom || now.top < outer.top) list.scrollTop += now.top - outer.top - outer.height / 3;
  }
  for (const each of list.querySelectorAll('.scroll')) fade(each);
}

/** Leave only the pages whose title or summary holds every word of the query,
    with the headings above them. */
function filter(list, query) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  list.classList.toggle('finding', words.length > 0);
  for (const item of list.querySelectorAll('li')) {
    const link = item.querySelector('a');
    if (link) { const text = `${link.textContent} ${link.title}`.toLowerCase(); item.hidden = !words.every(word => text.includes(word)); }
  }
  for (const part of list.querySelectorAll('.group, .section')) part.hidden = words.length > 0 && !part.querySelector('li:not([hidden])');
}

/** While the list is folded, a mouse over the button drops it below; it goes
    when the mouse leaves both, on Escape, or once a page is chosen. */
function peeking(host, list, toggle, folded, signal) {
  const find = list.querySelector('.find');
  let timer = 0;
  const show = open => {
    clearTimeout(timer);
    if (host.hasAttribute('peek') === open) return;
    if (open) host.style.setProperty('--drop', `${toggle.closest('.place').getBoundingClientRect().bottom}px`);
    host.toggleAttribute('peek', open);
    if (open) settle(list); else { find.value = ''; filter(list, ''); }
  };
  const later = (open, delay) => { clearTimeout(timer); timer = setTimeout(() => show(open), delay); };
  toggle.addEventListener('pointerenter', event => { if (event.pointerType === 'mouse' && folded()) later(true, 90); });
  list.addEventListener('pointerenter', () => clearTimeout(timer));
  const leave = () => { if (list.contains(host.shadowRoot.activeElement)) return; later(false, 260); };
  for (const part of [toggle, list]) part.addEventListener('pointerleave', leave);
  toggle.addEventListener('click', () => show(false), true);
  find.addEventListener('input', () => filter(list, find.value));
  find.addEventListener('keydown', event => { if (event.key === 'Enter') list.querySelector('li:not([hidden]) a')?.click(); });
  document.addEventListener('keydown', event => { if (event.key === 'Escape' && host.hasAttribute('peek')) { show(false); toggle.focus(); } }, {signal});
  document.addEventListener('pointerdown', event => { if (!event.composedPath().includes(list)) show(false); }, {signal});
  list.addEventListener('click', event => { if (event.target.closest('a')) show(false); });
  signal.addEventListener('abort', () => clearTimeout(timer));
}

/** One button for both forms of the list: it collapses the sidebar on wide
    windows, and opens the panel on narrow ones. Escape, a click elsewhere, or
    focus leaving the panel closes the panel. */
function navigation(host, list, signal) {
  const root = document.documentElement, wide = matchMedia('(min-width: 1180px)');
  const side = el('div', {class: 'side'}, el('div', {class: 'scrim'}), list);
  const toggle = el('button', {class: 'toggle', type: 'button', 'aria-controls': 'contents'}, 'Contents');
  const drawn = () => wide.matches ? root.dataset.egNav !== 'hidden' : host.hasAttribute('drawer');
  const sync = () => { host.toggleAttribute('collapsed', root.dataset.egNav === 'hidden'); toggle.setAttribute('aria-expanded', String(drawn())); };
  const drawer = open => { host.toggleAttribute('drawer', open); sync(); };
  const dismiss = () => { drawer(false); toggle.focus(); };
  toggle.addEventListener('click', () => {
    host.setAttribute('moved', '');
    if (wide.matches) {
      if (drawn()) { root.dataset.egNav = 'hidden'; storage('ergodis.nav', 'hidden'); } else { delete root.dataset.egNav; storage('ergodis.nav', null); }
      sync();
    } else drawer(!drawn());
    if (!drawn()) return;
    settle(list);
    if (!wide.matches) list.querySelector('.close').focus();
  });
  list.querySelector('.close').addEventListener('click', dismiss);
  side.querySelector('.scrim').addEventListener('click', dismiss);
  const resized = new ResizeObserver(entries => { for (const {target} of entries) fade(target.closest('.scroll')); });
  signal.addEventListener('abort', () => resized.disconnect());
  for (const scroller of list.querySelectorAll('.scroll')) {
    scroller.addEventListener('scroll', () => { session(SCROLL, {...session(SCROLL), [scroller.dataset.section]: scroller.scrollTop}); fade(scroller); }, {passive: true});
    // Folding a group changes the content's height, not the scroller's.
    for (const part of [scroller, ...scroller.children]) resized.observe(part);
  }
  // A link to a heading on the page already shown does not load a new page.
  list.addEventListener('click', event => { if (event.target.closest('a')) drawer(false); });
  const opened = () => !wide.matches && host.hasAttribute('drawer');
  // A move between two elements of the shell never reaches the document, and a
  // move into the page never passes the shadow root, so both are watched.
  const left = event => { if (opened() && !event.composedPath().some(node => node === list || node === toggle)) drawer(false); };
  for (const scope of [host.shadowRoot, document]) scope.addEventListener('focusin', left, {signal});
  document.addEventListener('keydown', event => { if (event.key === 'Escape' && opened()) dismiss(); }, {signal});
  // Crossing the width at which the list changes form can hide the focused part.
  wide.addEventListener('change', () => {
    const focused = list.contains(host.shadowRoot.activeElement) ? host.shadowRoot.activeElement : null;
    drawer(false);
    if (focused) (drawn() && !focused.matches('.close') ? focused : toggle).focus();
  }, {signal});
  peeking(host, list, toggle, () => !drawn(), signal);
  sync();
  return {toggle, side};
}

/** Pages say that they are working in a line that ends in an ellipsis, such as
    "Loading the index…". Give each such line the spinner of shell.css for as
    long as it stands. Code, controls and drawings keep their text as it is. */
function watchProgress() {
  const busy = /[\p{L}\p{N})%]…$/u, skipped = 'pre, code, textarea, select, button, a, svg, script, style';
  const mark = element => {
    if (!element?.isConnected) return;
    const text = element.childElementCount || element.closest(skipped) ? '' : element.textContent.trimEnd();
    element.toggleAttribute('data-eg-busy', text.length < 160 && busy.test(text));
  };
  const all = root => { mark(root); for (const element of root.querySelectorAll('*')) mark(element); };
  new MutationObserver(changes => {
    for (const { type, target, addedNodes } of changes) {
      if (type === 'characterData') { mark(target.parentElement); continue; }
      mark(target);
      for (const node of addedNodes) if (node.nodeType === Node.ELEMENT_NODE) all(node);
    }
  }).observe(document.body, {subtree: true, childList: true, characterData: true});
  all(document.body);
}

let listeners = new AbortController();

function render(host, nav, runs) {
  // A second render replaces the first one's document listeners too.
  listeners.abort();
  listeners = new AbortController();
  const root = host.shadowRoot ?? host.attachShadow({mode: 'open'});
  const path = here();
  const run = runOf(nav, runs, path);
  const sections = nav.sections.map(withLanding).sort((a, b) => SECTION_ORDER.indexOf(a.id) - SECTION_ORDER.indexOf(b.id));
  const index = sections.find(s => s.id === path.match(SECTION_INDEX)?.[1] || (s.landing && isCurrent(s.landing.route)));
  const {section: home, page: current} = locate(nav, sections, run);
  const links = sections.map(section => {
    const holds = section === home && !BENCHMARKS.test(current.route);
    return el('a', {href: withBase(indexRoute(section)), 'aria-current': section === index ? 'page' : holds ? 'true' : undefined}, section.title);
  });
  for (const page of sections.flatMap(s => s.pages).filter(p => BENCHMARKS.test(p.route))) {
    links.push(el('a', {href: withBase(page.route), 'aria-current': page === current ? 'page' : undefined}, page.title));
  }
  const workspace = el('nav', {class: 'sections', 'aria-label': 'Workspace'}, links);
  const bar = el('div', {class: 'frame bar'}, el('a', {class: 'brand', href: withBase('/')}, 'Ergodis'),
    workspace, el('a', {class: 'source', href: SOURCE}, 'GitHub ↗'), themeControl());
  const list = tree(nav, sections, home, current, index);
  const {toggle, side} = navigation(host, list, listeners.signal);
  const skip = el('a', {class: 'skip', href: '#main'}, 'Skip to content');
  skip.addEventListener('click', event => {
    const main = document.querySelector('main');
    if (!main) return;
    event.preventDefault();
    main.tabIndex = -1;
    main.focus();
  });
  root.replaceChildren(el('style', {}, STYLE), skip,
    el('div', {class: 'top'}, el('header', {}, bar), el('div', {class: 'frame place'}, toggle, crumbs(nav, run, home, current, index, listeners.signal))), side);
  fitLinks(workspace, listeners.signal);
  const scrolled = () => host.toggleAttribute('scrolled', scrollY > 8);
  addEventListener('scroll', scrolled, {passive: true, signal: listeners.signal});
  scrolled();
  // The list has a layout only once the host is on the page.
  requestAnimationFrame(() => settle(list));
}

const CACHE_KEY = 'ergodis.shell';
function cached() {
  try {
    const saved = JSON.parse(sessionStorage.getItem(CACHE_KEY));
    const whole = Array.isArray(saved?.runs) && ['sections', 'run_views', 'warnings'].every(key => Array.isArray(saved.nav?.[key])) && saved.nav.sections.every(s => Array.isArray(s?.pages));
    return whole ? saved : null;
  } catch { return null; }
}

/** Draw the shell at once from the last navigation this tab saw, then
    refresh it from the server; the masthead never starts empty. */
async function mount() {
  if (window.top !== window || document.querySelector('ergodis-shell')) return;
  const host = document.createElement('ergodis-shell');
  const previous = cached();
  if (previous) { render(host, previous.nav, previous.runs); document.body.prepend(host); }
  let nav, runs = [];
  try {
    // Runs only name run pages, so the navigation does not wait on their success.
    const listed = fetch('/ergodis/api/runs', {cache: 'no-store'}).then(response => response.ok ? response.json() : null).then(answer => answer?.runs ?? [], () => []);
    const response = await fetch('/ergodis/api/nav', {cache: 'no-store'});
    if (!response.ok) throw Error('navigation unavailable');
    nav = await response.json();
    runs = await listed;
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

const start = () => { mount(); watchProgress(); };
if (document.body) start();
else document.addEventListener('DOMContentLoaded', start, {once: true});
