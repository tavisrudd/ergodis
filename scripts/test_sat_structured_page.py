#!/usr/bin/env python3
"""Check that the structured SAT page data copies the summary's figures: ranked
rows reproduce the summary's ratios, collections below the clock resolution get
no ranked row, collections the baseline never decides show its time limit, and
a summary with findings is refused. Per-file entries reproduce each row's means
and bound the files without a ratio."""
import json
import math
import unittest

import sat_matched_comparison as sm
import sat_structured_page as page
from test_sat_matched_comparison import base, ergodis, full_round, row

HEADER = {'timeout_s': 300, 'rounds': 1, 'manifest': 'm.json', 'manifest_sha256': 'h', 'files': 4,
          'host': {'cpu': 0, 'model': 'test'}, 'boundary': {}, 'ergodis_revision': 'abc',
          'executables': {a: {'exe': a, 'sha256': '0' * 64, 'version': '1.0'}
                          for a in ('parity', 'clique', *sm.BASELINES)}}


def summary(rows):
    doc = sm.summarize(HEADER, rows)
    doc['raw'] = {'file': 'run.raw.jsonl', 'sha256': '1' * 64}
    return doc


class PageTests(unittest.TestCase):
    def setUp(self):
        timeout = base(outcome='timeout', answer=None)
        self.rows = [
            row([full_round(e=ergodis(native_ns=100_000), k=base(self_s=0.5))], family='ranked', path='a'),
            row([full_round(e=ergodis(native_ns=200_000), k=base(self_s=0.02))], family='ranked', path='b'),
            row([full_round(e=ergodis(native_ns=30_000), k=base(self_s=0.0), c=base(self_s=0.0),
                            m=base(self_s=0.0))], family='small', path='c'),
            row([full_round(e=ergodis(native_ns=900_000), k=timeout, c=timeout, m=timeout)],
                family='hard', path='d'),
        ]
        self.doc = summary(self.rows)
        self.page = page.build_page_data(self.doc)

    def test_ranked_rows_reproduce_the_summary_ratio(self):
        kissat = next(b for b in self.page['baselines'] if b['id'] == 'kissat')
        ranked = next(r for r in kissat['rows'] if r['family'] == 'ranked')
        expected = next(f for f in self.doc['families'] if f['family'] == 'ranked')['baselines']['kissat']['ratio']
        self.assertAlmostEqual(ranked['baseline']['ms'] / ranked['ergodis']['ms'], expected)
        self.assertEqual(ranked['files'], 2)

    def test_below_resolution_and_timed_out_collections(self):
        kissat = next(b for b in self.page['baselines'] if b['id'] == 'kissat')
        self.assertEqual(kissat['below_resolution_collections'], ['small'])
        self.assertNotIn('small', [r['family'] for r in kissat['rows']])
        hard = next(r for r in kissat['rows'] if r['family'] == 'hard')
        self.assertEqual(hard['baseline'], {'status': 'timeout'})
        self.assertAlmostEqual(hard['ergodis']['ms'], 0.9)
        self.assertEqual((kissat['decided'], kissat['timeouts'], kissat['label']), (3, 1, 'Kissat 1.0'))

    def test_microseconds_round_as_the_summary_prints_them(self):
        self.assertEqual(page.whole_us({'files': 2, 'cpu_median_us': 416.5, 'floor_median_us': 93.5,
                                        'above_floor_median_us': None}),
                         {'files': 2, 'cpu_median_us': 416, 'floor_median_us': 94, 'above_floor_median_us': None})

    def test_tally_is_copied_per_formula(self):
        self.assertIsNone(self.page['tally'])
        rows = [{**r, 'source': 'sat-shortcut-challenge', 'path': f'instances/tier1/{r["path"]}.cnf'}
                for r in self.rows]
        refused = {'collections': [{'source': 'sat-shortcut-challenge', 'collection': 'instances/tier1'}],
                   'refused': [{'source': 'sat-shortcut-challenge', 'path': 'instances/tier1/x.cnf',
                                'collection': 'instances/tier1', 'reason': 'refused'}]}
        doc = sm.summarize(HEADER, rows, refused=refused)
        doc['raw'] = {'file': 'run.raw.jsonl', 'sha256': '1' * 64}
        t = page.build_page_data(doc)['tally']
        self.assertEqual(t['counts'], doc['tally']['counts'])
        self.assertEqual([f['name'] for f in t['formulas']], ['a', 'b', 'c', 'd', 'x'])
        a = t['formulas'][0]
        self.assertEqual((a['outcome'], a['baseline_label'], a['clock']), ('win', 'Kissat 1.0', 'self-reported'))
        self.assertAlmostEqual(a['ergodis_ms'], 0.1)
        self.assertEqual(t['formulas'][-1]['reason'], 'refused')

    def test_per_file_entries_reproduce_the_row_means(self):
        rows = {r['path']: r for r in self.rows}
        doc = page.build_page_data(self.doc, rows)
        geomean = lambda v: math.exp(sum(math.log(x) for x in v) / len(v))  # noqa: E731
        for b in doc['baselines']:
            for r in b['rows']:
                ranked = [e for e in r['per_file'] if e['baseline']['status'] == 'decided']
                bounded = [e for e in r['per_file'] if 'at_least_ms' in e['baseline']]
                # A ranked row's file count is its ratio files; a timed-out row's, its bounded files.
                self.assertEqual(len(ranked) if r['ratio'] is not None else len(bounded), r['files'])
                if r['baseline'].get('ms') is not None:
                    self.assertAlmostEqual(geomean([e['ergodis']['ms'] for e in ranked]), r['ergodis']['ms'])
                    self.assertAlmostEqual(geomean([e['baseline']['ms'] for e in ranked]), r['baseline']['ms'])
                    self.assertAlmostEqual(geomean([e['baseline']['ms'] / e['ergodis']['ms'] for e in ranked]),
                                           r['ratio'])
        kissat = next(b for b in doc['baselines'] if b['id'] == 'kissat')
        hard = next(r for r in kissat['rows'] if r['family'] == 'hard')
        self.assertEqual(hard['per_file'], [{'file': 'd', 'ergodis': {'ms': 0.9, 'status': 'decided'},
                                             'baseline': {'ms': None, 'status': 'timeout', 'at_least_ms': 300000.0},
                                             'outcome': 'win'}])

    def test_outcomes_match_the_summary_counts(self):
        doc = page.build_page_data(self.doc, {r['path']: r for r in self.rows})
        for b in doc['baselines']:
            for r in b['rows']:
                counts = next(f for f in self.doc['families'] if f['family'] == r['family'])['baselines'][b['id']]
                outcomes = [e.get('outcome') for e in r['per_file']]
                self.assertEqual((outcomes.count('win'), outcomes.count('loss'), outcomes.count('level')),
                                 (counts['ergodis_faster'], counts['baseline_faster'], counts['tied']))

    def test_mixed_rounds_give_no_bound(self):
        timeout = base(outcome='timeout', answer=None)
        mixed = row([full_round(k=timeout), full_round(), full_round()], family='ranked', path='m')
        entry = page.arm_entry(mixed, 'kissat', 300)
        self.assertEqual(entry, {'ms': None, 'status': 'timeout'})

    def test_below_resolution_files_carry_an_upper_bound(self):
        rows = [*self.rows, row([full_round(e=ergodis(native_ns=50_000), k=base(self_s=0.0))],
                                family='ranked', path='e')]
        doc = page.build_page_data(summary(rows), {r['path']: r for r in rows})
        kissat = next(b for b in doc['baselines'] if b['id'] == 'kissat')
        ranked = next(r for r in kissat['rows'] if r['family'] == 'ranked')
        self.assertEqual([e['file'] for e in ranked['per_file']], ['a', 'b', 'e'])
        self.assertEqual(ranked['per_file'][-1]['baseline'], {'ms': None, 'status': 'below-resolution',
                                                              'at_most_ms': 5.0})

    def test_page_json_puts_each_file_on_one_line(self):
        doc = page.build_page_data(self.doc, {r['path']: r for r in self.rows})
        text = page.harness.page_json(doc, 1)
        self.assertEqual(json.loads(text), doc)
        self.assertIn('{"file": "a", "ergodis": {"ms": 0.1, "status": "decided"}', text)

    def test_findings_are_refused(self):
        self.doc['findings'] = [{'path': 'a', 'findings': ['wrong']}]
        with self.assertRaises(SystemExit):
            page.build_page_data(self.doc)


if __name__ == '__main__':
    unittest.main()
