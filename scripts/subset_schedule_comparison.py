#!/usr/bin/env python3
"""Generate and compare exact subset-sum and resource-choice families.

Fresh processes use rotated arm order and pinned CPU budgets. Competitive
operation clocks exclude imports and input loading; parent wall time is diagnostic. Native
witnesses and closing integer duals are independently checked before summaries.
"""

import argparse
import hashlib
import json
import os
import re
import resource
from pathlib import Path
import signal
import statistics
import subprocess
import tempfile
import threading
import time

import datalog_z3_run as provenance

SCHEDULER_OPTIMA = {"schedule-12-9-109": 6, "schedule-18-9-109": 10, "schedule-24-9-73": 13}


class SplitMix64:
    def __init__(self, seed):
        self.state = seed

    def below(self, bound):
        mask = (1 << 64) - 1
        zone = mask - mask % bound
        while True:
            self.state = (self.state + 0x9E3779B97F4A7C15) & mask
            value = self.state
            value = ((value ^ (value >> 30)) * 0xBF58476D1CE4E5B9) & mask
            value = ((value ^ (value >> 27)) * 0x94D049BB133111EB) & mask
            value ^= value >> 31
            if value < zone:
                return value % bound


def emit_rows(binary, names):
    return [json.loads(subprocess.check_output([binary, "emit", name], text=True)) for name in names]


def generate(binary):
    rows = [json.loads(subprocess.check_output([binary, "emit", name], text=True)) for name in ("L2", "L3")]
    for seed in (41, 73, 109):
        for items, magnitude, signed in ((24, 200_000, False), (40, 200_000, False), (48, 200_000, False), (32, 2_000_000, False), (24, 200_000, True)):
            rng = SplitMix64(seed)
            weights = [1 + rng.below(magnitude) for _ in range(items)]
            if signed:
                weights = [-w if i % 3 == 0 else w for i, w in enumerate(weights)]
            weights.sort()
            rows.append({"row": f"sum-{items}-{magnitude}-{seed}" + ("-signed" if signed else ""), "kind": "subset_sum", "weights": weights, "target": sum(weights[::3]), "seed": seed})
        for demands, magnitude in ((12, 9), (18, 9), (24, 9), (18, 27)):
            rng = SplitMix64(seed)
            families = [[[1 + rng.below(magnitude) for _ in range(6)] for _ in range(4)] for _ in range(demands)]
            capacity = 40 * demands * magnitude // (18 * 9)
            rows.append({"row": f"schedule-{demands}-{magnitude}-{seed}", "kind": "scheduler", "capacities": [capacity] * 6, "families": families, "grading": None, "seed": seed})
    return rows


def subset_oracle(instance):
    # Python's arbitrary-width integers implement the exact reachable set. A
    # negative item shifts the origin rather than truncating negative sums.
    reachable, minimum = 1, 0
    for weight in instance["weights"]:
        reachable |= reachable << abs(weight)
        minimum += min(weight, 0)
    offset = instance["target"] - minimum
    return int(offset >= 0 and bool(reachable >> offset & 1))


def check_assignment(instance, assignment):
    if instance["kind"] == "subset_sum":
        assert len(set(assignment)) == len(assignment)
        assert all(0 <= item < len(instance["weights"]) for item in assignment)
        assert sum(instance["weights"][item] for item in assignment) == instance["target"]
        return
    used = set()
    loads = [0] * len(instance["capacities"])
    for choice in assignment:
        demand, option = choice["demand"], choice["option"]
        assert demand not in used and 0 <= demand < len(instance["families"])
        used.add(demand)
        assert 0 <= option < len(instance["families"][demand])
        for coordinate, load in enumerate(instance["families"][demand][option]):
            loads[coordinate] += load
    assert all(load <= capacity for load, capacity in zip(loads, instance["capacities"]))


