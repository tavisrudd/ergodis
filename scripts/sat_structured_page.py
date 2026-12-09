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
"""

import argparse
import json
from pathlib import Path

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


def build_page_data(doc):
    """The page document for one summary document."""
    if doc['findings']:
        raise SystemExit('the summary records findings; it is not page data')
    total = doc['families'][-1]
    assert total['family'] == 'Total'
    families = doc['families'][:-1]
    baselines = []
    for arm, b_total in total['baselines'].items():
        version = doc['executables'][arm]['version']
        rows, unranked = [], []
        for f in families:
            b = f['baselines'][arm]
            r = collection_row(f['family'], b)
            if r is not None:
                if r['ergodis'] is None:
                    r['ergodis'] = {'ms': f['ergodis']['median_s'] * 1e3}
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
    }


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument('summary_json', type=Path)
    ap.add_argument('--page-out', type=Path, required=True)
    args = ap.parse_args()
    page = build_page_data(json.loads(args.summary_json.read_text()))
    args.page_out.write_text(json.dumps(page, indent=1) + '\n')
    print(f'wrote {args.page_out}')


if __name__ == '__main__':
    main()
