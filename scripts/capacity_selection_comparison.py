#!/usr/bin/env python3
"""Run and summarise the weighted capacity selection comparison.

`run` executes every arm serially, one process at a time, pinned to one CPU
under `choom -n 1000`, a memory cap and `perf stat -e instructions:u`. Each
repeat visits every instance and rotates the arm order. Every program stops
after a cumulative stage, so a stage's user-space instructions are the
difference between two stops of the same program on the same input:

- Ergodis (`examples/allocation_surface_bench.rs file`): preparation is
  `build` minus `load` (admission, allocation and one full build, which
  answers every budget up to the capacity); one query is `query` with 1001
  answers minus `query` with one, over 1000. With certificate retention,
  emission of the dense certificate is `emit` minus `query`. A table that
  witness retention refuses for its size keeps checkpoints, as `select` does.
- CP-SAT and CBC (`scripts/capacity_selection_control.py`): model build is
  `build` minus `load`, the solve with witness read-back is `solve` minus
  `build`.

Every completed answer's witness is replayed against the instance, and all
optimal arms must agree on the score vector and load. `summary` reduces the
raw lines to medians and prints the Markdown table. Of several raw files over
the same instances, a later one replaces the arms that it ran again.
"""

import argparse
import hashlib
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "python"))
from provenance import machine_record  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
CONTROL = Path(__file__).resolve().with_name("capacity_selection_control.py")


def read_instance(path):
    words = iter(path.read_text().split())
    k, n = int(next(words)), int(next(words))
    families = []
    for _ in range(n):
        count = int(next(words))
        families.append([(int(next(words)), [int(next(words)) for _ in range(k)]) for _ in range(count)])
    return k, families


def replay(instance, capacity, witness):
    """Score vector and load of a witness, after checking it is a selection."""
    k, families = instance
    assert len(witness) == len(families)
    score, load = [0] * k, 0
    for option, family in zip(witness, families):
        if option in (-1, 2**32 - 1):
            continue
        assert 0 <= option < len(family)
        load += family[option][0]
        score = [a + b for a, b in zip(score, family[option][1])]
    assert load <= capacity, (load, capacity)
    return score, load


def measure(command, cpu, memory, timeout):
    with tempfile.NamedTemporaryFile("r", suffix=".perf") as counts:
        wrapped = ["systemd-run", "--user", "--scope", "-q", "-p", f"MemoryMax={memory}", "-p", "MemorySwapMax=0",
                   "choom", "-n", "1000", "--", "timeout", str(timeout),
                   "perf", "stat", "-x,", "-e", "instructions:u", "-o", counts.name, "--",
                   "taskset", "-c", str(cpu)] + [str(part) for part in command]
        load = os.getloadavg()[0]
        started = time.perf_counter_ns()
        done = subprocess.run(wrapped, capture_output=True, text=True)
        wall = time.perf_counter_ns() - started
        instructions = next((int(line.split(",")[0]) for line in counts if "instructions" in line and line[0].isdigit()), None)
    record = {"exit": done.returncode, "instructions": instructions, "process_wall_ns": wall, "load_1m": load}
    lines = done.stdout.strip().splitlines()
    if done.returncode == 0 and lines:
        record["result"] = json.loads(lines[-1])
    else:
        record["stderr"] = done.stderr[-2000:]
    return record


def ergodis_runs(binary, path, capacity):
    base = [binary, "file", path, capacity, capacity]
    admitted = subprocess.run([str(part) for part in base + ["witness", "new", 1]], capture_output=True, text=True, check=True)
    kept = "checkpoints" if json.loads(admitted.stdout).get("refused") == "WorkspaceLimit" else "witness"
    witness = [("load", base + [kept, "load", 1]), ("build", base + [kept, "build", 1]),
               ("query", base + [kept, "query", 1]), ("query1001", base + [kept, "query", 1001])]
    certificate = [("build", base + ["certificate", "build", 1]), ("query", base + ["certificate", "query", 1]),
                   ("emit", base + ["certificate", "emit", 1])]
    return {"ergodis": witness, "ergodis-certificate": certificate}


def control_runs(python, path, capacity, solver, limit, stops=("load", "build", "solve")):
    return [(stop, [python, CONTROL, path, capacity, solver, stop, "--limit", limit]) for stop in stops]


