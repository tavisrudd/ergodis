// Recheck carried receipts and choose one expressible subset for both learned arms.
import {sha256} from './vendor/noble-hashes/sha2.js';
import {admitBound} from './capacity-reduction.mjs';
import {admitCover} from './cover-theorems.mjs';
import {admitStructure} from './structural-discovery.mjs';

const encoder = new TextEncoder();
export const hashBytes = bytes => Array.from(sha256(bytes), x => x.toString(16).padStart(2, '0')).join('');
export const hashValue = value => hashBytes(encoder.encode(JSON.stringify(value)));

export function fleetDomain(input, target, steps) {
  if (input.kind !== 'resource-allocation' || input.capacities.length !== 3 ||
      !Number.isInteger(steps) || steps < 3 || steps > 33 ||
      !Number.isInteger(target) || target < 0 || target > input.families.length) throw Error('Unsupported fleet query domain');
  const model = structuredClone(input);
  model.query = {target, mode: 'evaluate'};
  const axis = b => [...new Set(Array.from({length: steps}, (_, i) => Math.round(Math.min(0xffffffff, Math.max(8, 2 * b)) * i / (steps - 1))))];
  const x = axis(model.capacities[0]), y = axis(model.capacities[1]);
  const queries = x.flatMap(a => y.map(b => [a, b, model.capacities[2]]));
  return {model, target, queries, grid: {x, y, fixed: model.capacities[2]}, maxima: queries.at(-1), spec: hashValue({model, target, x, y})};
}

export function admitFleetKnowledge(model, target, spec, prior) {
  if (!prior || prior.spec_sha256 !== spec || !Array.isArray(prior.live_evidence) || prior.live_evidence.length > 4096) throw Error('Learned reductions do not match this fleet domain');
  const omitted = [], bounds = [], rules = [];
  let structure = null, reduced = null;
  function open(receipt) {
    const {sha256: digest, ...body} = receipt;
    if (body.spec_sha256 !== spec || hashValue(body) !== digest) throw Error('Retained proof digest or specification mismatch');
    return {body: JSON.stringify(body), sha256: digest};
  }
  if (prior.structure_evidence) {
    const wire = open(prior.structure_evidence);
    try {
      reduced = admitStructure({families: model.families, dimensions: model.capacities.length, readout: 'max-cardinality'}, prior.structure_evidence.proposal);
      structure = wire;
    } catch (error) {
      omitted.push({receipt_sha256: wire.sha256, reason: error.message});
    }
  }
  const source = {...model, families: reduced?.families ?? model.families};
  const active = prior.bound_compilation?.active_evidence;
  const selected = Array.isArray(active) && active.length ? new Set(active) : null;
  for (const receipt of prior.live_evidence) {
    const wire = open(receipt);
    if (selected && !selected.has(wire.sha256)) continue;
    try {
      if (bounds.length >= 64) throw Error('Compiled rule budget');
      if (receipt.role !== 'original-job-count-upper-bound' || receipt.target !== target) throw Error('Unsupported proof role or target');
      const proposal = receipt.proposal;
      const cover = proposal?.kind === 'partition-resource-cover.v1';
      if (!cover && (!proposal || !Array.isArray(proposal.weights) || proposal.kind)) throw Error('Reduction is outside the fleet kernel language');
      const rule = cover ? admitCover(source, proposal) : admitBound(source, target, proposal);
      rules.push({proposal, sha256: wire.sha256, upper: capacities => rule.upper(capacities)});
      bounds.push(wire);
    } catch (error) {
      omitted.push({receipt_sha256: wire.sha256, reason: error.message});
    }
  }
  return {bounds, structure, rules, omitted, families: source.families, lift: reduced?.lift ?? model.families.map(f => f.map((_, i) => i))};
}

export function replayFleetWitness(model, capacities, answer) {
  if (answer.status !== 'complete') return;
  if (!Array.isArray(answer.witness) || answer.witness.length !== answer.scheduled) throw Error('Kernel witness cardinality');
  const used = new Set(), total = capacities.map(() => 0);
  for (const [family, option] of answer.witness) {
    const loads = model.families[family]?.[option];
    if (!loads || used.has(family)) throw Error('Kernel witness original coordinates');
    used.add(family);
    loads.forEach((load, r) => { total[r] += load; });
  }
  if (total.some((load, r) => load > capacities[r])) throw Error('Kernel witness exceeds source capacity');
}
