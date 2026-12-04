#!/usr/bin/env python3
"""Rotated-round runner for the budget-grid comparison of the precedence surface.

Every arm answers the shortest unit-slot schedule of one instance under all
capacity vectors of its grid (16 budgets of build runners and deploy slots):

- ``surface``: one precedence surface preparation and search
  (``examples/precedence_grid_bench.rs``), list schedules and lower bounds
  only above 63 tasks;
- ``repair-dag``: the single-budget scheduler once per budget, in the same
  executable;
- ``cpsat-separate-W`` and ``cpsat-hinted-W``: CP-SAT
  (``scripts/precedence_grid_cpsat.py``) with W workers, a fresh model per
  budget or one model with warm hints;
- ``surface-large``: the surface at ``--large-capacity`` sets, a
  supplementary arm for instances the default capacity stops;
- ``z3-int`` and ``z3-bool``: Z3's ``Optimize`` per budget
  (``scripts/precedence_grid_z3.py``), integer start rounds or Boolean
  task-in-round variables.

Protocol, as for the contended repair-DAG row and the negative-control tier:
a fresh process per sample, arms in a rotated order each round, every sample
under ``choom -n 1000`` and pinned (one CPU for single-threaded arms, a fixed
CPU set for multi-worker CP-SAT). Operation clocks pay model construction
solving and original-task witness extraction after imports and input loading; parent process time is
diagnostic only. Process high-water RSS
recorded, the one-minute load average read before each sample, and raw
samples streamed to JSONL as they complete.

Time bound: every CP-SAT and Z3 budget stops at ``--cell-limit`` seconds,
and every sample at the grid's budget count times that limit plus 60 s. An
arm other than the surface whose sample hits either limit (or, for the
single-budget scheduler, its state budget) runs ``--bounded-rounds`` rounds
on that instance, since its time is then a lower bound, and is not run on
the larger rollouts with the same team count. Each random or layered
instance stands alone. The summary is always rebuilt from the raw samples;
``--append`` adds instances to an existing raw file and ``--from-raw`` only
rebuilds the summary.

Exact agreement is checked on every sample before the next: every value an
arm proves shortest must equal every other proved value for that budget, and
every arm's lower bound and schedule length must enclose it. A disagreement
stops the run.

usage: precedence_grid_comparison.py --ergodis BIN --python PY
           --instances JSON --raw-jsonl JSONL --output JSON
           [--rounds N] [--cpu C] [--cpus LIST] [--workers W]
           [--bounded-rounds N] [--cell-limit S] [--state-capacity N]
           [--large-capacity N] [--names A,B] [--arms A,B] [--append | --from-raw]
"""

from __future__ import annotations

import argparse
import json
import math
import os
import signal
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "python"))

from provenance import public_path  # noqa: E402
from run_satcomp24_portfolio import host_metadata, sha256  # noqa: E402
from datalog_z3_run import retained, cpu_controls  # noqa: E402

CONTROL = ROOT / "scripts" / "precedence_grid_cpsat.py"
Z3_CONTROL = ROOT / "scripts" / "precedence_grid_z3.py"
SCHEMA_VERSION = 1


def timing_boundary(arm: str) -> str:
    """Describe existing operation clocks without moving their endpoints."""
    common = (
        "After imports and input loading: grid preparation, model construction, "
        "solving and original-task schedule extraction; independent replay, final "
        "JSON text conversion and stdout/file output excluded. "
    )
    if arm in ("surface", "surface-large", "repair-dag"):
        return common + (
            "Includes in-memory serde_json answer/report tree construction; "
            "no separate dense-output format. State limit applies to search."
        )
    if arm.startswith("z3-"):
        return common + (
            "Includes Optimize bound text inspection, result-list construction, "
            "version lookup and partial output-dictionary construction through "
            "elapsed_ns; final JSON encoding excluded. Configured per-cell "
            "limit applies to Optimize.check(), excluding model construction."
        )
    return common + (
        "Includes capacity-domain updates and hints where applicable, result-list "
        "construction; output-dictionary construction excluded. Per-cell solve "
        "limit excludes model construction."
    )


def load_average() -> float:
    return float(Path("/proc/loadavg").read_text().split()[0])


