#!/usr/bin/env python3
"""Shared parts of the same-host solver comparisons in this directory.

A comparison runs one solver process at a time under GNU time, pinned to one
CPU while the harness runs on the others, and summarises its rounds as
Markdown tables. `smtlib_z3_comparison.py` and `sat_matched_comparison.py`
both use these helpers, and their page generators write page data with
`page_json`.
"""

import hashlib
import json
import math
import os
from pathlib import Path
import selectors
import signal
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'python'))

from provenance import public_path, retained_build  # noqa: E402


def script_hashes(*files):
    """SHA-256 of a harness's source files: the given scripts, this module and
    `python/provenance.py`."""
    here = Path(__file__).resolve()
    paths = (*(Path(f).resolve() for f in files), here, ROOT / 'python' / 'provenance.py')
    return {public_path(f): hashlib.sha256(f.read_bytes()).hexdigest() for f in paths}


class Child:
    """One solver process under GNU time, in its own session, killed with its
    process group at a deadline measured from launch. GNU time reports the
    solver's own peak resident memory: the wait status of a process forked from
    this script would carry the script's memory as a floor."""

    def __init__(self, cmd, limit_s, gnu_time, **popen):
        self.report = tempfile.NamedTemporaryFile(mode='r')
        self.start = time.perf_counter_ns()
        self.proc = subprocess.Popen([gnu_time, '-o', self.report.name, '-f', '%M %U %S', *cmd],
                                     start_new_session=True, **popen)
        self.pidfd = os.pidfd_open(self.proc.pid)
        self.deadline = self.start + int(limit_s * 1e9)
        self.killed = False

    def remaining_s(self):
        return max(0.0, (self.deadline - time.perf_counter_ns()) / 1e9)

    def kill(self):
        # The group leader is not reaped before `reap`, so its group ID is not reused.
        try:
            os.killpg(self.proc.pid, signal.SIGKILL)
            self.killed = True
        except ProcessLookupError:
            pass

    def wait(self):
        """Wait for exit until the deadline, killing the process at it."""
        with selectors.DefaultSelector() as sel:
            sel.register(self.pidfd, selectors.EVENT_READ)
            if not sel.select(self.remaining_s()):
                self.kill()

    def reap(self):
        _, status, _ = os.wait4(self.proc.pid, 0)
        wall_ns = time.perf_counter_ns() - self.start
        os.close(self.pidfd)
        self.proc.returncode = os.waitstatus_to_exitcode(status)
        fields = (self.report.read().strip().splitlines() or [''])[-1].split()
        self.report.close()
        usage = len(fields) == 3 and fields[0].isdigit()
        return {'exit': self.proc.returncode, 'killed': self.killed, 'wall_ns': wall_ns,
                'cpu_ms': (float(fields[1]) + float(fields[2])) * 1e3 if usage else None,
                'maxrss_kib': int(fields[0]) if usage else None}


def run_captured(cmd, limit_s, gnu_time, text=True):
    """Run one process to exit or its deadline; return its usage record, stdout and
    stderr, decoded as text unless `text` is false."""
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        child = Child(cmd, limit_s, gnu_time, stdout=out, stderr=err)
        child.wait()
        rec = child.reap()
        out.seek(0)
        err.seek(0)
        if not text:
            return rec, out.read(), err.read()
        return rec, out.read().decode(errors='replace'), err.read().decode(errors='replace')


def spawn_measured(argv, cpu, away, limit_s, stdout):
    """Run `argv` directly on `cpu`, without GNU time or `taskset`, writing its
    stdout to the file `stdout` and discarding stderr. Return its exit code,
    whether it was killed at the deadline, launch-to-exit wall time and CPU time
    (user plus system) in microseconds from its resource record. The calling
    thread takes `cpu` only for the spawn, so the child inherits it, and returns
    to `away`. The CPU time covers the process and any children it waited for;
    a child it leaves running is not counted, so this suits solvers that do not
    fork. The process is killed and reaped on every exit path."""
    os.sched_setaffinity(0, {cpu})
    try:
        start = time.perf_counter_ns()
        pid = os.posix_spawn(argv[0], argv, os.environ,
                             file_actions=[(os.POSIX_SPAWN_DUP2, stdout.fileno(), 1),
                                           (os.POSIX_SPAWN_OPEN, 2, os.devnull, os.O_WRONLY, 0)])
    finally:
        os.sched_setaffinity(0, away)
    killed = False
    reaped = None
    try:
        pidfd = os.pidfd_open(pid)
        try:
            with selectors.DefaultSelector() as sel:
                sel.register(pidfd, selectors.EVENT_READ)
                if not sel.select(limit_s):
                    os.kill(pid, signal.SIGKILL)
                    killed = True
        finally:
            os.close(pidfd)
        reaped = os.wait4(pid, 0)
    finally:
        if reaped is None:
            try:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
            except (ProcessLookupError, ChildProcessError):
                pass
    wall_ns = time.perf_counter_ns() - start
    _, status, usage = reaped
    return {'exit': os.waitstatus_to_exitcode(status), 'killed': killed, 'wall_ns': wall_ns,
            'cpu_us': round((usage.ru_utime + usage.ru_stime) * 1e6)}


