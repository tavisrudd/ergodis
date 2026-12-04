// Hover stability check for headless Chromium driven over the Chrome DevTools Protocol.
//
// Invariant: moving the pointer onto an element, or focusing it, never changes the size of
// a layout box (panel, card, section, chart) or the document's height or viewport width.
// For each interactive element the check parks the pointer, measures every box twice (boxes
// that change between the two are page activity and are ignored), hovers the element (a grid
// of points across a large one such as a chart), parks again, and reports any box whose size
// differs from the parked measurement, and any movement of the hovered element itself. A
// change counts only when a second measurement reproduces it, and a page that is still
// filling in live results is measured once it has been still for a moment.

// Installed into the page; kept as plain source so a browser-side copy needs no bundler.
export const hoverProbeSource = String.raw`(() => {
 const boxSelector = 'main,section,aside,article,header,nav,footer,details,table,figure,form,fieldset,.panel,.layout,.query,.body,svg,[class*="card"],[class*="panel"],[class*="chart"],[class*="grid"]';
 const interactive = 'svg,canvas,a[href],button,input,select,textarea,summary,label,[role=button],[role=slider],[role=tab],[role=link],[role=option],[tabindex],[data-row],[title],[onclick]';
 const visible = e => { const r = e.getBoundingClientRect(); if (r.width < 1 || r.height < 1) return false; for (let n = e; n && n.nodeType === 1; n = n.parentElement) { const s = getComputedStyle(n); if (s.display === 'none' || s.visibility === 'hidden') return false; } return !e.closest('details:not([open]) > :not(summary)'); };
 const describe = e => { let s = e.tagName.toLowerCase(); if (e.id) s += '#' + e.id; const c = typeof e.className === 'string' ? e.className.trim() : e.getAttribute('class'); if (c) s += '.' + c.trim().split(/\s+/).slice(0, 3).join('.'); for (const a of ['data-row', 'data-view', 'data-workload', 'data-mode', 'aria-label', 'href']) if (e.hasAttribute(a)) { s += '[' + a + '=' + JSON.stringify(e.getAttribute(a).slice(0, 40)) + ']'; break; } return s; };
 const hoverSelectors = () => { const out = new Set(); const walk = rules => { for (const rule of rules) { if (rule.cssRules && !rule.selectorText) { try { walk(rule.cssRules); } catch {} continue; } const text = rule.selectorText; if (!text || !text.includes(':hover')) continue; for (const part of text.split(',')) if (part.includes(':hover')) { const base = part.split(':hover')[0].replace(/[>+~\s]+$/, '').trim(); if (base) out.add(base); } } }; for (const sheet of document.styleSheets) { try { walk(sheet.cssRules); } catch {} } return [...out]; };
 const api = {
  boxes: [], targets: [],
  collect(limit) {
   api.boxes = [...document.querySelectorAll(boxSelector)].filter(visible);
   const set = new Set(document.querySelectorAll(interactive));
   for (const selector of hoverSelectors()) { try { for (const e of document.querySelectorAll(selector)) set.add(e); } catch {} }
   // Script-driven hover targets show themselves through their cursor.
   const cursors = new Set(['pointer', 'crosshair', 'grab', 'move', 'help', 'col-resize', 'row-resize']);
   for (const e of document.body.querySelectorAll('*')) { const c = getComputedStyle(e).cursor; if (cursors.has(c) && (!e.parentElement || getComputedStyle(e.parentElement).cursor !== c)) set.add(e); }
   let list = [...set].filter(e => e !== document.body && e !== document.documentElement && visible(e) && !e.closest('.visually-hidden,[aria-hidden=true]'));
   // Elements whose hover target is an ancestor already in the list add nothing new.
   list = list.filter(e => !(e.tagName === 'LABEL' && e.querySelector('input,select')));
   if (list.length > limit) { const step = list.length / limit; list = Array.from({ length: limit }, (_, i) => list[Math.floor(i * step)]); }
   api.targets = list;
   return list.length;
  },
  snap() {
   const de = document.documentElement;
   return { doc: [de.scrollHeight, de.clientWidth], boxes: api.boxes.map(e => { if (!e.isConnected) return null; const r = e.getBoundingClientRect(); return [Math.round(r.width * 2) / 2, Math.round(r.height * 2) / 2]; }) };
  },
  // Scrolls the target to the middle of the viewport and returns points that hit it: the
  // centre, and for a large target such as a chart a grid of points across it.
  aim(i) {
   const e = api.targets[i]; if (!e || !e.isConnected || !visible(e)) return null;
   e.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' });
   const r = e.getBoundingClientRect(), large = r.width * r.height > 40000;
   const fractions = large ? [[.5, .5], [.17, .17], [.83, .17], [.17, .83], [.83, .83], [.5, .17], [.5, .83], [.17, .5], [.83, .5]] : [[.5, .5], [.25, .5], [.75, .5], [.5, .25], [.5, .75], [.1, .5], [.9, .5]];
   const points = [];
   for (const [fx, fy] of fractions) {
    const x = r.left + r.width * fx, y = r.top + r.height * fy;
    if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) continue;
    const hit = document.elementFromPoint(x, y);
    if (hit && (hit === e || e.contains(hit))) { points.push([x, y]); if (!large) break; }
   }
   return points.length ? { points, name: describe(e), top: r.top + scrollY, left: r.left + scrollX } : null;
  },
  // A target that a page update replaced has no position to compare.
  place(i) { if (!api.targets[i].isConnected) return null; const r = api.targets[i].getBoundingClientRect(); return { top: r.top + scrollY, left: r.left + scrollX, width: r.width, height: r.height }; },
  name(i) { return describe(api.boxes[i]); },
  focus(i) { const e = api.targets[i]; if (!e?.isConnected || typeof e.focus !== 'function') return false; e.focus({ preventScroll: true }); return document.activeElement === e; },
  blur() { document.activeElement?.blur?.(); },
 };
 window.__hoverProbe = api;
 return true;
})()`;

