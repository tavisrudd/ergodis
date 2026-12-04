"""Engine selection and certificate consistency for the VLSAT sample runner."""

import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

import run_vlsat_sample


class VlsatSampleTests(unittest.TestCase):
    def run_sample(self, options, records):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "sample.json"
            args = ["run_vlsat_sample.py", "--cnf", "input", "--output", str(output),
                    "--rounds", "3", *options]
            hashes = []
            records = iter(records)

            def run(command, **kwargs):
                if command[0] == "ergodis":
                    return Mock(stdout=json.dumps(next(records)))
                return Mock(stdout="", returncode=0)

            def digest(path):
                hashes.append(str(path))
                return str(path)

            with patch.object(sys, "argv", args), \
                 patch.object(run_vlsat_sample.subprocess, "run", side_effect=run) as calls, \
                 patch.object(run_vlsat_sample, "sha256", side_effect=digest), \
                 patch.object(run_vlsat_sample, "run_date", return_value="2026-12-03"), \
                 patch.object(run_vlsat_sample, "checkout_revision", return_value=("runner-rev", False)), \
                 patch.object(run_vlsat_sample, "retained_build", return_value={"source_revision": "build-rev"}), \
                 patch.object(run_vlsat_sample.platform, "platform", return_value="host"), \
                 patch.object(run_vlsat_sample.platform, "processor", return_value="cpu"):
                run_vlsat_sample.main()
            return json.loads(output.read_text()), calls.call_args_list, hashes

    def test_default_runs_and_records_all_engines(self):
        record = {"elapsed_ns": 10, "result": "unsat"}
        result, calls, hashes = self.run_sample(
            ["--ergodis", "ergodis", "--kissat", "kissat", "--z3", "z3",
             "--kissat-revision", "rev", "--z3-version", "ver"], [record] * 3)
        self.assertEqual([call.args[0][0] for call in calls],
                         ["ergodis", "ergodis", "ergodis", "kissat", "z3"])
        self.assertEqual(hashes, ["input", "ergodis", "kissat", "z3"])
        self.assertNotIn("selected_engines", result)
        self.assertEqual(result["method"]["ergodis_timed_region"],
                         "CNF parse, theorem recognition and certificate construction after file read")
        self.assertTrue(all(call.args[0] == ["ergodis", "input"] for call in calls[:3]))
        self.assertEqual(result["ergodis_rounds"], [record] * 3)
        self.assertEqual(result["ergodis_median_ns"], 10)
        self.assertEqual(result["measurement_date"], "2026-12-03")
        self.assertEqual(result["source_revision"], "runner-rev")
        self.assertEqual(result["retained_build"]["source_revision"], "build-rev")
        self.assertEqual(result["artifacts"]["kissat_revision"], "rev")
        self.assertEqual(result["artifacts"]["z3_version"], "ver")
        for engine in ("kissat", "z3"):
            self.assertEqual(result[engine]["status"], "completed")
            self.assertIsNone(result[f"{engine}_speedup_lower_bound"])

    def test_ergodis_only_never_uses_comparators(self):
        result, calls, hashes = self.run_sample(
            ["--engines", "ergodis", "--ergodis", "ergodis"],
            [{"elapsed_ns": 10, "result": "unsat"}] * 3)
        self.assertEqual([call.args[0][0] for call in calls], ["ergodis"] * 3)
        self.assertEqual(hashes, ["input", "ergodis"])
        self.assertEqual(result["selected_engines"], ["ergodis"])
        self.assertNotIn("kissat", result)
        self.assertNotIn("z3", result)

    def test_input_loading_flag_is_forwarded_and_described(self):
        result, calls, hashes = self.run_sample(
            ["--engines", "ergodis", "--ergodis", "ergodis", "--include-input-loading"],
            [{"elapsed_ns": 10, "result": "unsat"}] * 3)
        self.assertEqual([call.args[0] for call in calls],
                         [["ergodis", "input", "--include-input-loading"]] * 3)
        self.assertEqual(result["method"]["ergodis_timed_region"],
                         "CNF file read, parse, theorem recognition and certificate construction")
        self.assertEqual(hashes, ["input", "ergodis"])

    def test_rejects_changed_certificate(self):
        records = [{"elapsed_ns": 10, "result": "unsat"},
                   {"elapsed_ns": 11, "result": "sat"}]
        with self.assertRaisesRegex(ValueError, "certificate changed"):
            self.run_sample(["--engines", "ergodis", "--ergodis", "ergodis"], records)


if __name__ == "__main__":
    unittest.main()
