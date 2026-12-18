#!/usr/bin/env python3
"""Compare Ergodis with Z3 on SMT-LIB 2 files, or run one solver over them.

The file list is a pinned manifest from `manifest`: paths relative to the root
of an SMT-LIB release, with the SHA-256 and declared status of each file. The
`QF_UFLIA` manifest in `evidence/smt-qf-uflia-manifest.json` records its source
release, hashed from the archive given to `manifest --archive`: SMT-LIB 2025,
non-incremental `QF_UFLIA`, archive `QF_UFLIA.tar.zst` of Zenodo record
16740866 (MD5 b249e93c33bc333196acb36ad7d524d4). The
expected answer comes from the file's `(set-info :status ...)`; incremental
files carry one status per `check-sat`, and every reported answer is compared
in order. A wrong answer is reported as such and never counted as solved.

`compare` runs three arms per file and round, one process at a time on one
CPU, rotating their order, each with the same wall limit from launch. The
harness itself runs on other CPUs. Each clock starts after the solver's
runtime is loaded and the script is read:

- Ergodis: `ergodis smt --no-check --check-time --timeout T`. Its `solve_ns`
  covers the solve to the in-memory answer and proof; checking is timed
  separately and no certificate bytes are written. When the executable also
  reports `emit_ns`, the time to write and flush its dense certificate bytes,
  the dense boundary is `solve_ns + emit_ns`.
- Z3 with proofs on, `z3 -in -smt2` fed through a pipe after
  `(set-option :produce-proofs true)`. Every command before a `check-sat` is
  sent and acknowledged by an `echo` first; the clock runs from sending the
  `check-sat` to reading its answer, including one pipe round trip
  (`rtt_ns`). This is the clock rankings pair with Ergodis's `solve_ns`. Then
  `(get-proof)` after `unsat`, or `(get-model)` after `sat`, is timed until
  its text has been read through the pipe (`print_ns`).
- Z3 at its default options, without proofs, timed the same way to the
  answer: a reference, not a ranking.

With `--reuse-z3 RECORDED`, `compare` runs only the Ergodis arm and copies
each round's two Z3 samples from the same file and round of a recorded
comparison over the same manifest, limits and rounds; `--family` limits the
run to some families. The header names the recorded output and its SHA-256,
so the output says which arms were measured in this run. `summary --interim`
reads such an output over the recorded comparison: its files replace the
recorded ones, and the tables say which files are interim.

The commands after the last `check-sat` are sent to Z3 as well, since Ergodis
reads them from the file. Certificate checking is timed in one checked Ergodis
run (`ergodis smt --check-time`) per file that any round decided; an Ergodis
answer counts only when that run accepts the same answers. `summary` turns a
comparison into per-family tables of decided counts, median, 95th percentile
and PAR-2 times, wins and losses, and checking times.

`run` runs one solver per process and records process times (launch to exit),
which are diagnostic and support no speed ranking.
"""
import argparse
from collections import Counter
import contextlib
import bisect
import hashlib
import json
import os
from pathlib import Path
import random
import re
import selectors
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'python'))
# `python3 -I` leaves the script's own directory off the path; the shared harness lives there.
sys.path.insert(0, str(Path(__file__).resolve().parent))

from provenance import machine_record, require_same_cohort  # noqa: E402
from comparison_harness import (  # noqa: E402
    Child, faster, fmt_ms, host_text, pin_harness, quantile, run_captured, script_hashes,
    solver_identity, table)

SOLVERS = {
    # Checked, as a user runs it; the solve and check times are recorded too.
    'ergodis': lambda exe, path: ergodis_command(exe, path, checked=True),
    # The ufidl smtlib_read example in solve mode: every search limit at its maximum.
    'ergodis-unbounded': lambda exe, path: [exe, 'solve', '1', path],
    'z3': lambda exe, path: [exe, '-smt2', path],
    # Single-query files use the plain driver; incremental files (push/pop or several
    # check-sat) use the `-incremental` entries.
    'cvc5': lambda exe, path: [exe, '--lang=smt2', path],
    'cvc5-incremental': lambda exe, path: [exe, '--lang=smt2', '--incremental', path],
    # --exe must be the `yices-smt2` executable; the `yices` binary reads the native
    # Yices language and rejects SMT-LIB 2 input.
    'yices': lambda exe, path: [exe, path],
    'yices-incremental': lambda exe, path: [exe, '--incremental', path],
}
TIMES = re.compile(r'\b(solve|check|emit)_ns=(\d+)')
STATUS = re.compile(rb'\(set-info\s+:status\s+(sat|unsat|unknown)\s*\)')
ANSWER = re.compile(r'^(sat|unsat|unknown)$')
SPECIAL = re.compile(rb'[();"|]')
CHECK = re.compile(rb'\(\s*check-sat(?:-assuming\b.*)?\)', re.S)
# Commands whose failure changes the problem the solver answers.
ESSENTIAL = re.compile(rb'\(\s*(?:declare-|define-|assert\b|check-sat|push\b|pop\b|reset\b)')
REFUSED = re.compile(r'(?:^Error: refused \(|^error\[)([a-z0-9-]+)[)\]]', re.M)
# The names that recordings use for two codes of a report.
RECORDED = {'timeout': 'deadline', 'answer-rejected': 'certificate-rejected'}
Z3_LINE = re.compile(r'line (\d+) column')
SYNC = 'ergodis-compare-sync'
SYNC_CMD = f'(echo "{SYNC}")'.encode()
# Grace after the wall limit before an Ergodis process that missed its own
# `--timeout` is killed.
KILL_GRACE_S = 2.0
SCHEMAS = ('smt-compare.v1', 'smt-compare.v2', 'smt-compare.v3')
PROOFS_CMD = b'(set-option :produce-proofs true)'
# Arms of a compare round: Ergodis, Z3 with proofs on and Z3 at its defaults.
ARMS = ('ergodis', 'z3proof', 'z3')
ERGODIS_CLOCK = ('solve to the in-memory answer and proof; checking timed separately; '
                 'no certificate bytes written')
Z3_CLOCK = ('from sending each check-sat, after every earlier command is acknowledged, to '
            'reading its answer, including one pipe round trip (rtt_ns)')
DENSE_NOTE = ('Z3 clock includes text output and pipe transfer; this table supports no ranking and '
              'gives no ratio, and the two outputs are not comparable in size')
# Defaults of `manifest --release-name` and `--zenodo-record`: the SMT-LIB 2025
# non-incremental release on Zenodo.
RELEASE_NAME = 'SMT-LIB 2025 non-incremental QF_UFLIA'
ZENODO_RECORD = 16740866
# Archive checksums documented for known release records; an archive given to
# `manifest` under one of these names must match them.
KNOWN_ARCHIVES = {
    (16740866, 'QF_UFLIA.tar.zst'): {'md5': 'b249e93c33bc333196acb36ad7d524d4',
                                     'sha256': 'ae14e65e575652b02b7bbac91784726fb70f2b2000acbec2c33f6aaa68ed5c1b'},
}


# Directories directly below a logic that hold several families each.
COLLECTIONS = ('mathsat',)


def family(path):
    """The benchmark family of an SMT-LIB file, such as `Hash`, `wisas` or
    `TwoSquares`.

    In the release layout (`.../non-incremental/LOGIC/...`) it is the first
    directory below the logic, or the one below that when the first is a
    collection such as `mathsat`. Outside that layout it is the directory below
    `mathsat`, else the file's own directory.
    """
    parts = Path(path).parts
    for i, part in enumerate(parts):
        if part in ('non-incremental', 'incremental') and len(parts) > i + 3:
            j = i + 2
            if parts[j] in COLLECTIONS and len(parts) > j + 2:
                j += 1
            return parts[j]
    if 'mathsat' in parts[:-2]:
        return parts[parts.index('mathsat') + 1]
    return parts[-2] if len(parts) > 1 else ''


