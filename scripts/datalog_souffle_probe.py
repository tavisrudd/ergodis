#!/usr/bin/env python3
"""Capability probe: a directly recursive minimum in Soufflé and in Ergodis.

The program is the cheapest route cost from one source over weighted links,
written as one recursive rule whose head cost is the minimum over its body:
`cost(y) = min over x of cost(x) + w` for every `link(x, y, w)`. The probe
records whether each engine admits it, verbatim.

Soufflé runs `benches/datalog-souffle/route.dl` in its interpreter and is
asked to compile it with `souffle -o`; the exit status and the complete
diagnostic text of both are recorded. Ergodis runs the same rule on the same
fact files through the Datalog driver's `route` mode, which evaluates it on
the relational min-plus evaluator, checks the detached result with the
independent weighted checker, and compares every cost with Dijkstra's
algorithm. This script then recomputes the costs with its own Dijkstra from
the fact files and requires the Ergodis output to equal them.

usage: datalog_souffle_probe.py --ergodis BIN --souffle BIN --programs DIR
         --work DIR --output JSON [--nodes N] [--rounds N] [--cpu N]
         [--gnu-time PATH] [--souffle-version V] [--nixpkgs-rev REV]
"""

from __future__ import annotations

import argparse
import hashlib
import heapq
import json
import statistics
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "python"))
from provenance import anonymize_host, machine_record, public_path  # noqa: E402

SCHEMA = "ergodis-datalog-recursive-min-probe-v1"


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_rows(path: Path) -> list[list[int]]:
    return [
        [int(field) for field in line.split("\t")]
        for line in path.read_text().splitlines()
        if line.strip()
    ]


