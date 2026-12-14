#!/usr/bin/env bash
# Interleaved timing of the Ergodis phasor moment harness and the FLINT control.
#
# usage: phasor-moments-flint-grid.sh ERGODIS_TIMING FLINT_BUILD_DIR OUT [CPU]
#
# ERGODIS_TIMING is a release build of examples/phasor_timing.rs, made in
# the core checkout with
#   nix develop path:nix -c cargo build --locked --release --example phasor_timing
# (default features), and
# FLINT_BUILD_DIR the output of scripts/build-phasor-moments-flint.sh. Every
# run is serial, pinned to one CPU, at the lowest OOM priority and under a
# 4 GiB memory cap. Each arm runs each cumulative stage at R and 2R rounds,
# alternating arms, so per-round user-space instructions per stage come from
# differences that cancel process start and library loading. Points at
# M = 1024 repeat the cheaper arms three times to show the spread. Every run
# prints digests of its last round's moments (and reduced fractions), which
# the summary compares with the Ergodis run at the same point. Summarize OUT
# with scripts/phasor_moments_flint_summary.py.
set -euo pipefail
if [[ $# -lt 3 ]]; then
  sed -n '4p' "$0" >&2
  exit 2
fi
ergodis=$1 flint=$2 out=$3 cpu=${4:-2}
bits=14
sibling=$(cat "/sys/devices/system/cpu/cpu$cpu/topology/thread_siblings_list")
{
  echo "HOST cpu=$cpu siblings=$sibling governor=$(cat "/sys/devices/system/cpu/cpu$cpu/cpufreq/scaling_governor" 2>/dev/null || echo unknown)"
  echo "HOST model=$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //')"
  echo "HOST kernel=$(uname -r) perf=$(perf --version | awk '{print $3}')"
} >> "$out"
# Jiffies of each sibling CPU, busy and total, from /proc/stat.
cpu_stat() {
  local id
  for id in ${sibling//,/ }; do
    awk -v c="cpu$id" '$1 == c {busy = $2 + $3 + $4 + $7 + $8; total = busy + $5 + $6; print c "=" busy "/" total}' /proc/stat
  done | tr '\n' ' '
}
run() {
  local name=$1 stop=$2 rounds=$3 n=$4 m=$5 line status=0
  shift 5
  line=$(systemd-run --user --scope -q -p MemoryMax=4G choom -n 1000 -- timeout 900 \
    perf stat -x, -e instructions:u,cycles:u -- taskset -c "$cpu" "$@" "$stop" "$n" "$m" "$bits" "$rounds" 2>&1) || status=$?
  echo "RUN n=$n M=$m arm=$name stop=$stop rounds=$rounds status=$status :: $(echo "$line" | tr '\n' ';')" >> "$out"
}
cheap=(
  "ergodis|$ergodis transform|reduce"
  "flint-base-tree|$flint/phasor_moments_flint_base nmod-tree|reduce"
  "flint-base-direct|$flint/phasor_moments_flint_base nmod-direct|lift"
  "flint-avx2-tree|$flint/phasor_moments_flint_avx2 nmod-tree|lift"
  "flint-fatgmp-tree|$flint/phasor_moments_flint_fatgmp nmod-tree|reduce"
)
whole=(
  "flint-base-fmpq|$flint/phasor_moments_flint_base fmpq|lift"
  "flint-avx2-fmpq|$flint/phasor_moments_flint_avx2 fmpq|lift"
)
# n M rounds repeats; the whole-integer arms run in the first repeat only.
while read -r n m rounds repeats; do
  for ((repeat = 1; repeat <= repeats; repeat++)); do
    arms=("${cheap[@]}")
    if [[ $repeat == 1 ]]; then arms+=("${whole[@]}"); fi
    echo "== n=$n M=$m repeat=$repeat load=$(cut -d' ' -f1-3 /proc/loadavg | tr ' ' ',') start $(cpu_stat)" | tee -a "$out"
    for stop in setup forward lift reduce; do
      for multiple in 1 2; do
        for arm in "${arms[@]}"; do
          IFS='|' read -r name command deepest <<< "$arm"
          if [[ $stop == reduce && $deepest != reduce ]]; then continue; fi
          if [[ $name == *fmpq && $stop == setup ]]; then continue; fi
          # shellcheck disable=SC2086
          run "$name" "$stop" $((multiple * rounds)) "$n" "$m" $command
        done
      done
    done
    echo "END n=$n M=$m repeat=$repeat load=$(cut -d' ' -f1-3 /proc/loadavg | tr ' ' ',') end $(cpu_stat)" >> "$out"
  done
done <<'GRID'
8 16 400 1
64 16 200 1
512 16 50 1
8 128 20 1
64 128 20 1
512 128 10 1
8 1024 2 3
64 1024 2 3
512 1024 1 3
GRID
echo DONE | tee -a "$out"