def check_native(instance, record, expected):
    """Check a native record; True when the Python side replayed its witness.

    The repeated-type subset route and the graded weighted-repair route emit
    no witness here: the native driver replays its subset witness or its
    assignment and every dominance record in process, inside the clock, and
    the runner checks the answer against the oracle or the other exact arms.
    """
    if record["status"] == "ok" and instance["kind"] == "subset_sum" and "witness_words" not in record:
        assert record["answer"] == expected
        return False
    if record["status"] == "ok" and instance["kind"] == "scheduler" and "assignment" not in record:
        dominance = record["dominance"]
        assert dominance["verified"] == dominance["pruned_states"]
        return False
    if instance["kind"] == "scheduler" and record["status"] == "uncertified":
        check_assignment(instance, record["assignment"])
        assert len(record["assignment"]) == record["answer"]
    if record["status"] != "ok":
        return False
    if instance["kind"] == "subset_sum":
        assert record["answer"] == expected
        if record["answer"]:
            words = record["witness_words"]
            assert len(words) == (len(instance["weights"]) + 63) // 64
            assignment = [i for i in range(len(instance["weights"])) if words[i // 64] >> (i % 64) & 1]
            check_assignment(instance, assignment)
            assert not len(instance["weights"]) % 64 or words[-1] >> (len(instance["weights"]) % 64) == 0
    else:
        check_assignment(instance, record["assignment"])
        if record.get("partition_certified"):
            from check_scheduler_partition import verify
            return verify(instance, record)
        multipliers = record["multipliers"]
        assert len(multipliers) == len(instance["capacities"]) and all(y >= 0 for y in multipliers)
        numerator = sum(c * y for c, y in zip(instance["capacities"], multipliers))
        for options in instance["families"]:
            numerator += max(0, max(4096 - sum(load * y for load, y in zip(option, multipliers)) for option in options))
        assert numerator // 4096 == record["answer"] == len(record["assignment"])
    return True


def write_native_input(instance, path):
    """Lossless typed transport; JSON parsing and loading stay outside clocks."""
    parts = [instance["row"], instance["kind"]]
    if instance["kind"] == "subset_sum":
        parts += [instance["target"], len(instance["weights"]), *instance["weights"]]
    else:
        assert instance.get("grading") is None, "native control requires ungraded demands"
        parts += [len(instance["capacities"]), *instance["capacities"], len(instance["families"])]
        for family in instance["families"]:
            parts.append(len(family))
            for option in family:
                assert len(option) == len(instance["capacities"])
                parts += option
    path.write_text(" ".join(map(str, parts)) + "\n")


def check_control(instance, record, expected):
    if record["status"] == "ok" and expected is not None:
        assert record["answer"] == expected
    if record["answer"] is None:
        return
    if instance["kind"] == "subset_sum":
        assert record["answer"] == expected
        if record["answer"]:
            check_assignment(instance, record["assignment"])
    else:
        check_assignment(instance, record["assignment"])
        assert len(record["assignment"]) == record["answer"]
    if "objective_lower_bound" in record:
        lower, upper = record["objective_lower_bound"], record["objective_upper_bound"]
        assert lower <= record["answer"] <= upper
        if record["status"] == "ok":
            assert lower == upper == record["answer"]


def describe_clock(instance, name, record):
    """Describe the existing elapsed clock without moving any timed work."""
    if record.get("clock") in ("dense-output-v1", "compact-output-v1"):
        dense = record["clock"] == "dense-output-v1"
        return {"id": "E-DENSE" if dense else "C-COMPACT", "clock": "elapsed_ns",
                "description": ("Instance/workspace construction, solving, full witness and certificate construction, "
                    + ("common dense" if dense else "control compact")
                    + " output into a byte buffer and successful flush. Runtime/import startup, input reading and prepared source fingerprints are excluded. JSON/text conversion, output hashing, independent checking and final stdout/file presentation follow completion."),
                "result_format": record["result_format"]}
    excluded = " Runtime/import startup, input loading and stdout/file output are excluded."
    if name.startswith("ergodis"):
        if record.get("route") == "partition-bound":
            code = "E-P"
            included = "Source compilation, workspace preparation, assignment solving, partition certificate construction, complete JSON value-tree construction (including proof nodes and assignment), the /proc/self/status read and compiled.fingerprint(). In-memory certificate checking is subtracted from elapsed_ns and reported separately as replay_ns. JSON text encoding is excluded."
        elif instance["kind"] == "subset_sum":
            code = "E-S"
            included = "Plan compilation, workspace preparation, solving into witness words, method-name formatting and partial JSON record construction through the elapsed capture. In-memory witness checking is subtracted from elapsed_ns and reported separately as replay_ns. Remaining JSON value construction and JSON text encoding are excluded."
        elif record.get("route") == "certified-bound":
            code = "E-C"
            included = "Workspace preparation, assignment solving, certificate construction and in-memory certificate checking. JSON value construction and text encoding are excluded."
        else:
            code = "E-A"
            included = "Source compilation, workspace preparation, solving, assignment/certificate extraction, in-memory checking and dominance-summary JSON value construction. Final record construction and JSON text encoding are excluded."
    elif name.startswith("native-"):
        code = "N-FD" if "-fd-" in name else "N"
        included = "Solver setup, model construction, solving, compact assignment extraction and numeric result extraction. Independent witness checking, final JSON/text conversion and solver-statistics text conversion are excluded."
        if code == "N-FD":
            included += " Finite-domain decision check-log JSON text construction and unknown-reason extraction are included."
        elif name.startswith("native-z3-") and instance["kind"] == "scheduler":
            included += " Objective-bound text inspection for exactness is included."
    else:
        code = "P-FD" if name.startswith("z3-fd-") else "P-Z3" if name.startswith("z3-") else "P-CP"
        included = "Model/solver construction, solving and assignment extraction into Python lists/dictionaries. Independent witness checking, final JSON/text encoding and solver-statistics text conversion are excluded."
        if code == "P-FD":
            included += " Decision check dictionaries, status text and unknown-reason extraction are included."
        elif code == "P-Z3" and instance["kind"] == "scheduler":
            included += " Objective-bound text inspection for exactness is included."
    if "cp-sat-" in name:
        included += " When worker_search_log is populated, solver search-log formatting is included."
        included += " The solver limit applies to solve only; model construction is outside that limit but inside elapsed_ns."
    if "z3-" in name:
        if "-maxsat-" in name or "-fd-" in name:
            included += " The deadline includes model construction and solving."
        else:
            included += " The solver limit applies to solve only; model construction is outside that limit but inside elapsed_ns."
        if name.startswith("z3-") and not name.startswith(("z3-fd-", "z3-maxsat-")):
            included += " Witness extraction calls model() per variable inside elapsed_ns."
    return {"id": code, "clock": "elapsed_ns", "description": included + excluded}


def annotate_clock(instance, name, record):
    if "elapsed_ns" in record:
        record["timing_boundary"] = describe_clock(instance, name, record)
    for warmup in record.get("warmup_records", []):
        annotate_clock(instance, name, warmup)


def classify_workers(record, workers):
    """Classify the observed operation, without equating live threads to work."""
    elapsed = int(record.get("elapsed_ns", 0))
    cpu = record.get("operation_cpu_user_ns", 0) + record.get("operation_cpu_system_ns", 0)
    peak = record.get("peak_live_threads", 0)
    if record["status"] in ("error", "refused") or elapsed <= 0 or not cpu or not peak:
        return {"classification": "unsupported", "reason": record.get("reason", record.get("detail", "Operation CPU or live-thread evidence is unavailable.")),
                "parallel_status": "refused"}
    ratio = cpu / elapsed
    parallel = workers > 1 and ratio > 1.10 and peak > 1
    classification = "using its workers" if workers == 1 or parallel else "serial in practice"
    return {"classification": classification, "cpu_wall_ratio": ratio,
            "parallel_status": "supported" if workers == 1 or parallel else "refused",
            "reason": f"Operation CPU/wall ratio {ratio:.3f}; peak {peak} live process threads. The 1.10 threshold requires at least ten per cent more CPU time than serial wall time to avoid treating small clock/accounting differences as parallel work; multiple live threads are also required."}


def cp_sat_worker_list(log):
    rows = []
    for line in log.splitlines():
        match = re.search(r"(\d+) (full problem|first solution|interleaved) subsolvers?: \[([^\]]*)\]", line)
        if match:
            rows.append({"category": match[2], "count": int(match[1]),
                         "names": [name.strip() for name in match[3].split(",") if name.strip()]})
    return rows


def run(command, workers, timeout, observe_workers=False):
    cpus = "3" if workers == 1 else "0-7"
    wrapped = ["choom", "-n", "1000", "--", "taskset", "-c", cpus, *command]
    load_before = os.getloadavg()
    usage_before = resource.getrusage(resource.RUSAGE_CHILDREN)
    started = time.perf_counter_ns()
    process = subprocess.Popen(wrapped, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
    stopped, peak = threading.Event(), [1]

    def watch_threads():
        while not stopped.is_set():
            try:
                with os.scandir(f"/proc/{process.pid}/task") as tasks:
                    peak[0] = max(peak[0], sum(1 for _ in tasks))
            except OSError:
                pass
            stopped.wait(0.001)

    watcher = threading.Thread(target=watch_threads, daemon=True) if observe_workers else None
    if watcher:
        watcher.start()
    timed_out = False
    try:
        stdout, stderr = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        timed_out = True
        os.killpg(process.pid, signal.SIGKILL)
        stdout, stderr = process.communicate()
    finally:
        stopped.set()
        if watcher:
            watcher.join()
    external = time.perf_counter_ns() - started
    usage_after = resource.getrusage(resource.RUSAGE_CHILDREN)
    # This runner waits for exactly one child at a time; the children-usage
    # difference is that child's user/system CPU, including runtime startup.
    diagnostic = {"external_ns": external, "stderr": stderr, "load_average_before": load_before,
                  "load_average": os.getloadavg(),
                  "child_cpu_user_ns": round((usage_after.ru_utime-usage_before.ru_utime)*1e9),
                  "child_cpu_system_ns": round((usage_after.ru_stime-usage_before.ru_stime)*1e9)}
    if timed_out:
        record = {"status": "timeout", "answer": None, "detail": f"process exceeded {timeout} seconds"}
    elif process.returncode:
        record = {"status": "error", "answer": None, "detail": stderr[-1000:]}
    else:
        operations = [json.loads(line) for line in stdout.splitlines()]
        record = operations[-1]
        if len(operations) > 1:
            record["warmup_records"] = operations[:-1]
    record.update(diagnostic)
    if observe_workers:
        record["peak_live_threads"] = peak[0]
        record["worker_use"] = classify_workers(record, workers)
        if "worker_search_log" in record:
            record["cp_sat_worker_list"] = cp_sat_worker_list(record["worker_search_log"])
    return record


def summarize(samples):
    ok = [r for r in samples if r["status"] == "ok"]
    fields = {"samples": len(samples), "completed": len(ok), "status": next((r["status"] for r in samples if r["status"] != "ok"), "ok")}
    timing_samples = [r for r in samples if "worker_use" not in r]
    fields.update(timing_samples=len(timing_samples), excluded_worker_probe_samples=len(samples)-len(timing_samples))
    for field in ("external_ns", "elapsed_ns", "setup_ns", "construction_ns", "solve_ns", "extraction_ns", "serialization_ns", "checking_ns", "replay_ns", "independent_checking_ns", "peak_rss_kib", "work"):
        values = [int(r[field]) for r in timing_samples if field in r]
        if values:
            fields[field] = {"median": statistics.median(values), "minimum": min(values), "maximum": max(values)}
    with_replay = [int(r["elapsed_ns"])+int(r["replay_ns"]) for r in timing_samples if "elapsed_ns" in r and "replay_ns" in r]
    if with_replay:
        fields["elapsed_with_replay_ns"] = {"median": statistics.median(with_replay), "minimum": min(with_replay), "maximum": max(with_replay)}
    answers = {r["answer"] for r in ok}
    assert len(answers) <= 1
    fields["answer"] = next(iter(answers)) if answers else None
    clocks = [r["timing_boundary"] for r in samples if "timing_boundary" in r]
    if clocks:
        assert all(clock == clocks[0] for clock in clocks)
        fields["timing_boundary"] = clocks[0]
    probes = [r for r in samples if "worker_use" in r]
    if probes:
        assert len(probes) == 1
        fields["worker_use"] = probes[0]["worker_use"]
        classification = fields["worker_use"]["classification"]
        budget = probes[0]["workers"]
        ratio = fields["worker_use"].get("cpu_wall_ratio")
        measured = f", {ratio:.2f} average busy CPUs" if ratio is not None else ""
        label = ("Serial execution" if classification == "serial in practice" else
                 "Parallel execution observed" if budget > 1 and classification == "using its workers" else
                 "One worker" if classification == "using its workers" else "Unsupported")
        fields["worker_label"] = f"{label}{measured} (configured budget {budget})"
    return fields


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ergodis", required=True)
    parser.add_argument("--python")
    parser.add_argument("--native-cpsat", type=Path)
    parser.add_argument("--native-z3", type=Path)
    parser.add_argument("--encoding-alternatives", action="store_true")
    parser.add_argument("--audit-workers", action="store_true")
    parser.add_argument("--ergodis-warm", action="store_true")
    parser.add_argument("--instances", required=True, type=Path)
    parser.add_argument("--generate", action="store_true")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--raw-jsonl", type=Path)
    parser.add_argument("--names")
    parser.add_argument("--rounds", type=int, default=7)
    parser.add_argument("--limit", type=float, default=5)
    parser.add_argument("--z3-encoding", choices=("pb", "int", "both", "fd", "all"), default="both")
    parser.add_argument("--scheduler-method", choices=("auto", "partition"), default="auto")
    parser.add_argument("--subset-z3-encodings", default="pb", help="comma-separated subset feasibility encodings: pb,bv")
    parser.add_argument("--emit-rows", help="with --generate, write these rows from the native driver's emit instead of the generated families")
    parser.add_argument("--solvers", default="cp-sat,z3", help="comma-separated competitor solvers: cp-sat,z3")
    parser.add_argument("--workers", default="1,8", help="comma-separated competitor worker budgets: 1,8")
    args = parser.parse_args()
    os.sched_setaffinity(0, {11})
    solvers = tuple(args.solvers.split(","))
    worker_budgets = tuple(int(w) for w in args.workers.split(","))
    if not solvers or any(solver not in ("cp-sat", "z3") for solver in solvers):
        parser.error("solvers must be cp-sat, z3 or cp-sat,z3")
    if not worker_budgets or any(w not in (1, 8) for w in worker_budgets):
        parser.error("worker budgets must be 1, 8 or 1,8")
    subset_encodings = tuple(args.subset_z3_encodings.split(","))
    if not subset_encodings or len(set(subset_encodings)) != len(subset_encodings) or any(encoding not in ("pb", "bv") for encoding in subset_encodings):
        parser.error("subset encodings must be pb, bv or pb,bv")
    if args.generate:
        rows = emit_rows(args.ergodis, args.emit_rows.split(",")) if args.emit_rows else generate(args.ergodis)
        args.instances.write_text(json.dumps(rows, indent=2) + "\n")
        return
    assert args.python and args.output and args.raw_jsonl
    build = provenance.retained(Path(args.ergodis))
    build["recipe"] = "nix develop path:./nix -c cargo build --release --example negative_control_tier"
    runner_sha256 = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    host = provenance.machine_record()
    controls_before = provenance.cpu_controls()
    instances = json.loads(args.instances.read_text())
    if args.names:
        names = set(args.names.split(","))
        instances = [i for i in instances if i["row"] in names]
        assert {i["row"] for i in instances} == names
    native_builds = {}
    for name, binary in (("cp-sat", args.native_cpsat), ("z3", args.native_z3)):
        if binary:
            native_builds[name] = json.loads(binary.with_suffix(".build.json").read_text())
            assert native_builds[name]["binary_sha256"] == hashlib.sha256(binary.read_bytes()).hexdigest()
            for source, expected_hash in native_builds[name]["sources"].items():
                assert hashlib.sha256((Path(__file__).resolve().parent.parent / source).read_bytes()).hexdigest() == expected_hash
    process_limits = {"cold": args.limit + 10, "warm": 2 * args.limit + 10}
    results = {}
    control = str(Path(__file__).with_name("subset_schedule_control.py"))
    with tempfile.TemporaryDirectory(prefix="subset-schedule-comparison-") as temporary, args.raw_jsonl.open("w", buffering=1) as raw:
        for instance in instances:
            path = Path(temporary) / "instance.json"
            path.write_text(json.dumps(instance))
            native_path = Path(temporary) / "instance.txt"
            if args.native_cpsat or args.native_z3:
                write_native_input(instance, native_path)
            expected = subset_oracle(instance) if instance["kind"] == "subset_sum" else SCHEDULER_OPTIMA.get(instance["row"])
            method = args.scheduler_method if instance["kind"] == "scheduler" else "auto"
            arms = [("ergodis", [args.ergodis, "solve-file", str(path), "1", method], 1)]
            if args.ergodis_warm:
                arms.append(("ergodis-warm", [args.ergodis, "solve-file-warm", str(path), "1", method], 1))
            for workers in worker_budgets:
                if "cp-sat" in solvers:
                    arms.append((f"cp-sat-{workers}", [args.python, control, str(path), "cp-sat", "--workers", str(workers), "--limit", str(args.limit)], workers))
                    if args.encoding_alternatives and instance["kind"] == "scheduler":
                        arms.append((f"cp-sat-linear-{workers}", [args.python, control, str(path), "cp-sat", "--workers", str(workers), "--encoding", "linear", "--limit", str(args.limit)], workers))
                if "z3" not in solvers:
                    continue
                encodings = ("pb", "int", "fd") if instance["kind"] == "scheduler" and args.z3_encoding == "all" else ("pb", "int") if instance["kind"] == "scheduler" and args.z3_encoding == "both" else (args.z3_encoding,) if instance["kind"] == "scheduler" else subset_encodings
                if args.encoding_alternatives:
                    encodings += ("linear", "maxsat")
                for encoding in encodings:
                    arms.append((f"z3-{encoding}-{workers}", [args.python, control, str(path), "z3", "--workers", str(workers), "--encoding", encoding, "--limit", str(args.limit)], workers))
            for workers in worker_budgets:
                native = []
                if args.native_cpsat and "cp-sat" in solvers:
                    native.append(("cp-sat", "pb", args.native_cpsat))
                    if args.encoding_alternatives and instance["kind"] == "scheduler":
                        native.append(("cp-sat", "linear", args.native_cpsat))
                if args.native_z3 and "z3" in solvers:
                    encodings = (("pb", "int", "fd") if args.z3_encoding == "all" else
                                 ("pb", "int") if args.z3_encoding == "both" else
                                 (args.z3_encoding,)) if instance["kind"] == "scheduler" else subset_encodings
                    if args.encoding_alternatives:
                        encodings += ("linear", "maxsat")
                    for encoding in encodings:
                        native.append(("z3", encoding, None if encoding == "bv" else args.native_z3))
                for solver, encoding, binary in native:
                    for boundary, repetitions in (("cold", 1), ("warm", 2)):
                        arms.append((f"native-{solver}-{encoding}-{workers}-{boundary}",
                                     [str(binary), str(native_path), str(workers), str(args.limit), encoding, str(repetitions)] if binary else None, workers))
            samples = {name: [] for name, _, _ in arms}
            for round_index in range(args.rounds):
                order = arms[round_index % len(arms):] + arms[:round_index % len(arms)]
                if round_index % 2:
                    order = list(reversed(order))
                for name, command, workers in order:
                    prior = samples[name]
                    if prior and prior[-1]["status"] == "refused":
                        continue
                    if len(prior) >= 3 and any(r["status"] != "ok" for r in prior):
                        continue
                    observed = args.audit_workers and round_index == 0 and not name.startswith("ergodis")
                    if observed and command:
                        if name.startswith("native-cp-sat-"):
                            command = [*command, "probe-workers"]
                        elif name.startswith("cp-sat-"):
                            command = [*command, "--probe-workers"]
                    record = run(command, workers, process_limits["warm" if name.endswith("-warm") else "cold"], observe_workers=observed) if command else {
                        "status": "refused", "answer": None,
                        "reason": "Native range-safe bit-vector subset port is not implemented; only the existing pseudo-Boolean subset model was ported.",
                    }
                    record.update(row=instance["row"], arm=name, round=round_index, workers=workers, boundary="warm" if name.endswith("-warm") else "cold")
                    annotate_clock(instance, name, record)
                    if observed and "worker_use" not in record:
                        record["worker_use"] = classify_workers(record, workers)
                    if record["status"] == "ok" and expected is not None:
                        assert record["answer"] == expected
                    if name.startswith("ergodis"):
                        record["independently_checked"] = check_native(instance, record, expected)
                        for warmup in record.get("warmup_records", []):
                            assert check_native(instance, warmup, expected)
                    else:
                        check_started = time.perf_counter_ns()
                        check_control(instance, record, expected)
                        for warmup in record.get("warmup_records", []):
                            check_control(instance, warmup, expected)
                        record["independent_checking_ns"] = time.perf_counter_ns() - check_started
                    samples[name].append(record)
                    raw.write(json.dumps(record, sort_keys=True) + "\n")
            all_records = [record for rows in samples.values() for record in rows]
            all_records += [warmup for record in all_records for warmup in record.get("warmup_records", [])]
            exact = {r["answer"] for r in all_records if r["status"] in ("ok", "uncertified")}
            assert len(exact) <= 1, (instance["row"], exact)
            summary = {name: summarize(rows) for name, rows in samples.items()}
            results[instance["row"]] = {"kind": instance["kind"], "input_sha256": hashlib.sha256(path.read_bytes()).hexdigest(), "arms": summary}
            print(instance["row"], {name: (s["status"], round(s["elapsed_ns"]["median"] / 1e6, 2) if "elapsed_ns" in s else None) for name, s in summary.items()}, flush=True)
    metadata = {"native_builds": native_builds, "encoding_alternatives": args.encoding_alternatives, "subset_cp_sat_linear": "Identical to the original weighted Boolean equality; represented by the original CP-SAT arms without duplicate samples.", "audit_workers": args.audit_workers, "ergodis_warm": args.ergodis_warm, "worker_probe": "Runner and watcher pin CPU 11. First sample per control, input, worker setting and clock is excluded from timing statistics; operation CPU/wall ratio plus 1 ms live-thread sampling. CP-SAT search logging is enabled only on that sample. Child CPU totals and host load before/after are diagnostic.", "native_warm_boundary": "Second complete operation inside one loaded process; first operation retained as warmup_records. Each operation constructs a new model and solver.", "source_revision": build["source_revision"], "source_dirty": build["source_dirty"], "ergodis_build": build, "runner_sha256": runner_sha256, "control_sha256": hashlib.sha256(Path(control).read_bytes()).hexdigest(), "host": host, "cpu_controls_before": controls_before, "cpu_controls_after": provenance.cpu_controls(), "binary_sha256": hashlib.sha256(Path(args.ergodis).read_bytes()).hexdigest(), "instances_sha256": hashlib.sha256(args.instances.read_bytes()).hexdigest(), "raw_sha256": hashlib.sha256(args.raw_jsonl.read_bytes()).hexdigest(), "rounds": args.rounds, "solver_limit_seconds": args.limit, "single_worker_cpu": 3, "parallel_cpus": "0-7", "timing": "Existing operation clocks are preserved and differ by arm. Every timed sample and warmup has a timing_boundary description; summaries retain it. Ergodis partition/subset clocks subtract in-memory checking (reported as replay_ns); partition JSON value-tree construction remains included. Controls exclude independent checking, and native finite-domain includes decision-log text construction. Stdout/file output is excluded by every operation clock. external_ns is diagnostic only.", "threads": "Configured worker budgets. Z3 Optimize may not use all requested workers.", "z3_subset_encodings": list(subset_encodings), "solvers": list(solvers), "worker_budgets": list(worker_budgets), "process_limit_seconds": process_limits, "rows": results}
    args.output.write_text(json.dumps(metadata, indent=2) + "\n")


if __name__ == "__main__":
    main()
