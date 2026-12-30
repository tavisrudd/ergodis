// How it is solved: the story and layer stepper of each problem family.
//
// Pages mark a disclosure with
//   <details class="how" data-how="FAMILY"><summary>How it is solved</summary></details>
// and hydrateHow() fills it, on first open, with that family's story and a
// compact layer stepper linking to the full chapter at /demos/how-it-works.
// FAMILY is one of composition, repair, css, rules. An optional data-step
// (1-based) chooses the first layer shown.
//
// The recorded data comes from the walkthrough's data.json. The visitor text
// for each family and layer is written below; the walkthrough has its own.

const DATA_URL = '/ergodis/walkthrough-assets/data.json';
export const CHAPTER = '/ergodis/demos/how-it-works';

export const esc = value => String(value ?? '').replace(/[&<>"']/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'})[c]);

/** Visitor text for each family: its name and question, the demos it explains,
 * the layer that runs the compiled kernel (0-based), the story, and one entry
 * per recorded layer. */
export const FAMILIES = {
  composition: {
    label: 'Rebuild a lost block',
    question: 'Which surviving blocks should be read to rebuild a lost one?',
    referent: 'This example has four groups of blocks in two layers. The cheapest reads in one group depend on what the next layer needs.',
    result: '2 blocks',
    demos: [['/ergodis/demos/reuse', 'Prepare once, recover anywhere'], ['/ergodis/demos/shortcut', 'Check a shortcut']],
    kernelStep: 3,
    story: {
      title: 'The cheapest choice in one group can be wrong for the next layer.',
      before: 'Each group has 256 possible choices. The cheapest one alone does not show its effect on the next layer.',
      change: 'A choice can have one of 16 effects on the next layer. For each effect, Ergodis keeps the cheapest choice.',
      after: 'The tables of the groups are combined once. A question then needs only a table lookup.',
    },
    layers: [
      {title: 'State the question', body: 'Two lost values must be recovered. One surviving block can serve both, so their costs cannot simply be added.', preserved: 'The values to recover and the original blocks.', remaining: 'Compare the choices in each group.'},
      {title: 'Solve each group', body: 'A group has 256 choices, or 16 where the lost values fix part of it. For each effect on the next layer, keep the cheapest choice.', preserved: 'The lowest cost of each effect, and a choice that reaches it.', remaining: 'Combine the groups.'},
      {title: 'Combine the layers', body: 'For each effect of two groups together, take the cheapest pair that adds up to it. Then do the same for the next layer.', preserved: 'The lowest total cost, and the pair that reaches it.', remaining: 'Look up the question, then follow the pairs back.'},
      {title: 'Look up the answer', body: 'The cost is 2. One group does the repair, and the other three cost nothing.', preserved: 'The choice made in each group.', remaining: 'Turn the choices into blocks to read.'},
      {title: 'Read out the plan', body: 'The plan reads two blocks, and replaying it rebuilds the lost values. That no plan is cheaper follows from the tables, which cover every choice.', preserved: 'The original blocks and their cost.', remaining: 'Nothing more.'},
    ],
  },
  repair: {
    label: 'Fit repairs into a budget',
    question: 'How many repairs fit into the read capacity?',
    referent: 'In this example, six failed blocks compete for nine read capacities. The answer is needed for every extra budget of parity reads.',
    demos: [['/ergodis/demos/budgets', 'Every budget at once']],
    kernelStep: 3,
    story: {
      title: 'Six requests can be assigned in 4,096 ways.',
      before: 'Each of the six requests has four options, which gives 4,096 combinations. A larger batch has far too many to try.',
      change: 'Requests of one type use the same resources, so only the number of each type matters.',
      after: 'Ergodis finds once how many repairs the data capacities allow. Each budget then needs one small calculation.',
    },
    layers: [
      {title: 'State the requests', body: 'A request is repaired locally, through one of two global parity capacities, or not at all. Repair as many as possible without exceeding any capacity.', preserved: 'The requests, their options and the nine capacities.', remaining: 'Group the requests that use the same resources.'},
      {title: 'Group equal requests', body: 'Swapping two requests of one type changes nothing. It is enough to count how many of each type use each option.', preserved: 'The largest number of repairs, and a way back to single requests.', remaining: 'Find how many repairs fit.'},
      {title: 'Prepare every budget', body: 'The data capacities allow repairs up to some number. Ergodis finds that number once. Extra parity helps only until it is reached.', preserved: 'The answer for every extra budget.', remaining: 'Check that a budget is not too large for the arithmetic.'},
      {title: 'Answer a budget', body: 'Share the extra capacity between the two global parities, then take the smaller of the two limits. Budgets 0, 2 and 4 all repair one request, because the data capacities are the bottleneck.', preserved: 'The exact budget. One that would overflow is refused.', remaining: 'Choose an option for each request.'},
      {title: 'Read out the repairs', body: 'Request 2 is repaired through global parity G1, and its reads fit all nine capacities. Replaying the plan shows that it works. That no plan repairs more follows from layer 3.', preserved: 'The original requests and capacities.', remaining: 'Nothing more.'},
    ],
  },
  css: {
    label: 'Measure a quantum code',
    question: 'What is the smallest error that the code cannot detect?',
    referent: 'This example uses a code with 72 qubits and looks at X errors only. An undetected error does damage if it changes the stored information.',
    result: '6 qubits',
    demos: [['/ergodis/demos/code-distance', 'How strong is the code?']],
    kernelStep: 3,
    story: {
      title: 'An error that no check detects can still be harmless.',
      before: 'An error that passes every check can be harmless or can change the stored information. The search must tell the two apart.',
      change: 'For each qubit, Ergodis keeps the checks and the stored bits that it affects. Only errors whose qubits are linked by shared checks need a search.',
      after: 'The search builds up errors qubit by qubit and drops those that cannot pass every check in time.',
    },
    layers: [
      {title: 'State both tests', body: 'Find the fewest qubits whose error passes every check and changes the stored information.', preserved: 'Both tests, on the original qubits.', remaining: 'Record what each qubit affects.'},
      {title: 'Prepare the qubits', body: 'Each qubit gets a record of the checks and stored bits that it affects. Two qubits are neighbours when they share a check.', preserved: 'The effects of each qubit.', remaining: 'Rule out errors that need no search.'},
      {title: 'Keep connected errors', body: 'An undetected error splits into connected parts, and each part is undetected too. If the whole changes the stored information, so does at least one part. A smallest one is therefore connected.', preserved: 'A smallest error that does damage.', remaining: 'Search the connected errors.'},
      {title: 'Search the errors', body: 'The search finds an error on six qubits. A separate SAT proof shows that no error on five or fewer does damage.', preserved: 'The sizes searched, and whether each search was complete.', remaining: 'Test the error that was found.'},
      {title: 'Read out the error', body: 'The error passes all 36 checks and changes at least one stored bit. Since five qubits are not enough, the answer is six.', preserved: 'The original qubits and their effect.', remaining: 'Nothing more.'},
    ],
  },
  rules: {
    label: 'Find everyone affected',
    question: 'Which packages depend on a vulnerable library?',
    referent: 'This example has 32 packages. Some use the library directly, and others through a chain of packages.',
    demos: [['/ergodis/demos/affected', 'Who is affected']],
    kernelStep: 2,
    story: {
      title: 'One path explains one package. The answer must cover them all.',
      before: 'Following the dependencies finds the affected packages. It does not show that none was missed.',
      change: 'Ergodis keeps the two rules, every dependency and the reason for each result.',
      after: 'The search follows dependents until no new package appears.',
    },
    layers: [
      {title: 'State the facts', body: 'Each fact says that one package uses another. The effect of a vulnerable library travels to the packages that use it.', preserved: 'Every package, and the direction of each dependency.', remaining: 'Prepare the rules.'},
      {title: 'Prepare the rules', body: 'Names become numbers, and the rules are checked for mistakes before they run.', preserved: 'Both rules and every fact.', remaining: 'Find what follows from them.'},
      {title: 'Follow the dependents', body: 'Start with the vulnerable library and add every package that uses it. Repeat with the packages just added until there are none.', preserved: 'Exactly the packages that follow from the rules.', remaining: 'Show that the list is complete.'},
      {title: 'Cover every package', body: 'A chain of dependencies explains why one package is affected. The certificate also covers the packages that are not affected.', preserved: 'The reason for each result, and a check of the whole list.', remaining: 'Turn the numbers back into names.'},
      {title: 'Read out the packages', body: 'The list names the original packages. It can be compared with a separate search of the dependencies.', preserved: 'The original packages and the status of each.', remaining: 'Nothing more.'},
    ],
  },
};

let loading;
/** The walkthrough families with their visitor text; cached per page. */
export function loadFamilies() {
  loading ??= fetch(DATA_URL).then(r => { if (!r.ok) throw Error(`HTTP ${r.status}`); return r.json(); }).then(data => {
    const families = (data.families ?? []).filter(f => FAMILIES[f.id]);
    return families.map(f => {
      const meta = FAMILIES[f.id];
      if (f.stages?.length !== meta.layers.length) throw Error(`${f.id}: the recorded layers do not match their text`);
      return {...f, meta, story: meta.story, layers: meta.layers, question: meta.question, result: meta.result ?? f.result};
    });
  });
  loading.catch(() => { loading = null; });
  return loading;
}

// Layer diagrams, adapted from the walkthrough. Each returns SVG markup and a caption.
const svg = (body, label) => `<svg viewBox="0 0 620 230" role="img" aria-label="${esc(label)}">${body}</svg>`;
const box = (x, y, w, h, t, on = false) => `<rect class="base" x="${x}" y="${y}" width="${w}" height="${h}"/><rect class="node${on ? ' on' : ''}" x="${x}" y="${y}" width="${w}" height="${h}"/><text x="${x + w / 2}" y="${y + h / 2 + 5}" text-anchor="middle">${esc(t)}</text>`;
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
        body = label(30, 24, s === 4 ? 'The choice that was found' : 'The lost blocks are fixed; the others are to choose');
        rows.forEach((r, i) => { body += label(30, 66 + i * 43, `block ${i}`) + box(180, 43 + i * 43, 56, 34, r[0], i >= 2) + box(244, 43 + i * 43, 56, 34, r[1], i >= 2) + label(340, 66 + i * 43, i < 2 ? 'lost' : s === 4 ? 'read' : 'free choice'); });
        caption = 'Each column recovers one lost value. A block that serves both columns is read once.';
      } else if (s === 1) {
        const rows = f.stages[1].table.rows;
        body = label(26, 24, 'Different effects stay apart');
        rows.slice(0, 4).forEach((r, i) => { body += box(26, 42 + i * 42, 145, 32, JSON.stringify(r[0]), i === 0) + wire(172, 58 + i * 42, 210, 58 + i * 42) + box(210, 42 + i * 42, 120, 32, `cost ${r[1]}`) + box(354, 42 + i * 42, 150, 32, `target ${r[2]}`, i === 0); });
        caption = 'Four of the 16 effects, each with its lowest cost in an ordinary group and in the group with the lost block.';
      } else {
        const at = [[310, 38], [155, 107], [465, 107], [70, 182], [225, 182], [390, 182], [545, 182]];
        [[0, 1], [0, 2], [1, 3], [1, 4], [2, 5], [2, 6]].forEach(([a, b]) => { body += wire(...at[a], ...at[b], (a === 0 && b === 1) || (a === 1 && b === 3)); });
        at.forEach(([x, y], i) => { body += box(x - 48, y - 17, 96, 34, `[0,0] · ${[2, 2, 0, 2, 0, 0, 0][i]}`, i === 0 || i === 1 || i === 3); });
        caption = 'Four groups at the bottom, combined in two layers. Each box adds the costs below it: 2 + 0 = 2.';
      }
    } else if (f.id === 'repair') {
      if (s === 2 || s === 3) {
        body = label(28, 25, 'The data capacities allow 1 repair');
        [0, 2, 4].forEach((extra, i) => { body += label(28, 77 + i * 48, `extra ${extra}`) + box(135, 52 + i * 48, 125, 34, 'at most 1', true) + wire(261, 69 + i * 48, 335, 69 + i * 48) + box(335, 52 + i * 48, 180, 34, '1 repaired'); });
        caption = 'Extra parity capacity does not help here, because the data capacities are the bottleneck.';
      } else {
        const caps = f.stages[0].fields[0][1], loads = f.stages[4].fields[2][1], max = Math.max(...caps);
        body = label(25, 20, s === 4 ? 'Reads against capacity' : 'Nine capacities');
        caps.forEach((c, i) => {
          const x = 28 + i * 63, h = c / max * 138;
          body += `<rect class="bar" x="${x}" y="${184 - h}" width="39" height="${h}"/>`;
          if (s === 4) body += `<rect class="bar on" x="${x + 8}" y="${184 - loads[i] / max * 138}" width="23" height="${loads[i] / max * 138}"/>`;
          body += label(x + 8, 207, i < 6 ? `D${i}` : ['LP', 'G0', 'G1'][i - 6]) + label(x + 7, 174 - h, c);
        });
        caption = s === 4 ? 'Wide bars show the capacity and narrow bars the reads used.' : 'D0 to D5 hold data, LP is local parity, and G0 and G1 are global parity.';
      }
    } else if (f.id === 'css') {
      const picked = new Set(field(f.stages[4], 'support') ?? f.stages[4].fields[0][1]);
      body = label(20, 22, '72 qubits');
      for (let i = 0; i < 72; i++) {
        const x = 22 + (i % 18) * 32, y = 38 + Math.floor(i / 18) * 29, on = picked.has(i) && s > 0;
        body += `<rect class="node${on ? ' on' : ''}" x="${x}" y="${y}" width="24" height="21"/>`;
        if (on) body += `<text class="small" x="${x + 12}" y="${y + 15}" text-anchor="middle">${i}</text>`;
      }
      body += wire(95, 161, 235, 185, true) + box(240, 166, 165, 35, 'Hz·x = 0', true) + box(423, 166, 172, 35, 'Gx·x ≠ 0', true);
      caption = s === 0 ? 'The first box says that an error x passes every check. The second says that it changes the stored information.' : 'The six numbered qubits form an error that passes every check and changes the stored information.';
    } else if (f.id === 'rules' && f.visual) {
      const v = f.visual, pos = new Map(v.nodes.map((id, i) => [id, [62 + (i % 4) * 153, 38 + Math.floor(i / 4) * 74]]));
      body = '<defs><marker id="how-arrow" viewBox="0 0 10 10" refX="19" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path class="tip" d="M0 0 L10 5 L0 10"/></marker></defs>';
      v.edges.forEach(([p, q]) => { const a = pos.get(p), b = pos.get(q); if (a && b) body += `<path class="wire" marker-end="url(#how-arrow)" d="M${a[0]} ${a[1]} L${b[0]} ${b[1]}"/>`; });
      const hit = new Set(f.stages[4].fields[0][1]);
      v.nodes.forEach(id => { const [x, y] = pos.get(id), on = id === v.vulnerable || (s >= 2 && hit.has(id)); body += `<circle class="base" cx="${x}" cy="${y}" r="20"/><circle class="node${on ? ' on' : ''}" cx="${x}" cy="${y}" r="20"/><text x="${x}" y="${y + 5}" text-anchor="middle">${esc(id)}</text>`; });
      caption = `${v.nodes.length} of the 32 packages. An arrow points to a package that is used. Blue marks ${s < 2 ? 'the vulnerable library' : 'every affected package'}.`;
    } else return '';
    return `<figure class="how-diagram"><div class="how-svg">${svg(body, caption)}</div><figcaption>${esc(caption)}</figcaption></figure>`;
  } catch { return ''; }
}

