"""Streaming file digests shared by evidence producers and checkers."""

import hashlib
from pathlib import Path


def sha256(path: Path) -> str:
    """Return the SHA-256 digest without retaining the file in memory."""
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1 << 20):
            digest.update(chunk)
    return digest.hexdigest()
