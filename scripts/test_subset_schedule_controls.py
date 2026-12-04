#!/usr/bin/env python3
"""Replay native ports on the four frozen inputs and reject witness and result faults.

This is correctness validation, not a competitive timing cohort.
"""
import argparse
import copy
import contextlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch

import subset_schedule_comparison as comparison

from subset_schedule_comparison import check_assignment, check_control, subset_oracle, write_native_input


def reject_tampering(instances, witnesses):
    scheduler = next(i for i in instances if i["kind"] == "scheduler")
    subset = next(i for i in instances if i["kind"] == "subset_sum")
    assignment = witnesses[scheduler["row"]]
    duplicate = copy.deepcopy(assignment + [assignment[0]])
    invalid = copy.deepcopy(assignment)
    invalid[0]["option"] = len(scheduler["families"][invalid[0]["demand"]])
    overflow = [{"demand": d, "option": 0} for d in range(len(scheduler["families"]))]
    bad_subset = list(witnesses[subset["row"]])
    assert bad_subset
    bad_subset.pop()
    faults = [("duplicate demand", scheduler, duplicate),
              ("invalid option", scheduler, invalid),
              ("capacity overflow", scheduler, overflow),
              ("incorrect subset total", subset, bad_subset)]
    rejected = []
    for name, instance, witness in faults:
        try:
            check_assignment(instance, witness)
        except (AssertionError, IndexError):
            rejected.append(name)
        else:
            raise AssertionError(f"accepted tampering: {name}")
    exact = {"status": "ok", "answer": len(assignment), "assignment": assignment,
             "objective_lower_bound": len(assignment), "objective_upper_bound": len(assignment)}
    wrong_length = dict(exact, answer=len(assignment) + 1)
    unequal_bounds = dict(exact, objective_upper_bound=len(assignment) + 1)
    flipped = {"status": "ok", "answer": 0, "assignment": witnesses[subset["row"]]}
    # Use no expected scheduler answer here to exercise the structural checks.
    for name, instance, record, expected in [
        ("answer differs from assignment length", scheduler, wrong_length, None),
        ("exact status with unequal bounds", scheduler, unequal_bounds, None),
        ("flipped subset answer", subset, flipped, 1),
    ]:
        try:
            check_control(instance, record, expected)
        except AssertionError:
            rejected.append(name)
        else:
            raise AssertionError(f"accepted result tampering: {name}")
    # A feasible but suboptimal exact record must fail the retained-optimum check.
    suboptimal = copy.deepcopy(exact)
    suboptimal["assignment"].pop()
    suboptimal.update(answer=len(assignment) - 1,
                      objective_lower_bound=len(assignment) - 1,
                      objective_upper_bound=len(assignment) - 1)
    try:
        check_control(scheduler, suboptimal, len(assignment))
    except AssertionError:
        rejected.append("exact answer differs from retained optimum")
    else:
        raise AssertionError("accepted an incorrect retained optimum")
    return rejected


