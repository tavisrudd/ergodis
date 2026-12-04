"""Check serial and threaded engine selection without solver processes."""

from contextlib import ExitStack, redirect_stderr
import hashlib
import io
import json
from pathlib import Path
from types import SimpleNamespace
import tempfile
import unittest
from unittest.mock import patch

import datalog_scaling_run as scaling
import datalog_souffle_run as runner


class EngineSelectionTest(unittest.TestCase):
    def run_cohort(self, threaded, filtered, fault=None, reference_both=False):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            output = root / "output.json"
            raw = root / "samples.jsonl"
            reference = root / "reference.json"
            arguments = [
                "datalog_souffle_run.py", "--ergodis", str(root / "ergodis"),
                "--programs", str(root), "--work", str(root / "work"),
                "--output", str(output), "--raw-jsonl", str(raw),
                "--rounds", "3", "--check-rounds", "0", "--scenarios", "closure-sparse:2",
            ]
            host = {"host_id": "test"}
            answer = b"0\t1\n"
            digest = hashlib.sha256(answer).hexdigest()
            fact_files = {"input.facts": digest}
            row = {"fact_files_sha256": fact_files, "output_tuples": 1,
                   "output_canonical_sha256": digest}
            if threaded or filtered or reference_both:
                reference.write_text(json.dumps({
                    "host": host,
                    "scenarios": {"closure-sparse:2": row},
                    "implementations": {"souffle": {"compile_observations": {}}},
                }))
                arguments.extend(["--reference", str(reference), "--reference-month", "2026-10"])
            if threaded:
                arguments.extend(["--thread-counts", "1,2", "--ergodis-parallel", str(root / "ergodis_n")])
            if threaded and not filtered:
                z3_reference = root / "z3-reference.json"
                z3_reference.write_text(json.dumps({
                    "host": host,
                    "z3": {"threads": 1},
                    "protocol": {"cpu": 3, "timeout_s": 600, "page_cache": "touch every input file",
                                 "timed_region": "spawn to reap"},
                    "results": {"closure-sparse:2": {
                        **row, "input_sha256": fact_files, "engines": {"z3": {"status": "timeout"}},
                    }},
                }))
                arguments.extend(["--z3-reference", str(z3_reference)])
            arguments.extend(["--engines", "ergodis"] if filtered else ["--souffle", str(root / "souffle")])
            for name in ("ergodis", "ergodis_n"):
                (root / name).touch()

            def emit(command, **_):
                self.assertEqual(command[:2], [str(root / "ergodis"), "emit"])
                facts = Path(command[-1])
                facts.mkdir(parents=True)
                (facts / "input.facts").write_bytes(b"changed\n" if fault == "facts" else answer)
                return SimpleNamespace(stdout='{"facts": {"input": 1}}')

            def sample(command, stdout, _timeout, _cpus=None):
                result = {"exit": 0, "wall_ns": 1000, "cpu_s": 0.001, "peak_rss_kib": 100,
                          "major_faults": 0, "timed_out": False}
                if "-o" in command:
                    self.assertFalse(filtered, "unselected Soufflé compiler invoked")
                    binary = Path(command[command.index("-o") + 1])
                    binary.touch()
                    binary.with_name(binary.name + ".cpp").write_text("PARALLEL_START" if "-j" in command else "")
                    return result
                out = Path(command[-1])
                self.assertFalse(filtered and "souffle" in out.name, "unselected Soufflé sample invoked")
                data = {"answer": b"1\t0\n", "duplicate": answer + answer}.get(fault, answer)
                (out / "path.csv").write_bytes(data)
                stdout.write_text(json.dumps({
                    **{f"{stage}_ns": 100 for stage in ("read", "prepare", "eval", "write", "total")},
                    "rounds": 1, "peak_rss_kib": 100,
                }))
                return result

            def canonical(path):
                data = path.read_bytes()
                return (digest if data == answer + answer else hashlib.sha256(data).hexdigest(), 1)

            with ExitStack() as stack:
                def open_output(*args, **kwargs):
                    return stack.enter_context(open(*args, **kwargs))

                for target, name, mock_args in (
                    (runner.subprocess, "run", {"side_effect": emit}),
                    (runner, "timed", {"side_effect": sample}),
                    (scaling, "timed", {"side_effect": sample}),
                    (runner, "canonical", {"side_effect": canonical}),
                    (runner, "git", {"return_value": ""}),
                    (runner, "run_date", {"return_value": "2026-12-04"}),
                    (runner, "retained_build", {"return_value": {"source_revision": "abc12345"}}),
                    (runner, "rustc_of", {"return_value": "test"}),
                    (runner, "machine_record", {"return_value": host}),
                    (runner, "loadavg", {"return_value": "1.0 1.0 1.0"}),
                    (runner, "public_path", {"side_effect": str}),
                ):
                    stack.enter_context(patch.object(target, name, **mock_args))
                stack.enter_context(patch.object(runner, "open", create=True, side_effect=open_output))
                stack.enter_context(patch("sys.argv", arguments))
                stack.enter_context(redirect_stderr(io.StringIO()))
                runner.main()
            return json.loads(output.read_text()), [json.loads(line) for line in raw.read_text().splitlines()]

    def test_rotation_and_summary(self):
        for threaded in (False, True):
            for filtered in (False, True):
                with self.subTest(threaded=threaded, filtered=filtered):
                    summary, records = self.run_cohort(threaded, filtered)
                    repeats = ["ergodis-1", "ergodis-2", "souffle-1", "souffle-2"] if threaded else ["ergodis", "souffle"]
                    expected = []
                    for round_index in range(3):
                        split = round_index % len(repeats)
                        for position, arm in enumerate(repeats[split:] + repeats[:split]):
                            if not filtered or arm.startswith("ergodis"):
                                expected.append((round_index, position, arm))
                    self.assertEqual([(r["round"], r["position"], r["arm" if threaded else "side"])
                                      for r in records if r["kind"] == "sample"], expected)
                    self.assertEqual("souffle" in summary["implementations"], not filtered)
                    self.assertEqual(summary["measurement_date"], "2026-12-04")
                    self.assertEqual(summary["implementations"]["ergodis"]["retained_build"]["source_revision"], "abc12345")
                    self.assertEqual(summary["implementations"]["ergodis"]["binary_revision"], "abc12345")
                    self.assertEqual(summary["runner_revision"], summary["implementations"]["ergodis"]["revision"])
                    self.assertEqual(summary["runner_dirty"], summary["implementations"]["ergodis"]["dirty"])
                    if filtered:
                        self.assertEqual(summary["reference_cohort"]["measurement_month"], "2026-10")
                        self.assertNotIn("ratio", summary["protocol"])
                        self.assertNotIn("souffle_mode", summary["protocol"])
                    row = summary["scenarios"]["closure-sparse:2"]
                    if threaded:
                        self.assertEqual(set(row["engines"]), {"ergodis"} if filtered else {"ergodis", "souffle", "z3"})
                        self.assertEqual(bool(row.get("ratios")), not filtered)
                        self.assertEqual("z3_cohort" in summary, not filtered)
                    else:
                        self.assertEqual("wall_ratio_ergodis_over_souffle" in row, not filtered)
                    self.assertEqual(row["output_tuples"], 1)

    def test_serial_reference_is_enforced_with_both_engines(self):
        for fault, message in (("facts", "facts differ"), ("answer", "differs")):
            with self.subTest(fault=fault), self.assertRaisesRegex(SystemExit, message):
                self.run_cohort(False, False, fault, reference_both=True)

    def test_filtered_rejects_input_and_answer_faults(self):
        for threaded in (False, True):
            for fault, message in (("facts", "facts differ"), ("answer", "differs"), ("duplicate", "duplicate")):
                with self.subTest(threaded=threaded, fault=fault), self.assertRaisesRegex(SystemExit, message):
                    self.run_cohort(threaded, True, fault)


if __name__ == "__main__":
    unittest.main()
