#!/usr/bin/env bash
# Build native ports against the same solver releases as the Python controls.
set -euo pipefail
script_dir=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$script_dir/.." && pwd)
if [[ -z ${IN_NIX_SHELL:-} ]]; then
  exec nix develop "path:$root/nix" --no-warn-dirty -c "$0" "$@"
fi
if [[ $# != 3 ]]; then
  echo 'usage: build-subset-schedule-controls.sh BUILD_DIR ORTOOLS_ROOT Z3_PACKAGE_ROOT' >&2
  echo 'OR-Tools: official or-tools_amd64_debian-12_cpp_v9.14.6206.tar.gz release archive' >&2
  exit 2
fi
work=$1
ortools=$2
z3=$3
mkdir -p "$work"
common=(-std=c++17 -O3 -DNDEBUG -Wall -Wextra -Werror)
# OR_PROTO_DLL is required by the release archive's imported CMake target.
# Treat third-party headers as system headers; warnings in our sources remain errors.
mapfile -t absl < <(find "$ortools/lib" -maxdepth 1 -name 'libabsl*.so' -print | sort)
g++ "${common[@]}" -DOR_PROTO_DLL= -isystem "$ortools/include" \
  "$root/benches/subset_schedule_cpsat.cpp" -L "$ortools/lib" \
  "-Wl,-rpath,$ortools/lib" -Wl,--disable-new-dtags -lortools -lprotobuf \
  "${absl[@]}" -o "$work/subset_schedule_cpsat"
# Nix may inject a placeholder output directory into executable RPATHs.
# Keep the explicit wheel path and the compiler's toolchain paths only.
z3_ldflags=$(python3 - <<'PYFLAGS'
import os,shlex
flags=shlex.split(os.environ.get('NIX_LDFLAGS',''))
kept=[]
i=0
while i < len(flags):
    if flags[i] == '-rpath' and i+1 < len(flags) and flags[i+1].endswith('/outputs/out/lib'):
        i+=2
    else:
        kept.append(flags[i]); i+=1
print(' '.join(kept))
PYFLAGS
)
NIX_LDFLAGS="$z3_ldflags" g++ "${common[@]}" -I "$z3/include" "$root/benches/subset_schedule_z3.cpp" \
  -L "$z3/lib" "-Wl,-rpath,$z3/lib" -Wl,--disable-new-dtags -lz3 -o "$work/subset_schedule_z3"
python3 - "$work" "$root" "$ortools" "$z3" <<'PY'
import hashlib,json,re,subprocess,sys
from pathlib import Path
work,root,ortools,z3=map(Path,sys.argv[1:])
def digest(p):return hashlib.sha256(p.read_bytes()).hexdigest()
for solver,version,flags in [('cpsat','9.14.6206',['-DOR_PROTO_DLL=','-isystem ORTOOLS/include','-Wl,--disable-new-dtags']),('z3','4.16.0',['-Wl,--disable-new-dtags'])]:
    name='subset_schedule_'+solver
    binary=work/name
    linked={}
    listing=subprocess.check_output(['ldd',str(binary)],text=True)
    if 'not found' in listing:raise RuntimeError(listing)
    for line in listing.splitlines():
        match=re.search(r'(?:=>\s+)?(/\S+)\s+\(',line)
        if match:
            path=Path(match[1]); linked[path.name]=digest(path)
    value={'compiler':subprocess.check_output(['g++','--version'],text=True).splitlines()[0],
           'flags':['-std=c++17','-O3','-DNDEBUG','-Wall','-Wextra','-Werror']+flags,
           'link_flags':(['-L ORTOOLS/lib','-Wl,-rpath,ORTOOLS/lib','-lortools','-lprotobuf','ORTOOLS/lib/libabsl*.so'] if solver == 'cpsat' else ['-I Z3/include','-L Z3/lib','-Wl,-rpath,Z3/lib','-lz3']),
           'version':version,'binary_sha256':digest(binary),
           'sources':{p:digest(root/p) for p in ['benches/'+name+'.cpp','benches/subset_schedule_common.hpp']},
           'build_script_sha256':digest(root/'scripts/build-subset-schedule-controls.sh'),
           'flake_lock_sha256':digest(root/'nix/flake.lock'), 'libraries_sha256':linked,
           'recipe':'scripts/build-subset-schedule-controls.sh BUILD_DIR ORTOOLS_ROOT Z3_PACKAGE_ROOT',
           'ortools_acquisition':'https://github.com/google/or-tools/releases/download/v9.14/or-tools_amd64_debian-12_cpp_v9.14.6206.tar.gz',
           'z3_acquisition':'uv pip install z3-solver==4.16.0.0'}
    archive=ortools.parent/'ortools.tar.gz'
    if archive.exists():value['ortools_archive_sha256']=digest(archive)
    (work/(name+'.build.json')).write_text(json.dumps(value,indent=2,sort_keys=True)+'\n')
PY
