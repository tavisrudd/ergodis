"""Compact answer publication shared by the Python comparison controls."""
import io
import math
import struct

FORMAT = "subset-schedule-answer.le.v1"


def publish(instance, exact, answer, assignment, lower, upper, checks=(), unknown=False, sink=None):
    if len(assignment) > 4_194_304 or len(checks) > 32:
        raise ValueError("compact answer capacity")
    subset = instance["kind"] == "subset_sum"
    flags = int(exact) | (int(answer is not None) << 1) | (int(unknown) << 2)
    # The objective is an integer cardinality, so floor a finite upper bound.
    if not math.isfinite(upper):
        upper = 1 if subset else len(instance["families"])
    upper = math.floor(upper)
    sink = io.BytesIO() if sink is None else sink

    def write(data):
        data = memoryview(data)
        while data:
            n = sink.write(data)
            if n is None or n <= 0 or n > len(data):
                raise OSError("compact output made no progress")
            data = data[n:]

    write(struct.pack("<3I3i2I", 1, int(not subset), flags, answer or 0, lower, upper, len(assignment), len(checks)))
    for choice in assignment:
        write(struct.pack("<ii", choice if subset else choice["demand"], -1 if subset else choice["option"]))
    for target, status in checks:
        write(struct.pack("<iI", target, status))
    sink.flush()
    return (sink.getvalue() if isinstance(sink, io.BytesIO) else None,
            {"clock": "compact-output-v1", "result_format": FORMAT,
             "compact_bytes": 32 + 8 * (len(assignment) + len(checks))})
