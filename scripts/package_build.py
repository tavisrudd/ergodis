"""Build environment and licence texts shared by the Python and npm packages."""

from __future__ import annotations

import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CARGO_HOME = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))


def portable_environment(name: str) -> dict[str, str]:
    """Return the environment without the build host's compiler flags or paths."""
    environment = {
        key: value for key, value in os.environ.items()
        if key not in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS")
        and not (key.startswith("CARGO_TARGET_") and key.endswith("_RUSTFLAGS"))
    }
    renames = {CARGO_HOME: "/cargo", ROOT: "/ergodis"}
    flags = [f"--remap-path-prefix={path}={label}" for path, label in renames.items()]
    if name.startswith("macos"):
        # Strip while linking: the signature then covers the stripped file.
        flags.append("-Clink-arg=-s")
    environment["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    return environment


def linked_packages(document: dict) -> list[dict]:
    """Return the third-party packages linked into the package."""
    packages = {package["id"]: package for package in document["packages"]}
    nodes = {node["id"]: node for node in document["resolve"]["nodes"]}
    pending, seen = [document["resolve"]["root"]], set()
    while pending:
        identity = pending.pop()
        if identity in seen:
            continue
        seen.add(identity)
        for dependency in nodes[identity]["deps"]:
            if any(kind["kind"] != "dev" for kind in dependency["dep_kinds"]):
                pending.append(dependency["pkg"])
    linked = [packages[identity] for identity in seen if packages[identity]["source"]]
    return sorted(linked, key=lambda package: (package["name"], package["version"]))


def notices(document: dict) -> str:
    """Return the licence texts of every linked third-party package."""
    sections = ["Licences of the third-party Rust packages linked into this package.\n"]
    for package in linked_packages(document):
        folder = Path(package["manifest_path"]).parent
        texts = sorted(
            path for path in folder.iterdir()
            if path.is_file() and path.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"))
        )
        title = f"{package['name']} {package['version']} ({package['license']})"
        body = "\n\n".join(path.read_text(encoding="utf-8", errors="replace").strip() for path in texts)
        sections.append(f"{'=' * 72}\n{title}\n{package['repository'] or ''}\n\n{body}\n")
    return "\n".join(sections)


def standard_library_notices() -> Path:
    """Return the licence texts of Rust's standard library and its vendored crates."""
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], cwd=ROOT, text=True).strip()
    path = Path(sysroot) / "share/doc/rust/COPYRIGHT-library.html"
    if not path.is_file():
        raise SystemExit(f"the Rust toolchain lacks {path}; install it with rustup's rust-docs")
    return path
