#!/usr/bin/env python3
"""Replay scheduling partition certificates using original option identifiers."""
import argparse
import json
from pathlib import Path


def verify(source, record):
    families, capacities = source["families"], source["capacities"]
    assignment = record["assignment"]
    selected, totals = set(), [0] * len(capacities)
    for choice in assignment:
        d, o = choice["demand"], choice["option"]
        assert d not in selected and 0 <= d < len(families)
        assert 0 <= o < len(families[d])
        selected.add(d)
        totals = [total + load for total, load in zip(totals, families[d][o])]
    assert all(total <= capacity for total, capacity in zip(totals, capacities))
    assert record["answer"] == len(assignment)
    nodes = record["records"]
    assert nodes and len(nodes) == record["partition_nodes"]
    states, children = [], [set() for _ in nodes]
    for index, node in enumerate(nodes):
        if index == 0:
            assert node["parent"] == 2**32 - 1 and node["side"] == 0
            allowed = [set(range(len(options))) for options in families]
            residual, fixed = capacities[:], 0
        else:
            parent, side = node["parent"], node["side"]
            assert 0 <= parent < index and side in (1, 2)
            branch = nodes[parent]
            assert branch["kind"] == 1 and side not in children[parent]
            children[parent].add(side)
            previous, residual, fixed = states[parent]
            allowed = [options.copy() for options in previous]
            d, o = branch["demand"], branch["option"]
            assert 0 <= d < len(families) and o in allowed[d]
            if side == 1:
                allowed[d].clear()
                residual = [capacity - load for capacity, load in zip(residual, families[d][o])]
                fixed += 1
            else:
                allowed[d].remove(o)
                residual = residual[:]
        states.append((allowed, residual, fixed))
        if node["kind"] == 1:
            d, o = node["demand"], node["option"]
            assert all(capacity >= 0 for capacity in residual)
            assert 0 <= d < len(families) and o in allowed[d]
        elif node["kind"] == 3:
            assert any(capacity < 0 for capacity in residual)
        else:
            assert node["kind"] == 2 and all(capacity >= 0 for capacity in residual)
            prices = node["prices"]
            assert len(prices) == 8 and all(type(price) is int and price >= 0 for price in prices)
            assert not any(prices[len(capacities):])
            assert sum(prices) <= (2**63 - 1 - 4096 * 4096) // (2**32 - 1)
            numerator = sum(capacity * price for capacity, price in zip(residual, prices))
            for d, options in enumerate(allowed):
                numerator += max([0] + [4096 - sum(load * price for load, price in zip(families[d][o], prices)) for o in options])
            assert fixed + numerator // 4096 <= len(assignment)
    assert all(coverage == ({1, 2} if node["kind"] == 1 else set()) for node, coverage in zip(nodes, children))
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("certificate", type=Path)
    args = parser.parse_args()
    assert verify(json.loads(args.source.read_text()), json.loads(args.certificate.read_text()))
    print("accepted original-source partition and assignment")


if __name__ == "__main__":
    main()
