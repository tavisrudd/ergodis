#!/usr/bin/env python3
"""Generate JSON summary and web-page data from an SMT-LIB QF_UFLIA Z3 comparison.

With `--interim`, a compare output made with `--reuse-z3` from the comparison
replaces its files (see `smtlib_z3_comparison.splice_interim`). Their family
rows and file entries are marked `interim`, and the documents carry an
`interim` block naming the re-measurement, its revision, host and load.
"""

import argparse
import hashlib
import json
import math
import random
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import comparison_harness as harness
import smtlib_z3_comparison as cmp

FAMILY_ORDER = [
    ("TwoSquares", "TwoSquares"),
    ("Wisa", "Wisa"),
    ("wisas", "wisas"),
    ("Hash", "Hash"),
    ("EufLaArithmetic", "EufLaArithmetic"),
    ("20230314-Jaroslav-Bendik-Certora", "Certora"),
]


def geomean(values):
    return math.exp(sum(math.log(v) for v in values) / len(values))


def bootstrap_geomean_ci(values, resamples=2000, seed=0):
    if not values:
        return None
    if len(values) == 1:
        return [values[0], values[0]]
    logs = [math.log(v) for v in values]
    rng = random.Random(seed)
    n = len(logs)
    draws = sorted(
        math.exp(sum(logs[rng.randrange(n)] for _ in range(n)) / n)
        for _ in range(resamples)
    )
    lo = draws[int(0.025 * resamples)]
    hi = draws[min(resamples - 1, int(0.975 * resamples))]
    return [lo, hi]


def par2_ms(values_ms, total_files, limit_s):
    penalty = 2.0 * limit_s * 1000.0
    return (sum(values_ms) + (total_files - len(values_ms)) * penalty) / total_files


def arm_rss_kib(rows, arm):
    vals = []
    for row in rows:
        for rnd in row.get("rounds", []):
            rec = rnd.get(arm)
            if rec and rec.get("maxrss_kib") is not None:
                vals.append(rec["maxrss_kib"])
    if not vals:
        return None
    return {
        "median_kib": round(statistics.median(vals)),
        "max_kib": max(vals),
    }


