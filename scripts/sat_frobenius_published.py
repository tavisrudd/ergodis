#!/usr/bin/env python3
"""Set Ergodis's structured SAT times beside Frobenius's published times.

Frobenius is not available to us, so its times are the ones published in the
SAT-benchmarks repository. Every collection README there holds Markdown tables
whose first column names an instance and whose later columns hold one
solver's time each, measured on the host the README names. Nothing here runs
Frobenius, and this is a separate comparison from the same-host one in
`sat_matched_comparison.py`: the hosts and the clocks differ.

`cells` turns every per-instance solver cell of every README into one JSON row
with the parsed time, the bound of a published timeout (`>N s`), the README's
hash and host, and the input files of that instance (matched by file stem).

`calibrate` relates the two hosts with the one solver release both use,
Kissat 4.0.4: it times the pinned Kissat here on one published cell per
collection (the instance whose published Kissat time is the median of those in
a window), checks each answer, and records the local and published times.

`match` maps each formula of the same-host comparison's manifest, kept or
duplicate, to the published Frobenius cells for it (`MATCH_RULE`), with the
published Kissat and CaDiCaL cells of the same table row. A published cell
whose instance matches files of two manifest formulas, or whose verdict
differs from the declared one, stops the match.

`summary` joins that map with the same-host comparison's records: per formula,
the published Frobenius time, Ergodis's median in-process interval on this host
and their ratio, without a host factor; per collection, medians, geometric
means and the ratio range; and the Kissat calibration as context. With `--page-out` it also writes
the web page data. None of this enters the same-host comparison's tally.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import resource
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'python'))

import comparison_harness as harness  # noqa: E402
import sat_matched_comparison as sm  # noqa: E402
from provenance import machine_record  # noqa: E402

CELLS_SCHEMA = 'published-sat-cells.v1'
MATCH_SCHEMA = 'sat-frobenius-published-cells.v1'
SUMMARY_SCHEMA = 'sat-frobenius-published.v1'
PAGE_SCHEMA = 'sat-frobenius-published-page.v1'
CALIBRATION_SCHEMA = 'sat-kissat-calibration.v1'

NOT_AVAILABLE = ('Frobenius is not available to us, so its times are the ones published in the '
                 'SAT-benchmarks repository.')
FROBENIUS_CLOCK = ('The published runner records both the process wall time, polled at 10 ms intervals, and the '
                   'time Frobenius prints for itself (time=). The READMEs do not say which they print; times down '
                   'to 0.58 ms are below what that wall clock can record, so the published figure is taken to be '
                   "Frobenius's self-reported time. What that interval covers (reading, parsing, solving) is not "
                   'documented.')
CLOCK_BIAS = ("Ergodis's interval includes reading and parsing the file, which favours Frobenius if its "
              "self-reported time excludes them; Frobenius's published times do not go below about 0.58 ms, "
              'which favours Ergodis on the smallest files. The net direction is not known.')
VERSION = 'The READMEs these cells come from do not name a Frobenius version or build.'
NEAR_ONE = ('No threshold separates the two: this host takes a median 0.82 of the published Kissat time, but '
            'individual instances range from 0.25 to 0.95, all on runs of 0.5 s or longer, and the clock '
            'difference is not known, so ratios close to one do not show which is lower on equal hardware.')
HOSTS = ('The published times come from the host each README names; the Ergodis times from the host and CPU '
         'recorded in the same-host comparison. No host factor is applied.')
RATIO = ('published Frobenius time divided by the Ergodis median, so a value above one means the Ergodis time is '
         'lower')
MATCH_RULE = ("a published cell belongs to a manifest formula when one of its instance's input files (same "
              "stem in the README's collection) is the formula's kept file or one of its duplicates; the cell "
              'compared is the one reached through the kept file or a duplicate with identical bytes, the first '
              'such path in the manifest\'s dedupe order, then by table and column; every other cell of the '
              'formula is listed')
COLUMNS = ('Frobenius on one core reading CNF input (the "Frobenius 1C" columns, without AIG, ANF or XCNF '
           'variants); Kissat 4.0.4 and CaDiCaL 3.1.0 on one core')

INSTANCE_HEADERS = {'instance', 'unsat instance', 'automaton', 'target (bits)'}
VERDICT_HEADERS = {'verdict', 'expected', 'status', 'emptiness verdict'}
SOLVER_WORDS = ('frobenius', 'cadical', 'cryptominisat', 'dense-solver', 'kissat')
NON_TIME_WORDS = ('proof', 'lrat', 'verdict')
# The single-core CNF columns compared, by solver.
COLUMN = {
    'frobenius': re.compile(r'^Frobenius 1C(?: \((?:\.cnf|\.cnf\.xz|solo|solo core 0)\))?$'),
    'kissat': re.compile(r'^Kissat 4\.0\.4(?: \((?:\.cnf|solo)\))?$'),
    'cadical': re.compile(r'^CaDiCaL 3\.1\.0(?: \((?:\.cnf|solo)\))?$'),
}
TIMEOUT = re.compile(r'^(?:T/O\s*\(\$?|)>\s*(?P<num>[0-9][0-9,]*(?:\.[0-9]+)?)\s*(?:\\text\{\s*)?'
                     r'(?P<unit>ms|s|min|h)\}?\$?\)?(?:\s*\(T/O\))?$')
TIME = re.compile(r'^(?P<gt>[>≥]\s*)?(?P<num>[0-9][0-9,]*(?:\.[0-9]+)?)\s*(?P<unit>ms|s|µs|us|min|h)$')
SCALE_MS = {'ms': 1.0, 's': 1e3, 'µs': 1e-3, 'us': 1e-3, 'min': 6e4, 'h': 3.6e6}
INPUT_SUFFIXES = ('.cnf', '.cnf.xz', '.xcnf', '.xcnf.xz', '.aig', '.aig.xz', '.anf', '.anf.xz')
HOST = re.compile(r'AMD Ryzen \d+ \w+|AMD EPYC \w+|Intel(?:\(R\))? (?:Core|Xeon)[^,*()\n]*?\b\w*\d{3,}\w*')


# ----------------------------------------------------------------------------- published cells

def clean(cell):
    """A cell without Markdown links, emphasis, code ticks and trailing notes."""
    cell = re.sub(r'\[([^\]]*)\]\([^)]*\)', r'\1', cell)
    cell = re.sub(r'<br\s*/?>.*$', '', cell)
    cell = cell.replace('**', '').replace('`', '').strip()
    cell = re.sub(r'\s*\*\([^)]*\)\*\s*$', '', cell)
    return cell.strip('*\\ ').strip()


def parse_time(text):
    """(milliseconds, is_lower_bound), or None when the cell is not a time."""
    m = TIME.match(text) or TIMEOUT.match(text)
    if not m:
        return None
    value = float(m['num'].replace(',', '')) * SCALE_MS[m['unit']]
    return value, 'gt' not in m.groupdict() or bool(m['gt'])


def resolution_ms(text):
    """The unit of the last printed digit of a timed cell, in milliseconds."""
    m = TIME.match(text)
    if not m:
        return None
    decimals = len(m['num'].partition('.')[2])
    return round(10.0 ** -decimals * SCALE_MS[m['unit']], 9)


def stem(name):
    for suffix in INPUT_SUFFIXES:
        if name.endswith(suffix):
            return name[:-len(suffix)]
    return name


def split_row(line):
    return [c.strip() for c in line.strip().strip('|').split('|')]


def tables(text):
    """(header cells, body rows) of each Markdown pipe table."""
    lines = text.splitlines()
    i = 0
    while i + 1 < len(lines):
        if lines[i].lstrip().startswith('|') and re.match(r'^\s*\|[\s:|-]+\|\s*$', lines[i + 1]):
            header = [clean(c) for c in split_row(lines[i])]
            body = []
            j = i + 2
            while j < len(lines) and lines[j].lstrip().startswith('|'):
                body.append(split_row(lines[j]))
                j += 1
            yield header, body
            i = j
        else:
            i += 1


def input_index(collection_dir, repo):
    """An instance stem to the input files of a collection, relative to the checkout."""
    index = {}
    for path in sorted(collection_dir.rglob('*')):
        if path.name.endswith(INPUT_SUFFIXES):
            index.setdefault(stem(path.name), []).append(path.relative_to(repo).as_posix())
    return index


def readme_host(text):
    """The host a README names, or None."""
    m = HOST.search(text)
    return m[0].strip() if m else None


def extract(repo):
    """Every per-instance solver cell of the checkout's collection READMEs, and per
    collection its README path, SHA-256 and named host."""
    rows, readmes, skipped = [], {}, []
    for readme in sorted((repo / 'benchmarks').glob('*/*/README.md')):
        collection = f'{readme.parent.parent.name}/{readme.parent.name}'
        data = readme.read_bytes()
        text = data.decode()
        readmes[collection] = {'path': readme.relative_to(repo).as_posix(),
                               'sha256': hashlib.sha256(data).hexdigest(), 'host': readme_host(text)}
        files = input_index(readme.parent, repo)
        for table_no, (header, body) in enumerate(tables(text)):
            if not header or header[0].lower() not in INSTANCE_HEADERS:
                continue
            verdict_col = next((k for k, h in enumerate(header) if h.lower() in VERDICT_HEADERS), None)
            solver_cols = [k for k, h in enumerate(header)
                           if any(w in h.lower() for w in SOLVER_WORDS)
                           and not any(w in h.lower() for w in NON_TIME_WORDS)]
            for cells in body:
                if len(cells) != len(header):
                    skipped.append({'collection': collection, 'table': table_no, 'row': clean(cells[0]),
                                    'cells': len(cells), 'header': len(header)})
                    continue
                instance = clean(cells[0])
                if not instance or instance.lower().startswith(('solved', 'total', 'par-2')):
                    continue
                for k in solver_cols:
                    raw = clean(cells[k])
                    parsed = parse_time(raw)
                    rows.append({
                        'collection': collection, 'table': table_no, 'column': k, 'instance': instance,
                        'verdict': clean(cells[verdict_col]) if verdict_col is not None else None,
                        'solver': header[k], 'raw': raw,
                        'ms': None if parsed is None or parsed[1] else parsed[0],
                        'timeout_ms': parsed[0] if parsed and parsed[1] else None,
                        'inputs': files.get(stem(instance), []),
                    })
    return rows, readmes, skipped


def cells(args):
    rows, readmes, skipped = extract(args.repo)
    args.output.write_text(json.dumps({'schema': CELLS_SCHEMA, 'repo_commit': sm.git_revision(args.repo),
                                       'readmes': readmes, 'cells': rows, 'skipped_rows': skipped},
                                      indent=1) + '\n')
    print(f'{len(rows)} cells, {sum(r["ms"] is not None for r in rows)} timed, '
          f'{sum(r["timeout_ms"] is not None for r in rows)} timeouts, '
          f'{sum(not r["inputs"] for r in rows)} without a matched input file; '
          f'{len(skipped)} table rows skipped because their cell count differs from the header')


# ----------------------------------------------------------------------------- host calibration

def calibration_select(cells, lo_ms, hi_ms, max_bytes, repo):
    """Per collection, the CNF instance whose published Kissat 4.0.4 time is the
    median of those inside [lo_ms, hi_ms] with a SAT or UNSAT verdict."""
    by_row = {}
    for c in cells:
        by_row.setdefault((c['collection'], c['table'], c['instance']), {})[c['solver']] = c
    candidates = {}
    for (collection, _, instance), solvers in by_row.items():
        k = solvers.get('Kissat 4.0.4')
        if not k or k['ms'] is None or not lo_ms <= k['ms'] <= hi_ms:
            continue
        verdict = (k['verdict'] or '').upper()
        if verdict not in ('SAT', 'UNSAT'):
            continue
        cnf = [p for p in k['inputs'] if p.endswith(('.cnf', '.cnf.xz')) and '/cnf' in p]
        cnf = cnf or [p for p in k['inputs'] if p.endswith(('.cnf', '.cnf.xz'))]
        if not cnf or (repo / cnf[0]).stat().st_size > max_bytes:
            continue
        f = solvers.get('Frobenius 1C')
        candidates.setdefault(collection, []).append({
            'collection': collection, 'instance': instance, 'verdict': verdict, 'input': cnf[0],
            'published_kissat_ms': k['ms'], 'published_frobenius_ms': f['ms'] if f else None,
            'published_frobenius_raw': f['raw'] if f else None})
    chosen = []
    for collection in sorted(candidates):
        rows = sorted(candidates[collection], key=lambda r: (r['published_kissat_ms'], r['instance']))
        chosen.append(rows[(len(rows) - 1) // 2])
    return chosen


def calibration_run(row, repo, kissat, cpu, timeout_s, work):
    """One fresh Kissat process on one decompressed input, pinned to `cpu`, with
    its answer checked: the model clause by clause for SAT."""
    data = sm.read_cnf(repo / row['input'], limit=1 << 40)
    path = Path(work) / 'input.cnf'
    path.write_bytes(data)
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    start = time.perf_counter_ns()
    try:
        proc = subprocess.run(['taskset', '-c', str(cpu), kissat, '-q', str(path)], capture_output=True,
                              text=True, timeout=timeout_s)
        wall_ns, code, out = time.perf_counter_ns() - start, proc.returncode, proc.stdout
    except subprocess.TimeoutExpired:
        wall_ns, code, out = time.perf_counter_ns() - start, None, ''
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    verdict = {10: 'SAT', 20: 'UNSAT'}.get(code, 'TIMEOUT' if code is None else f'EXIT{code}')
    ok = verdict == row['verdict'] and (
        verdict != 'SAT' or sm.check_model(sm.parse_cnf(data), sm.model_literals(out)))
    return {**row, 'local_verdict': verdict, 'checked': ok, 'local_wall_ms': wall_ns / 1e6,
            'local_cpu_ms': ((after.ru_utime - before.ru_utime) + (after.ru_stime - before.ru_stime)) * 1e3}


def calibrate(args):
    doc = json.loads(args.cells.read_text())
    rows = calibration_select(doc['cells'], *args.window_ms, args.max_bytes, args.repo)
    print(f'{len(rows)} instances, published Kissat total '
          f'{sum(r["published_kissat_ms"] for r in rows) / 1e3:.1f} s')
    if args.dry_run:
        for r in rows:
            print(f'  {r["collection"]:60} {r["instance"]:40} {r["published_kissat_ms"]:>10.1f} ms')
        return
    if args.output.exists():
        raise SystemExit(f'refusing to overwrite {args.output}')
    header = {'schema': CALIBRATION_SCHEMA, 'repo_commit': doc['repo_commit'], 'host': machine_record(args.cpu),
              'kissat': {'exe': args.kissat, 'sha256': hashlib.sha256(Path(args.kissat).read_bytes()).hexdigest()},
              'window_ms': list(args.window_ms), 'max_bytes': args.max_bytes, 'timeout_s': args.timeout_s,
              'trials': args.trials, 'clock': 'process wall time of one fresh Kissat process, launch to exit, '
              'input decompressed before the clock', 'started': time.strftime('%Y-%m-%dT%H:%M:%S%z')}
    with tempfile.TemporaryDirectory(dir=os.environ.get('XDG_RUNTIME_DIR')) as work, args.output.open('w') as out:
        out.write(json.dumps(header) + '\n')
        for r in rows:
            for trial in range(args.trials):
                res = calibration_run(r, args.repo, args.kissat, args.cpu, args.timeout_s, work)
                res.update(trial=trial, load_1m=os.getloadavg()[0])
                out.write(json.dumps(res) + '\n')
                out.flush()
                print(f'{r["instance"]:40} {res["local_verdict"]:8} checked={res["checked"]} '
                      f'local {res["local_wall_ms"]:10.1f} ms  published {r["published_kissat_ms"]:10.1f} ms')
    c = calibration_stats(read_calibration(args.output)[1])
    print(f'local / published Kissat time: median {c["median"]:.3f}, range {c["min"]:.3f} to {c["max"]:.3f} '
          f'over {c["runs"]} checked runs')


def read_calibration(path):
    """The header and rows of a `calibrate` output."""
    lines = [json.loads(line) for line in path.read_text().splitlines() if line]
    if not lines or lines[0].get('schema') != CALIBRATION_SCHEMA:
        raise SystemExit(f'{path}: not a Kissat calibration ({CALIBRATION_SCHEMA})')
    return lines[0], lines[1:]


def calibration_stats(rows):
    """The median and range of local / published Kissat time over checked runs."""
    ratios = [r['local_wall_ms'] / r['published_kissat_ms'] for r in rows if r['checked']]
    if not ratios:
        raise SystemExit('the calibration has no checked run')
    return {'runs': len(ratios), 'unchecked': sum(not r['checked'] for r in rows),
            'median': statistics.median(ratios), 'min': min(ratios), 'max': max(ratios)}


# ----------------------------------------------------------------------------- matching

def column_cell(c):
    """A cell's compared form: its column, printed value and parsed time or bound."""
    out = {'column': c['solver'], 'raw': c['raw'], 'ms': c['ms'], 'timeout_ms': c['timeout_ms']}
    if c['ms'] is not None:
        out['resolution_ms'] = resolution_ms(c['raw'])
    return out


