#!/usr/bin/env python3
"""Exact Python oracle for binary-matrix liftability from two margins.

Two integer vectors -- a row-sum vector and a column-sum vector -- are
*liftable* when some {0,1} matrix realises both simultaneously.  This module is
the independent reference for the Rust kernel `src/binary_margin_lift.rs`.  It
is deliberately dependency-free (standard library only) and deliberately
written twice over: a direct exhaustive enumeration for small dimensions and
the Gale--Ryser prefix criterion for every dimension.  Their agreement on the
small cases is checked here, and the generated fixture then pins the Rust
kernel to the same verdicts.

Usage from the ergodis root:

    python3 python/binary_margin_lift_oracle.py            # regenerate
    python3 python/binary_margin_lift_oracle.py --check    # verify in place
"""

from __future__ import annotations

import argparse
import itertools
import json
import sys
from pathlib import Path

PYTHON_ROOT = Path(__file__).resolve().parent
ROOT = PYTHON_ROOT.parent
FIXTURE = ROOT / "tests" / "fixtures" / "binary_margin_lift_cases.json"

SCHEMA = "binary-margin-lift-cases-v1"


def gale_ryser_liftable(rows: list[int], columns: list[int]) -> bool:
    """Decide liftability by the Gale--Ryser prefix criterion."""
    if any(degree < 0 or degree > len(columns) for degree in rows):
        raise ValueError("row degree out of range")
    if any(degree < 0 or degree > len(rows) for degree in columns):
        raise ValueError("column degree out of range")
    if sum(rows) != sum(columns):
        return False
    ordered = sorted(rows, reverse=True)
    left = 0
    for prefix in range(1, len(ordered) + 1):
        left += ordered[prefix - 1]
        right = sum(min(prefix, degree) for degree in columns)
        if left > right:
            return False
    return True


def enumerated_liftable(rows: list[int], columns: list[int]) -> bool:
    """Decide liftability by enumerating every binary matrix."""
    row_count = len(rows)
    column_count = len(columns)
    for choice in itertools.product([0, 1], repeat=row_count * column_count):
        matrix = [
            choice[row * column_count : (row + 1) * column_count] for row in range(row_count)
        ]
        if [sum(row) for row in matrix] != rows:
            continue
        if [sum(row[column] for row in matrix) for column in range(column_count)] == columns:
            return True
    return False


def greedy_lift(rows: list[int], columns: list[int]) -> list[list[int]] | None:
    """Construct one realising matrix, or None when the margins are unliftable.

    This mirrors the constructive Gale--Ryser proof used by the Rust kernel:
    take an unprocessed row of maximum degree, then spend its ones on the
    columns with the largest remaining capacity, breaking ties by column index.
    """
    if not gale_ryser_liftable(rows, columns):
        return None
    remaining = list(columns)
    matrix = [[0] * len(columns) for _ in rows]
    order = sorted(range(len(rows)), key=lambda row: (-rows[row], row))
    for row in order:
        chosen = sorted(range(len(columns)), key=lambda column: (-remaining[column], column))
        for column in chosen[: rows[row]]:
            if remaining[column] == 0:
                return None
            remaining[column] -= 1
            matrix[row][column] = 1
    if any(remaining):
        return None
    return matrix


def centered(count: int, total: int) -> int:
    """The centred transmission `2 * count - total` of a count."""
    return 2 * count - total


