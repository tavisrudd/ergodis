"""Build every request, and find the caller's names for the places in a reply.

Types are checked here, over the whole input, before the command runs. Ranges,
lengths and counts are the solver's to check. The command counts jobs, options
and resources from 0, so a request holds positions and `Request.locate` turns
them back into the caller's names.
"""

from __future__ import annotations

import json
import operator
import re
from collections.abc import Collection, Hashable, Iterable, Mapping, Sequence
from collections.abc import Set as AbstractSet
from dataclasses import dataclass
from typing import Any, TypeGuard, cast

from ._errors import (
    Mistakes,
    alternatives,
    described,
    did_you_mean,
    is_list,
    is_small,
    nearest,
    shorten,
    spelled,
)
from .diagnostics import Help, Span

_Keys = tuple[Hashable, ...]

_LEAVE_OUT = "leave out a capacity the option does not use"
_ONE_BY_ONE = "for items to take or leave, put each in a list of its own: [[(3, 5)], [(4, 6)]]"
_ONE_OPTION = 'for an item to take or leave, give it one option: {"tent": {"take": (3, 5)}}'
_NAMED_JOBS = (
    'a job has options, and an option has loads, for example {"build": {"fast": {"gpu": 3}}}'
)


@dataclass(frozen=True)
class Request:
    """The text for the command, its options, and the arguments behind it."""

    text: str
    options: tuple[str, ...]
    arguments: Mapping[str, Any]

    def locate(self, path: Sequence[str | int]) -> tuple[_Keys, Any]:
        """The caller's names for a path in the document, and the value there."""
        value: Any = self.arguments[str(path[0])]
        keys: list[Hashable] = [path[0]]
        for depth, step in enumerate(path[1:], 1):
            if path[0] == "facts" and depth == 3 and step == "tuple":
                continue  # The path already names this fact by its tuple.
            if isinstance(step, str):
                key = step
                value = value[step]
            elif path[0] == "facts" and depth == 2 and not is_list(value):
                key = value = list(value)[step]  # A set, or the keys of a dictionary.
            elif has_names(value):
                # An option leaves resources out, and weights may come in another
                # order, so both take the positions of the capacities.
                load = (path[0] == "jobs" and depth == 3) or path[0] == "positive_grading"
                key = list(self.arguments["capacities"] if load else value)[step]
                value = value[key]
            else:
                key = step
                value = value[step]
            keys.append(key)
        return tuple(keys), value


def has_names(value: Any) -> TypeGuard[Mapping[Any, Any]]:
    """Whether a level of an argument is given by name."""
    return isinstance(value, Mapping)


class _Reader:
    """Reads arguments into a document and collects what is wrong with them."""

    def __init__(self) -> None:
        self.types = Mistakes("type")
        self.inputs = Mistakes("input")

    def finish(self, text: str, options: Sequence[str] = (), **arguments: Any) -> Request:
        return Request(text, tuple(options), arguments)

    def check(self) -> None:
        self.types.check()
        self.inputs.check()

    def integer(
        self,
        value: Any,
        keys: _Keys,
        unit: str = "place",
        *,
        needed: str = "an integer",
        code: str = "not-an-integer",
        none: str | None = None,
    ) -> int:
        """The exact value of an `int` or a NumPy integer; 0 after a mistake."""
        number = _index(value)
        if number is None:
            help = none if value is None else None
            if isinstance(value, float) and value.is_integer() and abs(value) < 2**53:
                whole = int(value)
                help = f"write {whole}, or convert it yourself with int() once you know it is whole"
            found = "a Boolean" if _is_boolean(value) and code == "not-an-integer" else None
            statement = f"must be {needed}, not {described(value)}"
            self.types.add(code, keys, statement, found=found, help=help, unit=unit)
            return 0
        if not is_small(number):
            statement = "is an integer of more than 600 digits, which is outside every range"
            code = "option-range" if code == "option-type" else "number-range"
            self.inputs.add(code, keys, statement, unit=unit)
            return 0
        return number

    def items(
        self, value: Any, keys: _Keys, needed: str, *, order: str = "pass a list", help: str = ""
    ) -> list[Any]:
        """The items of a list, read once; none after a mistake."""
        if is_list(value):
            return list(value)
        statement = f"must be {needed}, not {described(value)}"
        advice = help or None
        if isinstance(value, AbstractSet):
            statement, advice = "must be a list, but a set has no order", order
        elif hasattr(value, "__next__"):
            statement = f"must be {needed}, but {described(value)} can be read only once"
            advice = "wrap it in list(...)"
        elif isinstance(value, (bytes, bytearray)):
            advice = "if these bytes are numbers, pass list(value)"
        self.types.add("not-a-list", keys, statement, help=advice)
        return []

    def names(self, value: Any, keys: _Keys, needed: str, help: str) -> Mapping[Any, Any]:
        """A level of a named form; empty after a mistake."""
        if has_names(value):
            return value
        if is_list(value):
            statement = f"is {described(value)}, but {keys[0]} has names"
            self.types.add("mixed-forms", keys, statement, help=help)
        else:
            statement = f"must be {needed}, not {described(value)}"
            self.types.add("not-an-object", keys, statement, help=help)
        return {}

    def options(self, value: Any, keys: _Keys, kind: str, help: str) -> Mapping[Any, Any]:
        """The named options of a job or a group."""
        options = self.names(value, keys, "a dictionary of options", help)
        if None in options:
            statement = f"has an option named None, but in an answer None means that the {kind}"
            self.types.add("option-name", keys, f"{statement} gets no option", unit=kind)
        return options

    def option(self, name: str, value: Any) -> list[str]:
        """The command's spelling of an integer option, if it is given."""
        if value is None:
            return []
        number = self.integer(value, (name,), code="option-type")
        return [f"--{name.replace('_', '-')}={number}"]

    def timeout(self, value: Any) -> list[str]:
        if value is None:
            return []
        if isinstance(value, float) or _is_numpy(value, "float"):
            return [f"--timeout={float(value)!r}"]
        needed = "a number of seconds"
        seconds = self.integer(value, ("timeout",), code="option-type", needed=needed)
        return [f"--timeout={seconds}"]

    def switch(self, name: str, value: Any) -> bool:
        if isinstance(value, bool):
            return value
        statement = f"must be true or false, not {described(value)}"
        self.types.add("option-type", (name,), statement)
        return False


