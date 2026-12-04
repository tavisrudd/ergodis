"""Check that the public BB runner imports its helpers without a solver."""

from __future__ import annotations

import contextlib
import importlib
import inspect
import io
import sys
import types
import unittest
from pathlib import Path
from unittest import mock


PYTHON = Path(__file__).resolve().parents[1] / "python"


@contextlib.contextmanager
def import_runner_with_stubs():
    class SolverForbiddenModule(types.ModuleType):
        def __getattr__(self, name):
            if name.startswith("__"):
                raise AttributeError(name)
            raise AssertionError(f"unexpected Gurobi access: {name}")

    gurobipy = SolverForbiddenModule("gurobipy")
    gurobipy.GRB = types.SimpleNamespace(OPTIMAL=2)
    gurobipy.gurobi = types.SimpleNamespace(version=lambda: "stub")
    bposd = types.ModuleType("bposd")
    css = types.ModuleType("bposd.css")
    css.css_code = lambda *args: None
    bposd.css = css
    stubs = {
        "numpy": types.ModuleType("numpy"),
        "gurobipy": gurobipy,
        "bposd": bposd,
        "bposd.css": css,
    }
    module_names = ("run_bb_gurobi", "run_gurobi", "export_bb_native")
    with mock.patch.dict(sys.modules, stubs):
        previous = {name: sys.modules.pop(name, None) for name in module_names}
        sys.path.insert(0, str(PYTHON))
        try:
            yield (
                importlib.import_module("run_bb_gurobi"),
                importlib.import_module("run_gurobi"),
            )
        finally:
            sys.path.remove(str(PYTHON))
            for name in module_names:
                sys.modules.pop(name, None)
            for name, module in previous.items():
                if module is not None:
                    sys.modules[name] = module


class PublicBbRunnerImportTest(unittest.TestCase):
    def test_imports_public_helpers_and_help_without_solver(self):
        with import_runner_with_stubs() as (runner, helpers):
            self.assertEqual(
                {
                    runner.JsonlSink.__module__,
                    runner.model_global.__module__,
                    runner.sha256_file.__module__,
                    runner.solve.__module__,
                },
                {"run_gurobi"},
            )

            inspect.signature(runner.JsonlSink).bind(Path("result.jsonl"))
            inspect.signature(runner.sha256_file).bind(Path("input.json"))
            inspect.signature(runner.model_global).bind(
                object(), object(), None, "cascaded"
            )
            inspect.signature(runner.solve).bind(
                object(),
                object(),
                object(),
                object(),
                Path("solver.log"),
                300.0,
                1,
                1,
                0.0,
                anchor=None,
            )
            self.assertIs(runner.JsonlSink, helpers.JsonlSink)
            self.assertIs(runner.model_global, helpers.model_global)
            self.assertIs(runner.sha256_file, helpers.sha256_file)
            self.assertIs(runner.solve, helpers.solve)

            with mock.patch.object(sys, "argv", ["run_bb_gurobi.py", "--help"]):
                with contextlib.redirect_stdout(io.StringIO()) as output:
                    with self.assertRaises(SystemExit) as exit_error:
                        runner.main()
            self.assertEqual(exit_error.exception.code, 0)
            self.assertIn("--physical-parity-encoding", output.getvalue())


if __name__ == "__main__":
    unittest.main()
