// A four-rack stripe for the shortcut check. Each rack holds four fragments:
// two local parities and a global parity over the stripe's eight bits, and a
// parity of a neighbouring stripe. Reading a global parity also contributes
// to one shared global-check bit, so global parities can only be read in
// pairs; a neighbouring parity contributes only to its own rack's bit.
// Rows: 0-7 the lost block, 8-11 one neighbour bit per rack, 12 global check.
export const RACKS = 4;
export const KINDS = [
  { key: 'L1', name: 'Local parity 1' },
  { key: 'L2', name: 'Local parity 2' },
  { key: 'G', name: 'Global parity' },
  { key: 'N', name: 'Neighbour-stripe parity' },
];
const LOCAL = [
  [[1, 0, 0, 0, 0, 0, 1, 0], [0, 0, 1, 0, 1, 0, 0, 0]],
  [[0, 0, 0, 1, 0, 1, 0, 0], [0, 1, 0, 0, 0, 0, 1, 1]],
  [[0, 1, 0, 0, 0, 1, 1, 0], [1, 0, 0, 0, 0, 1, 0, 0]],
  [[1, 0, 0, 1, 0, 1, 0, 0], [1, 0, 1, 0, 0, 0, 0, 1]],
];
const GLOBAL = [[1, 0, 1, 0, 1, 0, 1, 0], [0, 0, 0, 0, 1, 1, 1, 0], [0, 1, 1, 1, 0, 1, 1, 0], [1, 1, 1, 1, 0, 0, 1, 0]];
export const LOST_BLOCK = [1, 1, 1, 1, 1, 1, 0, 0];
const ROWS = 13;

/** The 13-bit contribution of one fragment. */
export function fragment(rack, kind) {
  const bits = Array(ROWS).fill(0);
  if (kind < 2) LOCAL[rack][kind].forEach((bit, r) => { bits[r] = bit; });
  if (kind === 2) { GLOBAL[rack].forEach((bit, r) => { bits[r] = bit; }); bits[12] = 1; }
  if (kind === 3) bits[8 + rack] = 1;
  return bits;
}
const target = [...LOST_BLOCK, 0, 0, 0, 0, 0];

// Every read choice for one rack, in canonical lexicographic order.
export const LABELS = Array.from({ length: 16 }, (_, i) => {
  const values = [3, 2, 1, 0].map(shift => (i >> shift) & 1);
  return { values, cost: values.reduce((a, b) => a + b, 0) };
});
const blocks = Array.from({ length: RACKS }, (_, rack) => {
  const columns = KINDS.map((_, kind) => fragment(rack, kind));
  return Array.from({ length: ROWS }, (_, r) => columns.map(column => column[r])).flat();
});
export const PLANS = LABELS.length ** RACKS;

export const SHORTCUTS = [
  { kind: 2, title: 'Never read global parity', why: 'The textbook rule for locally repairable codes: repair from local parities and keep global parity for emergencies.' },
  { kind: 1, title: 'Never read the second local parity', why: 'One local parity per rack should be enough; the second looks redundant.' },
  { kind: 3, title: 'Never read neighbour-stripe parity', why: 'Those fragments protect a different stripe, so they should never help rebuild this one.' },
];

const origin = (generator, run) => ({ kind: 'Human', parents: [], generator: Array(32).fill(generator), run: Array(32).fill(run) });
export const CHECK_BUDGET = { max_assignments: PLANS, max_cell_updates: 50_000_000 };
export function campaignSpec(kind) {
  return {
    schema: 1,
    problem: { inner_rows: KINDS.length, inner_cols: 1, output_rows: ROWS, labels: LABELS, blocks, target },
    initial_candidate: { parameters: { coordinate: kind, value: 0 }, theorem_origin: origin(163, 180), parameter_origin: origin(197, 214) },
    mode: 'ProofGenerating',
    limits: { max_events: 8, max_check_assignments: PLANS, max_check_cell_updates: CHECK_BUDGET.max_cell_updates, max_executions: 2 },
  };
}

/** Composition request over the read choices `keep` allows. */
export function compositionRequest(keep = () => true) {
  return {
    prime: 2,
    inner: { rows: KINDS.length, cols: 1, entries: LABELS.filter(keep).map(({ values, cost }) => ({ label: { rows: KINDS.length, cols: 1, data: values }, cost })) },
    outer_blocks: blocks.map(data => ({ rows: ROWS, cols: KINDS.length, data })),
    target: { rows: ROWS, cols: 1, data: target },
  };
}

/** Reads of a plan given one read-choice vector per rack, and its replay. */
export function replay(choices) {
  const xor = Array(ROWS).fill(0), reads = [];
  choices.forEach((values, rack) => values.forEach((read, kind) => {
    if (!read) return;
    reads.push({ rack, kind });
    fragment(rack, kind).forEach((bit, r) => { xor[r] ^= bit; });
  }));
  return { reads, xor, repairs: xor.every((bit, r) => bit === target[r]) };
}
