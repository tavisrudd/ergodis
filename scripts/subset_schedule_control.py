#!/usr/bin/env python3
"""Pinned CP-SAT and Z3 controls for exact subset and resource-choice inputs.

The parent runner measures process start to exit. This program additionally
reports model construction and solve time after input loading and imports.
Thread counts are configured budgets; solver statistics describe actual work.
"""

import argparse
import json
import resource
import time
from subset_schedule_compact import publish as publish_compact


def cpu_delta(before):
    after = resource.getrusage(resource.RUSAGE_SELF)
    return {"operation_cpu_user_ns": round((after.ru_utime - before.ru_utime) * 1e9),
            "operation_cpu_system_ns": round((after.ru_stime - before.ru_stime) * 1e9)}


def cp_sat(instance, workers, limit, encoding="pb", probe_workers=False):
    import ortools
    from ortools.sat.python import cp_model

    assert ortools.__version__ == "9.14.6206", ortools.__version__
    cpu_started = resource.getrusage(resource.RUSAGE_SELF)
    started = time.perf_counter_ns()
    model = cp_model.CpModel()
    if instance["kind"] == "subset_sum":
        weights = instance["weights"]
        choices = [model.new_bool_var(f"x{i}") for i in range(len(weights))]
        model.add(sum(w * x for w, x in zip(weights, choices)) == instance["target"])
    else:
        families = instance["families"]
        choices = [[model.new_bool_var(f"x{d}_{o}") for o in range(len(options))] for d, options in enumerate(families)]
        for row in choices:
            if encoding == "linear":
                model.add(sum(row) <= 1)
            else:
                model.add_at_most_one(row)
        for resource_index, capacity in enumerate(instance["capacities"]):
            model.add(sum(option[resource_index] * choices[demand][index] for demand, options in enumerate(families) for index, option in enumerate(options)) <= capacity)
        model.maximize(sum(x for row in choices for x in row))
    solver = cp_model.CpSolver()
    solver.parameters.num_search_workers = workers
    solver.parameters.random_seed = 0
    solver.parameters.max_time_in_seconds = limit
    if probe_workers:
        solver.parameters.log_search_progress = True
        solver.parameters.log_to_stdout = False
        solver.parameters.log_to_response = True
    status = solver.solve(model)
    exact = status == cp_model.OPTIMAL or status == cp_model.INFEASIBLE
    if instance["kind"] == "subset_sum":
        answer = 1 if status in (cp_model.OPTIMAL, cp_model.FEASIBLE) else 0 if status == cp_model.INFEASIBLE else None
        assignment = [i for i, x in enumerate(choices) if solver.value(x)] if answer == 1 else []
    else:
        answer = int(round(solver.objective_value)) if status in (cp_model.OPTIMAL, cp_model.FEASIBLE) else None
        assignment = [{"demand": d, "option": o} for d, row in enumerate(choices) for o, x in enumerate(row) if solver.value(x)] if answer is not None else []
    compact_artifact, publication = publish_compact(instance, exact, answer, assignment,
        answer if answer is not None else 0,
        (answer if exact else 1) if instance["kind"] == "subset_sum" else solver.best_objective_bound)
    elapsed = time.perf_counter_ns() - started
    cpu = cpu_delta(cpu_started)
    return {"status": "ok" if exact else "bounded", "answer": answer, "assignment": assignment, "elapsed_ns": elapsed, **publication, **cpu, "version": ortools.__version__, "branches": solver.num_branches, "conflicts": solver.num_conflicts,
            "objective_lower_bound": answer if answer is not None else 0,
            "objective_upper_bound": (answer if exact else 1) if instance["kind"] == "subset_sum" else solver.best_objective_bound,
            "worker_search_log": solver.response_proto.solve_log if probe_workers else ""}