def _is_boolean(value: object) -> bool:
    return isinstance(value, bool) or _is_numpy(value, "bool")


def _is_numpy(value: object, name: str) -> bool:
    """Whether a value is of the NumPy type `name`, with its size or not."""
    return type(value).__module__ == "numpy" and type(value).__name__.startswith(name)


def _index(value: Any) -> int | None:
    """The value of an integer, or `None` for anything else, also a Boolean."""
    if type(value) is int:
        return value
    if _is_boolean(value):
        return None
    try:
        return operator.index(value)
    except TypeError:
        return None


def command(arguments: Any) -> list[str]:
    """The arguments of `run`, which are a list of text."""
    reader = _Reader()
    help = f"write {spelled(arguments.split())}" if isinstance(arguments, str) else ""
    words = reader.items(arguments, ("arguments",), "a list of text", help=help)
    for i, word in enumerate(words):
        if not isinstance(word, str):
            _not_text(reader, ("arguments", i), word)
    reader.check()
    return words


def integers(values: Any, name: str, *, pair: bool = False) -> tuple[int, ...]:
    """The exact integers of an iterable, of any size; with `pair`, two of them."""
    reader = _Reader()
    if isinstance(values, (str, bytes, bytearray, Mapping, AbstractSet)) or not (
        hasattr(values, "__iter__")
    ):
        reader.items(values, (name,), "a list of integers")  # Says what is wrong.
        reader.check()
    items: list[Any] = list(cast("Iterable[Any]", values))
    read = [_index(item) for item in items]
    for i, number in enumerate(read):
        if number is None:
            reader.integer(items[i], (name, i), "integer")
    if pair and len(items) != 2:
        statement = f"must be a pair of integers, not {len(items)} items"
        reader.types.add("pair-shape", (name,), statement)
    reader.check()
    return tuple(number for number in read if number is not None)


def integer(value: Any, name: str) -> int:
    """One exact integer, of any size."""
    number = _index(value)
    if number is None:
        reader = _Reader()
        reader.integer(value, (name,))
        reader.check()
    return number or 0


def text(value: Any, name: str) -> str:
    if not isinstance(value, str):
        reader = _Reader()
        _not_text(reader, (name,), value)
        reader.check()
    return value