def ergodis_clock(dense_boundary):
    """The Ergodis clock's description, for a run with or without dense output."""
    if dense_boundary:
        return ('solve to the in-memory answer and proof; checking timed separately; dense '
                'certificate bytes are written outside solve_ns and timed as emit_ns')
    return ERGODIS_CLOCK


def locate(row, root):
    """The file a manifest row names; relative paths resolve against `root`."""
    path = Path(row['path'])
    if path.is_absolute():
        return path
    if root is None:
        raise SystemExit('the manifest holds relative paths; pass --root')
    return root / path


def read_pinned(row, root):
    """The bytes of a manifest file, refused when they no longer match its hash."""
    data = locate(row, root).read_bytes()
    if hashlib.sha256(data).hexdigest() != row['sha256']:
        raise SystemExit(f'input changed: {row["path"]}')
    return data


def release_path(path, root):
    """`path` relative to the release root, refused clearly when it lies outside it."""
    try:
        return Path(path).resolve().relative_to(Path(root).resolve()).as_posix()
    except ValueError:
        raise SystemExit(f'{path} is not inside the release root {root}')


def release_record(args):
    """The release a manifest is drawn from, or None without `--archive`. The archive
    is hashed; it must hold the one logic directory sampled, and an archive of a
    documented release record must match its documented checksums."""
    if args.archive is None:
        return None
    logic = args.archive.name.split('.tar', 1)[0]
    if [Path(d).resolve().name for d in args.logics] != [logic]:
        raise SystemExit(f'{args.archive.name} holds {logic}; sample exactly that logic directory')
    md5, sha256 = hashlib.md5(), hashlib.sha256()
    with args.archive.open('rb') as stream:
        while block := stream.read(1 << 20):
            md5.update(block)
            sha256.update(block)
    found = {'md5': md5.hexdigest(), 'sha256': sha256.hexdigest()}
    known = KNOWN_ARCHIVES.get((args.zenodo_record, args.archive.name))
    if known is not None and known != found:
        raise SystemExit(f'{args.archive} does not match the checksums documented for Zenodo record '
                         f'{args.zenodo_record}: {found}')
    return {'name': args.release_name, 'zenodo_record': args.zenodo_record,
            'archive': args.archive.name, **found}


def manifest(args):
    """Select a deterministic sample of files per logic, or per family within
    each logic, and pin their hashes; paths are stored relative to the release
    root, so a manifest names no local directory."""
    rng = random.Random(args.seed)
    rows = []
    for logic_dir in args.logics:
        files = sorted(p for p in Path(logic_dir).rglob('*.smt2'))
        if args.per_family > 0:
            groups = {}
            for p in files:
                groups.setdefault(family(p), []).append(p)
            sample = sorted(q for g in groups.values()
                            for q in (g if len(g) <= args.per_family else rng.sample(g, args.per_family)))
        else:
            sample = files if args.per_logic <= 0 or len(files) <= args.per_logic else \
                sorted(rng.sample(files, args.per_logic))
        for p in sample:
            data = p.read_bytes()
            rows.append({'path': release_path(p, args.root),
                         'sha256': hashlib.sha256(data).hexdigest(), 'bytes': len(data),
                         'expected': [s.decode() for s in STATUS.findall(data)]})
    release = release_record(args)
    args.output.write_text(json.dumps({'schema': 'smt-manifest.v1', 'release': release, 'seed': args.seed,
                                       'per_logic': args.per_logic, 'per_family': args.per_family,
                                       'files': rows}, indent=1) + '\n')
    print(f'{len(rows)} files pinned')


def split_commands(data):
    """Split an SMT-LIB 2 script into its top-level commands, skipping comments,
    string literals and quoted symbols while matching parentheses."""
    cmds, depth, start, i = [], 0, 0, 0
    while (m := SPECIAL.search(data, i)):
        c, i = data[m.start()], m.start()
        if c == 0x3b:  # ; comment to end of line
            j = data.find(b'\n', i)
            i = len(data) if j < 0 else j + 1
        elif c == 0x22:  # string literal; "" is an escaped quote
            j = i + 1
            while (j := data.find(b'"', j)) >= 0 and data[j + 1:j + 2] == b'"':
                j += 2
            i = len(data) if j < 0 else j + 1
        elif c == 0x7c:  # |quoted symbol|
            j = data.find(b'|', i + 1)
            i = len(data) if j < 0 else j + 1
        elif c == 0x28:
            start = i if depth == 0 else start
            depth, i = depth + 1, i + 1
        else:
            depth, i = depth - 1, i + 1
            if depth < 0:
                raise ValueError('unbalanced parentheses')
            if depth == 0:
                cmds.append(data[start:i])
    if depth:
        raise ValueError('unbalanced parentheses')
    return cmds


def answers_of(stdout):
    return [l.strip() for l in stdout.splitlines() if ANSWER.match(l.strip())]


def ergodis_command(exe, path, checked, limit_s=None, dense_dir=None):
    """`ergodis smt` with its in-process clock; unchecked runs skip certificate checking,
    and with `dense_dir` the dense certificates are written there (`--dense-out`)."""
    return [exe, 'smt', *(() if checked else ('--no-check',)), '--check-time',
            *(('--timeout', str(limit_s)) if limit_s is not None else ()),
            *(('--dense-out', str(dense_dir)) if dense_dir is not None else ()), '--input', str(path)]


def ergodis_times(stderr):
    """`solve_ns`, `check_ns` and `emit_ns` from `--check-time` output, each None
    when absent; executables without dense output report no `emit_ns`."""
    found = {k: int(v) for k, v in TIMES.findall(stderr)}
    return found.get('solve'), found.get('check'), found.get('emit')


def outcome(rec, expected, checks, limit_s, exit_required):
    """The outcome of one solver process. `solved` needs a decided answer for every
    check within the wall limit and, when `exit_required`, a clean exit; without
    it (Z3 exits 1 after any error, even an inessential one) only the recorded
    essential errors refuse a run."""
    if checks == 0:
        return 'no-check-sat'
    if rec.get('rerun'):
        return 'rerun'
    answers = rec['answers']
    if any(e != 'unknown' and a not in ('unknown', e) for a, e in zip(answers, expected)):
        return 'wrong'
    refusal = rec.get('refusal')
    # A kill while a proof or model was printing, after every answer, is no timeout.
    printed_out = rec.get('print_timeout') and len(answers) >= checks
    if (rec['killed'] and not printed_out) or refusal == 'deadline':
        return 'timeout'
    errors = rec['errors'] if 'errors' in rec else \
        ([rec['error']] if rec.get('error') and not exit_required else [])
    code = rec['exit']
    if not refusal and not errors and code is not None and not rec['killed'] and \
            (code < 0 or code == 101 or (rec.get('eof') and len(answers) < checks)):
        return 'crash'
    decided = len(answers) >= checks and all(a != 'unknown' for a in answers[:checks])
    clean = not refusal and not errors and (code == 0 or not exit_required)
    if decided and clean:
        within = rec.get('answered_ns', rec['wall_ns']) <= limit_s * 1e9
        return 'solved' if within else 'timeout'
    if refusal or errors or (exit_required and code != 0):
        return 'refused'
    # An `unknown` given at the limit, as Ergodis answers at its `--timeout`.
    return 'timeout' if rec['wall_ns'] >= limit_s * 1e9 else 'unknown'


