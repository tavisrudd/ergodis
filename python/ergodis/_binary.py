"""Locate the native executables that ship inside the wheel, and read its version."""

from __future__ import annotations

import os
import re
import sys
from importlib import metadata
from pathlib import Path


class ErgodisNotFoundError(FileNotFoundError):
    """The native executable is not part of this installation."""

    __module__ = "ergodis"


def package_version() -> str:
    """The version of the package that is running: of its installed distribution,
    or of the checkout it runs from.

    An installed wheel records its version in its metadata, which counts only
    when its files are the ones imported, so that a checkout does not take
    the version of a wheel installed beside it. A checkout's version is read
    from the same `Cargo.toml` line that the build reads.
    """
    here = Path(__file__).resolve().with_name("__init__.py")
    try:
        distribution = metadata.distribution("ergodis")
        installed = Path(str(distribution.locate_file("ergodis/__init__.py"))).resolve()
        if installed == here:
            return distribution.version
    except (metadata.PackageNotFoundError, OSError):
        pass
    manifest = Path(__file__).resolve().parents[2] / "Cargo.toml"
    try:
        found = re.search(r'(?m)^version = "([^"]+)"$', manifest.read_text(encoding="utf-8"))
    except OSError:
        found = None
    return found[1] if found else "0+unknown"


def executable(name: str, variable: str) -> str:
    """Return the path of `name`: `variable` if set, else bundled, else a checkout build."""
    override = os.environ.get(variable)
    if override:
        if not Path(override).is_file():
            raise ErgodisNotFoundError(f"{variable} names {override}, which is not a file")
        return override
    suffix = ".exe" if sys.platform == "win32" else ""
    package = Path(__file__).resolve().parent
    candidates = (
        package / "bin" / (name + suffix),
        package.parents[1] / "target" / "release" / (name + suffix),
    )
    for candidate in candidates:
        if candidate.is_file():
            return os.fspath(candidate)
    raise ErgodisNotFoundError(
        f"this ergodis installation has no {name} executable for {sys.platform}; "
        f"install a wheel built for this platform, or build {name} with Cargo "
        f"and set {variable} to its path"
    )
