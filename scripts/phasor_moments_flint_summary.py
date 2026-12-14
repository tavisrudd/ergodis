#!/usr/bin/env python3
"""Summarize the output of phasor-moments-flint-grid.sh as Markdown tables.

Per-round user-space instructions for a cumulative stop are the difference
between its 2R and R runs divided by R; a stage is the difference between
adjacent stops. Wall times are the in-process medians of the 2R run of the
deepest stop. Parity compares the digests of every FLINT run with those of
the Ergodis runs at the same point and repeat; the Ergodis runs must agree
with one another too.
"""
import re
import statistics
import sys

STOPS = ["setup", "forward", "lift", "reduce"]


def parse(path):
    host, points, order = [], {}, []
    current = None
    for line in open(path):
        if line.startswith("HOST "):
            host.append(line[5:].strip())
            continue
        m = re.match(r"== n=(\d+) M=(\d+) repeat=(\d+) load=(\S+) start (.*)", line)
        if m:
            current = (int(m[1]), int(m[2]), int(m[3]))
            order.append(current)
            points[current] = {"runs": {}, "load": [m[4]], "start": dict(re.findall(r"(cpu\d+)=(\d+/\d+)", m[5]))}
            continue
        m = re.match(r"END n=\d+ M=\d+ repeat=\d+ load=(\S+) end (.*)", line)
        if m:
            points[current]["load"].append(m[1])
            points[current]["end"] = dict(re.findall(r"(cpu\d+)=(\d+/\d+)", m[2]))
            continue
        m = re.match(r"RUN n=(\d+) M=(\d+) arm=(\S+) stop=(\w+) rounds=(\d+) status=(\d+) :: (.*)", line)
        if not m:
            continue
        body = m[7]
        ins = re.search(r"(\d+),,instructions:u", body)
        rss = re.search(r"peak_rss_kib (\d+)", body)
        prime = re.search(r"primes (\d+) modulus_bits (\d+)", body)
        run = {
            "status": int(m[6]),
            "ins": int(ins[1]) if ins else None,
            "wall": {k: float(v) for k, v in re.findall(r"(\w+(?:\.\w+)?) ([\d.]+) s;", body)},
            "digest": dict(re.findall(r"(\w+_digest) (\w+)", body)),
            "rss": int(rss[1]) if rss else 0,
            "primes": (int(prime[1]), int(prime[2])) if prime else None,
        }
        points[current]["runs"][(m[3], m[4], int(m[5]))] = run
    return host, order, points


def per_round(runs, arm, stop):
    pair = sorted(r for (a, s, r) in runs if a == arm and s == stop)
    if len(pair) != 2 or any(runs[(arm, stop, r)]["status"] or runs[(arm, stop, r)]["ins"] is None for r in pair):
        return None
    low, high = pair
    return (runs[(arm, stop, high)]["ins"] - runs[(arm, stop, low)]["ins"]) / low


def wall_to(runs, arm, stop):
    """Sum of the stage medians through `stop`, from the 2R run of `stop`."""
    pair = sorted(r for (a, s, r) in runs if a == arm and s == stop)
    if not pair:
        return None
    walls = runs[(arm, stop, pair[-1])]["wall"]
    values = [walls.get(s) for s in STOPS[: STOPS.index(stop) + 1]]
    present = [v for v in values if v is not None]
    return sum(present) if present else None


def sub_walls(runs, arm):
    pair = sorted(r for (a, s, r) in runs if a == arm and s == "lift")
    if not pair:
        return [None] * 3
    walls = runs[(arm, "lift", pair[-1])]["wall"]
    return [walls.get("forward." + s) for s in ("log_u", "power_sums", "exp_scale")]


def ratio(x, y):
    return x / y if x is not None and y else None


def fmt(x):
    if x is None:
        return "-"
    for unit, scale in (("G", 1e9), ("M", 1e6), ("k", 1e3)):
        if abs(x) >= scale:
            return f"{x / scale:.3g} {unit}"
    return f"{x:.3g}"


def fsec(x):
    if x is None:
        return "-"
    return f"{x * 1e3:.3g} ms" if x < 1 else f"{x:.3g} s"


def fratio(x):
    return "-" if x is None else f"{x:.2f}"


def parity(runs, arm):
    reference = {}
    for (a, _, _), run in runs.items():
        if a == "ergodis":
            for name, value in run["digest"].items():
                if reference.setdefault(name, value) != value:
                    return "ERGODIS INCONSISTENT"
    if arm == "ergodis":
        return "reference" if reference else "no digest"
    checks = [run["digest"] for (a, _, _), run in runs.items() if a == arm and run["digest"]]
    if not checks:
        return "no digest"
    for check in checks:
        for name, value in check.items():
            if name not in reference:
                return f"no Ergodis {name}"
            if reference[name] != value:
                return "MISMATCH"
    return "ok"


def busy(point):
    start, end = point.get("start", {}), point.get("end", {})
    parts = []
    for cpu in start:
        if cpu in end:
            b0, t0 = map(int, start[cpu].split("/"))
            b1, t1 = map(int, end[cpu].split("/"))
            parts.append(f"{cpu} {100 * (b1 - b0) / (t1 - t0):.0f}%" if t1 > t0 else f"{cpu} -")
    return ", ".join(parts)


