#!/usr/bin/env python3
"""Whole-process scaling comparison of Datalog evaluation on the example queries.

The instances are the browser examples' own: the blast-radius query over a
synthetic package registry and the access audit over nested groups, written
by `datalog_scaling_facts.mjs` from the pages' generators at each size of a
ladder. Every engine reads the same tab-separated fact files and writes the
same output relation.

Arms:

- `ergodis`: the demand-driven Datalog evaluator through
  `crates/rules/examples/datalog_process.rs`, built without the `parallel`
  feature and pinned to one CPU. It is given the row bound the page hands the
  evaluator, where the page has one; on the access audit the
  `ergodis_default_bound` arm runs the same evaluation at the evaluator's
  default reservation instead.
- `ergodis_tN`: the same driver built with the `parallel` feature, run with
  `--threads N` on N CPUs, for every N of `--thread-counts`. It reads the
  facts, prepares, evaluates and writes on N threads and returns the same
  tuples.
- `souffle_1`, `souffle_tN`: Soufflé's executable compiled without `-j`, run
  at `-j 1` pinned to the same CPU, and an executable compiled with
  `souffle -j MAX -o`, run at `-j N` on N CPUs. Soufflé writes OpenMP
  parallel regions into its generated C++ only when the compiler itself is
  given `-j` above one, so the run checks that the serial source has none and
  the threaded source has some.
- `duckdb_1`, `duckdb_tN`: DuckDB's command-line shell running a recursive
  common table expression with `UNION` semantics, `SET threads = 1` pinned,
  and `SET threads = N` on N CPUs.
- `ergodis_n`, `souffle_n`, `duckdb_n` are not separate runs: at each input
  size they name the engine's fastest arm (lowest geometric mean wall time)
  among its one-thread arm and every thread count that completed, and keep
  every count's time beside it.
- `lower_bound`: a hand-written C graph search for the query (breadth-first
  search, or a per-user walk up the group nesting). It is a reference lower
  bound for a program written for one query, not a Datalog engine.
- `typedb`: TypeDB Community Edition, a database server, with the query as a
  recursive TypeQL stream function (`benches/datalog-scaling/*.tql`). Each
  sample starts a fresh server on an empty data directory and waits until it
  answers; that start is recorded separately. The timed region is then the
  client `datalog_typedb_client.py`: create the database and schema,
  bulk-load the facts with TypeDB's loader, run the query, and write the
  answer rows. Its CPU time and peak memory add the server's to the client's.
  It runs fewer rounds and has its own timeout; after a timeout it is not run
  at the larger sizes of that query.

Each sample is a fresh process under `choom -n 1000`; within a round the arms
run in an order rotated by the round number. Before every sample each fact
file is mapped and its pages touched, so every arm reads its input from the
page cache. The timed region is the whole process: startup, reading the
facts, evaluation, writing the complete output relation, and exit. Peak
resident set size is GNU time's `%M`; CPU time is the user and system time
`wait4` reports for the process and its children.

Exactness is checked before any ratio is read: on its first sample each arm's
output is reduced to its sorted distinct lines and hashed; every arm's digest
must equal Ergodis's and contain no duplicate line. A later sample whose raw
bytes differ from that arm's first (a multi-threaded writer may reorder rows)
is canonicalised again and must give the same digest.

An arm that exceeds the timeout or is killed for memory is recorded with that
status at that size and not run again at that size.

The certificate arm runs the driver's `check` mode in its own processes: it
evaluates, encodes the prepared source, builds the derivation certificate and
checks it with the independent checker, which re-admits the encoding itself.
No other arm produces a checkable certificate.

usage: datalog_scaling_run.py --ergodis BIN --souffle BIN --duckdb BIN --cc BIN
         --programs DIR --facts-script MJS --work DIR --output JSON
         --raw-jsonl JSONL --page-output JSON [--ladder SPEC] [--rounds N] ...
"""

from __future__ import annotations

import argparse
import json
import mmap
import os
import re
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import datalog_souffle_run as base  # noqa: E402
from datalog_souffle_run import (  # noqa: E402
    ROOT, canonical, describe, git, line_count, loadavg, ratio_interval,
    rustc_of, sha256_file, souffle_compile_config,
)
from provenance import machine_record, public_path, require_same_cohort, retained_build, run_date  # noqa: E402

SCHEMA = "ergodis-datalog-scaling-v2"
DEFAULT_LADDER = (
    "blast-core:4000,64000,250000,1000000,4000000,10000000;"
    "blast-mid:4000,64000,250000,1000000,4000000,10000000;"
    "access:1000,10000,50000,300000,1000000,1500000;"
    "blast-closure:4000,16000,64000,250000,500000,1000000"
)
# The transitive dependencies above 500,000 packages derive more rows than
# the evaluator's default capacity of 2^24 per relation, so the Ergodis arms
# pass this row bound there, as the driver's last argument.
CLOSURE_BOUND = 1 << 26
CLOSURE_DEFAULT_LIMIT = 500_000
# Input relations and their arities, for TypeDB's loader.
RELATIONS = {
    "blast-core": "depends:2,vulnerable:1",
    "blast-mid": "depends:2,vulnerable:1",
    "blast-closure": "depends:2",
    "access": "in_group:2,subgroup:2,role_of:2,user_role:2,grants:2",
}
MULTI_ENGINES = ("ergodis", "souffle", "duckdb")
ONE_THREAD_ARM = {"ergodis": "ergodis", "souffle": "souffle_1", "duckdb": "duckdb_1"}
# Query → (Soufflé program and SQL template stem, driver scenario, output
# relation, lower-bound mode or None).
QUERY = {
    "blast-core": ("blast", "blast", "affected", "blast"),
    "blast-mid": ("blast", "blast", "affected", "blast"),
    "blast-closure": ("blast_closure", "blast-closure", "reaches", None),
    "access": ("access", "access", "can_access", "access"),
}
PAGE_KEY = {
    "blast-core": ("blast", "Dependency blast radius, a core library vulnerable"),
    "blast-mid": ("blast_mid", "Dependency blast radius, a framework vulnerable"),
    "access": ("access", "Access audit over nested groups"),
    "blast-closure": ("closure", "Transitive dependencies of every package"),
}
MEMORY_PATTERNS = re.compile(
    r"out of memory|bad_alloc|Out of Memory|Cannot allocate|signal 9|Killed", re.I
)


