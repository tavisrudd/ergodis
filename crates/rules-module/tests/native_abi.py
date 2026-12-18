"""Exercise the compiled C ABI and retain a native certificate for WASM parity."""
import ctypes as c
import json
import pathlib
import struct
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
RULE_TESTS = HERE.parent.parent / "rules" / "tests"
library = c.CDLL(sys.argv[1])
CREATE = c.CFUNCTYPE(c.c_void_p, c.c_uint32)
INVOKE = c.CFUNCTYPE(c.c_uint32, c.c_void_p, c.c_uint32, c.c_uint64,
                    c.c_void_p, c.c_uint32, c.c_void_p, c.c_uint32, c.POINTER(c.c_uint32))
DESTROY = c.CFUNCTYPE(None, c.c_void_p)


class Api(c.Structure):
    _fields_ = [("abi", c.c_uint32), ("size", c.c_uint32),
                ("create", CREATE), ("invoke", INVOKE), ("destroy", DESTROY)]


library.ergodis_module_v1.restype = c.POINTER(Api)
api = library.ergodis_module_v1().contents
assert api.abi == 1 and api.size == c.sizeof(Api)
assert not api.create(0)


def call(context, op, handle=0, data=b"", capacity=65536, status=0):
    source = c.create_string_buffer(data)
    output = c.create_string_buffer(max(1, capacity))
    written = c.c_uint32(999)
    result = api.invoke(context, op, handle, source, len(data), output, capacity, c.byref(written))
    assert result == status, (op, result, status)
    assert written.value <= capacity and (result == 0 or written.value == 0)
    return output.raw[:written.value]


LIMIT = 2**32 - 1
program = json.loads((RULE_TESTS / "distance.json").read_text())
cases = json.loads(subprocess.check_output([sys.executable, str(RULE_TESTS / "oracle.py")]))
baseline = None
baseline_bytes = None
for index, case in enumerate([None] + cases):
    source = dict(program)
    if case:
        source.update(domain=case["n"], facts=case["facts"])
    context = api.create(index + 1)
    try:
        descriptor = json.loads(call(context, 0))
        assert descriptor["schema"] == source["schema"]
        payload = json.dumps(source).encode()
        call(context, 1, data=payload, capacity=7, status=3)
        plan = struct.unpack("<Q", call(context, 1, data=payload, capacity=8))[0]
        workspace = struct.unpack("<Q", call(context, 2, plan, capacity=8))[0]
        expected = case["distances"] if case else [0, 3, 2, 6]
        if any(d is not None and d >= LIMIT for d in expected):
            # A path costs more than a certificate can say.
            call(context, 3, workspace, struct.pack("<I", 1), status=1)
            continue
        call(context, 3, workspace, struct.pack("<I", 1), capacity=1, status=3)
        encoded = call(context, 3, workspace, struct.pack("<I", 1))
        certificate = json.loads(encoded)
        assert json.loads(call(context, 3, workspace, struct.pack("<I", 2) + encoded))["verified"]
        expected = [LIMIT if d is None else d for d in expected]
        start = source["domain"] ** 2
        assert certificate["values"][start:start + source["domain"]] == expected
        forged = dict(certificate, values=certificate["values"].copy())
        forged["values"][start] ^= 1
        call(context, 3, workspace, struct.pack("<I", 2) + json.dumps(forged).encode(), status=1)
        forged = dict(certificate, source_id=certificate["source_id"].copy())
        forged["source_id"][0] ^= 1
        call(context, 3, workspace, struct.pack("<I", 2) + json.dumps(forged).encode(), status=1)
        call(context, 3, workspace ^ (1 << 32), struct.pack("<I", 1), status=2)
        call(context, 4, plan, status=5)
        call(context, 4, workspace)
        call(context, 3, workspace, struct.pack("<I", 1), status=2)
        call(context, 4, plan)
        call(context, 2, plan, status=2)
        if case is None:
            baseline = certificate
            baseline_bytes = encoded
    finally:
        api.destroy(context)
# The Boolean carrier through the same selectors: certificate and support
# certificate formats follow the declared semiring, and a min-plus-labelled
# certificate for a Boolean source is rejected.
boolean = json.loads((RULE_TESTS / "closure.json").read_text())
context = api.create(0x1000)
try:
    descriptor = json.loads(call(context, 0))
    formats = descriptor["semirings"][boolean["semiring"]]
    payload = json.dumps(boolean).encode()
    plan = struct.unpack("<Q", call(context, 1, data=payload, capacity=8))[0]
    workspace = struct.unpack("<Q", call(context, 2, plan, capacity=8))[0]
    encoded = call(context, 3, workspace, struct.pack("<I", 1))
    certificate = json.loads(encoded)
    assert certificate["schema"] == formats["certificate"]
    assert set(certificate["values"]) <= {0, 1}
    start = boolean["domain"] ** 2
    reached = [(x, y) for x in range(boolean["domain"]) for y in range(boolean["domain"])
               if certificate["values"][start + x * boolean["domain"] + y]]
    assert reached == [(0, 1), (0, 2), (0, 3)] + [(x, y) for x in (1, 2, 3) for y in (1, 2, 3)]
    assert json.loads(call(context, 3, workspace, struct.pack("<I", 2) + encoded))["verified"]
    support = call(context, 3, workspace, struct.pack("<I", 3))
    assert json.loads(support)["schema"] == formats["support"]
    assert json.loads(call(context, 3, workspace, struct.pack("<I", 4) + support))["verified"]
    forged = dict(certificate, values=certificate["values"].copy())
    forged["values"][start] ^= 1
    call(context, 3, workspace, struct.pack("<I", 2) + json.dumps(forged).encode(), status=1)
    forged = dict(certificate, schema="finite-min-plus-certificate.v1")
    call(context, 3, workspace, struct.pack("<I", 2) + json.dumps(forged).encode(), status=1)
    boolean_case = dict(certificate=certificate, certificate_json=encoded.decode())
finally:
    api.destroy(context)
pathlib.Path(sys.argv[2]).write_text(json.dumps(dict(certificate=baseline, certificate_json=baseline_bytes.decode(), cases=cases, boolean=boolean_case)))
if len(sys.argv) > 3:
    pathlib.Path(sys.argv[3]).write_bytes(baseline_bytes + b"\n")
print("native C ABI: 129 min-plus programs, one Boolean closure, independent oracle, source/claim/handle/capacity lifecycle gates passed")
