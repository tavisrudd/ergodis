#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cargo_cmd=${CARGO:-cargo}

cd "$root"

for features in '' parallel large-css large-css,parallel; do
  args=(--no-default-features)
  label=default
  if [[ -n "$features" ]]; then
    args+=(--features "$features")
    label=$features
  fi
  echo "checking ergodis css-distance features=$label"
  "$cargo_cmd" check "${args[@]}" --lib --bin ergodis
done

"$cargo_cmd" test --lib --no-default-features --features large-css,parallel \
  deterministic_search_shards_cover_compact_and_wide_searches -- --nocapture
"$cargo_cmd" test --lib --no-default-features --features large-css,parallel \
  cold_frontier_commitments_reconstruct_compact_and_wide_partitions -- --nocapture
