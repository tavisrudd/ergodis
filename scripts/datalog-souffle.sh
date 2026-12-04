#!/usr/bin/env bash
# Replay the Datalog comparison against Soufflé end to end.
#
# Builds the Ergodis whole-process driver under the core flake's pinned
# toolchain, takes Soufflé (and the C++ compiler its `souffle -o` uses) from
# the nixpkgs revision the core flake locks, runs every scenario with the
# paired-round protocol, and rewrites evidence/datalog-souffle.json and its
# raw transcript. It then runs the recursive-minimum capability probe and
# rewrites evidence/datalog-souffle-recursive-min.json.
#
# With --threads, it instead also builds the driver with the `parallel`
# feature and runs the threaded protocol on the same scenarios: Ergodis and
# Soufflé at each of THREAD_COUNTS, checked against the inputs and output
# digests of evidence/datalog-souffle.json, with Z3's one-thread results taken
# from evidence/datalog-z3-legacy.json. It writes evidence/<OUTPUT_STEM>.json
# and its raw transcript and leaves the one-thread cohort's files unchanged.
#
# usage: datalog-souffle.sh [--threads] [--scenarios closure-sparse:4096,...]
# environment: ROUNDS (7; 9 with --threads), CHECK_ROUNDS (3), CPU (3),
#   TIMEOUT_S (600; 300 with --threads, the Z3 cohort's), THREAD_COUNTS
#   (1,2,4,8,12), CPU_ORDER (0,...,11), OUTPUT_STEM (<date>-datalog-threads)
set -euo pipefail

script_dir=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=lib.sh
. "$script_dir/lib.sh"

root=$(cd "$script_dir/.." && pwd)
cache_root=$(ergodis_cache_root)
mkdir -p "$cache_root"

scenarios=()
threads=
while (( $# )); do
  case $1 in
    --threads) threads=1; shift ;;
    --scenarios) scenarios=(--scenarios "${2:?--scenarios needs a value}"); shift 2 ;;
    *) echo "datalog-souffle.sh: unknown argument: $1" >&2; exit 2 ;;
  esac
done

nixpkgs_rev=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["nodes"]["nixpkgs"]["locked"]["rev"])' "$root/nix/flake.lock")
nixpkgs="github:NixOS/nixpkgs/$nixpkgs_rev"
souffle_out=$(nix build --no-link --print-out-paths "$nixpkgs#souffle")
souffle_version=$(nix eval --raw "$nixpkgs#souffle.version")
gnu_time="$(nix build --no-link --print-out-paths "$nixpkgs#time")/bin/time"

( cd "$root" && nix develop "path:$root/nix" --no-warn-dirty --command \
    cargo build --release -p ergodis-rules --example datalog_process )
driver=$(ergodis_bin "$root" release examples/datalog_process)
if [[ ! -x $driver ]]; then
  echo "datalog-souffle.sh: expected executable not found: $driver" >&2
  exit 1
fi

work=$(mktemp -d "$cache_root/datalog-souffle-XXXXXX")

if [[ -n $threads ]]; then
  # Both builds write the same example path, so each is copied out before the
  # other replaces it.
  mkdir -p "$work/bin"
  cp "$driver" "$work/bin/datalog_process-single"
  ( cd "$root" && nix develop "path:$root/nix" --no-warn-dirty --command \
      cargo build --release -p ergodis-rules --example datalog_process --features parallel )
  cp "$driver" "$work/bin/datalog_process-parallel"
  stem=${OUTPUT_STEM:-$(date +%F)-datalog-threads}
  python3 "$script_dir/datalog_souffle_run.py" \
    --thread-counts "${THREAD_COUNTS:-1,2,4,8,12}" \
    --cpu-order "${CPU_ORDER:-0,1,2,3,4,5,6,7,8,9,10,11}" \
    --ergodis "$work/bin/datalog_process-single" \
    --ergodis-parallel "$work/bin/datalog_process-parallel" \
    --souffle "$souffle_out/bin/souffle" \
    --souffle-version "$souffle_version" \
    --gnu-time "$gnu_time" \
    --nixpkgs-rev "$nixpkgs_rev" \
    --programs "$root/benches/datalog-souffle" \
    --reference "$root/evidence/datalog-souffle.json" \
    --z3-reference "$root/evidence/datalog-z3-legacy.json" \
    --work "$work" \
    --output "$root/evidence/$stem.json" \
    --raw-jsonl "$root/evidence/$stem.raw.jsonl" \
    --rounds "${ROUNDS:-9}" \
    --cpu "${CPU:-3}" \
    --timeout "${TIMEOUT_S:-300}" \
    "${scenarios[@]}"
  echo "datalog-souffle.sh: fact and output files remain under $work" >&2
  exit 0
fi

python3 "$script_dir/datalog_souffle_run.py" \
  --ergodis "$driver" \
  --souffle "$souffle_out/bin/souffle" \
  --souffle-version "$souffle_version" \
  --gnu-time "$gnu_time" \
  --nixpkgs-rev "$nixpkgs_rev" \
  --programs "$root/benches/datalog-souffle" \
  --work "$work" \
  --output "$root/evidence/datalog-souffle.json" \
  --raw-jsonl "$root/evidence/datalog-souffle.raw.jsonl" \
  --rounds "${ROUNDS:-7}" \
  --check-rounds "${CHECK_ROUNDS:-3}" \
  --cpu "${CPU:-3}" \
  --timeout "${TIMEOUT_S:-600}" \
  "${scenarios[@]}"

python3 "$script_dir/datalog_souffle_probe.py" \
  --ergodis "$driver" \
  --souffle "$souffle_out/bin/souffle" \
  --souffle-version "$souffle_version" \
  --nixpkgs-rev "$nixpkgs_rev" \
  --gnu-time "$gnu_time" \
  --programs "$root/benches/datalog-souffle" \
  --work "$work" \
  --output "$root/evidence/datalog-souffle-recursive-min.json" \
  --cpu "${CPU:-3}"

echo "datalog-souffle.sh: fact and output files remain under $work" >&2
