#!/usr/bin/env python3
"""Check the SAT comparison's parsing, model checks, round rotation, timeout
skipping, findings, resume refusal and summary rules on synthetic records."""
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import tempfile
import types
import unittest
from unittest import mock

import sat_matched_comparison as sm

CNF = b'c tiny\np cnf 3 3\n1 2 0\n-1 3 0\n-2 -3 0\n'


def rec(outcome='solved', answer='UNSAT', wall_ns=5_000_000, **extra):
    return {'outcome': outcome, 'answer': answer, 'wall_ns': wall_ns, 'exit': 20 if answer == 'UNSAT' else 10,
            'killed': outcome == 'timeout', **extra}


def ergodis(native_ns=1_000_000, **extra):
    return rec(native_ns=native_ns, certificate_sha256='c', **extra)


def base(self_s=0.5, resolution=0.01, **extra):
    return rec(self_s=self_s, self_resolution_s=resolution, **extra)


def row(rounds, declared='UNSAT', family='php', certificates=None, path='a.cnf'):
    r = {'path': path, 'family': family, 'declared': declared, 'rounds': rounds,
         'certificates': {'c': None} if certificates is None else certificates}
    r['findings'] = sm.findings_of(r)
    return r


def full_round(e=None, k=None, c=None, m=None):
    return {'ergodis': e or ergodis(), 'kissat': k or base(), 'cadical': c or base(),
            'cryptominisat': m or base()}


class ParsingTests(unittest.TestCase):
    def test_cnf_and_models(self):
        parsed = sm.parse_cnf(CNF)
        self.assertEqual(parsed[0], 3)
        self.assertTrue(sm.check_model(parsed, [1, -2, 3]))
        self.assertFalse(sm.check_model(parsed, [1, 2, 3]))
        self.assertFalse(sm.check_model(parsed, [1, -1, 3]))
        self.assertFalse(sm.check_model(parsed, [4]))
        with self.assertRaises(ValueError):
            sm.parse_cnf(b'p cnf 3 2\n1 0\n')
        with self.assertRaises(ValueError):
            sm.parse_cnf(b'p cnf 1 1\n2 0\n')

    def test_solver_output(self):
        out = 's SATISFIABLE\nv 1 -2\nv 3 0\nc process-time:   0.25 seconds\n'
        self.assertEqual(sm.answer_of(out, 10), 'SAT')
        self.assertIsNone(sm.answer_of(out, 0))
        self.assertEqual(sm.model_literals(out), [1, -2, 3])
        self.assertEqual(sm.self_time('kissat', out), (0.25, 0.01, '0.25'))
        late = 'c process-time:                             2s               2.29 seconds\n'
        self.assertEqual(sm.self_time('kissat', late)[0], 2.29)
        cadical = 'c total process time since initialization:         1.50    seconds\n'
        self.assertEqual(sm.self_time('cadical', cadical)[0], 1.5)
        cms = 'c Total time (this thread) : 0.00        \n'
        self.assertEqual(sm.self_time('cryptominisat', cms)[:2], (0.0, 0.01))
        self.assertIsNone(sm.self_time('kissat', 's UNSATISFIABLE\n'))

    def test_parity_assignment(self):
        cert = {'variables': 3, 'witness': {'Sat': {'assignment': [0b101]}}}
        self.assertEqual(sm.parity_literals(cert), [1, -2, 3])

    def test_classify(self):
        self.assertEqual(sm.classify({'killed': True, 'wall_ns': 1, 'exit': -9}, None, 1), 'timeout')
        self.assertEqual(sm.classify({'killed': False, 'wall_ns': 2e9, 'exit': 20}, 'UNSAT', 1), 'timeout')
        self.assertEqual(sm.classify({'killed': False, 'wall_ns': 1, 'exit': 20}, 'UNSAT', 1), 'solved')
        self.assertEqual(sm.classify({'killed': False, 'wall_ns': 1, 'exit': 1}, None, 1), 'refused')
        self.assertEqual(sm.classify({'killed': False, 'wall_ns': 1, 'exit': -11}, None, 1), 'crash')

    def test_gate_family_names(self):
        for path in ('instances/tier1/cec_adder_8b_rc_vs_ks.cnf', 'instances/tier1/chessboard_6x6_unsat.cnf',
                     'benchmarks/cryptography/sha256-64r-nonce-scaling/cnf-converted/x.cnf.xz'):
            self.assertTrue(sm.GATE_FAMILY.search(path), path)
        self.assertFalse(sm.GATE_FAMILY.search('instances/tier1/php_8_7.cnf'))


