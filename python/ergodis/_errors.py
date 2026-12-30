"""The exceptions, and how their text spells the caller's names and values."""

from __future__ import annotations

from collections.abc import Callable, Collection, Hashable, Iterable, Mapping, Sequence
from collections.abc import Set as AbstractSet
from itertools import islice
from typing import Any

from .diagnostics import Diagnostic, Help, Path, Span

_MAX_SHOWN = 5  # Most mistakes one error lists.
_MAX_QUOTED = 60  # Most characters of a quoted value.
_MAX_DEPTH = 3  # Most levels of lists inside lists that a quoted value shows.
_MAX_COMPARED = 64  # Longer names are not compared with others.
_MAX_CANDIDATES = 4096  # With more names of a fitting length, none is offered.


class ErgodisError(RuntimeError):
    """The solver gave no answer. Raised itself only for a fault in the solver,
    and by `run` for a subcommand that prints its errors without a code.
    """

    __module__ = "ergodis"

    diagnostics: tuple[Diagnostic, ...]
    """What is wrong, most important first; never empty.

    Wrong types are reported first, then names that match nothing, then what
    the solver checks, such as ranges. Each step runs only once the steps
    before it find nothing.
    """
    omitted: int
    """How many further mistakes the same step found and did not list, repeats
    included. It does not count what a later step would find."""
    output: str
    """What an SMT-LIB script printed before it stopped, otherwise empty."""

    def __init__(
        self,
        message: str,
        diagnostics: tuple[Diagnostic, ...],
        omitted: int = 0,
        output: str = "",
    ) -> None:
        super().__init__(message)
        self.diagnostics = diagnostics
        self.omitted = omitted
        self.output = output

    def __reduce__(self) -> tuple[Any, ...]:
        return type(self), (str(self), self.diagnostics), self.__dict__

    @property
    def code(self) -> str:
        """The first diagnostic's code, such as "unknown-symbol"."""
        return self.diagnostics[0].code

    @property
    def path(self) -> tuple[Hashable, ...] | None:
        """Where in an argument, such as `("jobs", "build", "fast")`."""
        place = self.diagnostics[0].place
        return place.keys if isinstance(place, Path) else None

    @property
    def line(self) -> int | None:
        """The line in a script or rule text, from 1."""
        place = self.diagnostics[0].place
        return place.line if isinstance(place, Span) else None

    @property
    def column(self) -> int | None:
        """The column in characters, from 1."""
        place = self.diagnostics[0].place
        return place.column if isinstance(place, Span) else None


class ErgodisTypeError(ErgodisError, TypeError):
    """A value has the wrong type; nothing is converted silently.

    Where an integer belongs, True, 3.0, "3" and None are all refused.
    """

    __module__ = "ergodis"


class ErgodisInputError(ErgodisError, ValueError):
    """The input is malformed or contradicts itself."""

    __module__ = "ergodis"


class ErgodisUnsupportedError(ErgodisError):
    """The input is valid, but this solver does not handle it."""

    __module__ = "ergodis"


class ErgodisLimitError(ErgodisError):
    """The run reached a limit, yours or one built into the solver."""

    __module__ = "ergodis"

    value: float | None = None
    """The limit, or None when no single number states it."""
    best: Any = None
    """When `assign` stopped at `max_work` or `timeout`, or because it needed
    more memory than there is ("memory"), the best plan found so far, in the
    form `assign` returns; another plan may assign more jobs. When `select`
    stopped at `timeout` during the check, its answers in the form it returns,
    with `certificate_checked` false. None for every other limit."""
    at_most: int | None = None
    """With the `best` of `assign`, a number of jobs that is proved to be enough: no plan
    assigns more. It can be larger than the most that some plan assigns."""

    @property
    def limit(self) -> str:
        """The limit's name, the same as `code`, such as "timeout"."""
        return self.code


CLASSES: Mapping[str, type[ErgodisError]] = {
    "fault": ErgodisError,
    "input": ErgodisInputError,
    "limit": ErgodisLimitError,
    "type": ErgodisTypeError,
    "unsupported": ErgodisUnsupportedError,
}


def printable(text: str) -> str:
    """`text` with each character that has no visible form as its code."""
    return "".join(c if c.isprintable() else f"U+{ord(c):04X}" for c in text)


