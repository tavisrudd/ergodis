#!/usr/bin/env python3
"""Check the SMT-LIB comparison's classification, findings, resume records, output
reading and summary rules on synthetic records; the Z3 tests run Z3 when it and
GNU time are on the path."""
import contextlib
import io
import json
import os
from pathlib import Path
import shutil
import tempfile
import threading
import types
import unittest
from unittest import mock
import smtlib_z3_comparison as sr
from smtlib_z3_comparison import family

LIMIT = 10.0
HOST = {'host_id': 'h', 'cpu_model': 'test', 'measured_cpu': {'cpu': 0, 'governor': 'performance',
                                                               'max_khz': '1', 'thread_siblings': [0]}}


def proc(answers=('sat',), exit=0, ns=1_000_000, wall_ns=50_000_000, killed=False, refusal=None, **extra):
    return {'answers': list(answers), 'exit': exit, 'ns': ns, 'wall_ns': wall_ns, 'killed': killed,
            'refusal': refusal, **extra}


def z3(answers=('sat',), ns=2_000_000, **extra):
    return proc(answers, ns=ns, **{'errors': [], 'notes': [], 'eof': False, **extra})


def row(rounds, expected=('sat',), check='same', path='non-incremental/QF_UFLIA/wisas/a.smt2', checks=1):
    r = {'path': path, 'expected': list(expected), 'checks': checks,
         'rounds': [{'ergodis': e, 'z3': z} for e, z in rounds]}
    if check == 'same':
        r['check'] = proc(rounds[0][0]['answers'], check_ns=100_000)
    elif check is not None:
        r['check'] = check
    return r


class OutcomeTests(unittest.TestCase):
    def out(self, rec, exit_required=True, expected=('sat',), checks=1):
        return sr.outcome(rec, list(expected), checks, LIMIT, exit_required)

    def test_crash_and_deadline(self):
        self.assertEqual(self.out(proc((), exit=101)), 'crash')
        self.assertEqual(self.out(proc((), exit=-11)), 'crash')
        self.assertEqual(self.out(proc((), exit=1, refusal='deadline')), 'timeout')
        self.assertEqual(self.out(z3((), eof=True, exit=0), exit_required=False), 'crash')
        self.assertEqual(self.out(proc((), exit=1, refusal='literal-range')), 'refused')

    def test_solved_needs_clean_exit_and_wall_limit(self):
        self.assertEqual(self.out(proc(exit=1, refusal='no-model')), 'refused')
        self.assertEqual(self.out(proc(wall_ns=int(10.5e9))), 'timeout')
        self.assertEqual(self.out(proc(('unknown',), wall_ns=int(10.1e9))), 'timeout')
        self.assertEqual(self.out(proc()), 'solved')

    def test_z3_inessential_errors_do_not_refuse(self):
        self.assertEqual(self.out(z3(exit=1, notes=['(error "line 1 column 2: unknown parameter")']),
                                  exit_required=False), 'solved')
        self.assertEqual(self.out(z3(exit=1, errors=['(error "line 5 column 1: unknown constant y")']),
                                  exit_required=False), 'refused')

    def test_print_timeout_after_every_answer_is_no_timeout(self):
        rec = z3(killed=True, exit=-9, print_timeout=True, print_ns=None)
        self.assertEqual(self.out(rec, exit_required=False), 'solved')
        self.assertEqual(self.out({**rec, 'answers': []}, exit_required=False), 'timeout')
        self.assertEqual(self.out(z3(killed=True, exit=-9), exit_required=False), 'timeout')

    def test_no_check_sat(self):
        self.assertEqual(self.out(proc(()), checks=0), 'no-check-sat')

    def test_old_z3_record_error_field(self):
        old = proc(error='(error "x")')
        self.assertEqual(self.out(old, exit_required=False), 'refused')


class FindingTests(unittest.TestCase):
    def test_disagreement_on_unknown_status(self):
        r = row([(proc(('sat',)), z3(('unsat',)))], expected=('unknown',))
        self.assertIn('disagree', sr.findings_of(r))

    def test_check_wrong_and_differs(self):
        r = row([(proc(('sat',)), z3(('sat',)))], check=proc(('unsat',), check_ns=5))
        self.assertEqual(sr.findings_of(r), ['check-differs', 'check-wrong'])
        r = row([(proc(('sat',)), z3(('sat',)))], check=proc(('unsat',), exit=1, refusal='certificate-rejected'))
        self.assertEqual(sr.findings_of(r), ['certificate-rejected', 'check-differs'])

    def test_unstable_answer(self):
        r = row([(proc(('sat',)), z3()), (proc(('unsat',)), z3())], expected=('unknown',))
        self.assertIn('ergodis-unstable-answer', sr.findings_of(r))

    def test_wrong_answer_in_any_outcome(self):
        r = row([(proc(('unsat',), exit=1, refusal='no-model'), z3())])
        self.assertIn('ergodis-wrong', sr.findings_of(r))