def match_cells(manifest, rows, readmes):
    """The published-cell map of a manifest's formulas (`MATCH_RULE`)."""
    formulas, owner, identical = [], {}, {}
    for f in manifest['files']:
        key = f'{f["source"]}:{f["path"]}'
        formulas.append({'source': f['source'], 'path': f['path'], 'family': f['family'],
                         'declared': f['declared'], 'duplicates': []})
        owner[key] = len(formulas) - 1
        identical[key] = True
    for d in manifest['duplicates']:
        i = owner[d['same_formula_as']]
        key = f'{d["source"]}:{d["path"]}'
        formulas[i]['duplicates'].append({'source': d['source'], 'path': d['path'],
                                          'identical_bytes': d['identical_bytes']})
        owner[key] = i
        identical[key] = d['identical_bytes']
    by_row = {}
    for c in rows:
        by_row.setdefault((c['collection'], c['table'], c['instance']), []).append(c)
    found = {}
    for (collection, table_no, instance), row_cells in by_row.items():
        inputs = row_cells[0]['inputs']
        reached = {}
        for p in inputs:
            key = f'SAT-benchmarks:{p}'
            if key in owner:
                reached.setdefault(owner[key], []).append(p)
        if len(reached) > 1:
            names = sorted(formulas[i]['path'] for i in reached)
            raise SystemExit(f'{collection} {instance}: its input files belong to several formulas: {names}')
        if not reached:
            continue
        (i, via), = reached.items()
        via = sorted(via, key=lambda p: sm.precedence('SAT-benchmarks', p))[0]
        solvers = {}
        for c in row_cells:
            for name, pattern in COLUMN.items():
                if pattern.match(c['solver']):
                    solvers.setdefault(name, []).append(c)
        for c in solvers.get('frobenius', []):
            declared = formulas[i]['declared']
            if c['verdict'] and c['verdict'].upper() in ('SAT', 'UNSAT') and c['verdict'].upper() != declared:
                raise SystemExit(f'{collection} {instance}: published verdict {c["verdict"]}, declared {declared}')
            found.setdefault(i, []).append({
                'collection': collection, 'readme': readmes[collection]['path'],
                'readme_sha256': readmes[collection]['sha256'], 'host': readmes[collection]['host'],
                'table': table_no, 'instance': instance, 'verdict': c['verdict'], 'via': via,
                'identical_bytes': identical[f'SAT-benchmarks:{via}'], 'frobenius': column_cell(c),
                **{s: column_cell(solvers[s][0]) if s in solvers else None for s in ('kissat', 'cadical')}})
    for i, f in enumerate(formulas):
        cs = sorted(found.get(i, []), key=lambda c: (not c['identical_bytes'],
                                                     sm.precedence('SAT-benchmarks', c['via']), c['table'],
                                                     c['frobenius']['column']))
        f['cells'] = cs
        f['compared'] = 0 if cs and cs[0]['identical_bytes'] else None
    return formulas


