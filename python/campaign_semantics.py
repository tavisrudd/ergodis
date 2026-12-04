"""Independent transition model for the bounded campaign command language."""

from __future__ import annotations

import argparse
import copy
import json
from pathlib import Path
from typing import Any

from admission_semantics import evaluate as evaluate_admission

ROOT = Path(__file__).resolve().parent.parent
FIXTURE = ROOT / "crates" / "session" / "tests" / "fixtures" / "campaign_semantics.json"


def problem(target: list[int], labels: list[dict[str, Any]] | None = None) -> dict[str, Any]:
    return {
        "inner_rows": 1,
        "inner_cols": 1,
        "output_rows": 2,
        "labels": labels or [{"values": [0], "cost": 0}, {"values": [1], "cost": 1}],
        "blocks": [[1, 0], [0, 1]],
        "target": target,
    }


def candidate(value: int) -> dict[str, Any]:
    origin = {"kind": "Human", "parents": [], "generator": [7] * 32, "run": [9] * 32}
    return {
        "parameters": {"coordinate": 0, "value": value},
        "theorem_origin": origin,
        "parameter_origin": copy.deepcopy(origin),
    }


def spec(target: list[int], mode: str = "ProofGenerating", *, max_check_assignments: int = 16) -> dict[str, Any]:
    return {
        "schema": 1,
        "problem": problem(target),
        "initial_candidate": candidate(0),
        "mode": mode,
        "limits": {
            "max_events": 128,
            "max_check_assignments": max_check_assignments,
            "max_check_cell_updates": 10000,
            "max_executions": 128,
        },
    }


def facts(state: dict[str, Any]) -> dict[str, Any]:
    document = {
        "document": {
            "schema": 1,
            "problem": state["spec"]["problem"],
            "candidate": state["candidate"],
            "validation": "Check",
            "mode": state["spec"]["mode"],
        }
    }
    return evaluate_admission(document)


def checker_work(state: dict[str, Any]) -> tuple[int, int]:
    raw = state["spec"]["problem"]
    labels = {tuple(item["values"]) for item in raw["labels"]}
    blocks = len(raw["blocks"])
    assignments = len(labels) ** blocks
    target_cells = len(raw["target"])
    inner_rows = raw["inner_rows"]
    cells = len(labels) * blocks * target_cells * (inner_rows + 2)
    cells += assignments * target_cells * (blocks + 2) + target_cells
    return assignments, cells


def snapshot(state: dict[str, Any]) -> dict[str, Any]:
    if state["admitted"]:
        evidence = "Admitted"
    elif state["refuted"]:
        evidence = "Refuted"
    else:
        evidence = "Unchecked"
    return {
        "candidate_revision": state["revision"],
        "phase": state["phase"],
        "evidence": evidence,
        "result": copy.deepcopy(state["result"]),
        "spent_assignments": state["spent_assignments"],
        "spent_cell_updates": state["spent_cell_updates"],
        "executions": state["executions"],
    }


def model(specification: dict[str, Any], commands: list[dict[str, Any]]) -> list[dict[str, Any]]:
    state = {"spec": copy.deepcopy(specification), "candidate": copy.deepcopy(specification["initial_candidate"]), "revision": 0, "phase": "Active", "admitted": False, "refuted": False, "result": None, "spent_assignments": 0, "spent_cell_updates": 0, "executions": 0}
    outcomes = []
    for command in commands:
        name = command["command"]
        outcome: dict[str, Any] = {"outcome": None}
        if name == "Cancel":
            state["phase"] = "Cancelled"
            outcome["outcome"] = "Cancelled"
        elif name == "Resume":
            state["phase"] = "Active"
            outcome["outcome"] = "Resumed"
        elif state["phase"] == "Cancelled":
            outcome["outcome"] = "Paused"
        elif name == "Propose":
            state["candidate"] = copy.deepcopy(command["candidate"])
            state["revision"] += 1
            state["admitted"] = False
            state["refuted"] = False
            state["phase"] = "Active"
            state["result"] = None
            outcome["outcome"] = "Proposed"
        elif name == "Check":
            budget = command["budget"]
            remaining_a = state["spec"]["limits"]["max_check_assignments"] - state["spent_assignments"]
            remaining_c = state["spec"]["limits"]["max_check_cell_updates"] - state["spent_cell_updates"]
            if budget["max_assignments"] > remaining_a or budget["max_cell_updates"] > remaining_c:
                outcome["outcome"] = "BudgetExhausted"
            else:
                required, required_cells = checker_work(state)
                if budget["max_assignments"] < required or budget["max_cell_updates"] < required_cells:
                    state["spent_assignments"] += budget["max_assignments"]
                    state["spent_cell_updates"] += budget["max_cell_updates"]
                    outcome["outcome"] = "CheckIncomplete"
                else:
                    state["spent_assignments"] += budget["max_assignments"]
                    state["spent_cell_updates"] += budget["max_cell_updates"]
                    result = facts(state)
                    if result["valid_restriction"]:
                        state["admitted"] = True
                        state["refuted"] = False
                        outcome["outcome"] = "Admitted"
                    else:
                        state["admitted"] = False
                        state["refuted"] = True
                        outcome["outcome"] = "Refuted"
        elif name == "Execute":
            if state["spec"]["mode"] == "ProofGenerating" and not state["admitted"]:
                outcome["outcome"] = "MissingAdmission"
            elif state["executions"] >= state["spec"]["limits"]["max_executions"]:
                outcome["outcome"] = "BudgetExhausted"
            else:
                state["executions"] += 1
                result = facts(state)
                outcome["outcome"] = "Executed"
                outcome["coverage"] = "CompleteFiniteProblem" if state["admitted"] else "RestrictedOnly"
                outcome["cost"] = result["restricted_cost"]
                state["result"] = {"candidate_revision": state["revision"], "coverage": outcome["coverage"], "cost": outcome["cost"]}
        else:
            outcome["outcome"] = "Err"
        outcome.update(snapshot(state))
        outcomes.append(outcome)
    return outcomes