def shorten(text: str) -> str:
    return text if len(text) <= _MAX_QUOTED else text[:_MAX_QUOTED] + "..."


def quoted(text: str) -> str:
    escaped = text.replace("\\", "\\\\").replace('"', '\\"')
    return f'"{escaped}"'


def spelled(value: Any, depth: int = 0) -> str:
    """A value as Python writes it, with double quotes around text.

    A long value is cut, so a message stays short whatever the input holds.
    """
    if isinstance(value, str):
        return quoted(shorten(value))
    if is_list(value):
        if depth == _MAX_DEPTH:
            return "..."
        items = [spelled(item, depth + 1) for item in islice(value, _MAX_QUOTED)]
        if len(value) > _MAX_QUOTED:
            items.append("...")
        inside = ", ".join(items)
        if isinstance(value, tuple):
            return f"({inside},)" if len(items) == 1 else f"({inside})"
        return f"[{inside}]"
    if not is_small(value):
        return "a very long integer"
    # A NumPy number prints as the number, without the name of its type.
    return shorten(str(value) if type(value).__module__ == "numpy" else repr(value))


def described(value: object) -> str:
    """A value for the end of "must be ..., not"."""
    if isinstance(value, str):
        return f"the text {quoted(shorten(value))}"
    if isinstance(value, (bytes, bytearray)):
        return "bytes"
    if isinstance(value, Mapping):
        return "a dictionary"
    if isinstance(value, AbstractSet):
        return "a set"
    if hasattr(value, "__next__"):
        return "a generator" if hasattr(value, "gi_frame") else "an iterator"
    if is_list(value):
        return "a tuple" if isinstance(value, tuple) else "a list"
    if value is None or isinstance(value, (int, float)) or type(value).__module__ == "numpy":
        return spelled(value)
    return f"a value of type {type(value).__name__}"


def is_small(value: object) -> bool:
    """Whether Python writes this integer in decimal without a limit on its digits."""
    return not isinstance(value, int) or value.bit_length() < 2048


def is_list(value: Any) -> bool:
    """Whether a value has a length and positions, and is no text, bytes or names."""
    if isinstance(value, (str, bytes, bytearray, memoryview, Mapping, AbstractSet, type)):
        return False
    if not all(hasattr(value, name) for name in ("__len__", "__getitem__", "__iter__")):
        return False
    try:
        len(value)
    except TypeError:  # A NumPy array without dimensions.
        return False
    return True


def path_text(keys: Sequence[Hashable]) -> str:
    """A path as an expression, such as `jobs["build"][0]`."""
    if not keys:
        return "the document"
    return str(keys[0]) + "".join(f"[{spelled(key)}]" for key in keys[1:])


def alternatives(names: Collection[object]) -> str:
    """Names joined as `"gpu", "cpu" or "disk"`, a few of them when there are many."""
    many = len(names) > _MAX_SHOWN + 1
    shown = [shorten(spelled(name)) for name in islice(names, _MAX_SHOWN + (not many))]
    if many:
        shown.append(f"{len(names) - _MAX_SHOWN} others")
    return " or ".join(filter(None, (", ".join(shown[:-1]), *shown[-1:])))


def did_you_mean(name: object, candidates: Iterable[object]) -> Help | None:
    """The candidate `nearest` to `name`, as a question."""
    found = nearest(name, candidates)
    if found is None:
        return None
    return Help(f"did you mean {quoted(found)}?", certain=False, replacement=None)


def nearest(name: object, candidates: Iterable[object]) -> str | None:
    """The one candidate clearly nearest to `name`, if there is one.

    It is at most one edit for each three letters away, where swapping two
    neighbours is one edit, and no other candidate is as near. The work is
    bounded: a name too long, or too many candidates, gives no answer.
    """
    if not isinstance(name, str) or len(name) > _MAX_COMPARED:
        return None
    allowed = len(name) // 3
    fitting = [
        other
        for other in candidates
        if isinstance(other, str) and abs(len(other) - len(name)) <= allowed
    ]
    if len(fitting) > _MAX_CANDIDATES:
        return None
    near = sorted((_distance(name, other, allowed), other) for other in fitting)
    if not near or near[0][0] > allowed or (len(near) > 1 and near[1][0] == near[0][0]):
        return None
    return near[0][1]


