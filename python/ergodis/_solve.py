"""The solver functions and their results."""

from __future__ import annotations

import json
from collections.abc import Callable, Hashable, Iterable, Iterator, Mapping, Sequence
from collections.abc import Set as AbstractSet
from dataclasses import dataclass
from typing import (
    Any,
    Generic,
    Literal,
    Protocol,
    SupportsIndex,
    TypeVar,
    Union,
    get_args,
    overload,
)

from . import _inputs
from ._command import ask, expect, replies_in_text, send, whole
from ._errors import alternatives, did_you_mean, failure, is_list, spelled, text_of
from ._inputs import has_names
from .diagnostics import Diagnostic, Help

_Resource = TypeVar("_Resource", bound=Hashable)
_Job = TypeVar("_Job", bound=Hashable)
_Group = TypeVar("_Group", bound=Hashable)
_Option = TypeVar("_Option", bound=Hashable)
# Labels are all strings or all integers. With one generic signature, pyright
# infers Literal[0, 1, 2] as the label type or mypy infers int for strings, so
# both rule functions have an overload for each.
_Label = TypeVar("_Label", int, str)
_Item_co = TypeVar("_Item_co", covariant=True)
_Label_co = TypeVar("_Label_co", bound=Hashable, covariant=True)


class _List(Protocol[_Item_co]):
    """A list, tuple, range or NumPy array: items with a length and positions."""

    def __len__(self) -> int: ...
    def __iter__(self) -> Iterator[_Item_co]: ...
    def __getitem__(self, index: int, /) -> _Item_co: ...


_Choice = tuple[SupportsIndex, Union[SupportsIndex, _List[SupportsIndex]]]


class _Costs(Protocol[_Label_co]):
    """A mapping from tuples to costs. `Mapping` has an invariant key type, which
    would refuse a `dict[tuple[str, str], int]` variable."""

    def items(self) -> Iterable[tuple[tuple[_Label_co, ...], SupportsIndex]]: ...


# Not Iterable: a dictionary iterates its keys, so `{("a",): 1.5}` would pass as
# a list of tuples and hide the float.
_Tuples = Union[Sequence[tuple[_Label, ...]], AbstractSet[tuple[_Label, ...]]]


@dataclass(frozen=True)
class Assignment:
    """The largest possible set of jobs that fits the capacities."""

    __module__ = "ergodis"

    choices: tuple[int | None, ...]
    """Each job's chosen option by index, or None. Compare with None: 0 is an option."""
    total_loads: tuple[int, ...]
    """The load placed on each capacity."""
    work: int
    """The work done, in the unit of `max_work`: a count of search steps and
    comparisons. It repeats exactly for the same input and options, with any number
    of `threads`. It grows with time, but the time for one unit differs between
    problems."""

    @property
    def assigned(self) -> int:
        """The number of jobs assigned; no assignment has more."""
        return sum(choice is not None for choice in self.choices)

    @property
    def all_assigned(self) -> bool:
        """Whether every job is assigned."""
        return None not in self.choices


@dataclass(frozen=True)
class NamedAssignment(Generic[_Resource, _Job, _Option]):
    """An `Assignment` that uses the caller's names, in the caller's order."""

    __module__ = "ergodis"

    choices: dict[_Job, _Option | None]
    """Each job's chosen option, or None. Compare with None: a name can be empty."""
    total_loads: dict[_Resource, int]
    """The load placed on each capacity."""
    work: int
    """The work done, in the unit of `max_work`: a count of search steps and
    comparisons. It repeats exactly for the same input and options, with any number
    of `threads`. It grows with time, but the time for one unit differs between
    problems."""

    @property
    def assigned(self) -> int:
        """The number of jobs assigned; no assignment has more."""
        return sum(choice is not None for choice in self.choices.values())

    @property
    def all_assigned(self) -> bool:
        """Whether every job is assigned."""
        return self.assigned == len(self.choices)


