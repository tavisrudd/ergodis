#!/usr/bin/env python3
"""Compare both native feasibility methods with an exhaustive signed oracle."""

import argparse
import json
import random
import subprocess
import tempfile
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ergodis", required=True)
    parser.add_argument("--cases", type=int, default=100)
    args = parser.parse_args()
    rng = random.Random(20261012)
    with tempfile.TemporaryDirectory(prefix="subset-feasibility-oracle-") as temporary:
        instance_path = Path(temporary) / "instance.json"
        for case in range(args.cases):
            weights = sorted(rng.choice([-129, -65, -64, -3, -1, 0, 1, 2, 63, 64, 65, 130]) for _ in range(12))
            target = rng.randint(-700, 700)
            reachable = {0}
            for weight in weights:
                reachable |= {value + weight for value in reachable}
            expected = int(target in reachable)
            instance_path.write_text(json.dumps({"row": f"oracle-{case}", "kind": "subset_sum", "weights": weights, "target": target}))
            for method in ("bitmap", "halves", "feasibility"):
                result = json.loads(subprocess.check_output([args.ergodis, "solve-file", str(instance_path), "1", method], text=True))
                assert result["status"] == "ok" and result["answer"] == expected, (case, method, result, expected)
                witness = result["witness_words"]
                if expected:
                    assert sum(weight for index, weight in enumerate(weights) if witness[index // 64] >> (index % 64) & 1) == target
                else:
                    assert not any(witness)
    print(f"PASS {args.cases} exhaustive signed fixtures, three methods, selected-item replay")


if __name__ == "__main__":
    main()
