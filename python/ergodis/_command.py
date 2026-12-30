"""Run the `ergodis` command, and read its replies and error reports strictly."""

from __future__ import annotations

import errno
import json
import os
import re
import signal
import subprocess
from collections.abc import Callable, Sequence
from typing import Any, TypeVar, cast

from ._binary import ErgodisNotFoundError, executable
from ._errors import (
    CLASSES,
    ErgodisError,
    ErgodisLimitError,
    failure,
    fault,
    path_text,
    repeated,
    shorten,
    spelled,
    text_of,
)
from ._inputs import Request
from .diagnostics import Diagnostic, Help, Path, Related, Span

_T = TypeVar("_T")

_VARIABLE = "ERGODIS_BIN"

# Options of the command that Python does not write as their name alone.
_SPELLINGS = {"check": "check=False", "race": "race=True"}
# Flags that a text about an option names as the command line writes them, and
# their options. Such a text marks nothing, so no line of a script holds these words.
_FLAGS = {"--race": "race", "--no-check": "check"}


# How the command's text of a refusal starts on a line of standard error.
_REFUSAL = re.compile(r"^(?:Error|error)(?:\[[\w-]+\])?: ", re.M)
# The line of standard error with which the command aborts without memory.
_NO_MEMORY = re.compile(r"^memory allocation of \d+ bytes failed.*$", re.M)
# The reasons of the system for which an executable can never be run. The
# others, such as too many open files, can pass and are not about the file.
_CANNOT_RUN = frozenset((
    errno.ENOENT, errno.ENOTDIR, errno.EACCES, errno.EPERM, errno.ELOOP, errno.ENOEXEC,
    getattr(errno, "EBADARCH", errno.ENOEXEC),
))


class _UnexpectedReply(Exception):
    """The reply would be read as a wrong answer, or not at all."""


def expect(valid: object, what: str) -> None:
    """Refuse a reply that would otherwise pass in silence as a wrong answer."""
    if not valid:
        raise _UnexpectedReply(what)


def whole(value: Any) -> int:
    """An integer of a reply, which must not have become a float or a Boolean."""
    expect(type(value) is int, "a number that is not an integer")
    return value


def ask(subcommand: str, request: Request, read: Callable[[Any], _T], *flags: str) -> _T:
    """Send a request and return what `read` makes of the JSON reply."""
    arguments = [subcommand, *flags, *request.options, "--error-format=json"]
    return _run(arguments, request.text, read, request)


def send(arguments: Sequence[str], text: str) -> Any:
    """Send a caller's own document and return the JSON reply.

    When `replies_in_text(arguments)` the command reads no document and
    prints text instead, which comes back without its surrounding white space.
    """
    if replies_in_text(arguments):
        return _run(arguments, "", lambda reply: reply, None, decode=str.strip, reads=False)
    return _run(arguments, text, lambda reply: reply, None)


# The options with which the command answers in text rather than JSON.
_TEXT_REPLIES = frozenset(("--version", "-V", "--help", "-h"))


def replies_in_text(arguments: Sequence[str]) -> bool:
    """Whether the command prints text for these arguments: with `--version`,
    `--help` or their short forms, or with the subcommand `help`."""
    return bool(_TEXT_REPLIES.intersection(arguments)) or arguments[:1] == ["help"]


def _run(
    arguments: Sequence[str],
    text: str,
    read: Callable[[Any], _T],
    request: Request | None,
    *,
    decode: Callable[[str], Any] = json.loads,
    reads: bool = True,
) -> _T:
    program = executable("ergodis", _VARIABLE)
    command = [*arguments, "--input", "-"] if reads else list(arguments)
    result = _child(program, command, text.encode())
    errors = result.stderr.decode(errors="replace").strip()
    if result.returncode < 0:
        raise _stopped(-result.returncode, errors)
    report = _report(errors)
    # A status of 0 is no proof of success: Python gives it also when the
    # caller ignores SIGCHLD or reaps every child, and the status is lost. So
    # a refusal is known by what the command wrote, and a whole reply by the
    # line end after it.
    failed = result.returncode != 0 or report is not None or _REFUSAL.search(errors)
    if not failed and not result.stdout.endswith(b"\n"):
        raise _stopped(None, errors)
    try:
        output = result.stdout.decode()
        if not failed:
            return read(decode(output))
        error = _failure(report, request) if report else None
        # A limit of `assign` can come with the best plan found so far, and one
        # of `select` with answers that are not checked.
        stopped = isinstance(error, ErgodisLimitError) and output.strip()
        if stopped and arguments[0] in ("assign", "select"):
            found = json.loads(output)
            error.best = read(found)
            if arguments[0] == "assign":
                error.at_most = found["at_most"]
    except (_UnexpectedReply, AttributeError, LookupError, TypeError, ValueError) as reason:
        found = str(reason) if isinstance(reason, _UnexpectedReply) else "output of another form"
        message = "the ergodis command gave a reply that this package cannot read"
        raise fault(Diagnostic("unexpected-reply", message, found=found, help=_version())) from None
    raise error or _refused(errors, result.returncode, output, arguments)


