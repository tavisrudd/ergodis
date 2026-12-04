#!/usr/bin/env python3
"""CP-SAT control for the budget-grid comparison of the precedence surface.

Reads the named instance from the instance file that the Rust side reads and
solves, for every capacity vector from all ones to the maxima (first
dimension fastest), the shortest schedule of unit-duration tasks: an interval
of length one per task, each task starting no earlier than every listed
predecessor ends, one cumulative constraint per resource dimension with the
task loads as demands and the cell's capacity, and the makespan minimized.
The model is written independently of the Rust kernel; it never mentions
finished-task sets, batches or bounds.

Modes:

- ``separate``: a fresh model and solver per cell.
- ``hinted``: one model whose capacities are variables, fixed per cell by
  their domains; each solve is hinted with the schedule of the cell one step
  smaller in the first dimension (or, at its smallest value, in the second),
  which is feasible for the larger cell.

usage: precedence_grid_cpsat.py <instances.json> <name> <mode> <workers>
           <time-limit-per-cell-seconds>

Prints one JSON object on stdout: per cell the proved lower bound and the
makespan found (equal when CP-SAT proved optimality; ``null`` without a
schedule), the solver status, and the elapsed operation time after imports and input loading through
the last answer, with model construction included.
"""

from __future__ import annotations

import json
import sys
import time

from ortools.sat.python import cp_model  # noqa: E402


def grid(maxima: list[int]) -> list[list[int]]:
    cells: list[list[int]] = [[]]
    for maximum in maxima:
        cells = [cell + [value] for value in range(1, maximum + 1) for cell in cells]
    return cells


class Model:
    """Starts, unit intervals, precedence, cumulative capacities, makespan.

    With ``capacities`` the capacities are constants; without, they are
    variables from one to the maxima, in ``self.capacities``.
    """

    def __init__(self, instance: dict, capacities: list[int] | None) -> None:
        tasks = len(instance["predecessors"])
        horizon = tasks
        self.model = cp_model.CpModel()
        if capacities is None:
            capacities = [
                self.model.new_int_var(1, maximum, f"c{dimension}")
                for dimension, maximum in enumerate(instance["maxima"])
            ]
        self.capacities = capacities
        self.starts = [self.model.new_int_var(0, horizon - 1, f"s{t}") for t in range(tasks)]
        intervals = [
            self.model.new_fixed_size_interval_var(self.starts[t], 1, f"i{t}")
            for t in range(tasks)
        ]
        for task, predecessors in enumerate(instance["predecessors"]):
            for predecessor in predecessors:
                self.model.add(self.starts[task] >= self.starts[predecessor] + 1)
        for dimension, capacity in enumerate(capacities):
            members = [t for t in range(tasks) if instance["loads"][t][dimension]]
            self.model.add_cumulative(
                [intervals[t] for t in members],
                [instance["loads"][t][dimension] for t in members],
                capacity,
            )
        self.makespan = self.model.new_int_var(1, horizon, "makespan")
        self.model.add_max_equality(self.makespan, [s + 1 for s in self.starts])
        self.model.minimize(self.makespan)


def solve(model: Model, workers: int, limit: float) -> tuple[list | None, str, list[int] | None]:
    solver = cp_model.CpSolver()
    solver.parameters.num_workers = workers
    solver.parameters.random_seed = 0
    solver.parameters.max_time_in_seconds = limit
    status = solver.solve(model.model)
    name = solver.status_name(status)
    if status == cp_model.INFEASIBLE:
        return None, name, None
    if status not in (cp_model.OPTIMAL, cp_model.FEASIBLE):
        return None, name, None
    starts = [solver.value(s) for s in model.starts]
    answer = [int(solver.best_objective_bound), int(solver.value(model.makespan))]
    return answer, name, starts


def main() -> None:
    path, name, mode, workers, limit = sys.argv[1:6]
    workers_count, limit_s = int(workers), float(limit)
    with open(path, encoding="utf-8") as handle:
        instance = next(i for i in json.load(handle) if i["name"] == name)
    operation_started = time.perf_counter_ns()
    cells = grid(instance["maxima"])
    answers, statuses, cell_ns, witnesses = [], [], [], []
    if mode == "separate":
        for capacity in cells:
            started = time.perf_counter_ns()
            answer, status, starts = solve(Model(instance, capacity), workers_count, limit_s)
            cell_ns.append(time.perf_counter_ns() - started)
            witnesses.append(starts)
            answers.append(answer)
            statuses.append(status)
    elif mode == "hinted":
        model = Model(instance, None)
        schedules: dict[tuple[int, ...], list[int]] = {}
        for capacity in cells:
            started = time.perf_counter_ns()
            for variable, value in zip(model.capacities, capacity):
                domain = model.model.proto.variables[variable.index].domain
                del domain[:]
                domain.extend([value, value])
            model.model.clear_hints()
            smaller = None
            for dimension in range(len(capacity)):
                if capacity[dimension] > 1:
                    smaller = list(capacity)
                    smaller[dimension] -= 1
                    break
            hint = schedules.get(tuple(smaller)) if smaller else None
            if hint is not None:
                for start, value in zip(model.starts, hint):
                    model.model.add_hint(start, value)
            answer, status, starts = solve(model, workers_count, limit_s)
            cell_ns.append(time.perf_counter_ns() - started)
            if starts is not None:
                schedules[tuple(capacity)] = starts
            witnesses.append(starts)
            answers.append(answer)
            statuses.append(status)
    else:
        raise SystemExit(f"unknown mode {mode}")
    elapsed_ns = time.perf_counter_ns() - operation_started
    print(
        json.dumps(
            {
                "name": name,
                "arm": f"cpsat-{mode}-{workers_count}",
                "mode": mode,
                "workers": workers_count,
                "time_limit_per_cell_s": limit_s,
                "tasks": len(instance["predecessors"]),
                "cells": cells,
                "answers": answers,
                "schedules": witnesses,
                "statuses": statuses,
                "cell_ns": cell_ns,
                "elapsed_ns": elapsed_ns,
            }
        )
    )


if __name__ == "__main__":
    main()