def main():
    host, order, points = parse(sys.argv[1])
    arms = []
    for key in order:
        for (a, _, _) in points[key]["runs"]:
            if a not in arms:
                arms.append(a)
    print("Host:", "; ".join(host))
    print()
    print("| n | M | repeat | load (1, 5, 15 min) at start and end | busy share of the pinned CPU and its SMT sibling |")
    print("|---|---|---|---|---|")
    for key in order:
        p = points[key]
        print(f"| {key[0]} | {key[1]} | {key[2]} | {' / '.join(p['load'])} | {busy(p)} |")
    print()
    print("Instructions per stage and to the moments (setup, forward and lift); first repeat of each point.")
    print()
    print("| n | M | arm | primes / bits | setup | forward | lift | reduce | to moments | ins vs Ergodis | to moments wall | wall vs Ergodis | peak RSS KiB | parity |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    for key in order:
        if key[2] != 1:
            continue
        runs = points[key]["runs"]
        base = (per_round(runs, "ergodis", "lift"), wall_to(runs, "ergodis", "lift"))
        for arm in arms:
            if not any(k[0] == arm for k in runs):
                continue
            cum = {s: per_round(runs, arm, s) for s in STOPS}
            if arm.endswith("fmpq"):
                cum["setup"] = 0.0
            stage, previous = {}, 0.0
            for s in STOPS:
                stage[s] = None if cum[s] is None else cum[s] - previous
                if cum[s] is not None:
                    previous = cum[s]
            total, total_wall = cum["lift"], wall_to(runs, arm, "lift")
            primes = next((runs[k]["primes"] for k in runs if k[0] == arm and runs[k]["primes"]), None)
            pb = f"{primes[0]} / {primes[1]}" if primes and primes[0] else "-"
            rss = max((runs[k]["rss"] for k in runs if k[0] == arm), default=0)
            rows = [fmt(stage[s]) for s in STOPS]
            print(f"| {key[0]} | {key[1]} | {arm} | {pb} | {' | '.join(rows)} | {fmt(total)} | "
                  f"{fratio(ratio(total, base[0]))} | {fsec(total_wall)} | {fratio(ratio(total_wall, base[1]))} | {rss} | {parity(runs, arm)} |")
    print()
    print("Through the reduced fractions (arms that run the reduce stage); first repeat.")
    print()
    print("| n | M | arm | to reduced | ins vs Ergodis | to reduced wall | wall vs Ergodis |")
    print("|---|---|---|---|---|---|---|")
    for key in order:
        if key[2] != 1:
            continue
        runs = points[key]["runs"]
        base = (per_round(runs, "ergodis", "reduce"), wall_to(runs, "ergodis", "reduce"))
        for arm in arms:
            total = per_round(runs, arm, "reduce")
            if total is None:
                continue
            total_wall = wall_to(runs, arm, "reduce")
            print(f"| {key[0]} | {key[1]} | {arm} | {fmt(total)} | {fratio(ratio(total, base[0]))} | "
                  f"{fsec(total_wall)} | {fratio(ratio(total_wall, base[1]))} |")
    repeated = sorted({(n, m) for (n, m, r) in order if r > 1})
    if repeated:
        print()
        print("Spread over repeats: to-moments instructions and wall, and the ratio to the Ergodis run of the same repeat (minimum, median, maximum).")
        print()
        print("| n | M | arm | repeats | to moments | ins vs Ergodis | to moments wall | wall vs Ergodis |")
        print("|---|---|---|---|---|---|---|---|")
        for (n, m) in repeated:
            keys = [k for k in order if k[:2] == (n, m)]
            for arm in arms:
                ins, wall, rins, rwall = [], [], [], []
                for key in keys:
                    runs = points[key]["runs"]
                    total, total_wall = per_round(runs, arm, "lift"), wall_to(runs, arm, "lift")
                    if total is None:
                        continue
                    ins.append(total)
                    wall.append(total_wall)
                    rins.append(ratio(total, per_round(runs, "ergodis", "lift")))
                    rwall.append(ratio(total_wall, wall_to(runs, "ergodis", "lift")))
                if len(ins) < 2:
                    continue

                def spread(values, show):
                    values = [v for v in values if v is not None]
                    if not values:
                        return "-"
                    return f"{show(min(values))}, {show(statistics.median(values))}, {show(max(values))}"

                print(f"| {n} | {m} | {arm} | {len(ins)} | {spread(ins, fmt)} | {spread(rins, fratio)} | "
                      f"{spread(wall, fsec)} | {spread(rwall, fratio)} |")
    print()
    print("FLINT forward sub-phases, wall medians (log U, power sums, exponential and scaling); first repeat.")
    print()
    print("| n | M | arm | log U | power sums | exp and scale |")
    print("|---|---|---|---|---|---|")
    for key in order:
        if key[2] != 1:
            continue
        runs = points[key]["runs"]
        for arm in arms:
            if arm == "ergodis" or not any(k[0] == arm for k in runs):
                continue
            print(f"| {key[0]} | {key[1]} | {arm} | " + " | ".join(fsec(v) for v in sub_walls(runs, arm)) + " |")


if __name__ == "__main__":
    main()