def corpus() -> dict[str, Any]:
    valid = spec([0, 0])
    invalid = spec([1, 0])
    heuristic = spec([1, 0], "Heuristic")
    return {
        "schema": "ergodis-campaign-semantics-v1",
        "cases": [
            {"name": "admit_execute_revision", "spec": valid, "commands": [{"command": "Propose", "candidate": candidate(0)}, {"command": "Check", "budget": {"max_assignments": 4, "max_cell_updates": 100}}, {"command": "Execute"}, {"command": "Propose", "candidate": candidate(1)}, {"command": "Execute"}]},
            {"name": "refutation", "spec": invalid, "commands": [{"command": "Check", "budget": {"max_assignments": 4, "max_cell_updates": 100}}, {"command": "Execute"}]},
            {"name": "unchecked_heuristic", "spec": heuristic, "commands": [{"command": "Execute"}]},
            {"name": "cancel_resume", "spec": valid, "commands": [{"command": "Cancel"}, {"command": "Check", "budget": {"max_assignments": 4, "max_cell_updates": 100}}, {"command": "Resume"}, {"command": "Check", "budget": {"max_assignments": 4, "max_cell_updates": 100}}]},
            {"name": "incomplete_then_aggregate_budget", "spec": spec([0, 0], max_check_assignments=4), "commands": [{"command": "Check", "budget": {"max_assignments": 1, "max_cell_updates": 1}}, {"command": "Check", "budget": {"max_assignments": 4, "max_cell_updates": 4}}]},
            {"name": "admitted_then_incomplete_preserves_evidence", "spec": spec([0, 0], max_check_assignments=8), "commands": [{"command": "Check", "budget": {"max_assignments": 4, "max_cell_updates": 100}}, {"command": "Check", "budget": {"max_assignments": 4, "max_cell_updates": 1}}]},
            {"name": "heuristic_result_survives_check", "spec": spec([0, 0], "Heuristic"), "commands": [{"command": "Execute"}, {"command": "Check", "budget": {"max_assignments": 4, "max_cell_updates": 100}}, {"command": "Execute"}]},
            {"name": "cancel_after_check_resume_execute", "spec": valid, "commands": [{"command": "Check", "budget": {"max_assignments": 4, "max_cell_updates": 100}}, {"command": "Cancel"}, {"command": "Execute"}, {"command": "Resume"}, {"command": "Execute"}]},
            {"name": "resume_does_not_reset_budget", "spec": spec([0, 0], max_check_assignments=4), "commands": [{"command": "Check", "budget": {"max_assignments": 4, "max_cell_updates": 100}}, {"command": "Cancel"}, {"command": "Resume"}, {"command": "Check", "budget": {"max_assignments": 1, "max_cell_updates": 1}}]},
            {"name": "paused_propose_is_atomic", "spec": valid, "commands": [{"command": "Cancel"}, {"command": "Propose", "candidate": candidate(1)}, {"command": "Resume"}, {"command": "Execute"}]},
        ],
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    value = corpus()
    for case in value["cases"]:
        case["expected"] = model(case["spec"], case["commands"])
    encoded = json.dumps(value, indent=2, sort_keys=True) + "\n"
    if args.check:
        if not FIXTURE.exists() or FIXTURE.read_text(encoding="utf-8") != encoded:
            raise SystemExit(f"fixture {FIXTURE} is stale")
        print(f"campaign semantics fixture matches ({len(value['cases'])} cases)")
    else:
        FIXTURE.write_text(encoded, encoding="utf-8")
        print(f"wrote {FIXTURE}")


if __name__ == "__main__":
    main()
