#!/usr/bin/env python3
"""Generate web-page data from the JSON summary of a structured SAT comparison.

The input is the document `sat_matched_comparison.py summary --json` writes.
Every number is copied from it, converted to milliseconds or microseconds and
never recomputed. For each baseline, one row per collection gives the geometric
mean times over the files both decide whose baseline reading is above its
clock resolution; their quotient is the summary's ratio for that collection. A
collection the baseline does not decide at all is a row with the baseline
timed out. A collection whose every decided file is below the clock
resolution has no ranked row: it is listed by name, and its microsecond
re-measurement appears only in the unranked `resolved` table, rounded to whole
microseconds as the summary's Markdown prints them.

`tally` carries the summary's per-formula site tally: one entry per distinct
formula, each kept formula against its fastest baseline with the clock that
ranked it, each refused formula with its reason, and the counts per
collection and in total. It is the only part of the page data to be counted
in a site-wide tally; the per-baseline rows are for display.

With the comparison's raw records (`--raw`, refused unless their SHA-256 is the
summary's), which the command requires, each row also carries `per_file`: every file of its collection
with Ergodis's and the baseline's times on the clocks the row's means use and
their statuses. A baseline reading of 0.00 s has status `below-resolution`
and `at_most_ms`, half its clock resolution; a baseline that timed out on
every round has `at_least_ms`, the limit.

A summary made with `--interim` names its interim output, which this command
then requires (`--interim`). Rows, file entries and tally formulas from it are
marked `interim`, and the page carries the summary's `interim` record.
"""

import argparse
import hashlib
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import comparison_harness as harness  # noqa: E402
import sat_matched_comparison as sm  # noqa: E402

NAMES = {'kissat': 'Kissat', 'cadical': 'CaDiCaL', 'cryptominisat': 'CryptoMiniSat'}


def collection_row(name, b):
    """The ranked row of one collection against one baseline, or None when it has none."""
    if b['ratio'] is not None:
        extra = []
        if b['below_resolution']:
            extra.append(f"{b['below_resolution']} more below the 10 ms clock")
        if b['timeouts']:
            extra.append(f"time limit on {b['timeouts']}")
        files = f"{b['ratio_files']} {'file' if b['ratio_files'] == 1 else 'files'}"
        return {'label': f"{name} ({files}{'; ' + ', '.join(extra) if extra else ''})", 'family': name,
                'files': b['ratio_files'], 'ratio': b['ratio'],
                'ergodis': {'ms': b['ergodis_ratio_geomean_s'] * 1e3},
                'baseline': {'ms': b['ratio_geomean_s'] * 1e3}}
    if b['both'] == 0 and b['timeouts']:
        files = f"{b['timeouts']} {'file' if b['timeouts'] == 1 else 'files'}"
        return {'label': f'{name} ({files}, time limit on all)', 'family': name, 'files': b['timeouts'],
                'ratio': None, 'ergodis': None, 'baseline': {'status': 'timeout'}}
    return None


US_FIELDS = ('ergodis_median_us', 'cpu_median_us', 'floor_median_us', 'above_floor_median_us')


def whole_us(resolved):
    """A re-measured record with its microsecond medians rounded as `summary` prints them."""
    if resolved is None:
        return None
    return {k: (int(f'{v:.0f}') if k in US_FIELDS and v is not None else v) for k, v in resolved.items()}


def formula_name(path):
    """A formula's file name without `.xz` and `.cnf`."""
    name = path.rsplit('/', 1)[-1]
    for suffix in ('.xz', '.cnf'):
        name = name[:-len(suffix)] if name.endswith(suffix) else name
    return name


def tally_page(doc):
    """The page form of the summary's site tally, or None without one."""
    interim = set((doc.get('interim') or {}).get('files', ()))
    t = doc.get('tally')
    if t is None:
        return None
    formulas = []
    for f in t['formulas']:
        entry = {'name': formula_name(f['path']), 'source': f['source'], 'path': f['path'],
                 'collection': f['collection'], 'outcome': f['outcome']}
        if f['path'] in interim:
            entry['interim'] = True
        if f['outcome'] == 'refused':
            entry['reason'] = f['reason']
        else:
            baseline = f['baseline']
            entry.update({'baseline': baseline,
                          'baseline_label': f"{NAMES[baseline]} {doc['executables'][baseline]['version']}"
                          if baseline else None,
                          'clock': f['clock'], 'ergodis_ms': f['ergodis_s'] * 1e3,
                          'baseline_ms': f['baseline_s'] * 1e3 if f['baseline_s'] is not None else None})
        formulas.append(entry)
    return {'rules': t['rules'], 'counts': t['counts'], 'clocks': t['clocks'], 'collections': t['collections'],
            'formulas': formulas}


def arm_entry(row, arm, limit_s):
    """One arm's time and status on one file, on the clock the row's means use."""
    f = sm.per_file(row, arm, limit_s)
    if f['status'] == 'decided' and f['below_resolution']:
        return {'ms': None, 'status': 'below-resolution', 'at_most_ms': round(f['range'][1] * 1e3, 6)}
    # Ergodis's clock is whole nanoseconds and the baselines' 10 ms, so six decimals are exact.
    entry = {'ms': round(f['s'] * 1e3, 6) if f['status'] == 'decided' else None, 'status': f['status']}
    if f['status'] == 'timeout' and not f['solved_s']:
        outcomes = [r[arm]['outcome'] for r in row['rounds'] if arm in r and not r[arm].get('skipped')]
        if outcomes and all(o == 'timeout' for o in outcomes):
            entry['at_least_ms'] = limit_s * 1e3
    return entry