class FindingTests(unittest.TestCase):
    def test_clean_row(self):
        self.assertEqual(row([full_round()])['findings'], [])

    def test_wrong_disagree_and_unstable(self):
        r = row([full_round(k=base(answer='SAT')), full_round()])
        self.assertEqual(r['findings'], ['disagree', 'kissat-unstable-answer', 'kissat-wrong'])

    def test_rejected_model_certificate_and_undecided(self):
        r = row([full_round(e=ergodis(outcome='refused', answer=None),
                            c=base(answer='SAT', model_checked=False))], declared='SAT',
                certificates={'c': 'rejected'})
        self.assertIn('cadical-model-rejected', r['findings'])
        self.assertIn('ergodis-undecided', r['findings'])
        self.assertIn('ergodis-certificate-rejected', r['findings'])

    def test_timeout_is_no_finding(self):
        r = row([full_round(m=base(outcome='timeout', answer=None))])
        self.assertEqual(r['findings'], [])


class RoundTests(unittest.TestCase):
    def test_rotation_covers_every_position(self):
        orders = [sm.order_of(0, r) for r in range(4)]
        for position in range(4):
            self.assertEqual({o[position] for o in orders}, set(sm.ARMS))
        self.assertNotEqual(sm.order_of(0, 0), sm.order_of(1, 0))

    def test_timed_out_pair_is_not_repeated(self):
        calls = []

        def baseline(arm, *a):
            calls.append(arm)
            return base(outcome='timeout', answer=None) if arm == 'kissat' else base()

        def example(*a):
            calls.append('ergodis')
            return {**ergodis(), '_certificate': ({}, b'{}')}
        args = types.SimpleNamespace(rounds=3, timeout_s=1.0, gnu_time='time', cpu=0)
        f = {'path': 'a.cnf', 'source': 's', 'family': 'php', 'example': 'clique', 'cnf_sha256': 'x',
             'normalized_sha256': 'y', 'declared': 'UNSAT'}
        with mock.patch.object(sm, 'baseline_sample', side_effect=baseline), \
                mock.patch.object(sm, 'ergodis_sample', side_effect=example), \
                mock.patch.object(sm, 'check_certificate', return_value=None) as check:
            exes = dict.fromkeys(('clique', *sm.BASELINES), 'x')
            r = sm.run_input(0, f, args, exes, Path('a.cnf'), None, Path('.'))
        self.assertEqual(calls.count('kissat'), 1)
        self.assertEqual(calls.count('cadical'), 3)
        self.assertEqual(calls.count('ergodis'), 3)
        self.assertEqual(r['rounds'][1]['kissat'], {'skipped': 'timed out in an earlier round'})
        self.assertEqual(check.call_count, 1)  # one distinct certificate, checked once
        self.assertEqual(r['findings'], [])


