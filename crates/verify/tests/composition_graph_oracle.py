"""Independent synchronous polynomial replay, deterministic DAG/cycle corpus.

Python unbounded addition is explicitly capped after each product. No Rust
weight, delta implementation, or claimed answer is used to construct the oracle.
"""
import json
import random

INF = 2**32 - 1
rng = random.Random(1160)


def oracle(inputs, rules):
    values = [INF] * len(inputs)
    for _ in range(64):
        new = inputs.copy()
        for output, left, right in rules:
            new[output] = min(new[output], min(INF, values[left] + values[right]))
        if new == values:
            return values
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
    record = dict(inputs=inputs.copy(), rules=rules, claim=oracle(inputs, rules), updates=[])
    for _ in range(8):
        index = rng.randrange(n)
        old, new = inputs[index], rng.choice(weights)
        inputs[index] = new
        record["updates"].append(dict(index=index, old=old, new=new, claim=oracle(inputs, rules)))
    cases.append(record)
print(json.dumps(cases, separators=(",", ":")))