def match(args):
    manifest_bytes = args.manifest.read_bytes()
    manifest = json.loads(manifest_bytes)
    revision = manifest['sources']['SAT-benchmarks']['revision']
    head = sm.git_revision(args.repo)
    if head != revision:
        raise SystemExit(f'{args.repo} is at {head}, the manifest pins {revision}')
    rows, readmes, skipped = extract(args.repo)
    formulas = match_cells(manifest, rows, readmes)
    used = sorted({c['collection'] for f in formulas for c in f['cells']})
    # Rows a README table could not be read from, in the collections the manifest's files come from.
    sources = {'/'.join(Path(p).parts[1:3]) for p in [*(f['path'] for f in manifest['files']),
                                                      *(d['path'] for d in manifest['duplicates'])]}
    unread = [r for r in skipped if r['collection'] in sources]
    doc = {'schema': MATCH_SCHEMA, 'note': NOT_AVAILABLE, 'source': manifest['sources']['SAT-benchmarks'],
           'manifest': args.manifest.name, 'manifest_sha256': hashlib.sha256(manifest_bytes).hexdigest(),
           'rule': MATCH_RULE, 'columns': COLUMNS, 'frobenius_clock': FROBENIUS_CLOCK,
           'readmes': {c: readmes[c] for c in used}, 'skipped_rows': unread, 'formulas': formulas}
    args.output.write_text(json.dumps(doc, indent=1) + '\n')
    have = sum(f['compared'] is not None for f in formulas)
    print(f'{have} of {len(formulas)} formulas have a published Frobenius cell to compare; '
          f'{sum(bool(f["cells"]) and f["compared"] is None for f in formulas)} only through a file with '
          'other bytes')
    print(f'{len(unread)} table rows in the manifest\'s collections skipped because their cell count differs '
          'from the header')
    for f in formulas:
        if not f['cells']:
            print(f'no published Frobenius cell: {f["source"]}:{f["path"]}')


