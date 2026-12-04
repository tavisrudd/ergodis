#!/usr/bin/env python3
"""Z3 control for the budget-grid comparison of the precedence surface.

Reads the named instance from the instance file that the Rust side reads and,
for every capacity vector from all ones to the maxima (first dimension
fastest), minimizes the makespan of unit-duration tasks with Z3's
``Optimize``, a fresh context per budget. Two straightforward encodings:

- ``int``: an integer start round per task in ``[0, tasks)``, each task
  starting after every listed predecessor's round, and per round and
  dimension a sum of ``If(start == round, load, 0)`` at most the capacity.
- ``bool``: a Boolean per task and round, exactly one round per task as a
  pseudo-Boolean equality, the start round as the weighted sum of those
  Booleans, the same precedence, and per round and dimension a
  pseudo-Boolean capacity constraint.

The makespan is an integer at least every start plus one, minimized. Each
budget's solve stops at the per-cell time limit; a budget stopped there
reports Z3's lower and upper objective bounds without proof of optimality.

usage: precedence_grid_z3.py <instances.json> <name> <int|bool>
           <time-limit-per-cell-seconds> [configured-worker-budget]

Prints one JSON object on stdout in the shape of the CP-SAT control: per cell
the lower bound and makespan (equal when proved), the status, and the elapsed
operation time after imports and input loading, with model construction included.
"""

from __future__ import annotations

import json
import sys
import time

import z3  # noqa: E402


def grid(maxima: list[int]) -> list[list[int]]:
    cells: list[list[int]] = [[]]
    for maximum in maxima:
        cells = [cell + [value] for value in range(1, maximum + 1) for cell in cells]
    return cells


def solve(instance: dict, capacity: list[int], encoding: str, limit_ms: int):
    tasks = len(instance["predecessors"])
    horizon = tasks
    loads = instance["loads"]
    context = z3.Context()
    optimize = z3.Optimize(ctx=context)
    optimize.set("timeout", limit_ms)
    starts = [z3.Int(f"s{t}", ctx=context) for t in range(tasks)]
    if encoding == "int":
        for start in starts:
            optimize.add(start >= 0, start < horizon)
        for dimension, limit in enumerate(capacity):
            members = [t for t in range(tasks) if loads[t][dimension]]
            for slot in range(horizon):
                optimize.add(
                    z3.Sum([z3.If(starts[t] == slot, loads[t][dimension], 0) for t in members])
                    <= limit
                )
    elif encoding == "bool":
        placed = [
            [z3.Bool(f"x{t}_{slot}", ctx=context) for slot in range(horizon)]
            for t in range(tasks)
        ]
        for t in range(tasks):
            optimize.add(z3.PbEq([(x, 1) for x in placed[t]], 1))
            optimize.add(
                starts[t] == z3.Sum([z3.If(placed[t][slot], slot, 0) for slot in range(1, horizon)])
            )
        for dimension, limit in enumerate(capacity):
            members = [t for t in range(tasks) if loads[t][dimension]]
            for slot in range(horizon):
                optimize.add(
                    z3.PbLe([(placed[t][slot], loads[t][dimension]) for t in members], limit)
                )
    else:
        raise SystemExit(f"unknown encoding {encoding}")
    for task, predecessors in enumerate(instance["predecessors"]):
        for predecessor in predecessors:
            optimize.add(starts[task] >= starts[predecessor] + 1)
    makespan = z3.Int("makespan", ctx=context)
    for start in starts:
        optimize.add(makespan >= start + 1)
    handle = optimize.minimize(makespan)
    result = optimize.check()
    if result == z3.unsat:
        return None, "INFEASIBLE", None
    lower = handle.lower()
    upper = handle.upper()
    if result == z3.sat:
        model = optimize.model()
        value = model.eval(makespan).as_long()
        witness = [model.eval(start).as_long() for start in starts]
        if str(lower) == str(upper) == str(value):
            return [value, value], "OPTIMAL", witness
        try:
            return [lower.as_long(), value], "LIMIT", witness
        except (AttributeError, z3.Z3Exception):
            return None, "UNKNOWN", None
    # Stopped at the limit: report the bounds Z3 holds, when it has them.
    try:
        bounds = [lower.as_long(), upper.as_long()]
    except (AttributeError, z3.Z3Exception):
        return None, "UNKNOWN", None
    return bounds, "LIMIT", None


def main() -> None:
    path, name, encoding, limit = sys.argv[1:5]
    workers = int(sys.argv[5]) if len(sys.argv) > 5 else 1
    assert workers in (1, 8)
    assert z3.get_version_string() == "4.16.0"
    z3.set_param("smt.threads", workers)
    z3.set_param("parallel.enable", workers > 1)
    z3.set_param("parallel.threads.max", workers)
    limit_ms = int(float(limit) * 1000)
    with open(path, encoding="utf-8") as handle:
        instance = next(i for i in json.load(handle) if i["name"] == name)
    operation_started = time.perf_counter_ns()
    cells = grid(instance["maxima"])
    answers, statuses, cell_ns, witnesses = [], [], [], []
    for capacity in cells:
        started = time.perf_counter_ns()
        answer, status, witness = solve(instance, capacity, encoding, limit_ms)
        cell_ns.append(time.perf_counter_ns() - started)
        witnesses.append(witness)
        answers.append(answer)
        statuses.append(status)
    print(
        json.dumps(
            {
                "name": name,
                "arm": f"z3-{encoding}",
                "mode": encoding,
                "version": z3.get_version_string(),
                "configured_workers": workers,
                "threads_note": "Optimize may not use every configured worker.",
                "time_limit_per_cell_s": float(limit),
                "tasks": len(instance["predecessors"]),
                "cells": cells,
                "answers": answers,
                "schedules": witnesses,
                "statuses": statuses,
                "cell_ns": cell_ns,
                "elapsed_ns": time.perf_counter_ns() - operation_started,
            }
        )
    )


if __name__ == "__main__":
    main()