class SummaryTests(unittest.TestCase):
    def test_per_file_and_resolution(self):
        r = row([full_round(k=base(self_s=0.0)), full_round(k=base(self_s=0.01)), full_round(k=base(self_s=0.0))])
        k = sm.per_file(r, 'kissat', 300)
        self.assertEqual(k['status'], 'decided')
        self.assertTrue(k['below_resolution'])
        self.assertEqual(k['range'], (0.0, 0.015))
        e = sm.per_file(r, 'ergodis', 300)
        self.assertEqual(e['s'], 0.001)
        # A 0.00 s median is below Kissat's clock resolution: no ranking, not a tie.
        self.assertIsNone(sm.rank(e, k))
        # Unless Ergodis is slower than the reading's upper bound in every round.
        zero = sm.per_file(row([full_round(k=base(self_s=0.0))]), 'kissat', 300)
        late = sm.per_file(row([full_round(e=ergodis(native_ns=6_000_000))]), 'ergodis', 300)
        self.assertEqual(sm.rank(late, zero), 1)
        self.assertIsNone(sm.rank(sm.per_file(row([full_round(e=ergodis(native_ns=4_000_000))]), 'ergodis', 300),
                                  zero))
        # A nonzero reading whose widened range overlaps Ergodis is a tie.
        near = sm.per_file(row([full_round(e=ergodis(native_ns=12_000_000), k=base(self_s=0.01))]), 'kissat', 300)
        far = sm.per_file(row([full_round(k=base(self_s=0.01))]), 'kissat', 300)
        slow = sm.per_file(row([full_round(e=ergodis(native_ns=12_000_000))]), 'ergodis', 300)
        self.assertEqual(sm.rank(slow, near), 0)
        self.assertEqual(sm.rank(e, far), -1)
        # A baseline that alone decides is faster, whatever its reading.
        undecided = sm.per_file(row([full_round(e=ergodis(outcome='timeout', answer=None))]), 'ergodis', 300)
        self.assertEqual(sm.rank(undecided, k), 1)

    def test_below_resolution_is_counted_apart(self):
        header = {'timeout_s': 300, 'rounds': 1, 'manifest': 'm.json', 'manifest_sha256': 'h', 'files': 2,
                  'host': {'cpu': 0, 'model': 'test'}, 'boundary': {},
                  'executables': {a: {'exe': a, 'sha256': '0' * 64, 'version': '1'}
                                  for a in ('parity', 'clique', *sm.BASELINES)}}
        rows = [row([full_round(k=base(self_s=0.0))], path='a'), row([full_round(k=base(self_s=0.2))], path='b')]
        kissat = sm.summarize(header, rows)['families'][-1]['baselines']['kissat']
        self.assertEqual((kissat['both'], kissat['below_resolution'], kissat['ratio_files']), (2, 1, 1))
        self.assertEqual((kissat['ergodis_faster'], kissat['baseline_faster'], kissat['tied']), (1, 0, 0))
        self.assertAlmostEqual(kissat['ratio'], 200.0)
        # The geometric means cover the ranked pair only, so their quotient is the ratio.
        self.assertAlmostEqual(kissat['ergodis_ratio_geomean_s'], 0.001)
        self.assertAlmostEqual(kissat['ratio_geomean_s'], 0.2)

    def test_geometric_means_reproduce_the_ratio(self):
        header = {'timeout_s': 300, 'rounds': 1, 'manifest': 'm.json', 'manifest_sha256': 'h', 'files': 4,
                  'host': {'cpu': 0, 'model': 'test'}, 'boundary': {},
                  'executables': {a: {'exe': a, 'sha256': '0' * 64, 'version': '1'}
                                  for a in ('parity', 'clique', *sm.BASELINES)}}
        rows = [row([full_round(e=ergodis(native_ns=n, wall_ns=w), k=base(self_s=s, wall_ns=bw))], path=p)
                for p, n, s, w, bw in (('a', 1_000_000, 0.3, 4_000_000, 300_000_000),
                                       ('b', 20_000, 0.02, 3_000_000, 30_000_000),
                                       ('c', 400_000, 7.5, 5_000_000, 7_500_000_000),
                                       ('d', 30_000, 0.0, 3_000_000, 2_000_000))]
        kissat = sm.summarize(header, rows)['families'][-1]['baselines']['kissat']
        self.assertEqual((kissat['ratio_files'], kissat['below_resolution']), (3, 1))
        self.assertAlmostEqual(kissat['ratio_geomean_s'] / kissat['ergodis_ratio_geomean_s'], kissat['ratio'])
        # The ranked wall ratio leaves out the below-resolution pair; the full one keeps it.
        self.assertEqual((kissat['ranked_process_wall_files'], kissat['process_wall_files']), (3, 4))
        self.assertAlmostEqual(kissat['ranked_process_wall_ratio'], (75 * 10 * 1500) ** (1 / 3))

    def test_timeout_par2_and_rejected(self):
        r = row([full_round(k=base(outcome='timeout', answer=None)),
                 {**full_round(), 'kissat': {'skipped': 'timed out in an earlier round'}}],
                certificates={'c': 'bad'})
        k = sm.per_file(r, 'kissat', 300)
        self.assertEqual((k['status'], k['par2'], k['rounds']), ('timeout', 600, 1))
        self.assertEqual(sm.per_file(r, 'ergodis', 300)['status'], 'rejected')

    def test_family_tables(self):
        header = {'timeout_s': 300, 'rounds': 1, 'manifest': 'm.json', 'manifest_sha256': 'h', 'files': 2,
                  'host': {'cpu': 0, 'model': 'test'}, 'boundary': {},
                  'executables': {a: {'exe': a, 'sha256': '0' * 64, 'version': '1'}
                                  for a in ('parity', 'clique', *sm.BASELINES)}}
        rows = [row([full_round(e=ergodis(native_ns=1_000_000), k=base(self_s=0.1))], path='a'),
                row([full_round(e=ergodis(native_ns=10_000_000), k=base(outcome='timeout', answer=None))],
                    family='tseitin', path='b')]
        doc = sm.summarize(header, rows)
        total = doc['families'][-1]
        self.assertEqual(total['family'], 'Total')
        self.assertEqual(total['ergodis']['decided'], 2)
        kissat = total['baselines']['kissat']
        self.assertEqual((kissat['decided'], kissat['timeouts'], kissat['both']), (1, 1, 1))
        self.assertAlmostEqual(kissat['ratio'], 100.0)
        self.assertEqual((kissat['ergodis_faster'], kissat['baseline_faster'], kissat['tied']), (2, 0, 0))
        self.assertAlmostEqual(kissat['par2_s'], (0.1 + 600) / 2)
        self.assertEqual(doc['label'], sm.LABEL)

    def test_refused_baseline_is_noted(self):
        header = {'timeout_s': 300, 'rounds': 1, 'manifest': 'm.json', 'manifest_sha256': 'h', 'files': 1,
                  'host': {'cpu': 0, 'model': 'test'}, 'boundary': {},
                  'executables': {a: {'exe': a, 'sha256': '0' * 64, 'version': '1'}
                                  for a in ('parity', 'clique', *sm.BASELINES)}}
        refused = base(outcome='refused', answer=None, error='bad DIMACS')
        doc = sm.summarize(header, [row([full_round(m=refused)])])
        self.assertEqual(doc['notes'], [{'arm': 'cryptominisat', 'outcome': 'refused', 'path': 'a.cnf',
                                         'error': 'bad DIMACS'}])
        self.assertEqual(doc['families'][0]['baselines']['cryptominisat']['decided'], 0)


