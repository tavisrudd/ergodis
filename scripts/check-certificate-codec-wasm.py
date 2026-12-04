#!/usr/bin/env python3
"""Run the native-shared certificate codec cases in actual Node WebAssembly."""
from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
TARGET = "wasm32-unknown-unknown"


def main() -> None:
    env = os.environ.copy()
    env["RUSTFLAGS"] = " ".join(filter(None, [env.get("RUSTFLAGS", ""), "-C linker=wasm-ld"]))
    build = subprocess.run(
        ["cargo", "build", "--locked", "--lib", "-p", "ergodis",
         "-p", "ergodis-certificate-codec", "--target", TARGET,
         "--message-format=json"],
        cwd=ROOT, env=env, check=True, stdout=subprocess.PIPE, text=True,
    )
    libraries: dict[str, Path] = {}
    host_dependencies: set[Path] = set()
    for line in build.stdout.splitlines():
        record = json.loads(line)
        if record.get("reason") == "compiler-artifact":
            # Cargo reports the actual host artifact location, independently
            # of the target directory layout and selected build profile.
            if "proc-macro" in record["target"]["kind"]:
                host_dependencies.update(Path(name).parent for name in record["filenames"])
            for filename in record["filenames"]:
                if filename.endswith(".rlib"):
                    libraries[record["target"]["name"]] = Path(filename)
    codec = libraries["ergodis_certificate_codec"]
    fixture = codec.parent / "certificate_codec_fixture.wasm"
    subprocess.run(
        ["rustc", "--edition=2021", "--crate-type=cdylib", "--target", TARGET,
         "-C", "linker=wasm-ld", "-C", "panic=abort",
         "--extern", f"ergodis_certificate_codec={codec}",
         "--extern", f"ergodis={libraries['ergodis']}",
         "--extern", f"serde_json={libraries['serde_json']}",
         "--extern", f"serde={libraries['serde']}",
         "-L", f"dependency={libraries['serde_json'].parent}",
         *[arg for path in sorted(host_dependencies) for arg in ("-L", f"dependency={path}")],
         str(ROOT / "crates/certificate-codec/tests/wasm/fixture.rs"), "-o", str(fixture)],
        cwd=ROOT, check=True,
    )
    subprocess.run(
        ["node", str(ROOT / "crates/certificate-codec/tests/wasm/codec.test.mjs"), str(fixture)],
        cwd=ROOT, check=True,
    )


if __name__ == "__main__":
    main()