def summarize_group(label, rows, limit_s, check_limit_s, seed_offset):
    e_decided = 0
    e_refused = 0
    z_decided = 0
    zd_decided = 0
    both_e = []
    both_z = []
    both_zd = []
    both_ratios = []
    e_all_ms = []
    z_all_ms = []
    zd_all_ms = []
    e_faster = 0
    z_faster = 0
    tied = 0
    findings = 0
    check_ns = []
    check_ratios = []

    for row in rows:
        if cmp.findings_of(row):
            findings += 1
            continue
        ef = cmp.per_file(row, "ergodis", limit_s, check_limit_s)
        zf = cmp.per_file(row, "z3proof", limit_s, check_limit_s)
        zdf = cmp.per_file(row, "z3", limit_s, check_limit_s)

        if ef["status"] == "decided":
            e_decided += 1
            e_all_ms.append(ef["s"] * 1000.0)
        elif ef["status"] == "refused":
            e_refused += 1
        if zf["status"] == "decided":
            z_decided += 1
            z_all_ms.append(zf["s"] * 1000.0)
        if zdf["status"] == "decided":
            zd_decided += 1
            zd_all_ms.append(zdf["s"] * 1000.0)

        if ef["status"] == "decided" and zf["status"] == "decided":
            em = ef["s"] * 1000.0
            zm = zf["s"] * 1000.0
            both_e.append(em)
            both_z.append(zm)
            both_ratios.append(zm / em)
            if zdf["status"] == "decided":
                both_zd.append(zdf["s"] * 1000.0)
            w = cmp.faster(ef, zf)
            if w < 0:
                e_faster += 1
            elif w > 0:
                z_faster += 1
            else:
                tied += 1
        elif ef["status"] == "decided":
            e_faster += 1
        elif zf["status"] == "decided":
            z_faster += 1

        chk = row.get("check")
        if chk and chk.get("check_ns") is not None and ef["status"] == "decided":
            check_ns.append(chk["check_ns"])
            if chk.get("ns"):
                check_ratios.append(chk["check_ns"] / chk["ns"])

    n = len(rows)
    interim = sum(bool(r.get("interim")) for r in rows)
    out = {
        "family": label,
        # Only a summary made with --interim names interim files, so a recorded run regenerates unchanged.
        **({"interim_files": interim} if interim else {}),
        "files": n,
        "ergodis_decided": e_decided,
        "ergodis_refused": e_refused,
        "z3_proofs_decided": z_decided,
        "z3_default_decided": zd_decided,
        "both_decided": len(both_e),
        "ergodis_faster": e_faster,
        "z3_proofs_faster": z_faster,
        "tied": tied,
        "findings": findings,
        "ergodis_par2_ms": round(par2_ms(e_all_ms, n, limit_s), 4),
        "z3_proofs_par2_ms": round(par2_ms(z_all_ms, n, limit_s), 4),
        "z3_default_par2_ms": round(par2_ms(zd_all_ms, n, limit_s), 4),
        "ergodis_par2_s": round(par2_ms(e_all_ms, n, limit_s) / 1000.0, 4),
        "z3_proofs_par2_s": round(par2_ms(z_all_ms, n, limit_s) / 1000.0, 4),
        "z3_default_par2_s": round(par2_ms(zd_all_ms, n, limit_s) / 1000.0, 4),
        "peak_rss": {
            "ergodis": arm_rss_kib(rows, "ergodis"),
            "z3_proofs": arm_rss_kib(rows, "z3proof"),
            "z3_default": arm_rss_kib(rows, "z3"),
        },
    }
    if both_e:
        out["both_times_ms"] = {
            "ergodis_median": cmp.quantile(both_e, 0.5),
            "ergodis_p95": cmp.quantile(both_e, 0.95),
            "ergodis_geomean": geomean(both_e),
            "ergodis_geomean_ci95": bootstrap_geomean_ci(both_e, seed=10 + seed_offset),
            "z3_proofs_median": cmp.quantile(both_z, 0.5),
            "z3_proofs_p95": cmp.quantile(both_z, 0.95),
            "z3_proofs_geomean": geomean(both_z),
            "z3_proofs_geomean_ci95": bootstrap_geomean_ci(both_z, seed=20 + seed_offset),
            "z3_default_median": cmp.quantile(both_zd, 0.5) if both_zd else None,
            "z3_default_geomean": geomean(both_zd) if both_zd else None,
            "z3_default_geomean_ci95": bootstrap_geomean_ci(both_zd, seed=30 + seed_offset) if both_zd else None,
            "ratio_geomean": geomean(both_ratios),
            "ratio_ci95": bootstrap_geomean_ci(both_ratios, seed=40 + seed_offset),
        }
    else:
        out["both_times_ms"] = None
        if z_all_ms:
            out["z3_proofs_only_ms"] = {
                "median": cmp.quantile(z_all_ms, 0.5),
                "geomean": geomean(z_all_ms),
                "geomean_ci95": bootstrap_geomean_ci(z_all_ms, seed=20 + seed_offset),
            }
        if zd_all_ms:
            out["z3_default_only_ms"] = {
                "median": cmp.quantile(zd_all_ms, 0.5),
                "geomean": geomean(zd_all_ms),
                "geomean_ci95": bootstrap_geomean_ci(zd_all_ms, seed=30 + seed_offset),
            }
    if check_ns:
        out["checking"] = {
            "accepted": len(check_ns),
            "median_ms": cmp.quantile(check_ns, 0.5) / 1e6,
            "p95_ms": cmp.quantile(check_ns, 0.95) / 1e6,
            "median_ratio_to_solve": cmp.quantile(check_ratios, 0.5) if check_ratios else None,
        }
    else:
        out["checking"] = None
    return out


# Page-data arm keys and the comparison's arm names they come from.
PAGE_ARMS = (("ergodis", "ergodis"), ("z3", "z3proof"), ("z3_default", "z3"))


def arm_entry(row, who, limit_s, check_limit_s):
    """One arm's page entry for one file: `ms` on the clock the family means use
    when decided, else None. A timed-out arm whose rounds mostly reached the
    limit carries `at_least_ms`, the limit, as a lower bound on its time."""
    f = cmp.per_file(row, who, limit_s, check_limit_s)
    # Clocks are whole nanoseconds, so six decimals of a millisecond are exact.
    entry = {"ms": round(f["s"] * 1000.0, 6) if f["status"] == "decided" else None, "status": f["status"]}
    if f["status"] == "timeout":
        outcomes = [cmp.outcome(r[who], row["expected"], row["checks"], limit_s, who == "ergodis")
                    for r in row["rounds"]]
        if 2 * outcomes.count("timeout") > len(outcomes):
            entry["at_least_ms"] = limit_s * 1000.0
    return entry


