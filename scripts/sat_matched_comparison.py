#!/usr/bin/env python3
"""Compare Ergodis with Kissat, CaDiCaL and CryptoMiniSat on structured SAT inputs.

The inputs are the parity and clique instances that the core examples
`xor_certificate` and `vlsat_clique_certificate` decide, drawn from two public
repositories at pinned revisions: SAT-benchmarks and sat-shortcut-challenge.
`manifest` finds them by running both examples over every CNF file of the two
checkouts, checks each answer and certificate, and pins the file hashes, the
declared status from each collection's `expected.tsv` and the acquisition
recipe. Gate-family inputs (miters, chessboards, SHA-256) are outside this
comparison and are excluded by name. The same formula published in several
collections is kept once (see `DEDUPE_RULE`). Because the cohort is the set
of inputs these examples decide, decided counts and PAR-2 describe that
selection, not a neutral suite.

`refusals` scans the collections the manifest's kept and duplicate rows come
from, untimed, and lists every other distinct formula there with the reason
the examples refuse it: neither decides it, it is a gate-family input, or it
is over their input limit. It uses the same scan and dedupe rule as
`manifest` and leaves out formulas the manifest lists; an example deciding a
file the manifest does not list is a finding and stops the scan.

Every arm reads one normalized copy of each input, written when the input is
materialized: the header and the same clauses in the same order, one clause
per line, comments dropped. Its SHA-256 is pinned in the manifest. Some
solvers reject clauses split across lines, which DIMACS allows.

`compare` runs four arms per input and round, one solver process at a time
pinned to one CPU, rotating their order, each with the same wall limit from
launch. The harness runs on the other CPUs. A solver that times out on an
input is not run on it again in later rounds.

- Ergodis: the example for the input's structure with
  `--include-input-loading`. Its clock is a wall-clock interval measured
  inside the example process, from before the CNF file read to the complete
  certificate in memory: reading, parsing, recognition and certificate
  construction. Process start, checking and JSON output are outside it. There
  is no dense SAT certificate form; the clock stops before JSON output, and
  published rows say so. Each distinct certificate is checked once after the
  rounds, untimed: parity UNSAT certificates by the core verifier
  (`verify_parity`, through the example's `--check`), parity SAT assignments
  clause by clause in this script, and clique certificates replayed by
  `python/check_vlsat2_prefix.replay_clique`.
- Kissat, CaDiCaL and CryptoMiniSat at their default options, with their own
  output. The clock is the process CPU time each solver reports for itself,
  from process start, so including loading and parsing: Kissat's
  `process-time`, CaDiCaL's `total process time since initialization` and
  CryptoMiniSat's `Total time (this thread)`. All three print it to 10 ms. A
  reading of 0.00 s is below the baseline's clock resolution: the file gives
  no ratio and is ranked only as a baseline win, when Ergodis's fastest
  round exceeds the baseline's upper bound (5 ms when every round reads
  0.00 s); in PAR-2 such a reading enters as 0. A solve without a readable
  time is a finding.
  Every satisfying assignment is checked clause by clause.

Process wall time from launch to exit is recorded for every arm as a
diagnostic. Every answer is compared with the declared status and with the
other arms; a wrong answer, a disagreement, an unstable answer, a rejected
model or certificate, a solve without its clock reading, malformed Ergodis
output, or an Ergodis run that does not decide a manifest input is a finding,
and a finding stops the run unless `--keep-going` is given.

A pair's status over its rounds lands in one coverage column, by precedence:
crash, refused, timeout (any round timed out; solved rounds stay as
diagnostics), untimed, then decided (every round solved; for Ergodis, every
certificate accepted). Refused, crashed and untimed pairs are counted in
their own column and left out of the ranking and PAR-2 for that baseline.

With `--reuse-baselines RECORDED`, `compare` runs only the Ergodis arm and
copies each round's baseline samples from the same input and round of a
recorded comparison over the same manifest, limit and rounds; `--family`
limits the run to some collections. The header names the recorded output and
its SHA-256. `summary --interim` (and the page and published-time scripts that
read a comparison) reads such an output over the recorded comparison: its
inputs replace the recorded ones, marked `interim`.

`proofs` reads a finished comparison and reproduces every Kissat and CaDiCaL
UNSAT answer once more, untimed and on any CPU, writing a DRAT proof that the
pinned `drat-trim` checks; a rejected proof is a finding. CryptoMiniSat writes
FRAT proofs, and the pinned package set has no FRAT checker (no `frat-rs` or
`cake_lpr`), so its UNSAT answers are checked for agreement only.

`resolve` reads a finished comparison and re-measures, on the same host and
CPU, every pair both decide whose median baseline reading is 0.00 s, below
the baselines' printed resolution. Each round runs the solver on the file and
on a one-clause input, in alternating order, each launched directly on the
measured CPU (no `taskset` or GNU time process in between). The clock is the
solver process's CPU time, user plus system, from the kernel's resource
record of the exited process at microsecond resolution: it covers program
loading, dynamic linking, parsing, solving and exit. The one-clause input
gives the solver's startup floor on the same terms. These times are reported
in their own table beside Ergodis's in-process interval, without a ratio:
one is process CPU time from launch, the other a wall-clock interval inside
a running process. They stay out of the ranking and the family ratios. An
answer that differs from the comparison's, a rejected model, a timeout of
the file or the floor run, or a floor run that does not answer SAT is a
finding.

`summary` turns a comparison into per-family tables (decided counts, medians,
geometric-mean ratios, PAR-2, faster and tied) in Markdown and, with `--json`,
as a JSON document for evidence and page data. With `--resolve` it adds the
re-measured table, refusing a `resolve` output from another comparison or
host. With `--refusals` it adds the site tally (`TALLY_RULES`): one entry per
distinct formula in the scanned collections, each kept formula against its
fastest baseline and each refused one as refused, refusing a scan of another
manifest.
"""

import argparse
from collections import Counter
import hashlib
import json
import lzma
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'python'))
sys.path.insert(0, str(Path(__file__).resolve().parent))

from provenance import machine_record, public_path, require_same_cohort  # noqa: E402
from comparison_harness import (  # noqa: E402
    OUTCOMES, faster, fmt_ms, host_text, pin_harness, quantile, run_captured, script_hashes, solver_identity,
    spawn_measured, table)
from check_vlsat2_prefix import replay_clique  # noqa: E402

SCHEMA = 'sat-compare.v1'
MANIFEST_SCHEMA = 'sat-manifest.v1'
ARMS = ('ergodis', 'kissat', 'cadical', 'cryptominisat')
BASELINES = ARMS[1:]
EXAMPLES = {'parity': 'xor_certificate', 'clique': 'vlsat_clique_certificate'}
# The examples' input byte limit (`ParityLimits::default().input_bytes`,
# `coloring::MAX_BYTES`): larger inputs are refused before they are read.
INPUT_LIMIT = 64 << 20
LABEL = 'no dense form; clock stops before JSON output'
BELOW_RESOLUTION = ("below the baseline's clock resolution: it reads 0.00 s, under 5 ms, so the file gives "
                    "no ratio and is ranked only as a baseline win when Ergodis's fastest round exceeds the "
                    "baseline's upper bound (5 ms when every round reads 0.00 s); it enters the PAR-2 as 0")
ERGODIS_CLOCK = ('wall-clock interval inside the example process from before the CNF file read to the '
                 'complete certificate in memory (reading, parsing, recognition, certificate construction); '
                 'process start, the untimed certificate check afterwards and JSON output are outside it; '
                 f'{LABEL}')
BASELINE_CLOCK_TEXT = ("process CPU time each solver reports for itself, from process start, so including "
                       "loading and parsing; printed to 10 ms")
CHECKS = ('each distinct certificate checked once after the rounds, untimed: parity UNSAT checked by the core '
          'verifier (verify_parity); parity SAT assignments checked clause by clause; clique certificates '
          'replayed by replay_clique')
COHORT = ('The cohort is the set of inputs the two Ergodis examples decide, so decided counts and PAR-2 '
          'describe this selection, not a neutral suite.')
DEDUPE_RULE = ('one row per formula, identified by its variable count and its multiset of clauses with the '
               'literals of each clause sorted; the row kept is the first in this order: '
               'sat-shortcut-challenge, then SATLIB collections (satlib-*), then the other SAT-benchmarks '
               'collections, then SAT-benchmarks competition-suites re-publications, each by path')
# Pair statuses left out of the ranking and PAR-2, in their own column.
EXCLUDED = ('refused', 'crash', 'untimed')
SELF_TIME = {
    # Kissat puts a rounded duration such as `2s` before the seconds from one second on.
    'kissat': re.compile(r'^c process-time:.*?([0-9]+\.[0-9]+) seconds\s*$', re.M),
    'cadical': re.compile(r'^c total process time since initialization:\s+([0-9.]+)\s+seconds', re.M),
    'cryptominisat': re.compile(r'^c Total time \(this thread\)\s*:\s*([0-9.]+)', re.M),
}
BASELINE_CLOCK = {
    'kissat': 'process-time as Kissat reports it: process CPU time from start, parsing included',
    'cadical': 'total process time since initialization as CaDiCaL reports it, parsing included',
    'cryptominisat': 'Total time (this thread) as CryptoMiniSat reports it, parsing included',
}
# Proof formats: Kissat and CaDiCaL write DRAT that drat-trim checks.
PROOF = {
    'kissat': lambda exe, cnf, proof: [exe, '--no-binary', '-q', cnf, proof],
    'cadical': lambda exe, cnf, proof: [exe, '--binary=false', '-q', cnf, proof],
}
# Gate-family inputs, matched by name. The two public examples do not decide them.
GATE_FAMILY = re.compile(r'(^|/)(cec[_-]|chessboard|sha256|.*miter)', re.I)
REFUSALS = ('not a direct block-structured coloring encoding', 'no coloring-clique obstruction found')
REFUSALS_SCHEMA = 'sat-refusals.v1'
REFUSAL_REASONS = {
    'refused': ('both examples ran and neither decided it; `examples` records how each run ended, an explicit '
                'refusal (the input not recognised or over the workspace capacity), a timeout or a crash'),
    'gate-family': ('a gate-family input (miter, chessboard, SHA-256): both examples ran and neither decided '
                    'it. Ergodis routes that are not yet public decide some such inputs, but this comparison '
                    'runs only the two public examples, so it counts as refused'),
    'input-limit': "larger than the examples' input limit, so they refuse it before reading it",
}
REFUSALS_NOTE = ('Files are deduplicated by the manifest rule, and a formula the manifest already lists, kept or '
                 'duplicate, is left out, as is a file the manifest excludes by name. `examples` records each '
                 'example run on the kept file. Nothing here is timed; the baselines are not run.')
# Per-collection counts of a `refusals` scan: files scanned, files the manifest
# lists, files it excludes by name, other files of a formula the manifest
# lists, refused distinct formulas kept in this collection, and refused files
# repeating one kept elsewhere.
COLLECTION_COUNTS = ('files', 'manifest_files', 'excluded_files', 'manifest_formula_files', 'refused_formulas',
                     'repeated_files')
CAPACITY = 'exceeded its workspace capacity'
# The `resolve` startup floor: one satisfiable clause.
FLOOR_CNF = b'p cnf 1 1\n1 0\n'
RESOLVE_CLOCK = ("process CPU time (user plus system) of the solver process from the kernel's resource record, "
                 'microsecond resolution; the solver is launched directly on the measured CPU, so the time covers '
                 'program loading, dynamic linking, parsing, solving and exit')
RESOLVE_FLOOR = ('the same measurement on a one-clause satisfiable input (p cnf 1 1, clause 1), alternated with '
                 'the file each round: the startup floor')
