import contextlib
import copy
import errno
import json
import os
import pickle
import random
import re
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import unittest
from collections.abc import Generator
from importlib import metadata
from pathlib import Path
from typing import Any
from unittest import mock

import ergodis
from ergodis import _command, _inputs, diagnostics
from ergodis._binary import executable, package_version

ANSWER = '{"budget": 1, "cost": 0, "values": [0], "choices": [], "certificate_checked": true}'
CATALOGUE = Path(__file__).resolve().parents[2] / "tests/fixtures/error_catalogue.txt"
IN_PYTHON = {
    "--max-work": "max_work",
    "--no-check": "check=False",
    "--timeout": "timeout",
    "--threads": "threads",
    "--race": "race=True",
}


class FileName:
    """A path of another library: it has a name for the system and nothing else."""

    def __fspath__(self) -> str:
        return "rules.dl"


def has_executable() -> bool:
    try:
        executable("ergodis", "ERGODIS_BIN")
    except ergodis.ErgodisNotFoundError:
        return False
    return True


@contextlib.contextmanager
def little_memory() -> Generator[None]:
    """Give the command 80 MB of address space."""
    command = executable("ergodis", "ERGODIS_BIN")
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "ergodis"
        limits = "ulimit -c 0; ulimit -v 80000"
        path.write_text(f"#!/bin/sh\n{limits}\nexec {command} \"$@\"\n", encoding="utf-8")
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        with mock.patch.dict(os.environ, ERGODIS_BIN=str(path)):
            yield