def file_entries(rows, limit_s, check_limit_s):
    """Each file of a family with every arm's time and status, sorted by file name.
    When either Ergodis or Z3 with proofs decided it, `outcome` is Ergodis's
    result against Z3 with proofs by the rule the family counts use. A file with
    findings is listed with status `finding` and no times, as the family
    summary leaves it out."""
    out = []
    for row in rows:
        name = Path(row["path"]).name
        if cmp.findings_of(row):
            out.append({"file": name, **{arm: {"ms": None, "status": "finding"} for arm, _ in PAGE_ARMS}})
            continue
        entry = {"file": name, **{arm: arm_entry(row, who, limit_s, check_limit_s) for arm, who in PAGE_ARMS}}
        if row.get("interim"):
            entry["interim"] = True
        ef = cmp.per_file(row, "ergodis", limit_s, check_limit_s)
        zf = cmp.per_file(row, "z3proof", limit_s, check_limit_s)
        if "decided" in (ef["status"], zf["status"]):
            entry["outcome"] = harness.OUTCOMES[cmp.faster(ef, zf)]
        out.append(entry)
    return sorted(out, key=lambda e: e["file"])


def interim_block(head, rows, raw_name, raw_sha256):
    """What an interim output re-measured: its evidence, revision, host, start
    time, load and families, and the recorded comparison its Z3 rounds come from."""
    loads = [s["load_1m"] for r in rows for s in r["rounds"]]
    return {
        "evidence": f"evidence/{raw_name}",
        "raw_sha256": raw_sha256,
        "ergodis_revision": head["ergodis"].get("revision"),
        "ergodis_sha256": head["ergodis"]["sha256"],
        "started": head["harness"]["started"],
        "host": harness.host_text(head["host"]),
        "load_1m": {"median": statistics.median(loads), "min": min(loads), "max": max(loads)},
        "files": len(rows),
        "families": sorted({cmp.family(r["path"]) for r in rows}),
        "dense_boundary": head.get("dense_boundary", False),
        "reused": {k: head["reused"][k] for k in ("file", "raw_sha256", "ergodis_revision", "started")},
    }