class PerFileTests(unittest.TestCase):
    def test_check_needed_when_any_round_decided(self):
        r = row([(proc(('unknown',)), z3()), (proc(), z3())], check=None)
        self.assertTrue(sr.needs_check(r))

    def test_unconfirmed_without_matching_check(self):
        r = row([(proc(), z3())] * 3, check=None)
        self.assertEqual(sr.per_file(r, 'ergodis', LIMIT, 20)['status'], 'unconfirmed')
        r = row([(proc(), z3())] * 3, check=proc(('unknown',), wall_ns=int(21e9)))
        self.assertEqual(sr.per_file(r, 'ergodis', LIMIT, 20)['status'], 'unconfirmed')
        r = row([(proc(), z3())] * 3)
        self.assertEqual(sr.per_file(r, 'ergodis', LIMIT, 20)['status'], 'decided')

    def test_par2_follows_decided(self):
        r = row([(proc(ns=int(1e9)), z3()), (proc(ns=int(3e9)), z3()), (proc(('unknown',)), z3())], check=None)
        self.assertEqual(sr.per_file(r, 'ergodis', LIMIT, 20)['par2'], 2 * LIMIT)
        r['check'] = proc(check_ns=1)
        result = sr.per_file(r, 'ergodis', LIMIT, 20)
        self.assertEqual((result['par2'], result['range']), (2.0, (1.0, 3.0)))

    def test_refused_by_majority(self):
        refused = proc((), exit=1, refusal='literal-range')
        r = row([(refused, z3()), (proc(('unknown',)), z3()), (refused, z3())], check=None)
        self.assertEqual(sr.per_file(r, 'ergodis', LIMIT, 20)['status'], 'refused')

    def test_tie_band_is_round_spread(self):
        a = {'status': 'decided', 'range': (1.0, 2.0)}
        self.assertEqual(sr.faster(a, {'status': 'decided', 'range': (1.5, 3.0)}), 0)
        self.assertEqual(sr.faster(a, {'status': 'decided', 'range': (2.5, 3.0)}), -1)
        self.assertEqual(sr.faster({'status': 'timeout'}, a), 1)


class FileTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory(prefix='smtlib-z3-test-')
        self.path = Path(self.dir.name) / 'compare.jsonl'

    def tearDown(self):
        self.dir.cleanup()

    def header(self, schema='smt-compare.v2'):
        return {'schema': schema, 'manifest': 'm.json', 'manifest_sha256': '0' * 64, 'files': 4,
                'timeout_s': LIMIT, 'check_timeout_s': 20.0, 'rounds': 1,
                'host': {'cpu': 3, 'model': 'test', 'max_khz': '1'},
                'ergodis': {'version': 'ergodis 0', 'sha256': '1' * 64, 'revision': 'r'},
                'z3': {'version': 'Z3 0', 'sha256': '2' * 64}}

    def test_truncated_and_wrong_schema_refused(self):
        self.path.write_text(json.dumps(self.header()) + '\n{"path": "a", "rou')
        with self.assertRaisesRegex(SystemExit, 'last line is incomplete.*redoes the run it was recording'):
            sr.load_compare(self.path)
        self.path.write_text(json.dumps(self.header('other')) + '\n')
        with self.assertRaisesRegex(SystemExit, 'not a compare output'):
            sr.load_compare(self.path)

    def test_added_check_merges_and_summary_leaves_out_findings(self):
        plain = row([(proc(), z3())], check=None)
        bad = row([(proc(('sat',)), z3(('unsat',)))], expected=('unknown',),
                  path='non-incremental/QF_UFLIA/wisas/b.smt2')
        empty = row([], expected=(), checks=0, check=None, path='non-incremental/QF_UFLIA/TwoSquares/c.smt2')
        lines = [self.header(), plain, bad, empty, {'kind': 'resume', 'harness': {'cpus': [0]}},
                 {'kind': 'check', 'path': plain['path'], 'check': proc(check_ns=10)}]
        self.path.write_text(''.join(json.dumps(l) + '\n' for l in lines))
        _, rows, other = sr.load_compare(self.path)
        self.assertIn('check', rows[plain['path']])
        self.assertEqual(len(other), 1)
        text = io.StringIO()
        with contextlib.redirect_stdout(text):
            sr.summary(types.SimpleNamespace(input=self.path, root=None, interim=None))
        out = text.getvalue()
        self.assertIn('1 files have no check-sat', out)
        self.assertIn('FINDING disagree: non-incremental/QF_UFLIA/wisas/b.smt2', out)
        total = next(l for l in out.splitlines() if l.startswith('| Total') and l.count('|') == 15)
        cells = [c.strip() for c in total.strip('|').split('|')]
        self.assertEqual((cells[1], cells[2], cells[-2], cells[-1]), ('2', '1', '1', '0'))
        self.assertNotIn('TwoSquares', out)


