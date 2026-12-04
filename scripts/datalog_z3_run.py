#!/usr/bin/env python3
"""Pair the native finite-relation Z3 client with existing Datalog drivers.

Inputs and expected canonical digests come from the existing maintained
comparison. Every arm reads the same facts and writes every answer tuple.
Compiler work and canonical digest checks are outside the process timer.
"""
from __future__ import annotations

import argparse
import json
import subprocess
from pathlib import Path

import datalog_scaling_run as scaling
import datalog_souffle_run as base
from provenance import checkout_revision, public_path, machine_record, retained_build, run_date

ROOT = Path(__file__).resolve().parent.parent


def sha(path: Path) -> str:
    return base.sha256_file(path)[0]


def cpu_controls(cpu: int = 3) -> dict:
    """Observe clock controls without changing them on a shared host."""
    locations = {
        "governor": f"/sys/devices/system/cpu/cpu{cpu}/cpufreq/scaling_governor",
        "boost": "/sys/devices/system/cpu/cpufreq/boost",
        "no_turbo": "/sys/devices/system/cpu/intel_pstate/no_turbo",
    }
    return {"cpu": cpu, **{name: Path(path).read_text().strip() if Path(path).exists() else None for name, path in locations.items()}}


def retained(path: Path) -> dict:
    build = retained_build(path, sha(path))
    if build is None:
        raise ValueError(f"{path.name}: missing retained build provenance")
    build["recipe"] = (
        "nix develop path:./nix -c cargo build --release -p ergodis-rules --example datalog_process"
        + (" --features parallel" if build["features"] == "parallel" else "")
    )
    return build


