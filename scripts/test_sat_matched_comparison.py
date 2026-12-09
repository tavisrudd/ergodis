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
                sm.summary(types.SimpleNamespace(input=raw, json=out, proofs=proofs, resolve=None, refusals=None,
                                                 interim=None, interim_only=None))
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
            stop_on_finding=True, output=d / 'out.jsonl', reuse_baselines=None)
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
        def run_input(index, f, args, exes, cnf, parsed, work, reused=None):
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


class ReuseBaselinesTests(unittest.TestCase):
    """compare with --reuse-baselines runs only Ergodis and copies each round's
    baseline samples; summary --interim splices its inputs over the recording."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        d = self.d = Path(self.dir.name)
        files = [{'path': p, 'source': 'sat-shortcut-challenge', 'family': fam, 'example': 'clique',
                  'cnf_sha256': 'x', 'normalized_sha256': 'y', 'declared': 'UNSAT'}
                 for p, fam in (('a.cnf', 'php'), ('b.cnf', 'tseitin'))]
        (d / 'm.json').write_text(json.dumps({'schema': sm.MANIFEST_SCHEMA, 'sources': {}, 'files': files}))
        self.args = types.SimpleNamespace(
            manifest=d / 'm.json', family=None, sat_benchmarks=d, shortcut=d, xor='x', clique='c', kissat='k',
            cadical='d', cryptominisat='m', cpu=0, timeout_s=300.0, rounds=2, ergodis_revision='r', gnu_time='t',
            stop_on_finding=True, output=d / 'recorded.jsonl', reuse_baselines=None)
        identity = {'exe': 'e', 'sha256': 'h', 'version': 'v 1'}
        host = {'host_id': 'x', 'cpu_model': 'test', 'measured_cpu': {'cpu': 0, 'max_khz': '1', 'governor': 'g'}}
        self.patches = [mock.patch.object(sm, 'machine_record', return_value=host),
                        mock.patch.object(sm, 'pin_harness', return_value=[1]),
                        mock.patch.object(sm, 'solver_identity', side_effect=lambda *a: dict(identity)),
                        mock.patch.object(sm, 'git_revision', return_value='g'),
                        mock.patch.object(sm, 'check_certificate', return_value=None),
                        mock.patch.object(sm, 'materialize', side_effect=self.materialize)]
        for p in self.patches:
            p.start()

    def tearDown(self):
        for p in self.patches:
            p.stop()
        self.dir.cleanup()

    @staticmethod
    def materialize(f, roots, work):
        (work / f['path']).write_text('')
        return work / f['path'], None

    def compare(self, native_ns, **changes):
        args = types.SimpleNamespace(**{**vars(self.args), **changes})

        def example(*a):
            return {**ergodis(native_ns=native_ns), '_certificate': ({}, b'{}')}
        baselines = iter(range(1, 100))
        with mock.patch.object(sm, 'ergodis_sample', side_effect=example), \
                mock.patch.object(sm, 'baseline_sample', side_effect=lambda *a: base(self_s=next(baselines) / 10)) \
                as baseline, contextlib.redirect_stdout(io.StringIO()):
            sm.compare(args)
        return baseline.call_count

    def test_only_ergodis_runs_and_the_baseline_rounds_are_copied(self):
        self.assertEqual(self.compare(1_000_000), 12)
        _, recorded = sm.read_records(self.args.output)
        interim = self.d / 'interim.jsonl'
        calls = self.compare(500_000, output=interim, reuse_baselines=self.args.output, family=['tseitin'],
                             kissat=None, cadical=None, cryptominisat=None, ergodis_revision='new')
        self.assertEqual(calls, 0)
        head, rows = sm.read_records(interim)
        self.assertEqual(head['reused']['raw_sha256'], hashlib.sha256(self.args.output.read_bytes()).hexdigest())
        self.assertEqual(list(rows), ['b.cnf'])
        for new, old in zip(rows['b.cnf']['rounds'], recorded['b.cnf']['rounds']):
            self.assertEqual(new['order'], ['ergodis'])
            self.assertEqual({a: new[a] for a in sm.BASELINES}, {a: old[a] for a in sm.BASELINES})
            self.assertEqual(new['ergodis']['native_ns'], 500_000)
        _, spliced = sm.read_records(self.args.output)
        self.assertEqual(sm.splice_interim(self.args.output, spliced, interim)['ergodis_revision'], 'new')
        self.assertEqual({p: bool(r.get('interim')) for p, r in spliced.items()}, {'a.cnf': False, 'b.cnf': True})
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            sm.summary(types.SimpleNamespace(input=self.args.output, json=self.d / 's.json', proofs=None,
                                             resolve=None, refusals=None, interim=interim,
                                             interim_only=None))
        self.assertIn('Interim: 1 inputs of tseitin (b)', out.getvalue())
        doc = json.loads((self.d / 's.json').read_text())
        self.assertEqual((doc['interim']['files'], doc['interim']['ergodis_revision']), (['b.cnf'], 'new'))

    def test_partial_families_reuse_runs_and_foreign_schemas_are_refused(self):
        self.compare(1_000_000)
        interim = self.d / 'interim.jsonl'
        self.compare(1, output=interim, reuse_baselines=self.args.output, kissat=None, cadical=None,
                     cryptominisat=None)
        lines = interim.read_text().splitlines()
        partial = self.d / 'partial.jsonl'
        partial.write_text('\n'.join(lines[:-1]) + '\n')
        _, rows = sm.read_records(self.args.output)  # the dropped line is b.cnf, the only tseitin input
        rows['c.cnf'] = {**rows['a.cnf'], 'path': 'c.cnf'}  # a second php input the interim run lacks
        with self.assertRaisesRegex(SystemExit, 'leaves out 1 inputs of its families'):
            sm.splice_interim(self.args.output, rows, partial)
        with self.assertRaisesRegex(SystemExit, 'copies its baseline rounds from recorded.jsonl; reuse that'):
            self.compare(1, output=self.d / 'again.jsonl', reuse_baselines=interim, kissat=None, cadical=None,
                         cryptominisat=None)
        _, rows = sm.read_records(self.args.output)
        sm.splice_interim(self.args.output, rows, interim, ['b'])
        self.assertEqual({p: bool(r.get('interim')) for p, r in rows.items()}, {'a.cnf': False, 'b.cnf': True})
        with self.assertRaisesRegex(SystemExit, 'holds no input named c'):
            sm.splice_interim(self.args.output, rows, interim, ['c'])
        foreign = self.d / 'foreign.jsonl'
        foreign.write_text(json.dumps({'schema': 'smt-compare.v3'}) + '\n')
        with self.assertRaisesRegex(SystemExit, 'not a SAT comparison output'):
            self.compare(1, output=self.d / 'other.jsonl', reuse_baselines=foreign, kissat=None, cadical=None,
                         cryptominisat=None)

    def test_a_recording_with_other_rounds_or_without_the_input_is_refused(self):
        self.compare(1_000_000)
        with self.assertRaisesRegex(SystemExit, 'differs in rounds'):
            self.compare(1, output=self.d / 'i.jsonl', reuse_baselines=self.args.output, rounds=3,
                         kissat=None, cadical=None, cryptominisat=None)
        with self.assertRaisesRegex(SystemExit, 'either --reuse-baselines or all'):
            self.compare(1, output=self.d / 'j.jsonl', reuse_baselines=self.args.output)
        with self.assertRaisesRegex(SystemExit, 'does not reuse'):
            sm.splice_interim(self.d / 'm.json', {}, self.args.output)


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


def sat_row(rounds, path='benchmarks/random-phase-transition/satlib-dimacs-dubois/cnf-orig/dubois100.cnf.xz'):
    return {**row(rounds, path=path), 'source': 'SAT-benchmarks'}


def timeout():
    return base(outcome='timeout', answer=None, self_s=None)


class TallyTests(unittest.TestCase):
    def test_the_fastest_baseline_by_its_own_reading_ranks_the_formula(self):
        r = sat_row([full_round(k=base(self_s=0.5), c=base(self_s=0.2), m=base(self_s=0.3))])
        entry = sm.formula_outcome(r, 300)
        self.assertEqual((entry['outcome'], entry['baseline'], entry['clock']), ('win', 'cadical', 'self-reported'))
        self.assertEqual(entry['collection'], 'benchmarks/random-phase-transition/satlib-dimacs-dubois')

    def test_overlapping_ranges_are_level(self):
        e = ergodis(native_ns=12_000_000)
        r = sat_row([full_round(e=e, k=base(self_s=0.01), c=timeout(), m=timeout())])
        self.assertEqual(sm.formula_outcome(r, 300)['outcome'], 'level')

    def test_sub_resolution_readings_fall_back_to_process_wall(self):
        # Every baseline reads 0.00 s and Kissat's process finishes before Ergodis's in every round.
        rounds = [full_round(e=ergodis(wall_ns=w), k=base(self_s=0.0, wall_ns=k), c=base(self_s=0.0, wall_ns=c),
                             m=timeout())
                  for w, k, c in ((2_500_000, 1_600_000, 2_400_000), (2_200_000, 1_800_000, 2_600_000),
                                  (2_100_000, 1_700_000, 2_800_000))]
        entry = sm.formula_outcome(sat_row(rounds), 300)
        self.assertEqual((entry['outcome'], entry['baseline'], entry['clock']), ('loss', 'kissat', 'process wall'))
        self.assertEqual((entry['ergodis_s'], entry['baseline_s']), (0.0022, 0.0017))
        # Round ranges that overlap are level, as for dubois100 against Kissat.
        rounds = [full_round(e=ergodis(wall_ns=w), k=base(self_s=0.0, wall_ns=k), c=timeout(), m=timeout())
                  for w, k in ((2_502_713, 2_056_111), (2_196_462, 2_602_850), (2_070_217, 1_631_159))]
        self.assertEqual(sm.formula_outcome(sat_row(rounds), 300)['outcome'], 'level')
        # With mixed resolution, the process that finished first is the comparison.
        rounds = [full_round(e=ergodis(wall_ns=9_000_000), k=base(self_s=0.0, wall_ns=8_000_000),
                             c=base(self_s=0.01, wall_ns=3_000_000), m=timeout())]
        entry = sm.formula_outcome(sat_row(rounds), 300)
        self.assertEqual((entry['outcome'], entry['baseline'], entry['clock']), ('loss', 'cadical', 'process wall'))

    def test_only_and_refused_entries(self):
        only = sat_row([full_round(k=timeout(), c=timeout(), m=timeout())])
        collection = 'benchmarks/random-phase-transition/satlib-dimacs-dubois'
        refused = {'collections': [{'source': 'SAT-benchmarks', 'collection': collection},
                                   {'source': 'sat-shortcut-challenge', 'collection': 'instances/tier1'}],
                   'refused': [{'source': 'sat-shortcut-challenge', 'path': 'instances/tier1/r.cnf',
                                'collection': 'instances/tier1', 'reason': 'gate-family',
                                'examples': {'parity': {'outcome': 'refused'}, 'clique': {'outcome': 'refused'}}}]}
        t = sm.tally([only], refused, 300)
        self.assertIn('Both examples explicitly refuse', t['rules']['refused'])
        self.assertEqual(t['counts'], {'win': 0, 'only': 1, 'level': 0, 'loss': 0, 'refused': 1})
        self.assertEqual(t['formulas'][0]['clock'], None)
        self.assertEqual(t['formulas'][1], {'source': 'sat-shortcut-challenge', 'path': 'instances/tier1/r.cnf',
                                            'collection': 'instances/tier1', 'outcome': 'refused',
                                            'reason': 'gate-family',
                                            'examples': {'parity': 'refused', 'clique': 'refused'}})
        late = {**refused['refused'][0], 'examples': {'parity': {'outcome': 'refused'},
                                                      'clique': {'outcome': 'timeout'}}}
        self.assertIn('within the scan', sm.tally([only], {**refused, 'refused': [late]}, 300)['rules']['refused'])
        self.assertEqual([(c['collection'], c['only'], c['refused']) for c in t['collections']],
                         [(collection, 1, 0), ('instances/tier1', 0, 1)])
        # A refused formula that the comparison ran is a contradiction.
        clash = {**refused, 'refused': [{**refused['refused'][0], 'source': 'SAT-benchmarks', 'path': only['path']}]}
        with self.assertRaises(SystemExit):
            sm.tally([only], clash, 300)

    def test_ties_on_self_reported_readings_go_to_the_faster_process(self):
        r = sat_row([full_round(k=base(self_s=0.02, wall_ns=50_000_000), c=base(self_s=0.02, wall_ns=30_000_000),
                                m=timeout())])
        entry = sm.formula_outcome(r, 300)
        self.assertEqual((entry['baseline'], entry['clock'], entry['outcome']), ('cadical', 'self-reported', 'win'))

    def test_the_baseline_chosen_by_median_wall_can_rank_lower_than_another(self):
        # Kissat's median is lower but its rounds overlap Ergodis's; CaDiCaL's are all below them.
        rounds = [full_round(e=ergodis(wall_ns=w), k=base(self_s=0.0, wall_ns=k), c=base(self_s=0.0, wall_ns=c),
                             m=timeout())
                  for w, k, c in ((2_000_000, 1_000_000, 1_500_000), (2_100_000, 1_100_000, 1_600_000),
                                  (2_200_000, 3_000_000, 1_700_000))]
        entry = sm.formula_outcome(sat_row(rounds), 300)
        self.assertEqual((entry['baseline'], entry['outcome']), ('kissat', 'level'))
        self.assertTrue(entry['other_baseline_ranks_higher'])
        collection = {'source': 'SAT-benchmarks',
                      'collection': 'benchmarks/random-phase-transition/satlib-dimacs-dubois'}
        t = sm.tally([sat_row(rounds)], {'collections': [collection], 'refused': []}, 300)
        self.assertIn('on this data, 1 would rank better', t['rules']['process_wall'])

    def test_refusals_from_another_manifest_or_examples_are_refused(self):
        examples = {'parity': {'sha256': 'p'}, 'clique': {'sha256': 'q'}}
        header = {'manifest_sha256': 'other', 'executables': examples}
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / 'refusals.json'
            path.write_text(json.dumps({'schema': sm.REFUSALS_SCHEMA, 'manifest_sha256': 'other',
                                        'scan': {'examples': examples}}))
            with self.assertRaises(SystemExit):
                sm.read_refusals(path, {**header, 'manifest_sha256': 'h'})
            with self.assertRaises(SystemExit):
                sm.read_refusals(path, {**header, 'executables': {**examples, 'clique': {'sha256': 'r'}}})
            self.assertEqual(sm.read_refusals(path, header)['manifest_sha256'], 'other')


class RefusalScanTests(unittest.TestCase):
    A = b'p cnf 2 2\n1 2 0\n-1 0\n'
    A_REORDERED = b'p cnf 2 2\n-1 0\n2 1 0\n'
    F = b'p cnf 3 1\n1 2 3 0\n'

    def scan(self, decided_bytes, excluded=()):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            tier = 'benchmarks/competition-suites/sat-shortcut-challenge-tier1/cnf-orig'
            files = {('shortcut', 'instances/tier1/php_a.cnf'): self.A,
                     ('shortcut', 'instances/tier1/cec_adder.cnf'): b'p cnf 1 1\n1 0\n',
                     ('shortcut', 'instances/tier1/r.cnf'): self.F,
                     ('bench', f'{tier}/dup.cnf'): self.A,
                     ('bench', f'{tier}/r.cnf'): self.F,
                     ('bench', f'{tier}/php_a2.cnf'): self.A_REORDERED,
                     ('bench', 'benchmarks/other/elsewhere/z.cnf'): b'p cnf 4 1\n4 0\n'}
            for (root, rel), data in files.items():
                (d / root / rel).parent.mkdir(parents=True, exist_ok=True)
                (d / root / rel).write_bytes(data)
            document = {'schema': sm.MANIFEST_SCHEMA, 'sources': {'SAT-benchmarks': {'revision': 'r1'},
                                                                  'sat-shortcut-challenge': {'revision': 'r1'}},
                        'files': [{'source': 'sat-shortcut-challenge', 'path': 'instances/tier1/php_a.cnf',
                                   'formula_sha256': sm.formula_key(sm.parse_cnf(self.A))}],
                        'duplicates': [{'source': 'SAT-benchmarks', 'path': f'{tier}/dup.cnf'}],
                        'excluded': [{'source': source, 'path': p} for source, p in excluded]}
            (d / 'm.json').write_text(json.dumps(document))
            (d / 'x').write_bytes(b'x')
            args = types.SimpleNamespace(manifest=d / 'm.json', sat_benchmarks=d / 'bench', shortcut=d / 'shortcut',
                                         xor=d / 'x', clique=d / 'x', ergodis_revision='e', limit_s=1.0,
                                         gnu_time='t', output=d / 'out.json')
            def decide(examples, cnf, limit, t, runs):
                solved = cnf.read_bytes() in decided_bytes
                runs.update({k: {'outcome': 'solved' if solved else 'refused'} for k in ('parity', 'clique')})
                return ('parity', {}) if solved else None
            with mock.patch.object(sm, 'decide', side_effect=decide), \
                    mock.patch.object(sm, 'git_revision', return_value='r1'), \
                    contextlib.redirect_stdout(io.StringIO()):
                sm.refusals(args)
            return json.loads(args.output.read_text())

    def test_refused_formulas_are_deduplicated_and_manifest_formulas_left_out(self):
        doc = self.scan({self.A})
        refused = {r['path']: r for r in doc['refused']}
        self.assertEqual(set(refused), {'instances/tier1/cec_adder.cnf', 'instances/tier1/r.cnf'})
        self.assertEqual(refused['instances/tier1/cec_adder.cnf']['reason'], 'gate-family')
        self.assertEqual(refused['instances/tier1/r.cnf']['reason'], 'refused')
        self.assertEqual(refused['instances/tier1/r.cnf']['examples'],
                         {'parity': {'outcome': 'refused'}, 'clique': {'outcome': 'refused'}})
        self.assertEqual(refused['instances/tier1/r.cnf']['same_formula'],
                         ['SAT-benchmarks:benchmarks/competition-suites/sat-shortcut-challenge-tier1/cnf-orig/r.cnf'])
        counts = {c['collection']: c for c in doc['collections']}
        self.assertEqual(set(counts), {'instances/tier1', 'benchmarks/competition-suites/sat-shortcut-challenge-tier1'})
        self.assertEqual({k: counts['instances/tier1'][k] for k in sm.COLLECTION_COUNTS},
                         {'files': 3, 'manifest_files': 1, 'excluded_files': 0, 'manifest_formula_files': 0,
                          'refused_formulas': 2, 'repeated_files': 0})
        republished = counts['benchmarks/competition-suites/sat-shortcut-challenge-tier1']
        self.assertEqual((republished['manifest_files'], republished['manifest_formula_files'],
                          republished['refused_formulas'], republished['repeated_files']), (1, 1, 0, 1))

    def test_an_unlisted_decided_file_is_a_finding(self):
        with self.assertRaises(SystemExit):
            self.scan({self.A, self.F})

    def test_a_decided_file_the_manifest_excludes_is_left_out(self):
        doc = self.scan({self.A, self.F}, excluded=(
            ('sat-shortcut-challenge', 'instances/tier1/r.cnf'),
            ('SAT-benchmarks', 'benchmarks/competition-suites/sat-shortcut-challenge-tier1/cnf-orig/r.cnf')))
        counts = {c['collection']: c['excluded_files'] for c in doc['collections']}
        self.assertEqual(counts, {'instances/tier1': 1,
                                  'benchmarks/competition-suites/sat-shortcut-challenge-tier1': 1})
        self.assertEqual([r['path'] for r in doc['refused']], ['instances/tier1/cec_adder.cnf'])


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
                sm.summary(types.SimpleNamespace(input=raw, json=None, proofs=None, resolve=out, refusals=None,
                                                 interim=None, interim_only=None))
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
