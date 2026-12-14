#!/usr/bin/env python3
"""Exact Python oracle for phasor moment prefixes, loss gradients and inverses.

For nonnegative integer step lengths b_i with positive total B and independent
uniform phases t_i, the moments of the squared length of the planar walk are

    A_j = E |sum_i b_i exp(i t_i)|^(2j),

integers with A_j <= B^(2j); the normalized moments are A_j / B^(2j). This
module is the independent reference for the Rust kernel. It uses the standard
library only and computes everything twice where it can:

- moments by the one-step recurrence a_j <- sum_k C(j,k)^2 b^(2k) a_(j-k), and
  by direct expansion over compositions on the small cases;
- the fixed-total loss gradient by exact dual numbers through the recurrence,
  never through the series identity the kernel uses;
- the squared-length polynomial prod (t - b_i^2) by direct expansion;
- the logarithmic multipliers C_j = (j!)^2 [z^j] log(sum z^k / (k!)^2) by
  exact rational series arithmetic, and by their integer recurrence.

Usage from the ergodis root:

    python3 -I python/phasor_moments_oracle.py            # regenerate
    python3 -I python/phasor_moments_oracle.py --check    # verify in place
"""

from __future__ import annotations

import argparse
import itertools
import json
import sys
from fractions import Fraction
from math import comb, factorial, gcd
from pathlib import Path

PYTHON_ROOT = Path(__file__).resolve().parent
ROOT = PYTHON_ROOT.parent
FIXTURE = ROOT / "tests" / "fixtures" / "phasor_moment_cases.json"
SCHEMA = "phasor-moment-cases-v2"
MULTIPLIER_COUNT = 40


def moments_by_recurrence(steps: list[int], order: int) -> list[int]:
    """A_0..A_order by adding one step at a time."""
    row = [1] + [0] * order
    for b in steps:
        square = b * b
        row = [
            sum(comb(j, k) ** 2 * square**k * row[j - k] for k in range(j + 1))
            for j in range(order + 1)
        ]
    return row


def moments_by_expansion(steps: list[int], order: int) -> list[int]:
    """A_0..A_order as sums of squared multinomials over compositions."""
    out = []
    for j in range(order + 1):
        total = 0
        for parts in itertools.product(range(j + 1), repeat=len(steps)):
            if sum(parts) != j:
                continue
            multinomial = factorial(j)
            weight = 1
            for k, b in zip(parts, steps):
                multinomial //= factorial(k)
                weight *= b ** (2 * k)
            total += multinomial**2 * weight
        out.append(total)
    return out


def moment_derivatives(steps: list[int], order: int, index: int) -> list[int]:
    """d A_j / d b_index for every j, by exact dual numbers."""
    row = [(1, 0)] + [(0, 0)] * order
    for position, b in enumerate(steps):
        derivative_of_b = 1 if position == index else 0
        new_row = []
        for j in range(order + 1):
            value = 0
            slope = 0
            for k in range(j + 1):
                c = comb(j, k) ** 2
                power = b ** (2 * k)
                power_slope = 2 * k * b ** (2 * k - 1) * derivative_of_b if k else 0
                a, da = row[j - k]
                value += c * power * a
                slope += c * (power_slope * a + power * da)
            new_row.append((value, slope))
        row = new_row
    return [slope for _, slope in row]


def fixed_total_gradient(steps: list[int], order: int, loss: list[int]) -> list[int]:
    """Gradient of sum_j loss_j B^(2(order-j)) A_j with B held fixed."""
    total = sum(steps)
    gradient = []
    for index in range(len(steps)):
        slopes = moment_derivatives(steps, order, index)
        gradient.append(
            sum(loss[j] * total ** (2 * (order - j)) * slopes[j] for j in range(order + 1))
        )
    return gradient


def squared_length_polynomial(steps: list[int]) -> list[int]:
    """Coefficients of prod (t - b_i^2), lowest degree first."""
    poly = [1]
    for b in steps:
        root = b * b
        shifted = [0] + poly
        poly = [shifted[k] - root * (poly[k] if k < len(poly) else 0) for k in range(len(shifted))]
    return poly


