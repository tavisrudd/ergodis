#!/usr/bin/env python3
"""Run the structured Ergodis certificate and CPU SAT baselines on one VLSAT-2 case.

The default timing label describes the post-read clock. Use
--include-input-loading to start the Ergodis clock before the file read.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import platform
import statistics
import subprocess
import time
from pathlib import Path

from provenance import ROOT, checkout_revision, retained_build, run_date


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        while block := source.read(1 << 20):
            digest.update(block)
    return digest.hexdigest()


def bounded(command: list[str], timeout: float) -> dict[str, object]:
    start = time.perf_counter()
    try:
        completed = subprocess.run(
            command,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=timeout,
        )
        elapsed = time.perf_counter() - start
        return {
            "status": "completed",
            "exit_code": completed.returncode,
            "elapsed_s": elapsed,
            "stdout_tail": completed.stdout[-256:],
        }
    except subprocess.TimeoutExpired:
        return {"status": "timeout", "elapsed_s": time.perf_counter() - start}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--cnf", type=Path, required=True)
    parser.add_argument("--engines", nargs="+", choices=("ergodis", "kissat", "z3"),
                        default=["ergodis", "kissat", "z3"],
                        help="engines to measure (default: all)")
    parser.add_argument("--ergodis", type=Path)
    parser.add_argument("--kissat", type=Path)
    parser.add_argument("--z3", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--include-input-loading", action="store_true")
    parser.add_argument("--rounds", type=int, default=15)
    parser.add_argument("--timeout", type=float, default=120.0)
    parser.add_argument("--kissat-revision")
    parser.add_argument("--z3-version")
    args = parser.parse_args()
    if args.rounds < 3 or args.timeout <= 0:
        raise SystemExit("invalid measurement parameters")
    engines = args.engines
    for engine in engines:
        if getattr(args, engine) is None:
            parser.error(f"--{engine} is required when {engine} is selected")
    if "kissat" in engines and args.kissat_revision is None:
        parser.error("--kissat-revision is required when kissat is selected")
    if "z3" in engines and args.z3_version is None:
        parser.error("--z3-version is required when z3 is selected")

    measurement_date = run_date()
    source_revision, source_dirty = checkout_revision(ROOT) if (ROOT / ".git").exists() else (None, None)
    ergodis_rounds = []
    expected = None
    for _ in range(args.rounds if "ergodis" in engines else 0):
        completed = subprocess.run(
            [str(args.ergodis), str(args.cnf)]
            + (["--include-input-loading"] if args.include_input_loading else []),
            check=True,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=10,
        )
        record = json.loads(completed.stdout)
        semantic = {key: value for key, value in record.items() if key != "elapsed_ns"}
        if expected is None:
            expected = semantic
        elif semantic != expected:
            raise ValueError("Ergodis certificate changed between rounds")
        ergodis_rounds.append(record)

    results = {}
    if "kissat" in engines:
        results["kissat"] = bounded([str(args.kissat), "--quiet", str(args.cnf)], args.timeout)
    if "z3" in engines:
        results["z3"] = bounded([str(args.z3), "-dimacs", str(args.cnf)], args.timeout)
    median_ns = statistics.median(record["elapsed_ns"] for record in ergodis_rounds) if ergodis_rounds else None
    timeout_ns = args.timeout * 1_000_000_000
    document = {
        "schema": "ergodis-vlsat2-structured-sample-v1",
        "measurement_date": measurement_date,
        "source_revision": source_revision,
        "source_dirty": source_dirty,
        "instance": "vlsat2_544_8738.cnf",
        "official_url": "https://cadp.inria.fr/ftp/benchmarks/vlsat/vlsat2_544_8738.cnf.bz2",
        "expected_result": "unsat",
        "method": {
            "rounds": args.rounds,
            "timeout_s": args.timeout,
            "ergodis_timed_region": (
                "CNF file read, parse, theorem recognition and certificate construction"
                if args.include_input_loading else
                "CNF parse, theorem recognition and certificate construction after file read"
            ),
            "baseline_timed_region": "end-to-end solver subprocess including process launch",
        },
        "host": {"platform": platform.platform(), "processor": platform.processor()},
        "artifacts": {
            "cnf_sha256": sha256(args.cnf),
        },
    }
    if set(engines) != {"ergodis", "kissat", "z3"}:
        document["selected_engines"] = engines
    for engine in ("ergodis", "kissat", "z3"):
        if engine in engines:
            document["artifacts"][f"{engine}_sha256"] = sha256(getattr(args, engine))
    if "kissat" in engines:
        document["artifacts"]["kissat_revision"] = args.kissat_revision
    if "z3" in engines:
        document["artifacts"]["z3_version"] = args.z3_version
    if "ergodis" in engines:
        build = retained_build(args.ergodis, document["artifacts"]["ergodis_sha256"])
        if build:
            document["retained_build"] = build
        document["ergodis_rounds"] = ergodis_rounds
        document["ergodis_median_ns"] = median_ns
    document.update(results)
    if median_ns is not None:
        for engine, result in results.items():
            document[f"{engine}_speedup_lower_bound"] = timeout_ns / median_ns if result["status"] == "timeout" else None
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(document, indent=2) + "\n")


if __name__ == "__main__":
    main()
