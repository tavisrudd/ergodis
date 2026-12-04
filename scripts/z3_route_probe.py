#!/usr/bin/env python3
"""Bounded shortest-path potential probe; no cross-engine speed ranking."""
import argparse
import heapq
import json
import subprocess
from pathlib import Path

import datalog_scaling_run as timing
import datalog_z3_run as shared
from provenance import machine_record

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--ergodis', type=Path, required=True)
parser.add_argument('--z3', type=Path, required=True)
parser.add_argument('--work', type=Path, required=True)
parser.add_argument('--output', type=Path, required=True)
args = parser.parse_args()
args.work.mkdir(parents=True, exist_ok=True)
build = json.loads(args.z3.with_suffix('.build.json').read_text())
assert build['binary_sha256'] == shared.sha(args.z3)
assert build['source_sha256'] == shared.sha(shared.ROOT / 'benches/datalog-souffle/z3_route.cpp')
value = {'schema': 'ergodis-z3-route-probe-v1', 'host': machine_record(),
         'cpu_controls_before': shared.cpu_controls(),
         'ergodis': shared.retained(args.ergodis), 'z3_build': build,
         'encoding': 'nonnegative integer potentials on reachable vertices; source distance zero; each edge bounds its destination by source plus weight; maximize the sum; reachability is computed inside the timer without computing any costs',
         'protocol': 'one capability probe per input, CPU 3, process-start timing, no ranking or stable timing interval; Z3 optimizer limit 300 seconds and process limit 305 seconds', 'results': {}}
for nodes in [64, 4096]:
    case = args.work / str(nodes)
    facts = case / 'facts'
    subprocess.run([str(args.ergodis), 'emit', 'route', str(nodes), str(facts)], check=True, capture_output=True)
    links = [tuple(map(int, line.split())) for line in (facts / 'link.facts').read_text().splitlines()]
    sources = list(map(int, (facts / 'source.facts').read_text().split()))
    adjacency = [[] for _ in range(nodes)]
    for origin, destination, weight in links:
        adjacency[origin].append((destination, weight))
    distances, queue = {}, []
    for source in sources:
        distances[source] = 0
        heapq.heappush(queue, (0, source))
    while queue:
        cost, origin = heapq.heappop(queue)
        if distances[origin] != cost:
            continue
        for destination, weight in adjacency[origin]:
            proposed = cost + weight
            if proposed < distances.get(destination, float('inf')):
                distances[destination] = proposed
                heapq.heappush(queue, (proposed, destination))
    row = {'nodes': nodes, 'links': len(links), 'reachable': len(distances),
           'input_sha256': {path.name: shared.sha(path) for path in facts.glob('*.facts')}, 'arms': {}}
    for arm in ['ergodis', 'z3']:
        out = case / arm
        out.mkdir(parents=True, exist_ok=True)
        command = [str(args.ergodis), 'route', str(nodes), str(facts), str(out)] if arm == 'ergodis' else [str(args.z3), str(nodes), str(facts), str(out)]
        sample = timing.timed(command, case / (arm + '.stdout'), 305, '3')
        failure = timing.failure_status(sample)
        if failure:
            if arm == 'z3' and sample['exit'] == 1 and 'incomplete optimum' in sample['stderr']:
                sample['status'] = 'bounded'
            else:
                sample['status'] = failure
                if arm == 'ergodis' or failure == 'error':
                    raise RuntimeError(sample['stderr'])
        else:
            answer = out / 'cost.csv'
            costs = [tuple(map(int, line.split())) for line in answer.read_text().splitlines()]
            assert len(costs) == len(distances) and dict(costs) == distances
            sample.update(status='ok', output_canonical_sha256=shared.base.canonical(answer)[0], output_tuples=len(costs))
        row['arms'][arm] = sample
    value['results'][str(nodes)] = row
    args.output.write_text(json.dumps(value, indent=2, sort_keys=True) + '\n')
    print(nodes, {arm: sample['status'] for arm, sample in row['arms'].items()}, flush=True)
