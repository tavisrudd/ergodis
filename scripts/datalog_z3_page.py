#!/usr/bin/env python3
"""Derive the browser's Z3 data, optionally refreshing Ergodis alone."""
import argparse
import json
from pathlib import Path

import datalog_scaling_run as scaling
from provenance import public_path, require_same_cohort


def matched_z3_results(summary, historical):
    """Use the original Z3 rows only for identical input and answer cohorts."""
    require_same_cohort(
        summary, historical, rows="results",
        protocol_fields=("cpu", "timeout_s", "timed_region", "page_cache"),
        row_fields=("input_sha256", "output_canonical_sha256", "output_tuples", "threads"),
    )
    for name, result in summary["results"].items():
        prior = historical["results"][name]
        yield name, {**result, "engines": {
            **result["engines"], "z3": prior["engines"]["z3"],
        }}


def build_queries(summary, original, historical=None):
    queries = {}
    results = matched_z3_results(summary, historical) if historical else summary["results"].items()
    for name, result in results:
        reference = original["results"][name]
        if result["input_sha256"] != reference["fact_files_sha256"] or (
            result["output_canonical_sha256"], result["output_tuples"]
        ) != (reference["output_canonical_sha256"], reference["output_tuples"]):
            raise ValueError(f"{name}: input or answer differs from the scaling reference")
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
               "derived": result["output_tuples"], "engines": engines,
               "input_sha256": result["input_sha256"],
               "output_sha256": result["output_canonical_sha256"]}
        queries.setdefault(key, {"label": label, "rows": []})["rows"].append(row)
    for block in queries.values():
        block["rows"].sort(key=lambda row: row["facts"])
    return queries


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("summary", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--z3-reference", type=Path, help="original paired summary containing the retained Z3 results")
    args = parser.parse_args()
    summary = json.loads(args.summary.read_text())
    original = json.loads((scaling.ROOT / "evidence/datalog-scaling.json").read_text())
    historical = json.loads(args.z3_reference.read_text()) if args.z3_reference else None
    page = {"evidence": public_path(args.summary), "queries": build_queries(summary, original, historical),
            "host_id": summary["host"]["host_id"]}
    if args.z3_reference:
        page["comparator_evidence"] = public_path(args.z3_reference)
        page["measurement_dates"] = {
            "ergodis": summary["measurement_date"],
            "z3": summary["historical_comparator"]["measurement_month"],
        }
    args.output.write_text(json.dumps(page, separators=(",", ":")) + "\n")


if __name__ == "__main__":
    main()
