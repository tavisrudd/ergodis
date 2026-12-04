"""Small independent mathematical evaluator for Ergodis PlanSpec bytecode.

The evaluator is a reference for bounded fixture inputs.  It does not import
the Rust VM and intentionally uses ordinary Python integers and a simple
postfix stack, so compiler admission and mathematical evaluation stay distinct.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
FIXTURE = ROOT / "tests" / "fixtures" / "plan_semantics.json"
I64_MIN = -(1 << 63)
I64_MAX = (1 << 63) - 1


def operation(name: str, **fields: Any) -> dict[str, Any]:
    result = {"op": name}
    result.update(fields)
    return result


def trunc_div(left: int, right: int) -> int:
    if right == 0 or (left == I64_MIN and right == -1):
        raise ValueError("invalid integer division in plan")
    quotient = abs(left) // abs(right)
    return -quotient if (left < 0) != (right < 0) else quotient


def checked(value: int) -> int:
    if value < I64_MIN or value > I64_MAX:
        raise ValueError("arithmetic overflow in plan")
    return value


def evaluate(program: list[dict[str, Any]], row: list[int], scope: dict[str, Any] | None = None) -> int:
    if scope is not None:
        index = int(scope["field"][1:])
        value = row[index]
        if not 0 <= value < 64 or ((scope["mask"] >> value) & 1) == 0:
            return 0
    stack: list[int] = []
    for op in program:
        name = op["op"]
        if name == "field":
            stack.append(row[op["index"]])
        elif name == "const":
            stack.append(op["value"])
        elif name == "bool":
            stack.append(int(op["value"]))
        elif name == "not":
            stack.append(int(stack.pop() == 0))
        elif name == "abs":
            value = stack.pop()
            if value == I64_MIN:
                raise ValueError("arithmetic overflow in plan")
            stack.append(abs(value))
        elif name == "pop-count":
            stack.append(abs(stack.pop()).bit_count())
        elif name == "parity":
            stack.append(abs(stack.pop()) & 1)
        elif name == "legendre":
            value = stack.pop()
            modulus = op["modulus"]
            residue = value % modulus
            stack.append(0 if residue == 0 else (1 if pow(residue, (modulus - 1) // 2, modulus) == 1 else -1))
        elif name == "select":
            otherwise, then_value, condition = stack.pop(), stack.pop(), stack.pop()
            stack.append(then_value if condition != 0 else otherwise)
        else:
            right = stack.pop()
            left = stack.pop()
            if name == "add":
                stack.append(checked(left + right))
            elif name == "sub":
                stack.append(checked(left - right))
            elif name == "mul":
                stack.append(checked(left * right))
            elif name == "mod":
                if right == 0 or (left == I64_MIN and right == -1):
                    raise ValueError("invalid Euclidean remainder in plan")
                stack.append(left % abs(right))
            elif name == "div":
                stack.append(trunc_div(left, right))
            elif name == "gcd":
                left, right = abs(left), abs(right)
                while right:
                    left, right = right, left % right
                if left > I64_MAX:
                    raise ValueError("gcd does not fit signed plan value")
                stack.append(abs(left))
            elif name == "gaussian-norm":
                left_square = checked(left * left)
                right_square = checked(right * right)
                stack.append(checked(left_square + right_square))
            elif name == "eisenstein-norm":
                left_square = checked(left * left)
                right_square = checked(right * right)
                product = checked(left * right)
                stack.append(checked(checked(left_square - product) + right_square))
            elif name == "min":
                stack.append(min(left, right))
            elif name == "max":
                stack.append(max(left, right))
            elif name in {"eq", "ne", "lt", "le", "gt", "ge"}:
                stack.append(int({"eq": left == right, "ne": left != right, "lt": left < right, "le": left <= right, "gt": left > right, "ge": left >= right}[name]))
            elif name == "and":
                stack.append(int(left != 0 and right != 0))
            elif name == "or":
                stack.append(int(left != 0 or right != 0))
            else:
                raise ValueError(f"unknown operation {name}")
    if len(stack) != 1:
        raise ValueError("invalid final stack depth")
    return stack[0]


def infer_kind(program: list[dict[str, Any]]) -> str:
    stack: list[str] = []
    for op in program:
        name = op["op"]
        if name in {"field", "const"}:
            stack.append("int")
        elif name == "bool":
            stack.append("bool")
        elif name in {"not", "abs", "pop-count", "parity", "legendre"}:
            if not stack or stack.pop() != ("bool" if name == "not" else "int"):
                raise ValueError("invalid plan type")
            stack.append("bool" if name == "not" else "int")
        elif name == "select":
            if len(stack) < 3:
                raise ValueError("invalid plan stack")
            otherwise, then_value, condition = stack.pop(), stack.pop(), stack.pop()
            if condition != "bool" or then_value != otherwise:
                raise ValueError("invalid plan type")
            stack.append(then_value)
        else:
            if len(stack) < 2:
                raise ValueError("invalid plan stack")
            right, left = stack.pop(), stack.pop()
            if name in {"eq", "ne", "lt", "le", "gt", "ge", "and", "or"}:
                if right != left or (name in {"lt", "le", "gt", "ge"} and left != "int") or (name in {"and", "or"} and left != "bool"):
                    raise ValueError("invalid plan type")
                stack.append("bool")
            else:
                if right != "int" or left != "int":
                    raise ValueError("invalid plan type")
                stack.append("int")
    if len(stack) != 1:
        raise ValueError("invalid final stack depth")
    return stack[0]


def cases() -> list[dict[str, Any]]:
    return [
        {"name": "all_unary_and_bool", "row": [-9, 10], "program": [operation("field", index=0), operation("abs"), operation("pop-count"), operation("const", value=3), operation("eq"), operation("not"), operation("bool", value=True), operation("and") ]},
        {"name": "signed_arithmetic", "row": [-7, 3], "program": [operation("field", index=0), operation("field", index=1), operation("add"), operation("const", value=2), operation("mul")]},
        {"name": "signed_subtraction", "row": [-7, 3], "program": [operation("field", index=0), operation("field", index=1), operation("sub")]},
        {"name": "euclidean_mod", "row": [-7, 3], "program": [operation("field", index=0), operation("field", index=1), operation("mod")]},
        {"name": "truncating_division", "row": [-7, 3], "program": [operation("field", index=0), operation("field", index=1), operation("div")]},
        {"name": "gcd_and_norms", "row": [-6, 4], "program": [operation("field", index=0), operation("field", index=1), operation("gcd"), operation("field", index=0), operation("field", index=1), operation("gaussian-norm"), operation("add")]},
        {"name": "eisenstein_norm", "row": [2, -3], "program": [operation("field", index=0), operation("field", index=1), operation("eisenstein-norm")]},
        {"name": "parity", "row": [-9], "program": [operation("field", index=0), operation("parity")]},
        {"name": "comparisons_and_logic", "row": [4, 7], "program": [operation("field", index=0), operation("field", index=1), operation("lt"), operation("field", index=0), operation("const", value=4), operation("eq"), operation("or")]},
        {"name": "all_comparisons", "row": [4, 7], "program": [operation("field", index=0), operation("field", index=1), operation("ne"), operation("field", index=0), operation("field", index=1), operation("le"), operation("and"), operation("field", index=0), operation("field", index=1), operation("gt"), operation("and"), operation("field", index=0), operation("field", index=1), operation("ge"), operation("and")]},
        {"name": "min_max", "row": [4, 7], "program": [operation("field", index=0), operation("field", index=1), operation("min"), operation("const", value=2), operation("max")]},
        {"name": "eager_select", "row": [], "program": [operation("bool", value=False), operation("const", value=11), operation("const", value=22), operation("select")]},
        {"name": "legendre_prime", "row": [-2], "program": [operation("field", index=0), operation("legendre", modulus=7)]},
        {"name": "boundary_abs", "row": [-9223372036854775808], "program": [operation("field", index=0), operation("abs")]},
        {"name": "division_by_zero", "row": [8], "program": [operation("field", index=0), operation("const", value=0), operation("div")]},
        {"name": "negative_divisor_mod", "row": [-7, -3], "program": [operation("field", index=0), operation("field", index=1), operation("mod")]},
        {"name": "negative_divisor_div", "row": [-7, -3], "program": [operation("field", index=0), operation("field", index=1), operation("div")]},
        {"name": "min_div_negative_one", "row": [I64_MIN], "program": [operation("field", index=0), operation("const", value=-1), operation("div")]},
        {"name": "min_mod_negative_one", "row": [I64_MIN], "program": [operation("field", index=0), operation("const", value=-1), operation("mod")]},
        {"name": "min_abs", "row": [I64_MIN], "program": [operation("field", index=0), operation("abs")]},
        {"name": "min_gcd", "row": [I64_MIN], "program": [operation("field", index=0), operation("const", value=0), operation("gcd")]},
        {"name": "mul_overflow", "row": [I64_MAX], "program": [operation("field", index=0), operation("const", value=2), operation("mul")]},
        {"name": "add_overflow", "row": [I64_MAX], "program": [operation("field", index=0), operation("const", value=1), operation("add")]},
        {"name": "sub_overflow", "row": [I64_MIN], "program": [operation("field", index=0), operation("const", value=1), operation("sub")]},
        {"name": "norm_intermediate_overflow", "row": [I64_MAX, 1], "program": [operation("field", index=0), operation("field", index=1), operation("gaussian-norm")]},
        {"name": "eager_discarded_select_error", "row": [], "program": [operation("bool", value=False), operation("const", value=1), operation("const", value=0), operation("div"), operation("const", value=22), operation("select")]},
        {"name": "eisenstein_final_fits_but_square_overflows", "row": [3_100_000_000, 1_550_000_000], "program": [operation("field", index=0), operation("field", index=1), operation("eisenstein-norm")]},
        {"name": "min_popcount", "row": [I64_MIN], "program": [operation("field", index=0), operation("pop-count")]},
        {"name": "min_parity", "row": [I64_MIN], "program": [operation("field", index=0), operation("parity")]},
        {"name": "min_gcd_one", "row": [I64_MIN, 1], "program": [operation("field", index=0), operation("field", index=1), operation("gcd")]},
        {"name": "min_mod_positive", "row": [I64_MIN, 3], "program": [operation("field", index=0), operation("field", index=1), operation("mod")]},
        {"name": "positive_mod_min", "row": [7, I64_MIN], "program": [operation("field", index=0), operation("field", index=1), operation("mod")]},
        {"name": "zero_remainder_divisor", "row": [7, 0], "program": [operation("field", index=0), operation("field", index=1), operation("mod")]},
        {"name": "legendre_zero", "row": [14], "program": [operation("field", index=0), operation("legendre", modulus=7)]},
        {"name": "legendre_residue", "row": [2], "program": [operation("field", index=0), operation("legendre", modulus=7)]},
        {"name": "strict_and_error", "row": [], "program": [operation("bool", value=False), operation("const", value=1), operation("const", value=0), operation("div"), operation("const", value=1), operation("eq"), operation("and")]},
        {"name": "strict_or_error", "row": [], "program": [operation("bool", value=True), operation("const", value=1), operation("const", value=0), operation("div"), operation("const", value=1), operation("eq"), operation("or")]},
        {"name": "scope_negative_suppresses_error", "row": [-1], "scope": {"field": "x0", "mask": 1}, "program": [operation("const", value=1), operation("const", value=0), operation("div")]},
        {"name": "scope_64_suppresses_error", "row": [64], "scope": {"field": "x0", "mask": 1}, "program": [operation("const", value=1), operation("const", value=0), operation("div")]},
        {"name": "scope_inside_exposes_error", "row": [0], "scope": {"field": "x0", "mask": 1}, "program": [operation("const", value=1), operation("const", value=0), operation("div")]},
        {"name": "scope_suppresses_error", "row": [2], "scope": {"field": "x0", "mask": 1}, "program": [operation("const", value=1), operation("const", value=0), operation("div")]},
    ]


def fixture() -> dict[str, Any]:
    output = []
    required_ops = {
        "field", "const", "bool", "add", "sub", "mul", "mod", "div", "gcd",
        "gaussian-norm", "eisenstein-norm", "min", "max", "eq", "ne", "lt",
        "le", "gt", "ge", "and", "or", "not", "abs", "pop-count", "parity",
        "legendre", "select",
    }
    present_ops = {op["op"] for case in cases() for op in case["program"]}
    if present_ops != required_ops:
        raise SystemExit(f"PlanOp coverage mismatch: {sorted(required_ops - present_ops)}")
    for case in cases():
        scope_index = int(case["scope"]["field"][1:]) if "scope" in case else -1
        field_count = max(max((op.get("index", -1) for op in case["program"]), default=-1) + 1, scope_index + 1, len(case["row"]))
        fields = [f"x{index}" for index in range(field_count)]
        plan_program = [
            {"op": "field", "name": f"x{op['index']}"} if op["op"] == "field" else op
            for op in case["program"]
        ]
        try:
            kind = infer_kind(case["program"])
            compile_ok = True
        except ValueError:
            kind = "int"
            compile_ok = False
        plan = {
            "schema": "ergodis-attack-plan-v0",
            "name": case["name"],
            "role": "diagnostic",
            "output": "predicate" if kind == "bool" else "score",
            "program": plan_program,
        }
        if "scope" in case:
            plan["scope"] = case["scope"]
        try:
            expected = {"value": evaluate(case["program"], case["row"], case.get("scope"))}
        except ValueError as error:
            expected = {"error": "evaluation", "detail": str(error)}
        result = {
            "name": case["name"],
            "fields": fields,
            "plan": plan,
            "compile_admitted": compile_ok,
            "rows": [{"values": case["row"], "expected": expected}],
        }
        output.append(result)
    return {"schema": "ergodis-plan-semantics-v1", "cases": output}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    encoded = json.dumps(fixture(), indent=2, sort_keys=True) + "\n"
    if args.check:
        if not FIXTURE.exists() or FIXTURE.read_text(encoding="utf-8") != encoded:
            raise SystemExit(f"fixture {FIXTURE} is stale")
        print(f"plan semantics fixture matches ({len(cases())} cases)")
    else:
        FIXTURE.write_text(encoded, encoding="utf-8")
        print(f"wrote {FIXTURE}")


if __name__ == "__main__":
    main()
