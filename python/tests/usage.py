# pyright: strict, reportUnnecessaryTypeIgnoreComment=true
"""Programs for the recommended interface. Each ignored line is a mistake the
types must catch: the check fails if one stops being an error."""

from collections.abc import Hashable

from typing_extensions import assert_never, assert_type

import ergodis

# Assign jobs: plain lists.
plan = ergodis.assign([5, 4], [[[3, 0], [0, 3]], [[2, 0], [0, 2]], [[4, 0], [0, 4]]])
assert_type(plan, ergodis.Assignment)
assert_type(plan.choices, tuple[int | None, ...])
print(plan.assigned, plan.all_assigned, plan.choices, plan.total_loads)

# Assign jobs: names in, names out.
hours = {"build": 3, "test": 2, "train": 4, "deploy": 1}
jobs = {job: {"on gpu": {"gpu": h}, "on cpu": {"cpu": h}} for job, h in hours.items()}
named = ergodis.assign({"gpu": 5, "cpu": 4}, jobs)
assert_type(named, ergodis.NamedAssignment[str, str, str])
for job, option in named.choices.items():
    print(job, option or "does not fit")
assert_type(named.total_loads, dict[str, int])

# Select: one budget, then several alternatives.
best = ergodis.select(8, [[(3, 5), (4, 6)], [(4, 7), (6, 9)]])
assert_type(best, ergodis.Selection)
assert_type(best.value, int)
for best in ergodis.select([5, 8], [[(3, 5), (4, 6)], [(4, 7), (6, 9)]]):
    print(best.budget, best.value, best.cost, best.choices)

# Select: a list built without annotations.
versions = [[(3, 5), (4, 6)], [(4, 7)]]
versions.append([(6, 9)])
assert_type(ergodis.select(8, versions), ergodis.Selection)

# Select: names, and a second value that breaks ties.
projects = {"site": {"small": (3, 5), "large": (4, 6)}, "app": {"small": (4, 7), "large": (6, 9)}}
choice = ergodis.select(8, projects)
assert_type(choice, ergodis.NamedSelection[str, str])
print(choice.value, choice.choices["site"])
several = ergodis.select([5, 8], projects, check=False)
assert_type(several, tuple[ergodis.NamedSelection[str, str], ...])
print(ergodis.select(5, [[(3, (5, 1)), (3, (5, 2))]]).values)


# SMT: handle every answer.
def explain(check: ergodis.SmtCheck) -> str:
    """Pyright reports the last line if a case is missing."""
    if check.answer == "sat":
        assert_type(check.model, dict[str, int | bool])
        return f"x = {check.model['x']}"
    if check.answer == "unsat":
        return "contradiction"
    if check.answer == "unknown":
        return f"not decided: {check.reason}"
    assert_never(check)


result = ergodis.smt("(declare-const x Int) (assert (= (* 2 x) 14)) (check-sat)")
first = result.checks[0]
print(result.answers, explain(first))
if isinstance(first, ergodis.Sat):
    print(first.model["x"])

# Rules: least costs, then plain reachability.
roads = {("home", "mall"): 4, ("home", "park"): 1, ("park", "mall"): 2}
found = ergodis.least_costs(
    "dist(y) :- dist(x), road(x, y).", {"road": roads, "dist": {("home",): 0}}
)
assert_type(found, ergodis.LeastCosts[str])
assert_type(found.relation("dist"), dict[tuple[str, ...], int])
print(found.relation("dist"))
closure = ergodis.reachable(
    "path(x, y) :- edge(x, y). path(x, z) :- path(x, y), edge(y, z).",
    {"edge": [(0, 1), (1, 2)]},
)
assert_type(closure.relation("path"), set[tuple[int, ...]])
print((0, 2) in closure.relation("path"))
typed: dict[tuple[str, str], int] = roads
assert_type(ergodis.least_costs("p(x) :- road(x, y).", {"road": typed}), ergodis.LeastCosts[str])

# Errors: one class to catch them all, four to tell them apart.
try:
    ergodis.assign([3, 3], [[[2, 0], [0, 2]]] * 3, max_work=0)
except ergodis.ErgodisInputError as error:
    assert_type(error.path, tuple[Hashable, ...] | None)
    for diagnostic in error.diagnostics:
        print(diagnostic.code, diagnostic.message)
        if diagnostic.help is not None and diagnostic.help.certain:
            print(diagnostic.help.text)
except ergodis.ErgodisTypeError as error:
    print(error.code, error.path)
except ergodis.ErgodisUnsupportedError as error:
    print(error.line, error.column)
except ergodis.ErgodisLimitError as error:
    print(error.limit, error.value)
bad: type[ValueError] = ergodis.ErgodisInputError
wrong: type[TypeError] = ergodis.ErgodisTypeError


def only_at_run_time() -> None:
    """Never called. Python's types accept these; ErgodisTypeError refuses them."""
    ergodis.assign([True], [[[1]]])  # capacities[0] must be an integer, not True
    ergodis.assign(b"\x05", [[[1]]])  # capacities must be a list, not bytes
    ergodis.assign({0: 5}, [[[1]]])  # jobs is a list, but capacities has names


def mistakes(error: ergodis.ErgodisInputError) -> None:
    """Never called."""
    ergodis.assign([5.5, 4], [[[3, 0]]])  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.assign([None], [[[1]]])  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.assign(["5"], [[[1]]])  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.assign("54", [[[1, 0]]])  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.assign({5, 4}, [[[1, 0]]])  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.assign([5], ([[n]] for n in (1, 2)))  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.assign(hours.values(), [[[1]]])  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.assign([1, 1], [[0, 1]])  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.assign({"gpu": 5}, [[[3]]])  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.assign([1], familes=[[[1]]])  # pyright: ignore[reportCallIssue]
    plan.complete  # pyright: ignore[reportAttributeAccessIssue, reportUnknownMemberType]
    ergodis.select(5, [(3, 5), (4, 6)])  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.select(5, [[(3, 5.5)]])  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.select(5, [[(3, 5, 1)]])  # pyright: ignore[reportArgumentType, reportCallIssue]
    several.value  # pyright: ignore[reportAttributeAccessIssue, reportUnknownMemberType]
    for index in plan.choices:
        index + 1  # pyright: ignore[reportOptionalOperand, reportUnusedExpression]
    if result.answers[0] == "usnat":  # pyright: ignore[reportUnnecessaryComparison]
        pass
    first.model  # pyright: ignore[reportAttributeAccessIssue, reportUnknownMemberType]
    ergodis.Sat()  # pyright: ignore[reportCallIssue]
    ergodis.Unknown("too hard")  # pyright: ignore[reportArgumentType]
    ergodis.reachable("p(x) :- e(x).", {"e": ["home"]})  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.reachable("p(x) :- e(x).", {"e": {("home",): 1}})  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.least_costs("p(x) :- e(x).", {"e": [("home",)]})  # pyright: ignore[reportArgumentType, reportCallIssue]
    ergodis.least_costs("p(x) :- e(x).", {"e": {("home",): 1.5}})  # pyright: ignore[reportArgumentType, reportCallIssue]
    error.limit  # pyright: ignore[reportAttributeAccessIssue, reportUnknownMemberType]
