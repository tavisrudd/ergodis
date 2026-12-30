// Terms: words with an established name open a small note with that name, a
// definition and its source. The notes live in kit/glossary.json only.
//
// A term is a link to its entry in the glossary on the benchmark method page,
// so it works as a footnote without this script and in print:
//
//   <a class="term" href="/ergodis/demos/benchmark-method#term-par-2">a penalty</a>
//
// Text built by script uses term(id, text) for the same markup. Links do not
// nest: in a linked heading, put the term beside the link (see markTerms).
// Importing this module turns every such link on the page, present or later,
// into a term with a note. The handlers sit on the document, so nothing has
// to be bound to the links. kit/build_glossary.py writes the glossary section.
const escape = text => String(text ?? '').replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'})[c]);

/** The markup of a term; `text` is plain text. */
export const term = (id, text) => `<a class="term" href="/ergodis/demos/benchmark-method#term-${id}">${escape(text)}</a>`;

/** Plain text as markup with some of its phrases as terms: `terms` maps a
 * phrase to its glossary id. `wrap` sets the text around them, such as the
 * heading's own link. */
export function markTerms(text, terms = {}, wrap = escape) {
  let out = '', rest = text;
  while (rest) {
    const next = Object.keys(terms).map(phrase => [rest.indexOf(phrase), phrase]).filter(([at]) => at >= 0).sort((a, b) => a[0] - b[0])[0];
    if (!next) return out + wrap(rest);
    const [at, phrase] = next;
    if (at) out += wrap(rest.slice(0, at));
    out += term(terms[phrase], phrase);
    rest = rest.slice(at + phrase.length);
  }
  return out;
}

const OPEN_AFTER = 120, CLOSE_AFTER = 220, MARGIN = 12;
const idOf = link => /#term-([\w-]+)$/.exec(link.getAttribute('href') ?? '')?.[1];
const termAt = target => target instanceof Element ? target.closest('a.term') : null;

let glossary, note, active = null, pinned = false, quiet = false, timer;
const load = () => glossary ??= fetch('/ergodis/demos-assets/kit/glossary.json').then(r => { if (!r.ok) throw Error(`glossary: HTTP ${r.status}`); return r.json(); });

function close() {
  clearTimeout(timer);
  if (!active) return;
  active.removeAttribute('aria-expanded');
  active.removeAttribute('aria-describedby');
  active = null; pinned = false;
  if (note?.isConnected) { note.hidePopover(); note.remove(); }
}
function closeSoon() {
  clearTimeout(timer);
  timer = setTimeout(() => { if (!pinned && !note?.matches(':hover') && !note?.contains(document.activeElement)) close(); }, CLOSE_AFTER);
}

// Below the term, or above it where there is more room, inside the window.
function place(at) {
  if (!active?.isConnected) return close();
  const lines = [...active.getClientRects()];
  const box = lines.find(r => at && at.y >= r.top - 2 && at.y <= r.bottom + 2) ?? lines[0];
  if (!box || box.bottom < 0 || box.top > innerHeight) return close();
  const width = document.documentElement.clientWidth, below = innerHeight - box.bottom - MARGIN, above = box.top - MARGIN;
  note.style.maxHeight = '';
  const up = note.offsetHeight + 6 > below && above > below;
  note.style.maxHeight = `${Math.max(80, (up ? above : below) - 6)}px`;
  note.style.left = `${Math.max(MARGIN, Math.min(width - note.offsetWidth - MARGIN, box.left - 12))}px`;
  note.style.top = `${up ? box.top - note.offsetHeight - 6 : box.bottom + 6}px`;
}

async function open(link, at, pin = false) {
  clearTimeout(timer);
  if (active === link) { pinned ||= pin; return; }
  close();
  active = link; pinned = pin;
  let entry;
  try { entry = (await load())[idOf(link)]; } catch (error) { console.warn('Glossary unavailable', error); }
  if (active !== link) return;
  if (!entry) { active = null; if (pin) location.href = link.href; return; }
  if (!note) {
    note = Object.assign(document.createElement('span'), {id: 'term-note', className: 'term-note'});
    note.setAttribute('popover', 'manual');
    note.setAttribute('role', 'note');
  }
  const outside = /^https?:/.test(entry.source.url);
  note.innerHTML = `<strong>${escape(entry.name)}</strong><span>${escape(entry.text)}</span><a href="${escape(entry.source.url)}"${outside ? ' target="_blank" rel="noopener"' : ''}>${escape(entry.source.label)}${outside ? ' ↗' : ''}</a>`;
  // After the term in the document, so Tab goes from the term to its source.
  link.after(note);
  note.showPopover();
  link.setAttribute('aria-expanded', 'true');
  link.setAttribute('aria-describedby', 'term-note');
  place(at);
}

function install() {
  document.addEventListener('pointerover', event => {
    if (event.pointerType !== 'mouse') return;
    const link = termAt(event.target);
    if (link) {
      clearTimeout(timer);
      if (link !== active) { const at = {y: event.clientY}; timer = setTimeout(() => open(link, at), OPEN_AFTER); }
    } else if (note?.contains(event.target)) clearTimeout(timer);
    else if (active) closeSoon();
    else clearTimeout(timer);
  });
  document.documentElement.addEventListener('pointerleave', () => active ? closeSoon() : clearTimeout(timer));
  document.addEventListener('focusin', event => {
    const link = termAt(event.target);
    if (link) { if (!quiet && link.matches(':focus-visible')) open(link); }
    else if (active && !note?.contains(event.target)) close();
  });
  document.addEventListener('focusout', event => { if (active && !event.relatedTarget) closeSoon(); });
  // A click or tap keeps the note open; a second one closes it. With a
  // modifier key the link opens its glossary entry as any link does.
  document.addEventListener('click', event => {
    const link = termAt(event.target);
    if (!link || event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    if (active === link && pinned) close(); else open(link, event.detail ? {y: event.clientY} : null, true);
  });
  document.addEventListener('pointerdown', event => { if (active && !note?.contains(event.target) && termAt(event.target) !== active) close(); });
  document.addEventListener('keydown', event => {
    if (event.key !== 'Escape' || !active) return;
    const link = active, inside = note?.contains(document.activeElement);
    close();
    if (inside) { quiet = true; link.focus(); quiet = false; }
  });
  addEventListener('scroll', event => { if (active && event.target !== note) place(); }, {capture: true, passive: true});
  addEventListener('resize', () => { if (active) place(); });
}

// Without popovers the links stay plain footnotes.
if (HTMLElement.prototype.showPopover && !globalThis.__ergodisTerms) { globalThis.__ergodisTerms = true; install(); }