# ----------------------------------------------------------------------------- summary

def compared_entry(f, row, limit_s):
    """One formula's published Frobenius time against its Ergodis median."""
    e = sm.per_file(row, 'ergodis', limit_s)
    if e['status'] != 'decided':
        raise SystemExit(f'{row["path"]}: Ergodis did not decide it in the comparison ({e["status"]})')
    entry = {'name': f['path'].rsplit('/', 1)[-1].removesuffix('.xz').removesuffix('.cnf'),
             'source': f['source'], 'path': f['path'], 'collection': row['family'], 'declared': f['declared'],
             'ergodis_ms': round(e['s'] * 1e3, 6), 'ergodis_range_ms': [round(t * 1e3, 6) for t in e['range']]}
    if row.get('interim'):
        entry['interim'] = True
    if f['compared'] is None:
        entry['status'] = 'no per-instance cell' if not f['cells'] else 'other bytes only'
        return entry
    c = f['cells'][f['compared']]
    fr = c['frobenius']
    entry.update({'status': 'timeout' if fr['ms'] is None else 'published',
                  'published': {'collection': c['collection'], 'instance': c['instance'], 'readme': c['readme'],
                                'host': c['host'], 'raw': fr['raw'], 'column': fr['column']},
                  'frobenius_ms': fr['ms'],
                  'kissat_published': c['kissat']['raw'] if c['kissat'] else None,
                  'cadical_published': c['cadical']['raw'] if c['cadical'] else None,
                  'other_cells': [x['frobenius']['raw'] for k, x in enumerate(f['cells']) if k != f['compared']]})
    if fr['ms'] is None:
        entry['frobenius_at_least_ms'] = fr['timeout_ms']
        entry['ratio_at_least'] = fr['timeout_ms'] / entry['ergodis_ms']
    else:
        entry['frobenius_resolution_ms'] = fr['resolution_ms']
        entry['ratio'] = fr['ms'] / entry['ergodis_ms']
    return entry