def assignment(
    capacities: Any,
    jobs: Any,
    *,
    timeout: Any,
    max_work: Any,
    threads: Any,
    positive_grading: Any = None,
) -> Request:
    """The request of `assign`, with names when both arguments have them."""
    reader = _Reader()
    sizes: list[int] = []
    rows: list[list[list[int]]] = []
    if has_names(capacities) and is_list(jobs):
        help = 'name the jobs too, for example {"build": {"fast": {"gpu": 3}}}'
        statement = "is a list, but capacities has names"
        reader.types.add("mixed-forms", ("jobs",), statement, help=help)
    elif has_names(jobs) and is_list(capacities):
        help = 'name the capacities too, for example {"gpu": 5}'
        statement = "is a list, but jobs has names"
        reader.types.add("mixed-forms", ("capacities",), statement, help=help)
    elif has_names(capacities) or has_names(jobs):
        # One argument has names, so a wrong type of the other is its mistake alone.
        example = 'such as {"gpu": 5}'
        sizes, rows = _named_loads(
            reader,
            reader.names(capacities, ("capacities",), "a dictionary of integers", example),
            reader.names(jobs, ("jobs",), "a dictionary of jobs", _NAMED_JOBS),
        )
    else:
        order = "pass a list, so that each load belongs to a known capacity"
        needed = "a list of integers or named integers"
        listed = reader.items(capacities, ("capacities",), needed, order=order)
        sizes = [
            reader.integer(size, ("capacities", i), "capacity") for i, size in enumerate(listed)
        ]
        help = (
            "a job is a list of options, and an option a list of loads, "
            "such as [[3, 0], [0, 2]]"
        )
        for i, job in enumerate(reader.items(jobs, ("jobs",), "a list of jobs or named jobs")):
            options = reader.items(job, ("jobs", i), "a list of options", help=help)
            rows.append([
                [
                    reader.integer(load, ("jobs", i, j, k), "load")
                    for k, load in enumerate(
                        reader.items(option, ("jobs", i, j), "a list of loads", help=help)
                    )
                ]
                for j, option in enumerate(options)
            ])
    arguments = [
        *reader.timeout(timeout),
        *reader.option("max_work", max_work),
        *reader.option("threads", threads),
    ]
    fields: dict[str, Any] = {"capacities": sizes, "jobs": rows}
    if positive_grading is not None:
        named = has_names(capacities) or has_names(jobs)
        fields["positive_grading"] = _weights(reader, capacities, positive_grading, named)
    reader.check()
    return reader.finish(
        json.dumps(fields),
        arguments,
        capacities=capacities,
        jobs=jobs,
        positive_grading=positive_grading,
    )


def _weights(reader: _Reader, capacities: Any, given: Any, named: bool) -> list[int]:
    """The weights of `positive_grading`, one for each capacity in its order.

    `named` is the form of the call. Named capacities need a weight for each
    name. Lengths and ranges are the solver's to check. Capacities of neither
    form have their own mistake, so the weights are then only read.
    """
    keys = ("positive_grading",)
    if not named:
        if has_names(given):
            if is_list(capacities):
                help = "give a list with one weight for each capacity, in the same order"
                statement = "has names, but capacities is a list"
                reader.types.add("mixed-forms", keys, statement, help=help)
            return []
        listed = reader.items(given, keys, "a list of integers")
        return [reader.integer(weight, (*keys, k), "weight") for k, weight in enumerate(listed)]
    help = 'name the weights too, for example {"gpu": 1}'
    if is_list(given):
        if has_names(capacities):
            reader.types.add("mixed-forms", keys, "is a list, but capacities has names", help=help)
        return []
    weights = {
        resource: reader.integer(weight, (*keys, resource), "weight")
        for resource, weight in reader.names(given, keys, "a dictionary of integers", help).items()
    }
    if not has_names(capacities):
        return []
    unknown = [resource for resource in weights if resource not in capacities]
    for resource in unknown:
        reader.inputs.add(
            "unknown-resource",
            keys,
            f"has a weight for {spelled(resource)}, which is not a capacity",
            advise=lambda wrong=resource: _advice(wrong, capacities),
        )
    missing = [resource for resource in capacities if resource not in weights]
    if missing and not _all_guessed(missing, unknown, capacities):
        statement = f"has no weight for {alternatives(missing)}"
        reader.inputs.add("weight-count", keys, statement, expected="one weight for each capacity")
    return [weights.get(resource, 0) for resource in capacities]


def _all_guessed(missing: list[Any], unknown: list[Any], names: Collection[Any]) -> bool:
    """Whether each missing name is the nearest name to some unknown one, so that
    the guess of the unknown name already explains it."""
    left = set(missing)
    for wrong in unknown:
        left.discard(nearest(wrong, names))
        if not left:
            return True
    return False


