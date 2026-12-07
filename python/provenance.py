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

import csv
from datetime import date
import os
import platform
import re
import subprocess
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


def cpu_list(text: str | None) -> list[int]:
    """CPUs of a kernel CPU list such as `3,15` or `0-3`, sorted."""
    cpus: set[int] = set()
    for field in (text or "").split(","):
        if field:
            low, _, high = field.partition("-")
            cpus.update(range(int(low), int(high or low) + 1))
    return sorted(cpus)


def read_optional(path: Path) -> str | None:
    """A small system file's stripped text, or None when it cannot be read."""
    try:
        return path.read_text().strip()
    except OSError:
        return None


def machine_record(cpu: int | None = None) -> dict[str, object]:
    """Host provenance with the hostname replaced by an anonymous host id.

    With `cpu`, also the clock controls and hyperthread siblings of that CPU,
    read without changing them, for runs pinned to it.
    """
    uname = platform.uname()
    record: dict[str, object] = {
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
    if cpu is not None:
        base = Path(f"/sys/devices/system/cpu/cpu{cpu}")
        record["measured_cpu"] = {
            "cpu": cpu,
            "governor": read_optional(base / "cpufreq/scaling_governor"),
            "max_khz": read_optional(base / "cpufreq/cpuinfo_max_freq"),
            "boost": read_optional(Path("/sys/devices/system/cpu/cpufreq/boost")),
            "no_turbo": read_optional(Path("/sys/devices/system/cpu/intel_pstate/no_turbo")),
            "thread_siblings": cpu_list(read_optional(base / "topology/thread_siblings_list")),
        }
    return record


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


def run_date() -> str:
    """Return the run's local calendar date."""
    return date.today().isoformat()


def checkout_revision(root: Path) -> tuple[str, bool]:
    """Record the runner checkout separately from executable build metadata."""
    git = ["git", "-C", str(root)]
    revision = subprocess.check_output([*git, "rev-parse", "--short=8", "HEAD"], text=True).strip()
    dirty = bool(subprocess.check_output([*git, "status", "--porcelain"]))
    return revision, dirty


def retained_build(path: Path, fingerprint: str) -> dict | None:
    """Find the build record for a retained executable by name and digest."""
    try:
        with path.with_name("MANIFEST.tsv").open() as stream:
            rows = list(csv.DictReader(stream, delimiter="\t"))
    except FileNotFoundError:
        return None
    for row in reversed(rows):
        if row["sha256"] == fingerprint and Path(row["path"]).name == path.name:
            return {"source_revision": row["git_rev"], "source_dirty": row["dirty"] == "dirty",
                    "sha256": fingerprint, "compiler": row["rustc"], "profile": row["profile"],
                    "features": row["features"]}
    return None


def require_same_cohort(new, old, *, rows=None, protocol_fields, row_fields=(), host_fields=("host_id",)):
    """Require the same host, measurement protocol and input/answer cohort.

    `host_fields` names the host record fields that must match; `rows`, when
    given, names the per-instance results that must cover the same instances
    with the same `row_fields`.
    """
    for field in host_fields:
        if new["host"].get(field) != old["host"].get(field):
            raise ValueError("cohorts were measured on different hosts"
                             + ("" if field == "host_id" else f" ({field} differs)"))
    for field in protocol_fields:
        if new["protocol"][field] != old["protocol"][field]:
            raise ValueError(f"cohort protocol {field} differs")
    if rows is None:
        return
    if new[rows].keys() != old[rows].keys():
        raise ValueError("cohort instances differ")
    for name, result in new[rows].items():
        for field in row_fields:
            if result[field] != old[rows][name][field]:
                raise ValueError(f"{name}: cohort {field} differs")
