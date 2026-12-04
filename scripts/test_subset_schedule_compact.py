"""Functional byte and completion checks; no solver or operation clock runs."""
import io
import unittest

from subset_schedule_compact import publish
from subset_schedule_comparison import describe_clock


class CompactAnswers(unittest.TestCase):
    def test_literal_bytes_match_the_native_control_format(self):
        source = {"kind": "scheduler", "families": [[], []]}
        data, record = publish(source, True, 1, [{"demand": 0, "option": 1}], 1, 1, [(1, 1), (2, 0)])
        self.assertEqual(data.hex(), "0100000001000000030000000100000001000000010000000100000002000000000000000100000001000000010000000200000000000000")
        self.assertEqual(record["compact_bytes"], 56)
        self.assertEqual(record["clock"], "compact-output-v1")

    def test_refused_write_and_flush_cannot_stop_the_operation(self):
        for failure in (None, "write", "flush"):
            events = ["prepare", "start", "solve"]

            class Sink(io.BytesIO):
                def write(self, data):
                    events.append("write")
                    return 0 if failure == "write" else super().write(data[:2])

                def flush(self):
                    events.append("flush")
                    if failure == "flush":
                        raise OSError("flush refused")

            def operation():
                publish({"kind": "subset_sum"}, True, 0, [], 0, 0, sink=Sink())
                events.append("stop")
                events.append("convert")

            if failure:
                with self.assertRaises(OSError):
                    operation()
                self.assertNotIn("stop", events)
            else:
                operation()
                self.assertEqual(events[-3:], ["flush", "stop", "convert"])

    def test_historical_labels_keep_their_recorded_contract(self):
        source = {"kind": "scheduler"}
        old = describe_clock(source, "ergodis", {"route": "partition-bound"})
        self.assertEqual(old["id"], "E-P")
        self.assertIn("complete JSON value-tree construction", old["description"])
        for clock, expected in [("dense-output-v1", "E-DENSE"), ("compact-output-v1", "C-COMPACT")]:
            label = describe_clock(source, "ergodis", {"clock": clock, "result_format": "test.le.v1"})
            self.assertEqual(label["id"], expected)
            self.assertIn("successful flush", label["description"])
            self.assertEqual(label["result_format"], "test.le.v1")


if __name__ == "__main__":
    unittest.main()
