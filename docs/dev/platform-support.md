# Platform support and validation

The pinned compiler and declared Rust version are 1.95.0. The Nix flake defines
environments for Linux and macOS on x86-64 and ARM64; defining an environment
does not establish that it builds or runs. Windows has no Nix environment here.

The table records component coverage on the hosts actually exercised as of
October 21, 2026. **tested** names the test command exercised on that host;
**built** names a successful build command without asserting execution;
**untested** means no build or execution is established; **unsupported** means
the component requires a host facility absent from that target. A tested row
covers only its named configuration and command, not every application workflow.
Run Cargo commands from the checkout root in `nix develop path:./nix`.

| Component and feature/configuration | Linux x86-64 | Linux ARM64 | macOS x86-64 | macOS ARM64 | Windows x86-64 / ARM64 |
|---|---|---|---|---|---|
| Core, default features | tested: `cargo test --locked` | untested | untested | untested | untested |
| Core, `parallel` and `large-css` | tested: `cargo test --locked --all-features` | untested | untested | untested | untested |
| Rules, default / `parallel` / `instrument` | tested: `cargo test --locked`; `cargo test --locked --all-features` | untested | untested | untested | untested |
| Runtime, default / `parallel` | tested: `cargo test --locked`; `cargo test --locked --all-features` | untested | untested | untested | untested |
| Native control plane, `ergodis-plan/native` | tested: `cargo test --locked --all-features` | untested | untested | untested | unsupported |
| Native repository, Unix files and locks | tested: `cargo test --locked --all-features` | untested | untested | untested | unsupported |
| Local workspace server (`crates/serve`), `ergodis-plan/native` | tested: `cargo test --locked --all-features` | untested | untested | untested | unsupported |
| Core module providers and native loader, `native` | tested: `cargo test --locked --all-features` | untested | untested | untested | untested |
| Browser engine, `wasm32-unknown-unknown`, default features | built: `wasm-pack build wasm --target web --release --out-dir www/pkg -- --locked` | untested | untested | untested | untested |
| Datalog provider, `wasm32-unknown-unknown`, default features | built: `cargo build --locked --release -p ergodis-datalog-module --target wasm32-unknown-unknown` | untested | untested | untested | untested |

The last two rows describe WASM builds on the named host, not native ARM/macOS/
Windows execution. Browser host behavior requires
its own execution tests, described in [the browser guide](../../wasm/README.md).
Native parallel evaluation does not establish a shared-memory browser pool.

The native repository is guarded by `cfg(unix)`. The control plane imports Unix
sockets, permissions and process facilities. The local workspace server uses
Unix metadata and depends on the control plane. Their Windows cells therefore
cannot be treated as portable implementations. Rules use lazy anonymous
mappings on Unix and an allocated zeroed backing elsewhere; huge-page advice is
Linux-only. Those source branches do not establish a non-Linux build result.

The normal Linux validation entry point is `nix run path:./nix#check`: fixture
and evidence checks, formatting, strict all-target/all-feature Clippy and
all-feature tests. Default-feature tests are a separate command above. Cross
builds, emulators and a successful dependency resolution are insufficient to
turn an untested native target into a tested one.