const frames = `new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(r, 10))))`;

// Boxes that changed between two unhovered snapshots are page activity, not hover.
function volatile(a, b) {
 const changed = new Set();
 a.boxes.forEach((x, i) => { const y = b.boxes[i]; if (!x || !y || x[0] !== y[0] || x[1] !== y[1]) changed.add(i); });
 return { changed, doc: a.doc[0] !== b.doc[0], width: a.doc[1] !== b.doc[1] };
}
function differences(before, after, noise) {
 const changed = [];
 if (!noise.doc && before.doc[0] !== after.doc[0]) changed.push({ box: 'document height', from: before.doc[0], to: after.doc[0] });
 if (!noise.width && before.doc[1] !== after.doc[1]) changed.push({ box: 'viewport width (scrollbar)', from: before.doc[1], to: after.doc[1] });
 before.boxes.forEach((b, i) => {
  const a = after.boxes[i];
  if (!b || !a || noise.changed.has(i)) return;
  if (b[0] !== a[0] || b[1] !== a[1]) changed.push({ index: i, from: b, to: a });
 });
 return changed;
}

// evaluate(expression) returns the value; mouse(x, y) dispatches a pointer move.
// Returns the number of elements hovered and a list of failures:
// { page, target, how, changes: [{ box, from, to }] }.
export async function auditHover({ evaluate, mouse, park = [1, 1], limit = 400, focus = true, label = '', quiet = 1500, quietTimeout = 60000 }) {
 await evaluate(hoverProbeSource);
 const count = await evaluate(`__hoverProbe.collect(${limit})`);
 const failures = [];
 const named = async changes => { for (const c of changes) if (c.index !== undefined) { c.box = await evaluate(`__hoverProbe.name(${c.index})`); delete c.index; } return changes; };
 const settle = async () => { await evaluate(frames); return evaluate(`__hoverProbe.snap()`); };
 const key = c => c.index ?? c.box;
 const merge = (list, more) => { for (const c of more) if (!list.some(d => key(d) === key(c))) list.push(c); return list; };
 // Pages that are still filling in live results are measured once they stop changing.
 await mouse(...park);
 for (let end = Date.now() + quietTimeout, last = JSON.stringify(await settle()), since = Date.now(); Date.now() < end && Date.now() - since < quiet;) {
  await new Promise(r => setTimeout(r, 100));
  const now = JSON.stringify(await settle());
  if (now !== last) { last = now; since = Date.now(); }
 }
 const hover = async (i, aim) => {
  await mouse(...park);
  const first = await settle(), before = await settle();
  const noise = volatile(first, before), changes = [];
  for (const [x, y] of aim.points) { await mouse(x, y); merge(changes, differences(before, await settle(), noise)); }
  const place = await evaluate(`__hoverProbe.place(${i})`);
  await mouse(...park);
  const back = await settle();
  merge(changes, differences(before, back, noise).map(c => ({ ...c, after: 'pointer left' })));
  if (place && (Math.abs(place.top - aim.top) > 0.5 || Math.abs(place.left - aim.left) > 0.5)) changes.push({ box: 'hovered element position', from: [aim.left, aim.top], to: [place.left, place.top] });
  return { changes, back, noise };
 };
 const focused = async (i, back, noise) => {
  if (!await evaluate(`__hoverProbe.focus(${i})`)) return [];
  const on = await settle();
  await evaluate(`__hoverProbe.blur()`);
  return merge(differences(back, on, noise), differences(back, await settle(), noise).map(c => ({ ...c, after: 'blur' })));
 };
 // A change counts only when a second measurement reproduces it on the same box.
 const confirmed = (first, second) => first.filter(c => second.some(d => key(d) === key(c)));
 let hovered = 0;
 for (let i = 0; i < count; i++) {
  await mouse(...park);
  const aim = await evaluate(`__hoverProbe.aim(${i})`);
  if (!aim) continue;
  hovered++;
  let run = await hover(i, aim);
  if (run.changes.length) { const again = await hover(i, aim); run = { ...again, changes: confirmed(run.changes, again.changes) }; }
  if (run.changes.length) failures.push({ page: label, target: aim.name, how: 'hover', changes: await named(run.changes) });
  if (!focus) continue;
  let focusChanges = await focused(i, run.back, run.noise);
  if (focusChanges.length) { await mouse(...park); const back = await settle(); focusChanges = confirmed(focusChanges, await focused(i, back, run.noise)); }
  if (focusChanges.length) failures.push({ page: label, target: aim.name, how: 'focus', changes: await named(focusChanges) });
 }
 return { hovered, failures };
}

