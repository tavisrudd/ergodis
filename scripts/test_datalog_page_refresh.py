"""Test mixed-date Datalog pages against the retained comparison shapes."""

import copy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import datalog_z3_page as scaling
import z3_comparison_page as overview

ROOT = scaling.scaling.ROOT


def read(path):
    return json.loads((ROOT / path).read_text())


class DatalogPageRefreshTest(unittest.TestCase):
    def test_scaling_uses_fresh_native_rows_and_retains_z3(self):
        old = read("evidence/datalog-z3-scaling.json")
        new = read("evidence/datalog-z3-scaling-2026-12-03-ergodis.json")
        reference = read("evidence/datalog-scaling.json")
        previous = read("wasm/www/datalog-z3-scaling.json")["queries"]
        result = scaling.build_queries(new, reference, old)
        for query, block in result.items():
            earlier = {row["facts"]: row for row in previous[query]["rows"]}
            for row in block["rows"]:
                self.assertEqual(row["engines"]["z3"], earlier[row["facts"]]["engines"]["z3"])
                name, = (name for name, source in new["results"].items()
                         if scaling.scaling.PAGE_KEY[source["query"]][0] == query
                         and reference["results"][name]["fact_total"] == row["facts"])
                self.assertEqual(row["input_sha256"], new["results"][name]["input_sha256"])
                for arm, key in (("ergodis", "ergodis_z3"), ("ergodis_n", "ergodis_z3_n")):
                    self.assertEqual(row["engines"][key]["ms"],
                                     new["results"][name]["engines"][arm]["wall_ms"]["geometric_mean"])
        new["results"]["access:1000"]["input_sha256"] = {}
        with self.assertRaisesRegex(ValueError, "input_sha256 differs"):
            scaling.build_queries(new, reference, old)

    def test_z3_scaling_cli_requires_control_month(self):
        new = read("evidence/datalog-z3-scaling-2026-12-03-ergodis.json")
        new["historical_comparator"].pop("measurement_month")
        with tempfile.TemporaryDirectory() as directory:
            summary = Path(directory) / "summary.json"
            output = summary.with_name("page.json")
            summary.write_text(json.dumps(new))
            arguments = ["datalog_z3_page.py", str(summary), str(output), "--z3-reference",
                         str(ROOT / "evidence/datalog-z3-scaling.json")]
            with patch("sys.argv", arguments), self.assertRaisesRegex(KeyError, "measurement_month"):
                scaling.main()
            self.assertFalse(output.exists())

    def test_legacy_refresh_preserves_non_datalog_and_z3(self):
        old = read("evidence/datalog-z3-legacy.json")
        new = copy.deepcopy(old)
        new["measurement_date"] = "2026-12-04"
        new["historical_comparator"] = {"measurement_month": "2026-09"}
        for row in new["results"].values():
            row["engines"].pop("z3")
            row["engines"]["ergodis"]["wall_ms"]["geometric_mean"] = 123
        page = read("wasm/www/matched-z3-comparisons.json")
        before = copy.deepcopy(page)
        overview.refresh_z3_page(page, new, old, {})
        control = {g["title"]: g for g in before["groups"]}
        for group in page["groups"]:
            prior = control[group["title"]]
            if group["title"] == overview.DATALOG_TITLE:
                self.assertIn(new["measurement_date"], group["note"])
                self.assertEqual(group["measurement_dates"]["ergodis"], new["measurement_date"])
                self.assertEqual(group["measurement_dates"]["z3"], "2026-09")
                self.assertIn("September 2026", group["note"])
                for row, original in zip(group["rows"], prior["rows"], strict=True):
                    self.assertEqual(row["z3"], original["z3"])
                    self.assertEqual(row["ergodis"]["ms"], 123)
            else:
                self.assertEqual(group, prior)
        new["historical_comparator"].pop("measurement_month")
        with self.assertRaisesRegex(KeyError, "measurement_month"):
            overview.refresh_z3_page(page, new, old, {})

    def test_overview_refresh_preserves_controls_and_deferred_groups(self):
        old = read("evidence/2026-10-16-datalog-threads.json")
        new = copy.deepcopy(old)
        new["measurement_date"] = "2026-12-05"
        new["reference_cohort"]["measurement_month"] = "2026-09"
        for row in new["scenarios"].values():
            native = row["engines"]["ergodis"]
            row["engines"] = {"ergodis": native}
            native["fastest"]["threads"] = 2
            for threads, arm in native["threads"].items():
                arm["wall_ms"]["geometric_mean"] = float(threads)
        page = read("wasm/www/matched-solver-comparisons.json")
        before = copy.deepcopy(page)
        overview.refresh_overview(page, new, old, {}, "2026-08")
        for group, prior in zip(page["groups"], before["groups"], strict=True):
            if group["id"] not in ("datalog-z3", "datalog-threads"):
                self.assertEqual(group, prior)
                continue
            self.assertTrue(group["historical"])
            self.assertIn(new["measurement_date"], group["note"])
            self.assertEqual(group["measurement_dates"]["ergodis"], new["measurement_date"])
            self.assertEqual(group["measurement_dates"]["souffle"], "2026-09")
            self.assertEqual(group["measurement_dates"]["z3"], "2026-08")
            for row, original in zip(group["rows"], prior["rows"], strict=True):
                controls = lambda r: [a for a in r["arms"] if not a["id"].startswith("ergodis")]
                self.assertEqual(controls(row), controls(original))
                ours, = (arm for arm in row["arms"] if arm["id"] == "ergodis")
                self.assertEqual(ours["ms"], 2 if group["id"] == "datalog-threads" else 1)
                if group["id"] == "datalog-threads":
                    self.assertIn(new["measurement_date"], ours["note"])
                    self.assertEqual(ours["threads"], 2)
                    self.assertEqual(row["thread_counts"]["souffle"], original["thread_counts"]["souffle"])
                    self.assertEqual([r["ms"] for r in row["thread_counts"]["ergodis"]], [1, 2, 4, 8, 12])
        new["reference_cohort"].pop("measurement_month")
        with self.assertRaisesRegex(KeyError, "measurement_month"):
            overview.refresh_overview(page, new, old, {}, "2026-08")


if __name__ == "__main__":
    unittest.main()
