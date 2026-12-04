#!/usr/bin/env python3
"""Interleaved A/B of two precedence surface driver executables.

Runs `examples/precedence_surface_driver.rs` builds of a control and a
candidate on the same cases, pinned to one core, under `perf stat` with the
event set that fits this host's counters at full enablement. Every round
runs the control twice and the candidate once, in rotating order, so each
cohort carries an A/A null. Each arm runs at `reps` and `2 * reps` builds, and
the difference of the two counts is the cost of `reps` builds without process
start, construction or the answer read-out.

usage: precedence_surface_ab.py <control> <candidate> <cases.json> <out.tsv>
           [--case NAME:REPS ...] [--rounds N] [--cpu C] [--state-capacity S]

Writes one raw row per run to <out.tsv> as it completes and prints, per case,
the exact work of each arm and the median per-build ratios (candidate over
control, and control over control for the null) with the range over rounds.
"""

import argparse
import json
import statistics
import subprocess
import sys

EVENTS = "instructions:u,cycles:u,branches:u,branch-misses:u,page-faults:u,minor-faults:u"
WORK = ("states", "expanded", "batches", "relaxations")


def run(binary, cases, case, reps, cpu, capacity):
    command = [
        "perf", "stat", "-x", "\t", "-e", EVENTS, "--",
        "taskset", "-c", str(cpu), binary, cases, case, str(reps), str(capacity),
    ]
    done = subprocess.run(command, capture_output=True, text=True, check=True)
    report = json.loads(done.stdout)
    counters = {}
    for line in done.stderr.splitlines():
        fields = line.split("\t")
        if len(fields) < 5 or not fields[0].replace(".", "").isdigit():
            continue
        name = fields[2].split(":")[0]
        counters[name] = float(fields[0])
        counters[name + ".enabled"] = float(fields[4] or 0)
    return report, counters


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("control")
    parser.add_argument("candidate")
    parser.add_argument("cases")
    parser.add_argument("out")
    parser.add_argument("--case", action="append", required=True)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--cpu", type=int, default=3)
    parser.add_argument("--state-capacity", type=int, default=1 << 21)
    args = parser.parse_args()
    arms = {"control": args.control, "candidate": args.candidate, "null": args.control}
    names = list(arms)
    per_build = {}
    work = {}
    with open(args.out, "w", encoding="utf-8") as out:
        print("round\tcase\tarm\treps\tevent\tvalue", file=out, flush=True)
        for round_index in range(args.rounds):
            order = names[round_index % 3:] + names[:round_index % 3]
            for spec in args.case:
                case, reps = spec.split(":")
                reps = int(reps)
                for arm in order:
                    points = {}
                    for count in (reps, 2 * reps):
                        report, counters = run(
                            arms[arm], args.cases, case, count, args.cpu, args.state_capacity
                        )
                        if report["refused"]:
                            sys.exit(f"{arm} refused {case}; raise --state-capacity")
                        work.setdefault((case, arm), {k: report[k] for k in WORK})
                        assert {k: report[k] for k in WORK} == work[(case, arm)]
                        work.setdefault((case, "slots"), report["slots"])
                        assert report["slots"] == work[(case, "slots")], "answers differ"
                        counters["wall_ns"] = report["build_ns_median"] * count
                        points[count] = counters
                        for event, value in counters.items():
                            print(f"{round_index}\t{case}\t{arm}\t{count}\t{event}\t{value}", file=out, flush=True)
                    for event in ("instructions", "cycles", "branches", "branch-misses", "wall_ns"):
                        value = (points[2 * reps][event] - points[reps][event]) / reps
                        per_build.setdefault((case, arm, event), []).append(value)
    for spec in args.case:
        case = spec.split(":")[0]
        print(f"{case}")
        for arm in ("control", "candidate"):
            print(f"  {arm:9} " + " ".join(f"{k}={v}" for k, v in work[(case, arm)].items()))
        for event in ("instructions", "cycles", "branches", "branch-misses", "wall_ns"):
            control = per_build[(case, "control", event)]
            for arm in ("candidate", "null"):
                ratios = [a / c for a, c in zip(per_build[(case, arm, event)], control)]
                print(
                    f"  {event:13} {arm:9} control/build {statistics.median(control):14.0f}"
                    f"  ratio {statistics.median(ratios):.4f} [{min(ratios):.4f}, {max(ratios):.4f}]"
                )


if __name__ == "__main__":
    main()