def check_runner_refusal(binary, instance, witness):
    """Exercise refusal retention and limit metadata with no solver processes."""
    with tempfile.TemporaryDirectory(prefix="subset-runner-test-") as directory:
        work = Path(directory)
        instances, output, raw = (work / name for name in ("instances.json", "output.json", "raw.jsonl"))
        instances.write_text(json.dumps([instance]))
        words = [sum(1 << i for i in witness)]
        limits = []

        def fake_run(command, workers, timeout, observe_workers=False):
            limits.append(timeout)
            if "maxsat" in command:
                record = {"status": "refused", "answer": None, "reason": "Served-demand optimization requires scheduling."}
            elif command[1].startswith("solve-file"):
                record = {"status": "ok", "answer": 1, "witness_words": words, "elapsed_ns": 100}
                if command[1] == "solve-file-warm":
                    record["warmup_records"] = [dict(record)]
            else:
                record = {"status": "ok", "answer": 1, "assignment": witness,
                          "elapsed_ns": 100, "operation_cpu_user_ns": 100,
                          "operation_cpu_system_ns": 0, "peak_live_threads": 1}
            if observe_workers:
                record["worker_use"] = comparison.classify_workers(record, workers)
            return record

        arguments = ["subset_schedule_comparison.py", "--ergodis", str(binary),
                     "--native-z3", str(binary), "--native-cpsat", str(binary), "--python", "unused-python",
                     "--instances", str(instances), "--output", str(output),
                     "--raw-jsonl", str(raw), "--subset-z3-encodings", "pb,bv",
                     "--solvers", "cp-sat,z3", "--workers", "1", "--rounds", "1",
                     "--ergodis-warm", "--encoding-alternatives", "--audit-workers"]
        with patch("sys.argv", arguments), patch.object(comparison, "run", side_effect=fake_run), \
             patch.object(comparison.os, "sched_setaffinity") as affinity, \
             patch.object(comparison.provenance, "retained", return_value={"source_revision": "test", "source_dirty": False}), \
             patch.object(comparison.provenance, "machine_record", return_value={}), \
             patch.object(comparison.provenance, "cpu_controls", return_value={}), contextlib.redirect_stdout(io.StringIO()):
            comparison.main()
            affinity.assert_called_once_with(0, {11})
        result = json.loads(output.read_text())
        assert result["process_limit_seconds"] == {"cold": 15, "warm": 20}
        assert set(limits) == {15, 20}
        assert not any("cp-sat-linear" in name for name in result["rows"][instance["row"]]["arms"])
        assert "without duplicate samples" in result["subset_cp_sat_linear"]
        refusals = [r for r in map(json.loads, raw.read_text().splitlines()) if r["status"] == "refused" and "-bv-" in r["arm"]]
        assert {r["arm"] for r in refusals} == {"native-z3-bv-1-cold", "native-z3-bv-1-warm"}
        assert all(r["reason"] and r["answer"] is None for r in refusals)
        assert result["rows"][instance["row"]]["arms"]["ergodis-warm"]["status"] == "ok"
        assert result["rows"][instance["row"]]["arms"]["ergodis"]["timing_samples"] == 1
        assert result["rows"][instance["row"]]["arms"]["cp-sat-1"]["timing_samples"] == 0
        assert "elapsed_ns" not in result["rows"][instance["row"]]["arms"]["cp-sat-1"]
        for record in map(json.loads, raw.read_text().splitlines()):
            if "elapsed_ns" in record:
                assert record["timing_boundary"]["clock"] == "elapsed_ns"
                assert "stdout/file output" in record["timing_boundary"]["description"]
                for warmup in record.get("warmup_records", []):
                    assert warmup["timing_boundary"] == record["timing_boundary"]
        assert result["rows"][instance["row"]]["arms"]["z3-maxsat-1"]["status"] == "refused"
        for record in refusals:
            assert result["rows"][instance["row"]]["arms"][record["arm"]]["status"] == "refused"