def multipliers_by_series(count: int) -> list[int]:
    """C_1..C_count from the rational series log U."""
    u = [Fraction(1, factorial(k) ** 2) for k in range(count + 1)]
    log = [Fraction(0)] * (count + 1)
    # log U from U' = U (log U)', coefficient by coefficient.
    for n in range(1, count + 1):
        acc = n * u[n]
        for k in range(1, n):
            acc -= k * log[k] * u[n - k]
        log[n] = acc / n
    out = []
    for j in range(1, count + 1):
        value = log[j] * factorial(j) ** 2
        assert value.denominator == 1
        out.append(int(value))
    return out


def multipliers_by_recurrence(count: int) -> list[int]:
    """C_j = 1 - sum_(k<j) C(j-1,k-1) C(j,k) C_k, all integers."""
    out: list[int] = []
    for j in range(1, count + 1):
        out.append(1 - sum(comb(j - 1, k - 1) * comb(j, k) * out[k - 1] for k in range(1, j)))
    return out


def reduced(numerator: int, denominator: int) -> list[str]:
    divisor = gcd(numerator, denominator)
    return [str(numerator // divisor), str(denominator // divisor)]


def case(name: str, steps: list[int], order: int, loss: list[int], scale: int) -> dict[str, object]:
    total = sum(steps)
    assert total > 0 and min(steps) >= 0
    moments = moments_by_recurrence(steps, order)
    if len(steps) <= 4 and order <= 8:
        assert moments == moments_by_expansion(steps, order), name
    assert order == 0 or moments[1] == sum(b * b for b in steps)
    assert all(0 <= a <= total ** (2 * j) for j, a in enumerate(moments))
    assert moments == moments_by_recurrence(sorted(steps, reverse=True), order), name
    assert moments_by_recurrence([3 * b for b in steps], order) == [
        9**j * a for j, a in enumerate(moments)
    ], name
    assert len(loss) == order + 1 and scale > 0
    scaled_loss = [c * total ** (2 * (order - j)) for j, c in enumerate(loss)]
    value = sum(c * a for c, a in zip(scaled_loss, moments))
    gradient = fixed_total_gradient(steps, order, loss)
    # A_j is homogeneous of degree 2j in the steps.
    assert sum(b * g for b, g in zip(steps, gradient)) == sum(
        2 * j * c * a for j, (c, a) in enumerate(zip(scaled_loss, moments))
    ), name
    projected = [g * total - sum(b * h for b, h in zip(steps, gradient)) for g in gradient]
    entry: dict[str, object] = {
        "name": name,
        "steps": [str(b) for b in steps],
        "order": order,
        "moments": [str(a) for a in moments],
        "reduced": [reduced(a, total ** (2 * j)) for j, a in enumerate(moments)],
        "loss": [str(c) for c in loss],
        "loss_scale": str(scale),
        "loss_value": str(value),
        "loss_denominator": str(scale * total ** (2 * order)),
        "gradient": [str(g) for g in gradient],
        "gradient_denominator": str(scale * total ** max(2 * order - 1, 0)),
        "projected_gradient": [str(g) for g in projected],
        "projected_denominator": str(scale * total ** (2 * order + 1)),
    }
    if order >= len(steps):
        entry["polynomial"] = [str(c) for c in squared_length_polynomial(steps)]
    return entry


def centered(residue: int, modulus: int) -> int:
    return residue - modulus if 2 * residue > modulus else residue


def alternating(order: int) -> list[int]:
    return [(-1) ** j * (j + 1) for j in range(order + 1)]


def build_fixture() -> dict[str, object]:
    multipliers = multipliers_by_series(MULTIPLIER_COUNT)
    assert multipliers == multipliers_by_recurrence(MULTIPLIER_COUNT)
    assert multipliers[3] == -33
    assert all(c != 0 and abs(c) <= factorial(j + 1) ** 2 for j, c in enumerate(multipliers))
    cases = [
        # Gradient fixtures of the exact-transform handoff.
        case("constant", [2, 3], 0, [-9], 7),
        case("unit-total", [1], 4, [2, -1, 0, -3, 1], 5),
        case("zero-and-repeated", [0, 2, 2], 4, [4, -3, 1, 0, -2], 3),
        case("mixed-sign-gradient", [1, 3], 2, [0, -2, 1], 2),
        case("p-divides-B", [1, 2], 2, [3, 0, -2], 5),
        case("zero-loss", [2, 1, 4], 3, [0, 0, 0, 0], 1),
        case("large-signed-loss", [2, 5, 1], 3, [0, 10**12, -(10**12), 7], 11),
        case("denominator", [1, 10], 5, [1, -1, 2, 0, -3, 1], 7),
        case("single-step", [2], 2, [0, 0, 1], 1),
        # Inverse fixtures of the exact-transform handoff.
        case("unit", [1], 1, alternating(1), 1),
        case("equal", [2, 2, 2], 3, alternating(3), 1),
        case("repeated", [3, 3, 6, 9], 6, [-1, 2, -3, 4, -5, 6, -7], 13),
        case("accidental", [1, 2, 3, 5], 7, [1, 0, -2, 0, 3, 0, -4, 1], 1),
        case("nearly-equal", [9999, 10000, 10001], 5, [0, 3, -1, 4, -1, 5], 11),
        # Further shapes.
        case("four-equal", [5, 5, 5, 5], 6, [1, -1, 2, -3, 1, 0, 1], 7),
        case("prime-total", [1, 12], 5, [0, 0, 0, 0, 0, 1], 1),
        case("wide-steps", [2**40 + 15, 3, 2**33], 4, [7, -7, 7, -7, 7], 5),
        case("longer-order", [1, 1, 2, 3, 5, 8, 13, 21], 12, alternating(12), 17),
        case("five-distinct", [1, 2, 4, 6, 7], 6, [1, 1, 1, 1, 1, 1, 1], 1),
    ]
    # Every ordered pair of steps below 4 with a positive total.
    for first, second in itertools.product(range(4), repeat=2):
        if first + second:
            for order in range(5):
                cases.append(case(f"box-{first}-{second}-{order}", [first, second], order, alternating(order), 3))
    by_name = {entry["name"]: entry for entry in cases}
    assert len(by_name) == len(cases)
    # The gradient of m_2 at the single step 2 is 4 b^3 = 32, above the
    # largest moment 16: modulo 27 its centered lift would be 5.
    assert by_name["single-step"]["gradient"] == ["32"]
    assert by_name["single-step"]["moments"][-1] == "16"
    assert centered(32 % 27, 27) == 5
    mixed = [int(g) for g in by_name["mixed-sign-gradient"]["gradient"]]
    assert min(mixed) < 0 < max(mixed)
    # Total 11 is prime and divides no A_j, so every m_j keeps 11^(2j).
    for j, (_, denominator) in enumerate(by_name["denominator"]["reduced"]):
        assert int(by_name["denominator"]["moments"][j]) % 11 == comb(2 * j, j) % 11 != 0
        assert int(denominator) == 11 ** (2 * j)
    return {
        "schema": SCHEMA,
        "multipliers": [str(c) for c in multipliers],
        "cases": cases,
    }


def render(fixture: dict[str, object]) -> str:
    """One line per case, so the fixture diffs by case."""
    head = {key: value for key, value in fixture.items() if key != "cases"}
    lines = [json.dumps(entry, sort_keys=True) for entry in fixture["cases"]]
    body = json.dumps(head, sort_keys=True)[:-1]
    return body + ', "cases": [\n' + ",\n".join(lines) + "\n]}\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="verify the fixture in place")
    arguments = parser.parse_args()
    text = render(build_fixture())
    if arguments.check:
        if FIXTURE.read_text() != text:
            print(f"{FIXTURE} is stale; rerun without --check", file=sys.stderr)
            return 1
        print(f"{FIXTURE} is current")
        return 0
    FIXTURE.write_text(text)
    print(f"wrote {FIXTURE}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