def _child(program: str, arguments: list[str], text: bytes) -> subprocess.CompletedProcess[bytes]:
    """Run the command on `text`, so that it ends when this process does.

    The command watches the read end of a pipe whose write end only this
    process holds. However this process ends, even by SIGKILL, the system
    closes that end and the command exits instead of solving on. Ctrl-C and
    other exceptions kill the command at once, as `subprocess.run` does. A
    fork of this process during a call inherits the write end, so the
    command then runs on until the forked child exits too.
    """
    if os.name != "posix":
        return _communicate(_start([program, *arguments]), text)
    watched, held = _pipe()
    try:
        try:
            process = _start([program, f"--parent-pipe={watched}", *arguments], watched)
        finally:
            os.close(watched)
        return _communicate(process, text)
    finally:
        os.close(held)


def _start(command: list[str], *inherited: int) -> subprocess.Popen[bytes]:
    """Start the command. Only an executable that cannot run is "not found".

    Every other exception passes through: the system's, when it has no
    descriptors or processes left, and that of a signal handler.
    """
    try:
        return subprocess.Popen(
            command,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            pass_fds=inherited,
        )
    except OSError as error:
        if error.errno not in _CANNOT_RUN or error.filename not in (command[0], None):
            raise
        message = f"{command[0]} cannot be run: {error.strerror or error}"
        raise ErgodisNotFoundError(message) from error


def _communicate(
    process: subprocess.Popen[bytes], text: bytes
) -> subprocess.CompletedProcess[bytes]:
    with process:
        try:
            output, errors = process.communicate(text)
        except BaseException:
            process.kill()
            raise
    return subprocess.CompletedProcess(process.args, process.returncode, output, errors)


def _pipe() -> tuple[int, int]:
    """A pipe's read and write ends, neither on the descriptor of a standard stream.

    A process that runs with a standard stream closed, as some daemons do, gets
    that stream's descriptor for the next file it opens. The command refuses
    such a descriptor, because its own streams take that place.
    """
    import fcntl  # Only on the systems that `_child` opens a pipe on.

    ends = list(os.pipe())
    try:
        for i, end in enumerate(ends):
            if end <= 2:
                ends[i] = fcntl.fcntl(end, fcntl.F_DUPFD_CLOEXEC, 3)
                os.close(end)
    except OSError:
        for end in ends:
            os.close(end)
        raise
    return ends[0], ends[1]


def _version() -> Help | None:
    """The likely cause when the command and the package do not understand each other."""
    if not os.environ.get(_VARIABLE):
        return None
    text = f"does {_VARIABLE} name another version of ergodis?"
    return Help(text, certain=False, replacement=None)


def _stopped(number: int | None, errors: str) -> ErgodisError:
    """The error for a process that ended early, by the signal `number` if that is known."""
    how = "ended" if number is None else f"was killed by signal {number}"
    message = f"the solver process {how} before it answered"
    help = None
    memory = _NO_MEMORY.search(errors)
    if memory or number == getattr(signal, "SIGKILL", -1):
        help = Help("did the system run out of memory?", certain=False, replacement=None)
    # A note of the Rust runtime about backtraces comes after the reason.
    lines = [line for line in errors.splitlines() if line and not line.startswith("note: ")]
    found = memory[0] if memory else shorten(lines[-1]) if lines else None
    return fault(Diagnostic("solver-stopped", message, found=found, help=help))


def _own_input(reason: str, arguments: Sequence[str]) -> tuple[str, str] | None:
    """What the caller did, and the help, if the command refuses the `--input -` of `_run`.

    The command's own words would blame an option that the caller never wrote.
    """
    if reason.startswith("unexpected argument '--input'"):
        subcommand = next((word for word in arguments if not word.startswith("-")), None)
        if subcommand is None:
            return "the arguments of run name no subcommand", 'name one first, such as ["assign"]'
        message = f"{subcommand} reads no document, but run sends one"
        return message, "run this subcommand from a shell, or with the subprocess module"
    if re.match(r"the argument '.*' cannot be used (with '--input |multiple times)", reason) and (
        "'--input " in reason
    ):
        message = "the arguments name an input, but run sends the document itself"
        return message, "leave out the file name and --input"
    return None


