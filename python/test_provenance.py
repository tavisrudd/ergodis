"""Check retained binary identity and shared cohort validation."""

import copy
import csv
from pathlib import Path
import tempfile
import unittest

from unittest import mock

import provenance
from provenance import require_same_cohort, retained_build


class RetainedBuildTests(unittest.TestCase):
    def test_requires_matching_name_and_digest_and_uses_latest_match(self):
        with tempfile.TemporaryDirectory() as directory:
            executable = Path(directory) / "driver"
            manifest = executable.with_name("MANIFEST.tsv")
            with manifest.open("w") as stream:
                writer = csv.writer(stream, delimiter="\t")
                writer.writerow(("path", "sha256", "git_rev", "dirty", "rustc", "profile", "features"))
                for name, digest, revision in (
                    ("driver", "correct", "older"),
                    ("driver", "correct", "latest"),
                    ("other-driver", "correct", "different-name"),
                    ("driver", "different", "different-digest"),
                ):
                    writer.writerow((str(executable.with_name(name)), digest, revision,
                                     "clean", "rustc test", "release", "parallel"))

            self.assertEqual(retained_build(executable, "correct"), {
                "source_revision": "latest", "source_dirty": False, "sha256": "correct",
                "compiler": "rustc test", "profile": "release", "features": "parallel",
            })
            self.assertIsNone(retained_build(executable.with_name("unknown-driver"), "correct"))
            self.assertIsNone(retained_build(executable, "unknown-digest"))

    def test_missing_manifest_returns_none(self):
        with tempfile.TemporaryDirectory() as directory:
            self.assertIsNone(retained_build(Path(directory) / "driver", "correct"))


class CohortValidationTests(unittest.TestCase):
    def test_rejects_mismatched_host_protocol_and_instances(self):
        old = {"host": {"host_id": "machine"}, "protocol": {"cpu": 3},
               "results": {"query:1": {"hash": "answer"}}}
        fields = {"rows": "results", "protocol_fields": ("cpu",), "row_fields": ("hash",)}
        require_same_cohort(copy.deepcopy(old), old, **fields)
        for section, changed, message in (
            ("host", {"host_id": "different-machine"}, "different hosts"),
            ("protocol", {"cpu": 4}, "protocol cpu differs"),
            ("results", {"query:2": {"hash": "answer"}}, "instances differ"),
        ):
            with self.subTest(section=section), self.assertRaisesRegex(ValueError, message):
                require_same_cohort({**old, section: changed}, old, **fields)



class MachineRecordTests(unittest.TestCase):
    def test_measured_cpu_only_when_asked(self):
        with mock.patch.object(provenance, "host_id", return_value="host"):
            self.assertNotIn("measured_cpu", provenance.machine_record())
            values = {"scaling_governor": "performance", "cpuinfo_max_freq": "5157895",
                      "thread_siblings_list": "3,15", "boost": "1", "no_turbo": None}
            with mock.patch.object(provenance, "read_optional", side_effect=lambda p: values.get(p.name)):
                cpu = provenance.machine_record(3)["measured_cpu"]
        self.assertEqual(cpu, {"cpu": 3, "governor": "performance", "max_khz": "5157895",
                               "boost": "1", "no_turbo": None, "thread_siblings": [3, 15]})

    def test_host_fields_and_optional_rows(self):
        new = {"host": {"host_id": "a", "cpu": 3}, "protocol": {"limit": 1}}
        require_same_cohort(new, copy.deepcopy(new), protocol_fields=("limit",), host_fields=("host_id", "cpu"))
        old = copy.deepcopy(new)
        old["host"]["cpu"] = 4
        with self.assertRaisesRegex(ValueError, "different hosts .cpu differs"):
            require_same_cohort(new, old, protocol_fields=("limit",), host_fields=("host_id", "cpu"))
        require_same_cohort(new, old, protocol_fields=("limit",))

    def test_cpu_list_ranges(self):
        self.assertEqual(provenance.cpu_list("0-2,7"), [0, 1, 2, 7])
        self.assertEqual(provenance.cpu_list(None), [])


if __name__ == "__main__":
    unittest.main()
