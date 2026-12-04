#!/usr/bin/env bash
# Build the private reduction WebAssembly module that the Evolve page's
# access-audit races load: the reduction library compiled with the core
# Datalog evaluator and derivation checker (crates/reduction-module).
#
#   output: ${ERGODIS_REDUCTION_MODULE:-~/.cache/ergodis/reduction-module}/reduction.wasm
#
# The site serves that directory at /reduction-module/. The build uses the
# core's pinned toolchain through rustup, with its bundled linker.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../../.." && pwd)
cd "$root"
out=${ERGODIS_REDUCTION_MODULE:-$HOME/.cache/ergodis/reduction-module}
toolchain=$(sed -n 's/^channel = "\(.*\)"/\1/p' ../ergodis/rust-toolchain.toml)
host=$(rustup run "$toolchain" rustc -vV | sed -n 's/^host: //p')
sysroot=$(rustup run "$toolchain" rustc --print sysroot)
linker=$sysroot/lib/rustlib/$host/bin/rust-lld
target_dir=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')
RUSTFLAGS="-Clinker=$linker" choom -n 1000 -- rustup run "$toolchain" cargo build --release \
  --target wasm32-unknown-unknown -p ergodis-reduction-module -j "${CARGO_BUILD_JOBS:-8}"
mkdir -p "$out"
cp "$target_dir/wasm32-unknown-unknown/release/ergodis_reduction_module.wasm" "$out/reduction.wasm"
(cd "$out" && sha256sum reduction.wasm > reduction.wasm.sha256 && cat reduction.wasm.sha256)
