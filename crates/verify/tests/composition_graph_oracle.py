"""Independent synchronous polynomial replay, deterministic DAG/cycle corpus.

Python addition is exact, and the claims cap it at INF. A claim that calls a
derivable variable INF is marked refused; an update to one is not applied. No Rust
weight, delta implementation, or claimed answer is used to construct the oracle.
"""
import json
import random

INF = 2**32 - 1
ABSENT = 2**64
rng = random.Random(1160)


def oracle(inputs, rules):
    inputs = [ABSENT if v == INF else v for v in inputs]
    values = [ABSENT] * len(inputs)
    for _ in range(64):
        new = inputs.copy()
        for output, left, right in rules:
            new[output] = min(new[output], values[left] + values[right])
        if new == values:
            refused = any(INF <= v < ABSENT for v in values)
            return dict(claim=[min(INF, v) for v in values], refused=refused)
        values = new
    raise AssertionError("oracle did not converge in declared 64 rounds")


cases = []
weights = [0, 1, 2, 7, 50, INF // 2, INF - 1, INF]
for case in range(160):
    n = rng.randrange(2, 13)
    inputs = [rng.choice(weights) for _ in range(n)]
    rules = []
    for _ in range(3 * n):
        output = rng.randrange(1, n)
        bound = output if case % 2 == 0 else n
        rules.append([output, rng.randrange(bound), rng.randrange(bound)])
    record = dict(inputs=inputs.copy(), rules=rules, updates=[], **oracle(inputs, rules))
    for _ in range(0 if record["refused"] else 8):
        index = rng.randrange(n)
        old, new = inputs[index], rng.choice(weights)
        inputs[index] = new
        outcome = oracle(inputs, rules)
        record["updates"].append(dict(index=index, old=old, new=new, **outcome))
        if outcome["refused"]:
            inputs[index] = old
    cases.append(record)
print(json.dumps(cases, separators=(",", ":")))