def refusal_of(stderr):
    """The code of the refusal in Ergodis's standard error, or None."""
    found = REFUSED.search(stderr)
    return RECORDED.get(found[1], found[1]) if found else None


def ergodis_sample(exe, cpu, path, limit_s, gnu_time, checked=False, dense_dir=None):
    """One Ergodis process. Unchecked, `ns` is its in-process solve time; checked,
    `check_ns` is its certificate-checking time and `ns` the solve time of that run."""
    cmd = ['taskset', '-c', str(cpu), *ergodis_command(exe, path, checked, limit_s, dense_dir)]
    rec, stdout, stderr = run_captured(cmd, limit_s + KILL_GRACE_S, gnu_time)
    solve_ns, check_ns, emit_ns = ergodis_times(stderr)
    if emit_ns is not None:
        rec['emit_ns'] = emit_ns
    rec.update(answers=answers_of(stdout), ns=solve_ns,
               refusal=refusal_of(stderr),
               error=next((l[:300] for l in stderr.splitlines() if 'rror' in l or 'panicked' in l), None))
    if checked:
        rec['check_ns'] = check_ns
    return rec


class Lines:
    """Messages from a child's output pipe, read until the child's deadline. A Z3
    error message can span several lines; it ends with `")`. Output is kept in
    one buffer read in large chunks and consumed by offset, so a long proof costs
    time linear in its size."""

    def __init__(self, child):
        self.child, self.fd = child, child.proc.stdout.fileno()
        self.buf, self.pos, self.scan = bytearray(), 0, 0
        self.sel = selectors.DefaultSelector()
        self.sel.register(self.fd, selectors.EVENT_READ)
        self.eof = False

    def _compact(self):
        if self.pos > 1 << 20:
            del self.buf[:self.pos]
            self.scan -= self.pos
            self.pos = 0

    def _fill(self, kill=True):
        if not self.sel.select(self.child.remaining_s()):
            if kill:
                self.child.kill()
            return False
        chunk = os.read(self.fd, 1 << 20)
        if not chunk:
            self.eof = True
            return False
        self.buf += chunk
        return True

    def line(self):
        self._compact()
        while (k := self.buf.find(b'\n', self.scan)) < 0:
            self.scan = len(self.buf)
            if not self._fill():
                return None
        line = bytes(self.buf[self.pos:k])
        self.pos = self.scan = k + 1
        return line.decode(errors='replace').rstrip()

    def skip_until(self, token, kill=True):
        """Read raw output up to the line equal to `token` without splitting it into
        lines; return the number of bytes before that line and their first 300, or
        None when the stream ends first. At the deadline the child is killed, unless
        `kill` is false: then the output read so far stays buffered, and a later
        call continues from it."""
        self._compact()
        marker = b'\n' + token.encode() + b'\n'
        search = self.pos
        while True:
            if self.buf.startswith(marker[1:], self.pos):
                k = self.pos - 1
                break
            if (k := self.buf.find(marker, search)) >= 0:
                break
            search = max(self.pos, len(self.buf) - len(marker) + 1)
            if not self._fill(kill):
                return None
        count, head = k + 1 - self.pos, bytes(self.buf[self.pos:min(k + 1, self.pos + 300)])
        self.pos = self.scan = k + len(marker)
        return count, head.decode(errors='replace')

    def next(self):
        first = self.line()
        if first is None or not first.startswith('(error') or first.endswith('")'):
            return first
        parts = [first]
        while (more := self.line()) is not None:
            parts.append(more)
            if more.endswith('")'):
                break
        return '\n'.join(parts)

    def until(self, token):
        """Messages up to the one equal to `token`, or None when the stream ends first."""
        seen = []
        while (message := self.next()) is not None:
            if message == token:
                return seen
            seen.append(message)
        return None

    def rest(self):
        seen = []
        while (message := self.next()) is not None:
            seen.append(message)
        return seen

    def close(self):
        self.sel.close()


class Transcript:
    """What is sent to Z3, line by line: an error message's line number names the
    command it is about, and whether that command is essential."""

    def __init__(self):
        self.starts, self.essential, self.next_line = [], [], 1

    def frame(self, chunks):
        for c in chunks:
            self.starts.append(self.next_line)
            self.essential.append(bool(ESSENTIAL.match(c)))
            self.next_line += c.count(b'\n') + 1
        return b''.join(c + b'\n' for c in chunks)

    def kind(self, message):
        """`error` for an error on an essential command, or one naming no line;
        `drop` for a `success` acknowledgement; `note` for anything else."""
        if message == 'success':
            return 'drop'
        at = Z3_LINE.search(message)
        k = bisect.bisect_right(self.starts, int(at.group(1))) - 1 if at else -1
        if message.startswith('(error') and (not at or k < 0 or self.essential[k]):
            return 'error'
        return 'note'


def z3_protocol(transcript, cmds):
    """Frame `cmds` as `z3_sample` sends them up to the last `check-sat`, for each
    check yielding the commands before it with their sync, the round-trip sync and
    the check; return the commands after the last check."""
    pending = []
    for cmd in cmds:
        if not CHECK.fullmatch(cmd):
            pending.append(cmd)
            continue
        yield (transcript.frame(pending + [SYNC_CMD]), transcript.frame([SYNC_CMD]),
               transcript.frame([cmd]))
        pending = []
    return pending