def collection_summary(name, entries):
    timed = [e for e in entries if e['status'] == 'published']
    ratios = [e['ratio'] for e in timed]
    return {'collection': name, 'formulas': len(entries), 'published': len(timed),
            'timeouts': sum(e['status'] == 'timeout' for e in entries),
            'without_cell': sum(e['status'] in ('no per-instance cell', 'other bytes only') for e in entries),
            'frobenius_median_ms': statistics.median([e['frobenius_ms'] for e in timed]) if timed else None,
            'ergodis_median_ms': statistics.median([e['ergodis_ms'] for e in timed]) if timed else None,
            'frobenius_geomean_ms': sm.geomean([e['frobenius_ms'] for e in timed]),
            'ergodis_geomean_ms': sm.geomean([e['ergodis_ms'] for e in timed]),
            'ratio_geomean': sm.geomean(ratios), 'ratio_min': min(ratios, default=None),
            'ratio_max': max(ratios, default=None), 'frobenius_lower': sum(r < 1 for r in ratios),
            **({'interim': True} if any(e.get('interim') for e in entries) else {})}


def summarize(header, rows, matched, calibration):
    if matched['manifest_sha256'] != header['manifest_sha256']:
        raise SystemExit('the published-cell map was made from another manifest than the comparison')
    host = header['host']
    cpu = host['measured_cpu']
    entries = [compared_entry(f, rows[f['path']], header['timeout_s']) for f in matched['formulas']]
    families = sorted({e['collection'] for e in entries})
    collections = [collection_summary(c, [e for e in entries if e['collection'] == c]) for c in families]
    hosts = sorted({e['published']['host'] or 'not named' for e in entries if 'published' in e})
    cal_head, cal_rows = calibration
    return {
        'schema': SUMMARY_SCHEMA, 'note': NOT_AVAILABLE, 'hosts_note': HOSTS, 'ratio': RATIO,
        'match_rule': matched['rule'], 'columns': matched['columns'],
        'clocks': {'frobenius': FROBENIUS_CLOCK, 'ergodis': sm.ERGODIS_CLOCK},
        'clock_bias': CLOCK_BIAS, 'version': VERSION, 'near_one': NEAR_ONE,
        'published_hosts': hosts, 'source': matched['source'],
        'ergodis_host': {'cpu_model': host['cpu_model'], 'cpu': cpu['cpu'], 'governor': cpu['governor'],
                         'max_khz': cpu['max_khz'], 'system': f'{host["system"]} {host["release"]}'},
        'ergodis_revision': header['ergodis_revision'], 'rounds': header['rounds'],
        'calibration': {**calibration_stats(cal_rows), 'solver': 'Kissat 4.0.4',
                        'host': cal_head['host'], 'clock': cal_head['clock'], 'started': cal_head['started'],
                        'meaning': 'local / published Kissat 4.0.4 time on the same instances; below one means '
                                   'this host took less time than the published host'},
        'collections': collections,
        'total': collection_summary('All', entries),
        'formulas': sorted(entries, key=lambda e: (e['collection'], e['name'])),
    }


