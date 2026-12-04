// The access-audit reduction races: the same Datalog evaluation with and
// without a reduction Evolve proposes from the facts and an independent check
// admits. Both arms run Ergodis's own Rust in the private reduction module
// (the reduction library, the core evaluator and the core derivation
// checker); the page reads the clock around each call and draws the result.
// The two arms run one after the other, each timed from its own start.

import {openReduction, encodeAccess, OP, kindByte, forgeInput} from '/ergodis/demos-assets/evolve/reduction-client.js';

const SVG = 'http://www.w3.org/2000/svg';
const count = n => Number(n).toLocaleString('en-US');
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text !== undefined) e.textContent = text; return e; };
const esc = s => String(s).replace(/[&<>"]/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'}[c]));
const RULES = [
  'member(U, G) :- in_group(U, G)',
  'member(U, G) :- member(U, H), subgroup(H, G)',
  'can_access(U, X) :- member(U, G), role_of(G, R), grants(R, X)',
  'can_access(U, X) :- user_role(U, R), grants(R, X)',
];

let bytes = null;
async function moduleBytes() {
  bytes ??= fetch('/ergodis/reduction-module/reduction.wasm').then(r => {
    if (!r.ok) throw Error('The reduction module is not built; run analysis/ui-site/demos/evolve/build-reduction-module.sh.');
    return r.arrayBuffer();
  });
  return bytes;
}

/** A refusal in words, with names for values. */
export function refusalText(refusal, names) {
  const name = v => names?.[v] ?? `value ${v}`;
  const fact = f => `${f.relation}(${f.tuple.map(name).join(', ')})`;
  switch (refusal.kind) {
    case 'shared': return `In ${RULES[refusal.rule]}, the entity variable also sits at a shared position (${refusal.atom === 0 ? 'the head' : `body atom ${refusal.atom}`}, column ${refusal.column + 1}), so an entity would meet a shared value.`;
    case 'two-entities': return `${RULES[refusal.rule]} joins two entity variables, so one entity's facts would decide another's.`;
    case 'head-drops-entity': return `In ${RULES[refusal.rule]}, the body carries the entity but the head has no entity position, so a shared tuple would depend on an entity.`;
    case 'constant': return `${RULES[refusal.rule]} has a constant at an entity position.`;
    case 'slice': return `${fact(refusal.fact)} holds for ${name(refusal.present)}, and the same fact for ${name(refusal.absent)} does not, so the two accounts do not derive the same rows.`;
    case 'missing-image': return `Carried onto ${name(refusal.member)}, the fact ${fact(refusal.fact)} becomes ${fact(refusal.image)}, which is not a fact.`;
    case 'missing-preimage': return `${fact(refusal.fact)} holds for ${name(refusal.member)} and is the image of no fact of ${name(refusal.representative)}.`;
    case 'map-image': return `The map carries part of the class representative ${name(refusal.representative)}’s cone of groups, roles and grants to ${name(refusal.value)}, which ${name(refusal.member)} cannot reach.`;
    default: return refusal.detail ?? 'A counterexample was returned.';
  }
}

const positionsText = positions => positions.length ? positions.map(([r, c]) => `${r}.${c}`).join(', ') : 'none';

export function reductionRace(variant, opts) {
  const symmetric = variant === 'symmetric';
  return {
    kind: 'reduction', variant, size: 50000, learn: true, ...opts,
    armLabels: {evolved: symmetric ? 'With Evolve: symmetric units' : 'With Evolve: equivalent accounts', baseline: 'Plain evaluation'},
    doneText: 'model certified',
    // Work remaining, as in the other races: derivations the certificate still
    // needs, from the run's total down to none. Both arms share the total, so
    // they share the scale; the axis top is set once the plain run measures it.
    chart: {title: 'Derivations still to make', yScale: 'log', yMax: 1e6, yTicks: [0, 100, 1e4, 1e6], xMin: 0.0005, xMax: opts.cap ?? 4},
    avoidedLabel: 'tuples written by expansion from admitted classes instead of derived',
    async run(rec, signal) {
      const t0 = performance.now();
      const {organisation, source} = await import(this.model ?? '/ergodis/core/access-model.js');
      const org = organisation(this.size);
      const reuse = Boolean(this.prior && this.session?.size === this.size);
      if (!reuse) {
        const {call} = await openReduction(await moduleBytes());
        call(OP.load, encodeAccess(source(org)));
        this.session = {call, size: this.size};
      }
      const {call} = this.session;
      rec.setupMs = performance.now() - t0;
      rec.names = org.names; rec.firstRole = org.firstRole;
      if (signal.aborted) throw new DOMException('Cancelled', 'AbortError');
      const ms = [];
      // Without Evolve: evaluate and certify, then the core check.
      let t = 0;
      const plain = call(OP.evaluate); t += plain.ms / 1000;
      const full = plain.result.derived;
      this.chart.yMax = full; this.chart.yTicks = [0, 100, 1e4, full];
      rec.point('baseline', 0, full, 0);
      rec.point('baseline', t, 0, 0);
      const plainCheck = call(OP.check, kindByte('unreduced')); t += plainCheck.ms / 1000;
      rec.point('baseline', t, 0, 0);
      rec.finish('baseline', t, plainCheck.result.accepted);
      ms.push(['plain evaluation and certificate', plain.ms], ['plain check', plainCheck.ms]);
      await new Promise(resolve => setTimeout(resolve, 0));
      if (signal.aborted) throw new DOMException('Cancelled', 'AbortError');
      // With Evolve: propose, check, evaluate the reduced source, expand, check.
      t = 0;
      rec.point('evolved', 0, full, 0);
      let entities = this.prior?.entities, admitted = this.prior?.admitted, features = this.prior?.features;
      const events = [];
      if (!reuse) {
        const found = call(OP.discoverEntities); t += found.ms / 1000;
        entities = found.result;
        const refused = entities.trials.filter(x => !x.outcome.admitted);
        if (refused.length) events.push({key: 'refuted', kind: 'reduction-refuted', arm: 'evolved', t, y: full, refuted: true, data: {refused: refused.slice(0, 6), total: refused.length, trials: entities.trials.length},
          title: `Refuted: ${count(refused.length)} entity positions`,
          text: `Evolve proposed ${count(entities.trials.length)} sets of entity positions from the rules and facts; the check refuted ${count(refused.length)}, each with a rule that would join or leak an entity.`});
        ms.push(['entity search', found.ms]);
        if (symmetric) {
          // The search admits its best proposal with the cone check itself.
          const s = call(OP.discoverSymmetry); t += s.ms / 1000;
          features = s.result; admitted = s.result.admission;
          if (!admitted) throw Error('No symmetric proposal was admitted');
          ms.push(['symmetry search and admission', s.ms]);
        } else {
          const a = call(OP.admitEquivalent); t += a.ms / 1000;
          admitted = a.result;
          ms.push(['admission', a.ms]);
        }
        rec.point('evolved', t, full, 0);
        events.push({key: 'admitted', kind: symmetric ? 'reduction-symmetry' : 'reduction-classes', arm: 'evolved', t, y: full, data: {admitted, positions: entities.best, features},
          title: symmetric ? `Proved: ${count(admitted.classes)} symmetric units` : `Proved: ${count(admitted.classes)} classes of accounts`,
          text: symmetric
            ? `Proved safe: ${count(admitted.entities)} accounts fall into ${count(admitted.classes)} classes whose members are the same as their representative after renaming groups, each map checked on the account’s cone of groups, roles and grants.`
            : `Proved safe: ${count(admitted.entities)} accounts fall into ${count(admitted.classes)} classes of accounts with the same memberships and roles, so each class derives its representative’s rows.`});
      }
      const reduced = call(OP.evaluateReduced, kindByte(variant)); t += reduced.ms / 1000;
      const avoided = full - reduced.result.evaluation.derived;
      rec.point('evolved', t, avoided, avoided);
      const expanded = call(OP.expand, kindByte(variant)); t += expanded.ms / 1000;
      rec.point('evolved', t, 0, avoided);
      const checked = call(OP.check, kindByte(variant)); t += checked.ms / 1000;
      rec.point('evolved', t, 0, avoided);
      rec.finish('evolved', t, checked.result.accepted && checked.result.parity === true);
      ms.push(['reduced evaluation', reduced.ms], ['expansion', expanded.ms], ['expanded check', checked.ms]);
      // A proposal that must fail, checked beside the race and outside its time:
      // the model's own example, or a database administrator placed in an
      // ordinary squad member's class.
      if (!reuse) {
        const ig = org.relations.in_group, n = ig.length / 2, names = org.names;
        let pair = org.forge ? [org.forge.companion, org.forge.member] : null;
        if (!pair) {
          const database = new Set(names.flatMap((x, v) => x === 'team-database' || x.startsWith('squad-database-') ? [v] : []));
          const squadRow = Array.from({length: n}, (_, i) => i).find(i => names[ig[2 * i + 1]].startsWith('squad-'));
          const dbaRow = Array.from({length: n}, (_, i) => i).find(i => database.has(ig[2 * i + 1]));
          if (squadRow !== undefined && dbaRow !== undefined) pair = [ig[2 * squadRow], ig[2 * dbaRow]];
        }
        if (pair) {
          const [companion, member] = pair;
          const forged = call(OP.forge, forgeInput(variant, companion, member)).result;
          if (forged.refused) events.push({key: 'forged', kind: 'reduction-forged', arm: 'evolved', t: events.at(-1).t + 1e-6, y: full, refuted: true,
            data: {refusal: forged.refusal, companion, member},
            title: `Refuted: ${names[member]} with ${names[companion]}`,
            text: `Checked beside the race, outside its time: ${org.forge?.text ?? 'placing a database administrator in an ordinary squad member’s class'} is refused. ${refusalText(forged.refusal, names)}`});
        }
      }
      for (const e of events) rec.event(e);
      return {kind: 'datalog-reduction', variant, size: this.size, reuse, entities, admitted, features, phases: ms,
        plain: {seconds: rec.arms.baseline.finish.t, derived: full, check: plainCheck.result},
        evolved: {seconds: t, reduced_derived: reduced.result.evaluation.derived, reduced_facts: reduced.result.reduced_facts, expanded: expanded.result, check: checked.result}};
    },
    summarise(raw) {
      const ok = raw.evolved.check.accepted && raw.evolved.check.parity === true;
      const refused = raw.entities.trials.filter(x => !x.outcome.admitted).length;
      return {
        arms: {evolved: {t: raw.evolved.seconds, done: ok}, baseline: {t: raw.plain.seconds, done: raw.plain.check.accepted}},
        payoffTail: `${raw.reuse ? 'This run reused the admitted reduction without searching or checking again. ' : ''}The reduced evaluation derived ${count(raw.evolved.reduced_derived)} tuples instead of ${count(raw.plain.derived)}; the expansion wrote all ${count(raw.evolved.expanded.derivations)} derivations over the original facts, and the core checker accepted both certificates with the same relations. Verification is unchanged, so it bounds the speed-up.`,
        shortcuts: raw.reuse ? null : {proposed: raw.entities.trials.length, refuted: refused, safe: raw.entities.trials.length - refused, used: 1},
      };
    },
    certificates() { return 2; },
    async verify(raw) {
      const {call} = this.session;
      const plain = call(OP.check, kindByte('unreduced')).result, reduced = call(OP.check, kindByte(raw.variant)).result;
      if (!plain.accepted || !reduced.accepted || reduced.parity !== true) throw Error('a certificate was not accepted with parity');
      return {plain, reduced};
    },
    claims(raw, result) {
      const rows = (result?.reduced ?? raw.evolved.check).relations;
      return ['Both certificates were accepted by the core derivation checker over the original rules and facts.',
        `They establish the same relations: ${count(rows[5])} membership rows and ${count(rows[6])} access rows.`];
    },
  };
}

function svgRoot(w, h, label) {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', `0 0 ${w} ${h}`); svg.setAttribute('role', 'img'); svg.setAttribute('aria-label', label);
  const node = (name, attrs, text) => { const e = document.createElementNS(SVG, name); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); if (text !== undefined) e.textContent = text; svg.append(e); return e; };
  return {svg, node};
}

/** The first accounts as a grid, shaded by class; representatives marked. */
function classGrid(grid) {
  const n = grid.class.length, cols = 32, cell = 10, rows = Math.ceil(n / cols);
  const {svg, node} = svgRoot(cols * cell + 4, rows * cell + 4, `The first ${n} accounts shaded by class; dots mark class representatives`);
  const classes = [...new Set(grid.class.filter(c => c !== 4294967295))];
  const shade = new Map(classes.map((c, k) => [c, k]));
  grid.class.forEach((c, i) => {
    if (c === 4294967295) return;
    const x = 2 + (i % cols) * cell, y = 2 + Math.floor(i / cols) * cell, k = shade.get(c);
    node('rect', {x: x + .5, y: y + .5, width: cell - 1, height: cell - 1, class: 'qubit', 'fill-opacity': (0.25 + 0.75 * ((k * 7) % 13) / 12).toFixed(2)});
    if (grid.representative[i]) node('circle', {cx: x + cell / 2, cy: y + cell / 2, r: cell * .28, class: 'rep'});
  });
  return svg;
}

/** A member's value map: the representative's groups on the left, the
 * member's on the right, joined by the map. */
function mapPicture(pairs, names) {
  const shown = pairs.slice(0, 10), rowH = 22, w = 380, h = shown.length * rowH + 30;
  const {svg, node} = svgRoot(w, h, 'The value map from the representative’s groups to the member’s');
  node('text', {x: 8, y: 14, class: 'pane-tick'}, 'representative');
  node('text', {x: w - 8, y: 14, 'text-anchor': 'end', class: 'pane-tick'}, 'member');
  shown.forEach(([from, to], i) => {
    const y = 30 + i * rowH;
    node('text', {x: 8, y, class: 'pane-label'}, names[from] ?? from);
    node('text', {x: w - 8, y, 'text-anchor': 'end', class: 'pane-label'}, names[to] ?? to);
    node('line', {x1: 150, y1: y - 4, x2: w - 150, y2: y - 4, class: 'bound-edge'});
  });
  return svg;
}

/** Fill the pane content for a reduction event. */
export function reductionPane(content, e, rec) {
  const names = rec.names ?? [];
  const name = v => names[v] ?? v;
  if (e.kind === 'reduction-refuted') {
    const {refused, total, trials} = e.data;
    content.title = `Refuted: ${count(total)} of ${count(trials)} entity positions`;
    content.removed = 'nothing: refuted proposals are never used';
    content.equation = `Π = ${esc(positionsText(refused[0].positions))}<span class="eq-note">one refused proposal: the argument positions that would hold the entity</span>`;
    content.text = [refusalText(refused[0].outcome.refusal, names)];
    const list = el('ul', 'lineage');
    for (const x of refused) { const li = el('li', 'refuted'); li.append(el('span', 'lineage-eq', `Π = ${positionsText(x.positions)}`), ' ', el('span', 'lineage-note', refusalText(x.outcome.refusal, names))); list.append(li); }
    content.after = [el('h3', 'pane-sub', `Refused proposals (first ${refused.length})`), list];
    content.certificate = {none: 'No certificate: a refuted proposal is never used. The rule is the reason.'};
  } else if (e.kind === 'reduction-classes') {
    const {admitted, positions} = e.data;
    content.title = `${count(admitted.entities)} accounts, ${count(admitted.classes)} classes`;
    content.removed = `${count(admitted.entities - admitted.classes)} accounts evaluated through their representative`;
    content.equation = `member(u′, g) ⇔ member(u, g), can_access(u′, x) ⇔ can_access(u, x) for every u′ ≡ u<span class="eq-note">entity positions ${esc(positionsText(positions))}; u ≡ u′ when their memberships and roles agree</span>`;
    content.picture = classGrid(admitted.grid);
    content.caption = `The first ${count(admitted.grid.class.length)} accounts, shaded by class; a dot marks a class representative, whose facts alone are evaluated.`;
    content.text = ['The check proved two things: no rule joins two accounts or lets one meet a shared value, and every account in a class has exactly its representative’s memberships and roles. The evaluator runs on the representatives; the expansion copies each derivation to the other members and the core checker verifies the result.'];
    content.certificate = {none: 'Certificate: the expanded derivation certificate over the original facts (in See the proof).'};
  } else if (e.kind === 'reduction-symmetry') {
    const {admitted, features} = e.data, example = admitted.largest.find(c => c.mapped?.pairs.length);
    content.title = `${count(admitted.entities)} accounts, ${count(admitted.classes)} symmetric units`;
    content.removed = `${count(admitted.entities - admitted.classes)} accounts evaluated through a renamed representative`;
    if (example) {
      const shown = example.mapped.pairs.slice(0, 3).map(([a, b]) => `${esc(name(a))} ↦ ${esc(name(b))}`).join(', ');
      content.equation = `slice(u′) = τ(slice(u)), τ: ${shown}${example.mapped.pairs.length > 3 ? ', …' : ''}<span class="eq-note">u = ${esc(name(example.representative))}, u′ = ${esc(name(example.mapped.member))}; ${count(admitted.classes)} classes for ${count(admitted.entities)} accounts</span>`;
      content.picture = mapPicture(example.mapped.pairs, names);
      content.caption = `The map τ for one member of the largest class (${count(example.size)} accounts): every group, role and grant the representative can reach has an image the member reaches, and back.`;
    }
    const renamed = example?.mapped.pairs.some(([a, b]) => a !== b && a >= rec.firstRole);
    content.text = [...(renamed ? ['This map renames roles and systems as well as groups: the two accounts have the same structure of access, and the check covers every value either can reach.'] : []), `Evolve chose the proposer’s features (depth ${features?.best?.depth ?? '?'}, fixed positions ${features?.best?.fixed ?? 0}) by the class count they admit. The check proved, member by member, that τ is a bijection of the cone values carrying the representative’s memberships and cone facts onto the member’s in both directions.`];
    content.after = [el('h3', 'pane-sub', 'Classes of the first accounts'), classGrid(admitted.grid)];
    content.certificate = {none: 'Certificate: the expanded derivation certificate over the original facts (in See the proof).'};
  } else if (e.kind === 'reduction-forged') {
    const {refusal, companion, member} = e.data;
    content.title = `Refuted: ${name(member)} in ${name(companion)}’s class`;
    content.removed = 'nothing: it was never used';
    content.text = [refusalText(refusal, names)];
    const fact = refusal.image ?? refusal.fact;
    if (fact) content.equation = `<mark>${esc(fact.relation)}(${fact.tuple.map(v => esc(name(v))).join(', ')})</mark><span class="eq-note">${refusal.image ? 'the image that is not a fact' : 'the fact present for one account and absent for the other'}</span>`;
    content.certificate = {none: 'No certificate: a refuted proposal is never used. The counterexample is the reason.'};
  }
  return content;
}
