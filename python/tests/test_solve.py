import contextlib
import importlib.util
import io
import os
import pickle
import re
import runpy
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import typing
import unittest
from collections.abc import Callable
from pathlib import Path
from typing import Any
from unittest import mock

import ergodis
from test_errors import has_executable

HERE = Path(__file__).resolve().parent
PACKAGE_PAGE = HERE.parent / "PYPI.md"
ROADS = {("home", "mall"): 4, ("home", "park"): 1, ("park", "mall"): 2}
CLOSURE = "path(x, y) :- edge(x, y). path(x, z) :- path(x, y), edge(y, z)."
# Names that look like numbers, or hold what a path or a message is made of.
ODD_NAMES = ["1", 1, "1.0", 'a "b"', "a.b", "a\nb", "", "{0}", "{option}", ("a", 1), None]


# The package without its types, for input that they refuse or cannot tell apart.
untyped: Any = ergodis


class Number:
    """An integer of another library, such as `numpy.int64`."""

    def __init__(self, value: int) -> None:
        self.value = value

    def __index__(self) -> int:
        return self.value


class Row:
    """A row of another library: a length, positions and nothing else."""

    def __init__(self, *items: Any) -> None:
        self.items_ = items

    def __len__(self) -> int:
        return len(self.items_)

    def __iter__(self) -> Any:
        return iter(self.items_)

    def __getitem__(self, index: int) -> Any:
        return self.items_[index]


