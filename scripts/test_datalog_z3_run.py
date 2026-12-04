"""Check Datalog runner engine selection with synthetic samples."""

import contextlib
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import datalog_z3_run as runner


class EngineSelectionTest(unittest.TestCase):
    def test_scaling_rotation_and_summary(self):
        for filtered in (False, True):
            with self.subTest(filtered=filtered), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                work = root / "work"
                facts = work / "access-1" / "facts"
                facts.mkdir(parents=True)
                (facts / "meta.json").write_text(json.dumps({"domain": 1, "facts": {}}))
                output = root / "output.json"
                raw = root / "raw.jsonl"
                answer = b"0\t0\n"
                digest = hashlib.sha256(answer).hexdigest()
                (facts / "input.facts").write_bytes(answer)
                original = root / "evidence" / "datalog-scaling.json"
                original.parent.mkdir()
                original.write_text(json.dumps({"results": {"access:1": {
                    "threads": {"ergodis": 2}, "fact_files_sha256": {"input.facts": digest},
                    "output_canonical_sha256": digest, "output_tuples": 1,
                }}}))
                historical = original.with_name("datalog-z3-scaling.json")
                historical.write_text("{}")
                z3_source = root / "benches" / "datalog-scaling" / "z3.cpp"
                z3_source.parent.mkdir(parents=True)
                z3_source.touch()
                z3 = root / "z3"
                if not filtered:
                    z3.touch()

                def sample(command, _stdout, _timeout, _cpus):
                    (Path(command[-1]) / "can_access.csv").write_bytes(answer)
                    return {"timed_out": False, "exit": 0, "wall_ns": 1000,
                            "cpu_s": 0.001, "peak_rss_kib": 100}

                arguments = [
                    "datalog_z3_run.py", "--suite", "scaling", "--rounds", "3",
                    "--ergodis", "ergodis", "--ergodis-parallel", "ergodis_n",
                    "--work", str(work), "--output", str(output), "--raw-jsonl", str(raw),
                ]
                arguments += (["--engines", "ergodis", "--reference-month", "2026-09"]
                              if filtered else ["--z3", str(z3)])
                with (
                    patch("sys.argv", arguments),
                    patch.object(runner, "ROOT", root),
                    patch.object(runner, "public_path", side_effect=lambda path: str(path.relative_to(root))),
                    patch.object(runner.subprocess, "check_output", side_effect=["test-rev", b""]),
                    patch.object(runner, "run_date", return_value="2026-12-03"),
                    patch.object(runner, "retained", return_value={"source_revision": "binary-rev"}),
                    patch.object(runner, "machine_record", return_value={}),
                    patch.object(runner, "cpu_controls", return_value={}),
                    patch.object(runner.base, "canonical", return_value=(digest, 1)) as canonical,
                    patch.object(runner.scaling, "timed", side_effect=sample) as timed,
                    contextlib.redirect_stdout(io.StringIO()),
                ):
                    runner.main()

                ordered = ["ergodis", "ergodis_n", "z3", "ergodis_n", "z3", "ergodis", "z3", "ergodis", "ergodis_n"]
                if filtered:
                    ordered = [arm for arm in ordered if arm != "z3"]
                self.assertEqual([Path(call.args[0][0]).name for call in timed.call_args_list], ordered)
                records = [json.loads(line) for line in raw.read_text().splitlines()]
                self.assertEqual([record["arm"] for record in records], ordered)
                self.assertTrue(all(record["output_canonical_sha256"] == digest for record in records))
                self.assertEqual(canonical.call_count, len(set(ordered)))
                summary = json.loads(output.read_text())
                self.assertEqual(set(summary["results"]["access:1"]["engines"]), set(ordered))
                self.assertEqual("z3" in summary, not filtered)
                self.assertEqual(summary.get("selected_engines"), ["ergodis"] if filtered else None)
                self.assertEqual(summary["measurement_date"], "2026-12-03")
                self.assertEqual(summary["source_revision"], "test-rev")
                self.assertEqual(summary["ergodis"]["source_revision"], "binary-rev")
                if filtered:
                    self.assertEqual(summary["historical_comparator"], {
                        "path": "evidence/datalog-z3-scaling.json",
                        "sha256": hashlib.sha256(b"{}").hexdigest(), "measurement_month": "2026-09",
                    })


if __name__ == "__main__":
    unittest.main()
