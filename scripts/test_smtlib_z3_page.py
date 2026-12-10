#!/usr/bin/env python3
"""Check that the SMT-LIB page data's per-file entries reproduce each family
row's geometric means and win counts, list every file with its status, and
bound a Z3 time that reached the limit."""
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import comparison_harness as harness
import smtlib_z3_page as page
from test_smtlib_z3_comparison import HOST, LIMIT, proc, row, z3

HEADER = {'timeout_s': LIMIT, 'rounds': 1, 'host': HOST, 'ergodis': {'revision': 'r'}, 'z3': {'version': 'Z3 0'}}


def three(name, ergodis, proof, default):
    r = row([(ergodis, default)], path=f'non-incremental/QF_UFLIA/wisas/{name}.smt2')
    r['rounds'][0]['z3proof'] = proof
    return r


def rounds(name, *arms):
    """A file over several rounds of (Ergodis, Z3 with proofs, Z3 default) records."""
    r = row([(e, d) for e, _, d in arms], path=f'non-incremental/QF_UFLIA/wisas/{name}.smt2')
    for rnd, (_, p, _) in zip(r['rounds'], arms):
        rnd['z3proof'] = p
    return r


def geomean(values):
    return math.exp(sum(math.log(v) for v in values) / len(values))


class PerFileTests(unittest.TestCase):
    def setUp(self):
        killed = z3((), killed=True, exit=-9, wall_ns=int(10.5e9))
        self.rows = [
            three('b', proc(ns=2_000_000), z3(ns=6_000_000), z3(ns=5_000_000)),
            three('a', proc(ns=1_000_000), z3(ns=1_500_000), z3(ns=1_000_000)),
            three('c', proc(ns=3_000_000), killed, z3(ns=9_000_000)),
            three('d', proc((), exit=1, refusal='literal-range', ns=0), z3(ns=4_000_000), z3(ns=4_000_000)),
        ]
        family = page.summarize_group('wisas', self.rows, LIMIT, 20.0, 0)
        files = page.file_entries(self.rows, LIMIT, 20.0)
        self.doc = page.build_page_data(HEADER, [family], family, 'run.raw.jsonl', '0' * 64, {'wisas': files})
        self.row = self.doc['rows'][0]
        self.files = self.doc['per_file'][self.row['family']]

    def test_entries_reproduce_the_family_means(self):
        both = [e for e in self.files if e['ergodis']['ms'] and e['z3']['ms']]
        self.assertEqual(len(both), self.row['both'])
        self.assertAlmostEqual(geomean([e['ergodis']['ms'] for e in both]), self.row['ergodis']['ms'])
        self.assertAlmostEqual(geomean([e['z3']['ms'] for e in both]), self.row['z3']['ms'])
        self.assertAlmostEqual(geomean([e['z3_default']['ms'] for e in both]), self.row['z3_default']['ms'])

    def test_every_file_is_listed_with_its_status(self):
        files = {e['file']: e for e in self.files}
        self.assertEqual(list(files), ['a.smt2', 'b.smt2', 'c.smt2', 'd.smt2'])
        self.assertEqual(files['c.smt2']['z3'], {'ms': None, 'status': 'timeout', 'at_least_ms': LIMIT * 1000})
        self.assertEqual(files['d.smt2']['ergodis'], {'ms': None, 'status': 'refused'})
        self.assertEqual(files['a.smt2']['z3']['ms'], 1.5)

    def test_outcomes_match_the_family_counts(self):
        family = page.summarize_group('wisas', self.rows, LIMIT, 20.0, 0)
        outcomes = [e.get('outcome') for e in self.files]
        self.assertEqual((outcomes.count('win'), outcomes.count('loss'), outcomes.count('level')),
                         (family['ergodis_faster'], family['z3_proofs_faster'], family['tied']))
        self.assertEqual(outcomes, ['win', 'win', 'win', 'loss'])

    def test_lower_bound_needs_most_rounds_at_the_limit(self):
        killed = z3((), killed=True, exit=-9, wall_ns=int(10.5e9))
        refused = z3(errors=['(error "line 5 column 1: unknown constant y")'], exit=1)
        e = proc()
        most = rounds('m', (e, killed, z3()), (e, killed, z3()), (e, z3(), z3()))
        one = rounds('o', (e, killed, z3()), (e, refused, z3()), (e, z3(), z3()))
        files = {f['file']: f['z3'] for f in page.file_entries([most, one], LIMIT, 20.0)}
        self.assertEqual(files['m.smt2'], {'ms': None, 'status': 'timeout', 'at_least_ms': LIMIT * 1000})
        self.assertEqual(files['o.smt2'], {'ms': None, 'status': 'timeout'})

    def test_par2_means_of_the_per_file_values_reproduce_the_rows(self):
        refused = proc((), exit=1, refusal='literal-range', ns=0)
        certora = [three('x', refused, z3(ns=7_000_000), z3()), three('y', refused, z3((), killed=True, exit=-9,
                                                                                       wall_ns=int(10.5e9)), z3())]
        families = [page.summarize_group('wisas', self.rows, LIMIT, 20.0, 0),
                    page.summarize_group('Certora', certora, LIMIT, 20.0, 100)]
        total = page.summarize_group('All', self.rows + certora, LIMIT, 20.0, 900)
        files = {'wisas': page.file_entries(self.rows, LIMIT, 20.0), 'Certora': page.file_entries(certora, LIMIT, 20.0)}
        doc = page.build_page_data(HEADER, families, total, 'run.raw.jsonl', '0' * 64, files)
        penalty = doc['par2_penalty_ms']
        self.assertEqual(penalty, 2 * LIMIT * 1000)
        par2 = lambda e: e['ms'] if e['status'] == 'decided' else penalty  # noqa: E731
        for r in doc['par2_rows']:
            entries = [e for f in (files if r['family'] == 'All' else [r['family']]) for e in doc['per_file'][f]]
            self.assertEqual(len(entries), r['files'])
            for arm in ('ergodis', 'z3', 'z3_default'):
                self.assertAlmostEqual(sum(par2(e[arm]) for e in entries) / len(entries), r[arm]['ms'], places=3)
        # A family Ergodis decides nothing in still lists its files, for its PAR-2 row.
        self.assertEqual(doc['rows'][1]['both'], 0)
        self.assertEqual([e['ergodis']['status'] for e in doc['per_file']['Certora']], ['refused', 'refused'])

    def test_page_json_round_trips(self):
        text = harness.page_json(self.doc, 2)
        self.assertEqual(json.loads(text), self.doc)
        self.assertIn('{"file": "a.smt2", "ergodis": {"ms": 1.0, "status": "decided"}', text)


