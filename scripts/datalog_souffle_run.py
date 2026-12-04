#!/usr/bin/env python3
"""Paired whole-process comparison of the Ergodis Datalog driver and Soufflé.

Each scenario's facts are emitted once by the Ergodis example and both engines
read the same fact files. Every sample is a fresh process pinned to one CPU
under `choom -n 1000`; rounds alternate which engine starts first. The timed
region is the whole process on both sides: startup, reading the facts,
evaluation, writing the complete output relation, and exit. The Soufflé
program is compiled once per rule file before any timed sample; compilation is
recorded separately and is not part of any ratio.

Wall time is a monotonic clock from just before the child is spawned to the
`wait4` that reaps it; peak resident set size is GNU time's `%M` for the
engine process. Output files are hashed after the clock stops.

Exactness is checked before any ratio is read: on the first sample of each
engine the output is reduced to its sorted set of distinct lines and hashed,
the two digests must be equal, and the line count must equal the distinct
count (no duplicate tuples). Every later sample's raw output must hash to the
same bytes as that engine's first sample.

The Ergodis driver admits each scenario as a prepared source: the fact files
are read into one integer array per relation and handed to the evaluator
without building a wire `Program`.

The certificate arm runs the Ergodis driver's `check` mode in its own fresh
processes, after the paired rounds: it evaluates, encodes the prepared source,
builds the derivation certificate, checks both with the independent checker,
which decodes and re-admits the encoding itself, and reports the stage times.
Soufflé emits no comparable certificate.

With `--thread-counts`, the same scenarios run under the threaded protocol
instead (see `threaded`): Ergodis and Soufflé at each listed thread count, on
the inputs and against the output digests the one-thread cohort recorded, with
Z3's one-thread results taken from its matched cohort. That mode writes its own
evidence file and leaves the one-thread cohort's files alone.

Use `--engines ergodis --reference JSON` to omit Soufflé compilation and
samples while checking the original cohort's input and answer digests. Only
measured engines appear in the summary; historical comparator values are not
presented as measurements of this run. In serial mode, supplying `--reference`
also checks input and answer digests when both engines are selected.

usage: datalog_souffle_run.py --ergodis BIN --souffle BIN --programs DIR
         --work DIR --output JSON --raw-jsonl JSONL [--rounds N]
         [--check-rounds N] [--cpu N] [--timeout S]
         [--scenarios closure-sparse:4096,...]
       datalog_souffle_run.py --thread-counts 1,2,4,8,12 --ergodis BIN
         --ergodis-parallel BIN --souffle BIN --programs DIR --work DIR
         --output JSON --raw-jsonl JSONL --reference JSON --z3-reference JSON
         [--cpu-order 0,...,11] [--rounds N] [--cpu N] [--timeout S]
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import re
import statistics
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "python"))
from provenance import machine_record, public_path, retained_build, run_date  # noqa: E402

# v2 keys each scenario result by `name:domain`, so one scenario can be
# measured at several sizes.
SCHEMA = "ergodis-datalog-souffle-v2"
DEFAULT_SCENARIOS = (
    "closure-sparse:4096,closure-dense:1024,samegen-sparse:4096,"
    "samegen-dense:1024,triangle-dense:1024,triangle-dense:2048,"
    "triangle-sparse:4096,triangle-sparse:16384,triangle-sparse:65536,"
    "triangle-deg32:4096,triangle-powerlaw:16384,tri3-deg32:4096,"
    "affected-dag:4000"
)
PROGRAM_OF = {
    "closure-sparse": ("closure", "path"),
    "closure-dense": ("closure", "path"),
    "samegen-sparse": ("samegen", "sg"),
    "samegen-dense": ("samegen", "sg"),
    "triangle-dense": ("triangle", "tri"),
    "triangle-sparse": ("triangle", "tri"),
    "triangle-deg32": ("triangle", "tri"),
    "triangle-powerlaw": ("triangle", "tri"),
    "tri3-deg32": ("triangle3", "tri3"),
    "affected-dag": ("affected", "affected"),
}
# Two-sided 95% Student t quantiles by degrees of freedom.
T975 = {1: 12.706, 2: 4.303, 3: 3.182, 4: 2.776, 5: 2.571, 6: 2.447, 7: 2.365,
        8: 2.306, 9: 2.262, 10: 2.228, 11: 2.201, 12: 2.179, 14: 2.145,
        19: 2.093, 29: 2.045}


def sha256_file(path: Path) -> tuple[str, int]:
    digest = hashlib.sha256()
    total = 0
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
            total += len(block)
    return digest.hexdigest(), total


def line_count(path: Path) -> int:
    count = 0
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            count += block.count(b"\n")
    return count


def canonical(path: Path) -> tuple[str, int]:
    """SHA-256 and size of the sorted distinct lines, byte order."""
    sort = subprocess.Popen(
        ["sort", "-u", "-S", "1G", str(path)],
        stdout=subprocess.PIPE,
        env={**os.environ, "LC_ALL": "C"},
    )
    digest = hashlib.sha256()
    count = 0
    assert sort.stdout is not None
    for block in iter(lambda: sort.stdout.read(1 << 20), b""):
        digest.update(block)
        count += block.count(b"\n")
    if sort.wait() != 0:
        raise SystemExit(f"sort failed on {path}")
    return digest.hexdigest(), count


def loadavg() -> str:
    try:
        return Path("/proc/loadavg").read_text().strip()
    except OSError:
        return ""


GNU_TIME = "time"


def pinned(command: list[str], cpu: int) -> list[str]:
    return ["choom", "-n", "1000", "--", "taskset", "-c", str(cpu)] + command


def timed(command: list[str], stdout_path: Path, timeout: float) -> dict:
    """Run one fresh process; wall from spawn to reap.

    Peak RSS comes from GNU time wrapped directly around the engine. A child
    forked from this interpreter inherits the interpreter's resident pages
    into its own high-water mark, so the `wait4` figure has a floor of the
    interpreter's size; GNU time's child is forked from a small process.
    """
    rss_path = stdout_path.with_suffix(".rss")
    prefix = command[: command.index("taskset") + 3] if "taskset" in command else []
    target = command[len(prefix):]
    wrapped = prefix + [GNU_TIME, "-f", "%M", "-o", str(rss_path)] + target
    with open(stdout_path, "wb") as out:
        started = time.perf_counter_ns()
        child = subprocess.Popen(wrapped, stdout=out, stderr=subprocess.PIPE)
        killer = threading.Timer(timeout, child.kill)
        killer.start()
        _, status, usage = os.wait4(child.pid, 0)
        wall_ns = time.perf_counter_ns() - started
        killer.cancel()
    child.returncode = os.waitstatus_to_exitcode(status)
    assert child.stderr is not None
    stderr = child.stderr.read().decode(errors="replace")
    try:
        peak_rss_kib = int(rss_path.read_text().split()[-1])
    except (OSError, ValueError, IndexError):
        peak_rss_kib = -1
    return {
        "exit": child.returncode,
        "wall_ns": wall_ns,
        "peak_rss_kib": peak_rss_kib,
        "wrapper_tree_maxrss_kib": usage.ru_maxrss,
        "user_s": usage.ru_utime,
        "system_s": usage.ru_stime,
        "minor_faults": usage.ru_minflt,
        "major_faults": usage.ru_majflt,
        "stderr": stderr.strip()[-400:],
        "timed_out": wall_ns >= timeout * 1e9,
    }


def ratio_interval(ratios: list[float]) -> dict:
    logs = [math.log(r) for r in ratios]
    mean = statistics.fmean(logs)
    out = {"geometric_mean": math.exp(mean), "n": len(logs)}
    if len(logs) >= 2:
        df = len(logs) - 1
        t = T975.get(df) or T975[max(k for k in T975 if k <= df)]
        half = t * statistics.stdev(logs) / math.sqrt(len(logs))
        out["ci95"] = [math.exp(mean - half), math.exp(mean + half)]
    return out


def describe(values: list[float]) -> dict:
    ordered = sorted(values)
    return {
        "median": statistics.median(ordered),
        "min": ordered[0],
        "max": ordered[-1],
        "n": len(ordered),
    }


def souffle_compile_config(souffle: Path) -> dict:
    """The compiler and flags `souffle -o` uses, from its compile script."""
    script = souffle.parent / "souffle-compile.py"
    try:
        text = script.read_text()
    except OSError:
        return {}
    match = re.search(r'JSON_DATA_TEXT = """(.*?)"""', text, re.S)
    if not match:
        return {}
    data = json.loads(match.group(1))
    return {
        "compiler": data.get("compiler"),
        "compiler_id": data.get("compiler_id"),
        "compiler_version": data.get("compiler_version"),
        "std_flag": data.get("std_flag"),
        "cxx_flags": data.get("cxx_flags", "").strip(),
        "release_cxx_flags": data.get("release_cxx_flags", "").strip(),
        "definitions": data.get("definitions"),
    }


def rustc_of(binary: Path) -> str | None:
    data = binary.read_bytes()
    match = re.search(rb"rustc version [0-9][^\x00]*", data)
    return match.group(0).decode() if match else None


def git(*args: str) -> str:
    return subprocess.run(
        ["git", "-C", str(ROOT), *args], check=True, capture_output=True, text=True
    ).stdout.strip()


THREADS_SCHEMA = "ergodis-datalog-threads-v1"


def write_summary(summary: dict, args: argparse.Namespace) -> None:
    """Write only measured engines, binding filtered results to their reference."""
    if not args.measure_souffle:
        summary["what_this_certifies"] = (
            "Fresh-process Ergodis measurements only, with input and answer digests "
            "checked against the reference cohort; no comparator was run.")
        summary["protocol"]["engines"] = ["ergodis"]
        summary["protocol"]["exactness"] = (
            "canonical output digest and distinct tuple count match the reference "
            "cohort; subsequent samples retain the original answer checks")
        summary["reference_cohort"] = {
            "path": public_path(args.reference), "sha256": sha256_file(args.reference)[0],
            **({"measurement_month": args.reference_month} if args.reference_month else {})}
    summary["measurement_date"] = args.measurement_date
    summary["runner_revision"] = summary["implementations"]["ergodis"]["revision"]
    summary["runner_dirty"] = summary["implementations"]["ergodis"]["dirty"]
    for name, path in (("ergodis", args.ergodis), ("ergodis_parallel", args.ergodis_parallel)):
        if path is not None and name in summary["implementations"]:
            record = retained_build(path, summary["implementations"][name]["binary_sha256"])
            if record is not None:
                summary["implementations"][name]["retained_build"] = record
                summary["implementations"][name]["binary_revision"] = record["source_revision"]
    with open(args.output, "w", encoding="utf-8") as handle:
        json.dump(summary, handle, indent=2, sort_keys=True)
        handle.write("\n")


def threaded(args: argparse.Namespace) -> int:
    """Run the scenarios with Ergodis and Soufflé at several thread counts.

    The inputs and expected answers are the one-thread cohort's (`--reference`):
    each scenario's facts are emitted again and must hash to the recorded fact
    files, and every arm's sorted distinct output must hash to the recorded
    digest with no duplicate line. A later sample whose raw bytes differ from
    that arm's first (a multi-threaded writer may order rows differently) is
    canonicalised again and must give the same digest.

    Arms, per scenario: Ergodis at one thread is the default build pinned to
    `--cpu`; at N > 1 it is the `parallel` build with `run --threads N` on the
    first N CPUs of `--cpu-order`. Soufflé's compiled executable runs at `-j 1`
    on `--cpu` and at `-j N` on the first N CPUs. Each sample is a fresh
    process under `choom -n 1000`, `taskset` and GNU time, after every fact
    file has been mapped and its pages touched; arm order rotates by round.
    These are the per-sample rules of the matched Z3 cohort (`--z3-reference`),
    whose one-thread Z3 results on the same inputs are carried into the
    evidence with their source file and hash rather than rerun; the run stops
    if that cohort's inputs, digests, CPU, timeout or page-cache rule differ.
    """
    import datalog_scaling_run as scaling
    from datalog_z3_run import cpu_controls

    # The scaling module imports this file under its module name, so its
    # GNU time setting is separate from this process's `__main__` copy.
    scaling.base.GNU_TIME = args.gnu_time
    counts = [int(c) for c in args.thread_counts.split(",")]
    order = [int(c) for c in args.cpu_order.split(",")]
    if counts[0] != 1 or counts != sorted(set(counts)) or counts[-1] > len(order):
        raise SystemExit("--thread-counts must start at 1, increase, and fit --cpu-order")
    reference = json.loads(args.reference.read_text())
    z3_cohort = (json.loads(args.z3_reference.read_text())
                 if args.measure_souffle else None)
    if reference["host"]["host_id"] != machine_record()["host_id"]:
        raise SystemExit("the reference cohort was measured on another host")
    if z3_cohort:
        if z3_cohort["host"]["host_id"] != reference["host"]["host_id"]:
            raise SystemExit("the Z3 cohort was measured on another host")
        z3_protocol = z3_cohort["protocol"]
        if (z3_protocol["cpu"] != args.cpu or z3_protocol["timeout_s"] != args.timeout
                or "touch every input file" not in z3_protocol["page_cache"]
                or "spawn to reap" not in z3_protocol["timed_region"]
                or z3_cohort["z3"]["threads"] != 1):
            raise SystemExit("the Z3 cohort's per-sample protocol differs from this run's")
    args.work.mkdir(parents=True, exist_ok=True)
    raw = open(args.raw_jsonl, "w", encoding="utf-8", buffering=1)

    def record(entry: dict) -> None:
        raw.write(json.dumps(entry, sort_keys=True, separators=(",", ":")) + "\n")

    host_before = loadavg()
    controls_before = cpu_controls(args.cpu)
    bin_dir = args.work / "souffle-bin"
    bin_dir.mkdir(exist_ok=True)
    compiled: dict[str, dict] = {}
    results: dict[str, dict] = {}
    single = str(args.cpu)

    for item in args.scenarios.split(","):
        name, domain_text = item.strip().split(":")
        domain = int(domain_text)
        key = f"{name}:{domain}"
        program, output = PROGRAM_OF[name]
        prior = reference["scenarios"][key]
        z3_row = z3_cohort["results"][key] if z3_cohort else None
        if args.measure_souffle and program not in compiled:
            compiled[program] = {}
            for variant, jobs in (("serial", []), ("parallel", ["-j", str(counts[-1])])):
                binary = bin_dir / f"{program}-{variant}"
                observation = timed([str(args.souffle), *jobs, "-o", str(binary),
                                     str(args.programs / f"{program}.dl")],
                                    args.work / f"compile-{program}-{variant}.out", args.timeout)
                if observation["exit"] != 0:
                    raise SystemExit(f"souffle -o failed for {program}: {observation['stderr']}")
                record({"kind": "souffle-compile", "program": program, "variant": variant,
                        **observation})
                generated = binary.with_name(binary.name + ".cpp").read_text()
                loops = generated.count("PARALLEL_START")
                if (loops > 0) != (variant == "parallel"):
                    raise SystemExit(f"{program} {variant}: {loops} parallel regions generated")
                compiled[program][variant] = {
                    "binary": binary, "wall_ms": observation["wall_ns"] / 1e6,
                    "binary_sha256": sha256_file(binary)[0],
                    "compile_flags": [*jobs, "-o"], "parallel_regions": loops,
                }
            prior_binary = (reference["implementations"]["souffle"]["compile_observations"]
                            .get(program, {}).get("binary_sha256"))
            compiled[program]["serial"]["same_bytes_as_one_thread_cohort"] = (
                compiled[program]["serial"]["binary_sha256"] == prior_binary)

        case = args.work / f"{name}-{domain}"
        facts = case / "facts"
        subprocess.run([str(args.ergodis), "emit", name, str(domain), str(facts)],
                       check=True, capture_output=True, text=True)
        fact_files = {p.name: sha256_file(p)[0] for p in sorted(facts.glob("*.facts"))}
        if fact_files != prior["fact_files_sha256"]:
            raise SystemExit(f"{key}: emitted facts differ from the one-thread cohort")
        if z3_row and fact_files != z3_row["input_sha256"]:
            raise SystemExit(f"{key}: the Z3 cohort read different facts")
        expected = (prior["output_canonical_sha256"], prior["output_tuples"])
        if z3_row and (z3_row["output_canonical_sha256"], z3_row["output_tuples"]) != expected:
            raise SystemExit(f"{key}: the Z3 cohort's answer digest differs")

        arms: dict[str, dict] = {}
        for engine in ("ergodis", "souffle"):
            for count in counts:
                arm = f"{engine}-{count}"
                out = case / f"out-{arm}"
                out.mkdir(parents=True, exist_ok=True)
                cpus = single if count == 1 else scaling.cpu_set(count, order)
                if engine == "ergodis":
                    command = ([str(args.ergodis), "run"] if count == 1 else
                               [str(args.ergodis_parallel), "run", "--threads", str(count)])
                    command += [name, str(domain), str(facts), str(out)]
                elif engine in args.engines:
                    variant = "serial" if count == 1 else "parallel"
                    command = [str(compiled[program][variant]["binary"]), "-j", str(count),
                               "-F", str(facts), "-D", str(out)]
                else:
                    command = []
                arms[arm] = {"engine": engine, "threads": count, "command": command,
                             "cpus": cpus, "out": out}

        names = list(arms)
        samples: dict[str, list[dict]] = {arm: [] for arm in names}
        status: dict[str, str] = {}
        first_raw: dict[str, str] = {}
        for round_index in range(args.rounds):
            live = [arm for arm in names if arm not in status]
            shift = round_index % len(live)
            for arm in live[shift:] + live[:shift]:
                spec = arms[arm]
                if spec["engine"] not in args.engines:
                    continue
                scaling.warm(facts)
                load = loadavg()
                result = scaling.timed(spec["command"], case / f"{arm}.stdout",
                                       args.timeout, spec["cpus"])
                entry = {"kind": "sample", "scenario": name, "domain": domain, "arm": arm,
                         "engine": spec["engine"], "threads": spec["threads"],
                         "round": round_index, "position": (live[shift:] + live[:shift]).index(arm),
                         "cpus": spec["cpus"], "loadavg": load, **result}
                failure = scaling.failure_status(result)
                if failure:
                    entry["status"] = failure
                    record(entry)
                    if failure == "error":
                        raise SystemExit(f"{key} {arm} failed: {result['stderr']}")
                    status[arm] = failure
                    print(f"{key} {arm}: {failure}", file=sys.stderr)
                    continue
                csv = spec["out"] / f"{output}.csv"
                raw_sha, raw_bytes = sha256_file(csv)
                if raw_sha != first_raw.get(arm):
                    digest = canonical(csv)
                    if digest != expected or digest[1] != line_count(csv):
                        raise SystemExit(f"{key} {arm}: output {digest} differs from {expected} "
                                         "or has duplicate tuples")
                    first_raw.setdefault(arm, raw_sha)
                entry.update(output_sha256=raw_sha, output_bytes=raw_bytes)
                if spec["engine"] == "ergodis":
                    entry["driver"] = json.loads(
                        (case / f"{arm}.stdout").read_text().strip().splitlines()[-1])
                record(entry)
                samples[arm].append(entry)

        by_round = {arm: {s["round"]: s for s in samples[arm]} for arm in names}

        def paired(numerator: str, denominator: str) -> dict | None:
            shared = [r for r in by_round[numerator] if r in by_round[denominator]]
            if not shared:
                return None
            return ratio_interval([by_round[numerator][r]["wall_ns"]
                                   / by_round[denominator][r]["wall_ns"] for r in shared])

        engines: dict[str, dict] = {}
        for engine in (e for e in ("ergodis", "souffle") if e in args.engines):
            per_count: dict[str, dict] = {}
            for count in counts:
                arm = f"{engine}-{count}"
                if not samples[arm]:
                    per_count[str(count)] = {"status": status[arm], "cpus": arms[arm]["cpus"]}
                    continue
                summary = {
                    "wall_ms": scaling.summarize_wall(samples[arm]),
                    "cpu_ms": describe([s["cpu_s"] * 1e3 for s in samples[arm]]),
                    "cpu_per_wall": describe([s["cpu_s"] * 1e9 / s["wall_ns"]
                                              for s in samples[arm]]),
                    "peak_rss_kib": describe([s["peak_rss_kib"] for s in samples[arm]]),
                    "major_faults_max": max(s["major_faults"] for s in samples[arm]),
                    "cpus": arms[arm]["cpus"],
                    "samples": len(samples[arm]),
                    "ratio_over_own_one_thread": (paired(arm, f"{engine}-1")
                                                  if count != 1 else None),
                }
                if arm in status:
                    summary["status"] = status[arm]
                if engine == "ergodis":
                    summary["stage_ms"] = {
                        stage: statistics.median(s["driver"][f"{stage}_ns"]
                                                 for s in samples[arm]) / 1e6
                        for stage in ("read", "prepare", "eval", "write", "total")
                    }
                per_count[str(count)] = summary
            complete = {c: s for c, s in per_count.items()
                        if "wall_ms" in s and "status" not in s}
            best = min(complete, key=lambda c: complete[c]["wall_ms"]["geometric_mean"])
            low, high = complete[best]["wall_ms"]["ci95"]
            engines[engine] = {
                "threads": per_count,
                "fastest": {
                    "threads": int(best),
                    "wall_ms": complete[best]["wall_ms"]["geometric_mean"],
                    "ci95": [low, high],
                    "rule": "lowest geometric mean wall time over complete thread counts",
                    "counts_with_overlapping_interval": sorted(
                        int(c) for c, s in complete.items()
                        if s["wall_ms"]["ci95"][0] <= high and low <= s["wall_ms"]["ci95"][1]),
                },
            }
        fastest = {e: f"{e}-{engines[e]['fastest']['threads']}" for e in engines}
        if z3_row:
            z3 = dict(z3_row["engines"]["z3"])
            z3.pop("ratio_over_ergodis", None)
            engines["z3"] = {
                "threads": {"1": z3},
                "fastest": ({"threads": 1, "wall_ms": z3["wall_ms"]["geometric_mean"],
                             "ci95": z3["wall_ms"]["ci95"]} if "wall_ms" in z3 else None),
                "source": "matched Z3 cohort (see z3_cohort); one thread, not rerun",
            }
        all_samples = [s for arm in names for s in samples[arm]]
        results[key] = {
            "scenario": name,
            "domain": domain,
            "program": public_path(args.programs / f"{program}.dl"),
            "output_relation": output,
            "fact_files_sha256": fact_files,
            "output_tuples": expected[1],
            "output_canonical_sha256": expected[0],
            "exact_agreement": sorted(first_raw),
            "rounds": args.rounds,
            "engines": engines,
            **({"ratios": {
                "souffle_fastest_over_ergodis_fastest": (
                    paired(fastest["souffle"], fastest["ergodis"])
                    if "souffle" in fastest else None),
                "souffle_1_over_ergodis_1": paired("souffle-1", "ergodis-1"),
            }} if args.measure_souffle else {}),
            "loadavg_range": [min(float(s["loadavg"].split()[0]) for s in all_samples),
                              max(float(s["loadavg"].split()[0]) for s in all_samples)],
        }
        line = " ".join(
            f"{e}@{v['fastest']['threads']}={v['fastest']['wall_ms']:.1f}"
            for e, v in engines.items() if v["fastest"])
        print(f"{key} tuples={expected[1]} {line}", file=sys.stderr)

    raw.close()
    raw_sha, raw_bytes = sha256_file(args.raw_jsonl)
    stem = args.output.name.removesuffix(".json")
    tracked = [
        "crates/rules/examples/datalog_process.rs",
        "scripts/datalog_souffle_run.py",
        "scripts/datalog_scaling_run.py",
        "scripts/datalog-souffle.sh",
    ] + [f"benches/datalog-souffle/{p}.dl" for p in sorted({v[0] for v in PROGRAM_OF.values()})]
    summary = {
        "schema": THREADS_SCHEMA,
        "what_this_certifies": (
            "Fresh-process wall time, CPU time, peak resident set size and exact "
            "output agreement on one host for the declared generated Datalog "
            "scenarios, between the Ergodis demand-driven evaluator and Soufflé's "
            "compiled executable at each listed thread count, with each engine's "
            "fastest count, beside Z3's Datalog engine at one thread from its "
            "matched cohort on the same inputs. It does not certify a ranking of "
            "the engines, rule sets or inputs outside these scenarios, thread "
            "counts not listed, or any other machine."
        ),
        "protocol": {
            "rounds": args.rounds,
            "thread_counts": counts,
            "single_thread_cpu": args.cpu,
            "multi_thread_cpus": "the first N of cpu_order, one logical CPU per physical core",
            "cpu_order": args.cpu_order,
            "oom_guard": "choom -n 1000",
            "timeout_s": args.timeout,
            "page_cache": "touch every input file before every sample",
            "fresh_process_per_sample": True,
            "rotated_order": "arm order rotated by the round number",
            "timed_region": (
                "spawn to reap: process startup, reading tab-separated fact files, "
                "evaluation, writing the complete output relation as tab-separated "
                "text, exit"
            ),
            "wall_clock": "monotonic, parent process, around spawn and wait4",
            "peak_rss": "GNU time %M wrapped directly around the engine, inside the affinity wrapper",
            "cpu_time": "user plus system time from wait4 for the engine and its children",
            "ergodis_threads": ("one thread: default build; N threads: build with the "
                                "parallel feature, run --threads N"),
            **({"souffle_threads": (
                "one thread: souffle -o, run with -j 1; N threads: souffle -j MAX -o, run "
                "with -j N. Soufflé generates OpenMP parallel regions only when the "
                "compiler itself is given -j above one; an executable compiled without "
                "it runs on one thread at any runtime -j"),
            "souffle_mode": "each executable compiled once before timing; compilation excluded"} if args.measure_souffle else {}),
            "exactness": (
                "every arm's sorted distinct output lines hash to the one-thread "
                "cohort's recorded digest with no duplicate lines; any later sample "
                "whose raw bytes differ is canonicalised again and must match"
            ),
            "inputs": "facts emitted again and required to hash to the one-thread cohort's fact files",
            "wall_summary": "geometric mean with 95% t interval on log wall times; median, min, max",
            **({"ratio": "geometric mean of per-round wall ratios, 95% t interval on log ratios"} if args.measure_souffle else {}),
            "fastest": "lowest geometric mean wall time among an engine's complete thread counts",
            **({"z3": ("one thread, carried from the matched Z3 cohort, whose per-sample rules "
                   "(CPU, affinity, choom, GNU time, page-cache touch, timeout, spawn-to-reap "
                   "clock) are the ones above; it is a separate cohort, so no paired ratio "
                   "against it is inferred")} if args.measure_souffle else {}),
        },
        "host": {
            **machine_record(),
            "loadavg_before": host_before,
            "loadavg_after": loadavg(),
            "cpu_controls_before": controls_before,
            "cpu_controls_after": cpu_controls(args.cpu),
            "cpu_note": ("logical CPUs 0-3 are full-size cores, 4-11 compact cores; "
                         "12-23 are their SMT siblings and are not used"),
        },
        "reference_cohort": {"path": public_path(args.reference),
                             "sha256": sha256_file(args.reference)[0]},
        **({"z3_cohort": {
            "path": public_path(args.z3_reference),
            "sha256": sha256_file(args.z3_reference)[0],
            "z3": z3_cohort["z3"],
            "protocol": z3_protocol,
            "memory_failure_confirmation": z3_cohort.get("memory_failure_confirmation"),
        }} if z3_cohort else {}),
        "implementations": {
            "ergodis": {
                "driver": "crates/rules/examples/datalog_process.rs",
                "build": "cargo build --release -p ergodis-rules --example datalog_process",
                "profile": "release (opt-level 3, thin LTO, one codegen unit, panic abort)",
                "rustc": rustc_of(args.ergodis),
                "revision": git("rev-parse", "--short=12", "HEAD"),
                "dirty": bool(git("status", "--porcelain", "--", ".",
                                  f":(exclude)evidence/{stem}*")),
                "binary_sha256": sha256_file(args.ergodis)[0],
            },
            "ergodis_parallel": {
                "driver": "crates/rules/examples/datalog_process.rs run --threads N",
                "build": ("cargo build --release -p ergodis-rules --example datalog_process "
                          "--features parallel"),
                "rustc": rustc_of(args.ergodis_parallel),
                "binary_sha256": sha256_file(args.ergodis_parallel)[0],
            },
            **({"souffle": {
                "version": args.souffle_version,
                "nixpkgs_rev": args.nixpkgs_rev,
                "store_path": str(args.souffle.parent.parent),
                "word_size_bits": 32,
                "gnu_time_store_path": (str(Path(args.gnu_time).parent.parent)
                                        if "/" in args.gnu_time else "time on PATH"),
                "compile": souffle_compile_config(args.souffle),
                "compile_observations": {
                    program: {variant: {k: v for k, v in entry.items() if k != "binary"}
                              for variant, entry in variants.items()}
                    for program, variants in compiled.items()
                },
            }} if args.measure_souffle else {}),
        },
        "artifacts": {
            **{path: sha256_file(ROOT / path)[0] for path in tracked if (ROOT / path).exists()},
            "raw_jsonl": {"path": public_path(args.raw_jsonl), "sha256": raw_sha,
                          "bytes": raw_bytes},
        },
        "scenarios": results,
    }
    write_summary(summary, args)
    return 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--ergodis", required=True, type=Path)
    parser.add_argument("--engines", nargs="+", choices=("ergodis", "souffle"),
                        default=["ergodis", "souffle"],
                        help="engines to measure; Ergodis is required for answer checks")
    parser.add_argument("--souffle", type=Path)
    parser.add_argument("--souffle-version", default="")
    parser.add_argument("--gnu-time", default="time")
    parser.add_argument("--nixpkgs-rev", default="")
    parser.add_argument("--programs", required=True, type=Path)
    parser.add_argument("--work", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--raw-jsonl", required=True, type=Path)
    parser.add_argument("--rounds", type=int, default=7)
    parser.add_argument("--check-rounds", type=int, default=3)
    parser.add_argument("--cpu", type=int, default=3)
    parser.add_argument("--timeout", type=float, default=600.0)
    parser.add_argument("--scenarios", default=DEFAULT_SCENARIOS)
    parser.add_argument("--thread-counts",
                        help="run the threaded protocol at these counts, e.g. 1,2,4,8,12")
    parser.add_argument("--ergodis-parallel", type=Path,
                        help="the driver built with the `parallel` feature")
    parser.add_argument("--cpu-order", default="0,1,2,3,4,5,6,7,8,9,10,11",
                        help="logical CPUs, one per physical core, fastest first")
    parser.add_argument("--reference", type=Path,
                        help="the one-thread cohort whose inputs and digests are required")
    parser.add_argument("--reference-month", help="measurement month of the reference cohort (YYYY-MM)")
    parser.add_argument("--z3-reference", type=Path,
                        help="the matched Z3 cohort on the same inputs")
    args = parser.parse_args()
    args.measure_souffle = "souffle" in args.engines
    args.measurement_date = run_date()
    if "ergodis" not in args.engines:
        parser.error("--engines must include ergodis for answer checks")
    if args.measure_souffle and args.souffle is None:
        parser.error("--souffle is required when measuring souffle")
    if not args.measure_souffle and args.reference is None:
        parser.error("--engines ergodis requires --reference for input and answer checks")
    global GNU_TIME
    GNU_TIME = args.gnu_time
    if args.thread_counts:
        missing = [flag for flag, value in (("--ergodis-parallel", args.ergodis_parallel),
                                            ("--reference", args.reference),
                                            ("--z3-reference", args.z3_reference
                                             if args.measure_souffle else True))
                   if value is None]
        if missing:
            parser.error("--thread-counts needs " + ", ".join(missing))
        return threaded(args)

    args.work.mkdir(parents=True, exist_ok=True)
    scenarios = []
    for item in args.scenarios.split(","):
        name, domain = item.strip().split(":")
        scenarios.append((name, int(domain)))

    raw = open(args.raw_jsonl, "w", encoding="utf-8", buffering=1)

    def record(entry: dict) -> None:
        raw.write(json.dumps(entry, sort_keys=True, separators=(",", ":")) + "\n")

    reference = json.loads(args.reference.read_text()) if args.reference else None
    host_before = loadavg()
    compiled: dict[str, dict] = {}
    bin_dir = args.work / "souffle-bin"
    bin_dir.mkdir(exist_ok=True)
    results = {}

    for name, domain in scenarios:
        program, output = PROGRAM_OF[name]
        if args.measure_souffle and program not in compiled:
            source = args.programs / f"{program}.dl"
            binary = bin_dir / program
            observation = timed(
                [str(args.souffle), "-o", str(binary), str(source)],
                args.work / f"compile-{program}.out",
                args.timeout,
            )
            if observation["exit"] != 0:
                raise SystemExit(f"souffle -o failed for {program}: {observation['stderr']}")
            observation.update(kind="souffle-compile", program=program)
            record(observation)
            compiled[program] = {
                "binary": binary,
                "wall_ns": observation["wall_ns"],
                "peak_rss_kib": observation["peak_rss_kib"],
                "binary_sha256": sha256_file(binary)[0],
            }

        case = args.work / f"{name}-{domain}"
        facts = case / "facts"
        emitted = subprocess.run(
            [str(args.ergodis), "emit", name, str(domain), str(facts)],
            check=True, capture_output=True, text=True,
        )
        fact_counts = json.loads(emitted.stdout.strip().splitlines()[-1])["facts"]
        fact_files = {
            path.name: sha256_file(path)[0] for path in sorted(facts.glob("*.facts"))
        }
        prior = reference["scenarios"][f"{name}:{domain}"] if reference else None
        if prior and fact_files != prior["fact_files_sha256"]:
            raise SystemExit(f"{name}:{domain}: emitted facts differ from the reference cohort")
        out_dir = {"ergodis": case / "out-ergodis", "souffle": case / "out-souffle"}
        for directory in out_dir.values():
            directory.mkdir(parents=True, exist_ok=True)
        commands = {
            "ergodis": pinned(
                [str(args.ergodis), "run", name, str(domain), str(facts),
                 str(out_dir["ergodis"])],
                args.cpu,
            ),
            **({"souffle": pinned(
                [str(compiled[program]["binary"]), "-j", "1", "-F", str(facts),
                 "-D", str(out_dir["souffle"])],
                args.cpu,
            )} if args.measure_souffle else {}),
        }

        samples: dict[str, list[dict]] = {"ergodis": [], "souffle": []}
        first_raw: dict[str, str] = {}
        canonical_digest: dict[str, tuple[str, int]] = {}
        for round_index in range(args.rounds):
            order = ["ergodis", "souffle"] if round_index % 2 == 0 else ["souffle", "ergodis"]
            for side in order:
                if side not in args.engines:
                    continue
                load = loadavg()
                result = timed(commands[side], case / f"{side}.stdout", args.timeout)
                if result["exit"] != 0:
                    raise SystemExit(f"{name} {side} failed: {result['stderr']}")
                csv = out_dir[side] / f"{output}.csv"
                raw_sha, raw_bytes = sha256_file(csv)
                lines = line_count(csv)
                if side not in first_raw:
                    first_raw[side] = raw_sha
                    canonical_digest[side] = canonical(csv)
                    if prior and canonical_digest[side] != (
                            prior["output_canonical_sha256"], prior["output_tuples"]):
                        raise SystemExit(f"{name} {side}: output differs from the reference cohort")
                    if canonical_digest[side][1] != lines:
                        raise SystemExit(f"{name} {side}: duplicate output tuples")
                elif raw_sha != first_raw[side]:
                    raise SystemExit(f"{name} {side}: output changed between samples")
                entry = {
                    "kind": "sample", "scenario": name, "domain": domain,
                    "side": side, "round": round_index,
                    "position": order.index(side), "loadavg": load,
                    "output_lines": lines, "output_bytes": raw_bytes,
                    "output_sha256": raw_sha, **result,
                }
                if side == "ergodis":
                    entry["driver"] = json.loads(
                        (case / "ergodis.stdout").read_text().strip().splitlines()[-1]
                    )
                record(entry)
                samples[side].append(entry)
            if (round_index == 0 and args.measure_souffle
                    and canonical_digest["ergodis"] != canonical_digest["souffle"]):
                raise SystemExit(
                    f"{name}: outputs differ: {canonical_digest['ergodis']} "
                    f"!= {canonical_digest['souffle']}"
                )

        checks = []
        for check_round in range(args.check_rounds):
            load = loadavg()
            result = timed(
                pinned(
                    [str(args.ergodis), "check", name, str(domain), str(facts),
                     str(case / "out-check")],
                    args.cpu,
                ),
                case / "check.stdout",
                args.timeout,
            )
            if result["exit"] != 0:
                raise SystemExit(f"{name} check failed: {result['stderr']}")
            driver = json.loads((case / "check.stdout").read_text().strip().splitlines()[-1])
            if not driver.get("checker_agrees"):
                raise SystemExit(f"{name}: checker disagreed")
            entry = {
                "kind": "certificate", "scenario": name, "domain": domain,
                "round": check_round, "loadavg": load, "driver": driver, **result,
            }
            record(entry)
            checks.append(entry)

        by_round = {
            side: {s["round"]: s for s in samples[side]} for side in samples
        }
        ratios = [
            by_round["ergodis"][r]["wall_ns"] / by_round["souffle"][r]["wall_ns"]
            for r in range(args.rounds)
        ] if args.measure_souffle else []
        ergodis_driver = [s["driver"] for s in samples["ergodis"]]
        key = f"{name}:{domain}"
        results[key] = {
            "scenario": name,
            "domain": domain,
            "program": f"{public_path(args.programs / (program + '.dl'))}",
            "output_relation": output,
            "facts": fact_counts,
            "fact_files_sha256": fact_files,
            "output_tuples": canonical_digest["ergodis"][1],
            "output_canonical_sha256": canonical_digest["ergodis"][0],
            "exact_agreement": True,
            "rounds": args.rounds,
            "evaluation_rounds": ergodis_driver[0]["rounds"],
            "ergodis_wall_ms": describe([s["wall_ns"] / 1e6 for s in samples["ergodis"]]),
            **({"souffle_wall_ms": describe([s["wall_ns"] / 1e6 for s in samples["souffle"]])}
               if args.measure_souffle else {}),
            "ergodis_peak_rss_kib": describe([s["peak_rss_kib"] for s in samples["ergodis"]]),
            **({"souffle_peak_rss_kib": describe([s["peak_rss_kib"] for s in samples["souffle"]])}
               if args.measure_souffle else {}),
            "ergodis_in_process_vmhwm_kib": describe(
                [d["peak_rss_kib"] for d in ergodis_driver]),
            **({"wall_ratio_ergodis_over_souffle": ratio_interval(ratios)} if ratios else {}),
            **({"rss_ratio_ergodis_over_souffle": statistics.median(
                by_round["ergodis"][r]["peak_rss_kib"] / by_round["souffle"][r]["peak_rss_kib"]
                for r in range(args.rounds)
            )} if args.measure_souffle else {}),
            "ergodis_stage_ms": {
                stage: statistics.median(d[f"{stage}_ns"] for d in ergodis_driver) / 1e6
                for stage in ("read", "prepare", "eval", "write", "total")
            },
            "certificate": {
                "rounds": len(checks),
                "derivations": checks[0]["driver"]["derivations"] if checks else None,
                "source_bytes": checks[0]["driver"]["source_bytes"] if checks else None,
                "source_encoding_ms": describe(
                    [c["driver"]["encode_ns"] / 1e6 for c in checks]),
                "certificate_build_ms": describe(
                    [c["driver"]["certificate_ns"] / 1e6 for c in checks]),
                "independent_check_ms": describe(
                    [c["driver"]["check_ns"] / 1e6 for c in checks]),
                "process_wall_ms": describe([c["wall_ns"] / 1e6 for c in checks]),
                "process_peak_rss_kib": describe([c["peak_rss_kib"] for c in checks]),
                "checker_agrees": all(c["driver"]["checker_agrees"] for c in checks),
            } if checks else None,
            "major_faults_max": {
                side: max(s["major_faults"] for s in samples[side]) for side in samples if samples[side]
            },
            "loadavg_range": [
                min(float(s["loadavg"].split()[0]) for s in samples["ergodis"] + samples["souffle"]),
                max(float(s["loadavg"].split()[0]) for s in samples["ergodis"] + samples["souffle"]),
            ],
        }
        summary = results[key]
        print(
            f"{name}:{domain} tuples={summary['output_tuples']} "
            f"ergodis={summary['ergodis_wall_ms']['median']:.1f}ms "
            + (f"souffle={summary['souffle_wall_ms']['median']:.1f}ms "
               f"ratio={summary['wall_ratio_ergodis_over_souffle']['geometric_mean']:.3f}"
               if args.measure_souffle else ""),
            file=sys.stderr,
        )

    raw.close()
    raw_sha, raw_bytes = sha256_file(args.raw_jsonl)
    tracked = [
        "crates/rules/examples/datalog_process.rs",
        "crates/rules/src/demand.rs",
        "crates/verify/src/derivation.rs",
        "crates/contract/src/datalog.rs",
        "scripts/datalog_souffle_run.py",
        "scripts/datalog-souffle.sh",
    ] + [f"benches/datalog-souffle/{p}.dl" for p in sorted(set(v[0] for v in PROGRAM_OF.values()))]
    summary = {
        "schema": SCHEMA,
        "what_this_certifies": (
            "Paired fresh-process wall time, peak resident set size and exact "
            "output agreement for the declared generated Datalog scenarios, "
            "between the Ergodis demand-driven Boolean evaluator and Soufflé's "
            "compiled single-threaded executable, on one host. It does not "
            "certify a ranking of the two engines, any rule set or input outside "
            "these scenarios, multi-threaded behaviour, or any other machine."
        ),
        "protocol": {
            "rounds": args.rounds,
            "certificate_rounds": args.check_rounds,
            "cpu": args.cpu,
            "affinity": "taskset to one logical CPU, both engines",
            "oom_guard": "choom -n 1000",
            "fresh_process_per_sample": True,
            "rotated_order": "ergodis first on even rounds, souffle first on odd rounds",
            "timed_region": (
                "spawn to reap: process startup, reading tab-separated fact files, "
                "evaluation, writing the complete output relation as tab-separated "
                "text, exit"
            ),
            "wall_clock": "monotonic, parent process, around spawn and wait4",
            "peak_rss": "GNU time %M wrapped directly around the engine, inside the affinity wrapper",
            **({"souffle_threads": "-j 1",
                "souffle_mode": "compiled once with souffle -o; compilation excluded from ratios"}
               if args.measure_souffle else {}),
            "exactness": (
                "sorted distinct output lines hashed on each engine's first sample "
                "and required equal, with no duplicate lines; every later sample's "
                "raw output must hash to that engine's first output"
            ),
            **({"ratio": "geometric mean of per-round Ergodis/Soufflé wall ratios, 95% t interval on log ratios"}
               if args.measure_souffle else {}),
        },
        "host": {
            **machine_record(),
            "loadavg_before": host_before,
            "loadavg_after": loadavg(),
        },
        "implementations": {
            "ergodis": {
                "driver": "crates/rules/examples/datalog_process.rs",
                "source_form": (
                    "prepared: fact files read into one integer array per relation, "
                    "admitted by Demand::prepared_builder; the checker re-admits the "
                    "canonical prepared encoding"
                ),
                "build": "cargo build --release -p ergodis-rules --example datalog_process",
                "profile": "release (opt-level 3, thin LTO, one codegen unit, panic abort)",
                "rustc": rustc_of(args.ergodis),
                "revision": git("rev-parse", "--short=12", "HEAD"),
                # The run's own outputs are written before this is read, so
                # they are excluded; any other change marks the tree dirty.
                "dirty": bool(git("status", "--porcelain", "--", ".",
                                  ":(exclude)evidence/datalog-souffle*")),
                "binary_sha256": sha256_file(args.ergodis)[0],
            },
            **({"souffle": {
                "version": args.souffle_version,
                "nixpkgs_rev": args.nixpkgs_rev,
                "store_path": str(args.souffle.parent.parent),
                "word_size_bits": 32,
                "gnu_time_store_path": str(Path(args.gnu_time).parent.parent) if "/" in args.gnu_time else "time on PATH",
                "compile": souffle_compile_config(args.souffle),
                "compile_observations": {
                    program: {
                        "wall_ms": entry["wall_ns"] / 1e6,
                        "peak_rss_kib": entry["peak_rss_kib"],
                        "binary_sha256": entry["binary_sha256"],
                    }
                    for program, entry in compiled.items()
                },
            }} if args.measure_souffle else {}),
        },
        "artifacts": {
            **{path: sha256_file(ROOT / path)[0] for path in tracked if (ROOT / path).exists()},
            "raw_jsonl": {
                "path": public_path(args.raw_jsonl),
                "sha256": raw_sha,
                "bytes": raw_bytes,
            },
        },
        "scenarios": results,
    }
    write_summary(summary, args)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