def summarize(samples: list[dict]) -> dict:
    return {
        "samples": len(samples),
        "wall_ms": scaling.summarize_wall(samples),
        "cpu_ms": base.describe([s["cpu_s"] * 1000 for s in samples]),
        "peak_rss_kib": base.describe([s["peak_rss_kib"] for s in samples]),
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--suite", choices=("scaling", "legacy"), required=True)
    all_engines = ("ergodis", "z3")
    parser.add_argument("--engines", nargs="+", choices=all_engines, default=all_engines,
                        help="engines to run (default: both); ergodis includes both thread modes in scaling")
    parser.add_argument("--ergodis", type=Path)
    parser.add_argument("--ergodis-parallel", type=Path)
    parser.add_argument("--z3", type=Path)
    parser.add_argument("--reference-month", help="measurement month of the retained Z3 suite (YYYY-MM)")
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--raw-jsonl", type=Path, required=True)
    parser.add_argument("--names", help="optional comma-separated existing comparison keys")
    parser.add_argument("--timeout", type=float, default=300)
    parser.add_argument("--rounds", type=int)
    parser.add_argument("--cpu", type=int, default=3)
    parser.add_argument("--resume", action="store_true")
    args = parser.parse_args()
    selected = set(args.engines)
    if "ergodis" in selected and not args.ergodis:
        parser.error("the ergodis engine requires --ergodis")
    if "ergodis" in selected and args.suite == "scaling" and not args.ergodis_parallel:
        parser.error("scaling requires --ergodis-parallel")
    if "z3" in selected and not args.z3:
        parser.error("the z3 engine requires --z3")
    original = ROOT / "evidence" / ("datalog-scaling.json" if args.suite == "scaling" else "datalog-souffle.json")
    prior = json.loads(original.read_text())
    original_rows = prior["results" if args.suite == "scaling" else "scenarios"]
    if args.names:
        names = args.names.split(",")
    else:
        names = sorted(original_rows, key=lambda key: (key.split(":")[0], int(key.split(":")[1])))
    args.work.mkdir(parents=True, exist_ok=True)
    args.raw_jsonl.parent.mkdir(parents=True, exist_ok=True)
    saved = json.loads(args.output.read_text()) if args.resume and args.output.exists() else None
    if saved and set(saved.get("selected_engines", all_engines)) != selected:
        parser.error("--resume requires the same engine selection as the saved summary")
    results: dict[str, dict] = saved["results"] if saved else {}
    existing = [json.loads(line) for line in args.raw_jsonl.read_text().splitlines()] if args.resume and args.raw_jsonl.exists() else []
    selected_arms = set(selected)
    if "ergodis" in selected and args.suite == "scaling":
        selected_arms.add("ergodis_n")
    if any(sample["arm"] not in selected_arms for sample in existing):
        parser.error("--resume found raw samples from unselected engines")
    stopped: dict[str, str] = {}
    source_revision, dirty = checkout_revision(ROOT)
    metadata = {
        "schema": "ergodis-datalog-z3-v1", "suite": args.suite, "measurement_date": run_date(),
        "source_revision": source_revision, "source_dirty": dirty,
        "original_comparison": {"path": public_path(original), "sha256": sha(original)},
        "host": machine_record(), "cpu_controls_before": cpu_controls(args.cpu),
        "protocol": {"timed_region": "fresh process spawn to reap, fact reads, evaluation and complete TSV write; compiler and canonical digest checks excluded",
                     "order": "arms rotated each round", "timeout_s": args.timeout,
                     "cpu": args.cpu, "parallel_cpus": "first N physical CPUs from the original thread probe", "oom_guard": "choom -n 1000",
                     "page_cache": "touch every input file before every sample", "stopping": "after a timeout, omit larger instances of the same query"},
    }
    if selected != set(all_engines):
        metadata["selected_engines"] = sorted(selected)
    if args.reference_month:
        historical = ROOT / "evidence" / f"datalog-z3-{args.suite}.json"
        metadata["historical_comparator"] = {
            "path": public_path(historical), "sha256": sha(historical),
            "measurement_month": args.reference_month,
        }
    if "ergodis" in selected:
        metadata["ergodis"] = retained(args.ergodis)
        if args.ergodis_parallel:
            metadata["ergodis_parallel"] = retained(args.ergodis_parallel)
    if "z3" in selected:
        metadata["z3"] = {
            "version": "4.16.0", "engine": "datalog", "threads": 1,
            "sort": "32-bit finite bit-vectors; range-restricted rules only copy input IDs",
            "source": "benches/datalog-scaling/z3.cpp", "source_sha256": sha(ROOT / "benches/datalog-scaling/z3.cpp"),
            "binary_sha256": sha(args.z3),
        }
        build_metadata = args.z3.with_suffix(".build.json")
        if build_metadata.exists():
            build = json.loads(build_metadata.read_text())
            if build["binary_sha256"] != metadata["z3"]["binary_sha256"] or build["source_sha256"] != metadata["z3"]["source_sha256"]:
                raise ValueError("Z3 client does not match its build or current source")
            metadata["z3"]["build"] = build
    if saved:
        metadata = {key: value for key, value in saved.items() if key != "results"}
        metadata.setdefault("runner_segments", [metadata["source_revision"]]).append(source_revision)
    for sample in existing:
        if sample["arm"] == "z3" and sample.get("status") in ("oom", "timeout", "killed"):
            query, size = sample["instance"].split(":")
            stopped[query] = f"{sample['status']} at {size}"
    with args.raw_jsonl.open("a" if args.resume else "w", buffering=1) as raw:
        for name in names:
            if name in results:
                continue
            reference = original_rows[name]
            query, size_text = name.split(":")
            size = int(size_text)
            case = args.work / name.replace(":", "-")
            facts = case / "facts"
            if args.suite == "scaling":
                if not (facts / "meta.json").exists():
                    subprocess.run(["node", str(ROOT / "scripts/datalog_scaling_facts.mjs"), query, size_text, str(facts)], check=True, capture_output=True)
                meta = json.loads((facts / "meta.json").read_text())
                stem, scenario, output, _ = scaling.QUERY[query]
                domain = meta["domain"]
                options = scaling.bound({**meta, "query": query, "size": size})
                rounds = args.rounds or (5 if sum(meta["facts"].values()) > 20_000_000 else 7)
            else:
                if not facts.exists():
                    if not args.ergodis:
                        parser.error("generating legacy facts requires --ergodis")
                    subprocess.run([str(args.ergodis), "emit", query, size_text, str(facts)], check=True, capture_output=True)
                stem, output = base.PROGRAM_OF[query]
                scenario, domain, options = query, size, []
                meta = {"query": query, "size": size, "domain": domain}
                rounds = args.rounds or prior["protocol"]["rounds"]
            actual_hashes = {p.name: sha(p) for p in sorted(facts.glob("*.facts"))}
            if actual_hashes != reference["fact_files_sha256"]:
                raise RuntimeError(f"{name}: regenerated facts differ from the maintained comparison")
            arms = {"ergodis": ([str(args.ergodis), "run", scenario, str(domain), str(facts)], str(args.cpu))}
            threads = 1
            if args.suite == "scaling":
                threads = reference["threads"]["ergodis"]
                arms["ergodis_n"] = ([str(args.ergodis_parallel), "run", "--threads", str(threads), scenario, str(domain), str(facts)], ",".join(str(i) for i in range(threads)))
            z3_query = scenario if args.suite == "scaling" else stem
            arms["z3"] = ([str(args.z3), z3_query, str(facts)], str(args.cpu))
            samples = {arm: [] for arm in arms if arm in selected_arms}
            status = {}
            for sample in existing:
                if sample["instance"] == name:
                    if sample.get("status") in ("oom", "timeout", "killed"):
                        status[sample["arm"]] = sample["status"]
                    else:
                        samples[sample["arm"]].append(sample)
            if query in stopped:
                status.setdefault("z3", f"not run: {stopped[query]}")
            first_hash = {}
            expected = reference["output_canonical_sha256"]
            for round_index in range(rounds):
                active = [arm for arm in arms if arm not in status]
                if not active:
                    break
                shift = round_index % len(active)
                for arm in active[shift:] + active[:shift]:
                    if arm not in samples:
                        continue
                    if any(sample["round"] == round_index for sample in samples[arm]):
                        continue
                    command, cpus = arms[arm]
                    out = case / ("out-" + arm)
                    out.mkdir(parents=True, exist_ok=True)
                    scaling.warm(facts)
                    load = base.loadavg()
                    arguments = command + [str(out)] + (options if arm != "z3" else [])
                    sample = scaling.timed(arguments, case / (arm + ".stdout"), args.timeout, cpus)
                    sample.update(instance=name, arm=arm, round=round_index, cpus=cpus, loadavg=load)
                    failure = scaling.failure_status(sample)
                    if failure == "error" and sample["exit"] in (-9, 137):
                        failure = "killed"
                    if failure:
                        sample["status"] = failure
                        raw.write(json.dumps(sample, sort_keys=True) + "\n")
                        if failure == "error":
                            raise RuntimeError(f"{name} {arm}: {sample['stderr']}")
                        status[arm] = failure
                        if arm == "z3":
                            stopped[query] = f"{failure} at {size}"
                    else:
                        answer = out / (output + ".csv")
                        raw_hash = sha(answer)
                        if first_hash.get(arm) != raw_hash:
                            digest, count = base.canonical(answer)
                            if digest != expected or count != base.line_count(answer):
                                raise RuntimeError(f"{name} {arm}: output differs or has duplicate tuples")
                            first_hash[arm] = raw_hash
                        sample.update(output_sha256=raw_hash, output_canonical_sha256=expected, output_tuples=reference["output_tuples"])
                        samples[arm].append(sample)
                    if not failure:
                        raw.write(json.dumps(sample, sort_keys=True) + "\n")
            summary = {}
            for arm in samples:
                if arm in status:
                    summary[arm] = {"status": status[arm], "completed_samples": len(samples[arm])}
                else:
                    summary[arm] = summarize(samples[arm])
                    if arm != "ergodis" and "ergodis" in samples:
                        control = {s["round"]: s for s in samples["ergodis"]}
                        pairs = [s["wall_ns"] / control[s["round"]]["wall_ns"] for s in samples[arm] if s["round"] in control]
                        if pairs:
                            summary[arm]["ratio_over_ergodis"] = base.ratio_interval(pairs)
            results[name] = {"query": query, "size": size, "domain": domain, "threads": threads,
                             "input_sha256": actual_hashes, "output_canonical_sha256": expected,
                             "output_tuples": reference["output_tuples"], "engines": summary}
            args.output.write_text(json.dumps({**metadata, "results": results}, indent=2, sort_keys=True) + "\n")
            print(name, "  ".join(f"{arm} {data['wall_ms']['median']:.1f}ms" if "wall_ms" in data else f"{arm} {data['status']}" for arm, data in summary.items()), flush=True)


if __name__ == "__main__":
    main()
