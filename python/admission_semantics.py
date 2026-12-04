"""Independent finite semantics for the bounded GF(2) coordinate pilot.

This deliberately does not import Ergodis or mirror its checker.  It evaluates
the mathematical Cartesian product directly and emits a compact replayable
fixture for tests and review.
"""

from __future__ import annotations

import argparse
import itertools
import json
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
FIXTURE = ROOT / "tests" / "fixtures" / "admission_semantics.json"


def mat(rows: int, cols: int, data: list[int]) -> dict[str, Any]:
    return {"rows": rows, "cols": cols, "data": data}


def xor_product(block: dict[str, Any], label: dict[str, Any]) -> list[int]:
    result: list[int] = []
    for row in range(block["rows"]):
        for col in range(label["cols"]):
            value = 0
            for inner in range(block["cols"]):
                value ^= block["data"][row * block["cols"] + inner] & label["data"][inner * label["cols"] + col]
            result.append(value)
    return result


def evaluate(case: dict[str, Any]) -> dict[str, Any]:
    document = case["document"]
    problem = document["problem"]
    validate_document(document)
    blocks = [matrices(rows, problem["inner_rows"]) for rows in problem["blocks"]]
    canonical: dict[tuple[int, ...], int] = {}
    for item in problem["labels"]:
        key = tuple(item["values"])
        canonical[key] = min(item["cost"], canonical.get(key, item["cost"]))
    labels = [{"matrix": mat(problem["inner_rows"], problem["inner_cols"], list(values)), "cost": cost} for values, cost in sorted(canonical.items())]
    target = problem["target"]
    coordinate = document["candidate"]["parameters"]["coordinate"]
    value = document["candidate"]["parameters"]["value"]
    feasible: list[tuple[tuple[int, ...], int]] = []
    for choices in itertools.product(range(len(labels)), repeat=len(blocks)):
        output = [0] * len(target)
        cost = 0
        for block, choice in zip(blocks, choices):
            contribution = xor_product(block, labels[choice]["matrix"])
            output = [left ^ right for left, right in zip(output, contribution)]
            cost += labels[choice]["cost"]
        if output == target:
            feasible.append((choices, cost))

    counterexample = None
    for choices, _cost in feasible:
        if any(labels[choice]["matrix"]["data"][coordinate] != value for choice in choices):
            counterexample = {
                "choices": list(choices),
                "rejected_block": next(
                    index
                    for index, choice in enumerate(choices)
                    if labels[choice]["matrix"]["data"][coordinate] != value
                ),
            }
            break
    optimum = min((cost for _choices, cost in feasible), default=None)
    witness = None
    if optimum is not None:
        witness = list(min(choices for choices, cost in feasible if cost == optimum))
    coverage = "restricted_only" if document["validation"] == "Skip" else ("complete_finite_problem" if counterexample is None else "refuted")
    return {
        "coverage": coverage,
        "feasible_count": len(feasible),
        "valid_restriction": counterexample is None,
        "counterexample": counterexample,
        "retained_labels": sum(label["matrix"]["data"][coordinate] == value for label in labels),
        "full_cost": optimum,
        "restricted_cost": min(
            (cost for choices, cost in feasible if all(labels[choice]["matrix"]["data"][coordinate] == value for choice in choices)),
            default=None,
        ),
        "witness_choices": witness,
    }


