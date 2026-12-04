"""Check the output-only scaling page refresh preserves historical controls."""

import copy
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import datalog_scaling_run as runner


class CombinedPageTests(unittest.TestCase):
    def test_refresh_preserves_controls_and_rejects_mismatched_facts(self):
        historical = json.loads((runner.ROOT / "evidence/2026-10-16-datalog-scaling.json").read_text())
        fresh = copy.deepcopy(historical)
        fresh["measurement_date"] = "2026-12-04"
        fresh["historical_reference"] = {"measurement_month": "2026-09"}
        for result in fresh["results"].values():
            result["engines"] = {key: value for key, value in result["engines"].items()
                                 if key.startswith("ergodis")}
            result["engines"]["ergodis"]["wall_ms"]["geometric_mean"] = 987.65
            result["engines"]["ergodis_n"]["wall_ms"]["geometric_mean"] = 765.43
            if "ergodis_default_bound" in result["engines"]:
                result["engines"]["ergodis_default_bound"]["wall_ms"]["geometric_mean"] = 654.32
            result["certificate"]["independent_check_ms"]["median"] = 876.54
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            old, new, base, output = (root / name for name in ("old.json", "new.json", "base.json", "out.json"))
            old.write_text(json.dumps(historical)); new.write_text(json.dumps(fresh))
            runner.write_page(historical, old, base)
            before = json.loads(base.read_text())
            for result in historical["results"].values():
                query = runner.PAGE_KEY[result["query"]][0]
                row = next(row for row in before["queries"][query]["rows"]
                           if row["facts"] == result["fact_total"])
                row["input_sha256"] = result["fact_files_sha256"]
                row["output_sha256"] = result["output_canonical_sha256"]
            base.write_text(json.dumps(before))
            args = ["runner", "--historical", str(old), "--fresh", str(new),
                    "--base-page", str(base), "--page-output", str(output), "--write-combined-page"]
            with patch.object(sys, "argv", args):
                self.assertEqual(runner.main(), 0)
            after = json.loads(output.read_text())
            self.assertEqual(after["native_date"], "2026-12-04")
            self.assertEqual(after["control_date"], "2026-09")
            for name, block in before["queries"].items():
                rows = after["queries"][name]["rows"]
                self.assertEqual(len(rows), len(block["rows"]))
                for previous, current in zip(block["rows"], rows):
                    controls = lambda row: {k: v for k, v in row["engines"].items() if not k.startswith("ergodis")}
                    self.assertEqual(controls(previous), controls(current))
                    self.assertEqual(current["engines"]["ergodis"]["ms"], 987.65)
                    self.assertEqual(current["engines"]["ergodis_n"]["ms"], 765.43)
                    if "ergodis_default_bound" in previous["engines"]:
                        self.assertEqual(current["engines"]["ergodis_default_bound"]["ms"], 654.32)
                    self.assertEqual(current["engines"]["ergodis_check"]["ms"], 876.54)
            first = next(iter(fresh["results"].values()))
            saved_arm = first["engines"].pop("ergodis_n")
            new.write_text(json.dumps(fresh))
            with patch.object(sys, "argv", args), self.assertRaisesRegex(ValueError, "native arms differ"):
                runner.main()
            first["engines"]["ergodis_n"] = saved_arm
            first["output_canonical_sha256"] = "wrong"
            new.write_text(json.dumps(fresh))
            with patch.object(sys, "argv", args), self.assertRaisesRegex(ValueError, "output_canonical_sha256 differs"):
                runner.main()
            first["output_canonical_sha256"] = next(iter(historical["results"].values()))["output_canonical_sha256"]
            fresh["historical_reference"].pop("measurement_month")
            new.write_text(json.dumps(fresh))
            with patch.object(sys, "argv", args), self.assertRaisesRegex(KeyError, "measurement_month"):
                runner.main()


if __name__ == "__main__":
    unittest.main()
