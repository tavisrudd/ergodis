"""Enumerate fixed points directly, independently of iterative evaluation."""
import itertools
import json

INF = 2**32 - 1
VALUES = (0, 1, 2, INF)


def answer(inputs):
    fixed = []
    for a, b, c in itertools.product(VALUES, repeat=3):
        if (a, b, c) == (
            min(inputs[0], min(INF, b + c)),
            min(inputs[1], min(INF, a + a)),
            min(inputs[2], b),
        ):
            fixed.append((a, b, c))
    result = tuple(max(point[i] for point in fixed) for i in range(3))
    assert result in fixed
    return result


json.dump([
    {"inputs": inputs, "expected": answer(inputs)}
    for inputs in itertools.product((0, 1, INF), repeat=3)
], __import__("sys").stdout)
