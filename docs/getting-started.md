# Getting started and testing guide

This guide is for first-time users and testers evaluating Ergodis locally. If
you want to explore what Ergodis does before installing anything, start with the
[live interactive web demo](https://tavisrudd.github.io/ergodis/).

## Option 1: Build and test with Cargo (no Nix required)

Ergodis declares **Rust 1.95.0** in `Cargo.toml` and `rust-toolchain.toml`.
If you use `rustup`, it selects the pinned toolchain automatically when you run
`cargo` inside the repository.

### Build the CLI and run bundled examples

```sh
git clone https://github.com/tavisrudd/ergodis.git
cd ergodis

# Build the CLI with Rayon parallelism enabled
cargo build --release --features parallel --bin ergodis

# Run a bundled capacitated scheduling example
./target/release/ergodis schedule --input examples/data/schedule.json

# Run a GF(4) transfer example showing scalar-vs-labelled separation
./target/release/ergodis transfer --input examples/data/f4-scalar-separation.json

# Run a storage-repair application example
./target/release/ergodis application --input examples/data/ceph-repair.json
```

All bundled JSON inputs live under `examples/data/`. Every subcommand also
accepts `--input -` to read JSON from standard input and writes structured JSON
to standard output.

### Run a Rust library example

```sh
cargo run --release --example library_composition
```

### Cargo feature flags

| Feature | Default | What it enables |
| :--- | :--- | :--- |
| `cli` | yes | The `ergodis` command-line binary (`clap`). |
| `parallel` | no | Rayon multi-threaded execution (`--parallel`, `--threads`) and `css-distance-random`. |
| `large-css` | no | CSS distance instances above 384 coordinates or physical rank 192. |
| `control-plane` | no | Native Unix-socket campaign control integration. |

### Run tests without Nix

```sh
# Default-feature tests
cargo test --locked

# All-feature tests (requires Python 3 on PATH for SHA256SUMS / parity checks)
cargo test --locked --all-features
```

## Option 2: Use the pinned Nix flake

If you have Nix with flakes enabled (`experimental-features = nix-command flakes`),
the `nix/` flake pins Rust 1.95.0, Python 3.14, Node.js, and WebAssembly tools
without modifying your global environment. Run all commands from the repository
root:

| Command | Purpose |
| :--- | :--- |
| `nix run path:./nix#build` | Build the workspace with the pinned toolchain |
| `nix run path:./nix -- --help` | Run the `ergodis` CLI directly |
| `nix run path:./nix#check` | Full validation: fixtures, `SHA256SUMS`, `cargo fmt`, strict Clippy, and all-feature tests |
| `nix run path:./nix#python` | Start Python 3.14 with the `ergodis` package and `ergodis-rpc` worker configured |
| `nix run path:./nix#wasm-build` | Build the browser WebAssembly package and Datalog provider module |
| `nix run path:./nix#serve` | Start the local workspace web server at `http://127.0.0.1:8765/` |
| `nix develop path:./nix` | Interactive native development shell |
| `nix develop path:./nix#wasm` | Interactive browser / WebAssembly development shell |

With `direnv` installed, run `direnv allow` once in the checkout root to load
the pinned environment automatically.

## Common tester gotchas

- **Toolchain version mismatch:** `tests/toolchain_pin.rs` checks that the
  active Rust compiler matches `rust-toolchain.toml` (`1.95.0`). Use `rustup`
  or `nix develop path:./nix` so formatting and pin checks agree.
- **Modified files and `SHA256SUMS`:** `tests/evidence_manifest.rs` verifies
  that `SHA256SUMS` matches the tracked source, fixture, script, and document
  trees. If you edit tracked files locally and run `cargo test`, refresh the
  manifest with `python3 python/generate_evidence.py --write`.
- **Platform support:** Builds and tests are validated on Linux x86-64. Native
  Unix-socket control (`ergodis-plan/native`), the native repository, and
  `ergodis-serve` are Unix-only; see
  [platform support](dev/platform-support.md) for the full matrix.
- **Large CSS instances:** Pass `--features large-css,parallel` when building
  `ergodis` for quantum LDPC codes with more than 384 coordinates or physical
  rank 192.