def fmt(v):
    return '-' if v is None else f'{v:,.3f}' if v < 1 else f'{v:,.2f}' if v < 100 else f'{v:,.0f}'


def fmt_ratio(v):
    return '-' if v is None else f'{v:.2f}' if v < 1 else f'{v:.1f}'


def collection_table(doc):
    """The per-collection table as BENCHMARKS.md prints it."""
    ms = lambda v: '-' if v is None else f'{fmt(v)} ms'  # noqa: E731
    lines = []
    for c in [*doc['collections'], doc['total']]:
        name = (f'**{c["collection"]}**' if c['collection'] == 'All' else f'`{c["collection"]}`') + \
            (' (interim)' if c.get('interim') else '')
        lo, hi = fmt_ratio(c['ratio_min']), fmt_ratio(c['ratio_max'])
        lines.append([name, c['formulas'], c['published'], ms(c['frobenius_median_ms']), ms(c['ergodis_median_ms']),
                      lo if lo == hi else f'{lo} to {hi}', c['frobenius_lower']])
    return harness.table(['Collection', 'Formulas', 'With a published time', 'Frobenius median', 'Ergodis median',
                          'Frobenius / Ergodis', 'Frobenius lower'], lines)


def markdown(doc):
    out = [f'{doc["note"]} {doc["hosts_note"]}',
           f'Published hosts: {", ".join(doc["published_hosts"])}. Ergodis host: {doc["ergodis_host"]["cpu_model"]}, '
           f'CPU {doc["ergodis_host"]["cpu"]}, governor {doc["ergodis_host"]["governor"]}'
           + (f'; the interim Ergodis times ({", ".join(doc["interim"]["families"])}) are from CPU '
              f'{doc["interim"]["cpu"]}, {doc["interim"]["started"]}, 1-minute load median '
              f'{doc["interim"]["load_1m"]["median"]:.2f}.' if doc.get('interim') else '.'),
           f'Frobenius clock: {doc["clocks"]["frobenius"]} Ergodis clock: {doc["clocks"]["ergodis"]}.',
           f'{doc["clock_bias"]} {doc["version"]}',
           f'Ratio: {doc["ratio"]}. {doc["near_one"]}',
           f'Calibration: Kissat 4.0.4 here ran at a median {doc["calibration"]["median"]:.2f} of its published '
           f'time (range {doc["calibration"]["min"]:.2f} to {doc["calibration"]["max"]:.2f}, '
           f'{doc["calibration"]["runs"]} checked runs).', '']
    out.append(collection_table(doc))
    out.append('')
    per = [[e['collection'], e['name'], e['published']['raw'] if 'published' in e else e['status'],
            fmt(e['ergodis_ms']), fmt_ratio(e.get('ratio'))] for e in doc['formulas']]
    out.append(harness.table(['Collection', 'Formula', 'Frobenius published', 'Ergodis median (ms)',
                              'Frobenius / Ergodis'], per))
    return '\n'.join(out) + '\n'