@unittest.skipUnless(has_executable(), "needs a built ergodis executable")
class SolveTests(unittest.TestCase):
    def test_package_page_examples_print_the_results_they_show(self):
        blocks = re.findall(r"```python\n(.*?)```", PACKAGE_PAGE.read_text(encoding="utf-8"), re.S)
        self.assertTrue(blocks)
        for block in blocks:
            shown = re.findall(r"(?:^ *print\(.*\)  |^)# (.*)$", block, re.M)
            self.assertTrue(shown, block)
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                exec(compile(block, "PYPI.md", "exec"), {"ergodis": ergodis})
            self.assertEqual(output.getvalue().splitlines(), shown)

    def test_the_agreed_programs_run(self):
        output = io.StringIO()
        with (
            mock.patch.dict(sys.modules, typing_extensions=typing),
            contextlib.redirect_stdout(output),
        ):
            runpy.run_path(str(HERE / "usage.py"))
        lines = output.getvalue().splitlines()
        self.assertIn("train does not fit", lines)
        self.assertIn("('sat',) x = 7", lines)
        self.assertIn("{('home',): 0, ('mall',): 3, ('park',): 1}", lines)
        self.assertEqual(lines[-1], "max-work 0")

    @unittest.skipUnless(shutil.which("pyright"), "needs pyright")
    def test_the_agreed_programs_have_the_agreed_types(self):
        command = ["pyright", "--project", str(HERE.parent)]
        result = subprocess.run(command, capture_output=True, text=True, check=False)
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_assign_leaves_a_job_that_does_not_fit_without_an_option(self):
        plan = ergodis.assign([1], [[[1]], [[1]]])
        self.assertEqual((plan.assigned, plan.all_assigned), (1, False))
        self.assertEqual(sorted(plan.choices, key=str), [0, None])
        self.assertEqual(plan.total_loads, (1,))
        self.assertGreater(plan.work, 0)

    def test_assign_with_names_keeps_them_and_their_order(self):
        capacities = {"gpu": 5, "cpu": 4, "disk": 1}
        jobs: Any = {"z": {"a": {"gpu": 9}, "b": {"cpu": 4}}, "a": {"b": {"gpu": 5}}, "m": {"x": {}}}
        plan = untyped.assign(capacities, jobs)
        self.assertEqual(list(plan.choices.items()), [("z", "b"), ("a", "b"), ("m", "x")])
        self.assertEqual(
            list(plan.total_loads.items()), [("gpu", 5), ("cpu", 4), ("disk", 0)]
        )
        self.assertEqual((plan.assigned, plan.all_assigned), (3, True))

    def test_nothing_to_assign_is_an_answer(self):
        self.assertEqual(ergodis.assign([], []).choices, ())
        self.assertTrue(ergodis.assign({}, {}).all_assigned)
        self.assertEqual(ergodis.assign([1], [[]]).choices, (None,))

    def test_assign_gives_the_same_count_in_parallel(self):
        jobs = [[[1, 0], [0, 1]]] * 4
        self.assertEqual(ergodis.assign([2, 1], jobs, threads=2).assigned, 3)

    def test_a_positive_grading_gives_the_same_assignment(self):
        # Five of the six jobs fit: two use 2 of the first capacity each and three
        # use 1 of the second. Weights 1 and 2 give every option the total 2.
        jobs = [[[2, 0], [0, 1]]] * 6
        for grading in (None, [1, 2]):
            plan = ergodis.assign([4, 3], jobs, positive_grading=grading)
            self.assertEqual((plan.assigned, plan.total_loads), (5, (4, 3)))
        named = {f"job {i}": {"gpu": {"gpu": 2}, "cpu": {"cpu": 1}} for i in range(6)}
        plan = ergodis.assign(
            {"gpu": 4, "cpu": 3}, named, positive_grading={"cpu": 2, "gpu": 1}
        )
        self.assertEqual((plan.assigned, plan.total_loads), (5, {"gpu": 4, "cpu": 3}))

    def test_a_race_gives_the_same_answers(self):
        script = "(declare-const x Int)(assert (> x 2))(check-sat)(assert (< x 3))(check-sat)"
        for threads in (None, 2):
            result = ergodis.smt(script, threads=threads, race=True)
            self.assertEqual(result.answers, ("sat", "unsat"))
            check = result.checks[0]
            assert check.answer == "sat"
            self.assertGreater(check.model["x"], 2)

    def test_select_ranks_values_in_order_and_takes_one_or_many_budgets(self):
        groups: Any = [[(2, (1, 5)), (3, (1, 9))], [(1, (0, 50))], []]
        best = untyped.select(3, groups)
        self.assertEqual((best.values, best.cost, best.choices), ((1, 55), 3, (0, 0, None)))
        self.assertEqual(best.value, 1)
        self.assertTrue(best.certificate_checked)
        many = untyped.select([4, 0, 4], groups, check=False)
        self.assertEqual([item.values for item in many], [(1, 59), (0, 0), (1, 59)])
        self.assertEqual([item.budget for item in many], [4, 0, 4])
        self.assertFalse(many[0].certificate_checked)

    def test_select_with_names(self):
        groups = {"z": {"s": (3, 5), "l": (4, 6)}, "a": {"s": (4, 7), "l": (6, 9)}}
        low, high = ergodis.select([5, 8], groups)
        self.assertEqual(list(low.choices.items()), [("z", None), ("a", "s")])
        self.assertEqual(list(high.choices.items()), [("z", "l"), ("a", "s")])
        self.assertEqual((high.value, high.cost), (13, 8))

    def test_integers_stay_exact(self):
        best = ergodis.select(1, [[(1, 2**63 - 1)]])
        self.assertEqual(best.value, 9223372036854775807)
        result = ergodis.smt(f"(declare-const x Int)(assert (= x {2**53 + 1}))(check-sat)")
        self.assertEqual(result.checks, (ergodis.Sat({"x": 9007199254740993}),))
        facts = {"e": [(-(2**63),), (2**63 - 1,)]}
        self.assertEqual(
            ergodis.reachable("p(x) :- e(x).", facts).relation("p"),
            {(-9223372036854775808,), (9223372036854775807,)},
        )

    def test_odd_names_come_back_as_they_were_given(self):
        capacities: Any = {name: 1 for name in ODD_NAMES}
        # None names no option: in an answer it means that a job has none.
        options = {name: "None" if name is None else name for name in ODD_NAMES}
        jobs: Any = {name: {option: {name: 1}} for name, option in options.items()}
        plan = untyped.assign(capacities, jobs)
        self.assertEqual(list(plan.choices.items()), list(options.items()))
        self.assertEqual(plan.assigned, len(jobs))
        self.assertEqual(list(plan.total_loads.items()), [(name, 1) for name in ODD_NAMES])
        for name, option in options.items():
            wrong: Any = {**jobs, name: {option: {name: -1}}}
            with self.assertRaises(ergodis.ErgodisInputError) as caught:
                untyped.assign(capacities, wrong)
            self.assertEqual(caught.exception.path, ("jobs", name, option, name))
            self.assertEqual(len(str(caught.exception).splitlines()), 1)
        groups: Any = {name: {option: (0, 1)} for name, option in options.items()}
        self.assertEqual(untyped.select(0, groups).choices, options)
        with self.assertRaises(ergodis.ErgodisInputError) as caught:
            untyped.assign({"a.b": 1}, {1: {"{0}": {"a.b": -1}}})
        self.assertTrue(
            str(caught.exception).startswith('[number-range] jobs[1]["{0}"]["a.b"] is -1, ')
        )

    def test_odd_labels_come_back_as_they_were_given(self):
        labels = [(name,) for name in ODD_NAMES if isinstance(name, str)]
        result = ergodis.reachable("p(x) :- e(x).", {"e": labels})
        self.assertEqual(result.relation("p"), set(labels))
        costs = {label: cost for cost, label in enumerate(labels)}
        least = ergodis.least_costs("p(x) :- e(x).", {"e": costs})
        self.assertEqual(list(least.relation("p").items()), sorted(costs.items()))

    def test_a_closure_over_a_few_hundred_labels(self):
        # Two rings, so a node reaches exactly the nodes of its own ring.
        rings = [range(200), range(200, 300)]
        after = {ring[i]: ring[(i + 1) % len(ring)] for ring in rings for i in range(len(ring))}
        found = ergodis.reachable(CLOSURE, {"edge": list(after.items())}, support=True)
        pairs = {(a, b) for ring in rings for a in ring for b in ring}
        self.assertEqual(found.relation("path"), pairs)
        costs = ergodis.least_costs(CLOSURE, {"edge": {edge: 2 for edge in after.items()}})
        steps = {
            (a, b): 2 * ((b - a) % len(ring) or len(ring)) for ring in rings for a in ring for b in ring
        }
        self.assertEqual(costs.relation("path"), steps)

    def test_labels_that_are_equal_as_integers_are_one_label(self):
        facts: Any = {"e": [(Number(1),), (1,)]}
        self.assertEqual(untyped.reachable("p(x) :- e(x).", facts).relation("p"), {(1,)})

    def test_integers_and_rows_of_another_library(self):
        plan: Any = untyped.assign(Row(Number(2)), Row(Row(Row(Number(2)))))
        self.assertEqual((plan.choices, plan.total_loads), ((0,), (2,)))
        best: Any = untyped.select(Number(4), [[Row(Number(4), Row(1, 2))], [[4, [1, 1]]]])
        self.assertEqual((best.values, best.choices), ((1, 2), (0, None)))
        facts: Any = {"e": Row(Row("a", "b"), ["b", "c"])}
        result = untyped.reachable("p(x) :- e(x, y).", facts)
        self.assertEqual(result.relation("p"), {("a",), ("b",)})

    @unittest.skipUnless(importlib.util.find_spec("numpy"), "needs NumPy")
    def test_numpy(self):
        numpy: Any = importlib.import_module("numpy")
        # Either option fits alone, so either is a best plan for the one job.
        plan: Any = untyped.assign(numpy.array([5, 4]), numpy.array([[[3, 0], [0, 3]]]))
        self.assertEqual((plan.assigned, plan.all_assigned), (1, True))
        self.assertIn((plan.choices, plan.total_loads), [((0,), (3, 0)), ((1,), (0, 3))])
        self.assertEqual({type(load) for load in plan.total_loads}, {int})
        best: Any = untyped.select(numpy.int64(4), numpy.array([[[3, 5], [4, 6]]]))
        self.assertEqual((best.value, best.choices), (6, (1,)))
        self.assertEqual(len(untyped.select(numpy.array([4]), [])), 1)
        self.assertTrue(untyped.assign([1], [[[1]]], timeout=numpy.float32(2.5)).all_assigned)
        edges: Any = {"edge": numpy.array([[0, 1], [1, 2]])}
        self.assertIn((0, 2), untyped.reachable(CLOSURE, edges).relation("path"))
        for value, text in ((numpy.True_, "True"), (numpy.float64(3), "3.0")):
            with self.assertRaisesRegex(ergodis.ErgodisTypeError, f"an integer, not {text}"):
                untyped.assign([value], [])
        with self.assertRaisesRegex(ergodis.ErgodisTypeError, "must be a list"):
            untyped.assign(numpy.array(3), [])

    def test_smt_names_a_fixed_capacity_that_stopped_it(self):
        # The search holds integers below 2^1024.
        result = ergodis.smt(f"(declare-const x Int)(assert (= x {2**1024}))(check-sat)")
        self.assertEqual(result.checks, (ergodis.Unknown("capacity"),))

    def test_smt_answers_each_check_in_order(self):
        result = ergodis.smt(
            "(declare-const x Int)(declare-const b Bool)(assert (= x 3))(assert b)(check-sat)"
            "(push 1)(assert (< x 2))(check-sat)(pop 1)"
            # y is 2^62 and z is 2^124, so w would be 2^123 + 1/2.
            "(declare-const w Int)(declare-const y Int)(declare-const z Int)"
            "(assert (= y 4611686018427387904))(assert (= z (* 4611686018427387904 y)))"
            "(assert (< z (* 2 w) (+ z 2)))(check-sat)"
        )
        self.assertEqual(
            result.checks,
            (
                ergodis.Sat({"b": True, "x": 3}),
                ergodis.Unsat(),
                ergodis.Unknown("integer-range"),
            ),
        )
        self.assertEqual(result.answers, ("sat", "unsat", "unknown"))
        self.assertEqual(result.output, "sat\nunsat\nunknown\n")

    def test_smt_integers_beyond_64_bits_are_exact(self):
        result = ergodis.smt(
            "(declare-const x Int)(push 1)(declare-const y Int)(assert (= x 9223372036854775807))"
            "(assert (= y (+ x 1)))(check-sat)(pop 1)"
            "(push 1)(assert (= (* 100000000000000000000000000000 x) (* 100000000000000000000000000000 3)))"
            "(check-sat)(pop 1)"
            "(push 1)(assert (< x 1000000000000000000000000000000))(assert (> x 0))(check-sat)(pop 1)"
            "(assert (< (* 1000003 (- 9956830634813)) x))(assert (< x (- 9956860505304904437)))(check-sat)"
        )
        self.assertEqual(result.answers, ("sat", "sat", "sat", "sat"))
        self.assertEqual(result.checks[0], ergodis.Sat({"x": 2**63 - 1, "y": 2**63}))
        self.assertEqual(result.checks[1], ergodis.Sat({"x": 3}))
        bounded = result.checks[2]
        assert bounded.answer == "sat"
        self.assertTrue(0 < bounded.model["x"] < 10**30)
        # 1000003 * 9956830634813 = 9956860505304904439, beyond 2^63 - 1.
        self.assertEqual(result.checks[3], ergodis.Sat({"x": -9956860505304904438}))

    def test_a_name_in_a_model_is_not_an_answer(self):
        result = ergodis.smt("(declare-const |a\nunsat\r\n(b| Int)(check-sat)(get-model)(check-sat)")
        self.assertEqual(result.answers, ("sat", "sat"))
        check = result.checks[0]
        assert check.answer == "sat"
        self.assertEqual(list(check.model), ["a\nunsat\r\n(b"])

    def test_reachable_lists_the_facts_that_follow(self):
        result = ergodis.reachable(CLOSURE, {"edge": [(0, 1), (1, 2)]}, support=True)
        self.assertEqual(result.program["domain"], 3)
        self.assertEqual(result.labels, (0, 1, 2))
        self.assertIn("witnesses", result.certificate)
        for edges in ([(0, 1), (1, 2)], {(0, 1), (1, 2)}, {(0, 1): 5, (1, 2): 6}.keys()):
            for support in (False, True):
                result = ergodis.reachable(CLOSURE, {"edge": edges}, support=support)
                self.assertEqual(result.relation("path"), {(0, 1), (0, 2), (1, 2)})
                self.assertEqual(result.relation("edge"), {(0, 1), (1, 2)})

    def test_least_costs_adds_costs_and_keeps_the_least(self):
        found = ergodis.least_costs(
            "dist(y) :- dist(x), road(x, y).", {"road": ROADS, "dist": {("home",): 0}}
        )
        self.assertEqual(
            list(found.relation("dist").items()), [(("home",), 0), (("mall",), 3), (("park",), 1)]
        )
        self.assertEqual(found.relation("road"), ROADS)

    def test_a_relation_without_facts_is_an_empty_list_or_dictionary(self):
        nothings: list[Any] = [[], {}, set[Any]()]
        for nothing in nothings:
            empty = {"e": nothing}
            self.assertEqual(untyped.reachable("p(x) :- e(x).", empty).relation("p"), set())
            self.assertEqual(untyped.least_costs("p(x) :- e(x).", empty).relation("p"), {})

    def test_results_do_not_change_with_what_the_caller_does_to_them(self):
        result = ergodis.reachable("p(x) :- e(x).", {"e": [("a",)]})
        result.relation("p").clear()
        self.assertEqual(result.relation("p"), {("a",)})
        self.assertEqual(repr(result), "<Reachable with the number of facts p: 1, e: 1>")
        copied = pickle.loads(pickle.dumps(result))
        self.assertEqual(copied.relation("p"), {("a",)})

    def test_stored_results_name_only_the_public_module(self):
        checks = "(declare-const x Int)(check-sat)(assert (= (* 2 x) 18446744073709551617))(check-sat)"
        for result in (
            ergodis.assign([1], [[[1]]]),
            ergodis.assign({"a": 1}, {"b": {"c": {"a": 1}}}),
            ergodis.select([1], [[(1, 1)]]),
            ergodis.select(1, {"a": {"b": (1, 1)}}),
            ergodis.smt(checks + "(assert false)(check-sat)"),
            ergodis.least_costs("p(x) :- e(x).", {"e": {("a",): 1}}),
            ergodis.reachable("p(x) :- e(x).", {"e": [("a",)]}),
        ):
            stored = pickle.dumps(result)
            self.assertNotIn(b"ergodis._", stored)
            self.assertEqual(repr(pickle.loads(stored)), repr(result))

    def test_run_returns_the_document_of_a_subcommand(self):
        reply = ergodis.run(["assign"], {"capacities": [1], "jobs": [[[1]]]})
        self.assertEqual((reply["choices"], reply["total_loads"]), ([0], [1]))

    def test_module_entry_point_runs_the_command(self):
        result = subprocess.run(
            [sys.executable, "-m", "ergodis", "--version"],
            capture_output=True, check=True, text=True, env=os.environ,
        )
        self.assertRegex(result.stdout, r"^ergodis \d+\.\d+\.\d+")

    def test_the_package_and_the_command_have_the_version_of_the_release(self):
        manifest = (HERE.parents[1] / "Cargo.toml").read_text(encoding="utf-8")
        release = re.search(r'(?m)^version = "([^"]+)"$', manifest)
        assert release is not None
        self.assertEqual(ergodis.__version__, release[1])
        self.assertEqual(ergodis.run(["--version"]), f"ergodis {release[1]}")
        self.assertEqual(ergodis.run(["-V"], {}), f"ergodis {release[1]}")

    def test_run_returns_the_help_of_a_subcommand_as_text(self):
        text = ergodis.run(["assign", "--help"])
        self.assertTrue(text.startswith("Assign as many jobs as fit the capacities"), text)
        self.assertEqual(ergodis.run(["help", "assign"]), text)
        self.assertIn("Usage: ergodis <COMMAND>", ergodis.run(["help"]))

    def test_run_without_a_document_needs_a_text_reply(self):
        for arguments in (["assign"], ["schedule"], []):
            with self.assertRaises(ergodis.ErgodisTypeError) as raised:
                ergodis.run(arguments)
            self.assertEqual(raised.exception.code, "no-document")
            self.assertEqual(
                str(raised.exception),
                "[no-document] run needs a document unless the arguments ask for "
                "help, --version or --help\n"
                "  = help: pass the document that the subcommand reads",
            )
        # An explicit None is a document: JSON null, which assign refuses.
        with self.assertRaises(ergodis.ErgodisTypeError) as raised:
            ergodis.run(["assign"], None)
        self.assertEqual(raised.exception.code, "not-an-object")


