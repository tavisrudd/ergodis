#!/usr/bin/env python3
"""Gurobi mixed-integer models for CSS distance, used as an exact control.

These are the encodings the benchmark comparisons run against: an exact
minimum-weight logical operator as a mixed-integer program, with the GF(2)
parity constraints expressed four ways so the comparison is against a
reasonable formulation rather than a strawman. `solve` streams solver output to
a file, parses the root relaxation and presolve sizes out of it, and replays
every incumbent over GF(2) before recording it, so a reported objective is a
checked codeword weight and not a solver claim.

Gurobi is commercial and is not a dependency of the crate; this module is here
so a reader with a licence can re-run the control. `python/run_bb_gurobi.py`
drives it for bivariate-bicycle inputs.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import time
from pathlib import Path

import gurobipy as gp
import numpy as np
from gurobipy import GRB

ROOT_RELAXATION_RE = re.compile(r"Root relaxation: objective ([^,]+)")
PRESOLVED_RE = re.compile(r"Presolved: (\d+) rows, (\d+) columns, (\d+) nonzeros")


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


class JsonlSink:
    def __init__(self, path: Path):
        path.parent.mkdir(parents=True, exist_ok=True)
        # A second run must not silently create an ambiguous multi-header stream.
        self._stream = path.open("x", encoding="utf-8", buffering=1)

    def emit(self, record: dict) -> None:
        json.dump(record, self._stream, sort_keys=True, separators=(",", ":"))
        self._stream.write("\n")
        self._stream.flush()
        os.fsync(self._stream.fileno())

    def close(self) -> None:
        self._stream.close()


def add_mod2(model: gp.Model, terms, bits: int, rhs) -> None:
    slack = model.addVars(bits, vtype=GRB.BINARY)
    model.addConstr(
        gp.quicksum(terms) - gp.quicksum((1 << (j + 1)) * slack[j] for j in range(bits))
        == rhs
    )


def add_even_parity_forbidden_sets(
    model: gp.Model, x: gp.tupledict, support: np.ndarray
) -> None:
    """Emit the exact even-parity polytope for one bounded check support."""
    variables = [x[int(coordinate)] for coordinate in support]
    width = len(variables)
    for mask in range(1, 1 << width):
        if mask.bit_count() & 1 == 0:
            continue
        coefficients = [1.0 if mask & (1 << index) else -1.0 for index in range(width)]
        model.addConstr(gp.LinExpr(coefficients, variables) <= mask.bit_count() - 1)


def add_xor_hull(model: gp.Model, left, right, result) -> None:
    """Exact convex hull of result = left XOR right on three unit variables."""
    model.addConstr(result <= left + right)
    model.addConstr(result >= left - right)
    model.addConstr(result >= right - left)
    model.addConstr(result <= 2 - left - right)


def add_even_parity_cascade(
    model: gp.Model, x: gp.tupledict, support: np.ndarray
) -> None:
    """Compact exact extension of one even-parity polytope as an XOR chain."""
    variables = [x[int(coordinate)] for coordinate in support]
    if len(variables) == 1:
        model.addConstr(variables[0] == 0)
        return
    previous = variables[0]
    for current in variables[1:-1]:
        result = model.addVar(lb=0.0, ub=1.0, vtype=GRB.CONTINUOUS)
        add_xor_hull(model, previous, current, result)
        previous = result
    model.addConstr(previous == variables[-1])


def root_parity_cut_callback(model: gp.Model, where: int) -> None:
    """Separate supplied physical parity hulls only while processing the root."""
    if where != GRB.Callback.MIPNODE:
        return
    if model.cbGet(GRB.Callback.MIPNODE_STATUS) != GRB.OPTIMAL:
        return
    if model.cbGet(GRB.Callback.MIPNODE_NODCNT) > 0.5:
        return
    started = time.perf_counter()
    stats = model._root_parity_cut_stats
    stats["calls"] += 1
    bound = float(model.cbGet(GRB.Callback.MIPNODE_OBJBND))
    stats["best_bound"] = max(stats["best_bound"], bound)
    values = model.cbGetNodeRel(model._root_parity_x)
    for coordinates, variables in zip(
        model._root_parity_coordinates, model._root_parity_variables, strict=True
    ):
        mask = 0
        closest_index = 0
        closest_distance = float("inf")
        for index, coordinate in enumerate(coordinates):
            value = values[coordinate]
            if value > 0.5:
                mask |= 1 << index
            distance = abs(2.0 * value - 1.0)
            if distance < closest_distance:
                closest_distance = distance
                closest_index = index
        if mask.bit_count() & 1 == 0:
            mask ^= 1 << closest_index
        penalty = 0.0
        for index, coordinate in enumerate(coordinates):
            value = values[coordinate]
            penalty += 1.0 - value if mask & (1 << index) else value
        if penalty >= 1.0 - 1e-7:
            continue
        coefficients = [
            1.0 if mask & (1 << index) else -1.0 for index in range(len(coordinates))
        ]
        model.cbCut(gp.LinExpr(coefficients, variables) <= mask.bit_count() - 1)
        stats["cuts"] += 1
    stats["seconds"] += time.perf_counter() - started


def base_model(
    hx: np.ndarray, name: str, physical_parity_encoding: str
) -> tuple[gp.Model, gp.tupledict]:
    model = gp.Model(name)
    n = hx.shape[1]
    x = model.addVars(n, vtype=GRB.BINARY, name="x")
    model.setObjective(x.sum(), GRB.MINIMIZE)
    bits = int(np.ceil(np.log2(int(np.max(hx.sum(axis=1))))))
    cut_coordinates = []
    cut_variables = []
    for row in range(hx.shape[0]):
        support = np.flatnonzero(hx[row])
        if physical_parity_encoding in ("binary-slack", "root-cuts"):
            add_mod2(model, (x[int(q)] for q in support), bits, 0)
            if physical_parity_encoding == "root-cuts":
                coordinates = tuple(int(q) for q in support)
                cut_coordinates.append(coordinates)
                cut_variables.append(tuple(x[q] for q in coordinates))
        elif physical_parity_encoding == "forbidden-set":
            add_even_parity_forbidden_sets(model, x, support)
        else:
            add_even_parity_cascade(model, x, support)
    if physical_parity_encoding == "root-cuts":
        model._root_parity_x = [x[index] for index in range(n)]
        model._root_parity_coordinates = cut_coordinates
        model._root_parity_variables = cut_variables
        model._root_parity_cut_stats = {
            "calls": 0,
            "cuts": 0,
            "seconds": 0.0,
            "best_bound": float("-inf"),
        }
    return model, x


def model_per_logical(
    hx: np.ndarray, logical: np.ndarray, index: int, physical_parity_encoding: str
):
    model, x = base_model(hx, f"gross_per_logical_{index}", physical_parity_encoding)
    support = np.flatnonzero(logical)
    bits = int(np.ceil(np.log2(int(support.size))))
    add_mod2(model, (x[int(q)] for q in support), bits, 1)
    return model, x


def model_global(
    hx: np.ndarray,
    lx: np.ndarray,
    anchor: int | None,
    physical_parity_encoding: str,
):
    suffix = "global" if anchor is None else f"anchor_{anchor}"
    model, x = base_model(hx, f"gross_{suffix}", physical_parity_encoding)
    parity = model.addVars(lx.shape[0], vtype=GRB.BINARY, name="parity")
    for i in range(lx.shape[0]):
        support = np.flatnonzero(lx[i])
        bits = int(np.ceil(np.log2(int(support.size))))
        add_mod2(model, (x[int(q)] for q in support), bits, parity[i])
    model.addConstr(parity.sum() >= 1)
    if anchor is not None:
        model.addConstr(x[anchor] == 1)
    return model, x


def replay_witness(
    hx: np.ndarray,
    lx: np.ndarray,
    x: gp.tupledict,
    objective: float,
    logical: int | None,
    anchor: int | None,
) -> dict:
    raw = np.fromiter((x[i].X for i in range(len(x))), dtype=np.float64, count=len(x))
    witness = np.rint(raw).astype(np.uint8)
    if np.max(np.abs(raw - witness)) > 1e-6:
        raise RuntimeError("backend incumbent is not integral")
    syndrome = (hx @ witness) & 1
    parities = (lx @ witness) & 1
    weight = int(witness.sum())
    if np.any(syndrome):
        raise RuntimeError("backend incumbent fails the exact GF(2) kernel check")
    if logical is None and not np.any(parities):
        raise RuntimeError("backend incumbent is a stabilizer")
    if logical is not None and int(parities[logical]) != 1:
        raise RuntimeError("backend incumbent fails its logical parity")
    if anchor is not None and int(witness[anchor]) != 1:
        raise RuntimeError("backend incumbent fails its certified anchor")
    if abs(objective - weight) > 1e-6:
        raise RuntimeError("backend objective differs from exact witness weight")
    packed = np.packbits(witness, bitorder="little").tobytes()
    return {
        "weight": weight,
        "support": np.flatnonzero(witness).astype(int).tolist(),
        "support_sha256": hashlib.sha256(packed).hexdigest(),
        "logical_parities": np.flatnonzero(parities).astype(int).tolist(),
    }


def solve(
    model: gp.Model,
    x: gp.tupledict,
    hx: np.ndarray,
    lx: np.ndarray,
    log_path: Path,
    time_limit: float,
    seed: int,
    threads: int,
    model_build_seconds: float,
    logical: int | None = None,
    anchor: int | None = None,
) -> dict:
    log_path.parent.mkdir(parents=True, exist_ok=True)
    model.Params.Threads = threads
    model.Params.Seed = seed
    model.Params.MIPGap = 0.0
    model.Params.TimeLimit = time_limit
    model.Params.LogFile = str(log_path)
    model.Params.LogToConsole = 0
    if hasattr(model, "_root_parity_cut_stats"):
        model.Params.PreCrush = 1
    start = time.perf_counter()
    if hasattr(model, "_root_parity_cut_stats"):
        model.optimize(root_parity_cut_callback)
    else:
        model.optimize()
    wall = time.perf_counter() - start
    root_relaxation = None
    presolved = None
    with log_path.open(encoding="utf-8", errors="replace") as log:
        for line in log:
            match = ROOT_RELAXATION_RE.search(line)
            if match:
                root_relaxation = float(match.group(1))
            match = PRESOLVED_RE.search(line)
            if match:
                presolved = {
                    "rows": int(match.group(1)),
                    "columns": int(match.group(2)),
                    "nonzeros": int(match.group(3)),
                }
    result = {
        "kind": "solve",
        "name": model.ModelName,
        "logical": logical,
        "anchor": anchor,
        "status": int(model.Status),
        "status_name": {
            GRB.OPTIMAL: "OPTIMAL",
            GRB.TIME_LIMIT: "TIME_LIMIT",
            GRB.INFEASIBLE: "INFEASIBLE",
        }.get(model.Status, f"STATUS_{model.Status}"),
        "wall_seconds": wall,
        "model_build_seconds": model_build_seconds,
        "runtime_seconds": float(model.Runtime),
        "work": float(model.Work),
        "nodes": float(model.NodeCount),
        "iterations": float(model.IterCount),
        "solutions": int(model.SolCount),
        "num_vars": int(model.NumVars),
        "num_constraints": int(model.NumConstrs),
        "log_path": str(log_path),
        "root_relaxation": root_relaxation,
        "presolved": presolved,
    }
    if hasattr(model, "_root_parity_cut_stats"):
        cut_stats = dict(model._root_parity_cut_stats)
        if cut_stats["best_bound"] == float("-inf"):
            cut_stats["best_bound"] = None
        result["root_parity_cuts"] = cut_stats
    if model.SolCount:
        result["objective"] = float(model.ObjVal)
        result["witness"] = replay_witness(hx, lx, x, model.ObjVal, logical, anchor)
    if model.Status in (GRB.OPTIMAL, GRB.TIME_LIMIT):
        result["objective_bound"] = float(model.ObjBound)
        result["mip_gap"] = float(model.MIPGap) if model.SolCount else None
    return result