def timed(command: list[str], stdout_path: Path, timeout: float, cpus: str,
          env: dict | None = None) -> dict:
    """One fresh process under choom and taskset; wall from spawn to reap.

    The process group is killed on timeout, so an engine forked by GNU time
    does not outlive it. Peak RSS is GNU time's `%M` for the engine alone.
    """
    rss_path = stdout_path.with_suffix(".rss")
    wrapped = ["choom", "-n", "1000", "--", "taskset", "-c", cpus,
               base.GNU_TIME, "-f", "%M", "-o", str(rss_path)] + command
    expired = threading.Event()
    with open(stdout_path, "wb") as out:
        started = time.perf_counter_ns()
        child = subprocess.Popen(wrapped, stdout=out, stderr=subprocess.PIPE,
                                 start_new_session=True, env=env)

        def expire() -> None:
            expired.set()
            try:
                os.killpg(child.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

        killer = threading.Timer(timeout, expire)
        killer.start()
        _, status, usage = os.wait4(child.pid, 0)
        wall_ns = time.perf_counter_ns() - started
        killer.cancel()
    assert child.stderr is not None
    stderr = child.stderr.read().decode(errors="replace")
    try:
        peak_rss_kib = int(rss_path.read_text().split()[-1])
    except (OSError, ValueError, IndexError):
        peak_rss_kib = -1
    return {
        "exit": os.waitstatus_to_exitcode(status),
        "wall_ns": wall_ns,
        "peak_rss_kib": peak_rss_kib,
        "user_s": usage.ru_utime,
        "system_s": usage.ru_stime,
        "cpu_s": usage.ru_utime + usage.ru_stime,
        "minor_faults": usage.ru_minflt,
        "major_faults": usage.ru_majflt,
        "stderr": stderr.strip()[-600:],
        "timed_out": expired.is_set(),
    }


def failure_status(result: dict) -> str | None:
    if result["timed_out"]:
        return "timeout"
    if result["exit"] != 0:
        if MEMORY_PATTERNS.search(result["stderr"]):
            return "oom"
        return "error"
    return None


def parse_ladder(spec: str) -> list[tuple[str, int]]:
    out = []
    for part in spec.split(";"):
        part = part.strip()
        if not part:
            continue
        query, sizes = part.split(":")
        if query not in QUERY:
            raise SystemExit(f"unknown query {query}")
        out.extend((query, int(size)) for size in sizes.split(","))
    return out


def bound(meta: dict) -> list[str]:
    """The page's row bound as the driver's optional last argument, or the
    closure's larger bound where the default capacity does not hold it."""
    if meta.get("max_rows"):
        return [str(meta["max_rows"])]
    if meta["query"] == "blast-closure" and meta["size"] > CLOSURE_DEFAULT_LIMIT:
        return [str(CLOSURE_BOUND)]
    return []


def cpu_set(threads: int, order: list[int]) -> str:
    return ",".join(str(c) for c in order[:threads])


def warm(directory: Path) -> None:
    """Map each input file and touch every page, so that every arm reads its
    input from the page cache. On a compressed file system a file that has
    not been mapped can otherwise be decompressed again on each read."""
    for path in sorted(directory.iterdir()):
        if path.suffix not in (".facts", ".csv") or path.stat().st_size == 0:
            continue
        with open(path, "rb") as handle, \
                mmap.mmap(handle.fileno(), 0, prot=mmap.PROT_READ) as view:
            sum(view[i] for i in range(0, len(view), mmap.PAGESIZE))


def cpu_ticks(pid: int) -> int:
    """User plus system time of a live process, in clock ticks."""
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def vm_hwm_kib(pid: int) -> int:
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith("VmHWM:"):
            return int(line.split()[1])
    return -1


def free_port() -> int:
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def typedb_csv(meta: dict, query: str) -> Path:
    """The loader's comma-separated inputs, written once per instance outside
    the timed region: one line per id of the domain, then each fact file."""
    target = meta["dir"].parent / "typedb-csv"
    if target.exists():
        return target
    staging = Path(tempfile.mkdtemp(dir=meta["dir"].parent, prefix="typedb-csv-"))
    with open(staging / "nodes.csv", "w", encoding="ascii") as out:
        out.writelines(f"{i}\n" for i in range(meta["domain"]))
    for item in RELATIONS[query].split(","):
        name = item.split(":")[0]
        data = (meta["dir"] / f"{name}.facts").read_bytes()
        (staging / f"{name}.csv").write_bytes(data.replace(b"\t", b","))
    staging.rename(target)
    return target


class TypeDB:
    """A TypeDB server started fresh for each sample, and its timed client."""

    def __init__(self, args: argparse.Namespace) -> None:
        self.home = args.typedb_home
        self.env = {**os.environ, "LD_LIBRARY_PATH": args.typedb_lib}
        self.client = Path(__file__).resolve().parent / "datalog_typedb_client.py"
        self.python = sys.executable
        self.batch_rows = args.typedb_batch_rows
        self.parallel_batches = args.typedb_parallel_batches
        self.timeout = args.typedb_timeout

    def sample(self, query: str, meta: dict, programs: Path, stem: str,
               case: Path, out_dir: Path, cpus: str) -> dict:
        csv_dir = typedb_csv(meta, query)
        warm(meta["dir"])
        warm(csv_dir)
        data = Path(tempfile.mkdtemp(dir=case, prefix="typedb-data-"))
        grpc_port, http_port = free_port(), free_port()
        http = f"http://127.0.0.1:{http_port}"
        command = [
            "choom", "-n", "1000", "--", "taskset", "-c", cpus,
            str(self.home / "server" / "typedb_server_bin"),
            "--config", str(self.home / "server" / "config.yml"),
            "--server.listen-address", f"127.0.0.1:{grpc_port}",
            "--server.http.listen-address", f"127.0.0.1:{http_port}",
            "--storage.data-directory", str(data / "db"),
            "--logging.directory", str(data / "logs"),
            "--diagnostics.reporting.metrics", "false",
            "--diagnostics.reporting.errors", "false",
            "--diagnostics.monitoring.enabled", "false",
        ]
        with open(data / "server.log", "wb") as log:
            started = time.perf_counter_ns()
            server = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT,
                                      env=self.env, start_new_session=True)
        try:
            while True:
                if server.poll() is not None:
                    raise SystemExit(f"TypeDB server exited: {(data / 'server.log').read_text()[-600:]}")
                try:
                    with urllib.request.urlopen(f"{http}/health", timeout=1) as response:
                        if response.status in (200, 204):
                            break
                except OSError:
                    pass
                if time.perf_counter_ns() - started > 120e9:
                    raise SystemExit("TypeDB server did not become ready in 120 s")
                time.sleep(0.005)
            ready_ns = time.perf_counter_ns() - started
            ticks_before = cpu_ticks(server.pid)
            result = timed(
                [self.python, str(self.client),
                 "--loader", str(self.home / "loader" / "typedb_loader_bin"),
                 "--address", f"127.0.0.1:{grpc_port}", "--http", http,
                 "--schema", str(programs / f"{stem}.tql"),
                 "--query", str(programs / f"{stem}.query.tql"),
                 "--csv-dir", str(csv_dir), "--relations", RELATIONS[query],
                 "--out", str(out_dir / f"{QUERY[query][2]}.csv"),
                 "--work", str(data / "client"),
                 "--batch-rows", str(self.batch_rows),
                 "--parallel-batches", str(self.parallel_batches)],
                case / "typedb.stdout", self.timeout, cpus, env=self.env)
            alive = server.poll() is None
            server_ticks = cpu_ticks(server.pid) - ticks_before if alive else 0
            server_hwm = vm_hwm_kib(server.pid) if alive else -1
        finally:
            if server.poll() is None:
                os.killpg(server.pid, signal.SIGTERM)
                try:
                    server.wait(60)
                except subprocess.TimeoutExpired:
                    os.killpg(server.pid, signal.SIGKILL)
                    server.wait()
            # The data directory is this sample's own, made by mkdtemp above.
            assert data.parent == case and data.name.startswith("typedb-data-")
            shutil.rmtree(data)
        tick = os.sysconf("SC_CLK_TCK")
        result.update(
            server_start_ns=ready_ns,
            server_peak_rss_kib=server_hwm,
            client_peak_rss_kib=result["peak_rss_kib"],
            client_user_system_s=result["user_s"] + result["system_s"],
            server_cpu_s=server_ticks / tick,
            cpu_s=result["cpu_s"] + server_ticks / tick,
        )
        if server_hwm >= 0 and result["peak_rss_kib"] >= 0:
            result["peak_rss_kib"] = server_hwm + result["peak_rss_kib"]
        result["server_exit"] = None if alive else server.returncode
        if not alive:
            # A server killed by SIGKILL here was killed by the kernel's
            # out-of-memory killer: nothing else sends it, and choom makes the
            # benchmark process its first choice.
            why = (f"TypeDB server killed by signal {-server.returncode}"
                   if server.returncode < 0 else
                   f"TypeDB server exited with status {server.returncode}")
            result.update(exit=result["exit"] or 1, stderr=f"{why}; client: {result['stderr'][-300:]}")
        return result