def file_entries(rows, arm, limit_s):
    """Every file of one collection against one baseline, sorted by file name.
    `outcome` is Ergodis's result against the baseline by the rule the
    summary's counts use, absent where that rule ranks no result."""
    out = []
    for r in rows:
        entry = {'file': formula_name(r['path']), 'ergodis': arm_entry(r, 'ergodis', limit_s),
                 'baseline': arm_entry(r, arm, limit_s)}
        if r.get('interim'):
            entry['interim'] = True
        e, b = sm.per_file(r, 'ergodis', limit_s), sm.per_file(r, arm, limit_s)
        ranked = sm.rank(e, b) if b['status'] not in sm.EXCLUDED and 'decided' in (e['status'], b['status']) else None
        if ranked is not None:
            entry['outcome'] = sm.OUTCOMES[ranked]
        out.append(entry)
    return sorted(out, key=lambda e: e['file'])


def build_page_data(doc, raw_rows=None):
    """The page document for one summary document; `raw_rows`, the comparison's
    records keyed by path, adds each row's `per_file` entries."""
    by_family = {}
    for r in (raw_rows or {}).values():
        by_family.setdefault(r['family'], []).append(r)
    if doc['findings']:
        raise SystemExit('the summary records findings; it is not page data')
    total = doc['families'][-1]
    assert total['family'] == 'Total'
    families = doc['families'][:-1]
    baselines = []
    interim = set((doc.get('interim') or {}).get('families', ()))
    for arm, b_total in total['baselines'].items():
        version = doc['executables'][arm]['version']
        rows, unranked = [], []
        for f in families:
            b = f['baselines'][arm]
            r = collection_row(f['family'], b)
            if r is not None:
                if f['family'] in interim:
                    r['interim'] = True
                if r['ergodis'] is None:
                    r['ergodis'] = {'ms': f['ergodis']['median_s'] * 1e3}
                if raw_rows is not None:
                    r['per_file'] = file_entries(by_family[f['family']], arm, doc['timeout_s'])
                rows.append(r)
            elif b['both']:
                unranked.append(f['family'])
        resolved = [{'family': f['family'], **whole_us(f['baselines'][arm]['resolved'])}
                    for f in families if f['baselines'][arm].get('resolved', {}).get('files')]
        baselines.append({
            'id': arm, 'label': f'{NAMES[arm]} {version}', 'version': version,
            'decided': b_total['decided'], 'timeouts': b_total['timeouts'], 'excluded': b_total['excluded'],
            'both': b_total['both'], 'ratio': b_total['ratio'], 'ratio_files': b_total['ratio_files'],
            'below_resolution': b_total['below_resolution'],
            'ergodis_faster': b_total['ergodis_faster'], 'baseline_faster': b_total['baseline_faster'],
            'tied': b_total['tied'], 'ergodis_par2_s': b_total['ergodis_par2_s'], 'par2_s': b_total['par2_s'],
            'proofs': b_total.get('proofs'),
            'rows': rows, 'below_resolution_collections': unranked,
            'resolved': {'total': whole_us(b_total.get('resolved')), 'rows': resolved},
        })
    return {
        'schema': 'sat-compare-page.v1',
        'evidence': f"evidence/{doc['raw']['file']}",
        'raw_sha256': doc['raw']['sha256'],
        'ergodis_revision': doc['ergodis_revision'],
        'files': doc['files'],
        'ergodis_decided': total['ergodis']['decided'],
        'rounds': doc['rounds'],
        'limit_s': doc['timeout_s'],
        'host': doc['host'],
        'label': doc['label'],
        'cohort': doc['cohort'],
        'resolve_clock': doc['resolve_clock'],
        'baselines': baselines,
        'tally': tally_page(doc),
        **({'interim': doc['interim']} if doc.get('interim') else {}),
    }


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument('summary_json', type=Path)
    ap.add_argument('--raw', type=Path, required=True, help='the comparison output the summary was made from')
    ap.add_argument('--page-out', type=Path, required=True)
    ap.add_argument('--interim', type=Path, help='the interim comparison output the summary was made with')
    args = ap.parse_args()
    doc = json.loads(args.summary_json.read_text())
    if hashlib.sha256(args.raw.read_bytes()).hexdigest() != doc['raw']['sha256']:
        raise SystemExit(f'{args.raw} is not the comparison output {args.summary_json} was made from')
    _, raw_rows = sm.read_records(args.raw)
    recorded = (doc.get('interim') or {}).get('sha256')
    given = hashlib.sha256(args.interim.read_bytes()).hexdigest() if args.interim else None
    if recorded != given:
        raise SystemExit('--interim must be the interim output the summary was made with, and only then')
    sm.splice_interim(args.raw, raw_rows, args.interim, (doc.get('interim') or {}).get('files'))
    page = build_page_data(doc, raw_rows)
    args.page_out.write_text(harness.page_json(page, 1))
    print(f'wrote {args.page_out}')


if __name__ == '__main__':
    main()
