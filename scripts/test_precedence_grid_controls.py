#!/usr/bin/env python3
"""Correctness-only schedule replay and precedence comparator smoke checks."""

import argparse
import copy
import json
from pathlib import Path

import precedence_grid_comparison as comparison


def reject_tampering():
    instance = {"predecessors": [[], [0], []], "loads": [[1, 0], [0, 1], [1, 0]]}
    valid = {"status": "ok", "cells": [[1, 1]], "answers": [[2, 2]],
             "schedules": [[0, 1, 1]]}
    assert comparison.check_schedules(instance, valid) == 1
    rejected = []
    for name, starts in (
        ("wrong shape", [0, 1]),
        ("invalid start range", [-1, 1, 1]),
        ("precedence violation", [0, 0, 1]),
        ("capacity violation", [0, 1, 0]),
    ):
        record = copy.deepcopy(valid)
        record["schedules"] = [starts]
        try:
            comparison.check_schedules(instance, record)
        except AssertionError:
            rejected.append(name)
        else:
            raise AssertionError(f"accepted {name}")
    return rejected


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ergodis", type=Path, required=True)
    parser.add_argument("--python", type=Path, required=True)
    parser.add_argument("--instances", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    args.cpu, args.cpus = 3, "0-7"
    args.cell_limit, args.state_capacity = 5.0, 524288
    instances = {i["name"]: i for i in json.loads(args.instances.read_text())}
    instance = instances["rollout-1x2"]
    records = []
    for arm in ("surface", "repair-dag", "cpsat-separate-1", "cpsat-hinted-1", "z3-int", "z3-bool"):
        command, cpus = comparison.command_for(arm, args, instance["name"])
        record = comparison.sample(command, cpus, 140)
        record["arm"] = arm
        assert comparison.check_schedules(instance, record) == 16
        assert all(value is not None for value in comparison.proved(record))
        record["timing_boundary"] = comparison.timing_boundary(arm)
        records.append(record)
        comparison.check(instance["name"], records)
    args.output.write_text(json.dumps({
        "purpose": "Correctness only; timings are not comparison evidence",
        "rejected_tampering": reject_tampering(), "records": records,
    }, indent=2) + "\n")
    print("Six arms agree; 96 schedules replay; four tampered schedule classes rejected.")


if __name__ == "__main__":
    main()
