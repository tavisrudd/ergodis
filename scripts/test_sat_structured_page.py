#!/usr/bin/env python3
"""Check that the structured SAT page data copies the summary's figures: ranked
rows reproduce the summary's ratios, collections below the clock resolution get
no ranked row, collections the baseline never decides show its time limit, and
a summary with findings is refused."""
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

    def test_findings_are_refused(self):
        self.doc['findings'] = [{'path': 'a', 'findings': ['wrong']}]
        with self.assertRaises(SystemExit):
            page.build_page_data(self.doc)


if __name__ == '__main__':
    unittest.main()