def _distance(left: str, right: str, most: int) -> int:
    """The edits between two names, or any number above `most` when there are more."""
    before: list[int] = []
    last = list(range(len(right) + 1))
    for i, a in enumerate(left, 1):
        row = [i]
        for j, b in enumerate(right, 1):
            edits = min(last[j] + 1, row[-1] + 1, last[j - 1] + (a != b))
            if i > 1 and j > 1 and a == right[j - 2] and left[i - 2] == b:
                edits = min(edits, before[j - 2] + 1)
            row.append(edits)
        if min(*last, *row) > most:
            return most + 1
        before, last = last, row
    return last[-1]


def text_of(diagnostic: Diagnostic, repeats: str = "") -> str:
    """The text of a diagnostic that marks no line of a script or rule."""
    lines = [f"[{diagnostic.code}] {printable(diagnostic.message)}"]
    way = diagnostic.help
    for name, text in (
        ("found", diagnostic.found),
        ("expected", diagnostic.expected),
        ("help" if way and way.certain else "guess", way and way.text),
    ):
        if text is not None:
            lines.append(f"  = {name}: {printable(text)}")
    return "\n".join(lines) + repeats


_PLURALS = {"capacity": "capacities"}


def repeated(count: int, unit: str, units: str) -> str:
    if count == 0:
        return ""
    places = f"1 more {unit} has" if count == 1 else f"{count} more {units} have"
    return f"\n  and {places} the same mistake"


def failure(
    kind: str,
    diagnostics: Iterable[Diagnostic],
    texts: Iterable[str],
    *,
    omitted: int = 0,
    repeats: int = 0,
    output: str = "",
) -> ErgodisError:
    """The exception for mistakes, or for one limit or fault."""
    parts = list(texts)
    if omitted:
        parts.append(f"and {omitted} more mistake{'s' if omitted > 1 else ''}")
    return CLASSES[kind]("\n\n".join(parts), tuple(diagnostics), omitted + repeats, output)


def fault(diagnostic: Diagnostic, output: str = "") -> ErgodisError:
    return failure("fault", [diagnostic], [text_of(diagnostic)], output=output)


class Mistakes:
    """The mistakes of one kind that the package finds, in the order of the input."""

    def __init__(self, kind: str) -> None:
        self._kind = kind
        self._listed: list[tuple[Diagnostic, str, str]] = []
        self._repeats: list[int] = []
        self._omitted = 0

    def add(
        self,
        code: str,
        keys: tuple[Hashable, ...],
        statement: str,
        *,
        place: Span | None = None,
        found: str | None = None,
        expected: str | None = None,
        help: Help | str | None = None,
        unit: str = "place",
        advise: Callable[[], tuple[str | None, Help | None]] | None = None,
    ) -> None:
        """Add a mistake: `statement` says what is wrong with the value at `keys`.

        The same mistake in another place only counts as a repeat. `advise` works
        out what was expected and the help, only for a mistake that is listed.
        """
        for index, (first, other, its_unit) in enumerate(self._listed):
            if (first.code, other, its_unit) == (code, statement, unit):
                self._repeats[index] += 1
                return
        if len(self._listed) == _MAX_SHOWN:
            self._omitted += 1
            return
        if advise is not None:
            expected, help = advise()
        if isinstance(help, str):
            help = Help(help, certain=True, replacement=None)
        message = f"{path_text(keys)} {statement}"
        where = place or Path(keys)
        mistake = Diagnostic(code, message, where, None, found, expected, (), help)
        self._listed.append((mistake, statement, unit))
        self._repeats.append(0)

    def check(self) -> None:
        """Raise the error for the mistakes found, if there are any."""
        if not self._listed:
            return
        texts = [
            text_of(mistake, repeated(count, unit, _PLURALS.get(unit, f"{unit}s")))
            for (mistake, _, unit), count in zip(self._listed, self._repeats)
        ]
        mistakes = [mistake for mistake, _, _ in self._listed]
        repeats = sum(self._repeats)
        raise failure(self._kind, mistakes, texts, omitted=self._omitted, repeats=repeats)
