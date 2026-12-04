#!/usr/bin/env python3
"""Derive display rows from separately matched native/Z3 comparisons."""
import argparse
import json
import statistics
import sys
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from datalog_souffle_run import ratio_interval  # noqa: E402

from datalog_z3_page import matched_z3_results  # noqa: E402
from provenance import public_path, require_same_cohort  # noqa: E402

LABELS = {'azure_lrc_batch': 'Cloud batching, 100,000 requests',
          'repair_dag': 'Repair DAG, 63 tasks',
          'qc_ldpc_codeword': 'QC-LDPC, lift 50,000',
          'vector_node_span': 'Vector repair, 64 nodes',
          'represented_gf4_tower': 'GF(4) tower, 4,096 leaves',
          'hamming_outer_lrc': 'Hamming outer code, 4,095 symbols'}

DATALOG_TITLE = 'Positive Datalog, one thread each'


def display(arm):
    if arm.get('status', 'ok') != 'ok':
        return {'status': arm['status']}
    wall = arm['wall_ms']
    return {'ms': wall['geometric_mean'], 'median_ms': wall['median'],
            'interval': wall['ci95'], 'rss_mib': arm['peak_rss_kib']['median'] / 1024,
            'samples': arm['samples']}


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

def datalog_label(name):
    return name.replace(':', ', ').replace('-', ' ')


def refresh_z3_page(page, summary, historical, sources):
    """Change the positive-Datalog group only."""
    measured = summary['measurement_date']
    control_month = summary['historical_comparator']['measurement_month']
    control_label = date.fromisoformat(control_month + '-01').strftime('%B %Y')
    group, = (group for group in page['groups'] if group['title'] == DATALOG_TITLE)
    rows = {row['label']: row for row in group['rows']}
    for name, result in matched_z3_results(summary, historical):
        row = rows.pop(datalog_label(name))
        if row['z3'] != display(result['engines']['z3']):
            raise ValueError(f'{name}: displayed Z3 differs from the retained result')
        row['ergodis'] = display(result['engines']['ergodis'])
    if rows:
        raise ValueError('positive-Datalog display contains unmatched rows')
    group.update(
        note=(f'Ergodis was measured on {measured}. Z3 4.16 Datalog retains its {control_label} '
              'measurements. Both used one thread and nine fresh-process rounds on the same inputs '
              'and host, with matching complete TSV answers. The clock includes startup, fact reads, '
              'evaluation and output. Ratios divide reported means from different dates.'),
        measurement_dates={'ergodis': measured, 'z3': control_month},
        evidence=sources,
    )


def threaded_arm(arm, summary, count):
    record = {'id': arm['id'], 'label': arm['label'],
              'status': 'ok', 'threads': count, **display(summary)}
    if 'cpu_per_wall' in summary:
        record['cpu_per_wall'] = summary['cpu_per_wall']['median']
    return record