RESOLVE_ABOVE = ('per file, the median over rounds of the file run minus the floor run of the same round')
RESOLVE_NOTE = ('Most of each solver time here is process startup, shown by the startup floor column, rather '
                'than solving, so treat these times with caution. The Ergodis column is its in-process '
                'wall-clock interval and the solver columns are process CPU time from launch: they measure '
                'different intervals, so no ratio is given and these files stay out of the ranking and the '
                'family ratios')
TALLY_RULES = {
    'count': ('Each distinct formula counts once, against the fastest baseline that decided it: win, level, '
              'loss, or only when no baseline decided it.'),
    'self_reported': ("When the fastest baseline's own reading is above 0.00 s, the formula is ranked on the "
                      "comparison's clocks by the shared rule: a tie when the round ranges overlap, the "
                      "baseline's range widened by half its 10 ms print resolution."),
    'process_wall': ("When the fastest baseline's own reading is 0.00 s, below its clock resolution, the formula is "
                     'ranked by process wall time from launch to exit against the decided baseline whose process '
                     'finished first, by the same round-range overlap rule. The rule also applies when another '
                     'baseline reads 0.01 s or more. The baseline is chosen by its median process wall time while '
                     'the rule compares round ranges, so another decided baseline could rank a formula better for '
                     'the baselines; {alternatives}. The Ergodis process also checks its certificate and writes '
                     'JSON output, so this ranking can only favour the baselines.'),
    'refused': ('Every other distinct formula in the collections the inputs come from counts as refused, whatever '
                'the baselines would take. {undecided} Gate-family inputs count here because the two public '
                'examples do not decide them, even where an Ergodis route that is not yet public does. Files '
                'over the examples\' input limit would count here too.'),
}
# Host fields a `resolve` run must share with the comparison it re-measures.
RESOLVE_HOST = ('host_id', 'cpu_model')
RESOLVE_CPU = ('cpu', 'governor', 'max_khz', 'boost')


# ----------------------------------------------------------------------------- inputs

def read_cnf(path, limit=INPUT_LIMIT):
    """The CNF bytes of a plain or xz-compressed file, or None past `limit` bytes."""
    path = Path(path)
    if path.name.endswith('.xz'):
        out = bytearray()
        with lzma.open(path, 'rb') as stream:
            while block := stream.read(1 << 20):
                out += block
                if len(out) > limit:
                    return None
        return bytes(out)
    if path.stat().st_size > limit:
        return None
    return path.read_bytes()


def cnf_name(path):
    """A CNF file's name without `.xz`."""
    name = Path(path).name
    return name[:-3] if name.endswith('.xz') else name


def parse_cnf(data):
    """The header dimensions and clauses of DIMACS CNF bytes, checked against the header."""
    variables = declared = None
    clauses, clause = [], []
    for line in data.split(b'\n'):
        s = line.strip()
        if not s or s[:1] in (b'c', b'%'):
            continue
        if s[:1] == b'p':
            fields = s.split()
            if variables is not None or len(fields) != 4 or fields[1] != b'cnf':
                raise ValueError('bad DIMACS header')
            variables, declared = int(fields[2]), int(fields[3])
            continue
        if variables is None:
            raise ValueError('clause before DIMACS header')
        for word in s.split():
            literal = int(word)
            if literal == 0:
                clauses.append(clause)
                clause = []
            elif abs(literal) > variables:
                raise ValueError('literal outside the declared variables')
            else:
                clause.append(literal)
    if variables is None or clause or len(clauses) != declared:
        raise ValueError('DIMACS clause count differs from its header')
    return variables, clauses


def normalized(parsed):
    """A parsed CNF written back as DIMACS: its header, then the same clauses in the
    same order, one per line."""
    variables, clauses = parsed
    lines = [f'p cnf {variables} {len(clauses)}'] + [' '.join([*map(str, c), '0']) for c in clauses]
    return ('\n'.join(lines) + '\n').encode()


def formula_key(parsed):
    """SHA-256 identifying a formula up to clause order and literal order within
    clauses: its variable count and sorted multiset of sorted clauses."""
    variables, clauses = parsed
    digest = hashlib.sha256(f'{variables}\n'.encode())
    for clause in sorted(tuple(sorted(c)) for c in clauses):
        digest.update((' '.join(map(str, clause)) + '\n').encode())
    return digest.hexdigest()


def precedence(source, rel):
    """Order of preference among rows with the same formula (`DEDUPE_RULE`)."""
    if source == 'sat-shortcut-challenge':
        rank = 0
    elif Path(rel).parts[2].startswith('satlib-'):
        rank = 1
    elif Path(rel).parts[1] == 'competition-suites':
        rank = 3
    else:
        rank = 2
    return rank, rel


def check_model(parsed, literals):
    """Whether a set of true literals satisfies every clause of a parsed CNF, with
    no variable assigned both ways. Unmentioned variables may take either value."""
    variables, clauses = parsed
    true = set(literals)
    if any(-l in true for l in true) or any(abs(l) > variables or l == 0 for l in true):
        return False
    return all(any(l in true for l in c) for c in clauses)


def model_literals(stdout):
    """The literals of a solver's `v` lines."""
    out = []
    for line in stdout.splitlines():
        if line.startswith('v'):
            out.extend(int(w) for w in line[1:].split() if w != '0')
    return out