def _named_loads(
    reader: _Reader, capacities: Mapping[Any, Any], jobs: Mapping[Any, Any]
) -> tuple[list[int], list[list[list[int]]]]:
    sizes = [
        reader.integer(size, ("capacities", resource), "capacity")
        for resource, size in capacities.items()
    ]
    position = {resource: k for k, resource in enumerate(capacities)}
    rows: list[list[list[int]]] = []
    for job, options in jobs.items():
        options = reader.options(options, ("jobs", job), "job", _NAMED_JOBS)
        row: list[list[int]] = []
        for option, loads in options.items():
            keys = ("jobs", job, option)
            dense = [0] * len(sizes)
            loads = reader.names(loads, keys, "a dictionary of loads", _NAMED_JOBS)
            for resource, load in loads.items():
                number = reader.integer(load, (*keys, resource), "load", none=_LEAVE_OUT)
                if resource in position:
                    dense[position[resource]] = number
                    continue
                reader.inputs.add(
                    "unknown-resource",
                    keys,
                    f"uses {spelled(resource)}, which is not a capacity",
                    unit="option",
                    advise=lambda wrong=resource: _advice(wrong, capacities),
                )
            row.append(dense)
        rows.append(row)
    return sizes, rows


def _advice(wrong: object, names: Collection[object]) -> tuple[str | None, Help | None]:
    return alternatives(names) or None, did_you_mean(wrong, names)


def selection(budget: Any, groups: Any, *, check: Any, timeout: Any = None) -> Request:
    """The request of `select`, for one budget or a list of them."""
    reader = _Reader()
    needed = "an integer or a list of integers"
    if is_list(budget):
        budgets: Any = [
            reader.integer(item, ("budget", i), "budget") for i, item in enumerate(budget)
        ]
    elif isinstance(budget, float) or _is_boolean(budget) or _index(budget) is not None:
        budgets = reader.integer(budget, ("budget",), needed=needed)
    else:
        budgets = reader.items(budget, ("budget",), needed)
    document: list[list[dict[str, Any]]] = []
    if has_names(groups):
        for group, options in groups.items():
            help = 'name the options too, for example {"small": (3, 5), "large": (4, 6)}'
            if is_list(options) and not all(map(is_list, options)):
                help = _ONE_OPTION
            options = reader.options(options, ("groups", group), "group", help)
            document.append([
                _pair(reader, pair, ("groups", group, option), _ONE_OPTION)
                for option, pair in options.items()
            ])
    else:
        listed = reader.items(groups, ("groups",), "a list of groups or named groups")
        for i, group in enumerate(listed):
            options = reader.items(group, ("groups", i), "a list of options", help=_ONE_BY_ONE)
            document.append([
                _pair(reader, pair, ("groups", i, j), _ONE_BY_ONE) for j, pair in enumerate(options)
            ])
    arguments = [] if reader.switch("check", check) else ["--no-check"]
    arguments += reader.timeout(timeout)
    reader.check()
    text = json.dumps({"budget": budgets, "groups": document})
    return reader.finish(text, arguments, budget=budget, groups=groups)


def _pair(reader: _Reader, pair: Any, keys: _Keys, alone: str) -> dict[str, Any]:
    items = list(pair) if is_list(pair) else []
    if len(items) != 2:
        what, found, help = described(pair), None, alone
        if is_list(pair):
            what = f"{len(items)} item{'' if len(items) == 1 else 's'}"
            found = shorten(spelled(pair))
            help = "for values that break ties, write (3, (5, 1))" if len(items) > 2 else None
        statement = f"must be a (cost, value) pair, not {what}"
        reader.types.add("pair-shape", keys, statement, found=found, help=help)
        return {}
    cost = reader.integer(items[0], (*keys, 0), "cost")
    value: Any = items[1]
    where = (*keys, 1)
    if is_list(value):
        numbers: Any = [
            reader.integer(item, (*where, i), "value") for i, item in enumerate(value)
        ]
    else:
        needed = "an integer or a list of integers"
        numbers = reader.integer(value, where, "value", needed=needed)
    return {"cost": cost, "value": numbers}


def script(script: Any, *, timeout: Any, threads: Any, race: Any = False) -> Request:
    """The request of `smt`."""
    reader = _Reader()
    if not isinstance(script, str):
        _not_text(reader, ("script",), script, source=True)
    arguments = [*reader.timeout(timeout), *reader.option("threads", threads)]
    if reader.switch("race", race):
        arguments.append("--race")
    reader.types.check()
    try:
        script.encode()
    except UnicodeEncodeError as error:
        # A line of a script ends at a line feed, a carriage return or both.
        lines = re.split(r"\r\n|\r|\n", script[: error.start])
        line, column = len(lines), len(lines[-1]) + 1
        place = Span("script", line, column, line, column + 1)
        statement = f"contains half of a surrogate pair at line {line}, column {column}"
        reader.inputs.add("not-text", ("script",), statement, place=place)
    reader.inputs.check()
    return reader.finish(script, arguments, script=script)


