#!/usr/bin/env python3
"""Check exact fractional primal/dual witnesses against scheduling inputs."""
import argparse
from fractions import Fraction
import json

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('instances')
parser.add_argument('witnesses')
args = parser.parse_args()
with open(args.instances) as stream:
    instances = {row['row']: row for row in json.load(stream)}
with open(args.witnesses) as stream:
    rows = json.load(stream)['rows']
for name, witness in rows.items():
    source = instances[name]
    capacities, families = source['capacities'], source['families']
    loads = [Fraction(0)] * len(capacities)
    served = [Fraction(0)] * len(families)
    seen = set()
    for choice in witness['primal']:
        demand, option = choice['demand'], choice['option']
        assert (demand, option) not in seen
        seen.add((demand, option))
        assert 0 <= demand < len(families) and 0 <= option < len(families[demand])
        weight = Fraction(choice['weight'])
        assert weight >= 0
        served[demand] += weight
        for resource, load in enumerate(families[demand][option]):
            loads[resource] += weight * load
    assert all(value <= 1 for value in served)
    assert all(load <= capacity for load, capacity in zip(loads, capacities))
    prices = list(map(Fraction, witness['resource_dual']))
    slacks = list(map(Fraction, witness['demand_dual']))
    assert len(prices) == len(capacities) and len(slacks) == len(families)
    assert all(price >= 0 for price in prices + slacks)
    for demand, options in enumerate(families):
        assert all(slacks[demand] + sum(load * price for load, price in zip(option, prices)) >= 1 for option in options)
    objective = Fraction(witness['lp_optimum'])
    assert sum(served) == objective == sum(capacity * price for capacity, price in zip(capacities, prices)) + sum(slacks)
    assert witness['lp_floor'] == objective.numerator // objective.denominator
    print(name, objective, 'exact primal/dual agreement')