def command_for(arm: str, args: argparse.Namespace, name: str) -> tuple[list[str], str]:
    instances = str(args.instances)
    if arm in ("surface", "repair-dag"):
        command = [str(args.ergodis), instances, name, arm, str(args.state_capacity)]
        return command, str(args.cpu)
    if arm == "surface-large":
        command = [str(args.ergodis), instances, name, "surface", str(args.large_capacity)]
        return command, str(args.cpu)
    if arm.startswith("z3-"):
        parts = arm.split("-")
        encoding = parts[1]
        workers = int(parts[2]) if len(parts) == 3 else 1
        command = [str(args.python), str(Z3_CONTROL), instances, name, encoding, str(args.cell_limit), str(workers)]
        return command, str(args.cpu) if workers == 1 else args.cpus
    _, mode, workers = arm.split("-")
    command = [str(args.python), str(CONTROL), instances, name, mode, workers, str(args.cell_limit)]
    return command, str(args.cpu) if workers == "1" else args.cpus


def sample(command: list[str], cpus: str, timeout: float) -> dict[str, object]:
    wrapped = [
        "/usr/bin/time", "-f", "ERGODISRUSAGE %M",
        "choom", "-n", "1000", "--",
        "taskset", "-c", cpus,
        *command,
    ]
    load = load_average()
    start = time.perf_counter_ns()
    # Each sample runs in its own session, so a timeout kills the measured
    # process and not only the wrappers; a survivor would share the pinned CPU
    # with every later sample.
    process = subprocess.Popen(
        wrapped, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True
    )
    try:
        stdout, stderr = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.communicate()
        return {"status": "timeout", "external_ns": int(timeout * 1e9), "load_1m": load}
    external_ns = time.perf_counter_ns() - start
    if process.returncode != 0:
        raise RuntimeError(f"{command[0]}: {stderr[-600:]}")
    peak_rss_kb = None
    for line in stderr.splitlines():
        if line.startswith("ERGODISRUSAGE "):
            peak_rss_kb = int(line.split()[1])
    payload = json.loads(stdout)
    payload.update(
        {"status": "ok", "external_ns": external_ns, "peak_rss_kb": peak_rss_kb, "load_1m": load}
    )
    return payload


def proved(record: dict[str, object]) -> list[int | None]:
    """The value each budget is proved to take, or None."""
    answers = record["answers"]
    statuses = record.get("statuses")
    values: list[int | None] = []
    for index, answer in enumerate(answers):
        if answer is None or answer[0] != answer[1]:
            values.append(None)
        elif statuses is not None and statuses[index] != "OPTIMAL":
            values.append(None)
        else:
            values.append(answer[1])
    return values


def check(name: str, records: list[dict[str, object]]) -> list[int | None]:
    """Stop on any disagreement; return the proved value of every budget."""
    complete = [r for r in records if r["status"] == "ok"]
    cells = len(complete[0]["answers"]) if complete else 0
    optimum: list[int | None] = [None] * cells
    for record in complete:
        for cell, value in enumerate(proved(record)):
            if value is None:
                continue
            if optimum[cell] is not None and optimum[cell] != value:
                raise SystemExit(
                    f"{name}: disagreement on budget {record['cells'][cell]}: "
                    f"{record['arm']} proves {value}, another arm {optimum[cell]}"
                )
            optimum[cell] = value
    for record in complete:
        for cell, answer in enumerate(record["answers"]):
            if answer is None or optimum[cell] is None:
                continue
            if not answer[0] <= optimum[cell] <= answer[1]:
                raise SystemExit(
                    f"{name}: {record['arm']} reports [{answer[0]}, {answer[1]}] on budget "
                    f"{record['cells'][cell]}, which excludes the proved {optimum[cell]}"
                )
    return optimum


def check_schedules(instance: dict, record: dict) -> int:
    """Replay extracted task starts against original precedence and capacities."""
    if record["status"] != "ok" or record.get("mode") == "too-large":
        return 0
    schedules = record["schedules"]
    assert len(schedules) == len(record["cells"]) == len(record["answers"])
    completed = proved(record)
    checked = 0
    tasks = len(instance["predecessors"])
    for cell, (starts, capacity, answer) in enumerate(zip(schedules, record["cells"], record["answers"])):
        if starts is None:
            assert completed[cell] is None, "proved optimum lacks an extracted schedule"
            continue
        assert answer is not None and len(starts) == tasks
        assert all(type(start) is int and 0 <= start < tasks for start in starts)
        assert max(starts) + 1 == answer[1]
        for task, predecessors in enumerate(instance["predecessors"]):
            assert all(starts[predecessor] < starts[task] for predecessor in predecessors)
        loads = [[0] * len(capacity) for _ in range(answer[1])]
        for task, start in enumerate(starts):
            for dimension, load in enumerate(instance["loads"][task]):
                loads[start][dimension] += load
        assert all(all(load <= bound for load, bound in zip(slot, capacity)) for slot in loads)
        checked += 1
    return checked


