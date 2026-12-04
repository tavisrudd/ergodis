// How it is solved: the story and layer stepper of each problem family.
//
// Pages mark a disclosure with
//   <details class="how" data-how="FAMILY"><summary>How it is solved</summary></details>
// and hydrateHow() fills it, on first open, with that family's story and a
// compact layer stepper linking to the full chapter at /demos/how-it-works.
// FAMILY is one of composition, repair, css, rules. An optional data-step
// (1-based) chooses the first layer shown.
//
// The family records come from the walkthrough's data.json, whose story field
// is the walkthrough's narrative.json (that file itself is not served).
// Visitor text is taken from their story, layer and contract fields; sentences
// that only describe what this explanation does not run, and statements about
// unrelated features, are dropped, and a few jargon-heavy layer texts are
// replaced with plain wording below.

const DATA_URL = '/ergodis/walkthrough-assets/data.json';
export const CHAPTER = '/ergodis/demos/how-it-works';

export const esc = value => String(value ?? '').replace(/[&<>"']/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'})[c]);

/** Visitor framing for each family: plain name, the demos it explains, and the layer that runs the compiled kernel (0-based). */
export const FAMILIES = {
  composition: {
    label: 'Rebuild a lost block',
    question: 'Which surviving blocks should be read to rebuild a lost one?',
    referent: 'A lost block is rebuilt by reading surviving blocks. When storage is layered, with blocks grouped inside a larger code, the cheapest reads inside one group depend on what the next layer needs. This example has four groups in two layers. The same prepared lookup answers the repair bot and every recovery in the reuse chapter.',
    result: '2 helper blocks',
    context: 'Two coordinates to recover · two layers · four groups',
    demos: [['/ergodis/demos/reuse', 'Prepare once, recover anywhere'], ['/ergodis/demos/shortcut', 'Check a shortcut']],
    kernelStep: 3,
  },
  repair: {
    label: 'Fit repairs into a budget',
    referent: 'A batch of failed blocks competes for read capacity in nine storage domains. The question is how many repairs fit, for any extra parity budget.',
    context: 'Storage code with 12 data, 2 local and 2 global parity blocks · six requests · nine capacities',
    demos: [['/ergodis/demos/budgets', 'Every budget at once']],
    kernelStep: 3,
  },
  css: {
    label: 'Measure a quantum code',
    referent: 'A quantum code is only as strong as its smallest undetectable error that still changes the stored information.',
    demos: [['/ergodis/demos/code-distance', 'How strong is the code?']],
    kernelStep: 3,
  },
  rules: {
    label: 'Find everyone affected',
    referent: 'One library has a vulnerability. Everything that depends on it, directly or through a chain, is affected; everything else must be shown to be safe.',
    demos: [['/ergodis/demos/affected', 'Who is affected']],
    kernelStep: 2,
  },
};

// Plain replacements for layer texts whose recorded wording leans on code names.
const LAYER_TEXT = {
  composition: {
    4: {remaining: 'Nothing more: the helper choice is checked in the original coordinates.'},
  },
  repair: {
    2: {body: 'Whether the data domains can serve k requests holds for every k up to some largest value. Compile that largest value once. Extra global parity capacity then enters only through a clamp, so changing the budget never repeats the combinatorial search.', remaining: 'Check each budget for overflow before answering.'},
    3: {body: 'Split the extra capacity between the two global parity domains, giving any odd unit to the first, and refuse a budget that would overflow. Read min(threshold, local + global + extra). Here budgets 0, 2 and 4 all repair one request: the data domains are the bottleneck.'},
  },
  css: {
    3: {body: 'A weight-six support is a feasible upper bound. Showing that no support of weight five or less exists needs complete coverage or an independently checked lower proof. Here the lower bound comes from a separately checked SAT proof over the original predicate.'},
    4: {remaining: 'Nothing more for this code: the witness and the exclusion meet at six.'},
  },
  rules: {
    3: {body: 'A chain of premises explains why one package is affected, but a list of plausible chains could still leave packages out. Ergodis emits a certificate for each derivation and a completeness check for the whole closure, so the unaffected packages are checked too.'},
  },
};

const STORY_TEXT = {
  composition: {
    problem: 'Recover a lost block’s two coordinates by reading as few surviving helper blocks as possible, through two layers of composition.',
    payoff: 'For this four-group tower the minimum is two helper blocks. The lookup is small because the label-by-label work has already been done, and the recovered coefficients can be checked in the original problem.',
  },
  rules: {
    after: 'The specialized kernel follows dependents until no new package can be added.',
    payoff: 'The graph search itself is familiar. Ergodis keeps membership, derivation certificates and the completeness check as separate steps, so each can be checked on its own.',
  },
};

// Sentences about what this explanation does not run, or about features the
// visitor has not met, add nothing to the story.
const DROP = [/Evolve/, /quotient/i, /theorem-check/i, /Opening this page/i, /solver session/i, /explanatory page/i, /not a replay/i, /flyout/i, /not a captured/i, /This walkthrough/i, /snapshot does not/i, /representation panel/i, /\bpage\b/i];

/** Remove dropped sentences from recorded prose. */
export function clean(text) {
  if (!text) return '';
  const sentences = String(text).match(/[^.!?]+(?:[.!?]+|$)/g) ?? [text];
  return sentences.filter(s => !DROP.some(re => re.test(s))).join('').trim();
}

let loading;
/** The walkthrough families with visitor text applied; cached per page. */
export function loadFamilies() {
  loading ??= fetch(DATA_URL).then(r => { if (!r.ok) throw Error(`HTTP ${r.status}`); return r.json(); }).then(data => {
    const families = (data.families ?? []).filter(f => FAMILIES[f.id] && Array.isArray(f.stages) && f.stages.length);
    return families.map(f => {
      const meta = FAMILIES[f.id];
      const recorded = f.story ?? {};
      const story = Object.fromEntries(['title', 'problem', 'before', 'change', 'after', 'payoff'].map(k => [k, STORY_TEXT[f.id]?.[k] ?? clean(recorded[k])]));
      const layers = f.stages.map((s, i) => {
        const o = LAYER_TEXT[f.id]?.[i] ?? {};
        return {
          title: s.title ?? `Layer ${i + 1}`,
          subtitle: s.subtitle ?? '',
          body: o.body ?? clean(s.body),
          preserved: o.preserved ?? clean(s.preserved),
          remaining: o.remaining ?? (clean(s.remaining) || (i === f.stages.length - 1 ? 'Nothing more: this is the last layer.' : '')),
        };
      });
      return {...f, meta, story, layers, question: meta.question ?? f.question, result: meta.result ?? f.result, contextLine: meta.context ?? f.context};
    });
  });
  loading.catch(() => { loading = null; });
  return loading;
}

// Layer diagrams, adapted from the walkthrough. Each returns SVG markup and a caption.
const svg = (body, label) => `<svg viewBox="0 0 620 230" role="img" aria-label="${esc(label)}">${body}</svg>`;
const box = (x, y, w, h, t, on = false) => `<rect class="base" x="${x}" y="${y}" width="${w}" height="${h}" rx="6"/><rect class="node${on ? ' on' : ''}" x="${x}" y="${y}" width="${w}" height="${h}" rx="6"/><text x="${x + w / 2}" y="${y + h / 2 + 5}" text-anchor="middle">${esc(t)}</text>`;
const label = (x, y, t) => `<text class="lbl" x="${x}" y="${y}">${esc(t)}</text>`;
const wire = (x, y, a, b, on = false) => `<path class="wire${on ? ' on' : ''}" d="M${x},${y} L${a},${b}"/>`;
const field = (stage, name) => stage?.fields?.find?.(([k]) => k === name)?.[1];

/** SVG diagram for a layer, or '' when the family data lacks what it needs. */
export function diagram(f, s) {
  try {
    let body = '', caption = '';
    if (f.id === 'composition') {
      if (s === 0 || s === 4) {
        const rows = s === 4 ? [[1, 0], [0, 1], [1, 0], [0, 1]] : [[1, 0], [0, 1], ['?', '?'], ['?', '?']];
        body = label(30, 24, s === 4 ? 'Coefficients found, in original coordinates' : 'Prescribed target, then choose helpers');
        rows.forEach((r, i) => { body += label(30, 66 + i * 43, `coordinate ${i}`) + box(180, 43 + i * 43, 56, 34, r[0], i >= 2) + box(244, 43 + i * 43, 56, 34, r[1], i >= 2) + label(340, 66 + i * 43, i < 2 ? 'target' : s === 4 ? 'helper read' : 'free choice'); });
        caption = 'Two target columns. A helper block that serves both columns is read, and charged, once.';
      } else if (s === 1) {
        const rows = f.stages[1].table.rows;
        body = label(26, 24, 'Different labels stay different');
        rows.slice(0, 4).forEach((r, i) => { body += box(26, 42 + i * 42, 145, 32, JSON.stringify(r[0]), i === 0) + wire(172, 58 + i * 42, 210, 58 + i * 42) + box(210, 42 + i * 42, 120, 32, `cost ${r[1]}`) + box(354, 42 + i * 42, 150, 32, `target ${r[2]}`, i === 0); });
        caption = '4 of the 16 interface labels, each with its own cheapest cost.';
      } else {
        const at = [[310, 38], [155, 107], [465, 107], [70, 182], [225, 182], [390, 182], [545, 182]];
        [[0, 1], [0, 2], [1, 3], [1, 4], [2, 5], [2, 6]].forEach(([a, b]) => { body += wire(...at[a], ...at[b], (a === 0 && b === 1) || (a === 1 && b === 3)); });
        at.forEach(([x, y], i) => { body += box(x - 48, y - 17, 96, 34, `[0,0] · ${[2, 2, 0, 2, 0, 0, 0][i]}`, i === 0 || i === 1 || i === 3); });
        caption = 'Root, two composed groups, four leaf groups. Each parent adds its children’s costs: 2 + 0 = 2.';
      }
    } else if (f.id === 'repair') {
      if (s === 2 || s === 3) {
        body = label(28, 25, 'Compiled threshold = 1');
        [0, 2, 4].forEach((extra, i) => { body += label(28, 77 + i * 48, `extra ${extra}`) + box(135, 52 + i * 48, 125, 34, 'clamp at 1', true) + wire(261, 69 + i * 48, 335, 69 + i * 48) + box(335, 52 + i * 48, 180, 34, '1 repaired'); });
        caption = 'Extra global parity capacity does not move this source’s data-domain bottleneck.';
      } else {
        const caps = f.stages[0].fields[0][1], loads = f.stages[4].fields[2][1], max = Math.max(...caps);
        body = label(25, 20, s === 4 ? 'Loads against capacity' : 'Nine capacities');
        caps.forEach((c, i) => {
          const x = 28 + i * 63, h = c / max * 138;
          body += `<rect class="bar" x="${x}" y="${184 - h}" width="39" height="${h}"/>`;
          if (s === 4) body += `<rect class="bar on" x="${x + 8}" y="${184 - loads[i] / max * 138}" width="23" height="${loads[i] / max * 138}"/>`;
          body += label(x + 8, 207, i < 6 ? `D${i}` : ['LP', 'G0', 'G1'][i - 6]) + label(x + 7, 174 - h, c);
        });
        caption = s === 4 ? 'Dark: actual load. Light: capacity. Request 2 is repaired through G1; all nine capacities hold.' : 'D0–D5 are data domains, LP is local parity, G0 and G1 are global parity.';
      }
    } else if (f.id === 'css') {
      const picked = new Set(field(f.stages[4], 'support') ?? f.stages[4].fields[0][1]);
      body = label(20, 22, '72 physical coordinates');
      for (let i = 0; i < 72; i++) {
        const x = 22 + (i % 18) * 32, y = 38 + Math.floor(i / 18) * 29, on = picked.has(i) && s > 0;
        body += `<rect class="node${on ? ' on' : ''}" x="${x}" y="${y}" width="24" height="21" rx="3"/>`;
        if (on) body += `<text class="small" x="${x + 12}" y="${y + 15}" text-anchor="middle">${i}</text>`;
      }
      body += wire(95, 161, 235, 185, true) + box(240, 166, 165, 35, 'Hz·x = 0', true) + box(423, 166, 172, 35, 'Gx·x ≠ 0', true);
      caption = s === 0 ? 'Both tests use the original checks: zero syndrome alone does not mean harmless.' : 'The weight-six support highlighted: it passes every physical check and changes a logical value.';
    } else if (f.id === 'rules' && f.visual) {
      const v = f.visual, pos = new Map(v.nodes.map((id, i) => [id, [62 + (i % 4) * 153, 38 + Math.floor(i / 4) * 74]]));
      body = '<defs><marker id="how-arrow" viewBox="0 0 10 10" refX="19" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path class="tip" d="M0 0 L10 5 L0 10"/></marker></defs>';
      v.edges.forEach(([p, q]) => { const a = pos.get(p), b = pos.get(q); if (a && b) body += `<path class="wire" marker-end="url(#how-arrow)" d="M${a[0]} ${a[1]} L${b[0]} ${b[1]}"/>`; });
      const hit = new Set(f.stages[4].fields[0][1]);
      v.nodes.forEach(id => { const [x, y] = pos.get(id), on = id === v.vulnerable || (s >= 2 && hit.has(id)); body += `<circle class="base" cx="${x}" cy="${y}" r="20"/><circle class="node${on ? ' on' : ''}" cx="${x}" cy="${y}" r="20"/><text x="${x}" y="${y + 5}" text-anchor="middle">${esc(id)}</text>`; });
      caption = `${v.nodes.length} of 32 packages shown. Arrows point to dependencies; affected status travels against them. Highlighted: ${s < 2 ? 'the vulnerable library' : 'every affected package'}.`;
    } else return '';
    return `<figure class="how-diagram"><div class="how-svg">${svg(body, caption)}</div><figcaption>${esc(caption)}</figcaption></figure>`;
  } catch { return ''; }
}

/** Numbered layer buttons. */
export function stepNav(f, step) {
  return `<ol class="how-steps">${f.layers.map((l, i) => `<li><button type="button" data-how-step="${i}"${i === step ? ' aria-current="step"' : ''}><span>${i + 1}</span>${esc(l.title)}</button></li>`).join('')}</ol>`;
}

/** One layer: title, body, diagram, and what survives versus what remains. */
export function layerPanel(f, step, {withDiagram = true} = {}) {
  const l = f.layers[step];
  return `<div class="how-layer">
    <p class="how-count">Layer ${step + 1} of ${f.layers.length}</p>
    <h3>${esc(l.title)}${l.subtitle ? `<small>${esc(l.subtitle)}</small>` : ''}</h3>
    ${l.body ? `<p>${esc(l.body)}</p>` : ''}
    ${withDiagram ? diagram(f, step) : ''}
    <dl class="how-contract">
      <div><dt>What survives this step</dt><dd>${esc(l.preserved || '—')}</dd></div>
      <div><dt>What still has to happen</dt><dd>${esc(l.remaining || '—')}</dd></div>
    </dl>
  </div>`;
}

/** The story triad and payoff. */
export function storyHtml(f, heading = 'h3', {bare = false} = {}) {
  const s = f.story;
  // Bare: the caller already states the question, so skip the headline and lede.
  return `<div class="how-story">
    ${s.title && !bare ? `<${heading} class="how-headline">${esc(s.title)}</${heading}>` : ''}
    ${s.problem && !bare ? `<p>${esc(s.problem)}</p>` : ''}
    <div class="how-triad">
      <div><h4>The starting problem</h4><p>${esc(s.before)}</p></div>
      <div><h4>What Ergodis keeps</h4><p>${esc(s.change)}</p></div>
      <div><h4>What runs afterward</h4><p>${esc(s.after)}</p></div>
    </div>
    ${s.payoff ? `<p class="how-payoff">${esc(s.payoff)}</p>` : ''}
  </div>`;
}

const STYLE = `
.how-body, .how-page { --how-gap: 1rem; }
.how-story p, .how-layer p { max-width: 46rem; }
.how-headline { font-size: var(--c-fs-h3); margin: 0 0 .4rem; }
.how-triad { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: var(--how-gap); margin: .8rem 0; }
.how-triad h4 { margin: 0 0 .25rem; font-size: var(--c-fs-small); color: var(--c-accent); }
.how-triad p { margin: 0; font-size: var(--c-fs-small); color: var(--c-text-2); line-height: 1.6; }
.how-payoff { font-size: var(--c-fs-small); color: var(--c-text); border-left: 2px solid var(--c-accent); padding-left: .7rem; }
.how-steps { display: flex; flex-wrap: wrap; gap: .35rem; list-style: none; margin: 1rem 0 .6rem; padding: 0; }
.how-steps button { display: flex; align-items: baseline; gap: .45rem; font: inherit; font-size: var(--c-fs-small); color: var(--c-text-2); background: var(--c-bg); border: 1px solid var(--c-border); border-radius: var(--c-radius); padding: .35rem .65rem; cursor: pointer; text-align: left; }
.how-steps button span { font-variant-numeric: tabular-nums; color: var(--c-muted); }
.how-steps button:hover { border-color: var(--c-border-2); color: var(--c-text); }
.how-steps button[aria-current] { border-color: var(--c-accent); color: var(--c-text); background: var(--c-accent-soft); font-weight: 600; }
.how-steps button[aria-current] span { color: var(--c-accent); }
.how-layer { border: 1px solid var(--c-border); border-radius: var(--c-radius); background: var(--c-bg); padding: .9rem 1rem; }
.how-count { margin: 0; font-size: var(--c-fs-meta); color: var(--c-muted); }
.how-layer h3 { margin: .15rem 0 .5rem; font-size: var(--c-fs-h3); }
.how-layer h3 small { display: block; font-weight: 400; font-size: var(--c-fs-small); color: var(--c-text-2); margin-top: .1rem; }
.how-contract { display: grid; grid-template-columns: 1fr 1fr; gap: var(--how-gap); margin: .8rem 0 0; }
.how-contract div { border-top: 1px solid var(--c-border); padding-top: .5rem; }
.how-contract dt { font-size: var(--c-fs-meta); color: var(--c-muted); }
.how-contract dd { margin: .15rem 0 0; font-size: var(--c-fs-small); }
.how-diagram { margin: .8rem 0; }
.how-svg { overflow-x: auto; border: 1px solid var(--c-border); border-radius: var(--c-radius); background: var(--c-surface); padding: .5rem; }
.how-svg svg { display: block; width: 100%; min-width: 30rem; height: auto; max-height: 16rem; }
.how-svg text { fill: var(--c-text); font: var(--c-fs-meta) var(--c-mono); }
.how-svg text.small { font-size: var(--c-fs-label); }
.how-svg .lbl { font-family: var(--c-font); fill: var(--c-text-2); }
.how-svg .base { fill: var(--c-surface); }
.how-svg .node { fill: var(--c-surface); stroke: var(--c-border-2); stroke-width: 1.5; }
.how-svg .node.on { fill: var(--c-accent-soft); stroke: var(--c-accent); stroke-width: 2; }
.how-svg .wire { stroke: var(--c-border-2); fill: none; stroke-width: 1.5; }
.how-svg .wire.on { stroke: var(--c-accent); }
.how-svg .tip { fill: var(--c-border-2); }
.how-svg .bar { fill: var(--c-border-2); }
.how-svg .bar.on { fill: var(--c-accent); }
.how-diagram figcaption { margin-top: .35rem; font-size: var(--c-fs-meta); color: var(--c-muted); }
.how-more { margin: .9rem 0 0; font-size: var(--c-fs-small); }
.how-error { color: var(--c-muted); font-size: var(--c-fs-small); }
@media (max-width: 700px) {
  .how-triad, .how-contract { grid-template-columns: 1fr; gap: .5rem; }
  .how-steps { flex-wrap: nowrap; overflow-x: auto; padding-bottom: .2rem; }
  .how-steps button { white-space: nowrap; }
}`;

/** Add the stepper styles once. */
export function ensureStyles(doc = document) {
  if (doc.getElementById('how-kit-style')) return;
  const style = doc.createElement('style');
  style.id = 'how-kit-style';
  style.textContent = STYLE;
  doc.head.append(style);
}

function mount(details) {
  const id = details.dataset.how;
  let body = details.querySelector(':scope > .how-body');
  if (!body) { body = document.createElement('div'); body.className = 'how-body'; details.append(body); }
  const link = (step = 0) => `<p class="how-more"><a href="${CHAPTER}#${encodeURIComponent(id)}/${step + 1}">See every layer and the compiled kernel →</a></p>`;
  if (!FAMILIES[id]) { body.innerHTML = `<p class="how-error">No explanation is available for this example.</p>`; return; }
  body.innerHTML = `<p class="how-error">Loading…</p>`;
  loadFamilies().then(families => {
    const f = families.find(x => x.id === id);
    if (!f) { body.innerHTML = `<p class="how-error">The explanation could not be loaded.</p>${link()}`; return; }
    let step = Math.max(0, Math.min(f.layers.length - 1, (Number(details.dataset.step) || 1) - 1));
    const draw = () => {
      body.querySelector('.how-stepper').innerHTML = stepNav(f, step) + layerPanel(f, step);
      body.querySelector('.how-more').outerHTML = link(step);
    };
    body.innerHTML = `${f.meta.referent ? `<p>${esc(f.meta.referent)}</p>` : ''}${storyHtml(f)}<div class="how-stepper"></div>${link(step)}`;
    body.querySelector('.how-stepper').addEventListener('click', e => {
      const b = e.target.closest('[data-how-step]');
      if (!b) return;
      step = Number(b.dataset.howStep); draw();
      body.querySelector(`[data-how-step="${step}"]`)?.focus();
    });
    draw();
  }).catch(error => {
    body.innerHTML = `<p class="how-error">The explanation could not be loaded (${esc(error.message)}).</p>${link()}`;
  });
}

/** Hydrate every details[data-how] under `root`; each renders on its first open. */
export async function hydrateHow(root = document) {
  ensureStyles();
  for (const details of root.querySelectorAll('details[data-how]')) {
    if (details.dataset.howReady) continue;
    details.dataset.howReady = '1';
    if (details.open) mount(details);
    else details.addEventListener('toggle', () => { if (details.open && !details.querySelector(':scope > .how-body')) mount(details); }, {once: false});
  }
}
