#!/usr/bin/env python3
"""Deterministic weighted capacity selection instances for the comparison.

Each instance is a list of families, each offering options with an unsigned
load and k integer scores, and one capacity. The text format, read by
`examples/allocation_surface_bench.rs` and `capacity_selection_control.py`,
is `k n`, then per family its option count and each option's load and k
scores. `manifest.json` names every file with its capacity, shape and
SHA-256 digest. Draws come from SplitMix64, so the bytes depend only on the
seeds below.
"""

import argparse
import hashlib
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "python"))
from subset_schedule_comparison import SplitMix64  # noqa: E402


def uniform(rng, low, high):
    return low + rng.below(high - low + 1)


def correlated(rng, unit, low, high):
    """First score about twice the load in units, later scores unrelated."""
    load = uniform(rng, low, high)
    return unit * load, [2 * load + uniform(rng, -20, 20)] + [uniform(rng, -8, 55) for _ in range(3)]


def uncorrelated(rng, unit, low, high):
    return unit * uniform(rng, low, high), [uniform(rng, 1, 100) for _ in range(4)]


def strongly_correlated(rng, unit, low, high):
    """The classic hard knapsack shape: every score is its load plus ten."""
    load = unit * uniform(rng, low, high)
    return load, [load + 10] * 4


def orders(rng, unit, low, high):
    """Most orders first, then most units: scores (1, load)."""
    load = unit * uniform(rng, low, high)
    return load, [1, load, 0, 0]


# name, seed, families, options per family, option shape, unit, load range, capacity, k
INSTANCES = (
    ("small", 101, 50, (2, 4), correlated, 1, (1, 60), 1_000, 1),
    ("mc-1000-k1", 102, 1000, (2, 4), correlated, 1, (1, 30), 10_000, 1),
    ("mc-1000-k2", 102, 1000, (2, 4), correlated, 1, (1, 30), 10_000, 2),
    ("mc-1000-k4", 102, 1000, (2, 4), correlated, 1, (1, 30), 10_000, 4),
    ("mc-1000-divisor10", 103, 1000, (2, 4), correlated, 10, (1, 30), 100_000, 1),
    ("mc-1000-uncorrelated", 104, 1000, (2, 4), uncorrelated, 1, (1, 30), 10_000, 1),
    ("knapsack-1000-uncorrelated", 105, 1000, (1, 1), uncorrelated, 1, (1, 100), 25_000, 1),
    ("knapsack-1000-strong", 106, 1000, (1, 1), strongly_correlated, 1, (1, 100), 25_000, 1),
    ("orders-1000-k2", 107, 1000, (1, 1), orders, 1, (1, 100), 25_000, 2),
    ("mc-4096-divisor20", 108, 4096, (2, 4), correlated, 20, (1, 3), 100_000, 1),
    ("mc-4096-divisor1", 109, 4096, (2, 4), correlated, 1, (1, 60), 100_000, 1),
)


def generate(name, seed, families, options, shape, unit, loads, capacity, k):
    rng = SplitMix64(seed)
    lines = [f"{k} {families}"]
    for _ in range(families):
        count = uniform(rng, *options)
        lines.append(str(count))
        for _ in range(count):
            load, scores = shape(rng, unit, *loads)
            lines.append(" ".join(map(str, [load] + scores[:k])))
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    manifest = []
    for name, seed, families, options, shape, unit, loads, capacity, k in INSTANCES:
        text = generate(name, seed, families, options, shape, unit, loads, capacity, k)
        (args.out / f"{name}.txt").write_text(text)
        manifest.append({"name": name, "file": f"{name}.txt", "seed": seed, "families": families,
                         "options": list(options), "shape": shape.__name__, "unit": unit,
                         "loads": list(loads), "capacity": capacity, "k": k,
                         "sha256": hashlib.sha256(text.encode()).hexdigest()})
    (args.out / "manifest.json").write_text(json.dumps(manifest, indent=1) + "\n")


if __name__ == "__main__":
    main()