def sql_file(template: Path, threads: int, facts: Path, out: Path, path: Path) -> Path:
    text = (template.read_text().replace("@THREADS@", str(threads))
            .replace("@FACTS@", str(facts)).replace("@OUT@", str(out)))
    path.write_text(text)
    return path


def summarize_wall(samples: list[dict]) -> dict:
    walls = [s["wall_ns"] / 1e6 for s in samples]
    interval = ratio_interval(walls)
    out = {**describe(walls), "geometric_mean": interval["geometric_mean"]}
    if "ci95" in interval:
        out["ci95"] = interval["ci95"]
    return out


def main() -> int:
    """Run selected engines or combine their saved results for the page."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--write-combined-page", action="store_true")
    parser.add_argument("--historical", type=Path)
    parser.add_argument("--fresh", type=Path)
    parser.add_argument("--base-page", type=Path)
    parser.add_argument("--engines", nargs="+",
                        choices=("ergodis", "souffle", "duckdb", "lower_bound", "typedb"),
                        default=["ergodis", "souffle", "duckdb", "lower_bound", "typedb"],
                        help="engines to measure; Ergodis is required for answer checks")
    parser.add_argument("--ergodis", type=Path)
    parser.add_argument("--ergodis-parallel", type=Path,
                        help="the driver built with the `parallel` feature")
    parser.add_argument("--typedb-home", type=Path,
                        help="unpacked TypeDB release; without it there is no TypeDB arm")
    parser.add_argument("--typedb-lib", default="",
                        help="directory holding the C++ runtime the TypeDB binaries load")
    parser.add_argument("--typedb-version", default="")
    parser.add_argument("--typedb-archive", default="")
    parser.add_argument("--typedb-sha256", default="")
    parser.add_argument("--typedb-rounds", type=int, default=3)
    parser.add_argument("--typedb-timeout", type=float, default=300.0)
    parser.add_argument("--typedb-batch-rows", type=int, default=250)
    parser.add_argument("--typedb-parallel-batches", type=int, default=4)
    parser.add_argument("--typedb-probe",
                        default="blast-core:64000,access:50000,blast-closure:16000")
    parser.add_argument("--souffle", type=Path)
    parser.add_argument("--souffle-version", default="")
    parser.add_argument("--duckdb", type=Path)
    parser.add_argument("--duckdb-version", default="")
    parser.add_argument("--cc", type=Path)
    parser.add_argument("--node", default="node")
    parser.add_argument("--gnu-time", default="time")
    parser.add_argument("--nixpkgs-rev", default="")
    parser.add_argument("--programs", type=Path)
    parser.add_argument("--facts-script", type=Path)
    parser.add_argument("--work", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--raw-jsonl", type=Path)
    parser.add_argument("--reference", type=Path, help="reference summary for input and answer checks")
    parser.add_argument("--reference-month", help="measurement month of the retained reference (YYYY-MM)")
    parser.add_argument("--page-output", type=Path)
    parser.add_argument("--ladder", default=DEFAULT_LADDER)
    parser.add_argument("--rounds", type=int, default=7)
    parser.add_argument("--large-rounds", type=int, default=5,
                        help="rounds for instances with more than --large-facts facts")
    parser.add_argument("--large-facts", type=int, default=20_000_000)
    parser.add_argument("--check-rounds", type=int, default=3)
    parser.add_argument("--cpu", type=int, default=3)
    parser.add_argument("--cpu-order", default="0,1,2,3,4,5,6,7,8,9,10,11",
                        help="logical CPUs, one per physical core, fastest first")
    parser.add_argument("--thread-counts", default="2,4,8,12",
                        help="counts above one at which every multi-threaded engine runs at every size")
    parser.add_argument("--probe-threads", default="2,4,8,12",
                        help="TypeDB thread probe counts")
    parser.add_argument("--probe-reps", type=int, default=3)
    parser.add_argument("--timeout", type=float, default=300.0)
    args = parser.parse_args()
    required = (("historical", "fresh", "base_page", "page_output") if args.write_combined_page
                else ("ergodis", "ergodis_parallel", "programs", "facts_script", "work", "output", "raw_jsonl"))
    missing = [f"--{name.replace('_', '-')}" for name in required if getattr(args, name) is None]
    if missing:
        parser.error("missing required arguments: " + ", ".join(missing))
    if args.write_combined_page:
        return write_combined_page(args)
    if bool(args.reference) != bool(args.reference_month):
        parser.error("--reference and --reference-month must be used together")
    if "ergodis" not in args.engines:
        parser.error("--engines must include ergodis for answer checks")
    for engine, binary in (("souffle", args.souffle), ("duckdb", args.duckdb),
                           ("lower_bound", args.cc)):
        if engine in args.engines and binary is None:
            parser.error(f"{engine} requires its executable argument")
    base.GNU_TIME = args.gnu_time
    measurement_date = run_date()
    reference = json.loads(args.reference.read_text()) if args.reference else None
    typedb = TypeDB(args) if args.typedb_home and "typedb" in args.engines else None
    order = [int(c) for c in args.cpu_order.split(",")]
    single = str(args.cpu)

    args.work.mkdir(parents=True, exist_ok=True)
    raw = open(args.raw_jsonl, "w", encoding="utf-8", buffering=1)

    def record(entry: dict) -> None:
        raw.write(json.dumps(entry, sort_keys=True, separators=(",", ":")) + "\n")

    host_before = loadavg()
    bin_dir = args.work / "bin"
    bin_dir.mkdir(exist_ok=True)

    sweep = [int(t) for t in args.thread_counts.split(",")]
    if not sweep or min(sweep) < 2 or max(sweep) > len(order) or sweep != sorted(set(sweep)):
        raise SystemExit("--thread-counts must be increasing counts from 2 to the CPU order's length")

    # Compile each Soufflé program twice, untimed: serially for the one-thread
    # arm and with -j at the largest count for every threaded arm, and the
    # lower bound once.
    compiled: dict[str, dict] = {}
    if "souffle" in args.engines:
        for stem in sorted({q[0] for q in QUERY.values()}):
            compiled[stem] = {}
            for variant, jobs in (("serial", []), ("parallel", ["-j", str(sweep[-1])])):
                binary = bin_dir / f"souffle-{stem}-{variant}"
                observation = timed([str(args.souffle), *jobs, "-o", str(binary),
                                     str(args.programs / f"{stem}.dl")],
                                    args.work / f"compile-{stem}-{variant}.out", args.timeout, single)
                if observation["exit"] != 0:
                    raise SystemExit(f"souffle -o failed for {stem}: {observation['stderr']}")
                record({"kind": "souffle-compile", "program": stem, "variant": variant, **observation})
                regions = binary.with_name(binary.name + ".cpp").read_text().count("PARALLEL_START")
                if (regions > 0) != (variant == "parallel"):
                    raise SystemExit(f"{stem} {variant}: {regions} parallel regions generated")
                compiled[stem][variant] = {"binary": binary, "wall_ms": observation["wall_ns"] / 1e6,
                                           "binary_sha256": sha256_file(binary)[0],
                                           "compile_flags": [*jobs, "-o"], "parallel_regions": regions}
    lower_bound = bin_dir / "lower_bound"
    cc_flags = ["-O3", "-march=native"]
    if "lower_bound" in args.engines:
        subprocess.run([str(args.cc), *cc_flags, "-o", str(lower_bound),
                        str(args.programs / "lower_bound.c")], check=True)
        cc_version = subprocess.run([str(args.cc), "--version"], capture_output=True,
                                    text=True).stdout.splitlines()[0]

    instances: dict[tuple[str, int], dict] = {}

    def instance(query: str, size: int) -> dict:
        key = (query, size)
        if key in instances:
            return instances[key]
        facts = args.work / f"{query}-{size}" / "facts"
        emitted = subprocess.run(
            [args.node, str(args.facts_script), query, str(size), str(facts)],
            check=True, capture_output=True, text=True,
        )
        meta = json.loads(emitted.stdout.strip().splitlines()[-1])
        meta["fact_files_sha256"] = {
            path.name: sha256_file(path)[0] for path in sorted(facts.glob("*.facts"))
        }
        meta["dir"] = facts
        instances[key] = meta
        return meta

    def commands(query: str, size: int, meta: dict, case: Path,
                 threads: dict[str, int]) -> dict[str, tuple[list[str], str, Path, str]]:
        stem, scenario, output, lb_mode = QUERY[query]
        facts = meta["dir"]
        arms: dict[str, tuple[list[str], str, Path, str]] = {}
        out = {name: case / f"out-{name}" for name in
               ("ergodis", "souffle_1", "duckdb_1", "lower_bound", "typedb",
                *(f"{engine}_t{n}" for engine in MULTI_ENGINES for n in sweep))}
        for directory in out.values():
            directory.mkdir(parents=True, exist_ok=True)
        arms["ergodis"] = ([str(args.ergodis), "run", scenario, str(meta["domain"]),
                            str(facts), str(out["ergodis"])] + bound(meta),
                           single, out["ergodis"], "ergodis")
        for n in sweep:
            name = f"ergodis_t{n}"
            arms[name] = ([str(args.ergodis_parallel), "run", "--threads", str(n),
                           scenario, str(meta["domain"]), str(facts),
                           str(out[name])] + bound(meta), cpu_set(n, order), out[name], "ergodis")
        if query == "access":
            # The same evaluation without the page's row bound, at the
            # evaluator's default reservation.
            out["ergodis_default_bound"] = case / "out-ergodis_default_bound"
            out["ergodis_default_bound"].mkdir(parents=True, exist_ok=True)
            arms["ergodis_default_bound"] = (
                [str(args.ergodis), "run", scenario, str(meta["domain"]), str(facts),
                 str(out["ergodis_default_bound"])], single, out["ergodis_default_bound"], "ergodis")
        serial = str(compiled[stem]["serial"]["binary"]) if "souffle" in args.engines else ""
        arms["souffle_1"] = ([serial, "-j", "1", "-F", str(facts), "-D",
                              str(out["souffle_1"])], single, out["souffle_1"], "souffle")
        parallel = str(compiled[stem]["parallel"]["binary"]) if "souffle" in args.engines else ""
        for n in sweep:
            name = f"souffle_t{n}"
            arms[name] = ([parallel, "-j", str(n), "-F", str(facts), "-D", str(out[name])],
                          cpu_set(n, order), out[name], "souffle")
        template = args.programs / f"{stem}.sql"
        for name, count, cpus in (("duckdb_1", 1, single),
                                  *((f"duckdb_t{n}", n, cpu_set(n, order)) for n in sweep)):
            script = (sql_file(template, count, facts, out[name], case / f"{name}.sql")
                      if "duckdb" in args.engines else case / f"{name}.sql")
            arms[name] = ([str(args.duckdb), "-batch", "-f", str(script)], cpus, out[name], "duckdb")
        if lb_mode:
            arms["lower_bound"] = ([str(lower_bound), lb_mode, str(facts),
                                    str(out["lower_bound"])], single, out["lower_bound"], "lower_bound")
        if args.typedb_home and "typedb" in threads:
            # Not a plain command: `TypeDB.sample` starts the server and runs
            # the timed client.
            arms["typedb"] = ([], cpu_set(threads["typedb"], order), out["typedb"], "typedb")
        return arms

    def run_arm(name: str, query: str, meta: dict, case: Path,
                arm: tuple[list[str], str, Path, str]) -> dict:
        command, cpus, out_dir, engine = arm
        if engine == "typedb":
            assert typedb is not None
            return typedb.sample(query, meta, args.programs, QUERY[query][0], case,
                                 out_dir, cpus)
        warm(meta["dir"])
        return timed(command, case / f"{name}.stdout", args.timeout, cpus)

    # TypeDB thread probe: its fastest thread count per query family, from a
    # few samples at one size. The Datalog engines and DuckDB instead run at
    # every count at every size.
    probe: dict[str, dict] = {}
    best_threads: dict[str, dict[str, int]] = {}
    counts = [int(t) for t in args.probe_threads.split(",")]

    def run_probe(spec: str, engines: tuple[str, ...]) -> None:
        for item in spec.split(","):
            query, size_text = item.split(":")
            stem = QUERY[query][0]
            meta = instance(query, int(size_text))
            case = args.work / f"probe-{query}-{size_text}"
            case.mkdir(parents=True, exist_ok=True)
            table: dict[str, dict[int, float]] = {engine: {} for engine in engines}
            cpu: dict[str, dict[int, float]] = {engine: {} for engine in engines}
            for count in counts:
                arms = commands(query, int(size_text), meta, case,
                                {engine: count for engine in engines})
                for engine in engines:
                    arm = "typedb"
                    walls, cpus_s = [], []
                    for rep in range(args.probe_reps):
                        result = run_arm(arm, query, meta, case, arms[arm])
                        record({"kind": "thread-probe", "query": query,
                                "size": int(size_text), "engine": engine,
                                "threads": count, "rep": rep, "cpus": arms[arm][1],
                                "loadavg": loadavg(), **result})
                        if failure_status(result):
                            walls = []
                            break
                        walls.append(result["wall_ns"] / 1e6)
                        cpus_s.append(result["cpu_s"] * 1e3)
                    if walls:
                        table[engine][count] = statistics.median(walls)
                        cpu[engine][count] = statistics.median(cpus_s)
            chosen = {engine: min(times, key=times.get)
                      for engine, times in table.items() if times}
            best_threads.setdefault(stem, {}).update(chosen)
            entry = probe.setdefault(query, {})
            entry.setdefault("size", {}).update({engine: int(size_text) for engine in engines})
            entry.setdefault("median_wall_ms", {}).update(
                {e: {str(k): v for k, v in t.items()} for e, t in table.items()})
            entry.setdefault("median_cpu_ms", {}).update(
                {e: {str(k): v for k, v in t.items()} for e, t in cpu.items()})
            entry.setdefault("chosen", {}).update(chosen)
            print(f"probe {query}:{size_text}: {chosen} {table}", file=sys.stderr)

    if typedb:
        run_probe(args.typedb_probe, ("typedb",))

    results: dict[str, dict] = {}
    typedb_stopped: dict[str, tuple[int, str]] = {}
    for query, size in parse_ladder(args.ladder):
        stem, scenario, output, _ = QUERY[query]
        meta = instance(query, size)
        prior = reference["results"][f"{query}:{size}"] if reference else None
        if prior and meta["fact_files_sha256"] != prior["fact_files_sha256"]:
            raise ValueError(f"{query}:{size}: input digest differs from the reference")
        fact_total = sum(meta["facts"].values())
        rounds = args.large_rounds if fact_total > args.large_facts else args.rounds
        case = args.work / f"{query}-{size}"
        threads = {**({"typedb": len(order)} if args.typedb_home else {}),
                   **best_threads.get(stem, {})}
        status: dict[str, str] = {}
        if typedb and query in typedb_stopped:
            # TypeDB failed at a smaller size of this query; a larger one
            # would only spend the timeout again.
            threads.pop("typedb", None)
            stopped_size, why = typedb_stopped[query]
            status["typedb"] = f"not run: {why} at {stopped_size:,}"
        arms = commands(query, size, meta, case, threads)
        names = list(arms)
        arm_rounds = {name: min(rounds, args.typedb_rounds) if name == "typedb" else rounds
                      for name in names}
        samples: dict[str, list[dict]] = {name: [] for name in names}
        first_raw: dict[str, str] = {}
        digest: dict[str, tuple[str, int]] = {}
        for round_index in range(rounds):
            live = [n for n in names if n not in status and round_index < arm_rounds[n]]
            shift = round_index % len(live)
            for name in live[shift:] + live[:shift]:
                _, cpus, out_dir, engine = arms[name]
                if engine not in args.engines:
                    continue
                load = loadavg()
                result = run_arm(name, query, meta, case, arms[name])
                entry = {"kind": "sample", "query": query, "size": size, "arm": name,
                         "round": round_index, "cpus": cpus, "loadavg": load, **result}
                failed = failure_status(result)
                if failed:
                    if failed == "error" and name != "typedb":
                        raise SystemExit(f"{query}:{size} {name} failed: {result['stderr']}")
                    status[name] = failed
                    entry["status"] = failed
                    record(entry)
                    if name == "typedb":
                        typedb_stopped[query] = (size, failed)
                    print(f"{query}:{size} {name}: {failed} {result['stderr'][-300:]}",
                          file=sys.stderr)
                    continue
                csv = out_dir / f"{output}.csv"
                raw_sha, raw_bytes = sha256_file(csv)
                if name not in first_raw:
                    first_raw[name] = raw_sha
                    digest[name] = canonical(csv)
                    if digest[name][1] != line_count(csv):
                        raise SystemExit(f"{query}:{size} {name}: duplicate output tuples")
                elif raw_sha != first_raw[name] and canonical(csv) != digest[name]:
                    raise SystemExit(f"{query}:{size} {name}: output changed between samples")
                entry.update(output_sha256=raw_sha, output_bytes=raw_bytes)
                if name in ("ergodis", "typedb") or name.startswith("ergodis_t"):
                    entry["driver"] = json.loads(
                        (case / f"{name}.stdout").read_text().strip().splitlines()[-1])
                record(entry)
                samples[name].append(entry)
            if round_index == 0:
                if "ergodis" not in digest:
                    raise SystemExit(f"{query}:{size}: Ergodis did not complete")
                if prior and digest["ergodis"] != (prior["output_canonical_sha256"], prior["output_tuples"]):
                    raise ValueError(f"{query}:{size}: output digest or tuple count differs from the reference")
            for name, value in digest.items():
                if value != digest["ergodis"]:
                    raise SystemExit(f"{query}:{size}: {name} output {value} "
                                     f"differs from Ergodis {digest['ergodis']}")

        checks = []
        for check_round in range(args.check_rounds):
            result = timed([str(args.ergodis), "check", scenario, str(meta["domain"]),
                            str(meta["dir"]), str(case / "out-check")] + bound(meta),
                           case / "check.stdout", args.timeout, single)
            if failure_status(result):
                record({"kind": "certificate", "query": query, "size": size,
                        "round": check_round, "status": failure_status(result), **result})
                break
            driver = json.loads((case / "check.stdout").read_text().strip().splitlines()[-1])
            if not driver.get("checker_agrees"):
                raise SystemExit(f"{query}:{size}: checker disagreed")
            entry = {"kind": "certificate", "query": query, "size": size,
                     "round": check_round, "loadavg": loadavg(), "driver": driver, **result}
            record(entry)
            checks.append(entry)

        by_round = {name: {s["round"]: s for s in samples[name]} for name in names}
        # Each multi-threaded engine's fastest arm at this size, among its
        # one-thread arm and every count that completed in every round.
        fastest: dict[str, str] = {}
        for engine in MULTI_ENGINES:
            candidates = [ONE_THREAD_ARM[engine], *(f"{engine}_t{n}" for n in sweep)]
            complete = [c for c in candidates if c not in status and samples[c]]
            if complete:
                fastest[engine] = min(complete, key=lambda c: summarize_wall(samples[c])["geometric_mean"])
                threads[engine] = 1 if fastest[engine] == ONE_THREAD_ARM[engine] else int(
                    fastest[engine].rsplit("_t", 1)[1])
        if "ergodis" in fastest:
            by_round["ergodis_n"] = by_round[fastest["ergodis"]]
        engines = {}
        for name in names:
            if not samples[name]:
                if name not in status:
                    continue
                engines[name] = {"status": status[name]}
                continue
            shared = [r for r in by_round[name] if r in by_round["ergodis"]]
            engines[name] = {
                "wall_ms": summarize_wall(samples[name]),
                "cpu_ms": describe([s["cpu_s"] * 1e3 for s in samples[name]]),
                "cpu_per_wall": describe([s["cpu_s"] * 1e9 / s["wall_ns"]
                                          for s in samples[name]]),
                "peak_rss_kib": describe([s["peak_rss_kib"] for s in samples[name]]),
                "major_faults_max": max(s["major_faults"] for s in samples[name]),
                "cpus": arms[name][1],
                "rounds": len(samples[name]),
                "ratio_over_ergodis": ratio_interval(
                    [by_round[name][r]["wall_ns"] / by_round["ergodis"][r]["wall_ns"]
                     for r in shared]) if name != "ergodis" else None,
            }
            if name == fastest.get("ergodis"):
                engines[name]["ratio_over_ergodis_n"] = None
            elif name != "ergodis":
                shared_n = [r for r in by_round[name] if r in by_round.get("ergodis_n", {})]
                engines[name]["ratio_over_ergodis_n"] = ratio_interval(
                    [by_round[name][r]["wall_ns"] / by_round["ergodis_n"][r]["wall_ns"]
                     for r in shared_n]) if shared_n else None
            if name == "typedb" or name.startswith("ergodis_t"):
                engines[name]["stage_ms"] = {
                    key[:-3]: statistics.median(s["driver"][key] for s in samples[name]) / 1e6
                    for key in samples[name][0]["driver"] if key.endswith("_ns")
                }
            if name == "typedb":
                engines[name]["server_start_ms"] = describe(
                    [s["server_start_ns"] / 1e6 for s in samples[name]])
                engines[name]["server_peak_rss_kib"] = describe(
                    [s["server_peak_rss_kib"] for s in samples[name]])
                engines[name]["client_peak_rss_kib"] = describe(
                    [s["client_peak_rss_kib"] for s in samples[name]])
                engines[name]["server_cpu_ms"] = describe(
                    [s["server_cpu_s"] * 1e3 for s in samples[name]])
            if name in status:
                engines[name]["status"] = status[name]
        for name, why in status.items():
            engines.setdefault(name, {"status": why})
        for engine, best in fastest.items():
            by_threads = {}
            for count, arm_name in [(1, ONE_THREAD_ARM[engine]),
                                    *((n, f"{engine}_t{n}") for n in sweep)]:
                data = engines.get(arm_name, {})
                by_threads[str(count)] = (data["wall_ms"]["geometric_mean"] if "wall_ms" in data
                                          and "status" not in data else data.get("status", "not run"))
            engines[f"{engine}_n"] = {**engines[best], "arm": best, "threads": threads[engine],
                                      "wall_ms_by_threads": by_threads}
        ergodis_driver = [s["driver"] for s in samples["ergodis"]]
        all_samples = [s for name in names for s in samples[name]]
        results[f"{query}:{size}"] = {
            "query": query,
            "size": size,
            "domain": meta["domain"],
            "generator": meta["generator"],
            "instance": {k: v for k, v in meta.items() if k not in ("dir", "facts", "query", "size", "generator", "fact_files_sha256")},
            "facts": meta["facts"],
            "fact_total": fact_total,
            "fact_files_sha256": meta["fact_files_sha256"],
            "program": public_path(args.programs / f"{stem}.dl"),
            "sql": public_path(args.programs / f"{stem}.sql"),
            "typeql": [public_path(args.programs / f"{stem}.tql"),
                       public_path(args.programs / f"{stem}.query.tql")],
            "ergodis_row_bound": int(bound(meta)[0]) if bound(meta) else None,
            "output_relation": output,
            "output_tuples": digest["ergodis"][1],
            "output_canonical_sha256": digest["ergodis"][0],
            "exact_agreement": sorted(digest),
            "rounds": rounds,
            "threads": threads,
            "evaluation_rounds": ergodis_driver[0]["rounds"],
            "engines": engines,
            "ergodis_stage_ms": {
                stage: statistics.median(d[f"{stage}_ns"] for d in ergodis_driver) / 1e6
                for stage in ("read", "prepare", "eval", "write", "total")
            },
            "certificate": {
                "rounds": len(checks),
                "derivations": checks[0]["driver"]["derivations"],
                "source_bytes": checks[0]["driver"]["source_bytes"],
                "source_encoding_ms": describe([c["driver"]["encode_ns"] / 1e6 for c in checks]),
                "certificate_build_ms": describe([c["driver"]["certificate_ns"] / 1e6 for c in checks]),
                "independent_check_ms": describe([c["driver"]["check_ns"] / 1e6 for c in checks]),
                "process_wall_ms": describe([c["wall_ns"] / 1e6 for c in checks]),
                "process_peak_rss_kib": describe([c["peak_rss_kib"] for c in checks]),
                "checker_agrees": all(c["driver"]["checker_agrees"] for c in checks),
            } if checks else {"status": "failed"},
            "loadavg_range": [
                min(float(s["loadavg"].split()[0]) for s in all_samples),
                max(float(s["loadavg"].split()[0]) for s in all_samples),
            ],
        }
        line = " ".join(
            f"{n}={e['wall_ms']['geometric_mean']:.1f}" if "wall_ms" in e else f"{n}={e['status']}"
            for n, e in engines.items())
        print(f"{query}:{size} tuples={digest['ergodis'][1]} {line}", file=sys.stderr)

    raw.close()
    raw_sha, raw_bytes = sha256_file(args.raw_jsonl)
    tracked = [
        "crates/rules/examples/datalog_process.rs",
        "scripts/datalog_scaling_run.py",
        "scripts/datalog_scaling_facts.mjs",
        "scripts/datalog-scaling.sh",
        "scripts/datalog_souffle_run.py",
        "scripts/datalog_typedb_client.py",
        "wasm/www/blast-model.js",
        "wasm/www/access-model.js",
    ] + sorted(public_path(p) for p in args.programs.iterdir() if p.is_file())
    summary = {
        "schema": SCHEMA,
        "measurement_date": measurement_date,
        "what_this_certifies": (
            "Fresh-process wall time, peak resident set size and exact output "
            "agreement on one host for the browser examples' blast-radius, "
            "transitive-dependency and access-audit queries at the listed "
            "sizes, between the Ergodis demand-driven Datalog evaluator, "
            "Soufflé's compiled executable and DuckDB's recursive SQL (each at "
            "one thread and at every listed thread count, with the fastest per "
            "size), TypeDB's "
            "recursive TypeQL functions at the sizes it finished, and a "
            "hand-written C graph search as a lower bound, with each arm's CPU "
            "time. It does not certify "
            "a general ranking of the engines, other rule sets or inputs, or "
            "any other machine."
        ),
        "protocol": {
            "rounds": args.rounds,
            "large_rounds": args.large_rounds,
            "large_facts_threshold": args.large_facts,
            "certificate_rounds": args.check_rounds,
            "single_thread_cpu": args.cpu,
            "multi_thread_cpus": "the first N of cpu_order, one logical CPU per physical core",
            "cpu_order": args.cpu_order,
            "oom_guard": "choom -n 1000",
            "timeout_s": args.timeout,
            "typedb_timeout_s": args.typedb_timeout,
            "typedb_rounds": args.typedb_rounds,
            "page_cache": ("every fact file (and TypeDB's comma-separated copy) is mapped "
                           "and each page touched before each sample"),
            "fresh_process_per_sample": True,
            "rotated_order": ("arm order rotated by the round number; TypeDB enters the "
                              "rotation only when configured, selected and eligible"),
            "timed_region": (
                "spawn to reap: process startup, reading tab-separated fact files, "
                "evaluation, writing the complete output relation as tab-separated "
                "text, exit"
            ),
            "wall_clock": "monotonic, parent process, around spawn and wait4",
            "peak_rss": ("GNU time %M wrapped directly around the engine; for TypeDB "
                         "the server's VmHWM plus the client's %M"),
            "cpu_time": ("user plus system time from wait4 for the engine and its "
                         "children; for TypeDB plus the server's own time during the "
                         "timed region, from /proc"),
            "typedb_timed_region": (
                "after a fresh server on an empty data directory answers its health "
                "check (reported separately as server_start_ms): create the database, "
                "define schema and functions, bulk-load with typedb loader, run the "
                "read query over HTTP with no answer limit, write the rows as "
                "tab-separated text; the comma-separated loader inputs and the id "
                "list are written once per instance, outside the timed region"),
            "closure_row_bound": (f"the Ergodis arms pass {CLOSURE_BOUND} rows above "
                                  f"{CLOSURE_DEFAULT_LIMIT} packages, where the default "
                                  "capacity of 2^24 rows is too small"),
            "thread_sweep": {
                "counts": [1, *sweep],
                "engines": list(MULTI_ENGINES),
                "rule": ("at each input size, an engine's fastest arm is the lowest geometric mean "
                         "wall time among its one-thread arm and every count that completed; "
                         "every count's time is kept"),
                "souffle": ("one thread: souffle -o, run with -j 1; N threads: souffle -j "
                            f"{sweep[-1]} -o, run with -j N; the serial generated source has no "
                            "OpenMP parallel region and the threaded one has at least one"),
            },
            "thread_probe": {"threads": args.probe_threads, "reps": args.probe_reps,
                             "typedb_instances": args.typedb_probe,
                             "rule": "lowest median wall", "engines": ["typedb"]},
            "exactness": (
                "sorted distinct output lines hashed on each arm's first sample, "
                "equal to Ergodis's, no duplicate lines; any later sample whose raw "
                "bytes differ is canonicalised again and must match"
            ),
            "wall_summary": "geometric mean with 95% t interval on log wall times; median, min, max",
            "ratio": ("geometric mean of per-round arm/Ergodis wall ratios, 95% t interval; "
                      "ratio_over_ergodis_n the same against the Ergodis N-thread arm"),
        },
        "host": {**machine_record(), "loadavg_before": host_before, "loadavg_after": loadavg(),
                 "cpu_note": (
                     "logical CPUs 0-3 are full-size cores, 4-11 compact cores; "
                     "12-23 are their SMT siblings and are not used")},
        "thread_probe": probe,
        "implementations": {
            "ergodis": {
                "driver": "crates/rules/examples/datalog_process.rs",
                "threads": 1,
                "parallel_evaluation": False,
                "source_form": "prepared: one integer array per relation, Demand::prepared_builder",
                "build": "cargo build --release -p ergodis-rules --example datalog_process",
                "profile": "release (opt-level 3, thin LTO, one codegen unit, panic abort)",
                "rustc": rustc_of(args.ergodis),
                "revision": git("rev-parse", "--short=12", "HEAD"),
                "dirty": bool(git("status", "--porcelain", "--", ".",
                                  ":(exclude)evidence/*datalog-scaling*",
                                  ":(exclude)wasm/www/datalog-scaling.json")),
                "binary_sha256": sha256_file(args.ergodis)[0],
            },
            "ergodis_n": {
                "driver": "crates/rules/examples/datalog_process.rs run --threads N",
                "build": ("cargo build --release -p ergodis-rules --example datalog_process "
                          "--features parallel"),
                "parallel_evaluation": True,
                "rustc": rustc_of(args.ergodis_parallel),
                "binary_sha256": sha256_file(args.ergodis_parallel)[0],
            },
            **({"typedb": {
                "version": args.typedb_version,
                "edition": "TypeDB Community Edition, typedb-all-linux-x86_64 release archive",
                "archive": args.typedb_archive,
                "archive_sha256": args.typedb_sha256,
                "server_binary_sha256": sha256_file(
                    args.typedb_home / "server" / "typedb_server_bin")[0],
                "loader_binary_sha256": sha256_file(
                    args.typedb_home / "loader" / "typedb_loader_bin")[0],
                "server_config": "release config.yml; diagnostics reporting and monitoring off",
                "loader": {"batch_rows": args.typedb_batch_rows,
                           "parallel_batches": args.typedb_parallel_batches},
                "client": "scripts/datalog_typedb_client.py",
                "query_interface": "HTTP /v1/query, fetch documents, no answer-count limit",
            }} if typedb else {}),
            **({"souffle": {
                "version": args.souffle_version,
                "nixpkgs_rev": args.nixpkgs_rev,
                "store_path": str(args.souffle.parent.parent),
                "compile": souffle_compile_config(args.souffle),
                "compiled": {stem: {variant: {k: v for k, v in c.items() if k != "binary"}
                                    for variant, c in variants.items()}
                             for stem, variants in compiled.items()},
            }} if "souffle" in args.engines else {}),
            **({"duckdb": {
                "version": args.duckdb_version,
                "nixpkgs_rev": args.nixpkgs_rev,
                "store_path": str(args.duckdb.parent.parent),
                "database": "in-memory, command-line shell with -batch -f",
            }} if "duckdb" in args.engines else {}),
            **({"lower_bound": {
                "source": public_path(args.programs / "lower_bound.c"),
                "compiler": cc_version,
                "flags": " ".join(cc_flags),
                "binary_sha256": sha256_file(lower_bound)[0],
                "note": "hand-written graph search for one query; not a Datalog engine",
            }} if "lower_bound" in args.engines else {}),
            "node": subprocess.run([args.node, "--version"], capture_output=True,
                                   text=True).stdout.strip(),
        },
        "artifacts": {
            **{path: sha256_file(ROOT / path)[0] for path in tracked if (ROOT / path).exists()},
            "raw_jsonl": {"path": public_path(args.raw_jsonl), "sha256": raw_sha,
                          "bytes": raw_bytes},
        },
        "replay": "scripts/datalog-scaling.sh",
        "results": results,
    }
    implementations = summary["implementations"]
    summary["runner_revision"] = implementations["ergodis"]["revision"]
    summary["runner_dirty"] = implementations["ergodis"]["dirty"]
    for identifier, path in (("ergodis", args.ergodis), ("ergodis_n", args.ergodis_parallel)):
        implementation = implementations[identifier]
        build = retained_build(path, implementation["binary_sha256"])
        if build:
            implementation["binary_revision"] = build["source_revision"]
            implementation["retained_build"] = build
    if args.reference:
        summary["historical_reference"] = {
            "path": public_path(args.reference), "sha256": sha256_file(args.reference)[0],
            "measurement_month": args.reference_month,
        }
    if set(args.engines) != {"ergodis", "souffle", "duckdb", "lower_bound", "typedb"}:
        summary["protocol"]["engines"] = args.engines
        summary["what_this_certifies"] = (
            "Fresh-process measurements of the selected engines only, with the "
            "original per-arm clocks, inputs and answer checks. Omitted engines "
            "were not run and have no measurements in this summary.")
    with open(args.output, "w", encoding="utf-8") as handle:
        json.dump(summary, handle, indent=2, sort_keys=True)
        handle.write("\n")
    if args.page_output:
        write_page(summary, args.output, args.page_output)
    return 0


def write_page(summary: dict, evidence: Path, path: Path) -> None:
    """A small derived file for the browser pages: per query and size, each
    arm's geometric-mean wall time with its interval and median peak RSS."""
    host = summary["host"]
    queries: dict[str, dict] = {}
    for result in summary["results"].values():
        key, label = PAGE_KEY[result["query"]]
        entry = queries.setdefault(key, {"label": label, "rows": []})
        engines = {}
        for name, data in result["engines"].items():
            if "wall_ms" not in data:
                engines[name] = {"status": data["status"]}
                continue
            wall = data["wall_ms"]
            item = {
                "ms": round(wall["geometric_mean"], 2),
                "ms_lo": round(wall.get("ci95", [wall["min"]])[0], 2),
                "ms_hi": round(wall.get("ci95", [0, wall["max"]])[1], 2),
                "rss_mib": round(data["peak_rss_kib"]["median"] / 1024, 1),
            }
            if "_t" in name and name.split("_t", 1)[1].isdigit():
                continue
            if name.endswith("_n") or name == "typedb":
                item["threads"] = result["threads"][name.split("_")[0]]
            if "wall_ms_by_threads" in data:
                item["ms_by_threads"] = {
                    count: round(value, 2) if isinstance(value, float) else value
                    for count, value in data["wall_ms_by_threads"].items()}
            item["cpu_ms"] = round(data["cpu_ms"]["median"], 2)
            engines[name] = item
        certificate = result["certificate"]
        if "independent_check_ms" in certificate:
            engines["ergodis_check"] = {
                "ms": round(certificate["independent_check_ms"]["median"], 2),
                "certificate_ms": round(certificate["certificate_build_ms"]["median"], 2),
            }
        row = {"nodes": result["domain"], "facts": result["fact_total"],
               "derived": result["output_tuples"], "engines": engines}
        if result["query"] == "access":
            row["users"] = result["instance"].get("users")
        entry["rows"].append(row)
    for entry in queries.values():
        entry["rows"].sort(key=lambda row: row["facts"])
    page = {
        "evidence": public_path(evidence),
        "host": f"{host.get('cpu_model')}, {host.get('physical_cores')} cores",
        "queries": queries,
    }
    path.write_text(json.dumps(page, separators=(",", ":")) + "\n")


