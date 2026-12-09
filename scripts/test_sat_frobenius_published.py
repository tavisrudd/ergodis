#!/usr/bin/env python3
"""Check the published Frobenius comparison: cell parsing, the formula match rule
on a synthetic checkout, the committed map against specific published cells,
and the committed summary and page data against a fresh summary of the
committed evidence."""
import json
import os
from pathlib import Path
import tempfile
import unittest

import sat_frobenius_published as fp
import sat_matched_comparison as sm

ROOT = Path(__file__).resolve().parent.parent
EVIDENCE = ROOT / 'evidence'
CELLS = EVIDENCE / 'sat-frobenius-published-cells-2026-12-09.json'
SUMMARY = EVIDENCE / 'sat-structured-frobenius-published-2026-12-09.json'
RAW = EVIDENCE / 'sat-structured-2026-12-09.raw.jsonl'
CALIBRATION = EVIDENCE / 'sat-kissat-calibration-2026-12-04.jsonl'
PAGE = ROOT / 'wasm' / 'www' / 'sat-frobenius-published.json'
INTERIM_RAW = EVIDENCE / 'sat-structured-ergodis-interim-2026-12-09.raw.jsonl'
# The interim formulas spliced in: the circulants whose parity route changed materially.
INTERIM_ONLY = ['f2_frobenius_n4096', 'f2_frobenius_n1024_unsat', 'f2_frobenius_n256_unsat']
INTERIM_SUMMARY = EVIDENCE / 'sat-structured-frobenius-published-interim-2026-12-09.json'

README = """# Collection

- Hardware & Protocol: Same machine (**AMD Ryzen 9 5950X**, 1 thread per run).

| Instance | Status | Frobenius 1C | Frobenius 1C (.aig) | Kissat 4.0.4 | CaDiCaL 3.1.0 |
|---|:---:|---:|---:|---:|---:|
| `a` | UNSAT | **0.61 ms** | 0.40 ms | 2.00 ms | >5 s |
| `b` | SAT | T/O (>300 s) | 1 ms | 1.5 s | 3 s |
| `c` | UNSAT | 1.2 ms | - | - | - |
"""


def checkout(tmp, readme=README):
    repo = Path(tmp)
    coll = repo / 'benchmarks' / 'area' / 'coll'
    (coll / 'cnf-orig').mkdir(parents=True)
    (coll / 'README.md').write_text(readme)
    for name in ('a', 'b', 'c'):
        (coll / 'cnf-orig' / f'{name}.cnf.xz').write_bytes(b'')
    return repo


def manifest(declared_b='SAT'):
    return {
        'files': [
            {'source': 'sat-shortcut-challenge', 'path': 'instances/tier1/x.cnf', 'family': 'shortcut-tier1-x',
             'declared': 'UNSAT'},
            {'source': 'SAT-benchmarks', 'path': 'benchmarks/area/coll/cnf-orig/b.cnf.xz', 'family': 'coll',
             'declared': declared_b},
        ],
        'duplicates': [
            {'source': 'SAT-benchmarks', 'path': 'benchmarks/area/coll/cnf-orig/c.cnf.xz', 'family': 'coll',
             'same_formula_as': 'sat-shortcut-challenge:instances/tier1/x.cnf', 'identical_bytes': True},
            {'source': 'SAT-benchmarks', 'path': 'benchmarks/area/coll/cnf-orig/a.cnf.xz', 'family': 'coll',
             'same_formula_as': 'sat-shortcut-challenge:instances/tier1/x.cnf', 'identical_bytes': False},
        ],
    }


class ParseTests(unittest.TestCase):
    def test_times_and_bounds(self):
        self.assertEqual(fp.parse_time('0.59 ms'), (0.59, False))
        self.assertEqual(fp.parse_time('3,254.17 ms'), (3254.17, False))
        self.assertEqual(fp.parse_time('>5 s'), (5000.0, True))
        self.assertEqual(fp.parse_time('T/O (>300 s)'), (300000.0, True))
        self.assertIsNone(fp.parse_time('-'))
        self.assertEqual(fp.resolution_ms('0.59 ms'), 0.01)
        self.assertEqual(fp.resolution_ms('1.5 s'), 100.0)
        self.assertEqual(fp.clean('**0.61 ms**<br>*(fastest)*'), '0.61 ms')

    def test_columns(self):
        self.assertTrue(fp.COLUMN['frobenius'].match('Frobenius 1C (.cnf.xz)'))
        self.assertFalse(fp.COLUMN['frobenius'].match('Frobenius 1C (.aig)'))
        self.assertFalse(fp.COLUMN['frobenius'].match('Frobenius 8C+GPU Solve'))
        self.assertFalse(fp.COLUMN['kissat'].match('Kissat 4.0.4 (14C)'))


