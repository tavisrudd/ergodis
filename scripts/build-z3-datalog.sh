#!/usr/bin/env bash
# Build the native Z3 comparison client with the core's pinned compiler and
# the immutable Z3 wheel. The engine is not a dependency of the Rust library.
set -euo pipefail
script_dir=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$script_dir/.." && pwd)
if [[ -z ${IN_NIX_SHELL:-} ]]; then
  exec nix develop "path:$root/nix" --no-warn-dirty -c "$0" "$@"
fi
# shellcheck source=lib.sh
. "$script_dir/lib.sh"
cache_root=$(ergodis_cache_root)
work=${1:-$cache_root/z3-datalog-client}
mkdir -p "$work"
if [[ ! -x $work/venv/bin/python ]]; then
  uv venv --python 3.12 "$work/venv"
fi
uv pip install --python "$work/venv/bin/python" 'z3-solver==4.16.0.0'
z3_home=$("$work/venv/bin/python" -c 'import pathlib,z3; assert z3.get_version_string() == "4.16.0"; print(pathlib.Path(z3.__file__).parent)')
g++ -std=c++17 -O3 -Wall -Wextra -Werror -I "$z3_home/include" \
  "$root/benches/datalog-scaling/z3.cpp" -L "$z3_home/lib" \
  "-Wl,-rpath,$z3_home/lib" -lz3 -o "$work/z3_datalog"
g++ -std=c++17 -O3 -Wall -Wextra -Werror -I "$z3_home/include" \
  "$root/benches/z3_applications.cpp" -L "$z3_home/lib" \
  "-Wl,-rpath,$z3_home/lib" -lz3 -o "$work/z3_applications"
g++ -std=c++17 -O3 -Wall -Wextra -Werror -I "$z3_home/include" \
  "$root/benches/datalog-souffle/z3_route.cpp" -L "$z3_home/lib" \
  "-Wl,-rpath,$z3_home/lib" -lz3 -o "$work/z3_route"
python3 - "$work" "$z3_home/lib/libz3.so" "$root" <<'PY'
import hashlib,json,subprocess,sys
from pathlib import Path
work,library,root=map(Path,sys.argv[1:])
common={"compiler":subprocess.check_output(["g++","--version"],text=True).splitlines()[0],
       "flags":["-std=c++17","-O3","-Wall","-Wextra","-Werror"],
       "z3_package":"z3-solver==4.16.0.0",
       "library_sha256":hashlib.sha256(library.read_bytes()).hexdigest(),
       "flake_lock_sha256":hashlib.sha256((root/'nix/flake.lock').read_bytes()).hexdigest(),
       "recipe":"scripts/build-z3-datalog.sh <build-directory>"}
for name,relative in [("z3_datalog","benches/datalog-scaling/z3.cpp"),
                      ("z3_applications","benches/z3_applications.cpp"),
                      ("z3_route","benches/datalog-souffle/z3_route.cpp")]:
    binary,source=work/name,root/relative
    value=dict(common,source_sha256=hashlib.sha256(source.read_bytes()).hexdigest(),
               binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest())
    binary.with_suffix('.build.json').write_text(json.dumps(value,indent=2,sort_keys=True)+'\n')
PY
