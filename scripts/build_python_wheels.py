#!/usr/bin/env python3
"""Build Python wheels that carry the native executables for each platform.

Run from the checkout root with `cargo-zigbuild`, `zig` and `uv` on PATH and
the pinned Rust toolchain's standard library installed for each target. The
wheels are written to the output directory and checked; nothing is uploaded.
Publish only wheels this script wrote: a plain `pip wheel ./python` contains no
solver.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import tempfile
import zipfile
from pathlib import Path

from package_build import ROOT, notices, portable_environment, standard_library_notices

BINARIES = ("ergodis", "ergodis-rpc")
FEATURES = "parallel"
GLIBC = "2.17"
PLATFORMS = {
    "linux-x86_64": ("x86_64-unknown-linux-gnu", "manylinux_2_17_x86_64.manylinux2014_x86_64"),
    "linux-aarch64": ("aarch64-unknown-linux-gnu", "manylinux_2_17_aarch64.manylinux2014_aarch64"),
    "macos-arm64": ("aarch64-apple-darwin", "macosx_13_0_arm64"),
    "macos-x86_64": ("x86_64-apple-darwin", "macosx_13_0_x86_64"),
}


def metadata(target: str) -> dict:
    command = ["cargo", "metadata", "--locked", "--format-version", "1",
               "--features", FEATURES, "--filter-platform", target]
    return json.loads(subprocess.check_output(command, cwd=ROOT))


def check_wheel(output: Path, platform: str) -> None:
    """Refuse a wheel without its platform tag, executables or licence texts."""
    wheels = list(output.glob(f"ergodis-*-py3-none-{platform}.whl"))
    if len(wheels) != 1:
        raise SystemExit(f"expected one wheel tagged {platform}, found {len(wheels)}")
    with zipfile.ZipFile(wheels[0]) as archive:
        entries = {entry.filename: entry for entry in archive.infolist()}
    for binary in BINARIES:
        entry = entries.get(f"ergodis/bin/{binary}")
        if entry is None or not (entry.external_attr >> 16) & 0o111:
            raise SystemExit(f"{wheels[0].name} has no executable {binary}")
    for file in ("LICENSE", "THIRD-PARTY-NOTICES.txt", "COPYRIGHT-library.html"):
        if not any(path.endswith(f"/licenses/{file}") and entry.file_size
                   for path, entry in entries.items()):
            raise SystemExit(f"{wheels[0].name} has no {file}")


def build(name: str, output: Path) -> None:
    target, platform = PLATFORMS[name]
    document = metadata(target)
    zig_target = f"{target}.{GLIBC}" if name.startswith("linux") else target
    environment = portable_environment(name)
    command = ["cargo", "zigbuild", "--locked", "--release", "--features", FEATURES,
               "--target", zig_target]
    if name.startswith("linux"):
        command += ["--config", "profile.release.strip=true"]
    for binary in BINARIES:
        command += ["--bin", binary]
    subprocess.run(command, cwd=ROOT, env=environment, check=True)
    built = Path(document["target_directory"]) / target / "release"
    with tempfile.TemporaryDirectory() as scratch:
        stage = Path(scratch) / "python"
        stage.mkdir()
        shutil.copy(ROOT / "Cargo.toml", scratch)
        shutil.copytree(ROOT / "python/ergodis", stage / "ergodis",
                        ignore=shutil.ignore_patterns("__pycache__"))
        for file in ("python/pyproject.toml", "python/hatch_build.py", "python/PYPI.md", "LICENSE"):
            shutil.copy(ROOT / file, stage)
        (stage / "THIRD-PARTY-NOTICES.txt").write_text(notices(document), encoding="utf-8")
        shutil.copy(standard_library_notices(), stage)
        (stage / "bin").mkdir()
        for binary in BINARIES:
            if os.fsencode(Path.home()) in (built / binary).read_bytes():
                raise SystemExit(f"{name} {binary} contains a path from this machine")
            shutil.copy(built / binary, stage / "bin" / binary)
            (stage / "bin" / binary).chmod(0o755)
        environment["ERGODIS_WHEEL_PLATFORM"] = platform
        subprocess.run(["uv", "build", "--wheel", "--out-dir", str(output), str(stage)],
                       env=environment, check=True)
    check_wheel(output, platform)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="directory that receives the wheels")
    parser.add_argument("--platform", action="append", choices=sorted(PLATFORMS),
                        help="build only this platform; repeatable")
    arguments = parser.parse_args()
    output = arguments.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    for name in arguments.platform or PLATFORMS:
        build(name, output)


if __name__ == "__main__":
    main()