class MatchTests(unittest.TestCase):
    def test_rule(self):
        with tempfile.TemporaryDirectory() as tmp:
            rows, readmes, skipped = fp.extract(checkout(tmp))
            self.assertEqual(readmes['area/coll']['host'], 'AMD Ryzen 9 5950X')
            self.assertEqual(skipped, [])
            x, b = fp.match_cells(manifest(), rows, readmes)
        # Reached through two duplicates; the one with identical bytes is compared
        # although the other sorts first by path.
        self.assertEqual([c['instance'] for c in x['cells']], ['c', 'a'])
        self.assertEqual(x['compared'], 0)
        self.assertEqual(x['cells'][0]['frobenius']['raw'], '1.2 ms')
        a = x['cells'][1]
        self.assertEqual((a['frobenius']['raw'], a['frobenius']['ms']), ('0.61 ms', 0.61))
        self.assertEqual(a['kissat']['raw'], '2.00 ms')
        self.assertEqual(a['cadical']['timeout_ms'], 5000.0)
        # A published timeout is kept as a bound.
        self.assertEqual(b['cells'][0]['frobenius']['timeout_ms'], 300000.0)
        self.assertIsNone(b['cells'][0]['frobenius']['ms'])

    def test_skipped_rows(self):
        with tempfile.TemporaryDirectory() as tmp:
            _, _, skipped = fp.extract(checkout(tmp, README + '| `d` | SAT | 1 ms |\n'))
        self.assertEqual(skipped, [{'collection': 'area/coll', 'table': 0, 'row': 'd', 'cells': 3, 'header': 6}])

    def test_refusals(self):
        with tempfile.TemporaryDirectory() as tmp:
            rows, readmes, _ = fp.extract(checkout(tmp))
            with self.assertRaisesRegex(SystemExit, 'published verdict'):
                fp.match_cells(manifest(declared_b='UNSAT'), rows, readmes)
            m = manifest()
            m['duplicates'][0]['same_formula_as'] = 'SAT-benchmarks:benchmarks/area/coll/cnf-orig/b.cnf.xz'
            for r in rows:
                if r['instance'] == 'c':
                    r['inputs'] = ['benchmarks/area/coll/cnf-orig/c.cnf.xz', 'benchmarks/area/coll/cnf-orig/a.cnf.xz']
            with self.assertRaisesRegex(SystemExit, 'several formulas'):
                fp.match_cells(m, rows, readmes)


def compared(doc, path_end):
    f = next(f for f in doc['formulas'] if f['path'].endswith(path_end))
    return f, (f['cells'][f['compared']] if f['compared'] is not None else None)


class EvidenceTests(unittest.TestCase):
    def setUp(self):
        self.cells = json.loads(CELLS.read_text())

    def test_published_cells(self):
        _, c = compared(self.cells, 'dubois20.cnf.xz')
        self.assertEqual((c['collection'], c['frobenius']['raw']), ('random-phase-transition/satlib-dimacs-dubois',
                                                                    '0.59 ms'))
        _, c = compared(self.cells, 'f2_frobenius_n4096.cnf.xz')
        self.assertEqual(c['frobenius']['raw'], '1.35 ms')
        f, c = compared(self.cells, 'instances/tier1/php_10_9.cnf')
        self.assertEqual((c['collection'], c['instance'], c['frobenius']['raw'], c['kissat']['raw']),
                         ('competition-suites/sat-shortcut-challenge-tier1', 'php_10_9', '0.68 ms', '520.38 ms'))
        self.assertEqual(sorted(x['frobenius']['raw'] for x in f['cells']),
                         ['0.61 ms', '0.68 ms', '0.84 ms', '1.94 ms'])
        f, c = compared(self.cells, 'pret60_25.cnf.xz')
        self.assertEqual((f['cells'], c), ([], None))
        self.assertEqual({c['host'] for f in self.cells['formulas'] for c in f['cells']}, {'AMD Ryzen 9 5950X'})

    @unittest.skipUnless((Path(os.environ.get('SAT_BENCHMARKS', Path.home() / 'src/SAT-benchmarks'))
                          / 'benchmarks').is_dir(), 'no SAT-benchmarks checkout')
    def test_map_regenerates(self):
        repo = Path(os.environ.get('SAT_BENCHMARKS', Path.home() / 'src/SAT-benchmarks'))
        if sm.git_revision(repo) != self.cells['source']['revision']:
            self.skipTest('SAT-benchmarks checkout is not at the pinned revision')
        rows, readmes, _ = fp.extract(repo)
        m = json.loads((EVIDENCE / 'sat-structured-manifest.json').read_text())
        self.assertEqual(fp.match_cells(m, rows, readmes), self.cells['formulas'])

    def test_summary_and_page_regenerate(self):
        header, rows = sm.read_records(RAW)
        doc = fp.summarize(header, rows, self.cells, fp.read_calibration(CALIBRATION))
        committed = json.loads(SUMMARY.read_text())
        committed.pop('inputs')
        self.assertEqual(json.loads(json.dumps(doc)), committed)
        # The page and BENCHMARKS.md carry the interim circulant times in place of the full run's.
        interim = sm.splice_interim(RAW, rows, INTERIM_RAW, INTERIM_ONLY)
        doc = fp.summarize(header, rows, self.cells, fp.read_calibration(CALIBRATION))
        doc['interim'] = sm.interim_record(interim, [r for r in rows.values() if r.get('interim')], INTERIM_RAW)
        committed = json.loads(INTERIM_SUMMARY.read_text())
        committed.pop('inputs')
        self.assertEqual(json.loads(json.dumps(doc)), committed)
        page = json.loads(PAGE.read_text())
        self.assertEqual(page, json.loads(fp.harness.page_json(fp.page_data(doc, INTERIM_SUMMARY.name), 1)))
        self.assertEqual(page['note'], fp.NOT_AVAILABLE)
        self.assertEqual(page['tally'], 'excluded')
        # BENCHMARKS.md prints the table `summary` prints.
        self.assertIn(fp.collection_table(doc), (ROOT / 'BENCHMARKS.md').read_text())

    def test_figures(self):
        doc = json.loads(SUMMARY.read_text())
        self.assertEqual((doc['total']['formulas'], doc['total']['published']), (71, 63))
        lower = sorted(e['name'] for e in doc['formulas'] if e.get('ratio', 2) < 1)
        self.assertEqual(lower, ['f2_frobenius_n1024_unsat', 'f2_frobenius_n4096'])
        self.assertAlmostEqual(doc['calibration']['median'], 0.823, places=3)
        self.assertEqual(doc['calibration']['runs'], 46)


if __name__ == '__main__':
    unittest.main()