# Texts of the approved catalogue, each with a call that raises it.
WRONG_TYPES: list[tuple[Any, str]] = [
    (lambda: ergodis.assign([5], [[[3.0]]]),  # pyright: ignore
     "[not-an-integer] jobs[0][0][0] must be an integer, not 3.0\n"
     "  = help: write 3, or convert it yourself with int() once you know it is whole"),
    (lambda: ergodis.assign([True], [[[1]]]),
     "[not-an-integer] capacities[0] must be an integer, not True\n  = found: a Boolean"),
    (lambda: ergodis.assign(["5"], [[[1]]]),  # pyright: ignore
     '[not-an-integer] capacities[0] must be an integer, not the text "5"'),
    (lambda: ergodis.assign({"gpu": 5}, {"build": {"fast": {"gpu": None}}}),  # pyright: ignore
     '[not-an-integer] jobs["build"]["fast"]["gpu"] must be an integer, not None\n'
     "  = help: leave out a capacity the option does not use"),
    (lambda: ergodis.assign(5, []),  # pyright: ignore
     "[not-a-list] capacities must be a list of integers or named integers, not 5"),
    (lambda: ergodis.assign("54", []),  # pyright: ignore
     '[not-a-list] capacities must be a list of integers or named integers, not the text "54"'),
    (lambda: ergodis.select(b"\x05", [[(3, 5)]]),
     "[not-a-list] budget must be an integer or a list of integers, not bytes\n"
     "  = help: if these bytes are numbers, pass list(value)"),
    (lambda: ergodis.assign({5, 4}, [[[1, 0]]]),  # pyright: ignore
     "[not-a-list] capacities must be a list, but a set has no order\n"
     "  = help: pass a list, so that each load belongs to a known capacity"),
    (lambda: ergodis.assign([5], [([n] for n in (1, 2))]),  # pyright: ignore
     "[not-a-list] jobs[0] must be a list of options, but a generator can be read only once\n"
     "  = help: wrap it in list(...)"),
    (lambda: ergodis.assign({"gpu": 5}, [[[3]]]),  # pyright: ignore
     "[mixed-forms] jobs is a list, but capacities has names\n"
     '  = help: name the jobs too, for example {"build": {"fast": {"gpu": 3}}}'),
    (lambda: ergodis.assign([5], {"build": {"fast": {"gpu": 3}}}),  # pyright: ignore
     "[mixed-forms] capacities is a list, but jobs has names\n"
     '  = help: name the capacities too, for example {"gpu": 5}'),
    (lambda: ergodis.select(5, [[(3, 5, 1)]]),  # pyright: ignore
     "[pair-shape] groups[0][0] must be a (cost, value) pair, not 3 items\n"
     "  = found: (3, 5, 1)\n"
     "  = help: for values that break ties, write (3, (5, 1))"),
    (lambda: ergodis.reachable("p(x) :- e(x).", {"e": ["home"]}),  # pyright: ignore
     '[not-a-tuple] facts["e"][0] must be a tuple of labels, not the text "home"\n'
     '  = help: write ("home",) with a comma for one label'),
    (lambda: ergodis.reachable("p(x) :- e(x).", {"e": [("home",), (1,)]}),  # pyright: ignore
     '[mixed-labels] facts mixes text and integer labels: "home" and 1\n'
     "  = expected: labels that are all text or all integers"),
    (lambda: ergodis.reachable("p(x) :- e(x).", {"e": [(True,)]}),
     '[not-a-label] facts["e"][0][0] must be text or an integer, not True'),
    (lambda: ergodis.least_costs("p(x) :- e(x).", {"e": [("home",)]}),  # pyright: ignore
     '[costs-form] facts["e"] lists tuples without costs\n'
     '  = expected: a cost for each tuple, such as {("home",): 0}'),
    (lambda: ergodis.smt(b"(check-sat)"),  # pyright: ignore
     "[not-a-string] script must be text, not bytes\n  = help: call .decode() first"),
    (lambda: ergodis.smt(Path("problem.smt2")),  # pyright: ignore
     f"[not-a-string] script must be text, not a value of type {type(Path()).__name__}\n"
     "  = help: call .read_text() first"),
    (lambda: ergodis.reachable(FileName(), {}),  # pyright: ignore
     "[not-a-string] rules must be text, not a value of type FileName\n"
     "  = help: read the file first"),
    (lambda: ergodis.smt("", timeout=True),
     "[option-type] timeout must be a number of seconds, not True"),
    (lambda: ergodis.select(1, [], check="no"),  # pyright: ignore
     '[option-type] check must be true or false, not the text "no"'),
    (lambda: ergodis.assign([5, 5], [], positive_grading=[1.0, 1]),  # pyright: ignore
     "[not-an-integer] positive_grading[0] must be an integer, not 1.0\n"
     "  = help: write 1, or convert it yourself with int() once you know it is whole"),
    (lambda: ergodis.assign([5], [], positive_grading=5),  # pyright: ignore
     "[not-a-list] positive_grading must be a list of integers, not 5"),
    (lambda: ergodis.assign([5], [], positive_grading={"gpu": 1}),  # pyright: ignore
     "[mixed-forms] positive_grading has names, but capacities is a list\n"
     "  = help: give a list with one weight for each capacity, in the same order"),
    (lambda: ergodis.assign({"gpu": 5}, {}, positive_grading=[1]),  # pyright: ignore
     "[mixed-forms] positive_grading is a list, but capacities has names\n"
     '  = help: name the weights too, for example {"gpu": 1}'),
    (lambda: ergodis.smt("", race="yes"),  # pyright: ignore
     '[option-type] race must be true or false, not the text "yes"'),
    (lambda: ergodis.assign([5.5, 4], [[[3, None]], [[2]]]),  # pyright: ignore
     "[not-an-integer] capacities[0] must be an integer, not 5.5\n\n"
     "[not-an-integer] jobs[0][0][1] must be an integer, not None"),
]
WRONG_INPUT: list[tuple[Any, str]] = [
    (lambda: ergodis.assign([5, 4], [[[3, 0]], [[2]]]),
     "[load-count] jobs[1][0] has 1 load, but there are 2 capacities\n"
     "  = found: [2]\n  = expected: one load for each capacity"),
    (lambda: ergodis.assign({"gpu": 5, "cpu": 4}, {"build": {"fast": {"gpuu": 3}}}),
     '[unknown-resource] jobs["build"]["fast"] uses "gpuu", which is not a capacity\n'
     '  = expected: "gpu" or "cpu"\n  = guess: did you mean "gpu"?'),
    (lambda: ergodis.assign({"cpu": 4, "gpu": 5}, {"build": {"fast": {"gpu": -1}}}),
     '[number-range] jobs["build"]["fast"]["gpu"] is -1, '
     "but a load must be from 0 to 4294967295"),
    (lambda: ergodis.select(5, [[(-1, 1)]]),
     "[number-range] groups[0][0] costs -1, but a cost must be from 0 to 4294967295"),
    (lambda: ergodis.select([], [[(1, 1)]]),
     "[no-budget] budget is an empty list\n"
     "  = expected: one budget, or a list with at least one"),
    (lambda: ergodis.select(5, [[(1, 1)], [(1, (2, 3))]]),
     "[value-count] groups[1][0] has 2 values, but groups[0][0] has 1\n"
     "  = found: (2, 3)\n  = expected: the same number of values in every option"),
    (lambda: ergodis.select(5, {"a": {"s": (1, 1)}, "b": {"l": (1, (2, 3))}}),
     '[value-count] groups["b"]["l"] has 2 values, but groups["a"]["s"] has 1\n'
     "  = found: (2, 3)\n  = expected: the same number of values in every option"),
    (lambda: ergodis.reachable(
        "p(x) :- road(x, y).", {"road": [("home", "mall"), ("park",)]}),
     '[tuple-length] facts["road"][1] has 1 label, but the rules use `road` with 2\n'
     '  = found: ("park",)'),
    (lambda: ergodis.least_costs("p(x) :- road(x, y).", {"road": {("home", "mall"): -4}}),
     '[number-range] facts["road"][("home", "mall")] costs -4, '
     "but a cost must be from 0 to 4294967294"),
    (lambda: ergodis.reachable("p(x) :- dist(x), road(x).", {"dist": [("a",)], "road": []})
     .relation("dits"),
     '[unknown-relation] the result has no relation "dits"\n'
     '  = expected: "p", "dist" or "road"\n  = guess: did you mean "dist"?'),
    (lambda: ergodis.smt("\ud800"),
     "[not-text] script contains half of a surrogate pair at line 1, column 1"),
    # A line of a script ends at a line feed, a carriage return or both.
    (lambda: ergodis.smt("(check-sat)\n\n é\ud800"),
     "[not-text] script contains half of a surrogate pair at line 3, column 3"),
    (lambda: ergodis.smt("(check-sat)\r\r é\ud800"),
     "[not-text] script contains half of a surrogate pair at line 3, column 3"),
    (lambda: ergodis.smt("(check-sat)\r\n\r\n é\ud800"),
     "[not-text] script contains half of a surrogate pair at line 3, column 3"),
    (lambda: ergodis.smt("", timeout=-1),
     "[option-range] timeout is -1, but it must be 0 or more seconds"),
    (lambda: ergodis.smt("", threads=0), "[option-range] threads is 0, but it must be 1 or more"),
    (lambda: ergodis.smt("", threads=1, race=True),
     "[option-range] threads is 1, but it must be 2 or more with race=True"),
    (lambda: ergodis.assign([5, 5], [[[2, 0], [0, 1]]], positive_grading=[1]),
     "[weight-count] positive_grading has 1 weight, but there are 2 capacities\n"
     "  = expected: one weight for each capacity"),
    (lambda: ergodis.assign([5, 5], [[[2, 0], [0, 1]]], positive_grading=[1, 1]),
     "[grading] positive_grading gives jobs[0][1] the total 1, but jobs[0][0] 2\n"
     "  = expected: the same total of weight times load for every option\n"
     "  = help: leave it out; it only changes speed"),
    (lambda: ergodis.assign(
        {"gpu": 5, "cpu": 5}, {"job": {"fast": {"gpu": 1}}}, positive_grading={"cpu": 0, "gpu": 1}
    ),
     '[number-range] positive_grading["cpu"] is 0, but a weight must be from 1 to 4294967295'),
    (lambda: ergodis.assign(
        {"gpu": 5, "cpu": 5, "disk": 1}, {"job": {"fast": {"gpu": 1}}}, positive_grading={"gpu": 1}
    ),
     '[weight-count] positive_grading has no weight for "cpu" or "disk"\n'
     "  = expected: one weight for each capacity"),
    (lambda: ergodis.assign(
        {"gpu": 5, "cpu": 4}, {"job": {"fast": {"gpu": 1}}}, positive_grading={"gpuu": 1, "cpu": 1}
    ),
     '[unknown-resource] positive_grading has a weight for "gpuu", which is not a capacity\n'
     '  = expected: "gpu" or "cpu"\n  = guess: did you mean "gpu"?'),
    (lambda: ergodis.assign(
        {"a": 5, "b": 5}, {"job": {"fast": {"a": 1}}}, positive_grading={"a": 1, "c": 1}
    ),
     '[unknown-resource] positive_grading has a weight for "c", which is not a capacity\n'
     '  = expected: "a" or "b"\n\n'
     '[weight-count] positive_grading has no weight for "b"\n'
     "  = expected: one weight for each capacity"),
]
LIMITS: list[tuple[Any, str, float]] = [
    (lambda: ergodis.assign([3, 3], [[[2, 0], [0, 2]]] * 3, max_work=0),
     # Each capacity has room for one job of two units.
     "[max-work] stopped at max_work, 0; the best plan found assigns 2 of 3 jobs\n"
     "  = help: work on a finished assignment shows how much a similar problem takes", 0),
    (lambda: ergodis.smt("(check-sat)", timeout=0),
     "[timeout] the timeout passed before the end of the script was reached", 0),
    (lambda: ergodis.select(5, [[(3, 5)]], timeout=0),
     "[timeout] stopped after the timeout of 0 seconds, before the answer was found\n"
     "  = help: raise timeout, or leave it out to run until the answer is found", 0),
    (lambda: ergodis.select(5, [[(1, 1)] * 256]),
     "[options-per-group] groups[0] has 256 options, but a group can have at most 255", 255),
    # 17 + 16 * 255 + 1 choices, for 2097152 entries and one budget.
    (lambda: ergodis.select(2097151, [[(500000, 1)] * 255] * 16 + [[(1, 1)]]),
     "[certificate-work] the proof of this answer needs up to 8594132994 comparisons, "
     "but select makes at most 8589934592\n"
     "  = help: pass check=False for the same answer without a checked proof", 2**33),
    (lambda: ergodis.reachable(
        "p(x) :- e(x, y).", {"e": [(i % 20, (i + 1) % 20) for i in range(262145)]}),
     "[facts] there are 262145 facts, but a program can have at most 262144\n"
     "  = help: give each fact once", 2**18),
    # 644 ** 3 + 644 ** 2 = 267504720 choices of labels, and 645 labels pass 2 ** 28.
    (lambda: ergodis.reachable(
        "path(x, y) :- edge(x, y). path(x, z) :- path(x, y), edge(y, z).",
        {"edge": [(i, i + 1) for i in range(1999)]}),
     "[labels] there are 2000 labels, but a program can have at most 1024\n"
     "  = help: 644 labels fit these rules", 1024),
    (lambda: ergodis.reachable("p(x) :- e(x).", {"e": [("a",)]}, timeout=0),
     "[timeout] stopped after the timeout of 0 seconds, before the answer was found and checked\n"
     "  = help: raise timeout, or leave it out to run until the answer is found", 0),
]