def _not_text(reader: _Reader, keys: _Keys, value: Any, *, source: bool = False) -> None:
    """Refuse a value that is not text; `source` when the text is a script or rules."""
    help = None
    if isinstance(value, (bytes, bytearray)):
        help = "call .decode() first"
    elif source and hasattr(value, "__fspath__"):
        # A path is never opened: the caller reads the file and passes its text.
        help = "call .read_text() first" if hasattr(value, "read_text") else "read the file first"
    statement = f"must be text, not {described(value)}"
    reader.types.add("not-a-string", keys, statement, help=help)


def program(rules: Any, facts: Any, *, costs: bool, support: Any, timeout: Any = None) -> Request:
    """The request of `least_costs` or, without `costs`, of `reachable`."""
    reader = _Reader()
    if not isinstance(rules, str):
        _not_text(reader, ("rules",), rules, source=True)
    document: dict[str, list[Any]] = {}
    labels = _Labels(reader)
    if not has_names(facts):
        expected = 'a dictionary of relations, such as {"road": ' + _example(costs) + "}"
        statement = f"must be a dictionary, not {described(facts)}"
        reader.types.add("not-an-object", ("facts",), statement, expected=expected)
        facts = {}
    for name, given in facts.items():
        if isinstance(name, str):
            document[name] = _facts(reader, labels, given, ("facts", name), costs)
        else:
            statement = f"names a relation {spelled(name)}, but a relation's name must be text"
            reader.types.add("not-a-string", ("facts",), statement)
    labels.check()
    arguments = reader.timeout(timeout)
    if reader.switch("support", support):
        arguments.append("--support")
    reader.check()
    text = json.dumps({"rules": rules, "facts": document})
    return reader.finish(text, arguments, rules=rules, facts=facts)


def _example(costs: bool) -> str:
    return '{("home", "mall"): 4}' if costs else '[("home", "mall")]'


def _facts(reader: _Reader, labels: _Labels, given: Any, keys: _Keys, costs: bool) -> list[Any]:
    """One relation's facts. Where none are given, a list and a dictionary mean the same."""
    if has_names(given):
        if given and not costs:
            statement = "gives costs, but reachable takes tuples alone"
            expected = 'a list of tuples, such as [("home",)]'
            reader.types.add("costs-form", keys, statement, expected=expected)
            return []
        return [
            {
                "tuple": labels.read(fact, (*keys, fact)),
                "cost": reader.integer(cost, (*keys, fact), "cost"),
            }
            for fact, cost in given.items()
        ]
    if is_list(given) or isinstance(given, AbstractSet):
        items: list[Any] = list(cast("Iterable[Any]", given))
        if items and costs:
            expected = 'a cost for each tuple, such as {("home",): 0}'
            reader.types.add("costs-form", keys, "lists tuples without costs", expected=expected)
            return []
        named = not is_list(given)
        return [
            labels.read(fact, (*keys, fact if named else i)) for i, fact in enumerate(items)
        ]
    needed = "a dictionary of tuples and costs" if costs else "a list of tuples"
    reader.items(given, keys, needed, help=f"give the tuples as in {_example(costs)}")
    return []


class _Labels:
    """Reads the labels of every fact, which are all text or all integers."""

    def __init__(self, reader: _Reader) -> None:
        self._reader = reader
        self._text: str | None = None
        self._number: int | None = None

    def read(self, fact: Any, keys: _Keys) -> list[str | int]:
        if not is_list(fact):
            statement = f"must be a tuple of labels, not {described(fact)}"
            expected = help = None
            if isinstance(fact, str) or _index(fact) is not None:
                help = f"write ({spelled(fact)},) with a comma for one label"
            else:
                expected = 'labels in brackets, such as ("home", "mall")'
            self._reader.types.add("not-a-tuple", keys, statement, expected=expected, help=help)
            return []
        return [self._label(label, (*keys, i)) for i, label in enumerate(fact)]

    def _label(self, label: Any, keys: _Keys) -> str | int:
        if isinstance(label, str):
            if self._text is None:
                self._text = label
            return label
        if _index(label) is None:
            statement = f"must be text or an integer, not {described(label)}"
            self._reader.types.add("not-a-label", keys, statement, unit="label")
            return 0
        number = self._reader.integer(label, keys, "label")
        if self._number is None:
            self._number = number
        return number

    def check(self) -> None:
        if self._text is not None and self._number is not None:
            found = f"{spelled(self._text)} and {self._number}"
            expected = "labels that are all text or all integers"
            statement = f"mixes text and integer labels: {found}"
            self._reader.types.add("mixed-labels", ("facts",), statement, expected=expected)