def z3_sample(exe, cpu, cmds, limit_s, gnu_time, proofs=False, print_limit_s=None):
    """One Z3 process fed through a pipe. Commands before each `check-sat` are sent
    and acknowledged first; `ns` sums the intervals from sending each `check-sat`
    to reading its answer, and `rtt_ns` the matching `echo` round trips. An error
    on a declaration, definition, assertion or check is recorded in `errors` and
    refuses the run; other errors and warnings go to `notes` for inspection.
    Commands after the last `check-sat` are sent like the others, through a
    writer thread while the output is read up to the deadline.

    With `proofs`, `(set-option :produce-proofs true)` is sent first, and after
    each `unsat` or `sat` answer `(get-proof)` or `(get-model)` is sent with an
    `echo`; `print_ns` sums the intervals from sending it to reading the echo,
    so it includes printing the text and moving it through the pipe, and
    `print_bytes` counts that text. `print_ns` is None unless every decided
    answer's proof or model was printed without an error.

    Printing has its own time limit, `print_limit_s` (the wall limit unless
    given), and the process deadline moves later by each print's duration up to
    that limit, so printing within it never shortens the time left to answer.
    `answered_ns`, the time from launch to the last answer, leaves out that
    printing. A print past its limit is not timed: it is recorded as
    `print_timeout` with a note and `print_ns` is None, and the rest of its text
    is read in the time left to answer, so later checks still run. Only when
    that time also runs out is the process killed, which is a timeout of any
    check not yet answered but not of the answers already given."""
    child = Child(['taskset', '-c', str(cpu), exe, '-in', '-smt2'], limit_s, gnu_time,
                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    lines = Lines(child)
    transcript = Transcript()
    answers, errors, notes, ns, rtt_ns, answered_ns = [], [], [], 0, 0, None
    print_ns, print_bytes, printed, print_timeout, excused_ns = 0, 0, True, False, 0
    print_limit_ns = int((limit_s if print_limit_s is None else print_limit_s) * 1e9)
    if proofs:
        cmds = [PROOFS_CMD, *cmds]

    def send(data, close=False):
        try:
            child.proc.stdin.write(data)
            child.proc.stdin.flush()
            if close:
                child.proc.stdin.close()
        except (BrokenPipeError, ValueError):
            pass

    def absorb(messages):
        for m in messages:
            kind = transcript.kind(m)
            if kind != 'drop':
                (errors if kind == 'error' else notes).append(m[:300])

    def background(data, close=False):
        writer = threading.Thread(target=send, args=(data, close))
        writer.start()
        return writer

    steps, finished = z3_protocol(transcript, cmds), True
    while True:
        try:
            before_check, sync, check = next(steps)
        except StopIteration as done:
            trailing = done.value
            break
        writer = background(before_check)
        before = lines.until(SYNC)
        writer.join()
        t0 = time.perf_counter_ns()
        if before is not None:
            absorb(before)
            send(sync)
            before = lines.until(SYNC)
        if before is None:
            finished = False
            break
        absorb(before)
        t1 = time.perf_counter_ns()
        send(check)
        while (answer := lines.next()) is not None and answer.startswith('WARNING'):
            notes.append(answer[:300])
        t2 = time.perf_counter_ns()
        if answer is None:
            finished = False
            break
        if not ANSWER.match(answer):
            errors.append(answer[:300])
            finished = False
            break
        answers.append(answer)
        rtt_ns, ns, answered_ns = rtt_ns + t1 - t0, ns + t2 - t1, t2 - child.start - excused_ns
        if proofs and answer != 'unknown':
            request = b'(get-proof)' if answer == 'unsat' else b'(get-model)'
            answer_deadline = child.deadline
            t3 = time.perf_counter_ns()
            child.deadline = t3 + print_limit_ns
            send(transcript.frame([request, SYNC_CMD]))
            text = lines.skip_until(SYNC, kill=False)
            if text is None and not lines.eof:
                # Past its own limit the print is not timed; the rest of it is read
                # in the time left to answer, so later checks still run.
                print_timeout, printed = True, False
                notes.append(f'{request.decode()} ran past its time limit and was not timed')
                child.deadline = answer_deadline + print_limit_ns
                text = lines.skip_until(SYNC)
                excused_ns += print_limit_ns
            elif text is not None:
                child.deadline = answer_deadline + (time.perf_counter_ns() - t3)
                excused_ns += time.perf_counter_ns() - t3
            t4 = time.perf_counter_ns()
            if text is None:
                finished = printed = False
                break
            if printed:
                print_ns = print_ns + t4 - t3
            print_bytes += text[0]
            if text[1].startswith('(error'):
                notes.append(text[1])
                printed = False
    ended = lines.eof and not child.killed
    writer = background(transcript.frame(trailing) if finished and trailing else b'', close=True)
    absorb(lines.rest())
    writer.join()
    child.wait()
    rec = child.reap()
    lines.close()
    child.proc.stdout.close()
    complete = len(answers) == len([c for c in cmds if CHECK.fullmatch(c)])
    rec.update(answers=answers, ns=ns if complete else None,
               rtt_ns=rtt_ns, answered_ns=answered_ns, errors=errors, notes=notes,
               eof=ended, refusal=None, proofs=proofs)
    if proofs:
        rec.update(print_ns=print_ns if complete and printed else None, print_bytes=print_bytes,
                   print_timeout=print_timeout)
    return rec


def reattribute_v1(rec, cmds):
    """A Z3 record of the first output format under the current rules.

    That format kept only the first `(error` line, or the first line that was
    not an answer, in `error`, and never sent the commands after the last
    `check-sat`. An error on an essential command, or naming no line, still
    refuses the run. Where the rules cannot be applied with certainty (an
    inessential error may have hidden an essential one, a warning ended the run
    before its answer, or an essential command follows the last check), the
    record is marked `rerun`: `summary` leaves its file out of the tables, and a new
    comparison is needed to include it."""
    transcript = Transcript()
    steps = z3_protocol(transcript, cmds)
    while True:
        try:
            next(steps)
        except StopIteration as done:
            trailing = done.value
            break
    error = rec.get('error')
    new = {**rec, 'errors': [], 'notes': [], 'v1_error': error}
    if error is not None:
        if transcript.kind(error) == 'error':
            new['errors'] = [error]
        else:
            new['rerun'] = 'the first-format record kept only an inessential error or a warning'
    if any(ESSENTIAL.match(c) for c in trailing):
        new['rerun'] = 'an essential command follows the last check-sat'
    return new


def error_lines(lines):
    """The lines of a process's output that refuse its run: SMT-LIB `(error` messages
    and Ergodis refusals."""
    return [l[:300] for l in lines if l.startswith('(error') or REFUSED.search(l)]


def run(args):
    """One solver over a manifest, one process per file (resumable)."""
    files = json.loads(args.manifest.read_text())['files']
    if args.output.exists():
        done = {json.loads(l)['path'] for l in args.output.read_text().splitlines() if l}
    else:
        done = set()
    exe_hash = hashlib.sha256(Path(args.exe).read_bytes()).hexdigest()
    with tempfile.TemporaryDirectory(dir=os.environ.get('XDG_RUNTIME_DIR')) as work, \
            args.output.open('a') as out:
        scratch = Path(work) / 'input.smt2'
        for f in files:
            if f['path'] in done:
                continue
            data = read_pinned(f, args.root)
            scratch.write_bytes(data)
            cmd = ['taskset', '-c', str(args.cpu)] + SOLVERS[args.solver](args.exe, str(scratch))
            rec, stdout, stderr = run_captured(cmd, args.timeout_s, args.gnu_time)
            rec['answers'] = answers_of(stdout)
            lines = (stdout + '\n' + stderr).splitlines()
            rec['refusal'] = refusal_of(stderr) if args.solver.startswith('ergodis') else None
            rec['errors'] = error_lines(lines)
            error = rec['errors'][0] if rec['errors'] else None
            checks = sum(1 for c in split_commands(data) if CHECK.fullmatch(c))
            # A process run: a clean exit is required of every solver.
            result = outcome(rec, f['expected'], checks, args.timeout_s, True)
            row = {'path': f['path'], 'solver': args.solver, 'exe_sha256': exe_hash, 'cpu': args.cpu,
                   'timeout_s': args.timeout_s, 'outcome': result, 'answers': rec['answers'][:64],
                   'expected': f['expected'][:64], 'checks': checks, 'exit': rec['exit'],
                   'wall_ms': rec['wall_ns'] / 1e6, 'cpu_ms': rec['cpu_ms'], 'maxrss_kib': rec['maxrss_kib'],
                   'boundary': {'wall_ms': 'process_wall', 'cpu_ms': 'process_cpu'},
                   'error': error[:300] if error else None, 'load_1m': os.getloadavg()[0]}
            if args.solver == 'ergodis':
                row['solve_ns'], row['check_ns'], row['emit_ns'] = ergodis_times(stderr)
                row['boundary'].update({'solve_ns': 'ergodis_in_process_solve_after_read_excluding_output',
                                        'check_ns': 'ergodis_in_process_certificate_check'})
            out.write(json.dumps(row) + '\n')
            out.flush()
            print(f'{result:8} {rec["wall_ns"] / 1e6:10.1f} ms  {f["path"][-80:]}')


def load_compare(path, root=None):
    """The header, the file rows and the other records of a compare output. Checked
    runs recorded after their rows are merged into them, and Z3 records of
    the first format are brought under the current rules (`reattribute_v1`), which
    reads each input file, resolving relative paths against `root`."""
    lines = path.read_text().splitlines()
    records = []
    for i, line in enumerate(lines):
        if not line:
            continue
        try:
            records.append(json.loads(line))
        except json.JSONDecodeError:
            if i == len(lines) - 1:
                raise SystemExit(f'{path}: the last line is incomplete, left by an interrupted write; '
                                 'remove that line and rerun, which redoes the run it was recording')
            raise SystemExit(f'{path}: line {i + 1} is not JSON')
    if not records or records[0].get('schema') not in SCHEMAS:
        raise SystemExit(f'{path}: not a compare output (schema {SCHEMAS})')
    header, rows, other = records[0], {}, []
    for rec in records[1:]:
        if 'rounds' in rec:
            rows[rec['path']] = rec
        elif rec.get('kind') == 'check':
            rows[rec['path']]['check'] = rec['check']
        else:
            other.append(rec)
    for row in rows.values():
        if all('errors' in s['z3'] for s in row['rounds']):
            continue
        try:
            cmds = split_commands(read_pinned(row, root))
        except (OSError, SystemExit) as e:
            for s in row['rounds']:
                if 'errors' not in s['z3']:
                    s['z3'] = {**s['z3'], 'errors': [], 'notes': [], 'rerun': f'input unreadable: {e}'}
            continue
        for s in row['rounds']:
            if 'errors' not in s['z3']:
                s['z3'] = reattribute_v1(s['z3'], cmds)
    return header, rows, other


def decided_answers(rec, checks):
    """The answers of a run that decided every check, else None."""
    a = rec['answers'][:checks]
    return tuple(a) if len(a) == checks and checks and 'unknown' not in a else None


def needs_check(row):
    """Whether a file needs its checked Ergodis run: any round decided it."""
    return any(decided_answers(s['ergodis'], row['checks']) for s in row['rounds'])


def arms_of(row):
    """The arms a row's rounds recorded, in `ARMS` order."""
    return [a for a in ARMS if row['rounds'] and a in row['rounds'][0]]


def findings_of(row):
    """Wrong answers, disagreements, unstable answers and certificate problems in one
    file's runs. Every decided answer counts, whatever the run's outcome."""
    found, checks, expected = set(), row['checks'], row['expected']
    arms = arms_of(row)
    seen = {arm: [set() for _ in range(checks)] for arm in arms}
    for s in row['rounds']:
        for arm in arms:
            for i, a in enumerate(s[arm]['answers'][:checks]):
                if a != 'unknown':
                    seen[arm][i].add(a)
                    if i < len(expected) and expected[i] != 'unknown' and a != expected[i]:
                        found.add(f'{arm}-wrong')
    for i in range(checks):
        for arm in arms:
            if len(seen[arm][i]) > 1:
                found.add(f'{arm}-unstable-answer')
        e = seen['ergodis'][i]
        z = set().union(*(seen[arm][i] for arm in arms if arm != 'ergodis'))
        if e and z and len(e | z) > 1:
            found.add('disagree')
        if 'z3proof' in seen and seen['z3'][i] and seen['z3proof'][i] and \
                len(seen['z3'][i] | seen['z3proof'][i]) > 1:
            found.add('z3proof-differs')
    check = row.get('check')
    if check:
        if check.get('refusal') == 'certificate-rejected':
            found.add('certificate-rejected')
        for i, a in enumerate(check['answers'][:checks]):
            if a == 'unknown':
                continue
            if seen['ergodis'][i] and seen['ergodis'][i] != {a}:
                found.add('check-differs')
            if check['exit'] == 0 and i < len(expected) and expected[i] not in ('unknown', a):
                found.add('check-wrong')
    return sorted(found)


# Header fields a resumed output must share with the run that resumes it.
PROTOCOL = ('schema', 'manifest_sha256', 'timeout_s', 'check_timeout_s', 'rounds', 'arms', 'dense_boundary',
            'ergodis_sha256', 'ergodis_revision', 'z3_sha256', 'families', 'reused_sha256')


def cohort(header):
    """A compare header in the shape `provenance.require_same_cohort` compares."""
    flat = {**header, 'ergodis_sha256': header['ergodis']['sha256'],
            'ergodis_revision': header['ergodis'].get('revision'), 'z3_sha256': header['z3']['sha256'],
            'reused_sha256': (header.get('reused') or {}).get('raw_sha256')}
    return {'host': header['host'], 'protocol': {k: flat.get(k) for k in PROTOCOL}}


def compare(args):
    """Interleaved Ergodis and Z3 runs over a pinned manifest (resumable). With
    `--dense-boundary`, Ergodis writes its dense certificates into a temporary
    directory that is removed when the run ends."""
    dense = tempfile.TemporaryDirectory(prefix='smtlib-z3-dense-') if args.dense_boundary \
        else contextlib.nullcontext()
    with dense as dense_dir:
        compare_into(args, dense_dir)


def recorded_z3(args, manifest_sha256, files):
    """The header and file rows of the comparison whose Z3 rounds `--reuse-z3`
    copies, refused unless it ran the same manifest, limits, rounds and arms and
    holds every selected file with all its rounds."""
    head, rows, _ = load_compare(args.reuse_z3, args.root)
    if head.get('reused'):
        raise SystemExit(f'{args.reuse_z3} copies its Z3 rounds from {head["reused"]["file"]}; reuse that recording')
    same = {'manifest_sha256': manifest_sha256, 'timeout_s': args.timeout_s,
            'check_timeout_s': args.check_timeout_s, 'rounds': args.rounds, 'arms': list(ARMS)}
    differs = [k for k, v in same.items() if head.get(k) != v]
    if head.get('schema') != SCHEMAS[-1] or differs:
        raise SystemExit(f'{args.reuse_z3} is not a {SCHEMAS[-1]} comparison with the same '
                         f'{", ".join(differs) or "schema"}')
    missing = [f['path'] for f in files if f['path'] not in rows or len(rows[f['path']]['rounds']) !=
               (args.rounds if rows[f['path']]['checks'] else 0)]
    if missing:
        raise SystemExit(f'{args.reuse_z3} lacks {len(missing)} selected files or rounds, first {missing[0]}')
    return head, rows


def compare_into(args, dense_dir):
    manifest_bytes = args.manifest.read_bytes()
    families = sorted(set(args.family or ()))
    files = [f for f in json.loads(manifest_bytes)['files'] if not families or family(f['path']) in families]
    if families and {family(f['path']) for f in files} != set(families):
        raise SystemExit(f'families not in the manifest: {sorted(set(families) - {family(f["path"]) for f in files})}')
    if (args.z3 is None) == (args.reuse_z3 is None):
        raise SystemExit('give exactly one of --z3 and --reuse-z3')
    reused_head, reused_rows = recorded_z3(args, hashlib.sha256(manifest_bytes).hexdigest(), files) \
        if args.reuse_z3 else (None, None)
    host = machine_record(args.cpu)
    harness = {'cpus': pin_harness(host), 'started': time.strftime('%Y-%m-%dT%H:%M:%S%z'),
               'scripts': script_hashes(__file__)}
    header = {
        'schema': SCHEMAS[-1], 'manifest': args.manifest.name,
        'manifest_sha256': hashlib.sha256(manifest_bytes).hexdigest(), 'files': len(files),
        'timeout_s': args.timeout_s, 'check_timeout_s': args.check_timeout_s, 'rounds': args.rounds,
        'host': host, 'harness': harness,
        'ergodis': {**solver_identity(args.ergodis, ['--version']), 'revision': args.ergodis_revision},
        'z3': reused_head['z3'] if reused_head else solver_identity(args.z3, ['--version']),
        'arms': list(ARMS), 'dense_boundary': args.dense_boundary, 'families': families or None,
        'boundary': {
            'ergodis.ns': f'solve_ns of `smt --no-check --check-time`: {ergodis_clock(args.dense_boundary)}',
            'ergodis.emit_ns': 'writing and flushing the dense certificate bytes, when the executable '
                               'reports it; the dense boundary is ns + emit_ns',
            'ergodis.check_ns': 'in-process certificate checking of a separate checked run',
            'z3proof.ns': f'Z3 with proofs on; {Z3_CLOCK}; the clock rankings use',
            'z3proof.print_ns': 'from sending (get-proof) or (get-model) to reading the echo after '
                                'its text: text output and pipe transfer, under its own time limit',
            'z3.ns': f'Z3 at its default options, without proofs, a reference; {Z3_CLOCK}',
            'wall_ns': 'process launch to exit, diagnostic only',
            'maxrss_kib': 'peak resident memory of the solver process, from GNU time',
            'limit': 'wall limit per process from launch, extended by any proof or model printing; '
                     'Ergodis also gets it as --timeout, and an answer counts only when Ergodis '
                     'exits, or Z3 gives its last answer, within it'}}
    if reused_head:
        header['reused'] = {
            'arms': [a for a in ARMS if a != 'ergodis'], 'file': args.reuse_z3.name,
            'raw_sha256': hashlib.sha256(args.reuse_z3.read_bytes()).hexdigest(),
            'ergodis_revision': reused_head['ergodis'].get('revision'), 'host': reused_head['host'],
            'started': reused_head['harness'].get('started'),
            'note': 'only the Ergodis arm and its checked run were measured in this run; each round\'s '
                    'Z3 samples are copied from the same file and round of the recorded comparison'}
    rows = {}
    if args.output.exists() and args.output.stat().st_size:
        old, rows, _ = load_compare(args.output, args.root)
        if old['schema'] != SCHEMAS[-1]:
            raise SystemExit(f'{args.output}: first-format and second-format outputs are summary-only; '
                             'choose a new output')
        try:
            require_same_cohort(cohort(header), cohort(old), protocol_fields=PROTOCOL,
                                host_fields=tuple(host))
        except ValueError as e:
            raise SystemExit(f'{args.output}: {e}; choose a new output')
    findings = 0
    with args.output.open('a') as out:
        if args.output.stat().st_size == 0:
            out.write(json.dumps(header) + '\n')
        elif rows:
            out.write(json.dumps({'kind': 'resume', 'harness': harness}) + '\n')
            print(f'resumed: {len(rows)} finished files kept', flush=True)
        for index, f in enumerate(files):
            if f['path'] in rows:
                continue
            path = locate(f, args.root)
            cmds = split_commands(read_pinned(f, args.root))
            checks = sum(1 for c in cmds if CHECK.fullmatch(c))
            row = {'path': f['path'], 'family': family(f['path']), 'sha256': f['sha256'],
                   'expected': f['expected'], 'checks': checks, 'rounds': []}
            for r in range(args.rounds if checks else 0):
                k = (index + r) % len(ARMS)
                order = ('ergodis',) if reused_rows else ARMS[k:] + ARMS[:k]
                sample = {'order': list(order), 'load_1m': os.getloadavg()[0]}
                for arm in order:
                    sample[arm] = ergodis_sample(args.ergodis, args.cpu, path, args.timeout_s, args.gnu_time,
                                                 dense_dir=dense_dir) if arm == 'ergodis' else z3_sample(args.z3, args.cpu, cmds, args.timeout_s,
                                                           args.gnu_time, proofs=arm == 'z3proof')
                if reused_rows:
                    recorded = reused_rows[f['path']]['rounds'][r]
                    sample.update({arm: recorded[arm] for arm in ARMS if arm != 'ergodis'})
                    sample['reused_order'] = recorded['order']
                row['rounds'].append(sample)
            if needs_check(row):
                row['check'] = ergodis_sample(args.ergodis, args.cpu, path, args.check_timeout_s,
                                              args.gnu_time, checked=True)
            row['findings'] = findings_of(row)
            out.write(json.dumps(row) + '\n')
            out.flush()
            first = row['rounds'][0] if row['rounds'] else None
            shown = [(outcome(first[w], f['expected'], checks, args.timeout_s, w == 'ergodis'), first[w]['ns'])
                     for w in ARMS] if first else [('no-check-sat', None)] * len(ARMS)
            print('  '.join(f'{o:8} {fmt_ms(ns):>10}' for o, ns in shown) +
                  f'  {" ".join(row["findings"]) or "-":12} {f["path"][-60:]}', flush=True)
            if row['findings']:
                findings += 1
                if args.stop_on_finding:
                    raise SystemExit(f'stopped: {row["findings"]} on {f["path"]}')
    print(f'{findings} new files with findings')


def solve_clock(rec):
    """The clock rankings use: Ergodis's solve to the in-memory answer, or Z3's
    check-sat; seconds, or None."""
    return rec['ns'] / 1e9 if rec.get('ns') is not None else None


def dense_clock(rec):
    """Ergodis's solve plus dense certificate output, or Z3's check-sat plus its
    printed proof or model; seconds, or None when either part is missing."""
    extra = rec.get('emit_ns', rec.get('print_ns'))
    return (rec['ns'] + extra) / 1e9 if rec.get('ns') is not None and extra is not None else None


def per_file(row, who, limit_s, check_limit_s, clock=solve_clock):
    """A solver's result for one file over its rounds.

    `status` is `decided` when most rounds solved it and, for Ergodis, the checked
    run accepted the same answers; `unconfirmed` when most rounds solved it but
    the checked run did not confirm them; else the most common round outcome.
    `s` is the median of the solved rounds' `clock` times, `range` their spread,
    and `par2` is `s` when decided and twice the limit otherwise. A solved round
    without a `clock` time leaves the file undecided for that clock.
    """
    checks, expected = row['checks'], row['expected']
    outcomes = [outcome(r[who], expected, checks, limit_s, who == 'ergodis') for r in row['rounds']]
    outcomes = [o if o != 'solved' or clock(r[who]) is not None else 'untimed'
                for r, o in zip(row['rounds'], outcomes)]
    solved = [clock(r[who]) for r, o in zip(row['rounds'], outcomes) if o == 'solved']
    status = Counter(outcomes).most_common(1)[0][0] if outcomes else 'no-check-sat'
    if 2 * len(solved) > len(outcomes):
        status = 'decided'
        if who == 'ergodis':
            check = row.get('check')
            answers = {decided_answers(r[who], checks) for r, o in zip(row['rounds'], outcomes) if o == 'solved'}
            ok = check is not None and outcome(check, expected, checks, check_limit_s, True) == 'solved' \
                and answers == {decided_answers(check, checks)}
            status = 'decided' if ok else 'unconfirmed'
    s = statistics.median(solved) if status == 'decided' else None
    return {'status': status, 's': s, 'range': (min(solved), max(solved)) if s is not None else None,
            'par2': s if s is not None else 2 * limit_s,
            'unstable': 0 < len(solved) < len(outcomes)}


def splice_interim(path, rows, interim, root=None):
    """Replace the file rows of the comparison at `path` with those of an `interim`
    output made with `--reuse-z3` from it, each marked `interim`. Returns the
    interim header, or None without `interim`."""
    if interim is None:
        return None
    head, new, _ = load_compare(interim, root)
    reused = head.get('reused') or {}
    if reused.get('raw_sha256') != hashlib.sha256(path.read_bytes()).hexdigest():
        raise SystemExit(f'{interim} does not reuse the Z3 rounds of {path}')
    unknown = sorted(set(new) - set(rows))
    if unknown:
        raise SystemExit(f'{interim} holds files {path} does not, first {unknown[0]}')
    families = {family(p) for p in new}
    missing = sorted(p for p in rows if family(p) in families and p not in new)
    if missing:
        raise SystemExit(f'{interim} leaves out {len(missing)} files of its families, first {missing[0]}')
    dense = {'emit_ns' in s['ergodis'] for r in new.values() for s in r['rounds'] if s['ergodis'].get('ns') is not None}
    if dense - {bool(head.get('dense_boundary'))}:
        raise SystemExit(f'{interim}: its rows do not match its dense_boundary setting')
    rows.update({p: {**r, 'interim': True} for p, r in new.items()})
    return head


def interim_text(head, paths):
    """One paragraph naming what an interim output re-measured, where and when."""
    loads = [s['load_1m'] for p in paths for s in p['rounds']]
    fams = sorted({family(p['path']) for p in paths})
    e = head['ergodis']
    return (f'Interim: {len(paths)} files ({", ".join(fams)}) are from {head["harness"]["started"]}, '
            f'Ergodis only, revision {e.get("revision") or "unrecorded"} (sha256 {e["sha256"][:16]}), on '
            f'{host_text(head["host"])}, 1-minute load median {statistics.median(loads):.2f} '
            f'(range {min(loads):.2f} to {max(loads):.2f}); their Z3 rounds are those recorded in '
            f'{head["reused"]["file"]}. Their Ergodis clock: '
            f'{ergodis_clock(head.get("dense_boundary"))}. Every other file is from the recorded comparison.')


def summary(args):
    """Per-family coverage, time, win-loss and checking tables from a comparison."""
    header, rows, _ = load_compare(args.input, args.root)
    interim = splice_interim(args.input, rows, args.interim, args.root)
    limit, check_limit = header['timeout_s'], header['check_timeout_s']
    rows = list(rows.values())
    flagged = [(r['path'], findings_of(r)) for r in rows if findings_of(r)]
    empty = [r for r in rows if r['checks'] == 0]
    rerun = [r for r in rows if any(s['z3'].get('rerun') for s in r['rounds'])]
    rerun_paths = {r['path'] for r in rerun}
    clean = [r for r in rows if r['checks'] and not findings_of(r) and r['path'] not in rerun_paths]
    clean_paths = {r['path'] for r in clean}
    v1 = [(r, s['z3']) for r in rows for s in r['rounds'] if 'v1_error' in s['z3']]
    proofs = any('z3proof' in arms_of(r) for r in rows)
    # Rankings use Z3 with proofs on; outputs without that arm fall back to Z3's defaults.
    rival, label = ('z3proof', 'Z3 proofs') if proofs else ('z3', 'Z3')
    dense = any('emit_ns' in s['ergodis'] for r in rows for s in r['rounds'])
    groups = {}
    for row in rows:
        if row['checks']:
            groups.setdefault(family(row['path']), []).append(row)
    order = sorted(groups) + ['Total']
    groups['Total'] = [r for r in rows if r['checks']]

    def ms(values, q=None):
        if not values:
            return '-'
        v = (statistics.median(values) if q is None else quantile(values, q)) * 1e3
        return f'{v:.3f}' if v < 1 else f'{v:.2f}' if v < 100 else f'{v:.0f}'

    def ratio(pairs):
        pos = [(x, y) for x, y in pairs if x > 0 and y > 0]
        text = f'{statistics.geometric_mean([y / x for x, y in pos]):.2f}' if pos else '-'
        return text + (f' ({len(pos)} of {len(pairs)})' if pos and len(pos) < len(pairs) else '')
    cover, times, wins, checks, dense_rows = [], [], [], [], []
    for name in order:
        everything = groups[name]
        g = [r for r in everything if r['path'] in clean_paths]
        e = [per_file(r, 'ergodis', limit, check_limit) for r in g]
        z = [per_file(r, rival, limit, check_limit) for r in g]
        ed = [a['status'] == 'decided' for a in e]
        zd = [b['status'] == 'decided' for b in z]
        both = [(a, b) for a, b, x, y in zip(e, z, ed, zd) if x and y]
        ref = [per_file(r, 'z3', limit, check_limit) for r in g] if proofs else []
        cover.append([name, len(everything), sum(ed), sum(a['status'] == 'unconfirmed' for a in e),
                      sum(a['status'] == 'refused' for a in e), sum(a['status'] == 'crash' for a in e),
                      sum(zd), sum(b['status'] == 'crash' for b in z), len(both),
                      sum(x and not y for x, y in zip(ed, zd)), sum(y and not x for x, y in zip(ed, zd)),
                      sum(a['unstable'] or b['unstable'] for a, b in zip(e, z)),
                      sum(bool(findings_of(r)) for r in everything),
                      sum(r['path'] in rerun_paths and not findings_of(r) for r in everything)]
                     + ([sum(c['status'] == 'decided' for c in ref)] if proofs else []))
        es, zs = [a['s'] for a, _ in both], [b['s'] for _, b in both]
        times.append([name, len(both), ms(es), ms(es, 0.95), ms(zs), ms(zs, 0.95), ratio(list(zip(es, zs))),
                      f'{statistics.fmean(a["par2"] for a in e):.3f}' if e else '-',
                      f'{statistics.fmean(b["par2"] for b in z):.3f}' if z else '-']
                     + ([ms([c['s'] for c in ref if c['status'] == 'decided'])] if proofs else []))
        either = [faster(a, b) for a, b, x, y in zip(e, z, ed, zd) if x or y]
        wins.append([name, len(either), either.count(-1), either.count(1), either.count(0)])
        if dense:
            de = [per_file(r, 'ergodis', limit, check_limit, dense_clock) for r in g]
            dz = [per_file(r, rival, limit, check_limit, dense_clock) for r in g]
            pairs = [(a['s'], b['s']) for a, b in zip(de, dz)
                     if a['status'] == 'decided' and b['status'] == 'decided']
            dense_rows.append([name, len(pairs), ms([a for a, _ in pairs]), ms([a for a, _ in pairs], 0.95),
                               ms([b for _, b in pairs]), ms([b for _, b in pairs], 0.95)])
        checked = [(r['check'], outcome(r['check'], r['expected'], r['checks'], check_limit, True))
                   for r in g if r.get('check')]
        accepted = [c for c, o in checked if o == 'solved' and c.get('check_ns') is not None]
        rejected = sum(c.get('refusal') == 'certificate-rejected' for c, _ in checked)
        cn = [c['check_ns'] / 1e9 for c in accepted]
        ratios = [c['check_ns'] / c['ns'] for c in accepted if c['ns']]
        checks.append([name, len(checked), len(accepted), rejected, len(checked) - len(accepted) - rejected,
                       ms(cn), ms(cn, 0.95), f'{statistics.median(ratios):.2f}' if ratios else '-'])
    e_id, z_id = header['ergodis'], header['z3']
    print(f'{e_id["version"]} revision {e_id.get("revision") or "unrecorded"} '
          f'(sha256 {e_id["sha256"][:16]}); {z_id["version"]} (sha256 {z_id["sha256"][:16]}).')
    print(f'Manifest {header["manifest"]} (sha256 {header["manifest_sha256"][:16]}), {header["files"]} files, '
          f'{len(rows)} run; limit {limit:g} s; {header["rounds"]} rounds; {host_text(header["host"])}.')
    print(f'Ergodis clock: {ergodis_clock(header.get("dense_boundary"))}. ' + (
        f'{label} clock: Z3 with proofs on, {Z3_CLOCK}; Z3 at its default options is a reference only.\n'
        if proofs else f'Z3 clock: Z3 at its default options, without proofs, {Z3_CLOCK}.\n'))
    if interim:
        print(interim_text(interim, [r for r in rows if r.get('interim')]) + '\n')
    if empty:
        print(f'{len(empty)} files have no check-sat and are left out of every table.\n')
    if v1:
        changed = sum(z.get('outcome') != outcome(z, r['expected'], r['checks'], limit, False) for r, z in v1)
        print(f'{len(v1)} Z3 records are in the first output format and were brought under the current '
              f'rules: {sum(z["v1_error"] is not None for _, z in v1)} had an error line, '
              f'{sum(bool(z.get("rerun")) for _, z in v1)} could not be re-attributed with certainty, and {changed} '
              'changed outcome '
              'against the recorded one.\n')
    if rerun:
        print(f'{len(rerun)} files have first-format Z3 records the current rules cannot be applied to '
              'with certainty; they need a new comparison and are left out of every table.\n')
    print('A file counts as decided when most rounds decide it; an Ergodis answer also needs the '
          'checked run to accept the same answers, else it is unconfirmed. Files with findings, and '
          'files awaiting a Z3 rerun, are counted in their own columns only and listed at the end.\n')
    reference = ['Z3 default decided (reference)'] if proofs else []
    print(table(['Family', 'Files', 'Ergodis decided', 'Unconfirmed', 'Ergodis refused', 'Ergodis crashed',
                 f'{label} decided', f'{label} crashed', 'Both', 'Ergodis only', f'{label} only', 'Unstable',
                 'Findings', 'Z3 rerun', *reference], cover) + '\n')
    print(f'Times in milliseconds over files both decide; ratio is the geometric mean of {label} / Ergodis '
          f'(above 1: Ergodis faster). PAR-2 in seconds: the decided time, else {2 * limit:g} s.\n')
    reference = ['Z3 default median (reference)'] if proofs else []
    print(table(['Family', 'Both', 'Ergodis median', 'Ergodis 95th percentile', f'{label} median',
                 f'{label} 95th percentile', f'{label} / Ergodis', 'Ergodis PAR-2', f'{label} PAR-2',
                 *reference], times) + '\n')
    print(f'Wins and losses against {label} over files either decides. A file is tied when both decide it '
          'and the ranges of their round times overlap, since that spread is the measured noise for that '
          'file; with one round every difference counts.\n')
    print(table(['Family', 'Decided by either', 'Ergodis faster', f'{label} faster', 'Tied'], wins) + '\n')
    if dense and proofs:
        print('Dense boundary, over files both decide: Ergodis solve plus writing and flushing its dense '
              f'certificate bytes, against Z3 check-sat plus its printed proof or model. {DENSE_NOTE}.\n')
        print(table(['Family', 'Both', 'Ergodis dense median', 'Ergodis dense 95th percentile',
                     'Z3 printed median', 'Z3 printed 95th percentile'], dense_rows) + '\n')
    print('Certificate checking, one checked run per file any round decided; times in milliseconds; '
          'ratio is checking time over that run\'s solve time.\n')
    print(table(['Family', 'Checked', 'Accepted', 'Rejected', 'Not finished', 'Check median',
                 'Check 95th percentile', 'Check / solve'], checks))
    for path, found in flagged:
        print(f'FINDING {" ".join(found)}: {path}')
    for r in rerun:
        reason = next(s['z3']['rerun'] for s in r['rounds'] if s['z3'].get('rerun'))
        print(f'Z3 RERUN {reason}: {r["path"]}')
    notes = sorted({(r['path'], arm, n.splitlines()[0][:120]) for r in rows for s in r['rounds']
                    for arm in arms_of(r) if arm != 'ergodis' for n in s[arm].get('notes', [])})
    for path, arm, note in notes:
        print(f'NOTE {arm} output to inspect: {path}: {note}')


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest='cmd', required=True)
    gnu_time = shutil.which('time') or '/usr/bin/time'
    m = sub.add_parser('manifest', help='pin a sample of SMT-LIB files')
    m.add_argument('logics', nargs='+', help='extracted logic directories')
    m.add_argument('--per-logic', type=int, default=200, help='files per logic; 0 takes all')
    m.add_argument('--per-family', type=int, default=0,
                   help='files per family within each logic, overriding --per-logic; 0 is off')
    m.add_argument('--seed', type=int, default=0)
    m.add_argument('--root', type=Path, required=True,
                   help='root of the SMT-LIB release; paths are stored relative to it')
    m.add_argument('--archive', type=Path,
                   help='release archive the logic directory was extracted from; hashed and recorded')
    m.add_argument('--release-name', default=RELEASE_NAME, help=f'release name (default: {RELEASE_NAME})')
    m.add_argument('--zenodo-record', type=int, default=ZENODO_RECORD,
                   help=f'Zenodo record of the release (default: {ZENODO_RECORD})')
    m.add_argument('--output', type=Path, required=True)
    r = sub.add_parser('run', help='run one solver over a manifest (resumable)')
    r.add_argument('--manifest', type=Path, required=True)
    r.add_argument('--root', type=Path, help='directory that relative manifest paths start from')
    r.add_argument('--solver', choices=sorted(SOLVERS), required=True)
    r.add_argument('--exe', required=True)
    r.add_argument('--cpu', type=int, required=True)
    r.add_argument('--timeout-s', type=float, default=60.0)
    r.add_argument('--gnu-time', default=gnu_time, help='GNU time executable, for peak memory')
    r.add_argument('--output', type=Path, required=True, help='JSON Lines; existing rows are skipped')
    c = sub.add_parser('compare', help='interleaved Ergodis and Z3 runs over a manifest (resumable)')
    c.add_argument('--manifest', type=Path, required=True)
    c.add_argument('--root', type=Path, help='directory that relative manifest paths start from')
    c.add_argument('--ergodis', required=True, help='the ergodis executable')
    c.add_argument('--ergodis-revision', help='source revision the executable was built from')
    c.add_argument('--z3', help='the z3 executable; give it or --reuse-z3')
    c.add_argument('--reuse-z3', type=Path,
                   help='a recorded comparison over the same manifest, limits and rounds whose Z3 samples '
                        'are copied instead of running Z3; only Ergodis is measured')
    c.add_argument('--family', action='append',
                   help='run only the files of this family (repeatable)')
    c.add_argument('--cpu', type=int, required=True, help='CPU whose hyperthread sibling is idle')
    c.add_argument('--timeout-s', type=float, default=10.0, help='wall limit per process')
    c.add_argument('--check-timeout-s', type=float, default=20.0,
                   help='wall limit of the checked Ergodis run, which solves again before checking')
    c.add_argument('--rounds', type=int, default=3)
    c.add_argument('--gnu-time', default=gnu_time, help='GNU time executable, for peak memory')
    c.add_argument('--dense-boundary', action='store_true',
                   help='have Ergodis write its dense certificates (--dense-out) into a temporary '
                        'directory removed afterwards; they are written after the solve clock and '
                        'timed as emit_ns')
    c.add_argument('--keep-going', dest='stop_on_finding', action='store_false',
                   help='record wrong answers, disagreements and rejected certificates and continue')
    c.add_argument('--output', type=Path, required=True, help='JSON Lines; finished files are skipped')
    s = sub.add_parser('summary', help='tables from a compare output')
    s.add_argument('input', type=Path)
    s.add_argument('--root', type=Path, help='directory that relative manifest paths start from')
    s.add_argument('--interim', type=Path,
                   help='a compare output made with --reuse-z3 from the input, whose files replace its rows')
    args = ap.parse_args()
    {'manifest': manifest, 'run': run, 'compare': compare, 'summary': summary}[args.cmd](args)


if __name__ == '__main__':
    main()
