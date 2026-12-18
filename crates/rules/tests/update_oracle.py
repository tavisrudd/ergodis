"""Independent dynamic shortest-path corpus, using all-pairs Floyd-Warshall.

Each replacement changes the aggregate fact at one tuple. Dist facts are starting
costs, so removing all origins leaves every distance infinite even in a cycle.
A replacement that gives some path a cost of INF or more is marked refused and
is not applied; its distances are the ones held before it.
"""
import json
import random

rng = random.Random(6141)
INF = 2**32 - 1
ABSENT = 2**64


def readout(n, facts):
    edges = [[0 if i == j else ABSENT for j in range(n)] for i in range(n)]
    origins = [ABSENT] * n
    for fact in facts:
        if fact["relation"] == "edge":
            x, y = fact["tuple"]
            edges[x][y] = min(edges[x][y], fact["cost"])
        else:
            x = fact["tuple"][0]
            origins[x] = min(origins[x], fact["cost"])
    for k in range(n):
        for i in range(n):
            for j in range(n):
                edges[i][j] = min(edges[i][j], edges[i][k] + edges[k][j])
    exact = [min(origins[i] + edges[i][j] for i in range(n)) for j in range(n)]
    if any(INF <= d < ABSENT for d in exact):
        return None
    return [min(INF, d) for d in exact]


cases = []
while len(cases) < 32:
    n = rng.randrange(2, 9)
    facts = [dict(relation="dist", tuple=[0], cost=0)]
    for i in range(n):
        for j in range(n):
            if rng.randrange(3) == 0:
                facts.append(dict(relation="edge", tuple=[i, j], cost=rng.choice([0, 1, 7, INF - 1])))
    # Duplicate source facts exercise aggregate replacement, not list-index edits.
    facts += [dict(relation="edge", tuple=[0, 1], cost=7),
              dict(relation="edge", tuple=[0, 1], cost=3)]
    distances = readout(n, facts)
    if distances is None:
        continue
    case = dict(n=n, facts=facts.copy(), distances=distances, updates=[])
    for step in range(16):
        relation = "dist" if step % 4 == 0 else "edge"
        coordinate = [rng.randrange(n)] if relation == "dist" else [rng.randrange(n), rng.randrange(n)]
        old = min([f["cost"] for f in facts if f["relation"] == relation and f["tuple"] == coordinate] or [INF])
        new = rng.choice([0, 1, 3, 7, INF - 1, INF])
        changed = [f for f in facts if f["relation"] != relation or f["tuple"] != coordinate]
        if new != INF:
            changed.append(dict(relation=relation, tuple=coordinate, cost=new))
        updated = readout(n, changed)
        refused = updated is None
        if not refused:
            facts, distances = changed, updated
        case["updates"].append(dict(relation=relation, tuple=coordinate, old=old, new=new,
                                    refused=refused, distances=distances))
    cases.append(case)
print(json.dumps(cases))
