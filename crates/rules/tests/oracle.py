"""Independent bounded shortest paths by Floyd-Warshall, including absent paths.

This oracle does not ground relational rules or use either Rust fixpoint loop.
"""
import json
import random

rng = random.Random(5731)
INF = 2**32 - 1
cases = []
for _ in range(128):
    n = rng.randrange(2, 9)
    facts = [{"relation": "dist", "tuple": [0], "cost": 0}]
    distance = [[0 if x == y else INF for y in range(n)] for x in range(n)]
    for x in range(n):
        for y in range(n):
            if rng.randrange(4) == 0:
                cost = rng.choice([0, 1, 3, 7, INF - 1, INF])
                facts.append({"relation": "edge", "tuple": [x, y], "cost": cost})
                distance[x][y] = min(distance[x][y], cost)
    for k in range(n):
        for x in range(n):
            for y in range(n):
                distance[x][y] = min(distance[x][y], distance[x][k] + distance[k][y], INF)
    cases.append(dict(n=n, facts=facts, distances=distance[0]))
print(json.dumps(cases, separators=(",", ":")))