def page_data(doc, summary_file):
    """The page form of a summary: the notes, per collection its row and per-file entries."""
    files = {}
    for e in doc['formulas']:
        entry = {'file': e['name'], 'status': e['status'], 'ergodis_ms': e['ergodis_ms'],
                 'frobenius_ms': e.get('frobenius_ms'), 'frobenius_published': e.get('published', {}).get('raw')}
        if 'frobenius_at_least_ms' in e:
            entry['frobenius_at_least_ms'] = e['frobenius_at_least_ms']
        if 'ratio' in e:
            entry['ratio'] = e['ratio']
        if e.get('interim'):
            entry['interim'] = True
        files.setdefault(e['collection'], []).append(entry)
    return {
        'schema': PAGE_SCHEMA, 'evidence': f'evidence/{summary_file}', 'note': doc['note'],
        'hosts_note': doc['hosts_note'], 'published_hosts': doc['published_hosts'],
        'ergodis_host': doc['ergodis_host'], 'clocks': doc['clocks'], 'ratio': doc['ratio'],
        'clock_bias': doc['clock_bias'], 'version': doc['version'], 'near_one': doc['near_one'],
        'calibration': {k: doc['calibration'][k] for k in ('solver', 'runs', 'median', 'min', 'max', 'meaning')},
        'ergodis_revision': doc['ergodis_revision'], 'tally': 'excluded',
        'rows': [{**c, 'per_file': files[c['collection']]} for c in doc['collections']],
        'total': doc['total'],
        **({'interim': doc['interim']} if doc.get('interim') else {}),
    }