def matrices(rows: list[int], cols: int) -> dict[str, Any]:
    return mat(len(rows) // cols, cols, rows)


def validate_document(document: dict[str, Any]) -> None:
    problem = document["problem"]
    inner_rows = problem["inner_rows"]
    inner_cols = problem["inner_cols"]
    output_rows = problem["output_rows"]
    if document["schema"] != 1 or document["validation"] not in {"Check", "Skip"}:
        raise ValueError("unsupported document schema or validation mode")
    if any(type(dimension) is not int or not 1 <= dimension <= 64
           for dimension in (inner_rows, inner_cols, output_rows)):
        raise ValueError("dimension range")
    if inner_rows * inner_cols > 64 or output_rows * inner_cols > 64:
        raise ValueError("cell bound")
    if not 1 <= len(problem["labels"]) <= 64 or not 1 <= len(problem["blocks"]) <= 8:
        raise ValueError("label or block bound")
    parameters = document["candidate"]["parameters"]
    if not 0 <= parameters["coordinate"] < inner_rows * inner_cols or parameters["value"] not in {0, 1}:
        raise ValueError("coordinate parameter")
    if document["mode"] not in {"ProofGenerating", "Heuristic"} or (
        document["mode"] == "ProofGenerating" and document["validation"] == "Skip"
    ):
        raise ValueError("mode and validation")
    if len(problem["target"]) != output_rows * inner_cols:
        raise ValueError("target shape")
    for value in problem["target"]:
        if value not in {0, 1}:
            raise ValueError("target field")
    seen: set[tuple[int, ...]] = set()
    for label in problem["labels"]:
        values = tuple(label["values"])
        if len(values) != inner_rows * inner_cols or any(value not in {0, 1} for value in values):
            raise ValueError("label shape or field")
        if not 0 <= label["cost"] <= 0xFFFFFFFF:
            raise ValueError("label cost")
        seen.add(values)
    if len(seen) ** len(problem["blocks"]) > 65536:
        raise ValueError("assignment bound")
    if any(len(block) != output_rows * inner_rows or any(value not in {0, 1} for value in block) for block in problem["blocks"]):
        raise ValueError("block shape or field")
    minimum_costs: dict[tuple[int, ...], int] = {}
    for label in problem["labels"]:
        key = tuple(label["values"])
        minimum_costs[key] = min(label["cost"], minimum_costs.get(key, label["cost"]))
    max_cost = max(minimum_costs.values())
    if max_cost * len(problem["blocks"]) > 0xFFFFFFFF:
        raise ValueError("cost overflow")


def base_case(name: str, blocks: list[dict[str, Any]], labels: list[dict[str, Any]], target: dict[str, Any], coordinate: int, value: int, *, mode: str = "ProofGenerating", validation: str = "Check") -> dict[str, Any]:
    document = {
        "schema": 1,
        "problem": {
            "inner_rows": labels[0]["matrix"]["rows"],
            "inner_cols": labels[0]["matrix"]["cols"],
            "output_rows": target["rows"],
            "labels": [{"values": label["matrix"]["data"], "cost": label["cost"]} for label in labels],
            "blocks": [block["data"] for block in blocks],
            "target": target["data"],
        },
        "candidate": {
            "parameters": {"coordinate": coordinate, "value": value},
            "theorem_origin": {"kind": "Human", "parents": [], "generator": [7] * 32, "run": [9] * 32},
            "parameter_origin": {"kind": "Human", "parents": [], "generator": [7] * 32, "run": [9] * 32},
        },
        "mode": mode,
        "validation": validation,
        "budget": {"max_assignments": 65536, "max_cell_updates": 4294967295},
    }
    case = {"name": name, "document": document}
    case["expected"] = evaluate(case)
    return case


def cases() -> list[dict[str, Any]]:
    zero = {"matrix": mat(1, 1, [0]), "cost": 0}
    one = {"matrix": mat(1, 1, [1]), "cost": 1}
    selectors = [mat(2, 1, [1, 0]), mat(2, 1, [0, 1])]
    return [
        base_case("valid_disjoint", selectors, [zero, one], mat(2, 1, [0, 0]), 0, 0),
        base_case("refuted_training_fit", selectors, [zero, one], mat(2, 1, [1, 0]), 0, 0),
        base_case("vacuous_unsat", selectors, [{"matrix": mat(1, 1, [1]), "cost": 1}], mat(2, 1, [0, 0]), 0, 0),
        base_case("cancellation", [selectors[0], selectors[0]], [zero, one], mat(2, 1, [0, 0]), 0, 0),
        base_case(
            "multicolumn_row_major",
            [mat(2, 2, [1, 0, 0, 1])],
            [
                {"matrix": mat(2, 2, [0, 0, 0, 0]), "cost": 0},
                {"matrix": mat(2, 2, [1, 0, 0, 1]), "cost": 1},
            ],
            mat(2, 2, [0, 0, 0, 0]),
            0,
            0,
        ),
        base_case(
            "rectangular_two_row_label",
            [mat(1, 2, [1, 0])],
            [
                {"matrix": mat(2, 1, [0, 0]), "cost": 0},
                {"matrix": mat(2, 1, [0, 1]), "cost": 0},
            ],
            mat(1, 1, [0]),
            0,
            0,
        ),
        base_case(
            "equal_cost_tie",
            [mat(1, 2, [1, 0])],
            [
                {"matrix": mat(2, 2, [0, 0, 0, 0]), "cost": 0},
                {"matrix": mat(2, 2, [0, 0, 1, 0]), "cost": 0},
            ],
            mat(1, 2, [0, 0]),
            0,
            0,
        ),
        base_case("duplicate_labels_min_cost", [mat(1, 1, [1]), mat(1, 1, [1])], [{"matrix": mat(1, 1, [0]), "cost": 0xFFFFFFFF}, {"matrix": mat(1, 1, [0]), "cost": 3}], mat(1, 1, [0]), 0, 0),
        base_case("bounded_high_cost", [mat(1, 1, [1])], [{"matrix": mat(1, 1, [0]), "cost": 4_000_000_000}], mat(1, 1, [0]), 0, 0),
        base_case("skip_heuristic_unsound", selectors, [zero, one], mat(2, 1, [1, 0]), 0, 0, mode="Heuristic", validation="Skip"),
        base_case("skip_heuristic_sound", selectors, [zero, one], mat(2, 1, [0, 0]), 0, 0, mode="Heuristic", validation="Skip"),
        base_case("check_heuristic_sound", selectors, [zero, one], mat(2, 1, [0, 0]), 0, 0, mode="Heuristic", validation="Check"),
    ]


def fixture() -> dict[str, Any]:
    return {"schema": "ergodis-admission-semantics-v1", "cases": cases()}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    generated = fixture()
    malformed = json.loads(json.dumps(generated["cases"][0]))
    malformed["document"]["problem"]["blocks"][0].pop()
    try:
        evaluate(malformed)
    except ValueError:
        pass
    else:
        raise SystemExit("shape self-test unexpectedly accepted malformed block")
    encoded = json.dumps(generated, indent=2, sort_keys=True) + "\n"
    if args.check:
        if not FIXTURE.exists() or FIXTURE.read_text(encoding="utf-8") != encoded:
            raise SystemExit(f"fixture {FIXTURE} is stale")
        print(f"admission semantics fixture matches ({len(cases())} cases)")
    else:
        FIXTURE.write_text(encoded, encoding="utf-8")
        print(f"wrote {FIXTURE}")


if __name__ == "__main__":
    main()
