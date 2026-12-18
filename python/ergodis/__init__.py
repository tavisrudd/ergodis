"""Exact solving from Python: assignments, selections, SMT-LIB scripts and rules."""

from ._binary import ErgodisNotFoundError, package_version
from ._errors import (
    ErgodisError,
    ErgodisInputError,
    ErgodisLimitError,
    ErgodisTypeError,
    ErgodisUnsupportedError,
)
from ._solve import (
    Assignment,
    LeastCosts,
    NamedAssignment,
    NamedSelection,
    Reachable,
    Sat,
    Selection,
    SmtCheck,
    SmtResult,
    Unknown,
    UnknownReason,
    Unsat,
    assign,
    least_costs,
    reachable,
    run,
    select,
    smt,
)

__version__ = package_version()

__all__ = (
    "Assignment",
    "ErgodisError",
    "ErgodisInputError",
    "ErgodisLimitError",
    "ErgodisNotFoundError",
    "ErgodisTypeError",
    "ErgodisUnsupportedError",
    "LeastCosts",
    "NamedAssignment",
    "NamedSelection",
    "Reachable",
    "Sat",
    "Selection",
    "SmtCheck",
    "SmtResult",
    "Unknown",
    "UnknownReason",
    "Unsat",
    "assign",
    "least_costs",
    "reachable",
    "run",
    "select",
    "smt",
)
