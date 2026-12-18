#!/usr/bin/env bash
# Package the crates published on crates.io, refuse unexpected files, and
# install the `ergodis` command from the packaged archives.
#
# Run from the checkout root. Nothing is uploaded. To publish, from a clean
# checkout of the release tag: `cargo publish --locked` with the same `-p`
# list, which uploads the crates in dependency order.
set -euo pipefail

crates=(ergodis-certificate-codec ergodis-contract ergodis-modular
  ergodis-report ergodis-residual-hitting ergodis-sat ergodis-ufidl ergodis-verify
  ergodis-rules ergodis)
selection=()
for crate in "${crates[@]}"; do selection+=(-p "$crate"); done

cargo package --locked "${selection[@]}" "$@"

target=$(cargo metadata --locked --no-deps --format-version 1 |
  python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')
version=$(cargo metadata --locked --no-deps --format-version 1 |
  python3 -c 'import json, sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "ergodis"))')
scratch=$(mktemp -d "$target/package-check.XXXXXX")
trap 'rm -rf -- "${scratch:?}"' EXIT
mkdir "$scratch/crates"
for crate in "${crates[@]}"; do
  archive="$target/package/$crate-$version.crate"
  unexpected=$(tar -tzf "$archive" | sed "s|^$crate-$version/||" |
    grep -vE '^(src|tests|examples)/|^(Cargo\.toml|Cargo\.toml\.orig|Cargo\.lock|README\.md|LICENSE|\.cargo_vcs_info\.json)$' || true)
  if [[ -n $unexpected ]]; then
    echo "$crate would publish unexpected files:" >&2
    echo "$unexpected" >&2
    exit 1
  fi
  tar -xzf "$archive" -C "$scratch/crates"
done

{
  echo "[patch.crates-io]"
  for crate in "${crates[@]}"; do
    [[ $crate == ergodis ]] || echo "$crate = { path = \"$scratch/crates/$crate-$version\" }"
  done
} >"$scratch/patch.toml"
# The target directory can be inside the checkout, whose workspace would claim
# the unpacked crate.
printf '\n[workspace]\n' >>"$scratch/crates/ergodis-$version/Cargo.toml"
cargo install --config "$scratch/patch.toml" --features parallel \
  --path "$scratch/crates/ergodis-$version" --root "$scratch/install"
answer=$(echo '(declare-const x Int)(assert (> x 3))(assert (< x 2))(check-sat)' |
  "$scratch/install/bin/ergodis" smt)
[[ $answer == unsat ]] || { echo "installed command answered: $answer" >&2; exit 1; }
echo "packages of version $version install and run"