def summary(args):
    header, rows = sm.read_records(args.raw)
    interim = sm.splice_interim(args.raw, rows, args.interim, args.interim_only)
    matched = json.loads(args.cells.read_text())
    if matched.get('schema') != MATCH_SCHEMA:
        raise SystemExit(f'{args.cells}: not a published-cell map ({MATCH_SCHEMA})')
    doc = summarize(header, rows, matched, read_calibration(args.calibration))
    doc['inputs'] = {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                     for p in (args.raw, args.cells, args.calibration, *([args.interim] if interim else []))}
    if interim:
        doc['interim'] = sm.interim_record(interim, [r for r in rows.values() if r.get('interim')], args.interim)
    print(markdown(doc), end='')
    if args.json:
        args.json.write_text(json.dumps(doc, indent=1) + '\n')
    if args.page_out:
        if not args.json:
            raise SystemExit('--page-out needs --json, the evidence file the page data names')
        args.page_out.write_text(harness.page_json(page_data(doc, args.json.name), 1))


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest='cmd', required=True)
    c = sub.add_parser('cells', help='every published per-instance solver cell of the suite READMEs')
    c.add_argument('--repo', type=Path, required=True, help='SAT-benchmarks checkout')
    c.add_argument('--output', type=Path, required=True)
    k = sub.add_parser('calibrate', help='time the pinned Kissat 4.0.4 on published cells to relate the hosts')
    k.add_argument('--cells', type=Path, required=True, help='the cells output')
    k.add_argument('--repo', type=Path, required=True, help='SAT-benchmarks checkout')
    k.add_argument('--kissat', default=shutil.which('kissat'), required=shutil.which('kissat') is None,
                   help='Kissat 4.0.4; defaults to the one on PATH')
    k.add_argument('--cpu', type=int, required=True)
    k.add_argument('--window-ms', type=float, nargs=2, default=(500.0, 30000.0))
    k.add_argument('--max-bytes', type=int, default=64 << 20)
    k.add_argument('--timeout-s', type=float, default=120.0)
    k.add_argument('--trials', type=int, default=1)
    k.add_argument('--dry-run', action='store_true')
    k.add_argument('--output', type=Path, required=True, help='JSON Lines: a header, then one row per run')
    m = sub.add_parser('match', help="map the manifest's formulas to published Frobenius cells")
    m.add_argument('--manifest', type=Path, required=True)
    m.add_argument('--repo', type=Path, required=True, help='SAT-benchmarks checkout at the manifest revision')
    m.add_argument('--output', type=Path, required=True)
    s = sub.add_parser('summary', help='published Frobenius times beside the same-host Ergodis times')
    s.add_argument('raw', type=Path, help='the same-host comparison output')
    s.add_argument('--interim', type=Path,
                   help='a compare output made with --reuse-baselines from it, whose inputs replace its rows')
    s.add_argument('--interim-only', action='append',
                   help='splice only this input of the interim output (manifest path or file name without '
                        'suffixes; repeatable)')
    s.add_argument('--cells', type=Path, required=True, help='the match output')
    s.add_argument('--calibration', type=Path, required=True, help='the calibrate output')
    s.add_argument('--json', type=Path)
    s.add_argument('--page-out', type=Path)
    args = ap.parse_args()
    {'cells': cells, 'calibrate': calibrate, 'match': match, 'summary': summary}[args.cmd](args)


if __name__ == '__main__':
    main()
