#!/usr/bin/env python3
"""Derive the browser's paired Z3 data without replacing historical engines."""
import argparse
import json
from pathlib import Path

import datalog_scaling_run as scaling
from provenance import public_path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("summary", type=Path)
parser.add_argument("output", type=Path)
args = parser.parse_args()
summary = json.loads(args.summary.read_text())
original = json.loads((scaling.ROOT / "evidence/datalog-scaling.json").read_text())
queries = {}
for name, result in summary["results"].items():
    reference = original["results"][name]
    key, label = scaling.PAGE_KEY[result["query"]]
    engines = {}
    for arm, source in result["engines"].items():
        target = {"ergodis": "ergodis_z3", "ergodis_n": "ergodis_z3_n", "z3": "z3"}[arm]
        if "wall_ms" not in source:
            engines[target] = {"status": source["status"]}
            continue
        wall = source["wall_ms"]
        lo, hi = wall.get("ci95", [wall["min"], wall["max"]])
        engines[target] = {"ms": wall["geometric_mean"], "ms_lo": lo, "ms_hi": hi,
                           "cpu_ms": source["cpu_ms"]["median"],
                           "rss_mib": source["peak_rss_kib"]["median"] / 1024}
        if arm == "ergodis_n":
            engines[target]["threads"] = result["threads"]
    row = {"facts": reference["fact_total"], "nodes": result["domain"],
           "derived": result["output_tuples"], "engines": engines}
    queries.setdefault(key, {"label": label, "rows": []})["rows"].append(row)
for block in queries.values():
    block["rows"].sort(key=lambda row: row["facts"])
args.output.write_text(json.dumps({"evidence": public_path(args.summary), "queries": queries}, separators=(",", ":")) + "\n")
