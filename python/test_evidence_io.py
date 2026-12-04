"""Digest parity across empty, binary and multi-chunk inputs."""

import hashlib
from pathlib import Path
import tempfile
import unittest

from evidence_io import sha256
import import_qdist_native
import run_qdist_native_suite
import check_qdist_native_suite


class FileDigestTests(unittest.TestCase):
    def test_live_users_share_the_streaming_digest(self):
        for module in (import_qdist_native, run_qdist_native_suite, check_qdist_native_suite):
            self.assertIs(module.sha256, sha256)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "input"
            for payload in (b"", bytes(range(256)), b"x" * ((1 << 20) + 17)):
                path.write_bytes(payload)
                self.assertEqual(sha256(path), hashlib.sha256(payload).hexdigest())
            with self.assertRaises(FileNotFoundError):
                sha256(Path(directory) / "missing")


if __name__ == "__main__":
    unittest.main()
