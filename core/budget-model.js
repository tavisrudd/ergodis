// Repair batch for the capacity surface: each repair class lists its ways to
// run as [network GB, disk minutes]. Every repair picks one way or is skipped.
export const CLASSES = [
  { name: 'Small object', count: 120, ways: [['Local rebuild', 1, 4], ['Mixed', 3, 2], ['Remote copy', 6, 1]] },
  { name: 'Medium object', count: 80, ways: [['Local rebuild', 2, 6], ['Remote copy', 5, 3]] },
  { name: 'Large object', count: 40, ways: [['Local rebuild', 4, 8], ['Mixed', 9, 4], ['Remote copy', 14, 2]] },
];
export const MAXIMA = [300, 440];
export const STEPS = [6, 8];

export function source() {
  const families = [], owner = [];
  CLASSES.forEach((c, index) => { for (let i = 0; i < c.count; i++) { families.push(c.ways.map(([, net, disk]) => [net, disk])); owner.push(index); } });
  return { input: { dimensions: 2, families, maxima: MAXIMA }, owner };
}

/** Budgets on a grid, x (network) fastest. */
export function budgets() {
  const cells = [];
  for (let y = 0; y <= MAXIMA[1]; y += STEPS[1]) for (let x = 0; x <= MAXIMA[0]; x += STEPS[0]) cells.push([x, y]);
  return cells;
}
export const columns = MAXIMA[0] / STEPS[0] + 1;
export const rows = MAXIMA[1] / STEPS[1] + 1;

/** Per-class counts for each way, the skipped count, and resources used. */
export function summarize(choices, owner) {
  const counts = CLASSES.map(c => ({ ways: c.ways.map(() => 0), skipped: 0 }));
  const used = [0, 0];
  choices.forEach((choice, job) => {
    const summary = counts[owner[job]];
    if (choice === 0xffffffff) { summary.skipped++; return; }
    summary.ways[choice]++;
    const [, net, disk] = CLASSES[owner[job]].ways[choice];
    used[0] += net; used[1] += disk;
  });
  return { counts, used };
}

export const shade = (value, max) => `color-mix(in oklab, var(--c-accent) ${Math.round(8 + 92 * value / Math.max(1, max))}%, var(--c-surface-2))`;

export function heatmapSvg(answers) {
  const max = Math.max(...answers.map(a => a.scheduled));
  let cells = '';
  answers.forEach((answer, i) => {
    const cx = i % columns, cy = rows - 1 - Math.floor(i / columns);
    cells += `<rect class="cell" data-i="${i}" x="${cx}" y="${cy}" width="1.02" height="1.02" style="fill:${shade(answer.scheduled, max)}"/>`;
  });
  return { max, svg: `<svg viewBox="0 0 ${columns} ${rows}" preserveAspectRatio="none" style="aspect-ratio:${columns}/${rows}">${cells}<rect class="mark" width="1" height="1" visibility="hidden"/></svg>` };
}
