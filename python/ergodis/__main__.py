"""Run the bundled `ergodis` command with the arguments given."""

from __future__ import annotations

import os
import subprocess
import sys

from ._binary import ErgodisNotFoundError, executable


def main() -> int:
    try:
        command = [executable("ergodis", "ERGODIS_BIN"), *sys.argv[1:]]
    except ErgodisNotFoundError as error:
        print(f"ergodis: {error}", file=sys.stderr)
        return 127
    if os.name == "posix":
        os.execv(command[0], command)
    return subprocess.run(command, check=False).returncode


if __name__ == "__main__":
    sys.exit(main())