def decode_centered(values: list[int], total: int) -> list[int]:
    """Invert `centered`, rejecting range and parity violations."""
    degrees = []
    for value in values:
        if value < -total or value > total or (value + total) % 2 != 0:
            raise ValueError("centred coefficient out of range or wrong parity")
        degrees.append((value + total) // 2)
    return degrees


def all_margin_pairs(row_count: int, column_count: int):
    for rows in itertools.product(range(column_count + 1), repeat=row_count):
        for columns in itertools.product(range(row_count + 1), repeat=column_count):
            yield list(rows), list(columns)


def hex_rows(matrix: list[list[int]] | None) -> list[str] | None:
    """Encode each matrix row as a hex bitmask, bit `b` being column `b`."""
    if matrix is None:
        return None
    encoded = []
    for row in matrix:
        word = 0
        for column, cell in enumerate(row):
            if cell:
                word |= 1 << column
        encoded.append(format(word, "x"))
    return encoded


def exhaustive_cases() -> list[dict[str, object]]:
    """Every margin pair on the small dimensions, with both oracles agreeing.

    The verdicts are a compact `0`/`1` string in odometer order: the row-degree
    vector is the outer counter and the column-degree vector the inner one, and
    within each vector the *last* coordinate varies fastest (the order of
    `itertools.product`).  The Rust parity test re-enumerates in the same order.
    """
    cases: list[dict[str, object]] = []
    for row_count in range(1, 4):
        for column_count in range(1, 4):
            verdicts = []
            for rows, columns in all_margin_pairs(row_count, column_count):
                criterion = gale_ryser_liftable(rows, columns)
                if criterion != enumerated_liftable(rows, columns):
                    raise AssertionError(f"oracles disagree on {rows} {columns}")
                verdicts.append("1" if criterion else "0")
            cases.append(
                {
                    "rows": row_count,
                    "columns": column_count,
                    "verdicts": "".join(verdicts),
                }
            )
    return cases


def structured_cases() -> list[dict[str, object]]:
    """Larger deterministic cases, including the constructed matrix."""
    shapes = [(18, 29), (12, 100), (7, 7), (5, 64), (5, 65), (33, 4)]
    cases: list[dict[str, object]] = []
    for row_count, column_count in shapes:
        for modulus, threshold in [(7, 3), (11, 4), (3, 1), (5, 4)]:
            rows = [0] * row_count
            columns = [0] * column_count
            for row in range(row_count):
                for column in range(column_count):
                    if (3 * row + 5 * column) % modulus < threshold:
                        rows[row] += 1
                        columns[column] += 1
            matrix = greedy_lift(rows, columns)
            cases.append(
                {
                    "rows": row_count,
                    "columns": column_count,
                    "row_degrees": rows,
                    "column_degrees": columns,
                    "centered_row_degrees": [centered(x, column_count) for x in rows],
                    "centered_column_degrees": [centered(x, row_count) for x in columns],
                    "liftable": matrix is not None,
                    "matrix_rows": hex_rows(matrix),
                }
            )
    return cases


def obstruction_cases() -> list[dict[str, object]]:
    """Deterministic unliftable and boundary cases at larger dimensions."""
    cases: list[dict[str, object]] = []

    rows = [0] * 18
    columns = [0] * 29
    rows[0] = 29
    rows[1] = 29
    columns[0] = 18
    columns[1] = 18
    columns[2] = 18
    for column in range(3, 7):
        columns[column] = 1
    cases.append(("prefix capacity exhausted", rows, columns))

    cases.append(("totals differ", [1, 1, 1] + [0] * 15, [1, 1] + [0] * 27))
    cases.append(("all ones", [29] * 18, [18] * 29))
    cases.append(("empty", [0] * 18, [0] * 29))

    # Rows 0..17 sum to 153; pack that into columns of capacity 18.
    staircase_rows = list(range(18))
    staircase_columns = [0] * 29
    remaining = sum(staircase_rows)
    for column in range(29):
        take = min(18, remaining)
        staircase_columns[column] = take
        remaining -= take
    assert remaining == 0
    cases.append(("staircase rows", staircase_rows, staircase_columns))

    encoded = []
    for name, rows, columns in cases:
        matrix = greedy_lift(rows, columns)
        encoded.append(
            {
                "name": name,
                "rows": len(rows),
                "columns": len(columns),
                "row_degrees": rows,
                "column_degrees": columns,
                "liftable": matrix is not None,
                "matrix_rows": hex_rows(matrix),
            }
        )
    return encoded


def build_fixture() -> dict[str, object]:
    return {
        "schema": SCHEMA,
        "exhaustive": exhaustive_cases(),
        "structured": structured_cases(),
        "obstructions": obstruction_cases(),
    }


def self_check() -> None:
    """Local consistency checks that do not depend on the fixture."""
    for rows, columns in all_margin_pairs(3, 3):
        assert gale_ryser_liftable(rows, columns) == enumerated_liftable(rows, columns)
    for case in structured_cases() + obstruction_cases():
        rows = case["row_degrees"]
        columns = case["column_degrees"]
        matrix = greedy_lift(rows, columns)
        assert (matrix is not None) == case["liftable"]
        assert hex_rows(matrix) == case["matrix_rows"]
        if matrix is None:
            continue
        assert [sum(row) for row in matrix] == rows
        realised = [sum(row[column] for row in matrix) for column in range(len(columns))]
        assert realised == columns
    decoded = decode_centered([centered(3, 29)], 29)
    assert decoded == [3]
    for bad in ([30], [-30], [centered(3, 29) + 1]):
        try:
            decode_centered(bad, 29)
        except ValueError:
            continue
        raise AssertionError(f"expected rejection of {bad}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="verify the committed fixture instead of rewriting it",
    )
    arguments = parser.parse_args()

    self_check()
    fixture = build_fixture()
    serialized = json.dumps(fixture, indent=2, sort_keys=True) + "\n"
    if arguments.check:
        if not FIXTURE.exists():
            print(f"missing fixture {FIXTURE}", file=sys.stderr)
            return 1
        if FIXTURE.read_text(encoding="utf-8") != serialized:
            print(f"fixture {FIXTURE} is stale", file=sys.stderr)
            return 1
        print(f"fixture {FIXTURE} matches the oracle")
        return 0
    FIXTURE.parent.mkdir(parents=True, exist_ok=True)
    FIXTURE.write_text(serialized, encoding="utf-8")
    print(f"wrote {FIXTURE}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