def ladder_of(name: str) -> str:
    """Rollouts with the same team count differ only in services per team and are
    listed smallest first; every random or layered instance stands alone."""
    family, rest = name.split("-", 1)
    return f"{family}-{rest.split('x')[0]}" if family == "rollout" else name


def limit_bound(record: dict[str, object]) -> bool:
    """The sample stopped at the time bound, or left a budget at its limit."""
    if record["status"] == "timeout":
        return True
    if any(status not in ("OPTIMAL", "INFEASIBLE") for status in record.get("statuses", [])):
        return True
    states = record.get("states")
    return isinstance(states, list) and "budget" in states


def interval(values: list[float]) -> list[float]:
    """Median with the range over rounds."""
    return [statistics.median(values), min(values), max(values)]


def summarize(records: list[dict[str, object]], cell_limit: float) -> dict[str, object]:
    ok = [r for r in records if r["status"] == "ok"]
    summary: dict[str, object] = {
        "samples": len(records),
        "timeouts": len(records) - len(ok),
        "external_ms": interval([r["external_ns"] / 1e6 for r in records]),
    }
    if ok:
        summary["peak_rss_mib"] = interval([r["peak_rss_kb"] / 1024 for r in ok])
        # Operation clocks exclude Python startup and imports. Native driver
        # clocks include preparation, solving and extracted schedules after source loading.
        summary["internal_ms"] = interval([r["elapsed_ns"] / 1e6 for r in ok])
        if "timing_boundary" in ok[0]:
            boundaries = {r["timing_boundary"] for r in ok}
            assert len(boundaries) == 1, "mixed operation boundaries"
            summary["timing_boundary"] = boundaries.pop()
        if "parent_witness_replay_ns" in ok[0]:
            summary["independent_replay_ms"] = interval(
                [r["parent_witness_replay_ns"] / 1e6 for r in ok]
            )
        if "cell_ns" in ok[0]:
            # Native cell timers omit schedule conversion; CP-SAT hinted
            # timers omit the shared model built before the cell loop.
            summary["solve_ms"] = interval([sum(r["cell_ns"]) / 1e6 for r in ok])
        proofs = [sum(v is not None for v in proved(r)) for r in ok]
        summary["budgets_proved"] = [min(proofs), max(proofs)]
        summary["mode"] = ok[0].get("mode")
        if "witnesses_replayed" in ok[0]:
            summary["witnesses_replayed"] = [min(r["witnesses_replayed"] for r in ok), max(r["witnesses_replayed"] for r in ok)]
        for key in ("states", "open_cells"):
            if key in ok[0] and not isinstance(ok[0][key], list):
                summary[key] = ok[0][key]
        if isinstance(ok[0].get("states"), list):
            summary["cells_at_state_budget"] = max(r["states"].count("budget") for r in ok)
        statuses = ok[0].get("statuses")
        if statuses is not None:
            # A cell that is not proved optimal stopped at the per-cell limit.
            summary["cells_at_limit"] = [
                min(sum(s != "OPTIMAL" for s in r["statuses"]) for r in ok),
                max(sum(s != "OPTIMAL" for s in r["statuses"]) for r in ok),
            ]
            summary["time_is_lower_bound"] = any(
                s != "OPTIMAL" for r in ok for s in r["statuses"]
            )
            summary["cell_limit_s"] = cell_limit
    return summary


def stopped_arms(records: list[dict[str, object]], order: list[str]) -> dict[str, dict[str, str]]:
    """Per ladder, the arms bound by the time limit and the first instance that bound them."""
    stopped: dict[str, dict[str, str]] = {}
    for name in order:
        for record in records:
            if record["instance"] != name or record["arm"] == "surface":
                continue
            if limit_bound(record):
                stopped.setdefault(ladder_of(name), {}).setdefault(record["arm"], name)
    return stopped


