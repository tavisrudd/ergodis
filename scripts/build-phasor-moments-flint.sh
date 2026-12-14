#!/usr/bin/env bash
# Build the FLINT phasor moment control against the pinned FLINT builds in
# nix/flint-control.nix: `base` and `avx2` link a generic, non-fat GMP;
# `fatgmp` is the unmodified nixpkgs FLINT and GMP.
set -euo pipefail
script_dir=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$script_dir/.." && pwd)
if [[ $# != 1 ]]; then
  echo 'usage: build-phasor-moments-flint.sh BUILD_DIR' >&2
  exit 2
fi
work=$1
mkdir -p "$work"
log="$work/nix-build.log"
: > "$log"
expr="import $root/nix/flint-control.nix { root = \"$root\"; }"
build() {
  if ! nix build --impure --no-link --print-out-paths --expr "($expr).$1" 2>> "$log"; then
    echo "nix build of $1 failed; log follows" >&2
    cat "$log" >&2
    exit 1
  fi
}
cc=$(build cc)
flags=(-std=c11 -O2 -Wall -Wextra -Werror)
for variant in base avx2 fatgmp; do
  flint=$(build "$variant")
  if [[ $variant == fatgmp ]]; then
    gmp_lib=$(build gmpFat); gmp_dev=$(build gmpFatDev)
  else
    gmp_lib=$(build gmpGeneric); gmp_dev=$(build gmpGenericDev)
  fi
  binary="$work/phasor_moments_flint_$variant"
  "$cc/bin/cc" "${flags[@]}" -I "$flint/include" -I "$gmp_dev/include" \
    "$root/benches/phasor_moments_flint.c" -L "$flint/lib" -L "$gmp_lib/lib" \
    "-Wl,-rpath,$flint/lib" "-Wl,-rpath,$gmp_lib/lib" -lflint -lgmp -o "$binary"
  listing=$(ldd "$binary")
  if grep -q 'not found' <<< "$listing"; then
    echo "$listing" >&2
    exit 1
  fi
  if [[ $(grep -c 'libgmp\.so' <<< "$listing") != 1 ]] || ! grep -q "$gmp_lib/lib/libgmp" <<< "$listing"; then
    echo "expected exactly the $gmp_lib GMP:" >&2
    echo "$listing" >&2
    exit 1
  fi
  gmp_attribute=gmpGeneric
  if [[ $variant == fatgmp ]]; then gmp_attribute=gmpFat; fi
  gmp_flags=$(nix eval --impure --json --expr "(${expr}).$gmp_attribute.configureFlags" 2>> "$log")
  {
    echo "variant $variant"
    echo "flint $flint"
    echo "gmp $gmp_lib"
    echo "gmp_configure_flags $gmp_flags"
    echo "compiler $("$cc/bin/cc" --version | head -n 1)"
    echo "flags ${flags[*]}"
    grep -hE '^#define FLINT_VERSION|FLINT_HAVE_FFT_SMALL' "$flint/include/flint/flint-config.h" "$flint/include/flint/flint.h" || true
    echo "binary_sha256 $(sha256sum "$binary" | cut -d' ' -f1)"
    echo "source_sha256 $(sha256sum "$root/benches/phasor_moments_flint.c" | cut -d' ' -f1)"
    echo "flake_lock_sha256 $(sha256sum "$root/nix/flake.lock" | cut -d' ' -f1)"
    echo "flint_control_nix_sha256 $(sha256sum "$root/nix/flint-control.nix" | cut -d' ' -f1)"
    echo "linked libraries (sha256, resolved path):"
    grep -oE '/[^ ]+ \(0x' <<< "$listing" | sed 's/ (0x$//' | sort -u | while read -r library; do
      echo "  $(sha256sum "$(readlink -f "$library")" | cut -d' ' -f1) $library"
    done
  } > "$binary.build.txt"
done