def z3_solve(instance, workers, limit, encoding):
    import z3

    assert z3.get_version_string() == "4.16.0", z3.get_version_string()
    if encoding == "maxsat":
        return z3_maxsat(instance, workers, limit)
    if encoding == "fd":
        return z3_finite_domain(instance, workers, limit)
    z3.set_param("smt.threads", workers)
    z3.set_param("parallel.enable", workers > 1)
    z3.set_param("parallel.threads.max", workers)
    cpu_started = resource.getrusage(resource.RUSAGE_SELF)
    started = time.perf_counter_ns()
    lower_bound, upper_bound = 0, 1 if instance["kind"] == "subset_sum" else len(instance["families"])
    if instance["kind"] == "subset_sum":
        weights = instance["weights"]
        choices = [z3.Bool(f"x{i}") for i in range(len(weights))]
        if encoding == "bv":
            # The signed sum cannot wrap: the modulus exceeds the full range
            # of possible sums plus the target's distance from that range.
            mass = sum(abs(w) for w in weights) + abs(instance["target"])
            bits = max(2, mass.bit_length() + 1)
            solver = z3.SolverFor("QF_BV")
            solver.add(sum(z3.If(x, z3.BitVecVal(w, bits), z3.BitVecVal(0, bits)) for w, x in zip(weights, choices)) == z3.BitVecVal(instance["target"], bits))
        else:
            solver = z3.Solver()
            solver.add(z3.Sum([z3.If(x, w, 0) for w, x in zip(weights, choices)]) == instance["target"] if encoding == "linear" else z3.PbEq(list(zip(choices, weights)), instance["target"]))
        solver.set(timeout=int(limit * 1000))
        status = solver.check()
        answer = 1 if status == z3.sat else 0 if status == z3.unsat else None
        assignment = [i for i, x in enumerate(choices) if z3.is_true(solver.model().eval(x, model_completion=True))] if answer == 1 else []
        exact = answer is not None
        if exact:
            lower_bound = upper_bound = answer
    else:
        families = instance["families"]
        choices = [[z3.Bool(f"x{d}_{o}") for o in range(len(options))] for d, options in enumerate(families)]
        solver = z3.Optimize()
        solver.set(timeout=int(limit * 1000))
        for row in choices:
            solver.add(z3.Sum([z3.If(x, 1, 0) for x in row]) <= 1 if encoding == "linear" else z3.PbLe([(x, 1) for x in row], 1))
        for resource_index, capacity in enumerate(instance["capacities"]):
            terms = [(choices[demand][index], option[resource_index]) for demand, options in enumerate(families) for index, option in enumerate(options)]
            solver.add(z3.Sum([z3.If(x, load, 0) for x, load in terms]) <= capacity if encoding in ("int", "linear") else z3.PbLe(terms, capacity))
        served = z3.Sum([z3.If(x, 1, 0) for row in choices for x in row])
        if encoding == "int":
            total = z3.Int("served")
            solver.add(total == served)
            objective = solver.maximize(total)
        else:
            objective = solver.maximize(served)
        status = solver.check()
        exact = False
        if status == z3.sat:
            lower_expr, upper_expr = objective.lower(), objective.upper()
            exact = z3.is_int_value(lower_expr) and z3.is_int_value(upper_expr) and lower_expr.as_long() == upper_expr.as_long()
            if z3.is_int_value(objective.lower()):
                lower_bound = objective.lower().as_long()
            if z3.is_int_value(objective.upper()):
                upper_bound = objective.upper().as_long()
            assignment = [{"demand": d, "option": o} for d, row in enumerate(choices) for o, x in enumerate(row) if z3.is_true(solver.model().eval(x, model_completion=True))]
            answer = len(assignment)
        else:
            answer, assignment = None, []
    compact_artifact, publication = publish_compact(instance, exact, answer, assignment, lower_bound, upper_bound, unknown=status == z3.unknown)
    elapsed = time.perf_counter_ns() - started
    cpu = cpu_delta(cpu_started)
    result = {"status": "ok" if exact else "bounded", "answer": answer, "assignment": assignment, "objective_lower_bound": lower_bound, "objective_upper_bound": upper_bound, "elapsed_ns": elapsed, **publication, **cpu, "version": z3.get_version_string(), "statistics": str(solver.statistics())}
    if status == z3.unknown:
        result["reason_unknown"] = solver.reason_unknown()
    return result


def z3_finite_domain(instance, workers, limit):
    """Exact cardinality optimization through bounded incremental PB decisions."""
    import z3

    cpu_started = resource.getrusage(resource.RUSAGE_SELF)
    started = time.perf_counter_ns()
    deadline = time.monotonic() + limit
    z3.set_param("sat.threads", workers)
    solver = z3.SolverFor("QF_FD")
    assert instance["kind"] == "scheduler", "finite-domain optimization requires scheduling"
    families = instance["families"]
    choices = [[z3.Bool(f"x{d}_{o}") for o in range(len(options))] for d, options in enumerate(families)]
    for row in choices:
        solver.add(z3.PbLe([(x, 1) for x in row], 1))
    for r, capacity in enumerate(instance["capacities"]):
        solver.add(z3.PbLe([(choices[d][o], option[r]) for d, options in enumerate(families) for o, option in enumerate(options)], capacity))
    served = [(z3.Or(row), 1) for row in choices]
    lower, rejected = 0, len(families) + 1
    assignment, checks, reason_unknown = [], [], ""
    while rejected - lower > 1:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        target = (lower + rejected) // 2
        solver.set(timeout=max(1, int(remaining * 1000)))
        solver.push()
        solver.add(z3.PbGe(served, target))
        status = solver.check()
        checks.append((target, 0 if status == z3.unsat else 1 if status == z3.sat else 2))
        if status == z3.sat:
            model = solver.model()
            assignment = [{"demand": d, "option": o} for d, row in enumerate(choices) for o, x in enumerate(row) if z3.is_true(model.eval(x, model_completion=True))]
            lower = len(assignment)
            assert lower >= target
        elif status == z3.unsat:
            rejected = target
        else:
            reason_unknown = solver.reason_unknown()
            solver.pop()
            break
        solver.pop()
    compact_artifact, publication = publish_compact(instance, rejected == lower + 1, lower, assignment, lower, rejected - 1, checks,
        unknown=bool(checks and checks[-1][1] == 2))
    elapsed = time.perf_counter_ns() - started
    cpu = cpu_delta(cpu_started)
    checks = [{"target": target, "status": ("unsat", "sat", "unknown")[status],
               **({"reason": reason_unknown} if status == 2 else {})} for target, status in checks]
    return {"status": "ok" if rejected == lower + 1 else "bounded", "answer": lower, "assignment": assignment, "objective_lower_bound": lower, "objective_upper_bound": rejected - 1, "checks": checks, "elapsed_ns": elapsed, **publication, **cpu, "version": z3.get_version_string(), "statistics": str(solver.statistics()), "threads_note": "SAT thread budget; actual parallel use depends on the incremental solver."}