def measure(
    args: argparse.Namespace,
    names: list[str],
    arms: list[str],
    timeout: float,
    existing: list[dict[str, object]],
) -> None:
    by_name = {instance["name"]: instance for instance in json.loads(args.instances.read_text())}
    stopped = stopped_arms(existing, list(dict.fromkeys(r["instance"] for r in existing)))
    args.raw_jsonl.parent.mkdir(parents=True, exist_ok=True)
    with args.raw_jsonl.open("a" if args.append else "w", buffering=1) as raw:
        for name in names:
            skipped = stopped.setdefault(ladder_of(name), {})
            active = [arm for arm in arms if arm not in skipped]
            samples: dict[str, list[dict[str, object]]] = {arm: [] for arm in active}
            quota = {arm: args.rounds for arm in active}
            for round_index in range(args.rounds):
                runnable = [arm for arm in active if len(samples[arm]) < quota[arm]]
                if not runnable:
                    break
                shift = round_index % len(runnable)
                for arm in runnable[shift:] + runnable[:shift]:
                    command, cpus = command_for(arm, args, name)
                    record = sample(command, cpus, timeout)
                    record["timing_boundary"] = timing_boundary(arm)
                    replay_started = time.perf_counter_ns()
                    record["witnesses_replayed"] = check_schedules(by_name[name], record)
                    record["parent_witness_replay_ns"] = time.perf_counter_ns() - replay_started
                    record.update({"instance": name, "arm": arm, "round": round_index, "cpus": cpus})
                    raw.write(json.dumps(record, sort_keys=True) + "\n")
                    samples[arm].append(record)
                    if arm != "surface" and limit_bound(record):
                        quota[arm] = min(quota[arm], args.bounded_rounds)
                    check(name, [r for records in samples.values() for r in records])
            for arm in active:
                if arm != "surface" and any(limit_bound(r) for r in samples[arm]):
                    skipped.setdefault(arm, name)
            line = "  ".join(
                f"{arm} " + (f"{statistics.median(r['elapsed_ns'] for r in samples[arm] if 'elapsed_ns' in r) / 1e6:.1f}ms" if any('elapsed_ns' in r for r in samples[arm]) else 'timeout')
                for arm in active
            )
            print(f"{name:<18} {line}", flush=True)