export function formatFailures(failures) {
 return failures.map(f => `${f.page} ${f.how} ${f.target}: ` + f.changes.map(c => `${c.box} ${JSON.stringify(c.from)}→${JSON.stringify(c.to)}${c.after ? ' (after ' + c.after + ')' : ''}`).join('; ')).join('\n');
}

const PAGES = ['index.html', 'repair.html', 'budgets.html', 'shortcut.html', 'blast.html', 'access.html', 'bundle.html', 'campaign.html'];

// Loads each page at a wide and a narrow viewport, waits for its live results, and fails if
// hovering or focusing any element changes a layout box or the document height.
export async function hoverStabilitySmoke(webSocketUrl, origin, { widths = [1600, 1000], height = 1000, limit = 80 } = {}) {
  const socket = new WebSocket(webSocketUrl);
  await new Promise((resolve, reject) => { socket.addEventListener('open', resolve, { once: true }); socket.addEventListener('error', reject, { once: true }); });
  let sequence = 9000;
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
      const timer = setTimeout(() => { pending.delete(id); reject(new Error(`hover smoke timed out: ${method}`)); }, 60_000);
      pending.set(id, { resolve, reject, timer });
      socket.send(JSON.stringify({ id, method, params }));
    });
  };
  const evaluate = async expression => {
    const reply = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
    if (reply.exceptionDetails) throw new Error(reply.exceptionDetails.exception?.description ?? reply.exceptionDetails.text);
    return reply.result?.value;
  };
  const mouse = (x, y) => send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
  const failures = [];
  let hovered = 0;
  try {
    await send('Page.enable');
    for (const width of widths) {
      await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
      for (const page of PAGES) {
        const url = `${origin}/${page}`;
        const navigation = await send('Page.navigate', { url });
        if (navigation.errorText) throw new Error(`${page}: ${navigation.errorText}`);
        const deadline = Date.now() + 30_000;
        let ready = false;
        while (Date.now() < deadline && !ready) {
          const state = await evaluate(`({ url: location.href, complete: document.readyState === 'complete', ready: document.documentElement.dataset.ready, ladder: !document.getElementById('ladder') || document.documentElement.dataset.ladder === 'done' })`).catch(() => null);
          ready = state?.url === url && state.complete && state.ladder && (state.ready === undefined || state.ready === 'true');
          if (!ready) await new Promise(resolve => setTimeout(resolve, 50));
        }
        if (!ready) throw new Error(`${page}: page did not become ready`);
        await new Promise(resolve => setTimeout(resolve, 500));
        const result = await auditHover({ evaluate, mouse, limit, label: `${width}px ${page}` });
        hovered += result.hovered;
        failures.push(...result.failures);
      }
    }
    await send('Emulation.clearDeviceMetricsOverride');
  } finally { socket.close(); }
  if (failures.length) throw new Error('Hover changed the layout:\n' + formatFailures(failures));
  return hovered;
}
