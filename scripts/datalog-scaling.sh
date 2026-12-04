#!/usr/bin/env bash
# Replay the Datalog scaling comparison end to end.
#
# Builds the Ergodis whole-process driver under the core flake's pinned
# toolchain, once without and once with the `parallel` feature; takes Soufflé,
# DuckDB, GNU time and the C compiler for the lower-bound search from the
# nixpkgs revision the core flake locks; downloads the TypeDB release archive
# named below and checks its SHA-256 (TypeDB is not in nixpkgs; its binaries
# load the C++ runtime from the same nixpkgs revision); writes
# each instance's facts from the browser examples' generators with Node; runs
# every ladder size with each multi-threaded engine at one thread and at every
# count of THREAD_COUNTS; and writes evidence/EVIDENCE_STEM.json, its raw
# transcript, and the pages' derived summary wasm/www/datalog-scaling.json.
#
# usage: datalog-scaling.sh [--ladder 'blast-core:4000,64000;access:1,30']
#          [--typedb-probe SPEC]
# environment: ROUNDS (7), LARGE_ROUNDS (5), CHECK_ROUNDS (3), CPU (3),
#   CPU_ORDER (0,...,11), THREAD_COUNTS (2,4,8,12), TIMEOUT_S (300),
#   TYPEDB_ROUNDS (3), TYPEDB_TIMEOUT_S (300), NO_TYPEDB (unset; set to leave
#   TypeDB out), EVIDENCE_STEM (datalog-scaling; a dated stem keeps earlier
#   evidence in place)
set -euo pipefail

script_dir=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=lib.sh
. "$script_dir/lib.sh"

root=$(cd "$script_dir/.." && pwd)
cache_root=$(ergodis_cache_root)
mkdir -p "$cache_root"

extra=()
while (( $# )); do
  case $1 in
    --ladder) extra+=(--ladder "${2:?--ladder needs a value}"); shift 2 ;;
    --typedb-probe) extra+=(--typedb-probe "${2:?--typedb-probe needs a value}"); shift 2 ;;
    *) echo "datalog-scaling.sh: unknown argument: $1" >&2; exit 2 ;;
  esac
done

nixpkgs_rev=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["nodes"]["nixpkgs"]["locked"]["rev"])' "$root/nix/flake.lock")
nixpkgs="github:NixOS/nixpkgs/$nixpkgs_rev"
store() { nix build --no-link --print-out-paths "$nixpkgs#$1" | tail -n 1; }
souffle_out=$(store souffle)
duckdb_out=$(store duckdb)
gcc_out=$(store gcc)
node_out=$(store nodejs)
gnu_time="$(store time)/bin/time"

work=$(mktemp -d "$cache_root/datalog-scaling-XXXXXX")
mkdir -p "$work/bin"
# Both builds write the same example path, so each is copied out before the
# other replaces it.
driver_out=$(ergodis_bin "$root" release examples/datalog_process)
for variant in single parallel; do
  features=()
  [[ $variant == parallel ]] && features=(--features parallel)
  ( cd "$root" && nix develop "path:$root/nix" --no-warn-dirty --command \
      cargo build --release -p ergodis-rules --example datalog_process "${features[@]}" )
  if [[ ! -x $driver_out ]]; then
    echo "datalog-scaling.sh: expected executable not found: $driver_out" >&2
    exit 1
  fi
  cp "$driver_out" "$work/bin/datalog_process-$variant"
done

typedb=()
if [[ -z ${NO_TYPEDB:-} ]]; then
  typedb_version=3.13.6
  typedb_name="typedb-all-linux-x86_64-$typedb_version"
  typedb_url="https://repo.typedb.com/public/public-release/raw/names/typedb-all-linux-x86_64/versions/$typedb_version/$typedb_name.tar.gz"
  typedb_sha256=3411c72ad5e38d85dd4663b8620d3198bbd38e69e83fdcc0a08cbee57fea8913
  mkdir "$work/typedb"
  curl -sSLf -o "$work/typedb/$typedb_name.tar.gz" "$typedb_url"
  echo "$typedb_sha256  $work/typedb/$typedb_name.tar.gz" | sha256sum -c --quiet
  tar -xzf "$work/typedb/$typedb_name.tar.gz" -C "$work/typedb"
  typedb=(--typedb-home "$work/typedb/$typedb_name"
          --typedb-lib "$(store stdenv.cc.cc.lib)/lib"
          --typedb-version "$typedb_version" --typedb-archive "$typedb_url"
          --typedb-sha256 "$typedb_sha256"
          --typedb-rounds "${TYPEDB_ROUNDS:-3}" --typedb-timeout "${TYPEDB_TIMEOUT_S:-300}")
fi

python3 "$script_dir/datalog_scaling_run.py" \
  --ergodis "$work/bin/datalog_process-single" \
  --ergodis-parallel "$work/bin/datalog_process-parallel" \
  --souffle "$souffle_out/bin/souffle" \
  --souffle-version "$(nix eval --raw "$nixpkgs#souffle.version")" \
  --duckdb "$duckdb_out/bin/duckdb" \
  --duckdb-version "$(nix eval --raw "$nixpkgs#duckdb.version")" \
  --cc "$gcc_out/bin/gcc" \
  --node "$node_out/bin/node" \
  --gnu-time "$gnu_time" \
  --nixpkgs-rev "$nixpkgs_rev" \
  --programs "$root/benches/datalog-scaling" \
  --facts-script "$script_dir/datalog_scaling_facts.mjs" \
  --work "$work" \
  --output "$root/evidence/${EVIDENCE_STEM:-datalog-scaling}.json" \
  --raw-jsonl "$root/evidence/${EVIDENCE_STEM:-datalog-scaling}.raw.jsonl" \
  --page-output "$root/wasm/www/datalog-scaling.json" \
  --rounds "${ROUNDS:-7}" \
  --large-rounds "${LARGE_ROUNDS:-5}" \
  --check-rounds "${CHECK_ROUNDS:-3}" \
  --cpu "${CPU:-3}" \
  --cpu-order "${CPU_ORDER:-0,1,2,3,4,5,6,7,8,9,10,11}" \
  --thread-counts "${THREAD_COUNTS:-2,4,8,12}" \
  --timeout "${TIMEOUT_S:-300}" \
  "${typedb[@]}" "${extra[@]}"

echo "datalog-scaling.sh: fact and output files remain under $work" >&2