def write_combined_page(args: argparse.Namespace) -> int:
    """Refresh the native page arms while retaining the original controls."""
    historical = json.loads(args.historical.read_text())
    fresh = json.loads(args.fresh.read_text())
    page = json.loads(args.base_page.read_text())
    require_same_cohort(
        fresh, historical, rows="results",
        protocol_fields=("rounds", "large_rounds", "large_facts_threshold", "certificate_rounds",
                         "single_thread_cpu", "cpu_order", "timeout_s", "timed_region"),
        row_fields=("fact_files_sha256", "output_canonical_sha256", "fact_total", "output_tuples"),
    )
    for key, current in fresh["results"].items():
        prior = historical["results"][key]
        if {name for name in current["engines"] if name.startswith("ergodis")} != {
                name for name in prior["engines"] if name.startswith("ergodis")}:
            raise ValueError(f"{key}: native arms differ")
        if not current["certificate"].get("checker_agrees"):
            raise ValueError(f"{key}: certificate not checked")
    with tempfile.TemporaryDirectory() as directory:
        fresh_path = Path(directory) / "page.json"
        write_page(fresh, args.fresh, fresh_path)
        new_page = json.loads(fresh_path.read_text())
    if set(page["queries"]) != set(new_page["queries"]):
        raise ValueError("page queries differ")
    identities = {(PAGE_KEY[result["query"]][0], result["fact_total"]): result
                  for result in historical["results"].values()}
    for name, block in page["queries"].items():
        rows = {row["facts"]: row for row in new_page["queries"][name]["rows"]}
        if len(rows) != len(block["rows"]) or {row["facts"] for row in block["rows"]} != set(rows):
            raise ValueError(f"{name}: page sizes differ")
        for row in block["rows"]:
            new = rows[row["facts"]]
            original = identities[name, row["facts"]]
            if (row.get("input_sha256") != original["fact_files_sha256"] or
                    row.get("output_sha256") != original["output_canonical_sha256"]):
                raise ValueError(f"{name}: base page identity differs")
            if row["derived"] != new["derived"]:
                raise ValueError(f"{name}: page answer differs")
            row["engines"] = {k: v for k, v in row["engines"].items() if not k.startswith("ergodis")}
            row["engines"].update({k: v for k, v in new["engines"].items() if k.startswith("ergodis")})
    page["evidence"] = public_path(args.historical)
    page["native_evidence"] = public_path(args.fresh)
    page["native_date"] = fresh["measurement_date"]
    page["control_date"] = fresh["historical_reference"]["measurement_month"]
    args.page_output.write_text(json.dumps(page, separators=(",", ":")) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
