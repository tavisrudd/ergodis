"""Interleaved retained-binary measurements for finite rule replay.

Both executables accept the deterministic replay_profile example's arguments.
The workload is a ring with unit forward costs; dense mode also includes all
other edges with cost 1000. Expected distances are 0..domain-1. This measures
warm independent workspaces, not single-query parallel acceleration.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import tempfile

EVENTS = ["cycles:u", "instructions:u", "branches:u", "branch-misses:u",
          "cache-references:u", "cache-misses:u"]


def measure(binary, domain, repeats, workers, density, cpus):
    with tempfile.TemporaryDirectory(prefix="rule-counters-", dir=Path.home() / ".cache/ergodis/rule-runtime") as directory:
        counter_file = Path(directory) / "counters.csv"
        memory_file = Path(directory) / "memory.txt"
        command = ["choom", "-n", "1000", "--", "perf", "stat", "-x,", "-o", str(counter_file),
                   "-e", ",".join(EVENTS), "time", "-f", "%M", "-o", str(memory_file),
                   "taskset", "-c", cpus, str(binary), str(domain), str(repeats), str(workers), density]
        output = subprocess.run(command, check=True, text=True, capture_output=True,
                                timeout=120, env=dict(os.environ, LC_ALL="C"))
        result = json.loads(output.stdout)
        assert result["domain"] == domain and result["repeats"] == repeats
        assert result["workers"] == workers and result["density"] == density
        assert len(result["worker_results"]) == workers
        assert all(row[1] == domain * repeats for row in result["worker_results"])
        assert len({row[0] for row in result["worker_results"]}) == 1
        counters = {}
        for line in counter_file.read_text().splitlines():
            if not line or line.startswith("#"):
                continue
            fields = line.split(",")
            if len(fields) >= 3 and fields[2] in EVENTS:
                counters[fields[2]] = float(fields[0])
        assert set(counters) == set(EVENTS), counters
        assert counters["cycles:u"] > 0 and counters["instructions:u"] > 0
        result.update(counters=counters, peak_kib=int(memory_file.read_text().strip()))
        return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--domain", type=int, default=32)
    parser.add_argument("--repeats", type=int, default=20000)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--cpus", default="20-23")
    args = parser.parse_args()
    assert args.rounds >= 3 and args.repeats > 0
    args.output.parent.mkdir(parents=True, exist_ok=True)
    raw = args.output.with_suffix(".samples.jsonl")
    variants = {"before": args.before.resolve(), "after": args.after.resolve()}
    cases = [(1, "sparse"), (4, "sparse"), (1, "dense"), (4, "dense")]
    samples = []
    with raw.open("x") as stream:
        for round_index in range(args.rounds):
            rotated = cases[round_index % len(cases):] + cases[:round_index % len(cases)]
            for workers, density in rotated:
                for arm in (["before", "after"] if round_index % 2 == 0 else ["after", "before"]):
                    result = measure(variants[arm], args.domain, args.repeats, workers, density, args.cpus)
                    result.update(arm=arm, round=round_index)
                    samples.append(result)
                    stream.write(json.dumps(result, sort_keys=True) + "\n")
                    stream.flush()
    summaries = []
    for workers, density in cases:
        pairs = []
        selected = [s for s in samples if s["workers"] == workers and s["density"] == density]
        for round_index in range(args.rounds):
            pair = {s["arm"]: s for s in selected if s["round"] == round_index}
            pairs.append(pair)
        ratios = [math.log(p["before"]["wall_ns"] / p["after"]["wall_ns"]) for p in pairs]
        deviation = statistics.stdev(ratios)
        summaries.append(dict(
            workers=workers, density=density, pairs=len(pairs),
            wall_speedup=math.exp(statistics.mean(ratios)),
            paired_log_t=statistics.mean(ratios) / (deviation / math.sqrt(len(ratios))) if deviation else None,
            instruction_ratio=statistics.mean(p["after"]["counters"]["instructions:u"] /
                                             p["before"]["counters"]["instructions:u"] for p in pairs),
            cycle_ratio=statistics.mean(p["after"]["counters"]["cycles:u"] /
                                       p["before"]["counters"]["cycles:u"] for p in pairs),
            product_checks={arm: pairs[0][arm]["worker_results"][0][0] for arm in variants},
            peak_kib={arm: max(p[arm]["peak_kib"] for p in pairs) for arm in variants},
        ))
    report = dict(schema="rule-replay-profile.v1", domain=args.domain, repeats=args.repeats,
                  rounds=args.rounds, cpus=args.cpus, events=EVENTS,
                  binaries={arm: dict(path=str(path), sha256=hashlib.sha256(path.read_bytes()).hexdigest())
                            for arm, path in variants.items()},
                  generator_sha256=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                  samples_sha256=hashlib.sha256(raw.read_bytes()).hexdigest(),
                  summaries=summaries)
    with args.output.open("x") as stream:
        json.dump(report, stream, indent=2, sort_keys=True)
        stream.write("\n")
    for summary in summaries:
        print(json.dumps(summary, sort_keys=True))


if __name__ == "__main__":
    main()
