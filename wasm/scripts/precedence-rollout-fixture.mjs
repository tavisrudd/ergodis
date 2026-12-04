// Writes the rollout DAGs that the blast-radius page plans, with the most
// depended-on core library vulnerable, as precedence surface inputs for the
// native driver `examples/precedence_surface_driver.rs`: one team at each
// services step of the page, and two or three teams planned together, each
// further team built on the next framework by rank.
//
// usage: node wasm/scripts/precedence-rollout-fixture.mjs [out.json]
import { writeFile } from 'node:fs/promises';
import { dependents, ecosystem, mostDependedOn, PACKAGES, reach } from '../www/blast-model.js';
import { forward, MAXIMA, rollouts, SERVICE_STEPS, surfaceInput, teams } from '../www/rollout-model.js';

const out = process.argv[2] ?? new URL('../tests/fixtures/precedence_rollout.json', import.meta.url);
const registry = ecosystem(PACKAGES);
const reverse = dependents(registry.total, registry.edges);
const offset = forward(registry.total, registry.edges);
const distance = reach(registry.total, reverse, mostDependedOn(registry));
const affected = id => distance[id] >= 0;
const teamList = teams(registry, reverse, 3);
const tasksOf = (count, services) => rollouts(registry, offset, teamList.slice(0, count), services, affected).tasks;
const input = (name, tasks) => ({ name, ...surfaceInput(tasks), maxima: MAXIMA });
const cases = SERVICE_STEPS.map(services => input(`services-${services}`, tasksOf(1, services)));
for (const services of [4, 6, 8, 10, 12]) cases.push(input(`teams-2-services-${services}`, tasksOf(2, services)));
for (const services of [2, 4, 6]) cases.push(input(`teams-3-services-${services}`, tasksOf(3, services)));
const line = value => JSON.stringify(value);
const text = `[\n${cases.map(c => `  {"name": ${line(c.name)}, "maxima": ${line(c.maxima)},\n   "predecessors": ${line(c.predecessors)},\n   "loads": ${line(c.loads)}}`).join(',\n')}\n]\n`;
await writeFile(out, text);