class HelperTests(unittest.TestCase):
    def test_family(self):
        self.assertEqual(family('/x/non-incremental/QF_UFLIA/mathsat/EufLaArithmetic/hard/h.smt2'),
                         'EufLaArithmetic')
        self.assertEqual(family('non-incremental/QF_UFLIA/wisas/xs.smt2'), 'wisas')
        self.assertEqual(family('/a/mathsat/Hash/x.smt2'), 'Hash')
        self.assertEqual(family('/a/b/c.smt2'), 'b')

    def test_transcript_kinds_and_run_errors(self):
        t = sr.Transcript()
        t.frame([b'(set-option :x 1)', b'(assert (> y 1))'])
        self.assertEqual(t.kind('success'), 'drop')
        self.assertEqual(t.kind('(error "line 1 column 2: bad option")'), 'note')
        self.assertEqual(t.kind('(error "line 2 column 9: unknown constant y")'), 'error')
        self.assertEqual(t.kind('(error "no line")'), 'error')
        self.assertEqual(sr.error_lines(['sat', 'unsupported feature mentioned', 'an error occurred',
                                         '(error "x")', 'Error: refused (nonlinear): no']),
                         ['(error "x")', 'Error: refused (nonlinear): no'])

    def test_refusal_codes_of_both_forms(self):
        self.assertIsNone(sr.refusal_of('solve_ns=5 check_ns=0\nan error[x] elsewhere\n'))
        self.assertEqual(sr.refusal_of('solve_ns=5\nError: refused (deadline): late\n'), 'deadline')
        for code, recorded in [('timeout', 'deadline'), ('answer-rejected', 'certificate-rejected'),
                               ('nonlinear', 'nonlinear')]:
            report = f'solve_ns=5 check_ns=0\nerror[{code}]: text\n  = help: more\n'
            self.assertEqual(sr.refusal_of(report), recorded)
            self.assertEqual(sr.error_lines(report.splitlines()), [f'error[{code}]: text'])

    def test_command_and_times(self):
        self.assertEqual(sr.ergodis_times('solve_ns=5 check_ns=0\n'), (5, 0, None))
        self.assertEqual(sr.ergodis_times('solve_ns=5 check_ns=0 emit_ns=7\n'), (5, 0, 7))
        self.assertEqual(sr.ergodis_times('Error: refused (nonlinear)\n'), (None, None, None))
        self.assertEqual(sr.ergodis_command('e', 'f', checked=False, limit_s=5, dense_dir='d'),
                         ['e', 'smt', '--no-check', '--check-time', '--timeout', '5', '--dense-out', 'd',
                          '--input', 'f'])
        self.assertEqual(sr.ergodis_command('e', 'f', checked=False, limit_s=5),
                         ['e', 'smt', '--no-check', '--check-time', '--timeout', '5', '--input', 'f'])
        self.assertEqual(sr.ergodis_command('e', 'f', checked=True),
                         ['e', 'smt', '--check-time', '--input', 'f'])


SCRIPT = (b'(set-option :bogus-option 1)\n(set-logic QF_UFLIA)\n(declare-fun x () Int)\n'
          b'(assert (> x 1))\n(check-sat)\n(exit)\n')


