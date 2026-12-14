#!/usr/bin/env python3
"""Pinned CP-SAT and CBC controls for weighted capacity selection.

Both solvers come from the OR-Tools 9.14.6206 wheel (CBC through its
`pywraplp` backend) and run with one thread. The model has one Boolean per
option whose load fits the capacity, at most one chosen option per family
and one capacity row. The objective is lexicographic: scores 1 to k, then the
smaller load. With k = 1 it is the single objective (C + 1) * s - load. With
k > 1, tiers 1 to k - 1 are maximised in turn and each optimum is fixed by an
equality before the next; the last tier is (C + 1) * s_k - load. One
weighted objective over four tiers does not fit in 64 bits at these sizes.

Every tier's status is checked. The run stops at the first tier that does
not end OPTIMAL and reports no answer, only that tier's status, incumbent
and bound. The time limit covers all tiers together.

Stops are cumulative, so the parent runner can difference the user-space
instructions of the same program: `load` (imports and input reading),
`build` (model construction) and `solve` (every tier and the witness
read-back). Clocks start after imports and input reading.
"""

import argparse
import json
import resource
import time

import ortools
from ortools.linear_solver import pywraplp
from ortools.sat.python import cp_model


def read(path):
    words = iter(open(path).read().split())
    k, n = int(next(words)), int(next(words))
    families = []
    for _ in range(n):
        count = int(next(words))
        families.append([(int(next(words)), [int(next(words)) for _ in range(k)]) for _ in range(count)])
    return k, families


def cp_sat(k, families, capacity, limit, stop):
    started = time.perf_counter_ns()
    model = cp_model.CpModel()
    rows = [[(o, load, score, model.new_bool_var(f"x{f}_{o}")) for o, (load, score) in enumerate(options) if load <= capacity]
            for f, options in enumerate(families)]
    for row in rows:
        if row:
            model.add_at_most_one(x for *_, x in row)
    flat = [entry for row in rows for entry in row]
    load = sum(w * x for _, w, _, x in flat)
    model.add(load <= capacity)
    tiers = [sum(s[r] * x for _, _, s, x in flat) for r in range(k)]
    solver = cp_model.CpSolver()
    solver.parameters.num_workers = 1
    solver.parameters.random_seed = 0
    build_ns = time.perf_counter_ns() - started
    if stop == "build":
        return {"build_ns": build_ns}
    names = {cp_model.OPTIMAL: "OPTIMAL", cp_model.FEASIBLE: "FEASIBLE", cp_model.INFEASIBLE: "INFEASIBLE",
             cp_model.MODEL_INVALID: "MODEL_INVALID", cp_model.UNKNOWN: "UNKNOWN"}

    def solve(objective, remaining):
        model.maximize(objective)
        solver.parameters.max_time_in_seconds = remaining
        status = solver.solve(model)
        incumbent = round(solver.objective_value) if status in (cp_model.OPTIMAL, cp_model.FEASIBLE) else None
        return names[status], incumbent, solver.best_objective_bound

    def fix(r, value):
        model.add(tiers[r] == value)

    result = lexicographic(k, capacity, limit, tiers, load, solve, fix)
    if result["answer"]:
        result["witness"] = [next((o for o, _, _, x in row if solver.value(x)), -1) for row in rows]
    return {"build_ns": build_ns, "solve_ns": time.perf_counter_ns() - started - build_ns, **result,
            "branches": solver.num_branches, "conflicts": solver.num_conflicts}


def cbc(k, families, capacity, limit, stop):
    started = time.perf_counter_ns()
    model = pywraplp.Solver.CreateSolver("CBC")
    model.SetNumThreads(1)
    rows = [[(o, load, score, model.BoolVar(f"x{f}_{o}")) for o, (load, score) in enumerate(options) if load <= capacity]
            for f, options in enumerate(families)]
    for row in rows:
        if row:
            model.Add(sum(x for *_, x in row) <= 1)
    flat = [entry for row in rows for entry in row]
    load = sum(w * x for _, w, _, x in flat)
    model.Add(load <= capacity)
    tiers = [sum(s[r] * x for _, _, s, x in flat) for r in range(k)]
    parameters = pywraplp.MPSolverParameters()
    parameters.SetDoubleParam(parameters.RELATIVE_MIP_GAP, 0.0)
    build_ns = time.perf_counter_ns() - started
    if stop == "build":
        return {"build_ns": build_ns}
    names = {pywraplp.Solver.OPTIMAL: "OPTIMAL", pywraplp.Solver.FEASIBLE: "FEASIBLE",
             pywraplp.Solver.INFEASIBLE: "INFEASIBLE", pywraplp.Solver.UNBOUNDED: "UNBOUNDED",
             pywraplp.Solver.ABNORMAL: "ABNORMAL", pywraplp.Solver.NOT_SOLVED: "NOT_SOLVED"}

    def solve(objective, remaining):
        model.Maximize(objective)
        model.SetTimeLimit(max(1, int(remaining * 1000)))
        status = model.Solve(parameters)
        incumbent = round(model.Objective().Value()) if status in (pywraplp.Solver.OPTIMAL, pywraplp.Solver.FEASIBLE) else None
        return names[status], incumbent, model.Objective().BestBound()

    def fix(r, value):
        model.Add(tiers[r] == value)

    result = lexicographic(k, capacity, limit, tiers, load, solve, fix)
    if result["answer"]:
        result["witness"] = [next((o for o, _, _, x in row if round(x.solution_value())), -1) for row in rows]
    return {"build_ns": build_ns, "solve_ns": time.perf_counter_ns() - started - build_ns, **result,
            "nodes": model.nodes()}


def lexicographic(k, capacity, limit, tiers, load, solve, fix):
    """Solve the tiers in order; stop at the first one not proved optimal."""
    started = time.perf_counter()
    statuses = []
    for r in range(k):
        remaining = limit - (time.perf_counter() - started)
        if remaining <= 0:
            return {"answer": False, "tiers": statuses, "stopped": "time limit before tier"}
        last = r == k - 1
        status, incumbent, bound = solve((capacity + 1) * tiers[r] - load if last else tiers[r], remaining)
        statuses.append({"tier": r + 1, "status": status, "incumbent": incumbent, "bound": bound})
        if status != "OPTIMAL":
            return {"answer": False, "tiers": statuses}
        if not last:
            fix(r, incumbent)
    return {"answer": True, "tiers": statuses}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("instance")
    parser.add_argument("capacity", type=int)
    parser.add_argument("solver", choices=("cp-sat", "cbc"))
    parser.add_argument("stop", choices=("load", "build", "solve"))
    parser.add_argument("--limit", type=float, default=60.0, help="seconds over all tiers")
    args = parser.parse_args()
    assert ortools.__version__ == "9.14.6206", ortools.__version__
    k, families = read(args.instance)
    result = {"solver": args.solver, "stop": args.stop, "limit_s": args.limit, "version": ortools.__version__}
    if args.stop != "load":
        result.update((cp_sat if args.solver == "cp-sat" else cbc)(k, families, args.capacity, args.limit, args.stop))
    result["peak_rss_kib"] = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    print(json.dumps(result))


if __name__ == "__main__":
    main()