@overload
def assign(
    capacities: Mapping[_Resource, SupportsIndex],
    jobs: Mapping[_Job, Mapping[_Option, Mapping[_Resource, SupportsIndex]]],
    *,
    timeout: float | None = None,
    max_work: int | None = None,
    threads: int | None = None,
    positive_grading: Mapping[_Resource, SupportsIndex] | None = None,
) -> NamedAssignment[_Resource, _Job, _Option]: ...


@overload
def assign(
    capacities: _List[SupportsIndex],
    jobs: _List[_List[_List[SupportsIndex]]],
    *,
    timeout: float | None = None,
    max_work: int | None = None,
    threads: int | None = None,
    positive_grading: _List[SupportsIndex] | None = None,
) -> Assignment: ...


def assign(
    capacities: Any,
    jobs: Any,
    *,
    timeout: float | None = None,
    max_work: int | None = None,
    threads: int | None = None,
    positive_grading: Any = None,
) -> Any:
    """Assign as many jobs as fit, each by at most one of its options.

    With lists, an option lists the load it puts on each capacity. With names,
    an option maps resources to loads, and one it leaves out has load 0.
    `timeout` counts seconds. Past it, past `max_work` units of the search's
    work, or when the search needs more memory than there is,
    `ErgodisLimitError` is raised, and its `best` is the best plan found so
    far. A plan found so far that assigns every job is returned
    as the answer instead.

    `positive_grading` gives each capacity a weight from 1 up, in the form of
    `capacities`, such that weight times load adds up to the same positive
    total for every option that can fit, and at least one option must fit. The
    search can then be faster, and the number of jobs assigned is unchanged.
    Weights that do not do this raise `ErgodisInputError` with the code
    "grading".
    """
    request = _inputs.assignment(
        capacities, jobs, timeout=timeout, max_work=max_work, threads=threads,
        positive_grading=positive_grading,
    )

    def read(reply: Any) -> Any:
        choices, loads = reply["choices"], tuple(map(whole, reply["total_loads"]))
        work = whole(reply["work"])
        expect(len(loads) == len(capacities), "another number of loads than capacities")
        if has_names(jobs):
            named = _named(choices, jobs)
            return NamedAssignment(named, dict(zip(capacities, loads)), work)
        _check_choices(choices, list(jobs))
        return Assignment(tuple(choices), loads, work)

    return ask("assign", request, read)


def _check_choices(choices: list[Any], groups: Sequence[Any]) -> None:
    expect(len(choices) == len(groups), "another number of choices than asked for")
    valid = all(c is None or 0 <= whole(c) < len(group) for c, group in zip(choices, groups))
    expect(valid, "a choice that is not an option")


def _named(choices: list[Any], groups: Mapping[Any, Mapping[Any, Any]]) -> dict[Any, Any]:
    _check_choices(choices, list(groups.values()))
    return {
        name: None if choice is None else list(options)[choice]
        for (name, options), choice in zip(groups.items(), choices)
    }


@dataclass(frozen=True)
class Selection:
    """The best selection within one budget."""

    __module__ = "ergodis"

    budget: int
    cost: int
    """The smallest cost that reaches the value."""
    values: tuple[int, ...]
    """Every total, most important first."""
    choices: tuple[int | None, ...]
    """Each group's chosen option by index, or None. Compare with None: 0 is an option."""
    certificate_checked: bool
    """Whether a separate checker confirmed a proof that this is optimal."""

    @property
    def value(self) -> int:
        """The greatest total value; the first when options have several."""
        return self.values[0]


@dataclass(frozen=True)
class NamedSelection(Generic[_Group, _Option]):
    """A `Selection` that uses the caller's names, in the caller's order."""

    __module__ = "ergodis"

    budget: int
    cost: int
    """The smallest cost that reaches the value."""
    values: tuple[int, ...]
    """Every total, most important first."""
    choices: dict[_Group, _Option | None]
    """Each group's chosen option, or None. Compare with None: a name can be empty."""
    certificate_checked: bool
    """Whether a separate checker confirmed a proof that this is optimal."""

    @property
    def value(self) -> int:
        """The greatest total value; the first when options have several."""
        return self.values[0]


