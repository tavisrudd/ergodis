// Shortcuts that Ergodis proposes itself: one read off the stripe's structure,
// the others chosen by its proposer from the outcomes of earlier checks. Every
// proposal goes through the same check as a shortcut that a person states.
import initCore, { proposeEvolutionJson } from '/ergodis/core/pkg/ergodis_wasm.js';
import { CHECK_BUDGET, KINDS, LABELS, LOST_BLOCK, PLANS, RACKS, campaignSpec, fragment, replay } from '/ergodis/core/shortcut-model.js';

const REFUTED_SCORE = -1_000_000;
const digest = async text => Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text))));
const plansWithout = kind => LABELS.filter(label => !label.values[kind]).length ** RACKS;

/** The kind of fragment that no repair can contain, because on every rack it
 * sets a bit that must be zero and that no other fragment touches. */
export function uselessKind() {
  const columns = Array.from({ length: RACKS }, (_, rack) => KINDS.map((_, kind) => fragment(rack, kind)));
  const target = [...LOST_BLOCK, ...Array(columns[0][0].length - LOST_BLOCK.length).fill(0)];
  return KINDS.findIndex((_, kind) => columns.every((own, rack) => target.some((bit, row) => !bit && own[kind][row]
    && columns.every((others, r) => others.every((bits, k) => (r === rack && k === kind) || !bits[row])))));
}

/** Propose and check shortcuts until every kind of fragment has been tried.
 * `onStep` receives each checked proposal: its kind, where it came from
 * (`structure`, `given` or `proposed`), whether it is safe, and otherwise a
 * valid repair that it would lose. */
export async function proposeShortcuts(sessions, onStep) {
  const [source] = await Promise.all([fetch(import.meta.url).then(r => r.text()), initCore()]);
  const generator = await digest(source), run = await digest(crypto.randomUUID());
  const observations = [], tried = new Set();
  const found = uselessKind();
  if (found < 0) throw Error('the stripe shows no useless fragment');
  // The proposer starts from “skip global parity”, which this page supplies.
  const queue = [{ kind: found, from: 'structure' }, { kind: 2, from: 'given' }];
  while (queue.length) {
    const { kind, from, parent } = queue.shift();
    if (tried.has(kind)) continue;
    tried.add(kind);
    const spec = campaignSpec(kind);
    if (from !== 'given') spec.initial_candidate.parameter_origin = { kind: from === 'structure' ? 'Generated' : 'Evolved', parents: parent ? [parent] : [], generator, run };
    const id = `proposal-${kind}-${crypto.randomUUID()}`;
    await sessions.create(id, spec);
    const check = (await sessions.apply(id, { command: 'Check', budget: CHECK_BUDGET })).response.transition;
    if (check.outcome !== 'Admitted' && check.outcome !== 'Refuted') throw Error(`the check of “skip ${KINDS[kind].key}” did not finish`);
    const safe = check.outcome === 'Admitted';
    const lost = safe ? null : replay(check.snapshot.refutation.choices.map(index => LABELS[index].values));
    if (lost && !(lost.repairs && lost.reads.some(r => r.kind === kind))) throw Error('a lost repair does not replay');
    observations.push({ point: [kind], score: safe ? PLANS - plansWithout(kind) : REFUTED_SCORE });
    await onStep({ kind, from, safe, lost, plans: plansWithout(kind) });
    if (from === 'structure') continue;
    const { proposals } = JSON.parse(proposeEvolutionJson(JSON.stringify({ bounds: [KINDS.length - 1], observations, beam: 3 })));
    for (const [next] of proposals) if (!tried.has(next)) queue.push({ kind: next, from: 'proposed', parent: check.snapshot.candidate });
  }
  if (tried.size !== KINDS.length) throw Error('some fragments were never tried');
}