/** Numbered layer buttons. */
export function stepNav(f, step) {
  return `<ol class="how-steps">${f.layers.map((l, i) => `<li><button type="button" data-how-step="${i}"${i === step ? ' aria-current="step"' : ''}><span>${i + 1}</span>${esc(l.title)}</button></li>`).join('')}</ol>`;
}

/** One layer: title, body, diagram, what it keeps and what remains. */
export function layerPanel(f, step, {withDiagram = true} = {}) {
  const l = f.layers[step];
  return `<div class="how-layer">
    <p class="how-count">Layer ${step + 1} of ${f.layers.length}</p>
    <h3>${esc(l.title)}</h3>
    <p>${esc(l.body)}</p>
    ${withDiagram ? diagram(f, step) : ''}
    <dl class="how-contract">
      <div><dt>Kept</dt><dd>${esc(l.preserved)}</dd></div>
      <div><dt>Still to do</dt><dd>${esc(l.remaining)}</dd></div>
    </dl>
  </div>`;
}

/** The story in three parts. */
export function storyHtml(f, heading = 'h3', {bare = false} = {}) {
  const s = f.story;
  // Bare: the caller already states the question, so skip the headline.
  return `<div class="how-story">
    ${bare ? '' : `<${heading} class="how-headline">${esc(s.title)}</${heading}>`}
    <div class="how-triad">
      <div><h4>The starting problem</h4><p>${esc(s.before)}</p></div>
      <div><h4>What Ergodis keeps</h4><p>${esc(s.change)}</p></div>
      <div><h4>What runs afterwards</h4><p>${esc(s.after)}</p></div>
    </div>
  </div>`;
}