def run(args):
    args.ergodis, args.python, args.instances = args.ergodis.resolve(), args.python.absolute(), args.instances.resolve()
    manifest = json.loads((args.instances / "manifest.json").read_text())
    long_names = set(args.long_instances.split(",")) if args.long_instances else set()
    host = machine_record(args.cpu)
    host["perf"] = subprocess.run(["perf", "--version"], capture_output=True, text=True).stdout.strip()
    host["python_control"] = subprocess.run([args.python, "-c", "import sys, ortools; from ortools.linear_solver import pywraplp; "
                                             "print(sys.version.split()[0], ortools.__version__, pywraplp.Solver.CreateSolver('CBC').SolverVersion())"],
                                            capture_output=True, text=True).stdout.strip()
    host["ergodis_sha256"] = hashlib.sha256(args.ergodis.read_bytes()).hexdigest()
    with open(args.raw_jsonl, "a") as raw:
        raw.write(json.dumps({"kind": "host", "date": time.strftime("%Y-%m-%d"), "cpu": args.cpu, "memory": args.memory,
                              "limit_s": args.limit, "long_limit_s": args.long_limit, "host": host,
                              "instances": manifest}) + "\n")
        for repeat in range(args.repeats):
            for index, item in enumerate(manifest):
                path, capacity = args.instances / item["file"], item["capacity"]
                instance = read_instance(path)
                arms = {**ergodis_runs(args.ergodis, path, capacity),
                        "cp-sat": control_runs(args.python, path, capacity, "cp-sat", args.limit),
                        "cbc": control_runs(args.python, path, capacity, "cbc", args.limit)}
                if item["name"] in long_names:
                    arms[f"cp-sat-{args.long_limit:g}s"] = control_runs(args.python, path, capacity, "cp-sat", args.long_limit, ("solve",))
                names = [name for name in arms if args.arms is None or name in args.arms.split(",")]
                shift = (repeat + index) % len(names)
                for arm in names[shift:] + names[:shift]:
                    for stop, command in arms[arm]:
                        record = measure(command, args.cpu, args.memory, args.timeout)
                        assert record["exit"] == 0, (item["name"], arm, stop, record)
                        result = record.get("result", {})
                        witness = result.pop("witness", None)
                        if witness is not None:
                            score, load = replay(instance, capacity, witness)
                            assert score == result.get("score", score), (item["name"], arm, score, result)
                            assert load == result.get("load", load), (item["name"], arm, load, result)
                            result.update(replayed_score=score, replayed_load=load,
                                          witness_sha256=hashlib.sha256(json.dumps(witness).encode()).hexdigest())
                        raw.write(json.dumps({"kind": "run", "repeat": repeat, "instance": item["name"], "arm": arm,
                                              "stop": stop, **record}) + "\n")
                        raw.flush()
                print(f"repeat {repeat} {item['name']} done", flush=True)


def median(values):
    values = [v for v in values if v is not None]
    return statistics.median(values) if values else None


def merged(files):
    """The header of every raw file, and the runs of the last file with each instance and arm."""
    headers, runs = [], {}
    for path in files:
        lines = [json.loads(line) for line in path.read_text().splitlines()]
        headers += [line for line in lines if line["kind"] == "host"]
        mine = {}
        for line in lines:
            if line["kind"] == "run":
                mine.setdefault((line["instance"], line["arm"]), []).append(line)
        runs.update(mine)
    assert all(header["instances"] == headers[0]["instances"] for header in headers), "the files differ in their instances"
    return headers, [line for arm in runs.values() for line in arm]