def _reap(*_: Any) -> None:
    with contextlib.suppress(ChildProcessError):
        while os.waitpid(-1, os.WNOHANG)[0]:
            pass


@contextlib.contextmanager
def handled(number: int, handler: Any) -> Generator[None, None, None]:
    """Handle a signal this way, and as before afterwards."""
    before = signal.signal(number, handler)
    try:
        yield
    finally:
        signal.signal(number, before)


class CatalogueTests(unittest.TestCase):
    @unittest.skipUnless(CATALOGUE.is_file(), "needs the error catalogue of a checkout")
    def test_every_report_has_the_approved_text(self):
        replayed = 0
        for entry in CATALOGUE.read_text(encoding="utf-8").split("=== ")[1:]:
            request, rest = entry.split("\n--- text\n")
            text, report = rest.split("\n--- json\n")
            report = report.split("\n--- stdout\n")[0]
            if '"source":"input"' in report:
                continue  # Unreadable JSON, which Python never sends.
            for flag, spelling in IN_PYTHON.items():
                text = text.replace(flag, spelling)
            text = re.sub(r"^error(\[[\w-]+\]): ", r"\1 ", text, flags=re.M)
            error = _command._failure(json.loads(report), None)  # pyright: ignore[reportPrivateUsage]
            self.assertEqual(str(error), text, request)
            self.assertEqual(error.code, json.loads(report)["diagnostics"][0]["code"])
            replayed += 1
        self.assertGreater(replayed, 200)

    def test_a_text_cannot_hold_the_marker_of_an_option(self):
        template = "error[x]: {option} is 1\n1 | |{{option}}| {{{{}}\n  = help: raise {option}"
        item: Any = {
            "code": "x", "message": "{option} is 1", "place": None, "label": None, "found": None,
            "expected": None, "related": [], "option": "race", "text": template,
            "help": {"text": "raise {option}", "certain": True, "replacement": None},
        }
        report: Any = {"kind": "limit", "diagnostics": [item], "omitted": 0, "value": 1, "output": ""}
        error = _command._failure(report, None)  # pyright: ignore[reportPrivateUsage]
        self.assertEqual(
            str(error), "[x] race=True is 1\n1 | |{option}| {{}\n  = help: raise race=True"
        )
        self.assertEqual(error.diagnostics[0].message, "race=True is 1")


