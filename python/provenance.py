#!/usr/bin/env python3
"""Publishable run provenance: anonymous host identity and scrubbed paths.

Benchmark evidence has to say enough about the machine for a reader to judge a
number, and nothing about who owns it. Two helpers do that:

`machine_record` replaces the hostname with a random UUID that is generated
once and kept in `~/.config/ergodis/host-id`, and adds the machine facts a
benchmark reader actually needs -- CPU model, core and thread counts, total
memory, kernel release, architecture. Runs from the same machine share a host
id, so results stay groupable, and the id reveals nothing on its own. The
mapping from an id back to a machine, if one is wanted, is local and private;
this repository never records it.

`public_path` renders a filesystem path as a repository-relative path when the
file is inside the repository, and as a bare file name otherwise. Every
provenance record pairs a path with a SHA-256, so the name is what a reader
needs and the absolute location is only a leak.
"""

from __future__ import annotations

import os
import platform
import re
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

HOST_ID_FILE = Path(
    os.environ.get(
        "ERGODIS_HOST_ID_FILE",
        Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config"))
        / "ergodis"
        / "host-id",
    )
)


def host_id() -> str:
    """Return this machine's anonymous, stable identifier, creating it once."""
    try:
        existing = HOST_ID_FILE.read_text().strip()
    except FileNotFoundError:
        existing = ""
    if existing:
        return existing
    generated = str(uuid.uuid4())
    HOST_ID_FILE.parent.mkdir(parents=True, exist_ok=True)
    HOST_ID_FILE.write_text(generated + "\n")
    return generated


def cpu_model() -> str | None:
    try:
        lines = Path("/proc/cpuinfo").read_text().splitlines()
    except OSError:
        return None
    for line in lines:
        if line.startswith("model name"):
            return line.split(":", 1)[1].strip()
    return None


def total_memory_bytes() -> int | None:
    try:
        lines = Path("/proc/meminfo").read_text().splitlines()
    except OSError:
        return None
    for line in lines:
        if line.startswith("MemTotal:"):
            return int(line.split()[1]) * 1024
    return None


def physical_cores() -> int | None:
    """Count distinct physical cores, or None when topology is unreadable."""
    root = Path("/sys/devices/system/cpu")
    try:
        cores = {
            (
                (cpu / "topology/physical_package_id").read_text().strip(),
                (cpu / "topology/core_id").read_text().strip(),
            )
            for cpu in root.glob("cpu[0-9]*")
            if (cpu / "topology/core_id").exists()
        }
    except OSError:
        return None
    return len(cores) or None


def machine_record() -> dict[str, object]:
    """Host provenance with the hostname replaced by an anonymous host id."""
    uname = platform.uname()
    return {
        "host_id": host_id(),
        "system": uname.system,
        "release": uname.release,
        "version": uname.version,
        "machine": uname.machine,
        "processor": uname.processor,
        "cpu_model": cpu_model(),
        "logical_cpus": os.cpu_count(),
        "physical_cores": physical_cores(),
        "total_memory_bytes": total_memory_bytes(),
    }


def anonymize_host(text: str) -> str:
    """Replace the local hostname with the host id inside captured output.

    Third-party tools print build banners carrying `uname -a`; the kernel and
    architecture in those banners are worth keeping and the node name is not.
    """
    node = platform.uname().node
    if not node:
        return text
    return re.sub(rf"\b{re.escape(node)}\b", host_id(), text)


def public_path(path: str | os.PathLike[str]) -> str:
    """Repository-relative path when inside the repository, else a file name."""
    resolved = Path(path).resolve()
    try:
        return str(resolved.relative_to(ROOT))
    except ValueError:
        return resolved.name
