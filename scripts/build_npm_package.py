#!/usr/bin/env python3
"""Build the `ergodis` npm package and pack it into a directory.

Run from the checkout root as `nix run path:./nix#npm-pack -- OUTPUT`, which
puts `wasm-ld`, `wasm-opt`, `npm` and rustup on PATH. The pinned toolchain
comes from rustup, because it includes the standard library's licence texts.
Nothing is uploaded.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import tempfile
from base64 import b64encode
from pathlib import Path

from package_build import (
    CARGO_HOME, ROOT, notices, portable_environment, standard_library_notices,
)

MANIFEST = ROOT / "wasm/Cargo.toml"
PACKAGE = ROOT / "wasm/npm/package"
TARGET = "wasm32-unknown-unknown"


def metadata() -> dict:
    """Return Cargo's metadata with the npm module as the resolved root."""
    command = ["cargo", "metadata", "--locked", "--format-version", "1",
               "--filter-platform", TARGET, "--manifest-path", str(MANIFEST)]
    document = json.loads(subprocess.check_output(command, cwd=ROOT))
    document["resolve"]["root"] = next(
        package["id"] for package in document["packages"] if package["name"] == "ergodis-npm")
    return document


def build_module(document: dict, scratch: Path) -> bytes:
    environment = portable_environment(TARGET)
    environment["CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_LINKER"] = "wasm-ld"
    # The workspace profile favours size for the demonstration pages; the
    # solver is worth the larger module that full optimization makes.
    environment["CARGO_PROFILE_RELEASE_OPT_LEVEL"] = "3"
    subprocess.run(["cargo", "build", "--locked", "--release", "--package", "ergodis-npm",
                    "--target", TARGET, "--manifest-path", str(MANIFEST)],
                   cwd=ROOT, env=environment, check=True)
    built = Path(document["target_directory"]) / TARGET / "release/ergodis_npm.wasm"
    optimized = scratch / "ergodis.wasm"
    subprocess.run(["wasm-opt", "-O3", "--strip-debug", "--strip-producers", str(built),
                    "-o", str(optimized)], check=True)
    module = optimized.read_bytes()
    for path in (ROOT, CARGO_HOME, Path.home(), Path("/nix/store")):
        if os.fsencode(path) in module:
            raise SystemExit(f"the module contains a path from this machine, under {path}")
    return module


def worker_script() -> str:
    """Return the classic script that runs the engine inside a Worker."""
    engine = (PACKAGE / "engine.js").read_text(encoding="utf-8")
    declaration = "export function createEngine"
    if engine.count(declaration) != 1:
        raise SystemExit("engine.js no longer declares one exported createEngine")
    return engine.replace(declaration, "function createEngine") + (
        "let solve;\n"
        "onmessage = ({ data }) => {\n"
        "  if (solve) postMessage(solve(data));\n"
        "  else solve = createEngine(data);\n"
        "};\n")


def pack(output: Path) -> None:
    document = metadata()
    version = next(
        package["version"] for package in document["packages"] if package["name"] == "ergodis")
    with tempfile.TemporaryDirectory() as scratch:
        module = build_module(document, Path(scratch))
        stage = Path(scratch) / "package"
        shutil.copytree(PACKAGE, stage)
        shutil.copy(ROOT / "LICENSE", stage)
        shutil.copy(standard_library_notices(), stage)
        (stage / "THIRD-PARTY-NOTICES.txt").write_text(notices(document), encoding="utf-8")
        for name, text in (("module", b64encode(module).decode()), ("worker-script", worker_script())):
            (stage / f"{name}.js").write_text(f"export default {json.dumps(text)};\n", encoding="utf-8")
        manifest = json.loads((stage / "package.json").read_text(encoding="utf-8"))
        manifest = {"name": manifest.pop("name"), "version": version, **manifest}
        (stage / "package.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        subprocess.run(["npm", "pack", "--pack-destination", str(output), str(stage)],
                       cwd=scratch, check=True)
    print(f"WebAssembly module: {len(module)} bytes")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="directory that receives the packed package")
    output = parser.parse_args().output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    pack(output)


if __name__ == "__main__":
    main()