@overload
def select(
    budget: SupportsIndex,
    groups: Mapping[_Group, Mapping[_Option, _Choice]],
    *,
    check: bool = True,
    timeout: float | None = None,
) -> NamedSelection[_Group, _Option]: ...


@overload
def select(
    budget: _List[SupportsIndex],
    groups: Mapping[_Group, Mapping[_Option, _Choice]],
    *,
    check: bool = True,
    timeout: float | None = None,
) -> tuple[NamedSelection[_Group, _Option], ...]: ...


@overload
def select(
    budget: SupportsIndex,
    groups: _List[_List[_Choice]],
    *,
    check: bool = True,
    timeout: float | None = None,
) -> Selection: ...


@overload
def select(
    budget: _List[SupportsIndex],
    groups: _List[_List[_Choice]],
    *,
    check: bool = True,
    timeout: float | None = None,
) -> tuple[Selection, ...]: ...


def select(
    budget: Any, groups: Any, *, check: bool = True, timeout: float | None = None
) -> Any:
    """Choose at most one `(cost, value)` option per group for the greatest value.

    A value is one integer, or up to four with the most important first. Equal
    values prefer the smaller cost. Several budgets are alternatives: each gets
    its own answer, in order, from one preparation. `check=False` skips the
    proofs, which take most of the time on large problems.

    `timeout` counts seconds. Past it, `ErgodisLimitError` is raised. When only
    the check was left to do, its `best` has the answers in the form that
    `select` returns, with `certificate_checked` false.
    """
    request = _inputs.selection(budget, groups, check=check, timeout=timeout)

    several = is_list(budget)

    def read(reply: Any) -> Any:
        answers = tuple(_selection(answer, groups) for answer in reply["answers"])
        expect(len(answers) == (len(budget) if several else 1), "another number of answers")
        return answers if several else answers[0]

    return ask("select", request, read)


def _selection(answer: Any, groups: Any) -> Any:
    choices = answer["choices"]
    budget, cost = whole(answer["budget"]), whole(answer["cost"])
    values = tuple(map(whole, answer["values"]))
    checked = answer["certificate_checked"]
    if has_names(groups):
        return NamedSelection(budget, cost, values, _named(choices, groups), checked)
    _check_choices(choices, list(groups))
    return Selection(budget, cost, values, tuple(choices), checked)


@dataclass(frozen=True)
class Sat:
    """The assertions can all hold."""

    __module__ = "ergodis"

    model: dict[str, int | bool]
    """A value for each constant that makes them hold, ordered by name.

    Functions have no entry. Constants of a declared sort have numbers that
    are equal exactly when the constants are.
    """
    answer: Literal["sat"] = "sat"


@dataclass(frozen=True)
class Unsat:
    """The assertions contradict each other."""

    __module__ = "ergodis"

    answer: Literal["unsat"] = "unsat"


UnknownReason = Literal["timeout", "memory", "integer-range", "capacity", "not-recorded"]
"""Why a check stopped undecided.

"timeout": the time given with `timeout=` ran out. Give more time, or none.
"memory": the clauses and proofs the search learned would have passed three
quarters of the memory available when the run started, or 1 GiB where the
system does not report available memory, as on macOS. Free memory, or narrow
the problem with bounds or with smaller checks between `push` and `pop`.
"integer-range": the search needed to split an integer beyond the 64-bit
range, from -2^63 to 2^63 - 1. Assert bounds within that range on the
integer constants, if the problem allows them.
"capacity": a fixed capacity of the search stopped it: the number of
branches or simplex pivots, the room for learned clauses or in the simplex
tableau, the size of an exact fraction, or the number of splits of a value
whose parts go beyond 64 bits. Please report the script.
"not-recorded": a check ran two searches and they stopped for different
reasons. If one ran out of time, more time can help. Otherwise, please
report the script.
"""