def summarise(headers, runs):
    host = headers[0]
    rows = {}
    for item in host["instances"]:
        name = item["name"]
        mine = [r for r in runs if r["instance"] == name]

        def stops(arm, stop):
            return [r for r in mine if r["arm"] == arm and r["stop"] == stop]

        def instructions(arm, stop):
            return median([r["instructions"] for r in stops(arm, stop)])

        def field(arm, stop, key):
            return median([r.get("result", {}).get(key) for r in stops(arm, stop)])

        row = {"instance": name, "families": item["families"], "capacity": item["capacity"], "k": item["k"],
               "shape": item["shape"], "unit": item["unit"]}
        refusals = {r.get("result", {}).get("refused") for r in stops("ergodis", "build")} - {None}
        answers = {}
        if refusals:
            row["ergodis"] = {"refused": sorted(refusals)}
        else:
            base = instructions("ergodis", "load")
            queried = stops("ergodis", "query")
            answers["ergodis"] = {json.dumps([r["result"]["replayed_score"], r["result"]["replayed_load"]]) for r in queried}
            row["ergodis"] = {
                "prepare_instructions": instructions("ergodis", "build") - base,
                "query_instructions": (instructions("ergodis", "query1001") - instructions("ergodis", "query")) / 1000,
                "new_ms": field("ergodis", "build", "new_ns") / 1e6,
                "build_ms": field("ergodis", "build", "build_ns") / 1e6,
                "first_query_us": field("ergodis", "query", "query_ns") / 1e3,
                "repeat_query_us": field("ergodis", "query1001", "query_repeat_ns") / 1e3 / 1000,
                "transitions": field("ergodis", "build", "transitions"),
                "workspace_bytes": field("ergodis", "build", "workspace_bytes"),
                "peak_rss_kib": field("ergodis", "query", "peak_rss_kib"),
                "runs": len(queried)}
            certificate = {r.get("result", {}).get("refused") for r in stops("ergodis-certificate", "build")} - {None}
            row["ergodis-certificate"] = {"refused": sorted(certificate)} if certificate else {
                "prepare_instructions": instructions("ergodis-certificate", "build") - base,
                "emit_instructions": instructions("ergodis-certificate", "emit") - instructions("ergodis-certificate", "query"),
                "emit_ms": field("ergodis-certificate", "emit", "emit_ns") / 1e6,
                "certificate_bytes": field("ergodis-certificate", "emit", "certificate_bytes"),
                "peak_rss_kib": field("ergodis-certificate", "emit", "peak_rss_kib")}
        for arm in sorted({r["arm"] for r in mine} - {"ergodis", "ergodis-certificate"}):
            solved = stops(arm, "solve")
            build_arm = arm if stops(arm, "build") else "cp-sat"
            summary = {"limit_s": solved[0]["result"]["limit_s"] if solved and "result" in solved[0] else None,
                       "runs": len(solved),
                       "optimal_runs": sum(1 for r in solved if r.get("result", {}).get("answer")),
                       "statuses": sorted({"/".join(t["status"] for t in r.get("result", {}).get("tiers", [])) or f"exit {r['exit']}" for r in solved}),
                       "model_build_ms": field(build_arm, "build", "build_ns") / 1e6,
                       "model_build_instructions": instructions(build_arm, "build") - instructions(build_arm, "load"),
                       "solve_ms": field(arm, "solve", "solve_ns") / 1e6,
                       "solve_instructions": instructions(arm, "solve") - instructions(build_arm, "build"),
                       "peak_rss_kib": field(arm, "solve", "peak_rss_kib")}
            last = [r["result"]["tiers"][-1] for r in solved if r.get("result", {}).get("tiers")]
            if last and not summary["optimal_runs"]:
                summary["last_tier_incumbent"] = [t["incumbent"] for t in last]
                summary["last_tier_bound"] = [t["bound"] for t in last]
            optimal = [r for r in solved if r.get("result", {}).get("answer")]
            if optimal:
                answers[arm] = {json.dumps([r["result"]["replayed_score"], r["result"]["replayed_load"]]) for r in optimal}
            row[arm] = summary
        distinct = set().union(*answers.values()) if answers else set()
        assert len(distinct) <= 1, (name, answers)
        row["answer"] = json.loads(distinct.pop()) if distinct else None
        row["agreeing_arms"] = sorted(answers)
        rows[name] = row
    hosts = [{key: header[key] for key in ("date", "cpu", "memory", "limit_s", "long_limit_s", "host")} for header in headers]
    return {"host": hosts[0], **({"later_hosts": hosts[1:]} if hosts[1:] else {}),
            "load_1m": [min(r["load_1m"] for r in runs), max(r["load_1m"] for r in runs)], "rows": rows}


def giga(value):
    return "-" if value is None else f"{value / 1e9:,.0f} G" if value >= 1e12 else f"{value / 1e9:.3g} G" if value >= 1e8 else f"{value / 1e6:.3g} M" if value >= 1e5 else f"{value / 1e3:.3g} k"


def aligned(out):
    widths = [max(len(line[i]) for line in out) for i in range(len(out[0]))]
    lines = ["| " + " | ".join(cell.ljust(width) for cell, width in zip(line, widths)) + " |" for line in out]
    return "\n".join(lines[:1] + ["|" + "|".join("-" * (width + 2) for width in widths) + "|"] + lines[1:])


