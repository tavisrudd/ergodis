#!/usr/bin/env python3
"""Differential oracle for certified resource-choice search on bounded inputs."""

import argparse
import json
from pathlib import Path
import random
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ergodis", required=True)
    parser.add_argument("--cases", type=int, default=40)
    args = parser.parse_args()
    rng = random.Random(4825)
    with tempfile.TemporaryDirectory(prefix="resource-choice-oracle-") as temporary:
        path = Path(temporary) / "instance.json"
        for case in range(args.cases):
            width = 4 if case % 2 else 6
            families = [[[rng.randrange(4) for _ in range(width)] for _ in range(3)] for _ in range(8)]
            capacities = [rng.randrange(3, 9) for _ in range(width)]
            states = {tuple([0] * width): 0}
            for options in families:
                next_states = dict(states)
                for loads, count in states.items():
                    for option in options:
                        following = tuple(a + b for a, b in zip(loads, option))
                        if all(a <= b for a, b in zip(following, capacities)):
                            next_states[following] = max(next_states.get(following, 0), count + 1)
                states = next_states
            path.write_text(json.dumps({"row": f"bounded-{case}", "kind": "scheduler", "capacities": capacities, "families": families, "grading": None}))
            result = json.loads(subprocess.check_output([args.ergodis, "solve-file", str(path), "1", "certify"], text=True))
            assert result["answer"] == max(states.values()), (case, result)
            used, loads = set(), [0] * width
            for choice in result["assignment"]:
                demand, option = choice["demand"], choice["option"]
                assert demand not in used
                used.add(demand)
                for coordinate, load in enumerate(families[demand][option]):
                    loads[coordinate] += load
            assert len(used) == result["answer"] and all(a <= b for a, b in zip(loads, capacities))
    print(f"PASS {args.cases} exact resource-choice fixtures and original assignment replay")


if __name__ == "__main__":
    main()
