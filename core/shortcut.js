import { CampaignSessionClient } from './session-client.js';
import { RepairClient } from './repair-model.js';
import { CHECK_BUDGET, KINDS, LABELS, LOST_BLOCK, PLANS, RACKS, SHORTCUTS, campaignSpec, compositionRequest, fragment, replay } from './shortcut-model.js';

const $ = id => document.getElementById(id);
const segment = r => r < 8 ? 'k-block' : r < 12 ? 'k-neighbour' : 'k-global';
// Spacers separate the lost block, neighbour and global segments.
const strip = bits => `<span class="strip">${bits.map((bit, r) => `${r === 8 || r === 12 ? '<b></b>' : ''}<i class="${segment(r)}" data-on="${bit}"></i>`).join('')}</span>`;
const plural = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;
const describe = reads => reads.map(({ rack, kind }) => `${KINDS[kind].name.toLowerCase()} on rack ${rack + 1}`).join(', ');

function renderStripe(reads = []) {
  const read = new Set(reads.map(({ rack, kind }) => `${rack}:${kind}`));
  $('stripe').innerHTML = Array.from({ length: RACKS }, (_, rack) => `<div class="rack"><h3>Rack ${rack + 1}</h3>${KINDS.map((k, kind) => `<div class="frag" data-read="${read.has(`${rack}:${kind}`)}"><span>${k.key}</span>${strip(fragment(rack, kind))}</div>`).join('')}</div>`).join('');
}

function planProof(plan) {
  return `<div class="xor">${plan.reads.map(({ rack, kind }) => `<span>Rack ${rack + 1}, ${KINDS[kind].name.toLowerCase()}</span>${strip(fragment(rack, kind))}`).join('')}
    <span class="rule"></span><span>XOR of the reads</span>${strip(plan.xor)}<span>Required</span>${strip([...LOST_BLOCK, 0, 0, 0, 0, 0])}</div>`;
}

function compare(shortcutCost, best) {
  const width = cost => `${Math.max(8, 100 * cost / Math.max(shortcutCost, best))}%`;
  return `<div class="usage compare">
    <div><span>Best plan the shortcut keeps: <strong>${plural(shortcutCost, 'read')}</strong></span><span class="bar"><span class="${shortcutCost > best ? 'worse' : ''}" style="width:${width(shortcutCost)}"></span></span></div>
    <div><span>True minimum: <strong>${plural(best, 'read')}</strong></span><span class="bar"><span style="width:${width(best)}"></span></span></div></div>`;
}

const sessions = new CampaignSessionClient(), composer = new RepairClient();
window.addEventListener('pagehide', () => { sessions.close(); composer.close(); });
renderStripe();

try {
  await sessions.ready();
  const full = (await composer.compose(compositionRequest())).result;
  const optimum = replay(full.local_labels.map(label => label.data));
  if (!optimum.repairs) throw Error('The returned optimum does not replay');
  const cards = [];
  let checkMs = 0;
  for (const shortcut of SHORTCUTS) {
    const id = `shortcut-${shortcut.kind}-${crypto.randomUUID()}`;
    await sessions.create(id, campaignSpec(shortcut.kind));
    const started = performance.now();
    const checked = (await sessions.apply(id, { command: 'Check', budget: CHECK_BUDGET })).response.transition;
    checkMs += performance.now() - started;
    const kept = (await composer.compose(compositionRequest(label => !label.values[shortcut.kind]))).result;
    let body;
    if (checked.outcome === 'Refuted') {
      const counter = replay(checked.snapshot.refutation.choices.map(index => LABELS[index].values));
      if (!counter.repairs) throw Error('The counterexample does not replay');
      body = `<p class="verdict-line"><b class="tag refuted">Refuted</b>The checker found a valid repair this shortcut throws away: ${describe(counter.reads)}.</p>
        ${planProof(counter)}
        ${kept.cost > full.cost
          ? `<p>Trusting the shortcut anyway would still return an answer, with no warning that it is ${(kept.cost / full.cost).toFixed(1)} times as expensive as it needs to be:</p>${compare(kept.cost, full.cost)}`
          : `<p>Here the best plan the shortcut keeps happens to tie the true minimum. The check cannot rely on that: without it, nothing would tell you whether you were lucky.</p>${compare(kept.cost, full.cost)}`}`;
    } else if (checked.outcome === 'Admitted') {
      const solved = (await sessions.apply(id, { command: 'Execute' })).response.transition.snapshot.result;
      const plan = replay(solved.local_labels);
      if (!plan.repairs || solved.coverage !== 'CompleteFiniteProblem') throw Error('The admitted solve did not cover the full problem');
      const retained = solved.retained_labels ** RACKS;
      $('edge-full').textContent = full.transitions_examined.toLocaleString('en-US');
      $('edge-restricted').textContent = Number(solved.transitions).toLocaleString('en-US');
      body = `<p class="verdict-line"><b class="tag admitted">Admitted</b>All ${PLANS.toLocaleString('en-US')} plans checked: no valid repair reads a ${KINDS[shortcut.kind].name.toLowerCase()} fragment.</p>
        <dl class="figures"><div><dt>plans before the shortcut</dt><dd>${PLANS.toLocaleString('en-US')}</dd></div><div><dt>plans after</dt><dd class="accent">${retained.toLocaleString('en-US')}</dd></div><div><dt>cheapest repair, solved in the smaller search</dt><dd>${plural(solved.cost, 'read')}</dd></div></dl>
        <p>The smaller search answers the original problem exactly: ${describe(plan.reads)}, the true minimum.</p>`;
    } else {
      body = `<p class="verdict-line"><b class="tag">Not checked</b>The check did not finish (${checked.outcome}), so the shortcut may not restrict the search.</p>`;
    }
    cards.push(`<article class="check" data-outcome="${checked.outcome}"><h3>${shortcut.title}</h3><p class="why">${shortcut.why}</p>${body}</article>`);
    $('checks').innerHTML = cards.join('');
  }
  $('edge-check').textContent = `${Math.round(checkMs)} ms`;
  renderStripe(optimum.reads);
  $('check-status').textContent = `All three shortcuts checked against every plan in ${Math.round(checkMs)} ms. The stripe above now outlines the cheapest repair: ${describe(optimum.reads)}.`;
  document.documentElement.dataset.ready = 'true';
} catch (error) { $('check-status').textContent = `Could not check the shortcuts: ${error.message}`; }