def pin_harness(host):
    """Move this process off the measured CPU and its hyperthread siblings."""
    cpu = host['measured_cpu']
    away = os.sched_getaffinity(0) - set(cpu['thread_siblings']) - {cpu['cpu']}
    if not away:
        raise SystemExit('no CPU is left for the harness besides the measured CPU and its sibling')
    os.sched_setaffinity(0, away)
    return sorted(away)


def solver_identity(exe, version_args):
    """An executable's public name, SHA-256, version text and, for a retained
    build, its build record."""
    resolved = Path(exe).resolve()
    digest = hashlib.sha256(resolved.read_bytes()).hexdigest()
    version = subprocess.run([exe, *version_args], capture_output=True, text=True).stdout.strip()
    return {'exe': public_path(resolved), 'sha256': digest, 'version': version,
            'build': retained_build(resolved, digest)}


def host_text(host):
    """One line naming the measured CPU, from the current or the first header format."""
    cpu = host.get('measured_cpu') or host
    return (f'CPU {cpu["cpu"]} ({host.get("cpu_model") or host.get("model")}, '
            f'max {cpu.get("max_khz")} kHz, governor {cpu.get("governor")})')


def fmt_ms(ns):
    return '-' if ns is None else f'{ns / 1e6:.2f}ms'


def quantile(values, q):
    """Nearest-rank quantile of a non-empty list."""
    v = sorted(values)
    return v[max(0, math.ceil(q * len(v)) - 1)]


def table(headers, rows):
    """A Markdown table with width-aligned columns; numeric columns align right."""
    cells = [headers] + [[str(c) for c in r] for r in rows]
    width = [max(len(r[i]) for r in cells) for i in range(len(headers))]
    right = [i > 0 for i in range(len(headers))]

    def line(r):
        return '| ' + ' | '.join(c.rjust(w) if right[i] else c.ljust(w)
                                 for i, (c, w) in enumerate(zip(r, width))) + ' |'
    rule = '|' + '|'.join(('-' * (w + 1) + ':') if right[i] else ('-' * (w + 2))
                          for i, w in enumerate(width)) + '|'
    return '\n'.join([line(cells[0]), rule] + [line(r) for r in cells[1:]])


# The name of each `faster` result, from Ergodis's side.
OUTCOMES = {-1: 'win', 0: 'level', 1: 'loss'}


def faster(a, b):
    """-1 when Ergodis (`a`) is faster, 1 when the other solver (`b`) is, 0 for a
    tie: both decided and the ranges of their round times overlap. A solver
    that alone decided is faster."""
    if a['status'] == 'decided' and b['status'] == 'decided':
        (alo, ahi), (blo, bhi) = a['range'], b['range']
        return -1 if ahi < blo else 1 if bhi < alo else 0
    return -1 if a['status'] == 'decided' else 1


def page_json(doc, indent):
    """`doc` as indented JSON, with each entry of every `per_file` list, or of
    each list in a `per_file` mapping, on one line so that a long per-file list
    stays readable and compact."""
    entries = []

    def files(value):
        if isinstance(value, dict):
            return {k: [token(e) for e in v] for k, v in value.items()}
        return [token(e) for e in value]

    def tokens(value):
        if isinstance(value, dict):
            return {k: files(v) if k == 'per_file' else tokens(v) for k, v in value.items()}
        if isinstance(value, list):
            return [tokens(v) for v in value]
        return value

    def token(entry):
        entries.append(entry)
        return f'@@per-file-{len(entries) - 1}@@'

    text = json.dumps(tokens(doc), indent=indent)
    for i, entry in enumerate(entries):
        text = text.replace(f'"@@per-file-{i}@@"', json.dumps(entry), 1)
    return text + '\n'