@dataclass(frozen=True)
class Unknown:
    """The solver stopped without deciding. This is not `unsat`."""

    __module__ = "ergodis"

    reason: UnknownReason
    answer: Literal["unknown"] = "unknown"


SmtCheck = Union[Sat, Unsat, Unknown]


@dataclass(frozen=True)
class SmtResult:
    """What an SMT-LIB script printed and answered."""

    __module__ = "ergodis"

    output: str
    """The text the script printed."""
    checks: tuple[SmtCheck, ...]
    """Each `check-sat` in order."""

    @property
    def answers(self) -> tuple[Literal["sat", "unsat", "unknown"], ...]:
        """The answer of each check."""
        return tuple(check.answer for check in self.checks)


def smt(
    script: str, *, timeout: float | None = None, threads: int | None = None, race: bool = False
) -> SmtResult:
    """Run an SMT-LIB 2 script over integers, Booleans and uninterpreted functions.

    A separate checker confirms each `sat` and `unsat` before it is returned.
    `timeout` counts seconds for the whole script: once it passes, each
    remaining check answers `unknown`. If it passes before the first command
    runs, the call raises `ErgodisLimitError`. If a later command is refused,
    the error's `output` holds the answers already printed.

    `race=True` decides each check with two searches on two threads, which
    check function applications at different times, and takes the first
    answer. It may answer sooner, but is not certain to; each search has half
    the memory. It needs `threads` left out or 2 or more.
    """
    request = _inputs.script(script, timeout=timeout, threads=threads, race=race)

    def read(reply: Any) -> SmtResult:
        return SmtResult(reply["output"], tuple(map(_check, reply["checks"])))

    return ask("smt", request, read, "--format=json")


def _check(check: Any) -> SmtCheck:
    answer = check["answer"]
    if answer == "sat":
        model = check["model"]
        return Sat({name: v if v is True or v is False else whole(v) for name, v in model.items()})
    if answer == "unsat":
        return Unsat()
    expect(answer == "unknown", "an unknown answer")
    expect(check["reason"] in get_args(UnknownReason), "an unknown reason")
    return Unknown(check["reason"])


class _Derived:
    """The answer to rules: the relations, and the documents that prove them."""

    program: Mapping[str, Any]
    """The rule document the solver answered."""
    certificate: Mapping[str, Any]
    """The certificate document."""

    def __init__(self, reply: Any, tuples: Callable[[list[Any]], Any]) -> None:
        self.program = reply["program"]
        self.certificate = reply["certificate"]
        self.labels = tuple(reply["labels"])
        self._relations = {name: tuples(facts) for name, facts in reply["relations"].items()}

    def __repr__(self) -> str:
        sizes = (f"{name}: {len(facts)}" for name, facts in self._relations.items())
        return f"<{type(self).__name__} with the number of facts {', '.join(sizes)}>"

    def _relation(self, name: Any) -> Any:
        if not isinstance(name, str) or name not in self._relations:
            mistake = Diagnostic(
                "unknown-relation",
                f"the result has no relation {spelled(name)}",
                expected=alternatives(self._relations),
                help=did_you_mean(name, self._relations),
            )
            raise failure("input", [mistake], [text_of(mistake)])
        return self._relations[name].copy()


class Reachable(_Derived, Generic[_Label]):
    """Every fact the rules derive, with a checked certificate."""

    __module__ = "ergodis"

    labels: tuple[_Label, ...]
    """What each label number in `program` and `certificate` stands for."""

    def relation(self, name: str) -> set[tuple[_Label, ...]]:
        """One relation's tuples."""
        return self._relation(name)


class LeastCosts(_Derived, Generic[_Label]):
    """The least cost of every fact the rules derive, with a checked certificate."""

    __module__ = "ergodis"

    labels: tuple[_Label, ...]
    """What each label number in `program` and `certificate` stands for."""

    def relation(self, name: str) -> dict[tuple[_Label, ...], int]:
        """One relation's tuples, ordered by label, with their least costs.

        Other tuples cannot be derived.
        """
        return self._relation(name)