@unittest.skipUnless(has_executable(), "needs a built ergodis executable")
class ErrorTests(unittest.TestCase):
    def raised(self, call: Any, kind: type[ergodis.ErgodisError]) -> Any:
        with self.assertRaises(ergodis.ErgodisError) as caught:
            call()
        self.assertIs(type(caught.exception), kind, caught.exception)
        return caught.exception

    def test_wrong_types_have_the_approved_text_and_never_reach_the_command(self):
        with mock.patch.dict(os.environ, ERGODIS_BIN="/no/such/file"):
            for call, text in WRONG_TYPES:
                error = self.raised(call, ergodis.ErgodisTypeError)
                self.assertEqual(str(error), text)
                self.assertIsInstance(error, TypeError)

    def test_mistakes_have_the_approved_text_in_the_names_of_the_caller(self):
        for call, text in WRONG_INPUT:
            error = self.raised(call, ergodis.ErgodisInputError)
            self.assertEqual(str(error), text)
            self.assertIsInstance(error, ValueError)

    def test_limits_have_a_name_and_a_number(self):
        for call, text, value in LIMITS:
            error = self.raised(call, ergodis.ErgodisLimitError)
            self.assertEqual((str(error), error.value), (text, value))
            self.assertEqual(error.limit, error.code)
            self.assertNotIn("--", str(error))

    def test_a_place_is_a_path_of_names_or_a_line_and_a_column(self):
        error = self.raised(
            lambda: ergodis.assign({"gpu": 5}, {"build": {"fast": {"gpuu": 3}}}),
            ergodis.ErgodisInputError,
        )
        self.assertEqual((error.path, error.line), (("jobs", "build", "fast"), None))
        error = self.raised(
            lambda: ergodis.smt("(declare-const x Int)\n(assert (> y 1))"),
            ergodis.ErgodisInputError,
        )
        self.assertEqual((error.path, error.line, error.column), (None, 2, 12))
        self.assertEqual(
            error.diagnostics[0].place, diagnostics.Span("script", 2, 12, 2, 13)
        )
        error = self.raised(
            lambda: ergodis.smt("(declare-const x Int)(assert (= (* x x) 1))"),
            ergodis.ErgodisUnsupportedError,
        )
        self.assertEqual(error.code, "nonlinear")

    def test_an_option_out_of_range_is_a_place(self):
        for option in ("timeout", "threads", "max_work"):
            options: dict[str, Any] = {option: -1}
            error = self.raised(lambda: ergodis.assign([], [], **options), ergodis.ErgodisInputError)
            self.assertEqual(error.path, (option,))
        self.assertIsNone(self.raised(LIMITS[0][0], ergodis.ErgodisLimitError).path)

    def test_a_selection_stopped_in_its_check_gives_unchecked_answers(self):
        # Without a group there is nothing to build, so the check is all that
        # the time limit can stop.
        with self.assertRaises(ergodis.ErgodisLimitError) as caught:
            ergodis.select(7, [], timeout=0)
        error = caught.exception
        self.assertEqual((error.limit, error.value, error.at_most), ("timeout", 0, None))
        self.assertEqual(error.best, ergodis.Selection(7, 0, (0,), (), False))
        help = (
            "raise timeout, leave it out to run until the answer is checked, or pass check=False "
            "for the same answer without a checked proof"
        )
        self.assertEqual(str(error).split("  = help: ")[1], help)
        self.assertEqual(error.diagnostics[0].help.text, help)
        with self.assertRaises(ergodis.ErgodisLimitError) as caught:
            ergodis.select([7, 5], [], timeout=0.0)
        budgets = [(best.budget, best.certificate_checked) for best in caught.exception.best]
        self.assertEqual(budgets, [(7, False), (5, False)])
        with self.assertRaises(ergodis.ErgodisLimitError) as caught:
            ergodis.select(7, [[(1, 1)]], timeout=0)
        self.assertIsNone(caught.exception.best)
        self.assertTrue(ergodis.select(7, [[(1, 1)]], timeout=600).certificate_checked)

    def test_a_stopped_assignment_gives_its_best_plan(self):
        # Six units of capacity have room for three jobs of two, so counting
        # units does not show that two jobs are the most. A limit of 0 stops
        # at the first layer, whose two transitions are counted. The solver
        # tries the options of a job in ascending order of their loads, so
        # the first job takes the second capacity and the second the first.
        error = self.raised(LIMITS[0][0], ergodis.ErgodisLimitError)
        self.assertEqual(error.best, ergodis.Assignment((1, 0, None), (2, 2), 2))
        self.assertEqual(error.at_most, 3)
        named = self.raised(
            lambda: ergodis.assign(
                {"a": 3, "b": 3},
                {job: {"p": {"a": 2}, "q": {"b": 2}} for job in "xyz"},
                max_work=0,
            ),
            ergodis.ErgodisLimitError,
        )
        self.assertEqual(named.best.choices, {"x": "q", "y": "p", "z": None})
        other = self.raised(LIMITS[1][0], ergodis.ErgodisLimitError)
        self.assertEqual((other.best, other.at_most), (None, None))

    def test_a_stop_whose_plan_assigns_every_job_returns_it_as_the_answer(self):
        # Each job's one option fits beside the other's, so first fit
        # places both, which no plan passes. It compares two options and
        # checks the bound once.
        plan = ergodis.assign([1, 1], [[[1, 0]], [[0, 1]]], max_work=0)
        self.assertEqual(plan, ergodis.Assignment((0, 0), (1, 1), 3))
        self.assertTrue(plan.all_assigned)
        named = ergodis.assign(
            {"a": 1, "b": 1}, {"x": {"p": {"a": 1}}, "y": {"q": {"b": 1}}}, max_work=0
        )
        self.assertIsInstance(named, ergodis.NamedAssignment)
        self.assertEqual(named.choices, {"x": "p", "y": "q"})

    def test_a_race_that_large_integers_refuse_is_spelled_as_in_python(self):
        script = "(declare-const x Int)\n(assert (> x 99999999999999999999))\n(check-sat)"
        error = self.raised(lambda: ergodis.smt(script, race=True), ergodis.ErgodisUnsupportedError)
        self.assertEqual(
            error.diagnostics[0].message,
            "race=True does not support integers as large as this script's",
        )
        self.assertEqual((error.code, error.line), ("race-unsupported", 3))
        help = error.diagnostics[0].help
        self.assertEqual(help and help.text, "leave out race=True")

    def test_the_fraction_of_a_timeout_is_kept(self):
        request = _inputs.script("", timeout=0.5, threads=None)
        self.assertEqual(request.options, ("--timeout=0.5",))

    def test_an_option_cannot_be_named_none(self):
        text = "has an option named None, but in an answer None means that the"
        error = self.raised(
            lambda: ergodis.assign({"gpu": 3}, {"train": {None: {"gpu": 3}}}),
            ergodis.ErgodisTypeError,
        )
        self.assertEqual(
            str(error), f'[option-name] jobs["train"] {text} job gets no option'
        )
        self.assertEqual(error.path, ("jobs", "train"))
        error = self.raised(
            lambda: ergodis.select(3, {"tent": {None: (1, 1)}}), ergodis.ErgodisTypeError
        )
        self.assertEqual(
            str(error), f'[option-name] groups["tent"] {text} group gets no option'
        )

    def test_a_wrong_container_is_the_only_mistake(self):
        named, rows = {"gpu": 5}, {"build": {"fast": {"gpu": 3}}}
        containers: list[Any] = [None, 5, "ab", {1}, (n for n in "ab"), [1]]
        for wrong in containers:
            calls: list[tuple[str, Any]] = [
                ("jobs", lambda wrong=wrong: ergodis.assign(named, wrong)),
                ("capacities", lambda wrong=wrong: ergodis.assign(wrong, rows)),
                ("groups", lambda wrong=wrong: ergodis.select(5, wrong)),  # pyright: ignore
            ]
            for name, call in calls[: 2 if wrong == [1] else 3]:
                error = self.raised(call, ergodis.ErgodisTypeError)
                self.assertEqual((len(error.diagnostics), error.path), (1, (name,)), error)

    def test_weights_have_no_mistake_of_form_beside_capacities_of_neither_form(self):
        calls: list[Any] = [
            lambda: ergodis.assign(5, [[[1]]], positive_grading={"a": 1}),  # pyright: ignore
            lambda: ergodis.assign(None, {"j": {"o": {"a": 1}}}, positive_grading={"a": 1}),  # pyright: ignore
        ]
        for call in calls:
            error = self.raised(call, ergodis.ErgodisTypeError)
            self.assertEqual((len(error.diagnostics), error.path), (1, ("capacities",)), error)

    def test_a_misspelled_resource_counts_also_with_load_zero(self):
        call: Any = lambda: ergodis.assign({"gpu": 3}, {"a": {"b": {"gpuu": 0}}})
        self.assertEqual(self.raised(call, ergodis.ErgodisInputError).code, "unknown-resource")

    def test_no_guess_between_names_that_are_equally_near(self):
        call: Any = lambda: ergodis.assign({"gpa": 3, "gpb": 3}, {"a": {"b": {"gpc": 1}}})
        self.assertIsNone(self.raised(call, ergodis.ErgodisInputError).diagnostics[0].help)

    def test_names_are_compared_only_for_mistakes_that_are_listed(self):
        capacities = {f"resource {i}": 1 for i in range(50)}
        jobs = {i: {j: {f"resorce {i}": 1} for j in range(50)} for i in range(50)}
        call: Any = lambda: ergodis.assign(capacities, jobs)  # pyright: ignore
        with mock.patch.object(_inputs, "did_you_mean", wraps=_inputs.did_you_mean) as compare:
            error = self.raised(call, ergodis.ErgodisInputError)
        self.assertEqual(compare.call_count, 5)
        self.assertEqual(error.omitted, 2495)
        self.assertIn('did you mean "resource 0"?', str(error))

    def test_a_wrong_number_of_a_pair_has_its_position(self):
        pairs: list[Any] = [(1.5, 1), (1, 1.5)]
        for path, pair in enumerate(pairs):
            call: Any = lambda pair=pair: ergodis.select(5, [[pair]])
            error = self.raised(call, ergodis.ErgodisTypeError)
            self.assertEqual(error.path, ("groups", 0, 0, path))

    def test_related_places_and_replacements_are_kept(self):
        error = self.raised(
            lambda: ergodis.smt("(declare-const count Int)(assert (> cuont 1))"),
            ergodis.ErgodisInputError,
        )
        mistake = error.diagnostics[0]
        self.assertEqual(
            mistake.related,
            (diagnostics.Related(diagnostics.Span("script", 1, 16, 1, 21), "a similar name"),),
        )
        self.assertEqual(mistake.help, diagnostics.Help("did you mean `count`?", False, "count"))
        error = self.raised(
            lambda: ergodis.select(5, {"a": {"b": (1, 1)}, "c": {"d": (1, (2, 3))}}),
            ergodis.ErgodisInputError,
        )
        self.assertEqual(
            error.diagnostics[0].related,
            (diagnostics.Related(diagnostics.Path(("groups", "a", "b")), "the first option"),),
        )

    def test_half_a_character_has_its_line_and_column(self):
        error = self.raised(lambda: ergodis.smt("abc\nde\ud800"), ergodis.ErgodisInputError)
        self.assertEqual((error.line, error.column), (2, 3))

    def test_quoted_values_are_short(self):
        endless: list[Any] = []
        endless.append(endless)
        pairs: list[Any] = [(1,) * 100000, ("a" * 100000, 1, 1), (10**5000, 1, 1), endless]
        for pair in pairs:
            call: Any = lambda pair=pair: ergodis.select(5, [[pair]])
            self.assertLess(len(str(self.raised(call, ergodis.ErgodisTypeError))), 300)

    def test_help_shows_the_form_in_use(self):
        wrong: list[Any] = [{"tent": (3, 5)}, {"tent": {"take": 3}}]
        for groups in wrong:
            call: Any = lambda groups=groups: ergodis.select(5, groups)  # pyright: ignore
            error = self.raised(call, ergodis.ErgodisTypeError)
            self.assertIn('{"tent": {"take": (3, 5)}}', str(error))
        flat: Any = {"train": {"gpu": 3}}
        error = self.raised(lambda: ergodis.assign({"gpu": 5}, flat), ergodis.ErgodisTypeError)
        self.assertIn('{"build": {"fast": {"gpu": 3}}}', str(error))

    def test_run_takes_a_list_of_text(self):
        call: Any = lambda: ergodis.run("compose --parallel", {})
        self.assertEqual(
            str(self.raised(call, ergodis.ErgodisTypeError)),
            '[not-a-list] arguments must be a list of text, not the text "compose --parallel"\n'
            '  = help: write ["compose", "--parallel"]',
        )
        words: Any = ["assign", 3]
        call = lambda: ergodis.run(words, {})  # pyright: ignore
        self.assertEqual(self.raised(call, ergodis.ErgodisTypeError).path, ("arguments", 1))
        with self.assertRaises(ValueError):
            ergodis.run(["assign"], {"capacities": [float("nan")]})

    def test_omitted_counts_repeats_and_mistakes_beyond_the_first_five(self):
        same = "[load-count] jobs[0][0] has 3 loads, but there are 2 capacities\n"
        error = self.raised(
            lambda: ergodis.assign([5, 4], [[[1, 1, 1]] * 41]), ergodis.ErgodisInputError
        )
        self.assertTrue(str(error).startswith(same))
        self.assertTrue(str(error).endswith("\n  and 40 more options have the same mistake"))
        self.assertEqual((len(error.diagnostics), error.omitted), (1, 40))
        for wrong, kind in ((-1, ergodis.ErgodisInputError), (0.5, ergodis.ErgodisTypeError)):
            jobs: Any = [[[wrong * n]] for n in range(1, 34, 2)]
            error = self.raised(lambda jobs=jobs: ergodis.assign([1], jobs), kind)
            self.assertTrue(str(error).endswith("\n\nand 12 more mistakes"), error)
            self.assertEqual((len(error.diagnostics), error.omitted), (5, 12))
        loads: Any = [None, None]
        error = self.raised(lambda: ergodis.assign([1], [[loads]]), ergodis.ErgodisTypeError)
        self.assertTrue(str(error).endswith("\n  and 1 more load has the same mistake"))
        self.assertEqual(error.omitted, 1)
        sizes: Any = [None, None, None]
        error = self.raised(lambda: ergodis.assign(sizes, []), ergodis.ErgodisTypeError)
        self.assertTrue(str(error).endswith("\n  and 2 more capacities have the same mistake"))

    def test_types_are_reported_before_ranges(self):
        wrong: Any = [-1, None]
        error = self.raised(lambda: ergodis.assign(wrong, []), ergodis.ErgodisTypeError)
        self.assertEqual([d.code for d in error.diagnostics], ["not-an-integer"])

    def test_unknown_names_are_reported_before_ranges(self):
        # The page and the docstring of `diagnostics` state this order.
        jobs = {"a": {"o": {"g": -1, "h": 2}}, "b": {"o": {"g": -1}}}
        error = self.raised(lambda: ergodis.assign({"g": 5}, jobs), ergodis.ErgodisInputError)
        self.assertEqual([d.code for d in error.diagnostics], ["unknown-resource"])
        self.assertEqual(error.omitted, 0)
        del jobs["a"]["o"]["h"]
        error = self.raised(lambda: ergodis.assign({"g": 5}, jobs), ergodis.ErgodisInputError)
        self.assertEqual([d.code for d in error.diagnostics], ["number-range"])
        self.assertEqual((error.path, error.omitted), (("jobs", "a", "o", "g"), 1))

    def test_only_certain_meanings_are_accepted(self):
        pair: Any = "35"
        for call in (
            lambda: ergodis.select(5, [[pair]]),
            lambda: ergodis.select(5, [[(True, 1)]]),
            lambda: ergodis.select(5, [[(1.0, 1)]]),  # pyright: ignore
            lambda: ergodis.reachable("p(x) :- e(x, y).", {"e": ["ab"]}),  # pyright: ignore
            lambda: ergodis.reachable("p(x) :- e(x).", {"e": [(1.0,)]}),  # pyright: ignore
            lambda: ergodis.select(5, [], check=1),  # pyright: ignore
            lambda: ergodis.assign([1], [], threads=1.0),  # pyright: ignore
        ):
            self.raised(call, ergodis.ErgodisTypeError)
        numbers = iter([1, 2])
        call: Any = lambda: ergodis.assign(numbers, [])  # pyright: ignore
        self.raised(call, ergodis.ErgodisTypeError)
        self.assertEqual(list(numbers), [1, 2])

    def test_an_integer_too_long_to_print_is_out_of_range(self):
        error = self.raised(
            lambda: ergodis.assign([10**5000], []), ergodis.ErgodisInputError
        )
        self.assertEqual((error.code, error.path), ("number-range", ("capacities", 0)))

    def test_every_class_survives_pickle_and_copy(self):
        calls: list[Any] = [WRONG_TYPES[0][0], WRONG_INPUT[1][0], LIMITS[0][0]]
        calls.append(lambda: ergodis.smt("(declare-const x Real)"))
        calls.append(lambda: ergodis.run(["no-such-subcommand"], {}))
        calls.append(lambda: ergodis.smt("(check-sat)(assert y)"))
        for call in calls:
            with self.assertRaises(ergodis.ErgodisError) as caught:
                call()
            error: Any = caught.exception
            for copied in (pickle.loads(pickle.dumps(error)), copy.copy(error)):
                self.assertTrue(type(copied) is type(error))
                self.assertEqual(str(copied), str(error))
                self.assertEqual(vars(copied), vars(error))
            self.assertEqual(type(error).__module__, "ergodis")

    def test_a_refused_script_keeps_its_earlier_answers(self):
        error = self.raised(
            lambda: ergodis.smt("(declare-const x Int)(check-sat)(declare-const z Real)"),
            ergodis.ErgodisUnsupportedError,
        )
        self.assertEqual(error.output, "sat\n")

    def test_run_reports_like_the_functions_where_the_command_can(self):
        error = self.raised(
            lambda: ergodis.run(["assign"], {"capacities": [1]}), ergodis.ErgodisInputError
        )
        self.assertEqual(
            str(error),
            '[missing-field] the document has no "jobs"\n  = expected: "capacities" and "jobs"',
        )
        error = self.raised(
            lambda: ergodis.run(["schedule"], {"capacities": [1]}), ergodis.ErgodisError
        )
        self.assertEqual(error.code, "command-failed")
        self.assertIn("missing field `families`", str(error))

    def test_run_blames_no_option_that_the_caller_did_not_write(self):
        nameless = (
            "[command-failed] the arguments of run name no subcommand\n"
            '  = help: name one first, such as ["assign"]'
        )
        two_inputs = (
            "[command-failed] the arguments name an input, "
            "but run sends the document itself\n"
            "  = help: leave out the file name and --input"
        )
        no_document = (
            "[command-failed] bench-kernels reads no document, but run sends one\n"
            "  = help: run this subcommand from a shell, or with the subprocess module"
        )
        cases: list[tuple[list[str], str]] = [
            ([], nameless),
            (["smt", "x.smt2"], two_inputs),
            (["assign", "x.json"], two_inputs),
            (["assign", "-"], two_inputs),
            (["smt", "--input", "x.smt2"], two_inputs),
            (["compose", "--input=x.json"], two_inputs),
            (["bench-kernels", "scheduler-flat", "1"], no_document),
        ]
        for arguments, text in cases:
            with self.subTest(arguments):
                with self.assertRaises(ergodis.ErgodisError) as raised:
                    ergodis.run(arguments, {})
                self.assertEqual(str(raised.exception), text)
        # An option that the caller did write is named.
        error = self.raised(
            lambda: ergodis.run(["compose", "--threads=2", "--threads=3", "--parallel"], {}),
            ergodis.ErgodisError,
        )
        self.assertIn("'--threads <THREADS>' cannot be used multiple times", str(error))