def dijkstra(links: list[list[int]], sources: list[list[int]]) -> dict[int, int]:
    adjacency: dict[int, list[tuple[int, int]]] = {}
    for x, y, w in links:
        adjacency.setdefault(x, []).append((y, w))
    cost: dict[int, int] = {}
    heap = [(0, s[0]) for s in sources]
    while heap:
        c, node = heapq.heappop(heap)
        if node in cost:
            continue
        cost[node] = c
        for target, weight in adjacency.get(node, ()):
            if target not in cost:
                heapq.heappush(heap, (c + weight, target))
    return cost


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--ergodis", required=True, type=Path)
    parser.add_argument("--souffle", required=True, type=Path)
    parser.add_argument("--souffle-version", default="")
    parser.add_argument("--nixpkgs-rev", default="")
    parser.add_argument("--gnu-time", default="time")
    parser.add_argument("--programs", required=True, type=Path)
    parser.add_argument("--work", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--nodes", type=int, default=4096)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--cpu", type=int, default=3)
    args = parser.parse_args()

    work = args.work / "route-probe"
    facts = work / "facts"
    work.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [str(args.ergodis), "emit", "route", str(args.nodes), str(facts)],
        check=True, capture_output=True,
    )
    links = read_rows(facts / "link.facts")
    sources = read_rows(facts / "source.facts")
    expected = dijkstra(links, sources)

    # Soufflé: interpreter run and compile-only admission. The program is
    # named relative to its directory so the diagnostic carries no host path.
    souffle_out = work / "souffle-out"
    souffle_out.mkdir(exist_ok=True)
    attempts = {}
    for mode, command in (
        ("interpreter", [str(args.souffle), "-j", "1", "-F", str(facts),
                         "-D", str(souffle_out), "route.dl"]),
        ("compile", [str(args.souffle), "-o", str(work / "route-bin"), "route.dl"]),
    ):
        completed = subprocess.run(
            command, cwd=args.programs, capture_output=True, text=True
        )
        attempts[mode] = {
            "command": " ".join(
                ["souffle"] + [
                    "FACT_DIR" if part == str(facts)
                    else "OUT_DIR" if part == str(souffle_out)
                    else "BIN" if part == str(work / "route-bin")
                    else part
                    for part in command[1:]
                ]
            ),
            "exit_status": completed.returncode,
            "stdout": anonymize_host(completed.stdout),
            "stderr": anonymize_host(completed.stderr),
            "produced_output": (souffle_out / "cost.csv").exists(),
        }
    refused = all(
        attempt["exit_status"] != 0 and "cyclic aggregation" in attempt["stderr"]
        for attempt in attempts.values()
    )

    # Ergodis: evaluate, check, compare, in fresh pinned processes.
    samples = []
    for round_index in range(args.rounds):
        out_dir = work / "ergodis-out"
        rss_path = work / "ergodis.rss"
        completed = subprocess.run(
            ["taskset", "-c", str(args.cpu), args.gnu_time, "-f", "%e %M",
             "-o", str(rss_path), str(args.ergodis), "route", str(args.nodes),
             str(facts), str(out_dir)],
            check=True, capture_output=True, text=True,
        )
        driver = json.loads(completed.stdout.strip().splitlines()[-1])
        wall_s, rss_kib = rss_path.read_text().split()[-2:]
        claimed = {node: cost for node, cost in read_rows(out_dir / "cost.csv")}
        if claimed != expected:
            raise SystemExit("Ergodis costs differ from this script's Dijkstra")
        samples.append({
            "round": round_index, "driver": driver,
            "gnu_time_wall_s": float(wall_s), "peak_rss_kib": int(rss_kib),
            "output_sha256": sha256_file(out_dir / "cost.csv"),
        })
    if len({s["output_sha256"] for s in samples}) != 1:
        raise SystemExit("Ergodis output changed between rounds")

    summary = {
        "schema": SCHEMA,
        "what_this_certifies": (
            "Whether Soufflé and Ergodis admit one directly recursive minimum-cost "
            "rule on one generated weighted graph, the verbatim Soufflé diagnostics, "
            "and that the Ergodis costs pass the independent weighted checker and "
            "equal two separate Dijkstra computations. It is a capability "
            "observation, not a speed comparison: Soufflé produced no result to "
            "time. Soufflé can express shortest paths in other forms, such as "
            "subsumption, which this probe does not test."
        ),
        "program": {
            "souffle_source": public_path(args.programs / "route.dl"),
            "souffle_source_sha256": sha256_file(args.programs / "route.dl"),
            "rule": "cost(y) = min over x of cost(x) + w for each link(x, y, w); cost(s) = 0 for each source(s)",
            "ergodis_driver": "crates/rules/examples/datalog_process.rs (route mode)",
            "ergodis_driver_sha256": sha256_file(ROOT / "crates/rules/examples/datalog_process.rs"),
        },
        "input": {
            "nodes": args.nodes,
            "links": len(links),
            "link_weights": "1 to 9",
            "sources": [s[0] for s in sources],
            "link_facts_sha256": sha256_file(facts / "link.facts"),
            "source_facts_sha256": sha256_file(facts / "source.facts"),
            "reachable_nodes": len(expected),
            "max_cost": max(expected.values()),
        },
        "souffle": {
            "version": args.souffle_version,
            "nixpkgs_rev": args.nixpkgs_rev,
            "store_path": str(args.souffle.parent.parent),
            "attempts": attempts,
            "refused_with_cyclic_aggregation": refused,
        },
        "ergodis": {
            "admitted": True,
            "evaluator": "ergodis_rules::WeightedPlan (relational min-plus)",
            "checker": "ergodis_verify::weighted::verify (independent support and closure check)",
            "binary_sha256": sha256_file(args.ergodis),
            "cost_rows": samples[0]["driver"]["cost_rows"],
            "output_sha256": samples[0]["output_sha256"],
            "checker_accepts": all(s["driver"]["checker_accepts"] for s in samples),
            "agrees_with_driver_dijkstra": all(s["driver"]["dijkstra_agrees"] for s in samples),
            "agrees_with_probe_dijkstra": True,
            "source_bytes": samples[0]["driver"]["source_bytes"],
            "result_bytes": samples[0]["driver"]["result_bytes"],
            "rounds": len(samples),
            "evaluate_ms_median": statistics.median(
                s["driver"]["evaluate_ns"] / 1e6 for s in samples),
            "check_ms_median": statistics.median(
                s["driver"]["check_ns"] / 1e6 for s in samples),
            "peak_rss_kib_median": statistics.median(s["peak_rss_kib"] for s in samples),
            "samples": samples,
        },
        "host": machine_record(),
    }
    with open(args.output, "w", encoding="utf-8") as handle:
        json.dump(summary, handle, indent=2, sort_keys=True)
        handle.write("\n")
    if not refused:
        print("probe: Soufflé did not refuse with a cyclic-aggregation error", file=sys.stderr)
    print(
        f"probe: souffle refused={refused}; ergodis rows={summary['ergodis']['cost_rows']} "
        f"checked={summary['ergodis']['checker_accepts']}",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