class FirstFormatTests(unittest.TestCase):
    """Z3 records written before errors were attributed to commands."""
    cmds = sr.split_commands(SCRIPT)

    def old(self, error, answers=('sat',)):
        return {'answers': list(answers), 'exit': 1 if error else 0, 'ns': 5, 'wall_ns': 9, 'killed': False,
                'error': error, 'refusal': None, 'rtt_ns': 1, 'outcome': 'refused' if error else 'solved'}

    def test_essential_error_still_refuses(self):
        rec = sr.reattribute_v1(self.old('(error "line 4 column 11: unknown constant y")'), self.cmds)
        self.assertEqual((rec['errors'], rec.get('rerun')), (['(error "line 4 column 11: unknown constant y")'], None))
        self.assertEqual(sr.outcome(rec, ['sat'], 1, LIMIT, False), 'refused')

    def test_uncertain_records_need_rerun(self):
        for error in ('(error "line 1 column 24: unknown parameter', 'WARNING: something'):
            rec = sr.reattribute_v1(self.old(error, answers=()), self.cmds)
            self.assertTrue(rec['rerun'])
            self.assertEqual(sr.outcome(rec, ['sat'], 1, LIMIT, False), 'rerun')
        trailing = sr.split_commands(SCRIPT.replace(b'(exit)', b'(assert true)'))
        self.assertTrue(sr.reattribute_v1(self.old(None), trailing)['rerun'])

    def test_clean_record_unchanged(self):
        rec = sr.reattribute_v1(self.old(None), self.cmds)
        self.assertEqual((rec['errors'], rec.get('rerun')), ([], None))
        self.assertEqual(sr.outcome(rec, ['sat'], 1, LIMIT, False), 'solved')


class CompareFixture(unittest.TestCase):
    """A two-file manifest and compare with the solvers replaced by recorded answers."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory(prefix='smtlib-z3-resume-')
        root = Path(self.dir.name)
        (root / 'non-incremental/QF_UFLIA/wisas').mkdir(parents=True)
        self.files = []
        for name in ('a', 'b'):
            rel = f'non-incremental/QF_UFLIA/wisas/{name}.smt2'
            (root / rel).write_bytes(SCRIPT.replace(b'(set-option', b'(set-info :status unknown)\n(set-option'))
            self.files.append({'path': rel, 'sha256': sr.hashlib.sha256((root / rel).read_bytes()).hexdigest(),
                               'expected': ['unknown']})
        (root / 'm.json').write_text(json.dumps({'files': self.files}))
        self.args = types.SimpleNamespace(
            manifest=root / 'm.json', root=root, ergodis='e', ergodis_revision='r', z3='z', cpu=0,
            timeout_s=LIMIT, check_timeout_s=20.0, rounds=1, gnu_time='time', dense_boundary=False,
            stop_on_finding=True, output=root / 'out.jsonl', family=None, reuse_z3=None)
        self.patches = [mock.patch.object(sr, 'pin_harness', return_value=[0]),
                        mock.patch.object(sr, 'machine_record', return_value=HOST),
                        mock.patch.object(sr, 'solver_identity', return_value={'sha256': 'h', 'version': 'v'})]
        for p in self.patches:
            p.start()

    def tearDown(self):
        for p in self.patches:
            p.stop()
        self.dir.cleanup()

    def run_compare(self, **changes):
        args = types.SimpleNamespace(**{**vars(self.args), **changes})
        with mock.patch.object(sr, 'ergodis_sample', return_value=proc(('unsat',), check_ns=1)), \
                mock.patch.object(sr, 'z3_sample', return_value=z3(('unsat',))), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            sr.compare(args)
        return out.getvalue()


class ResumeTests(CompareFixture):
    """compare's resume path."""

    def test_resume_skips_finished_files_and_records_the_harness(self):
        self.run_compare()
        lines = self.args.output.read_text().splitlines()
        first = json.loads(lines[-1])
        self.args.output.write_text('\n'.join(lines[:-1]) + '\n')
        out = self.run_compare()
        self.assertIn('resumed: 1 finished files kept', out)
        records = [json.loads(l) for l in self.args.output.read_text().splitlines()]
        self.assertEqual([r.get('kind') for r in records[1:]], [None, 'resume', None])
        self.assertEqual(set(records[2]['harness']['scripts']),
                         {'scripts/smtlib_z3_comparison.py', 'scripts/comparison_harness.py',
                          'python/provenance.py'})
        self.assertEqual(records[-1]['path'], first['path'])
        self.assertEqual([s['order'] for s in records[1]['rounds']], [list(sr.ARMS)])

    def test_resume_refuses_another_protocol_or_host(self):
        self.run_compare()
        with self.assertRaisesRegex(SystemExit, 'timeout_s differs'):
            self.run_compare(timeout_s=LIMIT + 1)
        other = {**HOST, 'measured_cpu': {**HOST['measured_cpu'], 'governor': 'powersave'}}
        with mock.patch.object(sr, 'machine_record', return_value=other), \
                self.assertRaisesRegex(SystemExit, 'measured_cpu differs'):
            self.run_compare()

    def test_older_formats_are_summary_only(self):
        header = {'schema': 'smt-compare.v2', 'manifest': 'm.json', 'manifest_sha256': '0' * 64, 'files': 2,
                  'timeout_s': LIMIT, 'check_timeout_s': 20.0, 'rounds': 1, 'host': HOST,
                  'ergodis': {'sha256': 'h', 'revision': 'r', 'version': 'v'}, 'z3': {'sha256': 'h'}}
        self.args.output.write_text(json.dumps(header) + '\n')
        with self.assertRaisesRegex(SystemExit, 'summary-only'):
            self.run_compare()

    def test_dense_boundary_uses_a_removed_temporary_directory(self):
        seen = []

        def sample(*args, **kw):
            seen.append(kw.get('dense_dir'))
            self.assertTrue(kw.get('checked') or Path(kw['dense_dir']).is_dir())
            return proc(('unsat',), check_ns=1)
        with mock.patch.object(sr, 'ergodis_sample', side_effect=sample), \
                mock.patch.object(sr, 'z3_sample', return_value=z3(('unsat',))), \
                contextlib.redirect_stdout(io.StringIO()):
            sr.compare(types.SimpleNamespace(**{**vars(self.args), 'dense_boundary': True}))
        dirs = {d for d in seen if d}
        self.assertEqual(len(dirs), 1)
        self.assertTrue(Path(next(iter(dirs))).name.startswith('smtlib-z3-dense-'))
        self.assertFalse(Path(next(iter(dirs))).exists())
        header = json.loads(self.args.output.read_text().splitlines()[0])
        self.assertEqual(header['dense_boundary'], True)
        self.assertIn('written outside solve_ns and timed as emit_ns', header['boundary']['ergodis.ns'])
        self.assertNotIn('no certificate bytes written', header['boundary']['ergodis.ns'])
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            sr.summary(types.SimpleNamespace(input=self.args.output, root=self.args.root, interim=None))
        clock = next(l for l in out.getvalue().splitlines() if l.startswith('Ergodis clock'))
        self.assertIn('written outside solve_ns and timed as emit_ns', clock)
        self.assertNotIn('no certificate bytes written', clock)