@unittest.skipUnless(os.name == "posix", "SIGCHLD and SIGALRM are signals of POSIX")
@unittest.skipUnless(has_executable(), "needs a built ergodis executable")
class HostProgramTests(unittest.TestCase):
    """Calls from a program that uses signals, or has used up what the system gives."""

    def test_errors_are_the_same_when_the_exit_status_is_lost(self):
        expected = [*WRONG_INPUT, *[(call, text) for call, text, _ in LIMITS]]
        refused: Any = [
            (lambda: ergodis.smt("(check-sat)(assert fals)"), "unknown-symbol"),
            (lambda: ergodis.run(["assign"], {}), "missing-field"),
            (lambda: ergodis.run(["select"], {}), "missing-field"),
            (lambda: ergodis.run(["reachable"], {}), "missing-field"),
            (lambda: ergodis.run(["least-costs"], {}), "missing-field"),
            (lambda: ergodis.run(["compose"], {}), "command-failed"),
            (lambda: ergodis.run(["no-such-command"], {}), "command-failed"),
            (lambda: ergodis.run(["help", "no-such-command"]), "command-failed"),
            # It prints a document as well as its refusal.
            (lambda: ergodis.run(
                ["schedule", "--max-work", "0"],
                {"capacities": [3, 3], "families": [[[2, 0], [0, 2]]] * 3}), "command-failed"),
        ]
        for handler in (signal.SIG_IGN, _reap):
            with handled(signal.SIGCHLD, handler):
                for call, text in expected:
                    with self.subTest(text), self.assertRaises(ergodis.ErgodisError) as raised:
                        call()
                    self.assertEqual(str(raised.exception), text)
                for call, code in refused:
                    with self.subTest(code), self.assertRaises(ergodis.ErgodisError) as raised:
                        call()
                    self.assertEqual(raised.exception.code, code)

    def test_answers_are_the_same_when_the_exit_status_is_lost(self):
        rules, fact = "p(x) :- e(x).", ("a",)
        for handler in (signal.SIG_IGN, _reap):
            with handled(signal.SIGCHLD, handler):
                self.assertEqual(ergodis.assign([4], [[[5], [4]]]).choices, (1,))
                self.assertEqual(ergodis.select(5, [[(3, 5)]]).value, 5)
                self.assertEqual(ergodis.smt("(check-sat)").answers, ("sat",))
                self.assertEqual(ergodis.reachable(rules, {"e": [fact]}).relation("p"), {fact})
                costs = ergodis.least_costs(rules, {"e": {fact: 2}})
                self.assertEqual(costs.relation("p"), {fact: 2})
                self.assertIn("ergodis", ergodis.run(["--version"]))

    def test_an_exception_of_a_signal_handler_reaches_the_caller(self):
        sizes, jobs = [100] * 65, [[[i * j % 19 + 1 for j in range(65)]] * 2 for i in range(60)]
        # Pigeonhole: thirteen different numbers from 1 to 12.
        names = [f"x{i}" for i in range(13)]
        script = "".join(f"(declare-const {x} Int)(assert (<= 1 {x} 12))" for x in names)
        script += f"(assert (distinct {' '.join(names)}))(check-sat)"
        calls: list[Any] = [
            lambda: ergodis.assign(sizes, jobs),
            lambda: ergodis.run(["assign"], {"capacities": sizes, "jobs": jobs}),
            lambda: ergodis.smt(script),
        ]
        started: list[Any] = []
        original = _command._start  # pyright: ignore[reportPrivateUsage]

        def start(*arguments: Any) -> Any:
            started.append(original(*arguments))
            return started[0]

        for given in (TimeoutError("mine"), FileNotFoundError(errno.ENOENT, "mine", "a"),
                      ConnectionError("mine"), RuntimeError("mine")):

            def interrupt(*_: Any, given: Exception = given) -> None:
                raise given

            for call in calls:
                with (
                    self.subTest(given=given),
                    handled(signal.SIGALRM, interrupt),
                    mock.patch.object(_command, "_start", side_effect=start),
                ):
                    started.clear()
                    signal.setitimer(signal.ITIMER_REAL, 0.3)
                    try:
                        with self.assertRaises(type(given)) as raised:
                            call()
                    finally:
                        signal.setitimer(signal.ITIMER_REAL, 0)
                    self.assertIs(raised.exception, given)
                    self.assertEqual(started[0].returncode, -signal.SIGKILL)

    def test_a_system_without_descriptors_or_processes_says_so(self):
        import resource

        soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        used = max(map(int, os.listdir("/dev/fd")))
        before = len(os.listdir("/dev/fd"))
        for free in range(1, 8):
            resource.setrlimit(resource.RLIMIT_NOFILE, (used + free, hard))
            try:
                with self.assertRaises(OSError) as raised:
                    ergodis.select(8, [[(3, 5)]])
            finally:
                resource.setrlimit(resource.RLIMIT_NOFILE, (soft, hard))
            self.assertEqual(raised.exception.errno, errno.EMFILE)
            self.assertNotIsInstance(raised.exception, ergodis.ErgodisNotFoundError)
        self.assertEqual(len(os.listdir("/dev/fd")), before)
        busy = BlockingIOError(errno.EAGAIN, os.strerror(errno.EAGAIN))
        with (
            mock.patch.object(subprocess, "Popen", side_effect=busy),
            self.assertRaises(BlockingIOError) as raised,
        ):
            ergodis.select(8, [[(3, 5)]])
        self.assertIs(raised.exception, busy)


