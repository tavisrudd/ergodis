#!/usr/bin/env python3
"""Derive display rows from separately matched native/Z3 comparisons."""
import argparse
import json
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from datalog_souffle_run import ratio_interval  # noqa: E402

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--legacy', type=Path, required=True)
parser.add_argument('--applications', type=Path, action='append', default=[])
parser.add_argument('--weighted', type=Path,
                    help='operation-clock comparison from subset_schedule_comparison.py')
parser.add_argument('--weighted-raw', type=Path, help='its raw samples')
parser.add_argument('--output', type=Path, required=True)
args = parser.parse_args()

LABELS = {'azure_lrc_batch': 'Cloud batching, 100,000 requests',
          'repair_dag': 'Repair DAG, 63 tasks',
          'qc_ldpc_codeword': 'QC-LDPC, lift 50,000',
          'vector_node_span': 'Vector repair, 64 nodes',
          'represented_gf4_tower': 'GF(4) tower, 4,096 leaves',
          'hamming_outer_lrc': 'Hamming outer code, 4,095 symbols'}

def display(arm):
    if arm.get('status', 'ok') != 'ok':
        return {'status': arm['status']}
    wall = arm['wall_ms']
    return {'ms': wall['geometric_mean'], 'median_ms': wall['median'],
            'interval': wall['ci95'], 'rss_mib': arm['peak_rss_kib']['median'] / 1024,
            'samples': arm['samples']}

groups = [{'title': 'Positive Datalog, one thread each',
           'note': 'Nine rotated fresh-process rounds. Complete TSV answers match the original canonical digests. Native serial evaluator and Z3 4.16 Datalog; process startup, fact reads, evaluation and output included.',
           'rows': []}]
legacy = json.loads(args.legacy.read_text())
for name, result in legacy['results'].items():
    groups[0]['rows'].append({'label': name.replace(':', ', ').replace('-', ' '),
                              'ergodis': display(result['engines']['ergodis']),
                              'z3': display(result['engines']['z3'])})
for profile, title in [('cold', 'Applications, one cold query'), ('warm_batch', 'Applications, eight queries per process')]:
    group = {'title': title, 'note': 'Separate matched cohort on the current shared host, seven rotated fresh-process rounds. Model construction and every solve included. Z3 4.16, one thread, direct integer or XOR constraints; 10-second process limit.', 'rows': []}
    for path in args.applications:
        for name, result in json.loads(path.read_text())['results'].items():
            key, mode = name.split(':')
            if mode == profile:
                group['rows'].append({'label': LABELS[key], **{arm: display(row) for arm, row in result['arms'].items()}})
    groups.append(group)


def display_operation(summary, samples):
    """Geometric mean and 95% interval of operation clocks, from raw samples."""
    if summary['status'] != 'ok':
        return {'status': summary['status']}
    times = [int(sample['elapsed_ns']) / 1e6 for sample in samples]
    interval = ratio_interval(times)
    return {'ms': interval['geometric_mean'], 'median_ms': statistics.median(times),
            'interval': interval['ci95'],
            'rss_mib': statistics.median(sample['peak_rss_kib'] for sample in samples) / 1024,
            'samples': len(samples)}


if args.weighted:
    weighted = json.loads(args.weighted.read_text())
    raw = [json.loads(line) for line in args.weighted_raw.read_text().splitlines()]
    group = {'title': 'Repeated and graded choices, one cold query',
             'note': (f'Seven rotated rounds, three for an arm that did not finish. One thread per engine. '
                      'Clocks start after interpreter startup, imports and input loading, and include model '
                      'construction, solving and witness extraction; Ergodis also replays its witness and '
                      f'dominance records. Z3 solve limit {weighted["solver_limit_seconds"]:g} seconds and '
                      f'process limit {weighted["process_limit_seconds"]:g} seconds. Both pseudo-Boolean and '
                      'integer load encodings are shown.'),
             'rows': []}
    for name, result in weighted['rows'].items():
        arms = {arm: display_operation(summary, [r for r in raw if r['row'] == name and r['arm'] == arm])
                for arm, summary in result['arms'].items()}
        for arm in result['arms']:
            if arm.startswith('z3-'):
                encoding = 'pseudo-Boolean' if arm.startswith('z3-pb') else 'integer'
                group['rows'].append({'label': f'{name} — {encoding}', 'ergodis': arms['ergodis'], 'z3': arms[arm]})
    groups.append(group)
args.output.write_text(json.dumps({'groups': groups}, separators=(',', ':')) + '\n')
