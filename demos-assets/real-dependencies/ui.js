// Shared rendering helpers for the real-dependency chapter. Every value that
// comes from imported data is written through text nodes, never markup.

export const $ = id => document.getElementById(id);
export const fmt = n => Number(n).toLocaleString('en-US');
export const ms = n => `${Number(n).toFixed(1)} ms`;

export function el(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined && text !== null) node.textContent = String(text);
  if (className) node.className = className;
  return node;
}

/** Fill a `dl.figures` with [label, value, accent?] triples. */
export function figures(id, items) {
  $(id).replaceChildren(...items.map(([label, value, accent]) => {
    const row = el('div'), dd = el('dd', value, accent ? 'accent' : undefined);
    row.append(el('dt', label), dd);
    return row;
  }));
}

/** A table from [{column: value}] rows; numeric columns align right. */
export function table(id, rows, {caption, numeric = []} = {}) {
  const host = $(id), t = el('table');
  if (!rows.length) { host.replaceChildren(el('p', caption ?? 'No rows.', 'note')); return; }
  const head = t.createTHead().insertRow(), body = t.createTBody();
  for (const key of Object.keys(rows[0])) head.append(el('th', key, numeric.includes(key) ? 'num' : undefined));
  for (const row of rows) {
    const tr = body.insertRow();
    for (const [key, value] of Object.entries(row)) tr.append(el('td', value ?? 'Unknown', numeric.includes(key) ? 'num' : undefined));
  }
  if (caption) t.createCaption().textContent = caption;
  host.replaceChildren(t);
}

/** Reject if `promise` has not settled within `seconds`. */
export function within(promise, seconds, message) {
  let timer;
  return Promise.race([promise, new Promise((_, reject) => { timer = setTimeout(() => reject(Error(message)), seconds * 1000); })]).finally(() => clearTimeout(timer));
}

/** Horizontal distance bars using the showcase wave-bar style. */
export function distanceBars(id, rows) {
  if (!rows.length) { $(id).replaceChildren(el('li', 'No package version is affected here.', 'note')); return; }
  const maximum = Math.max(1, ...rows.map(r => r.count));
  $(id).replaceChildren(...rows.map(r => {
    const li = el('li'), track = el('div', undefined, 'wave-bar'), bar = el('span');
    bar.style.width = `${100 * r.count / maximum}%`;
    track.append(bar);
    li.append(el('span', r.links === 0 ? 'Direct match' : `${r.links} ${r.links === 1 ? 'link' : 'links'}`), track, el('span', fmt(r.count), 'wave-value'));
    return li;
  }));
}

/** Schema cards from [{name, rows, columns: [{name, type}]}]. */
export function schemaCards(id, tables, descriptions) {
  $(id).replaceChildren(...tables.map(t => {
    const card = el('article', undefined, 'schema-card');
    card.append(el('h4', t.name), el('p', `${fmt(t.rows)} rows · ${descriptions[t.name] ?? ''}`));
    for (const c of t.columns) {
      const row = el('div', undefined, 'schema-column');
      row.append(el('span', c.name), el('span', c.type));
      card.append(row);
    }
    return card;
  }));
}

/** Check lines: [[passed, text]]. */
export function checks(id, items) {
  $(id).replaceChildren(...items.map(([passed, text]) => {
    const li = el('li');
    li.append(el('span', passed ? 'Checked' : 'Failed', passed ? 'ok-tag' : 'no-tag'), el('span', text));
    return li;
  }));
}

/** Tabs built from `.scenes` buttons; `onSelect(value)` receives the button's key. */
export function tabs(container, key, onSelect) {
  const buttons = [...container.querySelectorAll('button')];
  const select = value => {
    for (const b of buttons) b.setAttribute('aria-selected', String(b.dataset[key] === value));
    onSelect(value);
  };
  for (const b of buttons) b.onclick = () => select(b.dataset[key]);
  return select;
}

/**
 * A search-first picker: one search field and a short suggestion list.
 * With an empty field it shows the first `limit` items in their given order;
 * typing filters by `haystack(item)`. Picking calls `onPick(item)`.
 */
export class Picker {
  constructor({input, list, count, haystack, render, onPick, onSearch, limit = 6, noun = 'items', key = item => item.id}) {
    Object.assign(this, {input, list, count, haystack, render, onPick, onSearch, limit, noun, key});
    this.items = []; this.selected = null; this.disabled = false;
    let timer;
    input.oninput = () => { clearTimeout(timer); timer = setTimeout(() => this.onSearch ? this.onSearch(input.value.trim()) : this.draw(), 150); };
  }
  setItems(items, selected = null) { this.items = items; this.lower = items.map(i => this.haystack(i).toLowerCase()); this.selected = selected; this.draw(); }
  setDisabled(disabled) { this.disabled = disabled; this.input.disabled = disabled; for (const b of this.list.querySelectorAll('button')) b.disabled = disabled; }
  draw() {
    const term = this.input.value.trim().toLowerCase(), shown = [];
    let matches = 0;
    for (let i = 0; i < this.items.length; i++) {
      if (term && !this.lower[i].includes(term)) continue;
      matches++;
      if (shown.length < this.limit) shown.push(this.items[i]);
    }
    if (this.count && !this.onSearch) this.count.textContent = term
      ? `${fmt(matches)} of ${fmt(this.items.length)} ${this.noun} match${matches > this.limit ? `; showing the first ${this.limit}` : ''}.`
      : `${fmt(this.items.length)} ${this.noun}. Suggestions below; type to search.`;
    this.list.replaceChildren(...shown.map(item => {
      const li = el('li'), button = el('button'), [title, meta] = this.render(item);
      button.type = 'button';
      button.disabled = this.disabled;
      button.setAttribute('aria-pressed', String(this.selected !== null && this.key(item) === this.selected));
      button.append(el('strong', title), el('span', meta));
      button.onclick = () => { this.selected = this.key(item); this.draw(); this.onPick(item); };
      li.append(button);
      return li;
    }));
    if (!shown.length) this.list.replaceChildren(el('li', `No ${this.noun} match this search.`, 'note'));
  }
}