def refresh_overview(page, new, old, sources, z3_month):
    """Update the Ergodis measurements in the two existing Datalog groups."""
    measured = new['measurement_date']
    control_month = new['reference_cohort']['measurement_month']
    control_label = date.fromisoformat(control_month + '-01').strftime('%B %Y')
    z3_label = date.fromisoformat(z3_month + '-01').strftime('%B %Y')
    protocol = new['protocol']
    require_same_cohort(
        new, old, rows='scenarios',
        protocol_fields=('rounds', 'thread_counts', 'single_thread_cpu', 'cpu_order', 'timed_region', 'timeout_s'),
        row_fields=('fact_files_sha256', 'output_canonical_sha256', 'output_tuples'),
    )
    cases = {}
    for name, result in new['scenarios'].items():
        cases[datalog_label(name)] = (result['fact_files_sha256'], result['engines']['ergodis'])
    for identifier, threaded in (('datalog-z3', False), ('datalog-threads', True)):
        group, = (group for group in page['groups'] if group['id'] == identifier)
        if {row['label'] for row in group['rows']} != cases.keys():
            raise ValueError(f'{identifier}: displayed overview scenarios differ')
        counts = protocol['thread_counts']
        for row in group['rows']:
            hashes, engine = cases[row['label']]
            if row['input_sha256'] != hashes:
                raise ValueError(f'{row["label"]}: displayed overview input differs')
            per_count = engine['threads']
            fastest = engine['fastest']['threads']
            for index, arm in enumerate(row['arms']):
                if arm['id'] == 'ergodis' and not threaded:
                    row['arms'][index] = {'id': arm['id'], 'label': arm['label'],
                                          'status': 'ok', **display(per_count['1'])}
                elif arm['id'] in ('ergodis', 'ergodis-1'):
                    count = fastest if arm['id'] == 'ergodis' else 1
                    refreshed = threaded_arm(arm, per_count[str(count)], count)
                    if arm['id'] == 'ergodis':
                        suffix = 'thread' if count == 1 else 'threads'
                        refreshed['note'] = f'{count} {suffix} gave the lowest mean on {measured}.'
                    row['arms'][index] = refreshed
            if threaded:
                row['thread_counts']['ergodis'] = [
                    threaded_arm(arm, per_count[str(count)], count)
                    for arm, count in zip(row['thread_counts']['ergodis'], counts, strict=True)
                ]
        group.update(
            title=group['title'].removeprefix('Historical: '),
            note=(f'Ergodis was measured on {measured}. Soufflé 2.5 retains its {control_label} measurements '
                  f'and Z3 4.16 Datalog retains its {z3_label} measurements. Inputs and complete answer digests match. '
                  'Native process clocks include fact reads, evaluation and TSV output. '
                  'Each timing interval describes one engine’s samples. Ratios divide reported means '
                  'from different dates.' + (
                      ' Ergodis and Soufflé each use the fastest measured count from their own cohort. '
                      'Z3 stays on one thread.' if threaded else ' All engines use one thread.')),
            measurement_dates={'ergodis': measured, 'souffle': control_month, 'z3': z3_month},
            evidence=sources,
            historical=True,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--legacy', type=Path, required=True)
    parser.add_argument('--applications', type=Path, action='append', default=[])
    parser.add_argument('--weighted', type=Path,
                        help='operation-clock comparison from subset_schedule_comparison.py')
    parser.add_argument('--weighted-raw', type=Path, help='its raw samples')
    parser.add_argument('--legacy-reference', type=Path, help='original matched legacy cohort with retained Z3')
    parser.add_argument('--existing-page', type=Path, help='preserve every group except positive Datalog from this page')
    parser.add_argument('--overview', type=Path, help='update only the Datalog groups of this overview in place')
    parser.add_argument('--threads', type=Path, help='new Ergodis-only threaded summary for the overview')
    parser.add_argument('--threads-reference', type=Path, help='original matched threaded summary for the overview')
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()

    if bool(args.legacy_reference) != bool(args.existing_page):
        parser.error('--legacy-reference and --existing-page must be used together')
    if any((args.overview, args.threads, args.threads_reference)) and not all((
            args.overview, args.threads, args.threads_reference, args.legacy_reference)):
        parser.error('--overview requires --threads, --threads-reference and --legacy-reference')
    if args.legacy_reference:
        page = json.loads(args.existing_page.read_text())
        legacy = json.loads(args.legacy.read_text())
        refresh_z3_page(page, legacy,
                        json.loads(args.legacy_reference.read_text()),
                        {'ergodis': public_path(args.legacy), 'z3': public_path(args.legacy_reference)})
        if args.overview:
            overview = json.loads(args.overview.read_text())
            refresh_overview(overview, json.loads(args.threads.read_text()),
                             json.loads(args.threads_reference.read_text()),
                             {'ergodis': public_path(args.threads),
                              'souffle': public_path(args.threads_reference),
                              'z3': public_path(args.legacy_reference)},
                             legacy['historical_comparator']['measurement_month'])
            args.overview.write_text(json.dumps(overview, indent=2, ensure_ascii=False) + '\n')
        args.output.write_text(json.dumps(page, separators=(',', ':')) + '\n')
        return

    groups = [{'title': DATALOG_TITLE,
               'note': 'Nine rotated fresh-process rounds. Complete TSV answers match the original canonical digests. Native serial evaluator and Z3 4.16 Datalog; process startup, fact reads, evaluation and output included.',
               'rows': []}]
    legacy = json.loads(args.legacy.read_text())
    for name, result in legacy['results'].items():
        groups[0]['rows'].append({'label': datalog_label(name),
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


if __name__ == "__main__":
    main()
