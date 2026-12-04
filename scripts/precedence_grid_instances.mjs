// Writes the instances of the budget-grid comparison of the precedence
// schedule surface: rollout DAGs of the blast-radius page, with the most
// depended-on core library vulnerable, for one, two and three teams; and
// seeded random and layered precedence DAGs over the same two resource
// dimensions. Every instance asks for the shortest unit-slot schedule under
// each capacity vector from (1, 1) to the maxima.
//
// usage: node scripts/precedence_grid_instances.mjs <out.json>
import { writeFile } from 'node:fs/promises';
import { dependents, ecosystem, mostDependedOn, PACKAGES, reach } from '../wasm/www/blast-model.js';
import { forward, MAXIMA, rollouts, surfaceInput, teams } from '../wasm/www/rollout-model.js';

const out = process.argv[2];
if (!out) throw Error('usage: precedence_grid_instances.mjs <out.json>');

const registry = ecosystem(PACKAGES);
const reverse = dependents(registry.total, registry.edges);
const offset = forward(registry.total, registry.edges);
const distance = reach(registry.total, reverse, mostDependedOn(registry));
const affected = id => distance[id] >= 0;
const teamList = teams(registry, reverse, 3);
const instance = (name, family, input) => ({
  name,
  family,
  maxima: MAXIMA,
  predecessors: input.predecessors,
  loads: input.loads,
});
const rollout = (count, services) => instance(
  `rollout-${count}x${services}`,
  'rollout',
  surfaceInput(rollouts(registry, offset, teamList.slice(0, count), services, affected).tasks),
);

/** xorshift64 on BigInt, seeded; returns integers below `n`. */
function generator(seed) {
  let state = (BigInt(seed) * 0x9E3779B97F4A7C15n | 1n) & 0xFFFFFFFFFFFFFFFFn;
  return n => {
    state ^= (state << 13n) & 0xFFFFFFFFFFFFFFFFn;
    state ^= state >> 7n;
    state ^= (state << 17n) & 0xFFFFFFFFFFFFFFFFn;
    return Number(state % BigInt(n));
  };
}

/** A unit load in one or both dimensions, never neither. */
const loadRow = next => [[1, 0], [0, 1], [1, 1]][next(3)];

/** Each earlier task is a predecessor with probability 1 / `sparsity`. */
function random(tasks, sparsity, seed) {
  const next = generator(seed);
  const predecessors = [], loads = [];
  for (let task = 0; task < tasks; task++) {
    const list = [];
    for (let earlier = 0; earlier < task; earlier++) if (next(sparsity) === 0) list.push(earlier);
    predecessors.push(list);
    loads.push(loadRow(next));
  }
  return instance(`random-${tasks}-${seed}`, 'random', { predecessors, loads });
}

/** `layers` layers of `width` tasks, each after two tasks of the layer before. */
function layered(width, layers, seed) {
  const next = generator(seed);
  const predecessors = [], loads = [];
  for (let layer = 0; layer < layers; layer++) {
    for (let k = 0; k < width; k++) {
      const list = [];
      if (layer) {
        const base = (layer - 1) * width;
        const first = base + next(width);
        let second = base + next(width);
        if (second === first) second = base + (first - base + 1) % width;
        list.push(Math.min(first, second), Math.max(first, second));
      }
      predecessors.push(list);
      loads.push(loadRow(next));
    }
  }
  return instance(`layered-${width}x${layers}-${seed}`, 'layered', { predecessors, loads });
}

const cases = [
  ...[2, 6, 12, 18].map(services => rollout(1, services)),
  ...[8, 10, 12].map(services => rollout(2, services)),
  ...[6, 8, 12].map(services => rollout(3, services)),
  random(30, 5, 13),
  random(40, 10, 3),
  random(48, 8, 11),
  random(56, 10, 12),
  random(60, 12, 11),
  layered(8, 5, 21),
  layered(10, 5, 22),
  layered(12, 5, 21),
];
for (const c of cases) c.tasks = c.predecessors.length;
const line = value => JSON.stringify(value);
const text = `[\n${cases.map(c => `  {"name": ${line(c.name)}, "family": ${line(c.family)}, "tasks": ${c.tasks}, "maxima": ${line(c.maxima)},\n   "predecessors": ${line(c.predecessors)},\n   "loads": ${line(c.loads)}}`).join(',\n')}\n]\n`;
await writeFile(out, text);
