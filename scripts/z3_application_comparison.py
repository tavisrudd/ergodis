#!/usr/bin/env python3
"""Matched cold and eight-query comparisons for existing repair applications."""
import argparse
import json
from pathlib import Path

import datalog_scaling_run as timing
import datalog_z3_run as shared
from provenance import machine_record
from run_benchmarks import tool_command

CASES = {
    "represented_gf4_tower": ("transfer-tower:rust:6:4", "tower", 6, 4),
    "hamming_outer_lrc": ("jin-fu-hamming:rust:6", "hamming", 6, 1),
    "azure_lrc_batch": ("application:azure:rust:100000:100000", "azure", 100000, 100000),
    "repair_dag": ("application:rdag:rust:21:3", "rdag", 21, 3),
    "qc_ldpc_codeword": ("application:qc:rust:50000:4", "qc", 50000, 4),
    "vector_node_span": ("application:vector:rust:64:2", "vector", 64, 2),
}

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--ergodis", type=Path, required=True)
parser.add_argument("--z3", type=Path, required=True)
parser.add_argument("--work", type=Path, required=True)
parser.add_argument("--output", type=Path, required=True)
parser.add_argument("--raw-jsonl", type=Path, required=True)
parser.add_argument("--rounds", type=int, default=7)
parser.add_argument("--names", help="comma-separated application names")
args = parser.parse_args()
if args.rounds < 3:
    parser.error("at least three rounds required")
args.work.mkdir(parents=True, exist_ok=True)
cases = {name: CASES[name] for name in args.names.split(",")} if args.names else CASES
build = json.loads(args.z3.with_suffix(".build.json").read_text())
if build["binary_sha256"] != shared.sha(args.z3) or build["source_sha256"] != shared.sha(shared.ROOT / "benches/z3_applications.cpp"):
    raise RuntimeError("Z3 build metadata does not match the client")
native = shared.retained(args.ergodis)
native["recipe"] = "nix develop path:./nix -c cargo build --release --bin ergodis"
value = {"schema": "ergodis-z3-applications-v1", "host": machine_record(),
         "cpu_controls_before": shared.cpu_controls(),
         "z3_build": build,
         "ergodis": native, "z3_binary_sha256": shared.sha(args.z3),
         "z3_source_sha256": shared.sha(shared.ROOT / "benches/z3_applications.cpp"),
         "protocol": "fresh process, CPU 3, rotated arms, choom -n 1000; cold one query and warm eight-query batch; startup, model construction and every solve included; 10-second process limit; current shared host; older comparisons remain historical",
         "results": {}}
with args.raw_jsonl.open("w", buffering=1) as raw:
    for name, (variant, kind, first, second) in cases.items():
        for profile, repetitions in [("cold", 1), ("warm_batch", 8)]:
            samples = {"ergodis": [], "z3": []}
            statuses = {}
            expected = None
            for round_index in range(args.rounds):
                for arm in (["ergodis", "z3"] if round_index % 2 == 0 else ["z3", "ergodis"]):
                    if arm in statuses:
                        continue
                    command = [*tool_command(args.ergodis, "bench-kernels"), variant, str(repetitions)] if arm == "ergodis" else [str(args.z3), kind, str(first), str(second), str(repetitions)]
                    stdout = args.work / f"{name}-{profile}-{arm}.stdout"
                    load = timing.loadavg()
                    sample = timing.timed(command, stdout, 10, "3")
                    sample.update(case=name, profile=profile, repetitions=repetitions, arm=arm, round=round_index, loadavg=load)
                    failure = timing.failure_status(sample)
                    if failure:
                        statuses[arm] = failure
                        sample["status"] = failure
                    else:
                        result = json.loads(stdout.read_text())
                        sample["result"] = result
                        if result.get("status", "ok") != "ok":
                            statuses[arm] = "bounded"
                        else:
                            answer = result["checksum"]
                            if expected is not None and answer != expected:
                                raise RuntimeError(f"{name}: disagreement")
                            expected = answer
                            samples[arm].append(sample)
                    raw.write(json.dumps(sample, sort_keys=True) + "\n")
            value["results"][name + ":" + profile] = {"variant": variant, "z3_parameters": [kind, first, second],
                "repetitions": repetitions, "checksum": expected,
                "arms": {arm: {"status": statuses[arm]} if arm in statuses else shared.summarize(rows) for arm, rows in samples.items()}}
            args.output.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
            print(name, profile, {arm: row.get("wall_ms", {}).get("median", row.get("status")) for arm, row in value["results"][name + ":" + profile]["arms"].items()}, flush=True)