def details(summary):
    """Per-stage Ergodis figures, comparator stages and statuses, and certificate costs."""
    stages = [["Instance", "Preparation", "New + build", "Transitions", "Workspace bytes", "Query", "First query", "Warm query", "Peak RSS KiB"]]
    controls = [["Instance", "Arm", "Limit s", "Optimal runs", "Tier statuses", "Model build", "Solve", "Model build + solve", "Last tier incumbent / bound", "Peak RSS KiB"]]
    certificates = [["Instance", "Preparation", "Emission", "Emission time", "Certificate bytes", "Peak RSS KiB"]]
    for name, row in summary["rows"].items():
        e, c = row["ergodis"], row.get("ergodis-certificate", {})
        if "refused" not in e:
            stages.append([name, giga(e["prepare_instructions"]), f"{e['new_ms'] + e['build_ms']:.3g} ms", f"{e['transitions']:,}",
                           f"{e['workspace_bytes']:,}", giga(e["query_instructions"]), f"{e['first_query_us']:.3g} µs",
                           f"{e['repeat_query_us']:.3g} µs", f"{e['peak_rss_kib']:,}"])
        certificates.append([name] + (["refused: " + ", ".join(c.get("refused", e.get("refused", [])))] + ["-"] * 4 if "refused" in c or "refused" in e else
                             [giga(c["prepare_instructions"]), giga(c["emit_instructions"]), f"{c['emit_ms']:.3g} ms",
                              f"{c['certificate_bytes']:,}", f"{c['peak_rss_kib']:,}"]))
        for arm, x in row.items():
            if isinstance(x, dict) and "solve_instructions" in x:
                bound = "-" if "last_tier_incumbent" not in x else f"{x['last_tier_incumbent'][0]:,} / {x['last_tier_bound'][0]:,.0f}"
                controls.append([name, arm, f"{x['limit_s']:g}", f"{x['optimal_runs']}/{x['runs']}", ", ".join(x["statuses"]),
                                 giga(x["model_build_instructions"]), giga(x["solve_instructions"]),
                                 giga(x["model_build_instructions"] + x["solve_instructions"]), bound, f"{x['peak_rss_kib']:,.0f}"])
    return "\n\n".join(aligned(t) for t in (stages, controls, certificates))


def table(summary):
    out = [["Instance", "Families", "Capacity", "k", "Ergodis preparation and one query", "Ergodis further budget",
            "CBC model build and solve", "CP-SAT model build and solve", "Optimum (score, load)"]]
    for row in summary["rows"].values():
        e = row["ergodis"]
        prep = "refused: " + ", ".join(e["refused"]) if "refused" in e else \
            f"{giga(e['prepare_instructions'] + e['query_instructions'])}, {e['new_ms'] + e['build_ms'] + e['first_query_us'] / 1e3:.3g} ms"
        query = "-" if "refused" in e else f"{giga(e['query_instructions'])}, {e['repeat_query_us']:.3g} µs"

        def control(arm):
            c = row.get(arm)
            if not c:
                return "-"
            if c["optimal_runs"] == c["runs"]:
                return f"{giga(c['model_build_instructions'] + c['solve_instructions'])}, {(c['model_build_ms'] + c['solve_ms']) / 1e3:.3g} s"
            return f"no proof in {c['limit_s']:g} s ({c['optimal_runs']}/{c['runs']} optimal; {', '.join(c['statuses'])})"

        cp = control("cp-sat")
        for arm in row:
            if arm.startswith("cp-sat-"):
                cp += f"; {arm[7:]}: " + control(arm)
        out.append([row["instance"], f"{row['families']:,}", f"{row['capacity']:,}", str(row["k"]), prep, query, control("cbc"), cp, str(row["answer"])])
    return aligned(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    runner = sub.add_parser("run")
    runner.add_argument("--ergodis", type=Path, required=True, help="release allocation_surface_bench example")
    runner.add_argument("--python", type=Path, required=True, help="interpreter with ortools==9.14.6206")
    runner.add_argument("--instances", type=Path, required=True, help="output of capacity_selection_instances.py")
    runner.add_argument("--raw-jsonl", type=Path, required=True)
    runner.add_argument("--repeats", type=int, default=3)
    runner.add_argument("--cpu", type=int, default=11)
    runner.add_argument("--memory", default="4G")
    runner.add_argument("--limit", type=float, default=60.0)
    runner.add_argument("--long-limit", type=float, default=300.0)
    runner.add_argument("--long-instances", default="")
    runner.add_argument("--timeout", type=int, default=900)
    runner.add_argument("--arms", help="comma-separated arms to run, such as ergodis,ergodis-certificate; all by default")
    summary = sub.add_parser("summary")
    summary.add_argument("raw_jsonl", type=Path, nargs="+")
    summary.add_argument("--output", type=Path)
    summary.add_argument("--details", action="store_true", help="also print stage, control and certificate tables")
    args = parser.parse_args()
    if args.command == "run":
        run(args)
        return
    result = summarise(*merged(args.raw_jsonl))
    if args.output:
        args.output.write_text(json.dumps(result, indent=1) + "\n")
    print(table(result))
    if args.details:
        print()
        print(details(result))


if __name__ == "__main__":
    main()