# A call that runs for minutes: sixty jobs of two options each on sixty-five
# capacities, more resources than the count bound accepts.
LONG_CALL = """
import random, ergodis
rng = random.Random(0)
jobs = [[[rng.randint(1, 20) for _ in range(65)] for _ in range(2)] for _ in range(60)]
ergodis.assign([100] * 65, jobs)
"""


def _children(pid: int) -> list[int]:
    """The processes whose parent is `pid`, read from /proc."""
    found: list[int] = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            status = (entry / "stat").read_text()
        except OSError:
            continue
        # The command name in brackets may hold spaces; the parent follows the state.
        if int(status.rsplit(")", 1)[1].split()[1]) == pid:
            found.append(int(entry.name))
    return found


def _running(pid: int) -> bool:
    """Whether `pid` is a process that has not exited."""
    try:
        status = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return False
    return status.rsplit(")", 1)[1].split()[0] != "Z"


def _wait_for(condition: Callable[[], bool], seconds: float) -> bool:
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if condition():
            return True
        time.sleep(0.05)
    return condition()


# A call whose answer goes to a file, since the standard streams may be closed.
CLOSED_STREAM_CALL = """
import sys, ergodis
with open(sys.argv[1], "w") as report:
    try:
        report.write(str(ergodis.assign([4], [[[5], [4]]]).choices))
        report.write(str(ergodis.smt("(check-sat)").answers))
    except Exception as error:
        report.write(str(error))
"""