@unittest.skipUnless(os.name == "posix", "the stand-in commands are scripts")
class FaultyCommandTests(unittest.TestCase):
    def fault(self, script: str, call: Any = None) -> ergodis.ErgodisError:
        """The error when this Python script stands in for the command."""
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "ergodis"
            path.write_text(f"#!{sys.executable}\nimport os, sys\n{script}\n", encoding="utf-8")
            path.chmod(path.stat().st_mode | stat.S_IXUSR)
            with (
                mock.patch.dict(os.environ, ERGODIS_BIN=str(path)),
                self.assertRaises(ergodis.ErgodisError) as caught,
            ):
                (call or (lambda: ergodis.assign([1], [[[1]]])))()
        self.assertIs(type(caught.exception), ergodis.ErgodisError)
        return caught.exception

    def test_a_killed_process(self):
        error = self.fault("os.kill(os.getpid(), 9)")
        self.assertEqual(
            str(error),
            "[solver-stopped] the solver process was killed by signal 9 before it answered\n"
            "  = guess: did the system run out of memory?",
        )

    @unittest.skipUnless(sys.platform == "linux", "the limit on address space is Linux's")
    def test_memory_that_the_system_refuses_to_select_is_a_limit(self):
        with little_memory():
            groups = [[(1, 1), (950_000, 9)]] * 10
            with self.assertRaises(ergodis.ErgodisLimitError) as caught:
                ergodis.select(1_900_000, groups, check=False)
            self.assertEqual(ergodis.select(5, [[(3, 5)]]).cost, 3)
        # Two layers of 1,900,001 cells of 16 bytes, ten rows of a byte a cell,
        # twenty options of 24 bytes and ten groups of 8.
        needed = 1_900_001 * (2 * 16 + 10) + 20 * 24 + 10 * 8
        self.assertEqual(caught.exception.limit, "memory")
        self.assertIsNone(caught.exception.value)
        self.assertIn(
            f"[memory] the system refused the memory for the table, which needs {needed} bytes\n",
            str(caught.exception),
        )

    @unittest.skipUnless(sys.platform == "linux", "the limit on address space is Linux's")
    def test_too_little_memory_to_assign_leaves_the_best_plan(self):
        # The third layer of the search has up to a million states of 65 loads.
        draw = random.Random(1)
        jobs = [[[draw.randint(1, 20) for _ in range(65)] for _ in range(100)] for _ in range(10)]
        with little_memory(), self.assertRaises(ergodis.ErgodisLimitError) as caught:
            ergodis.assign([60] * 65, jobs)
        error = caught.exception
        self.assertEqual(error.limit, "memory")
        # Three quarters of what is left of the address space.
        self.assertLess(error.value, 80_000 * 1024 / 4 * 3)
        loads = [jobs[job][option] for job, option in enumerate(error.best.choices)
                 if option is not None]
        self.assertGreaterEqual(len(loads), 2)
        self.assertLessEqual(len(loads), error.at_most)
        self.assertEqual(error.best.total_loads, tuple(map(sum, zip(*loads))))
        self.assertLessEqual(max(error.best.total_loads), 60)

    def test_only_a_kill_is_blamed_on_memory(self):
        error = self.fault("os.kill(os.getpid(), 11)")
        self.assertIsNone(error.diagnostics[0].help)
        self.assertIn("killed by signal 11 ", str(error))

    def test_a_lost_status_without_a_whole_reply_is_a_stopped_solver(self):
        lost = "[solver-stopped] the solver process ended before it answered"
        # The handler and the package race for the status, and either may win.
        # When the caller ignores the signal, the system always drops it.
        known = (
            "[solver-stopped] the solver process was killed by signal 9 before it answered\n"
            "  = guess: did the system run out of memory?"
        )
        for reply in ("", '{"choices": [0], "total', '{"choices": [0]}'):
            script = f"sys.stdout.write({reply!r}); sys.stdout.flush(); os.kill(os.getpid(), 9)"
            for handler, texts in ((signal.SIG_IGN, (lost,)), (_reap, (lost, known))):
                with handled(signal.SIGCHLD, handler):
                    self.assertIn(str(self.fault(script)), texts)

    @unittest.skipUnless(has_executable(), "needs a built ergodis executable")
    def test_a_command_killed_between_its_document_and_its_report_is_a_stopped_solver(self):
        # The real command runs with a standard error that is full, so it waits
        # there after it has printed its document. It is killed then.
        script = f"""
import json, subprocess, time
unread, full = os.pipe()
os.set_blocking(full, False)
try:
    while True:
        os.write(full, bytes(4096))
except BlockingIOError:
    os.set_blocking(full, True)
watched = int(sys.argv[1].removeprefix("--parent-pipe="))
command = [{executable("ergodis", "ERGODIS_BIN")!r}, *sys.argv[1:]]
child = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=full, pass_fds=[watched])
document = b""
while True:
    part = os.read(child.stdout.fileno(), 1 << 16)
    document += part
    if not part:
        sys.exit("the command ended without a whole document")
    try:
        json.loads(document)
        break
    except ValueError:
        pass
time.sleep(0.3)
child.kill()
os.write(1, document + child.stdout.read())
os.kill(os.getpid(), 9)
"""
        jobs: Any = [[[2, 0], [0, 2]]] * 3
        calls: list[Any] = [
            lambda: ergodis.assign([3, 3], jobs, max_work=0),
            lambda: ergodis.smt("(check-sat)(assert fals)"),
            lambda: ergodis.run(
                ["schedule", "--max-work", "0"], {"capacities": [3, 3], "families": jobs}),
        ]
        with handled(signal.SIGCHLD, signal.SIG_IGN):
            for call in calls:
                self.assertEqual(
                    str(self.fault(script, call)),
                    "[solver-stopped] the solver process ended before it answered",
                )

    def test_an_abort_without_memory_quotes_the_line_that_says_so(self):
        # What Rust prints when an allocation fails.
        line = "memory allocation of 131072 bytes failed"
        note = "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace"
        script = f"print({line!r}, {note!r}, sep='\\n', file=sys.stderr); sys.stderr.flush()"
        shown = f"  = found: {line}\n  = guess: did the system run out of memory?"
        how = "[solver-stopped] the solver process"
        self.assertEqual(
            str(self.fault(script + "; os.abort()")),
            f"{how} was killed by signal 6 before it answered\n{shown}",
        )
        with handled(signal.SIGCHLD, signal.SIG_IGN):
            self.assertEqual(
                str(self.fault(script + "; os.abort()")), f"{how} ended before it answered\n{shown}"
            )

    def test_a_reply_that_is_not_json_or_has_another_form(self):
        good = '{"choices": [0], "total_loads": [1], "work": 1}'
        for reply in (
            "no JSON", "", "[]", "{}", "null",
            good.replace("[0]", "[1]"), good.replace("[0]", "[]"), good.replace("[0]", "[0.0]"),
            good.replace("[0]", "[-1]"), good.replace("[1]", "[true]"),
            good.replace("[1]", "[1.0]"), good.replace("[1]", "[1, 2]"),
        ):
            error = self.fault(f"print({reply!r})")
            self.assertEqual(error.code, "unexpected-reply", reply)
            self.assertIn("does ERGODIS_BIN name another version of ergodis?", str(error))
        for answers in ("[]", f"[{ANSWER}, {ANSWER}]"):
            reply = f'{{"answers": {answers}}}'
            error = self.fault(f"print({reply!r})", lambda: ergodis.select(1, []))
            self.assertEqual(error.code, "unexpected-reply", answers)
        for checks in ('[{"answer": "maybe"}]', '[{"answer": "unknown", "reason": "tired"}]'):
            reply = f'{{"output": "", "checks": {checks}}}'
            error = self.fault(f"print({reply!r})", lambda: ergodis.smt("(check-sat)"))
            self.assertEqual(error.code, "unexpected-reply", checks)

    def test_a_report_of_an_unknown_kind_or_without_a_mistake(self):
        for report in (
            '{"kind": "new", "diagnostics": [{}]}', '{"kind": "input", "diagnostics": []}',
            '{"kind": "input", "diagnostics": [{"code": "x"}], "omitted": 0}',
        ):
            error = self.fault(f"print({report!r}, file=sys.stderr); sys.exit(1)")
            self.assertEqual(error.code, "unexpected-reply", report)

    def test_a_command_of_another_version(self):
        text = "error: unrecognized subcommand 'assign'\n\nUsage: ergodis <COMMAND>"
        error = self.fault(f"print({text!r}, file=sys.stderr); sys.exit(2)")
        self.assertEqual(
            str(error),
            "[command-failed] unrecognized subcommand 'assign'\n"
            "  = guess: does ERGODIS_BIN name another version of ergodis?",
        )