const STYLE = `
.how-body, .how-page { --how-gap: 1rem; }
.how-story p, .how-layer p { max-width: 46rem; }
.how-headline { font-size: var(--c-fs-h3); margin: 0 0 .4rem; }
.how-triad { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: var(--how-gap); margin: .8rem 0; }
.how-triad h4 { margin: 0 0 .25rem; font-size: var(--c-fs-small); color: var(--c-accent); }
.how-triad p { margin: 0; font-size: var(--c-fs-small); color: var(--c-text-2); line-height: 1.6; }
.how-steps { display: flex; flex-wrap: wrap; gap: 0; list-style: none; margin: 1rem 0 .6rem; padding: 0; }
.how-steps button { display: flex; align-items: baseline; gap: .45rem; margin: 0 -1px -1px 0; text-align: left; }
.how-steps button span { opacity: .75; }
.how-steps button[aria-current] { background: var(--c-accent); color: var(--c-accent-ink); }
.how-layer { background: var(--c-surface); padding: clamp(14px, 2vw, 28px); }
.how-count { margin: 0; font-size: var(--c-fs-meta); color: var(--c-muted); }
.how-layer h3 { margin: .15rem 0 .5rem; font-size: var(--c-fs-h3); }
.how-contract { display: grid; grid-template-columns: 1fr 1fr; gap: var(--how-gap); margin: .8rem 0 0; }
.how-contract div { border-top: 1px solid var(--c-border); padding-top: .5rem; }
.how-contract dt { font-size: var(--c-fs-meta); color: var(--c-muted); }
.how-contract dd { margin: .15rem 0 0; font-size: var(--c-fs-small); }
.how-diagram { margin: .8rem 0; }
.how-svg { overflow-x: auto; padding: .5rem 0; }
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
  const link = (step = 0) => `<p class="how-more"><a href="${CHAPTER}#${encodeURIComponent(id)}/${step + 1}">See the data and code of each layer →</a></p>`;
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
    body.innerHTML = `<p>${esc(f.meta.referent)}</p>${storyHtml(f)}<div class="how-stepper"></div>${link(step)}`;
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
