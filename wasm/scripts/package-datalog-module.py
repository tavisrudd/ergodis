"""Package the built Datalog provider module for the browser pages.

Usage: package-datalog-module.py BUILT_WASM OUT_DIR

OUT_DIR receives `manifest.json`, `LEGAL-NOTICE.txt` and the module under its
content name `SHA256.wasm`, the layout `module-host.js` loads. Older content
names in OUT_DIR are removed.
"""
import hashlib
import json
import sys
from pathlib import Path

NOTICE = (
    "Ergodis finite Boolean Datalog provider module.\n"
    "Copyright (C) 2026 Tavis Rudd <tavis@damnsimple.com>.\n"
    "Distributed under the GNU Affero General Public License, version 3 only\n"
    "(AGPL-3.0-only); see LICENSE in the Ergodis repository. Third-party\n"
    "components retain their respective licenses.\n"
)


def main() -> None:
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    built, out = Path(sys.argv[1]), Path(sys.argv[2])
    payload = built.read_bytes()
    if payload[:4] != b"\0asm":
        sys.exit(f"{built} is not a WebAssembly module")
    digest = hashlib.sha256(payload).hexdigest()
    out.mkdir(parents=True, exist_ok=True)
    for stale in out.glob("*.wasm"):
        if stale.name != f"{digest}.wasm":
            stale.unlink()
    (out / f"{digest}.wasm").write_bytes(payload)
    manifest = {
        "abi": 1,
        "capability": "finite.datalog",
        "schema": "finite-boolean-datalog-rules.v1",
        "target": "wasm32-unknown-unknown",
        "artifact": f"{digest}.wasm",
        "sha256": digest,
        "imports": [],
    }
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    (out / "LEGAL-NOTICE.txt").write_text(NOTICE)
    print(f"packaged {built.name} as {out / manifest['artifact']}")


if __name__ == "__main__":
    main()
