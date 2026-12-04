"""Check retained binary identity and shared cohort validation."""

import copy
import csv
from pathlib import Path
import tempfile
import unittest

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


if __name__ == "__main__":
    unittest.main()