@overload
def reachable(
    rules: str, facts: Mapping[str, _Tuples[str]], *, support: bool = False,
    timeout: float | None = None,
) -> Reachable[str]: ...


@overload
def reachable(
    rules: str, facts: Mapping[str, _Tuples[int]], *, support: bool = False,
    timeout: float | None = None,
) -> Reachable[int]: ...


def reachable(
    rules: str, facts: Any, *, support: bool = False, timeout: float | None = None
) -> Any:
    """Derive every fact that follows from `rules`, such as `p(y) :- p(x), e(x, y).`

    A program can have at most 1024 labels, and fewer if its rules have three
    variables. Integer labels need not be consecutive. `support` asks for a
    certificate that names a rule for each derived fact. `timeout` counts
    seconds; once they have passed, `ErgodisLimitError` is raised.
    """
    request = _inputs.program(rules, facts, costs=False, support=support, timeout=timeout)
    return ask("reachable", request, lambda reply: Reachable[Any](reply, _tuples))


def _tuples(facts: list[list[Any]]) -> set[tuple[Any, ...]]:
    return {tuple(fact) for fact in facts}


@overload
def least_costs(
    rules: str, facts: Mapping[str, _Costs[str]], *, support: bool = False,
    timeout: float | None = None,
) -> LeastCosts[str]: ...


@overload
def least_costs(
    rules: str, facts: Mapping[str, _Costs[int]], *, support: bool = False,
    timeout: float | None = None,
) -> LeastCosts[int]: ...


def least_costs(
    rules: str, facts: Any, *, support: bool = False, timeout: float | None = None
) -> Any:
    """Derive the least cost of every fact; a rule adds the costs of its conditions.

    A program can have at most 1024 labels, and fewer if its rules have three
    variables. Integer labels need not be consecutive. `support` asks for a
    certificate that names a rule for each derived fact. `timeout` counts
    seconds; once they have passed, `ErgodisLimitError` is raised.
    """
    request = _inputs.program(rules, facts, costs=True, support=support, timeout=timeout)
    return ask("least-costs", request, lambda reply: LeastCosts[Any](reply, _costs))


def _costs(facts: list[Any]) -> dict[Any, int]:
    return {tuple(fact["tuple"]): whole(fact["cost"]) for fact in facts}


# The subcommands that can print an error as data, when they read a document.
_REPORTING = ("assign", "select", "reachable", "least-costs")


class _NoDocument:
    """The default of `run`'s document, which no caller can pass."""

    def __repr__(self) -> str:
        return "<no document>"


_NO_DOCUMENT: Any = _NoDocument()


def run(arguments: Sequence[str], document: object = _NO_DOCUMENT) -> Any:
    """Send a JSON document to an `ergodis` subcommand and return its JSON answer.

    `arguments` is the subcommand and its flags, for example
    `["compose", "--parallel"]`. The subcommands that read a document this way
    are `assign`, `compose`, `demo-app`, `hall`, `least-costs`, `reachable`,
    `rules-cert`, `schedule`, `select`, `transfer`, `transfer-subspace` and
    `transfer-tower`. The four with a function of their own raise the same
    errors as it; for the others the code is always "command-failed". A document
    that `json.dumps` cannot write raises that function's own error.

    With `--version` or `--help` among the arguments, or `help` as the
    subcommand, the answer is the text the command prints and no document is
    needed: `run(["--version"])` returns the version line. Any other call
    without a document raises `ErgodisTypeError` with the code "no-document".
    """
    arguments = _inputs.command(arguments)
    if replies_in_text(arguments):
        return send(arguments, "")
    if document is _NO_DOCUMENT:
        message = "run needs a document unless the arguments ask for help, --version or --help"
        help = Help("pass the document that the subcommand reads", certain=True, replacement=None)
        mistake = Diagnostic("no-document", message, help=help)
        raise failure("type", [mistake], [text_of(mistake)])
    if arguments[:1] and arguments[0] in _REPORTING:
        arguments.append("--error-format=json")
    return send(arguments, json.dumps(document, allow_nan=False))
