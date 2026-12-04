"""Mocked execution checks for Datalog scaling engine selection."""

import contextlib
import hashlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

import datalog_scaling_run as runner


class ScalingSelectionTests(unittest.TestCase):
    def exercise(self, filtered=False, bad_output=None, typedb_home=False, reference=False):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            programs = root / "programs"
            programs.mkdir()
            (programs / "blast.sql").write_text("@THREADS@ @FACTS@ @OUT@")
            work = root / "work"
            raw = root / "raw.jsonl"
            output = root / "summary.json"
            args = ["runner", "--ergodis", "ergodis", "--ergodis-parallel", "parallel",
                    "--programs", str(programs), "--facts-script", "facts.mjs",
                    "--work", str(work), "--output", str(output), "--raw-jsonl", str(raw),
                    "--ladder", "blast-core:2", "--rounds", "7", "--check-rounds", "1",
                    "--thread-counts", "2", "--cpu-order", "0,1"]
            if typedb_home:
                args += ["--typedb-home", str(root / "missing-typedb"),
                         "--typedb-probe", "blast-core:2", "--probe-threads", "2",
                         "--probe-reps", "1"]
            if filtered:
                args += ["--engines", "ergodis"]
            else:
                args += ["--souffle", "souffle", "--duckdb", "duckdb", "--cc", "cc"]
            if reference:
                original = root / "historical.json"
                original.write_text(json.dumps({"results": {"blast-core:2": {
                    "fact_files_sha256": {"depends.facts": hashlib.sha256(b"1\t2\n").hexdigest()},
                    "output_canonical_sha256": hashlib.sha256(b"1\n").hexdigest(),
                    "output_tuples": 1,
                }}}))
                args += ["--reference", str(original), "--reference-month", "2026-09"]
            executed = []
            counts = {}
            metrics = {"exit": 0, "wall_ns": 1000000, "peak_rss_kib": 1,
                       "user_s": 0.001, "system_s": 0, "cpu_s": 0.001,
                       "minor_faults": 0, "major_faults": 0, "stderr": "", "timed_out": False}
            driver = {"rounds": 1, **{f"{stage}_ns": 1 for stage in
                                     ("read", "prepare", "eval", "write", "total")}}

            def subprocess_run(command, **kwargs):
                executed.append(command[0])
                if command[0] == "node" and "--version" not in command:
                    facts = Path(command[-1]); facts.mkdir(parents=True)
                    (facts / "depends.facts").write_text("1\t2\n")
                    return Mock(stdout=json.dumps({"query": "blast-core", "size": 2,
                        "domain": 2, "generator": "test", "facts": {"depends": 1}}))
                return Mock(stdout="fake version\n")

            def timed(command, stdout_path, timeout, cpus, env=None):
                executed.append(command[0])
                if stdout_path.name.startswith("compile-"):
                    binary = Path(command[command.index("-o") + 1])
                    binary.write_bytes(b"binary")
                    binary.with_name(binary.name + ".cpp").write_text(
                        "PARALLEL_START" if "-j" in command else "")
                elif stdout_path.name == "check.stdout":
                    stdout_path.write_text(json.dumps({"checker_agrees": True, "derivations": 1,
                        "source_bytes": 1, "encode_ns": 1, "certificate_ns": 1, "check_ns": 1}))
                else:
                    arm = stdout_path.stem
                    counts[arm] = counts.get(arm, 0) + 1
                    data = "1\n"
                    if arm == "ergodis" and bad_output == "duplicate":
                        data = "1\n1\n"
                    if arm == "ergodis" and bad_output == "changed" and counts[arm] == 2:
                        data = "2\n"
                    (stdout_path.parent / f"out-{arm}" / "affected.csv").write_text(data)
                    stdout_path.write_text(json.dumps(driver))
                return metrics.copy()

            def digest(path):
                data = Path(path).read_bytes() if Path(path).exists() else b"binary"
                return hashlib.sha256(data).hexdigest(), len(data)

            def canonical(path):
                lines = set(path.read_bytes().splitlines(keepends=True))
                return hashlib.sha256(b"".join(sorted(lines))).hexdigest(), len(lines)

            typedb = Mock()
            def typedb_sample(query, meta, programs, stem, case, out_dir, cpus):
                (out_dir / "affected.csv").write_text("1\n")
                (case / "typedb.stdout").write_text(json.dumps(driver))
                return {**metrics, "server_start_ns": 1, "server_peak_rss_kib": 1,
                        "client_peak_rss_kib": 1, "server_cpu_s": 0}
            typedb.sample.side_effect = typedb_sample
            typedb_factory = Mock(return_value=typedb)
            handles = []
            real_open = open

            def tracked_open(path, *args, **kwargs):
                handle = real_open(path, *args, **kwargs)
                if Path(path) == raw:
                    handles.append(handle)
                return handle

            with contextlib.ExitStack() as stack:
                stack.callback(lambda: [handle.close() for handle in handles])
                stack.enter_context(contextlib.redirect_stderr(io.StringIO()))
                stack.enter_context(patch("builtins.open", side_effect=tracked_open))
                stack.enter_context(patch.object(runner, "canonical", side_effect=canonical))
                stack.enter_context(patch.object(runner, "TypeDB", typedb_factory))
                stack.enter_context(patch.object(sys, "argv", args))
                stack.enter_context(patch.object(runner, "timed", side_effect=timed))
                stack.enter_context(patch.object(runner.subprocess, "run", side_effect=subprocess_run))
                stack.enter_context(patch.object(runner, "sha256_file", side_effect=digest))
                stack.enter_context(patch.object(runner, "rustc_of", return_value="rustc"))
                stack.enter_context(patch.object(runner, "git", return_value="revision"))
                stack.enter_context(patch.object(runner, "run_date", return_value="2026-12-03"))
                stack.enter_context(patch.object(runner, "retained_build", return_value={"source_revision": "build"}))
                stack.enter_context(patch.object(runner, "souffle_compile_config", return_value={}))
                stack.enter_context(patch.object(runner, "machine_record", return_value={}))
                stack.enter_context(patch.object(runner, "loadavg", return_value="0 0 0"))
                runner.main()
            if filtered and typedb_home:
                typedb_factory.assert_not_called()
            entries = [json.loads(line) for line in raw.read_text().splitlines()]
            return json.loads(output.read_text()), entries, executed

    def test_selected_engines_preserve_rotated_ergodis_samples(self):
        default, full_entries, _ = self.exercise()
        filtered, filtered_entries, executed = self.exercise(filtered=True)
        def ergodis_order(entries):
            return [(e["round"], e["arm"]) for e in entries if e["kind"] == "sample"
                    and e["arm"].startswith("ergodis")]
        self.assertEqual(ergodis_order(filtered_entries), ergodis_order(full_entries))
        self.assertEqual(len(ergodis_order(filtered_entries)), 14)
        self.assertFalse(any(name in executed for name in ("souffle", "duckdb", "cc")))
        self.assertTrue(filtered["results"]["blast-core:2"]["certificate"]["checker_agrees"])
        self.assertIn("souffle_1", default["results"]["blast-core:2"]["engines"])
        self.assertNotIn("souffle_1", filtered["results"]["blast-core:2"]["engines"])

    def test_excluded_typedb_preserves_rotation(self):
        _, full_entries, _ = self.exercise(typedb_home=True)
        _, filtered_entries, _ = self.exercise(filtered=True, typedb_home=True)
        def order(entries):
            return [(entry["round"], entry["arm"]) for entry in entries
                    if entry["kind"] == "sample" and entry["arm"].startswith("ergodis")]
        self.assertEqual(order(filtered_entries), order(full_entries))
        self.assertEqual(len(order(filtered_entries)), 14)
        self.assertEqual(sum(entry.get("arm") == "typedb" for entry in full_entries), 3)
        self.assertFalse(any(entry.get("arm") == "typedb" for entry in filtered_entries))

    def test_duplicate_and_changed_answers_fail(self):
        for output, error in (("duplicate", "duplicate output"), ("changed", "output changed")):
            with self.subTest(output=output), self.assertRaisesRegex(SystemExit, error):
                self.exercise(filtered=True, bad_output=output)

    def test_filtered_run_writes_page_provenance(self):
        summary, _, _ = self.exercise(filtered=True, reference=True)
        self.assertEqual(summary["measurement_date"], "2026-12-03")
        self.assertEqual(summary["historical_reference"]["measurement_month"], "2026-09")
        self.assertEqual(summary["runner_revision"], "revision")
        self.assertEqual(summary["implementations"]["ergodis"]["revision"], "revision")
        self.assertEqual(summary["implementations"]["ergodis"]["binary_revision"], "build")


if __name__ == "__main__":
    unittest.main()