def build_results(
    records: list[dict[str, object]],
    order: list[str],
    arms: list[str],
    by_name: dict[str, dict],
    cell_limit: float,
) -> dict[str, object]:
    """Summaries of every measured instance, in instance-file order, from the raw samples."""
    measured = [name for name in order if any(r["instance"] == name for r in records)]
    stopped = stopped_arms(records, measured)
    results: dict[str, object] = {}
    for name in measured:
        mine = [r for r in records if r["instance"] == name]
        optimum = check(name, mine)
        summaries: dict[str, object] = {}
        for arm in arms:
            samples = [r for r in mine if r["arm"] == arm]
            if samples:
                summaries[arm] = summarize(samples, cell_limit)
            else:
                bound_on = stopped.get(ladder_of(name), {}).get(arm)
                summaries[arm] = {"not_run": f"bound by the time limit on {bound_on}"}
        instance = by_name[name]
        results[name] = {
            "family": instance["family"],
            "tasks": instance["tasks"],
            "optimum": optimum,
            "arms": summaries,
        }
    return results


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--ergodis", type=Path, required=True)
    parser.add_argument("--python", type=Path, required=True)
    parser.add_argument("--instances", type=Path, required=True)
    parser.add_argument("--raw-jsonl", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=7)
    parser.add_argument("--bounded-rounds", type=int, default=3)
    parser.add_argument("--cpu", type=int, default=3)
    parser.add_argument("--cpus", default="0-7")
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--cell-limit", type=float, default=5.0)
    parser.add_argument("--state-capacity", type=int, default=1 << 19)
    parser.add_argument("--large-capacity", type=int, default=1 << 22)
    parser.add_argument("--names")
    parser.add_argument("--arms")
    parser.add_argument(
        "--append", action="store_true", help="add samples to the raw file instead of replacing it"
    )
    parser.add_argument(
        "--from-raw", action="store_true", help="only rebuild the summary from the raw file"
    )
    args = parser.parse_args()

    if args.ergodis.with_name("MANIFEST.tsv").exists():
        build = retained(args.ergodis)
    else:
        # Ordinary builds remain usable, without inventing a source revision.
        build = {"sha256": sha256(args.ergodis), "source_revision": None,
                 "source_dirty": None, "compiler": None, "profile": None,
                 "features": None, "provenance": "binary hash only; build record absent"}
    build["recipe"] = "nix develop path:./nix -c cargo build --release --example precedence_grid_bench"
    controls_before = None if args.from_raw else cpu_controls(args.cpu)
    instances = json.loads(args.instances.read_text())
    names = args.names.split(",") if args.names else [i["name"] for i in instances]
    by_name = {i["name"]: i for i in instances}
    arms = (
        args.arms.split(",")
        if args.arms
        else [
            "surface",
            "repair-dag",
            "cpsat-separate-1",
            "cpsat-hinted-1",
            f"cpsat-separate-{args.workers}",
            f"cpsat-hinted-{args.workers}",
            "z3-int",
            "z3-bool",
        ]
    )
    # --workers 1 shares the explicit one-worker arms; never run them twice.
    arms = list(dict.fromkeys(arms))
    cells = math.prod(by_name[names[0]]["maxima"])
    # The Rust arms stop by state capacity; the bound only guards a hang.
    timeout = cells * args.cell_limit + 60.0

    existing: list[dict[str, object]] = []
    if (args.append or args.from_raw) and args.raw_jsonl.exists():
        existing = [json.loads(line) for line in args.raw_jsonl.read_text().splitlines() if line]
    if not args.from_raw:
        measure(args, names, arms, timeout, existing)
    records = [json.loads(line) for line in args.raw_jsonl.read_text().splitlines() if line]
    if any(record["status"] == "ok" and record.get("mode") != "too-large" and "witnesses_replayed" not in record for record in records):
        raise SystemExit("operation cohort lacks source-replayed schedules; use the original runner for historical records")
    order = [i["name"] for i in instances]
    # Supplementary arms, such as the surface at a larger state capacity,
    # are summarized wherever they were measured.
    extra = sorted({r["arm"] for r in records} - set(arms))
    results = build_results(records, order, arms + extra, by_name, args.cell_limit)
    for result in results.values():
        for arm in extra:
            if "not_run" in result["arms"][arm]:
                result["arms"][arm] = {"not_run": "supplementary arm"}
    loads = [r["load_1m"] for r in records]

    value = {
        "schema_version": SCHEMA_VERSION,
        "comparison": "precedence surface budget grid against CP-SAT, Z3 and the single-budget scheduler",
        "host": host_metadata(args.cpu),
        "protocol": (
            "fresh process per sample; arms in an order rotated each round; every sample "
            "under choom -n 1000; single-threaded arms pinned to one CPU, multi-worker "
            "CP-SAT to a fixed CPU set; operation clocks after imports and input loading "
            "include preparation, model construction, solving and witness extraction; "
            "parent process clocks are diagnostic only; original schedules replayed "
            "outside operation clocks; process high-water RSS; one-minute load "
            "average before each sample; medians with the range over rounds; exact "
            "agreement checked on every budget of every sample"
        ),
        "parameters": {
            "rounds": args.rounds,
            "bounded_rounds": args.bounded_rounds,
            "cpu": args.cpu,
            "cpus_multi_worker": args.cpus,
            "workers": args.workers,
            "cell_limit_s": args.cell_limit,
            "sample_timeout_s": timeout,
            "state_capacity": args.state_capacity,
            "large_capacity": args.large_capacity,
            "arms": arms,
        },
        "load_1m": interval(loads),
        "instances": {"path": public_path(args.instances), "sha256": sha256(args.instances)},
        "ergodis": {"path": public_path(args.ergodis), **build},
        "runner_sha256": sha256(Path(__file__)),
        "cpu_controls_before_driver": controls_before,
        "cpu_controls_after_driver": cpu_controls(args.cpu),
        "control": {
            "name": "OR-Tools 9.14.6206 CP-SAT, unit intervals and cumulative capacities",
            "source": public_path(CONTROL),
            "sha256": sha256(CONTROL),
        },
        "z3_control": {
            "name": "Z3 4.16.0 Optimize (z3-solver 4.16.0.0, the version the flake's nixpkgs provides)",
            "source": public_path(Z3_CONTROL),
            "sha256": sha256(Z3_CONTROL),
        },
        "results": results,
    }
    args.output.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")


if __name__ == "__main__":
    main()