def check_worker_classifier():
    scheduler = {"kind": "scheduler"}
    partition = comparison.describe_clock(scheduler, "ergodis", {"route": "partition-bound"})
    assert partition["id"] == "E-P" and "complete JSON value-tree construction" in partition["description"]
    assert "subtracted from elapsed_ns" in partition["description"] and "replay_ns" in partition["description"]
    assert "/proc/self/status" in partition["description"] and "compiled.fingerprint()" in partition["description"]
    native = comparison.describe_clock(scheduler, "native-z3-fd-8-warm", {})
    assert native["id"] == "N-FD" and "check-log JSON text construction" in native["description"]
    python = comparison.describe_clock(scheduler, "z3-maxsat-1", {})
    assert python["id"] == "P-Z3" and "Objective-bound text inspection" in python["description"]
    assert "deadline includes model construction" in python["description"]
    pb = comparison.describe_clock(scheduler, "z3-pb-1", {})["description"]
    assert "limit applies to solve only" in pb and "model() per variable" in pb
    serial = {"status": "ok", "elapsed_ns": 100, "operation_cpu_user_ns": 100,
              "operation_cpu_system_ns": 0, "peak_live_threads": 8}
    assert comparison.classify_workers(serial, 8)["classification"] == "serial in practice"
    assert comparison.classify_workers(serial, 8)["parallel_status"] == "refused"
    assert comparison.classify_workers(serial, 1)["classification"] == "using its workers"
    parallel = dict(serial, operation_cpu_user_ns=300)
    assert comparison.classify_workers(parallel, 8)["classification"] == "using its workers"
    probe = dict(parallel, workers=8, answer=1, worker_use=comparison.classify_workers(parallel, 8))
    clean = dict(serial, answer=1, elapsed_ns=200)
    summary = comparison.summarize([probe, clean])
    assert summary["timing_samples"] == summary["excluded_worker_probe_samples"] == 1
    assert summary["elapsed_ns"]["median"] == 200
    assert "3.00 average busy CPUs" in summary["worker_label"]
    mixed = comparison.summarize([dict(probe, status="bounded"), clean])
    assert mixed["status"] == "bounded" and mixed["completed"] == 1
    assert mixed["elapsed_ns"]["median"] == 200
    replay = comparison.summarize([dict(clean, replay_ns=25)])
    assert replay["elapsed_with_replay_ns"]["median"] == 225
    assert comparison.classify_workers({"status": "error", "detail": "rejected option"}, 8)["classification"] == "unsupported"
    parsed = comparison.cp_sat_worker_list("3 full problem subsolvers: [default_lp, max_lp, no_lp]\n1 first solution subsolver: [fj]")
    assert parsed[0]["count"] == 3 and parsed[1]["names"] == ["fj"]


def check_ergodis_warm(binary, instances):
    with tempfile.TemporaryDirectory(prefix="ergodis-warm-check-") as directory:
        for instance in instances:
            source = Path(directory) / "input.json"
            source.write_text(json.dumps(instance))
            method = "partition" if instance["kind"] == "scheduler" else "auto"
            values = subprocess.check_output(["choom", "-n", "1000", "--", str(binary), "solve-file-warm", str(source), "1", method], text=True)
            records = [json.loads(line) for line in values.splitlines()]
            assert len(records) == 2
            for record in records:
                assert comparison.check_native(instance, record, 1 if instance["kind"] == "subset_sum" else comparison.SCHEDULER_OPTIMA[instance["row"]])
            for key in ("answer", "work", "source", "partition_nodes", "assignment", "witness_words", "records"):
                assert records[0].get(key) == records[1].get(key)


