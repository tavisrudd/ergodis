# Getting started and testing guide

This guide is for first-time users and testers evaluating Ergodis locally. If
you want to explore what Ergodis does before installing anything, start with the
[live interactive web demo](https://tavisrudd.github.io/ergodis/).

## Install a package

`pip install ergodis` installs the Python functions and the `ergodis` command
([examples](../python/PYPI.md)), and `npm install ergodis` installs the JavaScript
and TypeScript functions ([examples](../wasm/npm/package/README.md)). Neither needs
Rust. With Rust 1.95.0,
`cargo +1.95.0 install --locked --features parallel ergodis` compiles the command
from source.

With the command installed, this finds the least cost of reaching each place from
`home`:

```sh
echo '{"rules": "dist(y) :- dist(x), road(x, y).", "facts": {"dist": [{"tuple": ["home"], "cost": 0}], "road": [{"tuple": ["home", "mall"], "cost": 4}, {"tuple": ["home", "park"], "cost": 1}, {"tuple": ["park", "mall"], "cost": 2}]}}' | ergodis least-costs
```

`relations` in the answer gives `mall` the cost 3, by way of `park`. [Rules over
facts](rules.md) explains the input.

The two options below build Ergodis from a checkout, which also has the files that the
examples read. With the command installed, write `ergodis` for
`./target/release/ergodis`.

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

# Assign jobs to machines with limited capacity
./target/release/ergodis assign --input examples/data/assign.json

# Compare two GF(4) codes with equal repair costs that behave differently when composed
./target/release/ergodis transfer --input examples/data/f4-scalar-separation.json

# Run a bundled domain demo example
./target/release/ergodis demo-app --input examples/data/repair-dag.json
```

### Check an SMT-LIB script

`ergodis smt` runs scripts over integers and uninterpreted functions
(`QF_UFLIA`), including `push` and `pop`:

```sh
./target/release/ergodis smt <<'EOF'
(declare-const x Int)
(assert (> x 3))
(check-sat)
(get-model)
(push 1)
(assert (< x 2))
(check-sat)
(pop 1)
EOF
```

It prints `sat` with a model, then `unsat`. Each certificate is checked before
its answer is printed. Each command runs as soon as it has arrived, so a program
can also write one command at a time to the command's input and read each answer
before it sends the next. [SMT-LIB scripts](smt.md) lists the commands and terms that
`smt` accepts, what to write instead of the others, and how it treats integers
beyond 64 bits. Read a file with `ergodis smt problem.smt2` or
`--input problem.smt2`.

`--timeout SECONDS` bounds the time of the whole run. A check that is still
running when the time ends answers `unknown`, and so does every later check of the
text received; a file is received whole. If the rest of the text is still to come
from a pipe when the time ends, or the first command has not yet run, the run stops
with the error `timeout` and exit status 1 ([details](smt.md#time-limits)).

`--format json` reads the whole script, then prints one JSON document instead,
with the value of every constant for each `sat`, whether or not the script asks
for a model:

```json
{
  "output": "sat\n(model\n  (define-fun x () Int 4)\n)\nunsat\n",
  "checks": [
    { "answer": "sat", "model": { "x": 4 }, "certificate_checked": true },
    { "answer": "unsat", "certificate_checked": true }
  ]
}
```

`output` is the text printed without the option, here with the model that
`(get-model)` asks for. An `unknown` check has a `reason`: `timeout`, `memory`,
`integer-range`, `capacity` or `not-recorded`. [When a check answers
`unknown`](smt.md#when-a-check-answers-unknown) says what each means and what to
do about it.

A script that stops at a mistake still prints the document with the checks before
it, and exits with status 1. `--error-format json` sets the form of the error
separately.

Names in a model have no bars, and functions have no entry. Integers are plain
numbers, so values beyond 2^53 need a JSON reader that keeps them exact; Python's
does, and JavaScript's `JSON.parse` rounds them. The values of declared types are
numbered across all types, so equal numbers mean equal values.

### Solve a parity, pigeonhole or clique formula

`ergodis sat` solves two kinds of formulas; for any other, use a general SAT solver such as
Kissat or CaDiCaL. The first kind is a parity formula. It consists of constraints that an even,
or an odd, number of up to eight variables be true. In DIMACS CNF each constraint is
written as all of its clauses. This one says that 1 and 2 differ, and that 2 and 3 differ:

```sh
printf 'p cnf 3 4\n1 2 0\n-1 -2 0\n2 3 0\n-2 -3 0\n' | ./target/release/ergodis sat
```

It prints `s SATISFIABLE`, then a value for each variable on lines that start with `v`:
`2` means that variable 2 is true, `-2` that it is false. The other answers are
`s UNSATISFIABLE` and `s UNKNOWN`, with the reason on standard error as one line of text,
also with `--error-format json`. Read the `s` line, not the exit status: the status is 0
for all three answers, where other SAT solvers use 10 and 20.

The second kind has a part in which too many clauses compete for too few choices, as when
three pigeons need a hole each and there are two holes, or when a graph that contains four
vertices, all joined to each other, is to be coloured with three colours. Here the
pigeons have the holes 1 or 2, 3 or 4, and 5 or 6, and no two of them share one:

```sh
printf 'p cnf 6 9\n1 2 0\n3 4 0\n5 6 0\n-1 -3 0\n-1 -5 0\n-3 -5 0\n-2 -4 0\n-2 -6 0\n-4 -6 0\n' | ./target/release/ergodis sat
```

It prints `s UNSATISFIABLE`. The variables can have any numbers and signs, and the formula can have
other clauses. "No two share one" must be written as one clause for each pair. The search is
quick but can miss such a part, above all when more clauses say "not both" of its variables.
It then prints `s UNKNOWN`, as it does for three pigeons in three holes, which is satisfiable:
`s UNKNOWN` says nothing about the formula.

With `--proof PROOF` it also writes a proof of the answer to a new file, which a verified
checker from another project can [check](sat-proofs.md).

Every answer is [checked](verification.md) against the clauses before it is printed. A
formula has at most 64 MiB of text, and solving it may take 512 MiB of memory. A parity
formula has at most 65534 variables and 65535 constraints. A malformed file gives the error
[`not-dimacs`](errors.md#not-dimacs) and exit status 1.

### Read from a file or standard input

All bundled JSON inputs live under `examples/data/` in a checkout and [on
GitHub](https://github.com/tavisrudd/ergodis/tree/main/examples/data); the installed
packages do not contain them. Each subcommand with an `--input` option also accepts
`--input -` to read from standard input, and all but `sat` and `smt` write JSON to
standard output. `assign`, `select`, `reachable`, `least-costs`, `sat` and `smt` take
the file without the option too, as in `ergodis assign jobs.json`.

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
| `nix run path:./nix#python` | Start Python 3.14 with the `ergodis` package and its executables configured |
| `nix run path:./nix#wasm-build` | Build the browser WebAssembly package and Datalog provider module |
| `nix run path:./nix#npm-pack -- OUTPUT` | Pack the `ergodis` npm package into a directory |
| `nix run path:./nix#npm-test` | Test the packed npm package against the native command |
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