@unittest.skipUnless(has_executable(), "needs a built ergodis executable")
@unittest.skipUnless(os.name == "posix", "closes streams with a POSIX shell")
class ClosedStreamTests(unittest.TestCase):
    def test_calls_answer_when_the_caller_has_a_standard_stream_closed(self):
        for closed in ("<&-", ">&-", "2>&-", "<&- >&-", "<&- 2>&-", ">&- 2>&-", "<&- >&- 2>&-"):
            with self.subTest(closed=closed), tempfile.TemporaryDirectory() as directory:
                report = Path(directory, "report")
                subprocess.run(
                    ["sh", "-c", f'exec "$0" "$@" {closed}', sys.executable, "-c",
                     CLOSED_STREAM_CALL, str(report)],
                    check=True, timeout=60,
                )
                self.assertEqual(report.read_text(), "(1,)('sat',)")


@unittest.skipUnless(has_executable(), "needs a built ergodis executable")
@unittest.skipUnless(Path("/proc/self/stat").exists(), "finds the solver process through /proc")
class CallerEndsTests(unittest.TestCase):
    def test_the_solver_ends_when_its_caller_is_killed(self):
        for number in (signal.SIGKILL, signal.SIGTERM, signal.SIGHUP):
            with self.subTest(signal=number.name):
                caller = subprocess.Popen([sys.executable, "-c", LONG_CALL], env=os.environ)
                solvers: list[int] = []

                def started() -> bool:
                    solvers[:] = _children(caller.pid)
                    return bool(solvers)

                try:
                    self.assertTrue(_wait_for(started, 30), "the call did not start the solver")
                    caller.send_signal(number)
                    caller.wait()
                    gone = _wait_for(lambda: not any(map(_running, solvers)), 5)
                    self.assertTrue(gone, "the solver outlived its caller")
                finally:
                    caller.kill()
                    caller.wait()
                    for solver in solvers:
                        with contextlib.suppress(ProcessLookupError):
                            os.kill(solver, signal.SIGKILL)


if __name__ == "__main__":
    unittest.main()