def z3_maxsat(instance, workers, limit):
    """Unit-weight soft served demands with a construction-inclusive deadline."""
    import z3

    assert z3.get_version_string() == "4.16.0"
    if instance["kind"] != "scheduler":
        return {"status": "refused", "answer": None, "assignment": [],
                "clock": "compact-output-refused", "result_format": "subset-schedule-answer.le.v1", "compact_bytes": 0,
                "reason": "MaxSAT served-demand optimization requires scheduler families."}
    z3.set_param("smt.threads", workers)
    z3.set_param("parallel.enable", workers > 1)
    z3.set_param("parallel.threads.max", workers)
    cpu_started = resource.getrusage(resource.RUSAGE_SELF)
    started = time.perf_counter_ns()
    families = instance["families"]
    choices = [[z3.Bool(f"x{d}_{o}") for o in range(len(options))] for d, options in enumerate(families)]
    solver = z3.Optimize()
    for row in choices:
        solver.add(z3.PbLe([(x, 1) for x in row], 1))
    for resource_index, capacity in enumerate(instance["capacities"]):
        solver.add(z3.PbLe([(choices[d][o], option[resource_index]) for d, options in enumerate(families) for o, option in enumerate(options)], capacity))
    handles = [solver.add_soft(z3.Or(row), 1) for row in choices]
    remaining = limit - (time.perf_counter_ns() - started) / 1e9
    if remaining <= 0:
        compact_artifact, publication = publish_compact(instance, False, None, [], 0, len(families))
        return {**publication, "status": "bounded", "answer": None, "assignment": [],
                "elapsed_ns": time.perf_counter_ns() - started, **cpu_delta(cpu_started),
                "reason_unknown": "Construction exhausted the operation limit."}
    solver.set(timeout=max(1, int(remaining * 1000)))
    status = solver.check()
    assignment, lower, upper = [], 0, len(families)
    exact = False
    answer = None
    if status == z3.sat:
        model = solver.model()
        assignment = [{"demand": d, "option": o} for d, row in enumerate(choices) for o, x in enumerate(row) if z3.is_true(model.eval(x, model_completion=True))]
        answer = len(assignment)
        cost_lower, cost_upper = handles[0].lower(), handles[0].upper()
        exact = z3.is_int_value(cost_lower) and z3.is_int_value(cost_upper) and cost_lower.as_long() == cost_upper.as_long()
        if z3.is_int_value(cost_upper):
            lower = len(families) - cost_upper.as_long()
        if z3.is_int_value(cost_lower):
            upper = len(families) - cost_lower.as_long()
    compact_artifact, publication = publish_compact(instance, exact, answer, assignment, lower, upper, unknown=status == z3.unknown)
    elapsed = time.perf_counter_ns() - started
    cpu = cpu_delta(cpu_started)
    result = {"status": "ok" if exact else "bounded", "answer": answer, "assignment": assignment,
              "objective_lower_bound": lower, "objective_upper_bound": upper,
              "elapsed_ns": elapsed, **publication, **cpu, "statistics": str(solver.statistics()), "version": z3.get_version_string()}
    if status == z3.unknown:
        result["reason_unknown"] = solver.reason_unknown()
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("instance")
    parser.add_argument("solver", choices=("cp-sat", "z3"))
    parser.add_argument("--workers", type=int, choices=(1, 8), default=1)
    parser.add_argument("--limit", type=float, default=5)
    parser.add_argument("--encoding", choices=("pb", "bv", "int", "fd", "linear", "maxsat"), default="pb")
    parser.add_argument("--probe-workers", action="store_true")
    args = parser.parse_args()
    with open(args.instance) as source:
        instance = json.load(source)
    result = cp_sat(instance, args.workers, args.limit, args.encoding, args.probe_workers) if args.solver == "cp-sat" else z3_solve(instance, args.workers, args.limit, args.encoding)
    result.update(row=instance["row"], solver=args.solver, workers=args.workers, peak_rss_kib=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss)
    print(json.dumps(result))


if __name__ == "__main__":
    main()