class MissingExecutableTests(unittest.TestCase):
    def test_missing_executable_says_how_to_fix_it(self):
        with (
            mock.patch.dict(os.environ, clear=True),
            self.assertRaisesRegex(ergodis.ErgodisNotFoundError, "ERGODIS_BIN"),
        ):
            executable("no-such-program", "ERGODIS_BIN")

    def test_wrong_override_names_the_variable(self):
        with (
            mock.patch.dict(os.environ, ERGODIS_BIN="/no/such/file"),
            self.assertRaisesRegex(ergodis.ErgodisNotFoundError, "ERGODIS_BIN names /no/such/file"),
        ):
            ergodis.assign([], [])

    def test_a_file_that_cannot_run(self):
        with (
            mock.patch.dict(os.environ, ERGODIS_BIN=__file__),
            self.assertRaisesRegex(ergodis.ErgodisNotFoundError, "cannot be run: "),
        ):
            ergodis.assign([], [])


def _distribution_info(directory: Path, version: str) -> None:
    """Record in `directory` an installed distribution of ergodis at `version`."""
    info = directory / f"ergodis-{version}.dist-info"
    info.mkdir()
    text = f"Metadata-Version: 2.1\nName: ergodis\nVersion: {version}\n"
    (info / "METADATA").write_text(text, encoding="utf-8")