class ReuseZ3Tests(CompareFixture):
    """compare with --reuse-z3 runs only Ergodis and copies each round's Z3
    samples; summary --interim splices its files over the recording."""

    def test_only_ergodis_runs_and_the_z3_rounds_are_copied(self):
        self.run_compare()
        interim = Path(self.dir.name) / 'interim.jsonl'
        with mock.patch.object(sr, 'ergodis_sample', return_value=proc(('unsat',), ns=7, check_ns=1)), \
                mock.patch.object(sr, 'z3_sample', side_effect=AssertionError('Z3 must not run')), \
                contextlib.redirect_stdout(io.StringIO()):
            sr.compare(types.SimpleNamespace(**{**vars(self.args), 'z3': None, 'reuse_z3': self.args.output,
                                                'family': ['wisas'], 'ergodis_revision': 'new',
                                                'output': interim}))
        _, recorded, _ = sr.load_compare(self.args.output, self.args.root)
        head, rows, _ = sr.load_compare(interim, self.args.root)
        self.assertEqual(head['reused']['raw_sha256'], sr.hashlib.sha256(self.args.output.read_bytes()).hexdigest())
        self.assertEqual(head['z3'], json.loads(self.args.output.read_text().splitlines()[0])['z3'])
        for path, r in rows.items():
            new, old = r['rounds'][0], recorded[path]['rounds'][0]
            self.assertEqual((new['order'], new['z3'], new['z3proof'], new['ergodis']['ns']),
                             (['ergodis'], old['z3'], old['z3proof'], 7))
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            sr.summary(types.SimpleNamespace(input=self.args.output, root=self.args.root, interim=interim))
        self.assertIn('Interim: 2 files (wisas)', out.getvalue())
        self.assertIn('revision new', out.getvalue())

    def interim(self, name='interim.jsonl', **changes):
        out = Path(self.dir.name) / name
        with mock.patch.object(sr, 'ergodis_sample', return_value=proc(('unsat',), ns=7, check_ns=1)), \
                contextlib.redirect_stdout(io.StringIO()):
            sr.compare(types.SimpleNamespace(**{**vars(self.args), 'z3': None, 'reuse_z3': self.args.output,
                                                'family': ['wisas'], 'output': out, **changes}))
        return out

    def test_splice_refuses_a_partial_family_and_a_dense_setting_its_rows_contradict(self):
        self.run_compare()
        interim = self.interim()
        lines = interim.read_text().splitlines()
        partial = Path(self.dir.name) / 'partial.jsonl'
        partial.write_text('\n'.join(lines[:-1]) + '\n')
        _, rows, _ = sr.load_compare(self.args.output, self.args.root)
        with self.assertRaisesRegex(SystemExit, 'leaves out 1 files of its families'):
            sr.splice_interim(self.args.output, rows, partial, self.args.root)
        head = json.loads(lines[0])
        contradicted = Path(self.dir.name) / 'dense.jsonl'
        contradicted.write_text('\n'.join([json.dumps({**head, 'dense_boundary': True}), *lines[1:]]) + '\n')
        with self.assertRaisesRegex(SystemExit, 'do not match its dense_boundary'):
            sr.splice_interim(self.args.output, rows, contradicted, self.args.root)

    def test_a_reuse_run_cannot_be_reused(self):
        self.run_compare()
        interim = self.interim()
        with self.assertRaisesRegex(SystemExit, 'copies its Z3 rounds from out.jsonl; reuse that recording'):
            self.interim('again.jsonl', reuse_z3=interim)

    def test_a_recording_with_other_rounds_or_both_z3_sources_is_refused(self):
        self.run_compare()
        other = Path(self.dir.name) / 'other.jsonl'
        with self.assertRaisesRegex(SystemExit, 'same rounds'):
            self.run_compare(z3=None, reuse_z3=self.args.output, rounds=2, output=other)
        with self.assertRaisesRegex(SystemExit, 'exactly one of --z3 and --reuse-z3'):
            self.run_compare(reuse_z3=self.args.output, output=other)
        with self.assertRaisesRegex(SystemExit, 'families not in the manifest'):
            self.run_compare(z3=None, reuse_z3=self.args.output, family=['Hash'], output=other)