def _refused(errors: str, status: int, output: str, arguments: Sequence[str]) -> ErgodisError:
    """The error of a subcommand that prints its reason as text only."""
    reason = re.split(r"\n\s*\n(?:Usage|For more information)\b", errors)[0]
    reason = re.sub(r"\s*\n\s*Caused by:\s*", ": ", reason)
    reason = re.sub(r"^(?:Error|error): ", "", " ".join(reason.split()))
    if own := _own_input(reason, arguments):
        help = Help(own[1], certain=True, replacement=None)
        return fault(Diagnostic("command-failed", own[0], help=help), output)
    message = reason or f"ergodis exited with status {status}"
    unknown = re.match("unrecognized subcommand|unexpected argument", reason)
    help = _version() if unknown else None
    return fault(Diagnostic("command-failed", message, help=help), output)


def _report(errors: str) -> Any:
    """The JSON report on the last line of standard error, or `None`."""
    lines = errors.splitlines()
    try:
        report = json.loads(lines[-1]) if lines else None
    except ValueError:
        return None
    return cast(Any, report) if isinstance(report, dict) and "diagnostics" in report else None


def _failure(report: Any, request: Request | None) -> ErgodisError:
    expect(report["kind"] in CLASSES, "an unknown kind of error")
    expect(report["diagnostics"], "an error without a mistake")
    read = [_diagnostic(item, request) for item in report["diagnostics"]]
    error = failure(
        report["kind"],
        [diagnostic for diagnostic, _, _ in read],
        [text for _, text, _ in read],
        omitted=whole(report["omitted"]),
        repeats=sum(repeats for _, _, repeats in read),
        output=report["output"],
    )
    if isinstance(error, ErgodisLimitError):
        error.value = report["value"]
    return error


def _diagnostic(item: Any, request: Request | None) -> tuple[Diagnostic, str, int]:
    """One diagnostic, its text, and how many other places have the same mistake."""
    code, message, found, help = item["code"], item["message"], item["found"], item["help"]
    place: Path | Span | None = None
    value: Any = None
    if item["place"] is not None:
        place, value = _place(item["place"], request)
    related = [
        Related(_place(other["place"], request)[0], other["message"]) for other in item["related"]
    ]
    spelling = {"{{": "{", "}}": "}"}
    option: str | None = item.get("option")
    if option is not None:
        spelling["{option}"] = _SPELLINGS.get(option, option)
    if help is not None:
        text = _respelled(help["text"], spelling, braces=False)
        if place is None and option is not None:
            text = _flags_respelled(text)
        help = Help(text, help["certain"], help["replacement"])
    if isinstance(place, Path):
        places = [place, *(second.place for second in related)]
        marks = {f"{{{i}}}": _place_text(where) for i, where in enumerate(places)}
        message = _respelled(message, spelling | marks)
        # The reply quotes JSON; show the value as the caller wrote it.
        if request is not None and code in ("load-count", "tuple-length"):
            found = shorten(spelled(value))
        elif request is not None and code == "value-count":
            found = shorten(spelled(value[1]))
    else:
        message = _respelled(message, spelling, braces=False)
    if place is None and option is not None:
        message = _flags_respelled(message)
    if place is None and code == "option-range" and option is not None and request is not None:
        place = Path((option,))
    diagnostic = Diagnostic(
        code, message, place, item["label"], found, item["expected"], tuple(related), help
    )
    again = item.get("repeats", {"count": 0, "unit": "", "units": ""})
    repeats = whole(again["count"])
    if "text" not in item:
        text = text_of(diagnostic, repeated(repeats, again["unit"], again["units"]))
        return diagnostic, text, repeats
    text = item["text"]
    if option is not None:
        text = _respelled(text, spelling)
        text = _flags_respelled(text) if item["place"] is None else text
    return diagnostic, text.replace(f"error[{code}]: ", f"[{code}] ", 1), repeats


def _flags_respelled(text: str) -> str:
    """`text` with each flag of `_FLAGS` as Python writes the option."""
    return re.sub("|".join(_FLAGS), lambda match: _SPELLINGS[_FLAGS[match[0]]], text)


def _respelled(text: str, spelling: dict[str, str], *, braces: bool = True) -> str:
    """Put each marker's spelling in, in one pass, so that a name is never read as one."""
    marker = r"\{\{|\}\}|\{\w+\}" if braces else r"\{option\}"
    return re.sub(marker, lambda match: spelling.get(match[0], match[0]), text)


def _place(place: Any, request: Request | None) -> tuple[Path | Span, Any]:
    """A place in the caller's terms, and the value there when it is in an argument."""
    if "path" in place:
        if request is None:
            return Path(tuple(place["path"])), None
        keys, value = request.locate(place["path"])
        return Path(keys), value
    expect(place["source"] in ("script", "rules"), "a place in an unknown text")
    numbers = [whole(place[name]) for name in ("line", "column", "end_line", "end_column")]
    return Span(place["source"], *numbers), None


def _place_text(place: Path | Span) -> str:
    if isinstance(place, Path):
        return path_text(place.keys)
    return f"line {place.line}, column {place.column}"
