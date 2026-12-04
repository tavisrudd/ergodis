#!/usr/bin/env python3
"""Replay the Wasm prototype fixture with the independent Python oracle."""

from __future__ import annotations

import json
import sys
from pathlib import Path

ERGODIS = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ERGODIS / "python"))

from recovery_algorithms.costs import (  # noqa: E402
    CostTable,
    RecoveryWitness,
    compose_cost_table_with_witnesses,
)
from recovery_algorithms.finite import flatten  # noqa: E402

FIXTURE = ERGODIS / "wasm" / "tests" / "fixtures" / "composition_parity.json"


def main() -> None:
    zero = ((0,),)
    one = ((1,),)
    witnesses = {
        (0,): RecoveryWitness(zero, 0),
        (1,): RecoveryWitness(one, 1),
    }
    inner = CostTable(
        2,
        1,
        1,
        {(0,): 0, (1,): 1},
        witnesses=witnesses,
    )
    cases = json.loads(FIXTURE.read_text())
    for case in cases:
        composed = compose_cost_table_with_witnesses((one,) * case["blocks"], inner)
        query = ((case["query"],),)
        witness = composed.witness_for(query)
        assert witness is not None
        observed = {
            "cost": composed.get(query),
            "local_labels": [list(flatten(label)) for label in witness.local_labels],
            "transitions": composed.transitions,
        }
        expected = {key: case[key] for key in observed}
        if observed != expected:
            raise AssertionError(f"Python parity mismatch: {observed} != {expected}")
    print(f"python-parity: passed ({len(cases)} exact cost/witness/work cases)")


if __name__ == "__main__":
    main()