class ProofArmTests(unittest.TestCase):
    """The Z3 proofs arm, its findings and the two summary boundaries."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory(prefix='smtlib-z3-proof-arm-')
        self.path = Path(self.dir.name) / 'compare.jsonl'

    def tearDown(self):
        self.dir.cleanup()

    def write(self, *rows):
        header = {'schema': 'smt-compare.v3', 'manifest': 'm.json', 'manifest_sha256': '0' * 64, 'files': 2,
                  'timeout_s': LIMIT, 'check_timeout_s': 20.0, 'rounds': 1, 'host': HOST,
                  'ergodis': {'version': 'ergodis 0', 'sha256': '1' * 64, 'revision': 'r'},
                  'z3': {'version': 'Z3 0', 'sha256': '2' * 64}}
        self.path.write_text(''.join(json.dumps(r) + '\n' for r in (header, *rows)))
        text = io.StringIO()
        with contextlib.redirect_stdout(text):
            sr.summary(types.SimpleNamespace(input=self.path, root=None, interim=None))
        return text.getvalue()

    def three(self, ergodis, proof, default, **kw):
        r = row([(ergodis, default)], **kw)
        r['rounds'][0]['z3proof'] = proof
        return r

    def test_proof_answer_must_match_default(self):
        r = self.three(proc(('sat',)), z3(('unsat',)), z3(('sat',)), expected=('unknown',))
        self.assertEqual(sr.findings_of(r), ['disagree', 'z3proof-differs'])

    def test_rankings_use_proofs_arm_and_dense_table_needs_emit(self):
        fast_default = z3(ns=1_000)
        r = self.three(proc(ns=2_000_000), z3(ns=4_000_000, print_ns=1_000_000, print_bytes=10), fast_default)
        out = self.write(r)
        self.assertIn('Z3 proofs median', out)
        self.assertIn('Z3 default median (reference)', out)
        total = next(l for l in out.splitlines() if l.startswith('| Total') and 'Z3 proofs' not in l
                     and l.count('|') == 11)
        cells = [c.strip() for c in total.strip('|').split('|')]
        self.assertEqual((cells[2], cells[4], cells[6], cells[9]), ('2.00', '4.00', '2.00', '0.001'))
        self.assertNotIn('Dense boundary', out)
        r = self.three(proc(ns=2_000_000, emit_ns=500_000), z3(ns=4_000_000, print_ns=1_000_000), fast_default)
        out = self.write(r)
        self.assertIn('Z3 clock includes text output and pipe transfer', out)
        dense = next(l for l in out.splitlines() if l.startswith('| Total') and l.count('|') == 7)
        self.assertEqual([c.strip() for c in dense.strip('|').split('|')][2:6], ['2.50', '2.50', '5.00', '5.00'])

    def test_unprinted_proof_leaves_dense_undecided(self):
        r = self.three(proc(emit_ns=1), z3(print_ns=None), z3())
        self.assertEqual(sr.per_file(r, 'z3proof', LIMIT, 20, sr.dense_clock)['status'], 'untimed')
        self.assertEqual(sr.per_file(r, 'z3proof', LIMIT, 20)['status'], 'decided')


class FakeChild:
    def __init__(self, fd):
        self.proc = types.SimpleNamespace(stdout=types.SimpleNamespace(fileno=lambda: fd))
        self.killed = False

    def remaining_s(self):
        return 5.0

    def kill(self):
        self.killed = True


class BulkReaderTests(unittest.TestCase):
    def read(self, payload):
        r, w = os.pipe()
        writer = threading.Thread(target=lambda: (os.write(w, payload), os.close(w)))
        writer.start()
        lines = sr.Lines(FakeChild(r))
        try:
            return lines.line(), lines.skip_until(sr.SYNC), lines.line()
        finally:
            writer.join()
            lines.close()
            os.close(r)

    def test_large_text_is_counted_not_split(self):
        proof = b'(proof\n' + b'x' * (3 << 20) + b'\n' + b'(step)\n' * 1000 + b')\n'
        answer, (count, head), after = self.read(b'unsat\n' + proof + sr.SYNC.encode() + b'\nnext\n')
        self.assertEqual((answer, count, head[:6], after), ('unsat', len(proof), '(proof', 'next'))

    def test_empty_text(self):
        answer, (count, head), after = self.read(b'sat\n' + sr.SYNC.encode() + b'\nnext\n')
        self.assertEqual((answer, count, head, after), ('sat', 0, '', 'next'))

    def test_stream_end_before_token(self):
        self.assertIsNone(self.read(b'unsat\n(proof)\n')[1])


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory(prefix='smtlib-z3-manifest-')
        self.root = Path(self.dir.name)
        self.logic = self.root / 'non-incremental/QF_UFLIA'
        (self.logic / 'wisas').mkdir(parents=True)
        (self.logic / 'wisas/a.smt2').write_bytes(b'(set-info :status sat)\n(check-sat)\n')
        self.archive = self.root / 'QF_UFLIA.tar.zst'
        self.archive.write_bytes(b'archive bytes')
        self.out = self.root / 'm.json'

    def tearDown(self):
        self.dir.cleanup()

    def manifest(self, **changes):
        args = {'logics': [self.logic], 'per_family': 0, 'per_logic': 0, 'seed': 1, 'root': self.root,
                'output': self.out, 'archive': None, 'release_name': sr.RELEASE_NAME,
                'zenodo_record': 1, **changes}
        with contextlib.redirect_stdout(io.StringIO()):
            sr.manifest(types.SimpleNamespace(**args))
        return json.loads(self.out.read_text())

    def test_paths_are_release_relative(self):
        pinned = self.manifest()
        self.assertEqual([(f['path'], f['expected']) for f in pinned['files']],
                         [('non-incremental/QF_UFLIA/wisas/a.smt2', ['sat'])])
        self.assertIsNone(pinned['release'])
        with self.assertRaisesRegex(SystemExit, 'not inside the release root'):
            self.manifest(root=self.root / 'elsewhere')

    def test_release_is_hashed_from_the_archive(self):
        release = self.manifest(archive=self.archive, release_name='test release', zenodo_record=7)['release']
        self.assertEqual(release, {'name': 'test release', 'zenodo_record': 7, 'archive': 'QF_UFLIA.tar.zst',
                                   'md5': sr.hashlib.md5(b'archive bytes').hexdigest(),
                                   'sha256': sr.hashlib.sha256(b'archive bytes').hexdigest()})

    def test_documented_release_must_match_its_checksums(self):
        with self.assertRaisesRegex(SystemExit, 'does not match the checksums documented'):
            self.manifest(archive=self.archive, zenodo_record=sr.ZENODO_RECORD)

    def test_archive_must_hold_the_sampled_logic(self):
        other = self.root / 'QF_LIA.tar.zst'
        other.write_bytes(b'x')
        with self.assertRaisesRegex(SystemExit, 'holds QF_LIA'):
            self.manifest(archive=other)


class PrintCutLines(sr.Lines):
    """Lines whose first print is cut at its own limit, as if the limit had passed;
    with `stop`, the time left to answer runs out too and the child is killed."""
    stop = False

    def skip_until(self, token, kill=True):
        if not kill and not getattr(self, 'cut', False):
            self.cut = True
            return None
        if self.stop:
            self.child.kill()
            return None
        return super().skip_until(token, kill)


@unittest.skipUnless(shutil.which('z3') and shutil.which('time'), 'needs z3 and GNU time on the path')
class Z3Tests(unittest.TestCase):
    def test_error_attribution(self):
        script = (b'(set-option :bogus-option 1)\n(set-logic QF_UFLIA)\n(declare-fun x () Int)\n'
                  b'(assert (> x 1))\n(check-sat)\n(exit)\n')
        rec = sr.z3_sample(shutil.which('z3'), 0, sr.split_commands(script), LIMIT, shutil.which('time'))
        self.assertEqual((rec['answers'], rec['errors']), (['sat'], []))
        self.assertTrue(rec['notes'][0].startswith('(error "line 1'))
        self.assertEqual(sr.outcome(rec, ['sat'], 1, LIMIT, False), 'solved')
        bad = script.replace(b'(> x 1)', b'(> y 1)')
        rec = sr.z3_sample(shutil.which('z3'), 0, sr.split_commands(bad), LIMIT, shutil.which('time'))
        self.assertEqual(sr.outcome(rec, ['sat'], 1, LIMIT, False), 'refused')

    def test_trailing_commands_and_success(self):
        script = (b'(set-option :print-success true)\n(set-logic QF_UFLIA)\n(declare-fun x () Int)\n'
                  b'(check-sat)\n(assert (> y 1))\n(exit)\n')
        rec = sr.z3_sample(shutil.which('z3'), 0, sr.split_commands(script), LIMIT, shutil.which('time'))
        self.assertEqual(rec['answers'], ['sat'])
        self.assertNotIn('success', rec['notes'])
        self.assertTrue(rec['errors'] and 'unknown constant y' in rec['errors'][0])
        self.assertEqual(sr.outcome(rec, ['sat'], 1, LIMIT, False), 'refused')

    def test_proofs_arm_prints_proof_and_model(self):
        for status, extra in ((b'unsat', b'(assert (< x 0))\n'), (b'sat', b'')):
            script = (b'(set-logic QF_UFLIA)\n(declare-fun x () Int)\n(assert (> x 1))\n' + extra +
                      b'(check-sat)\n(exit)\n')
            rec = sr.z3_sample(shutil.which('z3'), 0, sr.split_commands(script), LIMIT, shutil.which('time'),
                               proofs=True)
            self.assertEqual((rec['answers'], rec['errors'], rec['notes']), ([status.decode()], [], []))
            self.assertTrue(rec['print_ns'] and rec['print_bytes'] > 0)
            self.assertEqual(sr.outcome(rec, [status.decode()], 1, LIMIT, False), 'solved')

    def sample_cut(self, script, stop):
        cut = type('Cut', (PrintCutLines,), {'stop': stop})
        with mock.patch.object(sr, 'Lines', cut):
            return sr.z3_sample(shutil.which('z3'), 0, sr.split_commands(script), LIMIT, shutil.which('time'),
                                proofs=True)

    def test_cut_print_is_untimed_and_later_checks_still_run(self):
        script = (b'(set-logic QF_UFLIA)\n(declare-fun x () Int)\n(push 1)\n(assert (> x 1))\n'
                  b'(assert (< x 0))\n(check-sat)\n(pop 1)\n(assert (> x 1))\n(check-sat)\n(exit)\n')
        rec = self.sample_cut(script, stop=False)
        self.assertEqual((rec['answers'], rec['killed'], rec['print_timeout']), (['unsat', 'sat'], False, True))
        self.assertIsNone(rec['print_ns'])
        self.assertIn('(get-proof) ran past its time limit and was not timed', rec['notes'])
        self.assertEqual(sr.outcome(rec, ['unsat', 'sat'], 2, LIMIT, False), 'solved')
        r = row([(proc(('unsat', 'sat')), z3(('unsat', 'sat')))], expected=('unsat', 'sat'), checks=2)
        r['rounds'][0]['z3proof'] = rec
        self.assertEqual(sr.per_file(r, 'z3proof', LIMIT, 20)['status'], 'decided')
        self.assertEqual(sr.per_file(r, 'z3proof', LIMIT, 20, sr.dense_clock)['status'], 'untimed')
        # When the time left to answer runs out too, the unanswered check is a timeout.
        rec = self.sample_cut(script, stop=True)
        self.assertEqual((rec['answers'], rec['killed']), (['unsat'], True))
        self.assertEqual(sr.outcome(rec, ['unsat', 'sat'], 2, LIMIT, False), 'timeout')

    def test_cut_print_after_the_last_answer_is_no_timeout(self):
        script = (b'(set-logic QF_UFLIA)\n(declare-fun x () Int)\n(assert (> x 1))\n(assert (< x 0))\n'
                  b'(check-sat)\n(exit)\n')
        rec = self.sample_cut(script, stop=True)
        self.assertEqual((rec['answers'], rec['killed'], rec['print_timeout']), (['unsat'], True, True))
        self.assertEqual(sr.outcome(rec, ['unsat'], 1, LIMIT, False), 'solved')

if __name__ == '__main__':
    unittest.main()
