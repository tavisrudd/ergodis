"""Seeded shortest paths via independent Bellman-Ford relaxation."""
import json
import random

rng = random.Random(0xC1194)
cases = []
for case_id in range(24):
    n = rng.randrange(5, 9)
    edges = []
    # A guaranteed route forces strict improvements from the expensive duplicate
    # seed rows; the zero cycle tests termination without changing minima.
    for node in range(n - 1):
        edges.append([node, node + 1, rng.randrange(1, n)])
    edges.extend([[1, 2, 0], [2, 1, 0]])
    for _ in range(2 * n):
        edges.append([rng.randrange(n), rng.randrange(n), rng.randrange(n)])
    seeds = [[0, 40 + case_id], [0, 20 + case_id], [n - 1, 30 + case_id]]
    if case_id % 2 == 0:
        seeds.append([n - 1, 5 + case_id])

    distance = [None] * n
    for node, cost in seeds:
        if distance[node] is None or cost < distance[node]:
            distance[node] = cost
    # Relax each directed edge until a full pass makes no change. Costs are
    # nonnegative, so n-1 passes suffice even with zero-weight cycles.
    for _ in range(n - 1):
        changed = False
        for source, target, weight in edges:
            if distance[source] is None:
                continue
            candidate = distance[source] + weight
            if distance[target] is None or candidate < distance[target]:
                distance[target] = candidate
                changed = True
        if not changed:
            break
    cases.append(
        {
            "seed": case_id,
            "n": n,
            "seeds": seeds,
            "edges": edges,
            "distances": distance,
        }
    )

print(json.dumps(cases, separators=(",", ":")))