def build_page_data(header, families, total, raw_name, raw_sha256, per_file=None, interim=None):
    """The page document. `per_file`, keyed by family display name, is copied
    whole as the document's `per_file`: every file of each family once, which
    both the family rows and the PAR-2 rows read by their `family`. A file's
    PAR-2 value is its time when decided and `par2_penalty_ms` otherwise, so
    the mean over a family's files is its PAR-2 row value, and over every
    family's, the total row's."""
    limit_s = header["timeout_s"]
    family_rows = []
    par2_rows = []

    for f in families:
        name = f["family"]
        label = (
            f"{name} ({f['files']} files)"
            if f["both_decided"] == f["files"]
            else f"{name} ({f['ergodis_decided']} of {f['files']} decided)"
            if f["ergodis_decided"] > 0
            else f"{name} (all {f['files']} refused)"
        )
        bt = f["both_times_ms"]
        mark = {"interim": True} if f.get("interim_files") else {}
        if bt:
            family_rows.append({
                **mark,
                "label": label,
                "family": name,
                "files": f["files"],
                "both": f["both_decided"],
                "ergodis_decided": f["ergodis_decided"],
                "z3_decided": f["z3_proofs_decided"],
                "ergodis": {
                    "ms": bt["ergodis_geomean"],
                    "median_ms": bt["ergodis_median"],
                    "interval": bt["ergodis_geomean_ci95"],
                    "checking_ms_separate": f["checking"]["median_ms"] if f["checking"] else None,
                },
                "z3": {
                    "ms": bt["z3_proofs_geomean"],
                    "median_ms": bt["z3_proofs_median"],
                    "interval": bt["z3_proofs_geomean_ci95"],
                },
                "z3_default": {
                    "ms": bt["z3_default_geomean"],
                    "median_ms": bt["z3_default_median"],
                    "interval": bt["z3_default_geomean_ci95"],
                } if bt["z3_default_geomean"] is not None else None,
            })
        else:
            zo = f.get("z3_proofs_only_ms")
            zdo = f.get("z3_default_only_ms")
            family_rows.append({
                **mark,
                "label": label,
                "family": name,
                "files": f["files"],
                "both": 0,
                "ergodis_decided": 0,
                "z3_decided": f["z3_proofs_decided"],
                "ergodis": {
                    "status": "refused",
                    "note": f"all {f['files']} files refused before search (integer literals exceed 64 bits)",
                },
                "z3": {
                    "ms": zo["geomean"],
                    "median_ms": zo["median"],
                    "interval": zo["geomean_ci95"],
                    "note": f"decided {f['z3_proofs_decided']} of {f['files']} within {int(limit_s)} s",
                } if zo else {"status": "timeout"},
                "z3_default": {
                    "ms": zdo["geomean"],
                    "median_ms": zdo["median"],
                    "interval": zdo["geomean_ci95"],
                    "note": f"decided {f['z3_default_decided']} of {f['files']} within {int(limit_s)} s",
                } if zdo else None,
            })

        par2_rows.append({
            **mark,
            "label": f"{name} ({f['files']} files)",
            "family": name,
            "files": f["files"],
            "ergodis": {"ms": f["ergodis_par2_ms"]},
            "z3": {"ms": f["z3_proofs_par2_ms"]},
            "z3_default": {"ms": f["z3_default_par2_ms"]},
        })

    par2_rows.append({
        **({"interim": True} if total.get("interim_files") else {}),
        "label": f"All {total['files']} files",
        "family": "All",
        "files": total["files"],
        "ergodis": {"ms": total["ergodis_par2_ms"]},
        "z3": {"ms": total["z3_proofs_par2_ms"]},
        "z3_default": {"ms": total["z3_default_par2_ms"]},
    })

    return {
        "schema": "smt-compare-page.v1",
        "evidence": f"evidence/{raw_name}",
        "raw_sha256": raw_sha256,
        "ergodis_revision": header["ergodis"]["revision"],
        "z3_version": header["z3"]["version"],
        "files": total["files"],
        "ergodis_decided": total["ergodis_decided"],
        "z3_proofs_decided": total["z3_proofs_decided"],
        "z3_default_decided": total["z3_default_decided"],
        "rounds": header["rounds"],
        "limit_s": limit_s,
        "note": (
            f"SMT-LIB 2025 non-incremental QF_UFLIA ({total['files']} files, "
            f"{header['rounds']} rotated rounds, {int(limit_s)} s wall limit, "
            f"CPU {header['host']['measured_cpu']['cpu']}). Ergodis solves to an "
            f"in-memory certificate (checked separately, all {total['ergodis_decided']} "
            f"accepted); Z3 runs with proofs on, and at default options as an unranked reference."
        ),
        "rows": family_rows,
        "par2_rows": par2_rows,
        "par2_penalty_ms": 2.0 * limit_s * 1000.0,
        **({"per_file": per_file} if per_file is not None else {}),
        **({"interim": interim} if interim is not None else {}),
    }


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("compare_jsonl", type=Path)
    ap.add_argument("--summary-out", type=Path, required=True)
    ap.add_argument("--page-out", type=Path, required=True)
    ap.add_argument("--interim", type=Path,
                    help="a compare output made with --reuse-z3 from the comparison, whose files replace its rows")
    ap.add_argument("--root", type=Path, help="directory that relative manifest paths start from")
    args = ap.parse_args()

    raw_bytes = args.compare_jsonl.read_bytes()
    raw_sha256 = hashlib.sha256(raw_bytes).hexdigest()
    header, rows_by_path, _other = cmp.load_compare(args.compare_jsonl, args.root)
    interim_head = cmp.splice_interim(args.compare_jsonl, rows_by_path, args.interim, args.root)
    rows = list(rows_by_path.values())
    interim = interim_block(interim_head, [r for r in rows if r.get("interim")], args.interim.name,
                            hashlib.sha256(args.interim.read_bytes()).hexdigest()) if interim_head else None
    limit_s = header["timeout_s"]
    check_limit_s = header.get("check_timeout_s", limit_s * 2)

    by_fam = {}
    for row in rows:
        by_fam.setdefault(cmp.family(row["path"]), []).append(row)

    families = []
    per_file = {}
    for idx, (raw_fam, display_name) in enumerate(FAMILY_ORDER):
        fam_rows = by_fam.pop(raw_fam, [])
        if fam_rows:
            families.append(summarize_group(display_name, fam_rows, limit_s, check_limit_s, idx * 100))
            per_file[display_name] = file_entries(fam_rows, limit_s, check_limit_s)
    for idx, (raw_fam, fam_rows) in enumerate(sorted(by_fam.items()), start=len(FAMILY_ORDER)):
        families.append(summarize_group(raw_fam, fam_rows, limit_s, check_limit_s, idx * 100))
        per_file[raw_fam] = file_entries(fam_rows, limit_s, check_limit_s)

    total = summarize_group("All", rows, limit_s, check_limit_s, 900)
    summary_doc = {
        "schema": "smt-compare-summary.v1",
        "raw_file": args.compare_jsonl.name,
        "raw_sha256": raw_sha256,
        "header": header,
        "families": families,
        "total": total,
        **({"interim": interim} if interim is not None else {}),
    }
    page_doc = build_page_data(header, families, total, args.compare_jsonl.name, raw_sha256, per_file, interim)

    args.summary_out.write_text(json.dumps(summary_doc, indent=2) + "\n")
    args.page_out.write_text(harness.page_json(page_doc, 2))
    print(f"wrote {args.summary_out} and {args.page_out}")


if __name__ == "__main__":
    main()
