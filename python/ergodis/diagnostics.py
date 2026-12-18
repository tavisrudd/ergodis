"""The parts of an error: what is wrong, where, and a way forward."""

from __future__ import annotations

from collections.abc import Hashable
from dataclasses import dataclass
from typing import Literal, Union


@dataclass(frozen=True)
class Path:
    """A place in an argument."""

    keys: tuple[Hashable, ...]
    """The argument's name, then the names or positions inside it."""


@dataclass(frozen=True)
class Span:
    """A place in text. Lines and columns count from 1, columns in characters."""

    source: Literal["script", "rules"]
    line: int
    column: int
    end_line: int
    end_column: int
    """One past the last marked character."""


@dataclass(frozen=True)
class Related:
    """A second place that explains the first, such as an earlier declaration."""

    place: Union[Path, Span]
    message: str


@dataclass(frozen=True)
class Help:
    """A way forward."""

    text: str
    certain: bool
    """Whether this fixes the mistake. False marks a guess, worded as a question."""
    replacement: str | None
    """Text to put in the marked span, when that is the whole fix."""


@dataclass(frozen=True)
class Diagnostic:
    """One mistake or limit."""

    code: str
    """A stable name, listed with an explanation in the documentation."""
    message: str
    """One line that names the place in the caller's terms."""
    place: Path | Span | None = None
    """None when the whole problem is at fault, such as a timeout."""
    label: str | None = None
    """What to write beside the marked text."""
    found: str | None = None
    expected: str | None = None
    related: tuple[Related, ...] = ()
    help: Help | None = None