class ResumeTests(unittest.TestCase):
    def test_torn_last_line_and_foreign_schema(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / 'out.jsonl'
            path.write_text(json.dumps({'schema': sm.SCHEMA}) + '\n{"path": "a", "rou')
            with self.assertRaises(SystemExit):
                sm.read_records(path)
            path.write_text(json.dumps({'schema': 'smt-compare.v3'}) + '\n')
            with self.assertRaises(SystemExit):
                sm.read_records(path)

    def test_changed_protocol_is_refused(self):
        header = {'schema': sm.SCHEMA, 'manifest_sha256': 'h', 'families': None, 'timeout_s': 300, 'rounds': 3,
                  'arms': list(sm.ARMS), 'ergodis_revision': 'r',
                  'executables': {'kissat': {'sha256': 'a'}}, 'host': {'host_id': 'x'}}
        changed = {**header, 'executables': {'kissat': {'sha256': 'b'}}}
        sm.require_same_cohort(sm.cohort(header), sm.cohort(header), protocol_fields=sm.PROTOCOL)
        with self.assertRaises(ValueError):
            sm.require_same_cohort(sm.cohort(changed), sm.cohort(header), protocol_fields=sm.PROTOCOL)


class SummaryOutputTests(unittest.TestCase):
    def test_markdown_and_json(self):
        header = {'schema': sm.SCHEMA, 'timeout_s': 300, 'rounds': 1, 'manifest': 'm.json', 'manifest_sha256': 'h',
                  'files': 1, 'host': {'cpu': 0, 'model': 'test'}, 'boundary': {}, 'ergodis_revision': 'r',
                  'executables': {a: {'exe': a, 'sha256': '0' * 64, 'version': '1'}
                                  for a in ('parity', 'clique', *sm.BASELINES)}}
        with tempfile.TemporaryDirectory() as d:
            raw, out, proofs = Path(d) / 'raw.jsonl', Path(d) / 'summary.json', Path(d) / 'proofs.jsonl'
            raw.write_text(json.dumps(header) + '\n' + json.dumps(row([full_round()])) + '\n')
            raw_sha = hashlib.sha256(raw.read_bytes()).hexdigest()
            proofs.write_text(json.dumps({'kind': 'header', 'raw_sha256': raw_sha}) + '\n' +
                              json.dumps({'path': 'a.cnf', 'arm': 'kissat', 'status': 'rejected'}) + '\n' +
                              json.dumps({'path': 'a.cnf', 'arm': 'cadical', 'status': 'verified'}) + '\n')
            text = io.StringIO()
            with contextlib.redirect_stdout(text):
                sm.summary(types.SimpleNamespace(input=raw, json=out, proofs=proofs, resolve=None))
            doc = json.loads(out.read_text())
        self.assertIn('FINDING kissat-proof-rejected: a.cnf', text.getvalue())
        self.assertEqual(doc['families'][0]['baselines']['cadical']['proofs'], {'verified': 1})
        self.assertIn('Against CryptoMiniSat', text.getvalue())
        self.assertIn(sm.LABEL, text.getvalue())
        self.assertEqual(doc['raw']['file'], 'raw.jsonl')
        self.assertEqual(doc['families'][0]['family'], 'php')
        self.assertIn(sm.COHORT, text.getvalue())

    def test_proofs_from_another_comparison_are_refused_and_missing_ones_listed(self):
        header = {'schema': sm.SCHEMA, 'timeout_s': 300, 'rounds': 1, 'manifest': 'm.json', 'manifest_sha256': 'h',
                  'files': 1, 'host': {'cpu': 0, 'model': 'test'}, 'boundary': {}, 'ergodis_revision': 'r',
                  'executables': {a: {'exe': a, 'sha256': '0' * 64, 'version': '1'}
                                  for a in ('parity', 'clique', *sm.BASELINES)}}
        with tempfile.TemporaryDirectory() as d:
            raw, proofs = Path(d) / 'raw.jsonl', Path(d) / 'proofs.jsonl'
            raw.write_text(json.dumps(header) + '\n' + json.dumps(row([full_round()])) + '\n')
            proofs.write_text(json.dumps({'kind': 'header', 'raw_sha256': 'other'}) + '\n')
            with self.assertRaises(SystemExit):
                sm.read_proofs(proofs, raw)
            raw_sha = hashlib.sha256(raw.read_bytes()).hexdigest()
            proofs.write_text(json.dumps({'kind': 'header', 'raw_sha256': raw_sha}) + '\n' +
                              json.dumps({'path': 'a.cnf', 'arm': 'cadical', 'status': 'verified'}) + '\n')
            doc = sm.summarize(header, [row([full_round()])], sm.read_proofs(proofs, raw))
        self.assertEqual(doc['proofs_missing'], [{'path': 'a.cnf', 'arm': 'kissat'}])
        self.assertEqual(doc['families'][0]['baselines']['kissat']['proofs'], {'missing': 1})


HEADER = {'timeout_s': 300, 'rounds': 1, 'manifest': 'm.json', 'manifest_sha256': 'h', 'files': 1,
          'host': {'cpu': 0, 'model': 'test'}, 'boundary': {},
          'executables': {a: {'exe': a, 'sha256': '0' * 64, 'version': '1'} for a in ('parity', 'clique', *sm.BASELINES)}}


class InputTests(unittest.TestCase):
    def test_normalized_copy_puts_one_clause_per_line(self):
        split = b'c note\np cnf 3 2\n1 -2\n 3 0 -1\n0\n'
        parsed = sm.parse_cnf(split)
        self.assertEqual(sm.normalized(parsed), b'p cnf 3 2\n1 -2 3 0\n-1 0\n')
        self.assertEqual(sm.parse_cnf(sm.normalized(parsed)), parsed)

    def test_formula_key_ignores_clause_and_literal_order(self):
        a = sm.parse_cnf(b'p cnf 3 2\n1 -2 0\n3 0\n')
        b = sm.parse_cnf(b'c other comments\np cnf 3 2\n3 0\n-2 1 0\n')
        self.assertEqual(sm.formula_key(a), sm.formula_key(b))
        self.assertNotEqual(sm.formula_key(a), sm.formula_key(sm.parse_cnf(b'p cnf 4 2\n1 -2 0\n3 0\n')))
        self.assertNotEqual(sm.formula_key(a), sm.formula_key(sm.parse_cnf(b'p cnf 3 2\n1 -2 0\n-3 0\n')))

    def test_dedupe_precedence(self):
        rows = [('SAT-benchmarks', 'benchmarks/competition-suites/dense-solver-public/cnf-orig/hole7.cnf.xz'),
                ('SAT-benchmarks', 'benchmarks/combinatorial/aloul-dac02-bench/cnf-orig/hole7.cnf.xz'),
                ('SAT-benchmarks', 'benchmarks/combinatorial/satlib-dimacs-phole/cnf-orig/hole7.cnf.xz'),
                ('sat-shortcut-challenge', 'instances/tier1/php_8_7.cnf')]
        ordered = sorted(rows, key=lambda r: sm.precedence(*r))
        self.assertEqual([r[1].split('/')[-3] if r[0] != 'sat-shortcut-challenge' else 'shortcut' for r in ordered],
                         ['shortcut', 'satlib-dimacs-phole', 'aloul-dac02-bench', 'dense-solver-public'])


class StatusTests(unittest.TestCase):
    def test_a_timeout_in_any_round_makes_the_pair_a_timeout(self):
        r = row([full_round(k=base(self_s=0.2)), full_round(k=base(outcome='timeout', answer=None)),
                 {**full_round(), 'kissat': {'skipped': 'timed out in an earlier round'}}])
        k = sm.per_file(r, 'kissat', 300)
        self.assertEqual((k['status'], k['s'], k['solved_s'], k['par2']), ('timeout', None, [0.2], 600))
        doc = sm.summarize(HEADER, [r])
        kissat = doc['families'][-1]['baselines']['kissat']
        self.assertEqual((kissat['decided'], kissat['timeouts'], kissat['excluded']), (0, 1, 0))

    def test_solve_without_a_reading_is_untimed_and_a_finding(self):
        r = row([full_round(c=base(self_s=None))])
        self.assertIn('cadical-untimed', r['findings'])
        self.assertEqual(sm.per_file(r, 'cadical', 300)['status'], 'untimed')

    def test_refused_pair_is_left_out_of_ranking_and_par2(self):
        refused = base(outcome='refused', answer=None, error='bad DIMACS')
        rows = [row([full_round(m=refused)], path='a'), row([full_round(m=base(self_s=0.5))], path='b')]
        cms = sm.summarize(HEADER, rows)['families'][-1]['baselines']['cryptominisat']
        self.assertEqual((cms['decided'], cms['excluded'], cms['ergodis_faster']), (1, 1, 1))
        self.assertAlmostEqual(cms['par2_s'], 0.5)
        self.assertAlmostEqual(cms['ergodis_par2_s'], 0.001)

    def test_malformed_parity_output_is_a_finding(self):
        rec = {'exit': 0, 'killed': False, 'wall_ns': 1, 'cpu_ms': 0, 'maxrss_kib': 1}
        out = b'{"variables": 1, "clauses": 1}\n'
        err = b'{"elapsed_ns": 5}\n'
        with mock.patch.object(sm, 'run_captured', return_value=(rec, out, err)):
            sample = sm.ergodis_sample('x', 'parity', 'a.cnf', 1.0, 'time', None)
        self.assertIsNone(sample['answer'])
        self.assertIn('witness', sample['malformed'])
        found = row([full_round(e=sample)])['findings']
        self.assertIn('ergodis-malformed-output', found)
        self.assertIn('ergodis-undecided', found)


class ResumeThroughCompareTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        d = Path(self.dir.name)
        files = [{'path': p, 'source': 'sat-shortcut-challenge', 'family': 'php', 'example': 'clique',
                  'cnf_sha256': 'x', 'normalized_sha256': 'y', 'declared': 'UNSAT'} for p in ('a.cnf', 'b.cnf')]
        (d / 'm.json').write_text(json.dumps({'schema': sm.MANIFEST_SCHEMA, 'sources': {}, 'files': files}))
        self.args = types.SimpleNamespace(
            manifest=d / 'm.json', family=None, sat_benchmarks=d, shortcut=d, xor='x', clique='c', kissat='k',
            cadical='d', cryptominisat='m', cpu=0, timeout_s=300.0, rounds=1, ergodis_revision='r', gnu_time='t',
            stop_on_finding=True, output=d / 'out.jsonl')
        identity = {'exe': 'e', 'sha256': 'h', 'version': 'v 1'}
        self.patches = [mock.patch.object(sm, 'machine_record', return_value={'host_id': 'x'}),
                        mock.patch.object(sm, 'pin_harness', return_value=[1]),
                        mock.patch.object(sm, 'solver_identity', side_effect=lambda *a: dict(identity)),
                        mock.patch.object(sm, 'git_revision', return_value='g'),
                        mock.patch.object(sm, 'materialize', side_effect=lambda f, r, w: (w / f['path'], None))]
        for p in self.patches:
            p.start()

    def tearDown(self):
        for p in self.patches:
            p.stop()
        self.dir.cleanup()

    def run_compare(self, calls):
        def run_input(index, f, args, exes, cnf, parsed, work):
            calls.append(f['path'])
            cnf.write_text('')
            return {**row([full_round()], path=f['path'])}
        with mock.patch.object(sm, 'run_input', side_effect=run_input), contextlib.redirect_stdout(io.StringIO()):
            sm.compare(self.args)

    def test_resume_skips_finished_files_and_refuses_a_changed_protocol(self):
        calls = []
        self.run_compare(calls)
        lines = self.args.output.read_text().splitlines()
        self.args.output.write_text('\n'.join(lines[:2]) + '\n')  # as if interrupted after the first file
        self.run_compare(calls)
        self.assertEqual(calls, ['a.cnf', 'b.cnf', 'b.cnf'])
        kinds = [json.loads(l).get('kind') for l in self.args.output.read_text().splitlines()]
        self.assertEqual(kinds, [None, None, 'resume', None])
        self.args.timeout_s = 60.0
        with self.assertRaises(SystemExit):
            self.run_compare(calls)


class ProofResumeTests(unittest.TestCase):
    def test_resume_skips_the_header_and_refuses_another_comparison(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            (d / 'm.json').write_text(json.dumps({'files': [{'path': 'a.cnf'}]}))
            for name in ('k', 'c'):
                (d / name).write_text(name)
            exes = {'kissat': {'sha256': hashlib.sha256(b'k').hexdigest()},
                    'cadical': {'sha256': hashlib.sha256(b'c').hexdigest()}}
            header = {'schema': sm.SCHEMA, 'timeout_s': 300,
                      'manifest_sha256': hashlib.sha256((d / 'm.json').read_bytes()).hexdigest(), 'executables': exes}
            raw = d / 'raw.jsonl'
            raw.write_text(json.dumps(header) + '\n' + json.dumps(row([full_round()])) + '\n')
            work = d / 'work'
            work.mkdir()
            args = types.SimpleNamespace(input=raw, manifest=d / 'm.json', sat_benchmarks=d, shortcut=d,
                                         kissat=d / 'k', cadical=d / 'c', drat_trim=d / 'k', cpu=0,
                                         check_timeout_s=10.0, work_dir=work, gnu_time='t', stop_on_finding=True,
                                         output=d / 'proofs.jsonl')
            calls = []

            def proof(arm, *a):
                calls.append(arm)
                return {'status': 'verified'}

            def materialize(f, roots, w):
                (w / 'a.cnf').write_text('')
                return w / 'a.cnf', None
            with mock.patch.object(sm, 'proof_sample', side_effect=proof), \
                    mock.patch.object(sm, 'materialize', side_effect=materialize), \
                    mock.patch.object(sm, 'solver_identity', return_value={'sha256': 'd'}), \
                    contextlib.redirect_stdout(io.StringIO()):
                sm.proofs(args)
                lines = args.output.read_text().splitlines()
                args.output.write_text('\n'.join(lines[:2]) + '\n')  # header and the Kissat proof
                sm.proofs(args)
                self.assertEqual(calls, ['kissat', 'cadical', 'cadical'])
                args.check_timeout_s = 20.0
                with self.assertRaises(SystemExit):
                    sm.proofs(args)
                args.check_timeout_s = 10.0
            with mock.patch.object(sm, 'solver_identity', return_value={'sha256': 'other drat-trim'}), \
                    contextlib.redirect_stdout(io.StringIO()):
                with self.assertRaises(SystemExit):
                    sm.proofs(args)
            with mock.patch.object(sm, 'solver_identity', return_value={'sha256': 'd'}), \
                    contextlib.redirect_stdout(io.StringIO()):
                raw.write_text(raw.read_text() + '\n')
                with self.assertRaises(SystemExit):
                    sm.proofs(args)


HOST = {'host_id': 'h', 'cpu_model': 'test', 'measured_cpu': {'cpu': 3, 'governor': 'performance'}}


class ResolveTests(unittest.TestCase):
    def setUp(self):
        self.header = {**HEADER, 'schema': sm.SCHEMA, 'ergodis_revision': 'r', 'host': HOST}
        # Kissat reads 0.00 s in two of three rounds: its median is 0, so it is below resolution.
        rounds = [full_round(k=base(self_s=t), c=base(self_s=0.02)) for t in (0.0, 0.0, 0.01)]
        self.rows = {'a.cnf': row(rounds)}
        self.samples = [{'file': {'cpu_us': f}, 'floor': {'cpu_us': b}}
                        for f, b in ((1000, 900), (1100, 800), (1200, 1100))]

    def test_pairs_match_the_summary_column(self):
        self.assertEqual(sm.below_resolution_pairs(self.header, self.rows), [('a.cnf', 'kissat')])
        doc = sm.summarize(self.header, self.rows.values())
        self.assertEqual(doc['families'][0]['baselines']['kissat']['below_resolution'], 1)

    def test_summary_medians_and_findings(self):
        resolved = {('a.cnf', 'kissat'): {'path': 'a.cnf', 'arm': 'kissat', 'samples': self.samples,
                                           'findings': []}}
        doc = sm.summarize(self.header, self.rows.values(), None, resolved)
        r = doc['families'][0]['baselines']['kissat']['resolved']
        # Above floor is the median of the per-round differences 100, 300 and 100.
        self.assertEqual(r, {'files': 1, 'missing': 0, 'ergodis_median_us': 1000, 'cpu_median_us': 1100,
                             'floor_median_us': 900, 'above_floor_median_us': 100})
        # The re-measured pair stays out of the main ranking and ratio.
        self.assertEqual(doc['families'][0]['baselines']['kissat']['ratio_files'], 0)
        self.assertEqual(sm.summarize(self.header, self.rows.values(), None, {})['families'][0]['baselines']
                         ['kissat']['resolved']['missing'], 1)
        resolved[('a.cnf', 'kissat')]['findings'] = ['answer-differs']
        doc = sm.summarize(self.header, self.rows.values(), None, resolved)
        self.assertIn({'path': 'a.cnf', 'findings': ['kissat-resolve-answer-differs']}, doc['findings'])

    def test_summary_output_and_refusals(self):
        with tempfile.TemporaryDirectory() as d:
            raw, out = Path(d) / 'raw.jsonl', Path(d) / 'resolve.jsonl'
            raw.write_text(json.dumps(self.header) + '\n' + json.dumps(self.rows['a.cnf']) + '\n')
            out.write_text(json.dumps({'kind': 'header', 'raw_sha256': 'other', 'host': HOST}) + '\n')
            with self.assertRaises(SystemExit):
                sm.read_resolve(out, raw, self.header)
            head = {'kind': 'header', 'raw_sha256': hashlib.sha256(raw.read_bytes()).hexdigest(), 'rounds': 3,
                    'started': 't', 'load_1m': 1.0,
                    'host': {**HOST, 'measured_cpu': {'cpu': 3, 'governor': 'powersave'}}}
            pair = {'path': 'a.cnf', 'arm': 'kissat', 'samples': self.samples, 'findings': []}
            out.write_text(json.dumps(head) + '\n' + json.dumps(pair) + '\n')
            with self.assertRaises(SystemExit):
                sm.read_resolve(out, raw, self.header)
            head['host'] = HOST
            out.write_text(json.dumps(head) + '\n' + json.dumps(pair) + '\n')
            text = io.StringIO()
            with contextlib.redirect_stdout(text):
                sm.summary(types.SimpleNamespace(input=raw, json=None, proofs=None, resolve=out))
        self.assertIn(sm.RESOLVE_NOTE, text.getvalue())
        self.assertIn('| php    | Kissat |     1 |           1000 |              1100 |                  900 |'
                      '                100 |', text.getvalue())
        self.assertNotIn('Solver / Ergodis', text.getvalue())

    def test_pair_findings(self):
        replies = iter([])

        def spawn(argv, cpu, away, limit_s, out):
            rec, stdout = next(replies)
            out.write(stdout.encode())
            return dict(rec)
        ok = {'exit': 10, 'killed': False, 'wall_ns': 1, 'cpu_us': 5}
        sat = (ok, 's SATISFIABLE\nv 1 0\nc process-time: 0.00 seconds\n')
        bad_model = (ok, 's SATISFIABLE\nv -1 0\n')
        unsat = ({**ok, 'exit': 20}, 's UNSATISFIABLE\n')
        killed = ({**ok, 'exit': -9, 'killed': True}, '')
        parsed = sm.parse_cnf(b'p cnf 1 1\n1 0\n')
        run = lambda answer, rounds: sm.resolve_pair('kissat', 'k', 'f', parsed, 'fl', answer, rounds, 3, {0}, 1)  # noqa: E731
        with mock.patch.object(sm, 'spawn_measured', side_effect=spawn):
            replies = iter([unsat, sat, sat, unsat])  # round 0: file, floor; round 1: floor, file
            samples, found = run('UNSAT', 2)
            self.assertEqual(found, [])
            replies = iter([sat, sat])
            self.assertEqual(run('SAT', 1)[0][0]['file']['self_s'], 0.0)
            replies = iter([sat, unsat])
            self.assertEqual(run('UNSAT', 1)[1], ['answer-differs', 'floor-not-sat'])
            replies = iter([bad_model, sat])
            self.assertEqual(run('SAT', 1)[1], ['model-rejected'])
            replies = iter([killed, killed])
            self.assertEqual(run('UNSAT', 1)[1], ['floor-timeout', 'timeout'])


    def test_resolve_refuses_wrappers_other_hosts_and_other_round_counts(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            (d / 'm.json').write_text(json.dumps({'files': [{'path': 'a.cnf'}]}))
            exes = {}
            for arm in sm.BASELINES:
                (d / arm).write_bytes(b'#!/bin/sh\n')
                exes[arm] = {'sha256': hashlib.sha256(b'#!/bin/sh\n').hexdigest()}
            header = {**self.header, 'manifest_sha256': hashlib.sha256((d / 'm.json').read_bytes()).hexdigest(),
                      'executables': exes}
            raw = d / 'raw.jsonl'
            raw.write_text(json.dumps(header) + '\n' + json.dumps(self.rows['a.cnf']) + '\n')
            args = types.SimpleNamespace(input=raw, manifest=d / 'm.json', sat_benchmarks=d, shortcut=d,
                                         kissat=d / 'kissat', cadical=d / 'cadical',
                                         cryptominisat=d / 'cryptominisat', cpu=3, rounds=21,
                                         stop_on_finding=True, output=d / 'resolve.jsonl')
            with self.assertRaisesRegex(SystemExit, 'not an ELF'):
                sm.resolve(args)
            for arm in sm.BASELINES:
                (d / arm).write_bytes(b'\x7fELF')
                exes[arm]['sha256'] = hashlib.sha256(b'\x7fELF').hexdigest()
            raw.write_text(json.dumps(header) + '\n' + json.dumps(self.rows['a.cnf']) + '\n')
            other = {**HOST, 'host_id': 'elsewhere'}
            with mock.patch.object(sm, 'machine_record', return_value=other), \
                    self.assertRaisesRegex(SystemExit, 'host_id'):
                sm.resolve(args)
            args.output.write_text(json.dumps({'kind': 'header', 'raw_sha256':
                                               hashlib.sha256(raw.read_bytes()).hexdigest(), 'rounds': 11,
                                               'scripts': sm.script_hashes(sm.__file__), 'host': HOST}) + '\n')
            with mock.patch.object(sm, 'machine_record', return_value=HOST), \
                    self.assertRaisesRegex(SystemExit, 'round count'):
                sm.resolve(args)


class SpawnTests(unittest.TestCase):
    def script(self, d, body):
        path = Path(d) / 'solver'
        path.write_text('#!/bin/sh\n' + body)
        path.chmod(0o755)
        return str(path)

    def test_runs_on_the_cpu_and_restores_affinity(self):
        away = os.sched_getaffinity(0)
        if len(away) < 2:
            self.skipTest('needs two CPUs to tell the pinned CPU from the harness set')
        cpu = max(away)
        with tempfile.TemporaryDirectory() as d, tempfile.TemporaryFile() as out:
            rec = sm.spawn_measured([self.script(d, 'grep Cpus_allowed_list /proc/self/status\nexit 10\n')],
                                    cpu, away, 10, out)
            out.seek(0)
            self.assertIn(f'Cpus_allowed_list:\t{cpu}\n', out.read().decode())
        self.assertEqual((rec['exit'], rec['killed']), (10, False))
        self.assertGreater(rec['cpu_us'], 0)
        self.assertEqual(os.sched_getaffinity(0), away)
        with tempfile.TemporaryFile() as out, self.assertRaises(OSError):
            sm.spawn_measured(['/nonexistent/solver'], cpu, away, 10, out)
        self.assertEqual(os.sched_getaffinity(0), away)

    def test_deadline_kills(self):
        away = os.sched_getaffinity(0)
        with tempfile.TemporaryDirectory() as d, tempfile.TemporaryFile() as out:
            rec = sm.spawn_measured([self.script(d, 'exec sleep 5\n')], min(away), away, 0.1, out)
        self.assertEqual((rec['exit'], rec['killed']), (-9, True))

if __name__ == '__main__':
    unittest.main()