def check_worker_probes(args, instance):
    """Validate instrumentation once per backend/encoding/budget on a frozen input."""
    with tempfile.TemporaryDirectory(prefix="worker-probe-check-") as directory:
        typed, source = Path(directory) / "input.txt", Path(directory) / "input.json"
        write_native_input(instance, typed)
        source.write_text(json.dumps(instance))
        expected = 1 if instance["kind"] == "subset_sum" else comparison.SCHEDULER_OPTIMA[instance["row"]]
        for workers in (1, 8):
            for solver, native, encodings in [("cp-sat", args.cpsat, ("pb", "linear")),
                                               ("z3", args.z3, ("pb", "bv", "linear", "maxsat") if instance["kind"] == "subset_sum" else ("pb", "int", "fd", "linear", "maxsat"))]:
                for encoding in encodings:
                    for backend in ("native", "python"):
                        if backend == "native" and encoding == "bv":
                            continue  # This explicit refusal is covered by the runner test.
                        command = ([str(native), str(typed), str(workers), "5", encoding, "1"] if backend == "native" else
                                   [str(args.python), str(Path(__file__).with_name("subset_schedule_control.py")), str(source), solver,
                                    "--workers", str(workers), "--limit", "5", "--encoding", encoding])
                        if solver == "cp-sat":
                            command.append("probe-workers" if backend == "native" else "--probe-workers")
                        record = comparison.run(command, workers, 15, observe_workers=True)
                        check_control(instance, record, expected)
                        if record["status"] == "refused":
                            assert record["reason"] and record["worker_use"]["classification"] == "unsupported"
                            continue
                        assert record["status"] in ("ok", "bounded"), record
                        assert record["peak_live_threads"] >= 1 and record["load_average_before"]
                        assert record["child_cpu_user_ns"] + record["child_cpu_system_ns"] > 0
                        assert record["worker_use"]["classification"] in ("using its workers", "serial in practice")
                        if solver == "cp-sat":
                            assert record["worker_search_log"]
                            assert record["cp_sat_worker_list"] or "presolve" in record["worker_search_log"].lower()
                        print("probe", backend, solver, encoding, workers, record["worker_use"]["classification"], flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cpsat", type=Path, required=True)
    parser.add_argument("--z3", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--alternatives", action="store_true")
    parser.add_argument("--compact-output", action="store_true", help="Require current compact-output clock records")
    parser.add_argument("--python", type=Path)
    parser.add_argument("--ergodis", type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    names = {"L3", "schedule-12-9-109", "schedule-18-9-109", "schedule-24-9-73"}
    instances = [i for i in json.loads((root / "evidence/subset-schedule-instances.json").read_text()) if i["row"] in names]
    # Retained exact answers from the existing partition and subset comparisons.
    expected = {"L3": 1, "schedule-12-9-109": 6, "schedule-18-9-109": 10, "schedule-24-9-73": 13}
    records, witnesses = [], {}
    with tempfile.TemporaryDirectory(prefix="subset-native-check-") as directory:
        for instance in instances:
            path = Path(directory) / "input.txt"
            write_native_input(instance, path)
            if instance["kind"] == "subset_sum":
                assert subset_oracle(instance) == expected[instance["row"]]
            for solver, binary, encodings in [("cp-sat", args.cpsat, ("pb", "linear") if args.alternatives else ("pb",)),
                                             ("z3", args.z3, (("pb", "linear", "maxsat") if instance["kind"] == "subset_sum" else ("pb", "int", "fd", "linear", "maxsat")) if args.alternatives else ("pb",) if instance["kind"] == "subset_sum" else ("pb", "int", "fd"))]:
                for encoding in encodings:
                    command = ["choom", "-n", "1000", "--", str(binary), str(path), "1", "5", encoding, "2"]
                    output = subprocess.check_output(command, text=True, timeout=25)
                    for record in map(json.loads, output.splitlines()):
                        if args.compact_output:
                            assert record["result_format"] == "subset-schedule-answer.le.v1"
                            if record["status"] != "refused":
                                assert record["clock"] == "compact-output-v1" and record["compact_bytes"] >= 32
                        if record["status"] == "refused":
                            assert record["answer"] is None and record["reason"]
                            records.append(record)
                            continue
                        assert record["operation_cpu_user_ns"] + record["operation_cpu_system_ns"] > 0
                        if solver == "z3":
                            assert record["statistics"] and "branches" not in record and "conflicts" not in record
                            if any(c["status"] == "unknown" for c in record["checks"]) or record["answer"] is None:
                                assert record["reason_unknown"]
                        check_control(instance, record, expected[instance["row"]])
                        if record["status"] == "ok":
                            assert record["answer"] == expected[instance["row"]], record
                            witnesses[instance["row"]] = record["assignment"]
                        records.append(record)
                    print(instance["row"], solver, encoding, record["status"], record["answer"], flush=True)
    assert set(witnesses) == names
    if args.ergodis:
        check_ergodis_warm(args.ergodis, instances)
    check_worker_classifier()
    if args.python:
        check_worker_probes(args, next(i for i in instances if i["row"] == "schedule-12-9-109"))
        check_worker_probes(args, next(i for i in instances if i["kind"] == "subset_sum"))
    rejected = reject_tampering(instances, witnesses)
    subset = next(i for i in instances if i["kind"] == "subset_sum")
    check_runner_refusal(args.z3, subset, witnesses[subset["row"]])
    args.output.write_text(json.dumps({"purpose": "Correctness only; timings are not comparison evidence", "records": records, "rejected_tampering": rejected}, indent=2) + "\n")


if __name__ == "__main__":
    main()