EVIDENCE = Path(__file__).resolve().parent.parent / 'evidence'
RECORDED = EVIDENCE / 'smtlib-qf-uflia-z3-2026-12-07.raw.jsonl'


class EvidenceTests(unittest.TestCase):
    """The committed summaries regenerate byte for byte: the recorded run alone,
    with no interim fields, and with the interim run spliced in."""

    def regenerate(self, *extra):
        with tempfile.TemporaryDirectory() as d:
            summary, page_out = Path(d) / 's.json', Path(d) / 'p.json'
            subprocess.run([sys.executable, '-I', str(Path(page.__file__)), str(RECORDED), *extra,
                            '--summary-out', str(summary), '--page-out', str(page_out)],
                           check=True, capture_output=True)
            return summary.read_bytes(), page_out.read_bytes()

    def test_recorded_run_regenerates_its_summary(self):
        summary, _ = self.regenerate()
        self.assertEqual(summary, (EVIDENCE / 'smtlib-qf-uflia-z3-2026-12-07.json').read_bytes())
        self.assertNotIn(b'interim', summary)

    def test_earlier_interim_splice_regenerates_its_summary(self):
        summary, _ = self.regenerate(
            '--interim', str(EVIDENCE / 'smtlib-qf-uflia-ergodis-interim-2026-12-09.raw.jsonl'))
        self.assertEqual(summary, (EVIDENCE / 'smtlib-qf-uflia-z3-interim-2026-12-09.json').read_bytes())

    def test_hash_interim_splice_regenerates_its_summary(self):
        summary, _ = self.regenerate(
            '--interim', str(EVIDENCE / 'smtlib-qf-uflia-ergodis-interim-2026-12-10.raw.jsonl'))
        self.assertEqual(summary, (EVIDENCE / 'smtlib-qf-uflia-z3-interim-2026-12-10.json').read_bytes())

    def test_interim_splice_regenerates_its_summary_and_the_page(self):
        summary, page_out = self.regenerate(
            '--interim', str(EVIDENCE / 'smtlib-qf-uflia-ergodis-interim-2026-12-10-all.raw.jsonl'))
        self.assertEqual(summary, (EVIDENCE / 'smtlib-qf-uflia-z3-interim-2026-12-10-all.json').read_bytes())
        self.assertEqual(page_out, (EVIDENCE.parent / 'wasm' / 'www' / 'smtlib-z3-comparison.json').read_bytes())


if __name__ == '__main__':
    unittest.main()