def parity_literals(certificate):
    """The literals of a parity certificate's satisfying assignment."""
    words = certificate['witness']['Sat']['assignment']
    n = certificate['variables']
    return [(v + 1) if (words[v // 64] >> (v % 64)) & 1 else -(v + 1) for v in range(n)]


def declared_statuses(collection_dir):
    """A collection's `expected.tsv`: CNF file stem to SAT or UNSAT."""
    path = Path(collection_dir) / 'expected.tsv'
    out = {}
    if path.exists():
        for line in path.read_text().splitlines():
            fields = line.split('\t')
            if len(fields) >= 2 and fields[1] in ('SAT', 'UNSAT'):
                out[stem(fields[0])] = fields[1]
    return out


def stem(name):
    for suffix in ('.xz', '.cnf', '.aig', '.anf', '.xcnf'):
        if name.endswith(suffix):
            name = name[:-len(suffix)]
    return name


def git_revision(root):
    return subprocess.run(['git', '-C', str(root), 'rev-parse', 'HEAD'], capture_output=True,
                          text=True).stdout.strip() or None


def https_url(root):
    """The public HTTPS address of a checkout's `origin`, from its local configuration."""
    url = subprocess.run(['git', '-C', str(root), 'remote', 'get-url', 'origin'], capture_output=True,
                         text=True).stdout.strip()
    url = re.sub(r'^git@([^:]+):', r'https://\1/', url)
    return url[:-4] if url.endswith('.git') else url


def candidates(sources):
    """(source name, path relative to its root, collection directory, declared-status
    directory, family) of every CNF file in the two checkouts. sat-shortcut-challenge
    comes first, so its files win over SAT-benchmarks copies of the same bytes;
    its declared status comes from the SAT-benchmarks collection of that tier."""
    shortcut, benchmarks = sources['sat-shortcut-challenge'], sources['SAT-benchmarks']
    for path in sorted((shortcut / 'instances').rglob('*.cnf')):
        tier = path.parent.name
        family = f'shortcut-{tier}-{path.name.split("_")[0]}'
        status_dir = benchmarks / 'benchmarks' / 'competition-suites' / f'sat-shortcut-challenge-{tier}'
        yield 'sat-shortcut-challenge', path.relative_to(shortcut).as_posix(), status_dir, family
    for path in sorted((benchmarks / 'benchmarks').rglob('*.cnf*')):
        if not (path.name.endswith('.cnf') or path.name.endswith('.cnf.xz')):
            continue
        rel = path.relative_to(benchmarks)
        collection = benchmarks / Path(*rel.parts[:3])
        yield 'SAT-benchmarks', rel.as_posix(), collection, rel.parts[2]


def collection_of(source, rel):
    """The collection directory of a candidate file, relative to its source root:
    `instances/<tier>` in sat-shortcut-challenge, `benchmarks/<area>/<name>` in
    SAT-benchmarks."""
    parts = Path(rel).parts
    return '/'.join(parts[:2] if source == 'sat-shortcut-challenge' else parts[:3])


def decide(examples, cnf, limit_s, gnu_time, runs=None):
    """The example that decides a CNF file and its run, or None. Each example
    run's outcome is recorded in `runs` when it is given."""
    for kind, exe in examples.items():
        rec = ergodis_sample(exe, kind, cnf, limit_s, gnu_time, None)
        if runs is not None:
            runs[kind] = {k: rec[k] for k in ('outcome', 'refusal', 'error', 'exit', 'killed')
                          if rec.get(k) is not None}
        if rec['outcome'] == 'solved':
            return kind, rec
    return None


def scan(sources, examples, limit_s, gnu_time, cnf, within=None):
    """Run both examples on every CNF file of the checkouts, or only on those in
    the (source, collection) pairs of `within`. Yields (source, path, status
    directory, family, bytes, decision, runs): the bytes are None past the input
    limit, where the examples are not run, the decision is `decide`'s and the
    runs are each example's outcome. Each file's bytes are written to `cnf` for
    the examples."""
    for source, rel, status_dir, family in candidates(sources):
        if within is not None and (source, collection_of(source, rel)) not in within:
            continue
        data = read_cnf(sources[source] / rel)
        if data is None:
            yield source, rel, status_dir, family, None, None, {}
            continue
        cnf.write_bytes(data)
        runs = {}
        yield source, rel, status_dir, family, data, decide(examples, cnf, limit_s, gnu_time, runs), runs


def first_per_formula(rows):
    """Rows with a `formula_sha256` split by `DEDUPE_RULE`: the first of each
    formula in precedence order, and each later row with the first it repeats."""
    kept, later = {}, []
    for row in sorted(rows, key=lambda r: precedence(r['source'], r['path'])):
        first = kept.setdefault(row['formula_sha256'], row)
        if first is not row:
            later.append((row, first))
    return list(kept.values()), later


def manifest(args):
    """Find the inputs the examples decide, check them on the normalized copy that
    every arm reads, keep one row per formula and pin the hashes."""
    sources = {'SAT-benchmarks': args.sat_benchmarks.resolve(),
               'sat-shortcut-challenge': args.shortcut.resolve()}
    examples = {'parity': args.xor, 'clique': args.clique}
    found, excluded = [], []
    too_large = scanned = 0
    statuses = {}
    with tempfile.TemporaryDirectory(dir=os.environ.get('XDG_RUNTIME_DIR')) as work:
        work = Path(work)
        cnf = work / 'input.cnf'
        for source, rel, status_dir, family, data, decided, _ in scan(sources, examples, args.limit_s,
                                                                      args.gnu_time, cnf):
            scanned += 1
            if data is None:
                too_large += 1
                continue
            if decided is None:
                continue
            if GATE_FAMILY.search(rel):
                excluded.append({'source': source, 'path': rel, 'reason': 'gate family, decided by a separate tool'})
                continue
            parsed = parse_cnf(data)
            plain = normalized(parsed)
            cnf.write_bytes(plain)
            decided = decide(examples, cnf, args.limit_s, args.gnu_time)
            if decided is None:
                raise SystemExit(f'{rel}: the normalized copy is not decided')
            kind, rec = decided
            if rec.get('native_ns') is None:
                excluded.append({'source': source, 'path': rel, 'reason': 'the example reports no native interval'})
                continue
            certificate, raw = rec['_certificate']
            rejected = check_certificate(examples[kind], kind, cnf, parsed, certificate, raw, work,
                                         args.gnu_time, args.limit_s)
            if rejected:
                raise SystemExit(f'{rel}: certificate rejected: {rejected}')
            if status_dir not in statuses:
                statuses[status_dir] = declared_statuses(status_dir)
            declared = statuses[status_dir].get(stem(cnf_name(rel)))
            if declared is None:
                raise SystemExit(f'{rel}: no declared status in {public_path(status_dir)}/expected.tsv')
            if rec['answer'] != declared:
                raise SystemExit(f'{rel}: Ergodis answers {rec["answer"]}, declared {declared}')
            stored = (sources[source] / rel).read_bytes()
            found.append({'source': source, 'path': rel, 'sha256': hashlib.sha256(stored).hexdigest(),
                          'bytes': len(stored), 'cnf_sha256': hashlib.sha256(data).hexdigest(),
                          'cnf_bytes': len(data), 'normalized_sha256': hashlib.sha256(plain).hexdigest(),
                          'formula_sha256': formula_key(parsed), 'variables': parsed[0],
                          'clauses': len(parsed[1]), 'family': family, 'example': kind, 'declared': declared,
                          'declared_source': f'{status_dir.relative_to(sources["SAT-benchmarks"]).as_posix()}'
                                             '/expected.tsv'})
            print(f'{kind:7} {declared:6} {source}:{rel}', flush=True)
    rows, later = first_per_formula(found)
    duplicates = [{'source': row['source'], 'path': row['path'], 'family': row['family'],
                   'same_formula_as': f'{first["source"]}:{first["path"]}',
                   'identical_bytes': row['cnf_sha256'] == first['cnf_sha256']} for row, first in later]
    rows.sort(key=lambda r: (r['source'] != 'sat-shortcut-challenge', r['path']))
    recipe = []
    revisions = {}
    for name, root in sources.items():
        revision = git_revision(root)
        revisions[name] = {'url': https_url(root), 'revision': revision}
        recipe.append(f'git clone {revisions[name]["url"]} {name} && git -C {name} checkout {revision}')
    document = {
        'schema': MANIFEST_SCHEMA,
        'description': ('Parity and clique inputs that the core examples xor_certificate and '
                        'vlsat_clique_certificate decide with a checked certificate. ' + COHORT),
        'sources': revisions, 'acquisition': recipe,
        'paths': 'relative to the root of the named source checkout; .xz files are decompressed before '
                 'solving, and cnf_sha256 is the hash of the decompressed bytes',
        'normalized': 'every arm reads the normalized copy: the header and the same clauses in the same '
                      'order, one clause per line, comments dropped; normalized_sha256 is its hash',
        'dedupe_rule': DEDUPE_RULE,
        'scan': {'examples': {k: {'exe': Path(v).name, 'sha256': hashlib.sha256(Path(v).read_bytes()).hexdigest()}
                              for k, v in examples.items()},
                 'revision': args.ergodis_revision, 'files_scanned': scanned,
                 'files_over_input_limit': too_large, 'limit_s': args.limit_s},
        'excluded': excluded, 'duplicates': duplicates, 'files': rows}
    args.output.write_text(json.dumps(document, indent=1) + '\n')
    print(f'{len(rows)} files pinned, {len(excluded)} excluded, {len(duplicates)} duplicates')


def manifest_collections(document):
    """The (source, collection) pairs of a manifest's kept and duplicate rows."""
    return sorted({(r['source'], collection_of(r['source'], r['path']))
                   for r in document['files'] + document['duplicates']})


def refusals(args):
    """List every distinct formula in the manifest's collections that neither
    example decides, untimed, with the reason it is refused."""
    manifest_bytes = args.manifest.read_bytes()
    document = json.loads(manifest_bytes)
    if document.get('schema') != MANIFEST_SCHEMA:
        raise SystemExit(f'{args.manifest}: not a SAT manifest ({MANIFEST_SCHEMA})')
    sources = {'SAT-benchmarks': args.sat_benchmarks.resolve(),
               'sat-shortcut-challenge': args.shortcut.resolve()}
    for name, root in sources.items():
        if git_revision(root) != document['sources'][name]['revision']:
            raise SystemExit(f'{root} is not at the manifest revision {document["sources"][name]["revision"]}')
    examples = {'parity': args.xor, 'clique': args.clique}
    within = manifest_collections(document)
    pinned = {(r['source'], r['path']) for r in document['files'] + document['duplicates']}
    excluded = {(r['source'], r['path']) for r in document['excluded']}
    known = {r['formula_sha256'] for r in document['files']}
    counts = {pair: Counter() for pair in within}
    found = []
    with tempfile.TemporaryDirectory(dir=os.environ.get('XDG_RUNTIME_DIR')) as work:
        cnf = Path(work) / 'input.cnf'
        for source, rel, _, _, data, decided, runs in scan(sources, examples, args.limit_s, args.gnu_time, cnf,
                                                           set(within)):
            count = counts[(source, collection_of(source, rel))]
            count['files'] += 1
            if (source, rel) in pinned:
                count['manifest_files'] += 1
                continue
            if (source, rel) in excluded:
                count['excluded_files'] += 1
                continue
            if decided is not None:
                raise SystemExit(f'{source}:{rel}: the {decided[0]} example decides it, and the manifest '
                                 'does not list it')
            if data is None:
                reason = 'input-limit'
                data = read_cnf(sources[source] / rel, limit=float('inf'))
            else:
                reason = 'gate-family' if GATE_FAMILY.search(rel) else 'refused'
            parsed = parse_cnf(data)
            key = formula_key(parsed)
            if key in known:
                count['manifest_formula_files'] += 1
                continue
            stored = (sources[source] / rel).read_bytes()
            found.append({'source': source, 'path': rel, 'collection': collection_of(source, rel),
                          'sha256': hashlib.sha256(stored).hexdigest(), 'cnf_sha256': hashlib.sha256(data).hexdigest(),
                          'normalized_sha256': hashlib.sha256(normalized(parsed)).hexdigest(),
                          'formula_sha256': key, 'variables': parsed[0], 'clauses': len(parsed[1]),
                          'reason': reason, 'examples': runs})
            print(f'{reason:11} {source}:{rel}', flush=True)
    rows, later = first_per_formula(found)
    for row in rows:
        row['same_formula'] = [f'{r["source"]}:{r["path"]}' for r, first in later if first is row]
        counts[(row['source'], row['collection'])]['refused_formulas'] += 1
    for row, _ in later:
        counts[(row['source'], row['collection'])]['repeated_files'] += 1
    rows.sort(key=lambda r: (r['source'] != 'sat-shortcut-challenge', r['path']))
    out = {
        'schema': REFUSALS_SCHEMA,
        'description': ('Every distinct formula in the collections the structured SAT manifest draws from that '
                        'neither core example decides. ' + REFUSALS_NOTE),
        'manifest': args.manifest.name, 'manifest_sha256': hashlib.sha256(manifest_bytes).hexdigest(),
        'sources': document['sources'], 'dedupe_rule': DEDUPE_RULE, 'reasons': REFUSAL_REASONS,
        'scan': {'examples': {k: {'exe': Path(v).name, 'sha256': hashlib.sha256(Path(v).read_bytes()).hexdigest()}
                              for k, v in examples.items()},
                 'revision': args.ergodis_revision, 'limit_s': args.limit_s, 'input_limit_bytes': INPUT_LIMIT},
        'collections': [{'source': s, 'collection': c, **{k: counts[(s, c)][k] for k in COLLECTION_COUNTS}}
                        for s, c in within],
        'refused': rows}
    args.output.write_text(json.dumps(out, indent=1) + '\n')
    print(f'{len(rows)} refused formulas; '
          + ', '.join(f'{r}: {sum(x["reason"] == r for x in rows)}' for r in REFUSAL_REASONS))


def materialize(row, roots, work):
    """Write the normalized copy of a manifest file into `work`, refused when the
    source, its decompressed bytes or the normalized copy differ from the pins.
    Returns the path and the parsed CNF."""
    path = roots[row['source']] / row['path']
    stored = path.read_bytes()
    if hashlib.sha256(stored).hexdigest() != row['sha256']:
        raise SystemExit(f'input changed: {row["source"]}:{row["path"]}')
    data = read_cnf(path)
    if data is None or hashlib.sha256(data).hexdigest() != row['cnf_sha256']:
        raise SystemExit(f'decompressed input differs: {row["path"]}')
    parsed = parse_cnf(data)
    plain = normalized(parsed)
    if hashlib.sha256(plain).hexdigest() != row['normalized_sha256']:
        raise SystemExit(f'normalized input differs: {row["path"]}')
    target = work / cnf_name(row['path'])
    target.write_bytes(plain)
    return target, parsed


# ----------------------------------------------------------------------------- arms

def classify(rec, answer, limit_s):
    """`solved`, `timeout`, `refused` or `crash` for one solver process."""
    if rec['killed'] or rec['wall_ns'] > limit_s * 1e9:
        return 'timeout'
    if answer is not None:
        return 'solved'
    return 'refused' if rec['exit'] in (0, 1) else 'crash'


def ergodis_sample(exe, kind, cnf, limit_s, gnu_time, cpu):
    """One Ergodis example run with its native interval, then the independent
    check of its certificate outside any clock."""
    cmd = (['taskset', '-c', str(cpu)] if cpu is not None else []) + \
        [str(exe), str(cnf), '--include-input-loading']
    rec, stdout, stderr = run_captured(cmd, limit_s, gnu_time, text=False)
    err = stderr.decode(errors='replace')
    out = {'exit': rec['exit'], 'killed': rec['killed'], 'wall_ns': rec['wall_ns'], 'cpu_ms': rec['cpu_ms'],
           'maxrss_kib': rec['maxrss_kib'], 'answer': None, 'native_ns': None}
    certificate = None
    if rec['exit'] == 0 and not rec['killed']:
        try:
            if stdout.lstrip()[:1] == b'{':
                certificate = json.loads(stdout)
                if kind == 'parity':
                    diagnostic = json.loads(err.splitlines()[0])
                    out['native_ns'] = diagnostic.get('elapsed_ns')
                    witness = certificate.get('witness')
                    if not isinstance(witness, dict) or len(witness) != 1 or \
                            next(iter(witness)) not in ('Sat', 'Unsat'):
                        raise ValueError('certificate without a Sat or Unsat witness')
                    out['answer'] = 'SAT' if 'Sat' in witness else 'UNSAT'
                else:
                    out['native_ns'] = certificate.pop('elapsed_ns', None)
                    out['answer'] = 'UNSAT' if certificate.get('status') == 'unsat' else None
            elif kind == 'clique' and stdout and stdout.strip() != b'null':
                out['answer'] = 'UNSAT'  # dense mapped certificate, no reported interval
        except (ValueError, IndexError, AttributeError) as e:
            certificate, out['answer'], out['native_ns'] = None, None, None
            out['malformed'] = f'{type(e).__name__}: {e}'[:300]
    if CAPACITY in err:
        out['refusal'] = 'capacity'
    elif any(r in err for r in REFUSALS) or stdout.strip() == b'null':
        out['refusal'] = 'not recognised'
    elif rec['exit'] not in (0,) and not rec['killed']:
        out['error'] = err.strip().splitlines()[-1][:300] if err.strip() else None
    out['outcome'] = classify(rec, out['answer'], limit_s)
    if out['outcome'] == 'solved':
        canonical = json.dumps(certificate, sort_keys=True).encode() if certificate is not None else stdout
        out['certificate_sha256'] = hashlib.sha256(canonical).hexdigest()
        out['_certificate'] = (certificate, stdout)
    return out


def check_certificate(exe, kind, cnf, parsed, certificate, raw, work, gnu_time, limit_s):
    """Check an Ergodis certificate; None when it is accepted, else the reason.
    Parity certificates go through the example's own `--check` (the core
    verifier `verify_parity`), and satisfying parity assignments are also
    checked clause by clause here; clique certificates are replayed by the
    independent `replay_clique`."""
    try:
        if kind == 'parity':
            path = work / 'certificate.json'
            path.write_bytes(raw)
            rec, stdout, stderr = run_captured([str(exe), str(cnf), '--check', str(path)], limit_s, gnu_time)
            if rec['exit'] != 0 or stdout.strip() != 'verified':
                return f'verify_parity rejected it: {stderr.strip()[-200:]}'
            if 'Sat' in certificate['witness'] and not check_model(parsed, parity_literals(certificate)):
                return 'the assignment does not satisfy the CNF'
            return None
        if certificate is not None:
            replay_clique(cnf, certificate)
            return None
        path = work / 'certificate.dense'
        path.write_bytes(raw)
        rec, stdout, stderr = run_captured([str(exe), str(cnf), '--check', str(path)], limit_s, gnu_time)
        if rec['exit'] != 0 or json.loads(stdout).get('verdict') != 'UNSAT':
            return f'the dense clique checker rejected it: {stderr.strip()[-200:]}'
        return None
    except SystemExit as e:
        return str(e)
    except (ValueError, KeyError, json.JSONDecodeError) as e:
        return f'{type(e).__name__}: {e}'


def answer_of(stdout, exit_code):
    """SAT, UNSAT or None from a DIMACS solver's `s` line and exit code."""
    status = None
    for line in stdout.splitlines():
        if line.startswith('s '):
            status = line[2:].strip()
    if status == 'SATISFIABLE' and exit_code == 10:
        return 'SAT'
    if status == 'UNSATISFIABLE' and exit_code == 20:
        return 'UNSAT'
    return None


def self_time(arm, stdout):
    """A baseline's self-reported time: (seconds, resolution in seconds, text), or None."""
    m = SELF_TIME[arm].findall(stdout)
    if not m:
        return None
    text = m[-1]
    decimals = len(text.split('.', 1)[1]) if '.' in text else 0
    return float(text), 10.0 ** -decimals, text


def baseline_sample(arm, exe, cnf, parsed, limit_s, gnu_time, cpu):
    """One baseline run: its answer, self-reported time and process usage, and a
    check of any model it prints."""
    cmd = ['taskset', '-c', str(cpu), str(exe), str(cnf)]
    rec, stdout, stderr = run_captured(cmd, limit_s, gnu_time)
    answer = answer_of(stdout, rec['exit']) if not rec['killed'] else None
    reported = self_time(arm, stdout)
    out = {'exit': rec['exit'], 'killed': rec['killed'], 'wall_ns': rec['wall_ns'], 'cpu_ms': rec['cpu_ms'],
           'maxrss_kib': rec['maxrss_kib'], 'answer': answer,
           'self_s': reported[0] if reported else None,
           'self_resolution_s': reported[1] if reported else None,
           'outcome': classify(rec, answer, limit_s)}
    if answer is None and not rec['killed'] and rec['exit'] not in (0, 10, 20):
        # A signal is a crash; another exit code is the solver refusing the input.
        out['outcome'] = 'crash' if rec['exit'] < 0 else 'refused'
        out['error'] = (stderr.strip().splitlines() or [''])[-1][:300]
    if answer == 'SAT':
        out['model_checked'] = check_model(parsed, model_literals(stdout))
    return out


def proof_sample(arm, exe, drat_trim, cnf, limit_s, check_limit_s, gnu_time, cpu, work):
    """Reproduce an UNSAT answer once with a DRAT proof and check it with drat-trim."""
    proof = work / f'{arm}.drat'
    try:
        rec, stdout, _ = run_captured(['taskset', '-c', str(cpu), *PROOF[arm](str(exe), str(cnf), str(proof))],
                                      limit_s, gnu_time)
        if rec['killed'] or answer_of(stdout, rec['exit']) != 'UNSAT':
            return {'status': 'not reproduced', 'wall_ns': rec['wall_ns']}
        size = proof.stat().st_size
        check, out, _ = run_captured(['taskset', '-c', str(cpu), str(drat_trim), str(cnf), str(proof),
                                      '-t', str(int(check_limit_s))], check_limit_s + 5, gnu_time)
        verified = any(l.strip() == 's VERIFIED' for l in out.splitlines())
        rejected = any(l.strip() == 's NOT VERIFIED' for l in out.splitlines())
        status = 'verified' if verified else 'rejected' if rejected else 'unchecked'
        return {'status': status, 'proof_bytes': size, 'proof_wall_ns': rec['wall_ns'],
                'check_wall_ns': check['wall_ns'], 'check_killed': check['killed']}
    finally:
        proof.unlink(missing_ok=True)


# ----------------------------------------------------------------------------- findings

def findings_of(row):
    """Wrong answers, disagreements, unstable answers, rejected models and
    certificates, solves without a clock reading, malformed Ergodis output and
    Ergodis runs that did not decide a manifest input."""
    found = set()
    seen = {arm: set() for arm in ARMS}
    for sample in row['rounds']:
        for arm in ARMS:
            rec = sample.get(arm)
            if not rec or rec.get('skipped'):
                continue
            if rec['answer'] is not None:
                seen[arm].add(rec['answer'])
                if rec['answer'] != row['declared']:
                    found.add(f'{arm}-wrong')
            if rec.get('model_checked') is False:
                found.add(f'{arm}-model-rejected')
            if arm == 'ergodis' and rec['outcome'] != 'solved':
                found.add('ergodis-undecided')
            if rec.get('malformed'):
                found.add(f'{arm}-malformed-output')
            clock = rec.get('native_ns') if arm == 'ergodis' else rec.get('self_s')
            if rec['outcome'] == 'solved' and clock is None:
                found.add(f'{arm}-untimed')
    for arm in ARMS:
        if len(seen[arm]) > 1:
            found.add(f'{arm}-unstable-answer')
    if len(set().union(*seen.values())) > 1:
        found.add('disagree')
    for check in row.get('certificates', {}).values():
        if check is not None:
            found.add('ergodis-certificate-rejected')
    return sorted(found)


# ----------------------------------------------------------------------------- compare

PROTOCOL = ('schema', 'manifest_sha256', 'families', 'timeout_s', 'rounds', 'arms',
            'ergodis_revision', 'executables', 'reused_sha256')


def cohort(header):
    flat = {**header, 'executables': {k: v['sha256'] for k, v in header['executables'].items()},
            'reused_sha256': (header.get('reused') or {}).get('raw_sha256')}
    return {'host': header['host'], 'protocol': {k: flat.get(k) for k in PROTOCOL}}


def read_records(path):
    """The JSON records of a comparison output, refusing a torn last line."""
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
                                 'remove that line and rerun, which redoes that input')
            raise SystemExit(f'{path}: line {i + 1} is not JSON')
    if not records or records[0].get('schema') != SCHEMA:
        raise SystemExit(f'{path}: not a SAT comparison output ({SCHEMA})')
    return records[0], {r['path']: r for r in records[1:] if 'rounds' in r}


def formula_stem(path):
    """A manifest path's file name without its `.cnf` and `.xz` suffixes."""
    return path.rsplit('/', 1)[-1].removesuffix('.xz').removesuffix('.cnf')


def splice_interim(path, rows, interim, only=None):
    """Replace the input rows of the comparison at `path` with those of an
    `interim` output made with `--reuse-baselines` from it, each marked
    `interim`. The interim run must cover every input of its families; `only`,
    manifest paths or file names without suffixes, splices just those of its
    inputs and keeps the recorded rows of the rest. Returns the interim header,
    or None without `interim`."""
    if interim is None:
        if only:
            raise SystemExit('--interim-only needs --interim')
        return None
    head, new = read_records(interim)
    if (head.get('reused') or {}).get('raw_sha256') != hashlib.sha256(path.read_bytes()).hexdigest():
        raise SystemExit(f'{interim} does not reuse the baseline rounds of {path}')
    unknown = sorted(set(new) - set(rows))
    if unknown:
        raise SystemExit(f'{interim} holds inputs {path} does not, first {unknown[0]}')
    families = {r['family'] for r in new.values()}
    missing = sorted(p for p, r in rows.items() if r['family'] in families and p not in new)
    if missing:
        raise SystemExit(f'{interim} leaves out {len(missing)} inputs of its families, first {missing[0]}')
    if only:
        chosen = {p for p in new if p in only or formula_stem(p) in only}
        named = {n for n in only if any(n in (p, formula_stem(p)) for p in new)}
        if set(only) - named:
            raise SystemExit(f'{interim} holds no input named {sorted(set(only) - named)[0]}')
        new = {p: r for p, r in new.items() if p in chosen}
    rows.update({p: {**r, 'interim': True} for p, r in new.items()})
    return head


def interim_record(head, rows, raw):
    """What an interim output re-measured: its file and SHA-256, the examples'
    revision, host, start time, load over its rounds, collections and inputs,
    and the recorded comparison its baseline rounds come from."""
    loads = [s['load_1m'] for r in rows for s in r['rounds']]
    return {'file': raw.name, 'sha256': hashlib.sha256(raw.read_bytes()).hexdigest(),
            'ergodis_revision': head['ergodis_revision'],
            'executables': {k: head['executables'][k]['sha256'] for k in EXAMPLES},
            'started': head['harness']['started'], 'host': host_text(head['host']),
            'cpu': head['host']['measured_cpu']['cpu'],
            'load_1m': {'median': statistics.median(loads), 'min': min(loads), 'max': max(loads)},
            'families': sorted({r['family'] for r in rows}), 'files': sorted(r['path'] for r in rows),
            'reused': {k: head['reused'][k] for k in ('file', 'raw_sha256', 'ergodis_revision', 'started')}}


def recorded_baselines(args, manifest_sha256, files):
    """The header and input rows of the comparison whose baseline rounds
    `--reuse-baselines` copies, refused unless it ran the same manifest, limit,
    rounds and arms and holds every selected input."""
    head, rows = read_records(args.reuse_baselines)
    if head.get('reused'):
        raise SystemExit(f'{args.reuse_baselines} copies its baseline rounds from {head["reused"]["file"]}; '
                         'reuse that recording')
    same = {'manifest_sha256': manifest_sha256, 'timeout_s': args.timeout_s, 'rounds': args.rounds,
            'arms': list(ARMS)}
    differs = [k for k, v in same.items() if head.get(k) != v]
    if differs:
        raise SystemExit(f'{args.reuse_baselines} differs in {", ".join(differs)}')
    missing = [f['path'] for f in files if f['path'] not in rows or len(rows[f['path']]['rounds']) != args.rounds]
    if missing:
        raise SystemExit(f'{args.reuse_baselines} lacks {len(missing)} selected inputs or rounds, first {missing[0]}')
    return head, rows


def order_of(index, round_index):
    k = (index + round_index) % len(ARMS)
    return ARMS[k:] + ARMS[:k]


def run_input(index, f, args, exes, cnf, parsed, work, reused=None):
    """All rounds of one input: rotated arm order, a timed-out pair not repeated,
    every distinct Ergodis certificate checked once after the rounds."""
    row = {'path': f['path'], 'source': f['source'], 'family': f['family'], 'example': f['example'],
           'cnf_sha256': f['cnf_sha256'], 'normalized_sha256': f['normalized_sha256'],
           'declared': f['declared'], 'rounds': []}
    stopped = set()
    certificates = {}
    for r in range(args.rounds):
        recorded = reused[f['path']]['rounds'][r] if reused else None
        sample = {'order': ['ergodis'] if reused else list(order_of(index, r)), 'load_1m': os.getloadavg()[0]}
        for arm in sample['order']:
            if arm in stopped:
                sample[arm] = {'skipped': 'timed out in an earlier round'}
                continue
            if arm == 'ergodis':
                rec = ergodis_sample(exes[f['example']], f['example'], cnf, args.timeout_s, args.gnu_time,
                                     args.cpu)
                kept = rec.pop('_certificate', None)
                if kept is not None:
                    certificates.setdefault(rec['certificate_sha256'], kept)
            else:
                rec = baseline_sample(arm, exes[arm], cnf, parsed, args.timeout_s, args.gnu_time, args.cpu)
            if rec['outcome'] == 'timeout':
                stopped.add(arm)
            sample[arm] = rec
        if recorded:
            sample.update({arm: recorded[arm] for arm in BASELINES})
            sample['reused_order'] = recorded['order']
        row['rounds'].append(sample)
    row['certificates'] = {digest: check_certificate(exes[f['example']], f['example'], cnf, parsed, cert, raw,
                                                     work, args.gnu_time, args.timeout_s)
                           for digest, (cert, raw) in certificates.items()}
    row['findings'] = findings_of(row)
    return row


def compare(args):
    """Interleaved Ergodis and baseline runs over a pinned manifest (resumable)."""
    manifest_bytes = args.manifest.read_bytes()
    document = json.loads(manifest_bytes)
    if document.get('schema') != MANIFEST_SCHEMA:
        raise SystemExit(f'{args.manifest}: not a SAT manifest ({MANIFEST_SCHEMA})')
    families = sorted(set(args.family or ()))
    files = [f for f in document['files'] if not families or f['family'] in families]
    if families and {f['family'] for f in files} != set(families):
        raise SystemExit(f'families not in the manifest: {sorted(set(families) - {f["family"] for f in files})}')
    roots = {'SAT-benchmarks': args.sat_benchmarks, 'sat-shortcut-challenge': args.shortcut}
    exes = {'parity': args.xor, 'clique': args.clique, 'kissat': args.kissat, 'cadical': args.cadical,
            'cryptominisat': args.cryptominisat}
    host = machine_record(args.cpu)
    harness = {'cpus': pin_harness(host), 'started': time.strftime('%Y-%m-%dT%H:%M:%S%z'),
               'scripts': script_hashes(__file__, ROOT / 'python' / 'check_vlsat2_prefix.py'),
               'load_1m': os.getloadavg()[0]}
    given = [a for a in BASELINES if getattr(args, a) is not None]
    if (args.reuse_baselines is None) != (len(given) == len(BASELINES)) or (args.reuse_baselines and given):
        raise SystemExit('give either --reuse-baselines or all of --kissat, --cadical and --cryptominisat')
    reused_head, reused_rows = recorded_baselines(args, hashlib.sha256(manifest_bytes).hexdigest(), files) \
        if args.reuse_baselines else (None, None)
    identities = {'parity': solver_identity(args.xor, ['--help']),
                  'clique': solver_identity(args.clique, ['--help'])}
    for kind in EXAMPLES:
        identities[kind]['version'] = None  # the examples print usage, not a version
    if reused_head:
        identities.update({arm: reused_head['executables'][arm] for arm in BASELINES})
    else:
        identities.update({'kissat': solver_identity(args.kissat, ['--version']),
                           'cadical': solver_identity(args.cadical, ['--version']),
                           'cryptominisat': solver_identity(args.cryptominisat, ['--version'])})
        for arm in BASELINES:  # CryptoMiniSat follows its version line with its build flags
            identities[arm]['version'] = identities[arm]['version'].splitlines()[0].split()[-1]
    header = {
        'schema': SCHEMA, 'manifest': args.manifest.name,
        'manifest_sha256': hashlib.sha256(manifest_bytes).hexdigest(), 'families': families or None,
        'files': len(files), 'sources': document['sources'],
        'checkouts': {name: git_revision(root) for name, root in roots.items()},
        'timeout_s': args.timeout_s, 'rounds': args.rounds, 'arms': list(ARMS),
        'ergodis_revision': args.ergodis_revision, 'executables': identities,
        'host': host, 'harness': harness, 'label': LABEL,
        'boundary': {
            'ergodis.native_ns': ERGODIS_CLOCK,
            'ergodis.certificates': CHECKS,
            **{f'{arm}.self_s': f'{BASELINE_CLOCK[arm]}; {BASELINE_CLOCK_TEXT}' for arm in BASELINES},
            'inputs': 'every arm reads the normalized copy of each input (normalized_sha256)',
            'cohort': COHORT,
            'wall_ns': 'process launch to exit, every arm; diagnostic only',
            'maxrss_kib': 'peak resident memory of the solver process, from GNU time',
            'limit': 'wall limit per process from launch; a pair that times out is not run in later rounds'}}
    if reused_head:
        header['reused'] = {
            'arms': list(BASELINES), 'file': args.reuse_baselines.name,
            'raw_sha256': hashlib.sha256(args.reuse_baselines.read_bytes()).hexdigest(),
            'ergodis_revision': reused_head['ergodis_revision'], 'host': reused_head['host'],
            'started': reused_head['harness'].get('started'),
            'note': "only the Ergodis arm was measured in this run; each round's baseline samples are "
                    'copied from the same input and round of the recorded comparison'}
    rows = {}
    if args.output.exists() and args.output.stat().st_size:
        old, rows = read_records(args.output)
        try:
            require_same_cohort(cohort(header), cohort(old), protocol_fields=PROTOCOL,
                                host_fields=tuple(host))
        except ValueError as e:
            raise SystemExit(f'{args.output}: {e}; choose a new output')
    findings = 0
    with tempfile.TemporaryDirectory(dir=os.environ.get('XDG_RUNTIME_DIR')) as work, \
            args.output.open('a') as out:
        work = Path(work)
        if args.output.stat().st_size == 0:
            out.write(json.dumps(header) + '\n')
        elif rows:
            out.write(json.dumps({'kind': 'resume', 'harness': harness}) + '\n')
            print(f'resumed: {len(rows)} finished files kept', flush=True)
        for index, f in enumerate(files):
            if f['path'] in rows:
                continue
            cnf, parsed = materialize(f, roots, work)
            try:
                row = run_input(index, f, args, exes, cnf, parsed, work, reused=reused_rows)
            finally:
                cnf.unlink()
            out.write(json.dumps(row) + '\n')
            out.flush()
            first = row['rounds'][0]
            shown = []
            for arm in ARMS:
                rec = first[arm]
                ns = rec.get('native_ns') if arm == 'ergodis' else \
                    (rec['self_s'] * 1e9 if rec.get('self_s') is not None else None)
                shown.append(f'{rec["outcome"]:8} {fmt_ms(ns):>10}')
            print('  '.join(shown) + f'  {" ".join(row["findings"]) or "-":12} {f["path"][-60:]}', flush=True)
            if row['findings']:
                findings += 1
                if args.stop_on_finding:
                    raise SystemExit(f'stopped: {row["findings"]} on {f["path"]}')
    print(f'{findings} new files with findings')


def proofs(args):
    """DRAT proofs for the Kissat and CaDiCaL UNSAT answers of a comparison, each
    reproduced once and checked by drat-trim (resumable)."""
    header, rows = read_records(args.input)
    document = json.loads(args.manifest.read_bytes())
    if hashlib.sha256(args.manifest.read_bytes()).hexdigest() != header['manifest_sha256']:
        raise SystemExit(f'{args.manifest} is not the manifest of {args.input}')
    pinned = {f['path']: f for f in document['files']}
    roots = {'SAT-benchmarks': args.sat_benchmarks, 'sat-shortcut-challenge': args.shortcut}
    exes = {'kissat': args.kissat, 'cadical': args.cadical}
    for arm, exe in exes.items():
        if hashlib.sha256(Path(exe).resolve().read_bytes()).hexdigest() != header['executables'][arm]['sha256']:
            raise SystemExit(f'{exe} is not the {arm} executable the comparison ran')
    raw_sha256 = hashlib.sha256(args.input.read_bytes()).hexdigest()
    drat_sha256 = solver_identity(args.drat_trim, ['--help'])['sha256']
    done = set()
    if args.output.exists() and args.output.stat().st_size:
        records = [json.loads(l) for l in args.output.read_text().splitlines() if l]
        head = next((r for r in records if r.get('kind') == 'header'), None)
        if head is None or head.get('raw_sha256') != raw_sha256:
            raise SystemExit(f'{args.output} checks another comparison output; choose a new output')
        if head.get('drat_trim') != drat_sha256 or head.get('check_timeout_s') != args.check_timeout_s:
            raise SystemExit(f'{args.output} was made with another drat-trim or --check-timeout-s; '
                             'choose a new output')
        done = {(r['path'], r['arm']) for r in records if 'arm' in r}
    rejected = 0
    with tempfile.TemporaryDirectory(dir=args.work_dir) as work, args.output.open('a') as out:
        work = Path(work)
        if args.output.stat().st_size == 0:
            out.write(json.dumps({'kind': 'header', 'raw_sha256': raw_sha256,
                                  'drat_trim': drat_sha256,
                                  'check_timeout_s': args.check_timeout_s, 'solve_timeout_s': header['timeout_s'],
                                  'scripts': script_hashes(__file__)}) + '\n')
        for path, row in rows.items():
            todo = [arm for arm in PROOF if (path, arm) not in done and
                    any(s.get(arm, {}).get('answer') == 'UNSAT' for s in row['rounds'])]
            if not todo:
                continue
            cnf, _ = materialize(pinned[path], roots, work)
            try:
                for arm in todo:
                    result = proof_sample(arm, exes[arm], args.drat_trim, cnf, header['timeout_s'],
                                          args.check_timeout_s, args.gnu_time, args.cpu, work)
                    out.write(json.dumps({'path': path, 'arm': arm, **result}) + '\n')
                    out.flush()
                    print(f'{arm:8} {result["status"]:14} {path[-70:]}', flush=True)
                    if result['status'] == 'rejected':
                        rejected += 1
                        if args.stop_on_finding:
                            raise SystemExit(f'stopped: {arm} proof rejected on {path}')
            finally:
                cnf.unlink()
    print(f'{rejected} rejected proofs')


def host_differences(a, b):
    """The host and measured-CPU fields in which two host records differ."""
    return [f for f in RESOLVE_HOST if a.get(f) != b.get(f)] + \
        [f'measured_cpu.{f}' for f in RESOLVE_CPU
         if (a.get('measured_cpu') or {}).get(f) != (b.get('measured_cpu') or {}).get(f)]


def below_resolution_pairs(header, rows):
    """The (path, arm) pairs both arms decide whose median baseline reading is 0.00 s,
    the pairs the summary counts as below resolution."""
    limit = header['timeout_s']
    return [(path, arm) for path, row in rows.items() for arm in BASELINES
            if per_file(row, arm, limit)['below_resolution'] and per_file(row, 'ergodis', limit)['status'] == 'decided']


def resolve_pair(arm, exe, cnf, parsed, floor, answer, rounds, cpu, away, limit_s):
    """Alternate the file and the one-clause floor for `rounds` rounds; return the
    samples and any findings. Each file sample also keeps the solver's own
    reading, `self_s`, as a cross-check."""
    samples, findings = [], set()
    for r in range(rounds):
        sample = {}
        for which in (('file', 'floor') if r % 2 == 0 else ('floor', 'file')):
            with tempfile.TemporaryFile() as out:
                rec = spawn_measured([str(exe), str(cnf if which == 'file' else floor)], cpu, away, limit_s, out)
                out.seek(0)
                stdout = out.read().decode(errors='replace')
            got = answer_of(stdout, rec['exit']) if not rec['killed'] else None
            if rec['killed']:
                findings.add('timeout' if which == 'file' else 'floor-timeout')
            elif which == 'floor':
                if got != 'SAT':
                    findings.add('floor-not-sat')
            elif got != answer:
                findings.add('answer-differs')
            elif got == 'SAT' and not check_model(parsed, model_literals(stdout)):
                findings.add('model-rejected')
            if which == 'file':
                reported = self_time(arm, stdout)
                rec['self_s'] = reported[0] if reported else None
            sample[which] = rec
        samples.append(sample)
    return samples, sorted(findings)


def resolve(args):
    """Microsecond CPU times for the baseline pairs whose median reading is 0.00 s,
    each beside the solver's one-clause startup floor (resumable)."""
    header, rows = read_records(args.input)
    manifest_bytes = args.manifest.read_bytes()
    if hashlib.sha256(manifest_bytes).hexdigest() != header['manifest_sha256']:
        raise SystemExit(f'{args.manifest} is not the manifest of {args.input}')
    pinned = {f['path']: f for f in json.loads(manifest_bytes)['files']}
    roots = {'SAT-benchmarks': args.sat_benchmarks, 'sat-shortcut-challenge': args.shortcut}
    exes = {'kissat': args.kissat, 'cadical': args.cadical, 'cryptominisat': args.cryptominisat}
    for arm, exe in exes.items():
        data = Path(exe).resolve().read_bytes()
        if hashlib.sha256(data).hexdigest() != header['executables'][arm]['sha256']:
            raise SystemExit(f'{exe} is not the {arm} executable the comparison ran')
        if data[:4] != b'\x7fELF':
            # A wrapper script would add its interpreter's startup to the solver's CPU time.
            raise SystemExit(f'{exe} is not an ELF executable')
    host = machine_record(args.cpu)
    differs = host_differences(host, header['host'])
    if differs:
        raise SystemExit(f'this host differs from the comparison\'s in {", ".join(differs)}')
    raw_sha256 = hashlib.sha256(args.input.read_bytes()).hexdigest()
    scripts = script_hashes(__file__)
    done = set()
    if args.output.exists() and args.output.stat().st_size:
        records = [json.loads(l) for l in args.output.read_text().splitlines() if l]
        head = next((r for r in records if r.get('kind') == 'header'), None)
        if head is None or head.get('raw_sha256') != raw_sha256 or head.get('rounds') != args.rounds \
                or head.get('scripts') != scripts or host_differences(head.get('host') or {}, host):
            raise SystemExit(f'{args.output} was made from another comparison, round count, script or host; '
                             'choose a new output')
        done = {(r['path'], r['arm']) for r in records if 'arm' in r}
    away = set(pin_harness(host))
    pairs = [p for p in below_resolution_pairs(header, rows) if p not in done]
    findings = 0
    with tempfile.TemporaryDirectory(dir=os.environ.get('XDG_RUNTIME_DIR')) as work, \
            args.output.open('a') as out:
        work = Path(work)
        if args.output.stat().st_size == 0:
            out.write(json.dumps({'kind': 'header', 'raw_sha256': raw_sha256, 'rounds': args.rounds,
                                  'host': host, 'started': time.strftime('%Y-%m-%dT%H:%M:%S%z'),
                                  'load_1m': os.getloadavg()[0], 'scripts': scripts,
                                  'clock': RESOLVE_CLOCK, 'floor': RESOLVE_FLOOR}) + '\n')
        floor = work / 'floor.cnf'
        floor.write_bytes(FLOOR_CNF)
        for path in sorted({p for p, _ in pairs}):
            cnf, parsed = materialize(pinned[path], roots, work)
            answer = next(s['ergodis']['answer'] for s in rows[path]['rounds'] if 'ergodis' in s)
            try:
                for arm in (a for p, a in pairs if p == path):
                    samples, found = resolve_pair(arm, exes[arm], cnf, parsed, floor, answer, args.rounds,
                                                  args.cpu, away, header['timeout_s'])
                    out.write(json.dumps({'path': path, 'arm': arm, 'load_1m': os.getloadavg()[0],
                                          'samples': samples, 'findings': found}) + '\n')
                    out.flush()
                    cpu = statistics.median(s['file']['cpu_us'] for s in samples)
                    base = statistics.median(s['floor']['cpu_us'] for s in samples)
                    print(f'{arm:14} {cpu:8.0f} us  floor {base:8.0f} us  {" ".join(found) or "-":14} {path[-60:]}',
                          flush=True)
                    if found:
                        findings += 1
                        if args.stop_on_finding:
                            raise SystemExit(f'stopped: {found} for {arm} on {path}')
            finally:
                cnf.unlink()
    print(f'{findings} pairs with findings')


def read_resolve(path, raw, header):
    """The header and (path, arm) records of a `resolve` output, refused when it was
    made from another comparison output than `raw` or on another host than
    `header` records."""
    if path is None:
        return None, None
    records = [json.loads(l) for l in path.read_text().splitlines() if l]
    head = next((r for r in records if r.get('kind') == 'header'), None)
    if head is None or head.get('raw_sha256') != hashlib.sha256(raw.read_bytes()).hexdigest():
        raise SystemExit(f'{path} was not made from {raw}')
    differs = host_differences(head.get('host') or {}, header['host'])
    if differs:
        raise SystemExit(f'{path} was measured on another host or CPU setting ({", ".join(differs)})')
    return head, {(r['path'], r['arm']): r for r in records if 'arm' in r}


# ----------------------------------------------------------------------------- summary

def per_file(row, arm, limit_s):
    """An arm's result on one file over the rounds it ran.

    `status` takes the first that applies: `crash` or `refused` when any round
    did; `timeout` when any round timed out (the solved rounds' times stay in
    `solved_s` as diagnostics); `untimed` when a round solved without a clock
    reading; `decided` when every round solved it (for Ergodis, `rejected`
    instead when a certificate was rejected); `not run` without rounds. `s` is
    the median clock of a decided pair in seconds; `range` widens a baseline's
    spread by half its printed resolution on each side, since the reading is
    rounded. `wall_s` and `wall_range` are the median and spread of a decided
    pair's process wall times, launch to exit. `par2` is `s` when decided and
    twice the limit otherwise.
    """
    runs = [s[arm] for s in row['rounds'] if arm in s and not s[arm].get('skipped')]
    outcomes = [r['outcome'] for r in runs]
    clock = (lambda r: r['native_ns'] / 1e9 if r.get('native_ns') else None) if arm == 'ergodis' else \
        (lambda r: r.get('self_s'))
    solved = [clock(r) for r in runs if r['outcome'] == 'solved']
    times = [t for t in solved if t is not None]
    pad = 0.0 if arm == 'ergodis' else max(((r.get('self_resolution_s') or 0) / 2 for r in runs), default=0.0)
    for status in ('crash', 'refused', 'timeout'):
        if status in outcomes:
            break
    else:
        if not outcomes:
            status = 'not run'
        elif len(times) < len(solved):
            status = 'untimed'
        elif all(o == 'solved' for o in outcomes):
            status = 'decided'
            if arm == 'ergodis' and any(c is not None for c in row.get('certificates', {}).values()):
                status = 'rejected'
        else:
            status = Counter(outcomes).most_common(1)[0][0]
    s = statistics.median(times) if status == 'decided' else None
    wall = [r['wall_ns'] / 1e9 for r in runs if r['outcome'] == 'solved']
    return {'status': status, 's': s, 'solved_s': times,
            'range': (max(0.0, min(times) - pad), max(times) + pad) if s is not None else None,
            'below_resolution': s is not None and arm != 'ergodis' and s == 0,
            'wall_s': statistics.median(wall) if wall and s is not None else None,
            'wall_range': (min(wall), max(wall)) if wall and s is not None else None,
            'par2': s if s is not None else 2 * limit_s, 'rounds': len(runs)}


def rank(e, b):
    """-1 when Ergodis is faster, 1 when the baseline is, 0 for a tie, by the shared
    rule on the baseline's widened range. When both decide and the baseline
    reads 0.00 s, below its clock resolution, only a baseline win is decidable:
    1 when Ergodis's fastest round exceeds the baseline's upper bound (5 ms when
    every round reads 0.00 s), else None."""
    if e['status'] == 'decided' and b['status'] == 'decided' and b['below_resolution']:
        return 1 if faster(e, b) == 1 else None
    return faster(e, b)


TALLY_KINDS = ('win', 'only', 'level', 'loss', 'refused')


def formula_outcome(row, limit_s):
    """One formula's tally entry against the fastest baseline (`TALLY_RULES`):
    the outcome, that baseline, the clock that ranked it and both medians in
    seconds on that clock."""
    e = per_file(row, 'ergodis', limit_s)
    b = {arm: per_file(row, arm, limit_s) for arm in BASELINES}
    done = [arm for arm in BASELINES if b[arm]['status'] == 'decided']
    entry = {'source': row['source'], 'path': row['path'], 'collection': collection_of(row['source'], row['path']),
             'family': row['family']}
    if e['status'] != 'decided':
        raise ValueError(f'{row["path"]}: Ergodis did not decide a manifest input')
    if not done:
        return {**entry, 'outcome': 'only', 'baseline': None, 'clock': None, 'ergodis_s': e['s'], 'baseline_s': None}
    best = min(done, key=lambda arm: (b[arm]['s'], b[arm]['wall_s']))
    if b[best]['s'] > 0:
        return {**entry, 'outcome': OUTCOMES[rank(e, b[best])], 'baseline': best, 'clock': 'self-reported',
                'ergodis_s': e['s'], 'baseline_s': b[best]['s']}
    # The fastest reading is 0.00 s: rank by process wall against the process that finished first.
    best = min(done, key=lambda arm: b[arm]['wall_s'])
    wall = lambda x: {'status': 'decided', 'range': x['wall_range']}  # noqa: E731
    ranked = {arm: faster(wall(e), wall(b[arm])) for arm in done}
    return {**entry, 'outcome': OUTCOMES[ranked[best]], 'baseline': best,
            'clock': 'process wall', 'ergodis_s': e['wall_s'], 'baseline_s': b[best]['wall_s'],
            'other_baseline_ranks_higher': any(v > ranked[best] for v in ranked.values())}


def read_refusals(path, header):
    """The document of a `refusals` scan, refused when it was made from another
    manifest than the comparison's."""
    if path is None:
        return None
    doc = json.loads(path.read_text())
    if doc.get('schema') != REFUSALS_SCHEMA:
        raise SystemExit(f'{path}: not a refusals scan ({REFUSALS_SCHEMA})')
    if doc.get('manifest_sha256') != header['manifest_sha256']:
        raise SystemExit(f'{path} was made from another manifest than the comparison\'s')
    scanned = {kind: (doc.get('scan', {}).get('examples', {}).get(kind) or {}).get('sha256') for kind in EXAMPLES}
    ran = {kind: header['executables'][kind]['sha256'] for kind in EXAMPLES}
    if scanned != ran:
        raise SystemExit(f'{path} was scanned with other example executables than the comparison ran')
    return doc


def tally(rows, refused, limit_s):
    """The site tally: one entry per distinct formula, each kept formula against
    its fastest baseline and each refused formula as `refused`, with counts per
    collection and in total."""
    formulas = [formula_outcome(r, limit_s) for r in rows]
    run = {(f['source'], f['path']) for f in formulas}
    for r in refused['refused']:
        if (r['source'], r['path']) in run:
            raise SystemExit(f'{r["source"]}:{r["path"]} is both refused and in the comparison')
        formulas.append({'source': r['source'], 'path': r['path'], 'collection': r['collection'],
                         'outcome': 'refused', 'reason': r['reason'],
                         'examples': {k: v['outcome'] for k, v in r.get('examples', {}).items()}})
    collections = []
    for c in refused['collections']:
        mine = [f for f in formulas if (f['source'], f['collection']) == (c['source'], c['collection'])]
        collections.append({'source': c['source'], 'collection': c['collection'],
                            **{k: sum(f['outcome'] == k for f in mine) for k in TALLY_KINDS}})
    if sum(sum(c[k] for k in TALLY_KINDS) for c in collections) != len(formulas):
        raise SystemExit('a tally entry lies outside the scanned collections')
    higher = sum(bool(f.get('other_baseline_ranks_higher')) for f in formulas)
    rules = {**TALLY_RULES, 'process_wall': TALLY_RULES['process_wall'].format(
        alternatives='on this data, no formula ranks better for the baselines against another decided baseline'
        if not higher else f'on this data, {higher} would rank better for the baselines against another decided '
        'baseline')}
    explicit = all(o == 'refused' for f in formulas if f['outcome'] == 'refused' for o in f['examples'].values())
    rules['refused'] = TALLY_RULES['refused'].format(
        undecided='Both examples explicitly refuse every one they run on, with no timeout or crash.' if explicit
        else "Neither example decides them within the scan's limit: some runs refuse, time out or crash.")
    return {'rules': rules, 'counts': {k: sum(f['outcome'] == k for f in formulas) for k in TALLY_KINDS},
            'clocks': dict(Counter(f['clock'] for f in formulas if f.get('clock'))),
            'collections': collections, 'formulas': formulas}


def ms(values, q=None):
    if not values:
        return '-'
    v = (statistics.median(values) if q is None else quantile(values, q)) * 1e3
    return f'{v:.3f}' if v < 1 else f'{v:.2f}' if v < 100 else f'{v:.0f}'


def geometric_ratio(pairs):
    """Geometric mean of baseline / Ergodis over pairs with a nonzero baseline reading,
    and how many pairs that is."""
    usable = [(e, b) for e, b in pairs if e > 0 and b > 0]
    return (statistics.geometric_mean([b / e for e, b in usable]) if usable else None), len(usable)


def geomean(values):
    """The geometric mean of `values`, or None when there are none."""
    return statistics.geometric_mean(values) if values else None


def unsat_answers(row, arm):
    return any(r.get(arm, {}).get('answer') == 'UNSAT' for r in row['rounds'])


def resolved_family(g, e, b, arm, resolved):
    """A family's re-measured below-resolution pairs for one baseline: medians in
    microseconds over the per-file medians, and the pairs without a record."""
    low = [(r, x) for r, x, y in zip(g, e, b)
           if x['status'] == 'decided' and y['status'] == 'decided' and y['below_resolution']]
    recs = [(x, resolved[(r['path'], arm)]) for r, x in low if (r['path'], arm) in resolved]
    cpu = [statistics.median(s['file']['cpu_us'] for s in rec['samples']) for _, rec in recs]
    floor = [statistics.median(s['floor']['cpu_us'] for s in rec['samples']) for _, rec in recs]
    above = [statistics.median(s['file']['cpu_us'] - s['floor']['cpu_us'] for s in rec['samples'])
             for _, rec in recs]
    med = lambda v: statistics.median(v) if v else None  # noqa: E731
    return {'files': len(recs), 'missing': len(low) - len(recs),
            'ergodis_median_us': med([x['s'] * 1e6 for x, _ in recs]),
            'cpu_median_us': med(cpu), 'floor_median_us': med(floor), 'above_floor_median_us': med(above)}


def summarize(header, rows, checked_proofs=None, resolved=None, refused=None):
    """The family tables as one JSON-ready document; `checked_proofs` adds the
    drat-trim results of a `proofs` output, `resolved` the re-measured
    below-resolution pairs of a `resolve` output and `refused`, a `refusals`
    scan, the per-formula site tally."""
    limit = header['timeout_s']
    rows = list(rows)
    groups = {}
    for row in rows:
        groups.setdefault(row['family'], []).append(row)
    order = sorted(groups) + ['Total']
    groups['Total'] = rows
    families = []
    for name in order:
        g = groups[name]
        result = {arm: [per_file(r, arm, limit) for r in g] for arm in ARMS}
        e = result['ergodis']
        decided_e = [a['s'] for a in e if a['s'] is not None]
        family = {'family': name, 'files': len(g),
                  'findings': sum(bool(r['findings']) for r in g),
                  'ergodis': {'decided': sum(a['status'] == 'decided' for a in e),
                              'median_s': statistics.median(decided_e) if decided_e else None},
                  'baselines': {}}
        for arm in BASELINES:
            # A pair the baseline refused, crashed on or left untimed is counted apart.
            kept = [(x, y) for x, y in zip(e, result[arm]) if y['status'] not in EXCLUDED]
            b = [y for _, y in kept]
            both = [(x, y) for x, y in kept if x['status'] == 'decided' and y['status'] == 'decided']
            ranked = [(x, y) for x, y in both if not y['below_resolution']]
            ratio, used = geometric_ratio([(x['s'], y['s']) for x, y in ranked])
            wall_ratio, wall_used = geometric_ratio([(x['wall_s'], y['wall_s']) for x, y in both])
            ranked_wall_ratio, ranked_wall_used = geometric_ratio([(x['wall_s'], y['wall_s']) for x, y in ranked])
            either = [rank(x, y) for x, y in kept if x['status'] == 'decided' or y['status'] == 'decided']
            family['baselines'][arm] = {
                'decided': sum(y['status'] == 'decided' for y in b),
                'timeouts': sum(y['status'] == 'timeout' for y in b),
                'excluded': len(e) - len(kept),
                'both': len(both),
                'ergodis_median_s': statistics.median([x['s'] for x, _ in both]) if both else None,
                'median_s': statistics.median([y['s'] for _, y in both]) if both else None,
                'ratio': ratio, 'ratio_files': used,
                # Over the same pairs as `ratio`, so their quotient is `ratio`.
                'ergodis_ratio_geomean_s': geomean([x['s'] for x, _ in ranked]),
                'ratio_geomean_s': geomean([y['s'] for _, y in ranked]),
                'below_resolution': len(both) - len(ranked),
                'process_wall_ratio': wall_ratio, 'process_wall_files': wall_used,
                # Launch-to-exit times over the pairs `ratio` uses.
                'ranked_process_wall_ratio': ranked_wall_ratio, 'ranked_process_wall_files': ranked_wall_used,
                'ergodis_par2_s': statistics.fmean(x['par2'] for x, _ in kept) if kept else None,
                'par2_s': statistics.fmean(y['par2'] for y in b) if b else None,
                'ergodis_faster': either.count(-1), 'baseline_faster': either.count(1), 'tied': either.count(0),
                'below_resolution_note': BELOW_RESOLUTION}
            if arm in PROOF and checked_proofs is not None:
                found = Counter(checked_proofs[(r['path'], arm)]['status'] if (r['path'], arm) in checked_proofs
                                else 'missing' for r in g if unsat_answers(r, arm))
                family['baselines'][arm]['proofs'] = dict(found)
            if resolved is not None:
                family['baselines'][arm]['resolved'] = resolved_family(g, e, result[arm], arm, resolved)
        families.append(family)
    flagged = [{'path': r['path'], 'findings': r['findings']} for r in rows if r['findings']]
    flagged += [{'path': p, 'findings': [f'{arm}-proof-rejected']}
                for (p, arm), r in sorted((checked_proofs or {}).items()) if r['status'] == 'rejected']
    flagged += [{'path': p, 'findings': [f'{arm}-resolve-{f}' for f in r['findings']]}
                for (p, arm), r in sorted((resolved or {}).items()) if r['findings']]
    notes = sorted({(arm, s[arm]['outcome'], r['path'], s[arm].get('error') or '') for r in rows
                    for s in r['rounds'] for arm in BASELINES
                    if s.get(arm, {}).get('outcome') in ('refused', 'crash')})
    missing = sorted((r['path'], arm) for r in rows for arm in PROOF
                     if checked_proofs is not None and unsat_answers(r, arm) and (r['path'], arm) not in checked_proofs)
    ids = header['executables']
    return {'schema': 'sat-compare-summary.v1', 'label': LABEL, 'cohort': COHORT, 'manifest': header['manifest'],
            'manifest_sha256': header['manifest_sha256'], 'timeout_s': limit, 'rounds': header['rounds'],
            'files_run': len(rows), 'files': header['files'], 'host': host_text(header['host']),
            'ergodis_revision': header.get('ergodis_revision'),
            'executables': {k: {'exe': v['exe'], 'sha256': v['sha256'], 'version': v.get('version')}
                            for k, v in ids.items()},
            'clocks': header['boundary'], 'families': families, 'findings': flagged,
            'notes': [{'arm': a, 'outcome': o, 'path': p, 'error': e} for a, o, p, e in notes],
            'proofs_missing': [{'path': p, 'arm': a} for p, a in missing],
            'resolve_clock': {'solver': RESOLVE_CLOCK, 'floor': RESOLVE_FLOOR, 'above_floor': RESOLVE_ABOVE,
                              'note': RESOLVE_NOTE} if resolved is not None else None,
            'tally': tally(rows, refused, limit) if refused is not None else None}


def fmt_ratio(value, used, total):
    if value is None:
        return '-'
    return f'{value:.2f}' + (f' ({used} of {total})' if used < total else '')


def baseline_ms(value, present):
    """A baseline median in milliseconds; a 0.00 s reading is shown as under 5 ms."""
    if not present:
        return '-'
    return '<5' if value == 0 else ms([value])


def read_proofs(path, raw):
    """The (path, arm) results of a `proofs` output, refused when it was made from
    another comparison output than `raw`."""
    if path is None:
        return None
    records = [json.loads(l) for l in path.read_text().splitlines() if l]
    head = next((r for r in records if r.get('kind') == 'header'), None)
    digest = hashlib.sha256(raw.read_bytes()).hexdigest()
    if head is None or head.get('raw_sha256') != digest:
        raise SystemExit(f'{path} was not made from {raw}')
    return {(r['path'], r['arm']): r for r in records if 'arm' in r}


def summary(args):
    """Per-family Markdown tables from a comparison, and its JSON form with `--json`."""
    header, rows = read_records(args.input)
    interim = splice_interim(args.input, rows, args.interim, args.interim_only)
    resolve_head, resolved = read_resolve(args.resolve, args.input, header)
    refused = read_refusals(args.refusals, header)
    doc = summarize(header, rows.values(), read_proofs(args.proofs, args.input), resolved, refused)
    raw_sha = hashlib.sha256(args.input.read_bytes()).hexdigest()
    doc['raw'] = {'file': args.input.name, 'sha256': raw_sha}
    if interim:
        doc['interim'] = interim_record(interim, [r for r in rows.values() if r.get('interim')], args.interim)
    names = {'kissat': 'Kissat', 'cadical': 'CaDiCaL', 'cryptominisat': 'CryptoMiniSat'}
    ids = doc['executables']
    print(f'Ergodis examples at revision {doc["ergodis_revision"] or "unrecorded"}; '
          + '; '.join(f'{names[a]} {ids[a]["version"]} (sha256 {ids[a]["sha256"][:16]})' for a in BASELINES) + '.')
    print(f'Manifest {doc["manifest"]} (sha256 {doc["manifest_sha256"][:16]}), {doc["files"]} files, '
          f'{doc["files_run"]} run; limit {doc["timeout_s"]:g} s; {doc["rounds"]} rounds; {doc["host"]}.')
    print(f'{COHORT}\n')
    if interim:
        i = doc['interim']
        print(f'Interim: {len(i["files"])} inputs of {", ".join(i["families"])} '
              f'({", ".join(formula_stem(f) for f in i["files"])}) are from {i["started"]}, Ergodis only, '
              f'examples at revision {i["ergodis_revision"] or "unrecorded"}, on {i["host"]}, 1-minute load median '
              f'{i["load_1m"]["median"]:.2f} (range {i["load_1m"]["min"]:.2f} to {i["load_1m"]["max"]:.2f}); their '
              f'baseline rounds are those recorded in {i["reused"]["file"]}. Every other input is from the recorded '
              'comparison.\n')
    print(f'Ergodis clock: {ERGODIS_CLOCK}. Ergodis checks: {CHECKS}. Baseline clock: {BASELINE_CLOCK_TEXT}. '
          'Process wall times are diagnostic.\n')
    print('A pair\'s status over its rounds is the first of: crashed or refused in any round, timed out in '
          'any round, solved without a clock reading (untimed), decided in every round. Refused, crashed and '
          'untimed pairs are excluded from the ranking and PAR-2 of that baseline. A pair that solves in one '
          'round and times out in a later one counts as a timeout; its solved times are kept only as '
          'diagnostics. A baseline reading of 0.00 s enters its PAR-2 as 0.\n')
    cover = []
    for f in doc['families']:
        cover.append([f['family'], f['files'], f['ergodis']['decided'],
                      *[f['baselines'][a]['decided'] for a in BASELINES],
                      *[f['baselines'][a]['timeouts'] for a in BASELINES],
                      *[f['baselines'][a]['excluded'] for a in BASELINES], f['findings']])
    print(table(['Family', 'Files', 'Ergodis decided', *[f'{names[a]} decided' for a in BASELINES],
                 *[f'{names[a]} timeouts' for a in BASELINES],
                 *[f'{names[a]} refused, crashed or untimed' for a in BASELINES], 'Findings'], cover) + '\n')
    print('Times in milliseconds over files both decide; "<5" is a baseline reading of 0.00 s. The ratio is '
          'the geometric mean of baseline / Ergodis (above 1: Ergodis faster) over files whose baseline '
          f'reading is not 0.00 s. "Below resolution" counts the files where it is: {BELOW_RESOLUTION}. The '
          'process wall ratio compares launch-to-exit times, which for Ergodis include its certificate check '
          f'and JSON output. PAR-2 in seconds over the pairs not excluded: the decided time, else '
          f'{2 * doc["timeout_s"]:g} s. Ergodis rows: {LABEL}.\n')
    for arm in BASELINES:
        lines = []
        for f in doc['families']:
            b = f['baselines'][arm]
            lines.append([f['family'], b['both'], ms([b['ergodis_median_s']] if b['both'] else []),
                          baseline_ms(b['median_s'], b['both']),
                          fmt_ratio(b['ratio'], b['ratio_files'], b['both']), b['below_resolution'],
                          f'{b["ergodis_par2_s"]:.3g}' if b['ergodis_par2_s'] is not None else '-',
                          f'{b["par2_s"]:.3g}' if b['par2_s'] is not None else '-',
                          b['ergodis_faster'], b['baseline_faster'], b['tied'], b['excluded'],
                          fmt_ratio(b['process_wall_ratio'], b['process_wall_files'], b['both'])])
        label = names[arm]
        print(f'Against {label}. A file is tied when both decide it and their round ranges overlap, the '
              'baseline range widened by half its printed resolution. A file below its clock resolution is '
              "neither faster nor tied unless Ergodis's fastest round exceeds the baseline's upper bound "
              f'(5 ms when every round reads 0.00 s), which counts for {label}.\n')
        print(table(['Family', 'Both', 'Ergodis median', f'{label} median', f'{label} / Ergodis',
                     'Below resolution', 'Ergodis PAR-2', f'{label} PAR-2', 'Ergodis faster', f'{label} faster',
                     'Tied', 'Excluded', 'Process wall ratio'], lines) + '\n')
    if args.proofs:
        doc['proofs_raw'] = {'file': args.proofs.name, 'sha256': hashlib.sha256(args.proofs.read_bytes()).hexdigest()}
        statuses = ('verified', 'rejected', 'unchecked', 'not reproduced', 'missing')
        lines = [[f['family'], names[arm], *[f['baselines'][arm].get('proofs', {}).get(k, 0) for k in statuses]]
                 for f in doc['families'] for arm in PROOF]
        print('DRAT proofs of UNSAT answers, each reproduced once untimed and checked by drat-trim; '
              '"unchecked" ran out of drat-trim\'s time limit and "missing" has no proof record.\n')
        print(table(['Family', 'Solver', 'Verified', 'Rejected', 'Unchecked', 'Not reproduced', 'Missing'],
                    lines) + '\n')
    if args.resolve:
        doc['resolve'] = {'file': args.resolve.name, 'sha256': hashlib.sha256(args.resolve.read_bytes()).hexdigest(),
                          'host': host_text(resolve_head['host']), 'rounds': resolve_head['rounds'],
                          'started': resolve_head['started'], 'load_1m': resolve_head['load_1m']}
        us = lambda v: '-' if v is None else f'{v:.0f}'  # noqa: E731
        lines = [[f['family'], names[arm], r['files'], us(r['ergodis_median_us']), us(r['cpu_median_us']),
                  us(r['floor_median_us']), us(r['above_floor_median_us']), r['missing']]
                 for f in doc['families'] for arm in BASELINES
                 for r in [f['baselines'][arm]['resolved']] if r['files'] or r['missing']]
        print('Pairs whose median baseline reading is 0.00 s, re-measured on '
              f'{doc["resolve"]["host"]} over {doc["resolve"]["rounds"]} rounds, started {doc["resolve"]["started"]}. '
              'Times in microseconds, medians over the per-file medians. '
              f'Solver: {RESOLVE_CLOCK}. Floor: {RESOLVE_FLOOR}. Above floor: {RESOLVE_ABOVE}. Ergodis: its '
              f'in-process interval from the comparison. {RESOLVE_NOTE}.\n')
        print(table(['Family', 'Solver', 'Files', 'Ergodis median', 'Solver CPU median', 'Startup floor median',
                     'Above floor median', 'Not re-measured'], lines) + '\n')
    if refused is not None:
        doc['refusals'] = {'file': args.refusals.name,
                           'sha256': hashlib.sha256(args.refusals.read_bytes()).hexdigest()}
        t = doc['tally']
        print('Site tally, one entry per distinct formula. ' + ' '.join(t['rules'].values()) + '\n')
        lines = [[f'{c["source"]}: {c["collection"]}', *[c[k] for k in TALLY_KINDS]] for c in t['collections']]
        lines.append(['Total', *[t['counts'][k] for k in TALLY_KINDS]])
        print(table(['Collection', 'Ergodis faster', 'Only Ergodis', 'Level', 'Baseline faster', 'Refused'],
                    lines) + '\n')
    for f in doc['findings']:
        print(f'FINDING {" ".join(f["findings"])}: {f["path"]}')
    for n in doc['notes']:
        print(f'NOTE {names[n["arm"]]} {n["outcome"]} {n["path"]}: {n["error"]}')
    for m in doc['proofs_missing']:
        print(f'NOTE {names[m["arm"]]} UNSAT answer without a proof record: {m["path"]}')
    if args.json:
        args.json.write_text(json.dumps(doc, indent=1) + '\n')


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest='cmd', required=True)
    gnu_time = shutil.which('time') or '/usr/bin/time'

    def sources(p):
        p.add_argument('--sat-benchmarks', type=Path, required=True, help='SAT-benchmarks checkout')
        p.add_argument('--shortcut', type=Path, required=True, help='sat-shortcut-challenge checkout')
        p.add_argument('--xor', type=Path, required=True, help='the xor_certificate example')
        p.add_argument('--clique', type=Path, required=True, help='the vlsat_clique_certificate example')
        p.add_argument('--ergodis-revision', help='core revision the examples were built from')
        p.add_argument('--gnu-time', default=gnu_time, help='GNU time executable, for peak memory')
    m = sub.add_parser('manifest', help='pin the inputs the examples decide')
    sources(m)
    m.add_argument('--limit-s', type=float, default=20.0, help='wall limit per example run while scanning')
    m.add_argument('--output', type=Path, required=True)
    f = sub.add_parser('refusals', help="list the formulas the examples refuse in the manifest's collections")
    sources(f)
    f.add_argument('--manifest', type=Path, required=True)
    f.add_argument('--limit-s', type=float, default=20.0, help='wall limit per example run while scanning')
    f.add_argument('--output', type=Path, required=True)
    c = sub.add_parser('compare', help='interleaved runs of all four arms over a manifest (resumable)')
    sources(c)
    c.add_argument('--manifest', type=Path, required=True)
    c.add_argument('--kissat', type=Path)
    c.add_argument('--cadical', type=Path)
    c.add_argument('--cryptominisat', type=Path)
    c.add_argument('--reuse-baselines', type=Path,
                   help='a recorded comparison over the same manifest, limit and rounds whose baseline samples '
                        'are copied instead of running the baselines; only Ergodis is measured')
    c.add_argument('--family', action='append',
                   help='run only this manifest family (repeatable); default: every file')
    c.add_argument('--cpu', type=int, required=True, help='CPU whose hyperthread sibling is idle')
    c.add_argument('--timeout-s', type=float, default=300.0, help='wall limit per process')
    c.add_argument('--rounds', type=int, default=3)
    c.add_argument('--keep-going', dest='stop_on_finding', action='store_false',
                   help='record findings and continue')
    c.add_argument('--output', type=Path, required=True, help='JSON Lines; finished files are skipped')
    s = sub.add_parser('summary', help='tables from a compare output')
    s.add_argument('input', type=Path)
    s.add_argument('--interim', type=Path,
                   help='a compare output made with --reuse-baselines from the input, whose inputs replace its rows')
    s.add_argument('--interim-only', action='append',
                   help='splice only this input of the interim output (manifest path or file name without '
                        'suffixes; repeatable)')
    s.add_argument('--json', type=Path, help='also write the tables as JSON here')
    s.add_argument('--proofs', type=Path, help='a `proofs` output whose results to include')
    s.add_argument('--resolve', type=Path, help='a `resolve` output whose re-measured pairs to include')
    s.add_argument('--refusals', type=Path, help='a `refusals` scan, for the per-formula site tally')
    v = sub.add_parser('resolve', help='microsecond CPU times for the baseline pairs that read 0.00 s')
    v.add_argument('input', type=Path, help='a compare output')
    v.add_argument('--manifest', type=Path, required=True)
    v.add_argument('--sat-benchmarks', type=Path, required=True)
    v.add_argument('--shortcut', type=Path, required=True)
    v.add_argument('--kissat', type=Path, required=True)
    v.add_argument('--cadical', type=Path, required=True)
    v.add_argument('--cryptominisat', type=Path, required=True)
    v.add_argument('--cpu', type=int, required=True, help='CPU whose hyperthread sibling is idle')
    v.add_argument('--rounds', type=int, default=21)
    v.add_argument('--keep-going', dest='stop_on_finding', action='store_false',
                   help='record findings and continue')
    v.add_argument('--output', type=Path, required=True, help='JSON Lines; finished pairs are skipped')
    q = sub.add_parser('proofs', help='check the Kissat and CaDiCaL UNSAT answers of a comparison with DRAT')
    q.add_argument('input', type=Path, help='a compare output')
    q.add_argument('--manifest', type=Path, required=True)
    q.add_argument('--sat-benchmarks', type=Path, required=True)
    q.add_argument('--shortcut', type=Path, required=True)
    q.add_argument('--kissat', type=Path, required=True)
    q.add_argument('--cadical', type=Path, required=True)
    q.add_argument('--drat-trim', type=Path, required=True)
    q.add_argument('--cpu', type=int, required=True)
    q.add_argument('--check-timeout-s', type=float, default=600.0, help='drat-trim time limit')
    q.add_argument('--work-dir', type=Path, required=True,
                   help='directory for the decompressed input and the proof, which can reach gigabytes')
    q.add_argument('--gnu-time', default=gnu_time, help='GNU time executable')
    q.add_argument('--keep-going', dest='stop_on_finding', action='store_false',
                   help='record rejected proofs and continue')
    q.add_argument('--output', type=Path, required=True, help='JSON Lines; finished pairs are skipped')
    args = ap.parse_args()
    {'manifest': manifest, 'refusals': refusals, 'compare': compare, 'summary': summary, 'proofs': proofs,
     'resolve': resolve}[args.cmd](args)


if __name__ == '__main__':
    main()