class VersionTests(unittest.TestCase):
    def test_an_installed_package_reads_its_version_from_its_metadata(self):
        package = Path(ergodis.__file__).resolve().parent
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            shutil.copytree(package, root / "ergodis", ignore=shutil.ignore_patterns("__pycache__"))
            _distribution_info(root, "9.8.7")
            code = "import ergodis; print(ergodis.__version__)"
            result = subprocess.run(
                [sys.executable, "-c", code],
                capture_output=True, check=True, text=True, cwd=root,
                env={**os.environ, "PYTHONPATH": str(root)},
            )
        self.assertEqual(result.stdout.strip(), "9.8.7")

    def test_a_checkout_ignores_the_version_of_another_installed_package(self):
        manifest = (Path(ergodis.__file__).resolve().parents[2] / "Cargo.toml").read_text(
            encoding="utf-8"
        )
        release = re.search(r'(?m)^version = "([^"]+)"$', manifest)
        assert release is not None
        with tempfile.TemporaryDirectory() as directory:
            _distribution_info(Path(directory), "9.8.7")
            sys.path.insert(0, directory)
            try:
                self.assertEqual(metadata.version("ergodis"), "9.8.7")
                self.assertEqual(package_version(), release[1])
            finally:
                sys.path.remove(directory)


if __name__ == "__main__":
    unittest.main()
