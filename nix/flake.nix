{
  description = "Ergodis development and browser workflow entry points";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forSystems = nixpkgs.lib.genAttrs systems;
      toolsFor = system:
        let
          pkgs = import nixpkgs { inherit system; };
          pin = (builtins.fromTOML (builtins.readFile ./rust-toolchain.toml)).toolchain.channel;
          native = with pkgs; [ bash cargo rustc rustfmt clippy python314 uv nodejs stdenv.cc pkg-config ];
          npm-pack = command "ergodis-npm-pack" (with pkgs; [ bash python314 nodejs stdenv.cc rustup lld binaryen ]) ''
            exec python3 scripts/build_npm_package.py "$@"
          '';
          browser = with pkgs; [ wasm-pack lld nodejs rustup wasm-bindgen-cli ] ++ pkgs.lib.optionals pkgs.stdenv.isLinux [ pkgs.chromium ];
          inCheckout = ''
            if [[ ! -f Cargo.toml || ! -f wasm/Cargo.toml || ! -f rust-toolchain.toml ]]; then
              echo "Run this entry point from the Ergodis checkout root." >&2
              exit 2
            fi
          '';
          command = name: inputs: text: pkgs.writeShellApplication {
            inherit name;
            runtimeInputs = inputs;
            text = inCheckout + text;
          };
        in
        assert pkgs.lib.assertMsg (pkgs.rustc.version == pin)
          "The locked Nix Rust version must match rust-toolchain.toml";
        {
          inherit pkgs native browser;
          commands = {
            default = command "ergodis-run" native ''
              exec cargo run --locked --release --features parallel --bin ergodis -- "$@"
            '';
            build = command "ergodis-build" native ''
              exec cargo build --locked --release --all-features "$@"
            '';
            python = command "ergodis-python" native ''
              cargo build --locked --release --features parallel --bin ergodis --bin ergodis-rpc
              target_dir="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
              export ERGODIS_BIN="$target_dir/release/ergodis"
              export ERGODIS_RPC_BIN="$target_dir/release/ergodis-rpc"
              export PYTHONPATH="$PWD/python''${PYTHONPATH:+:$PYTHONPATH}"
              exec python3 "$@"
            '';
            check = command "ergodis-check" native ''
              python3 python/generate_fixtures.py --check
              python3 python/generate_evidence.py --check
              cargo fmt --check
              cargo clippy --locked --workspace --all-targets --features ergodis-plan/native,ergodis-contract/test-support,ergodis-modules/native,ergodis-rules/instrument,ergodis-rules/parallel,ergodis/control-plane,ergodis/large-css,ergodis/parallel -- -D warnings
              cargo test --locked --workspace --tests --features ergodis-plan/native,ergodis-contract/test-support,ergodis-modules/native,ergodis-rules/instrument,ergodis-rules/parallel,ergodis/control-plane,ergodis/large-css,ergodis/parallel "$@"
              cargo test --locked --workspace --doc --features ergodis-plan/native,ergodis-contract/test-support,ergodis-modules/native,ergodis-rules/instrument,ergodis-rules/parallel,ergodis/control-plane,ergodis/large-css,ergodis/parallel
              cargo check --locked --workspace --examples --features ergodis-plan/native,ergodis-contract/test-support,ergodis-modules/native,ergodis-rules/instrument,ergodis-rules/parallel,ergodis/control-plane,ergodis/large-css,ergodis/parallel
            '';
            wasm-build = command "ergodis-wasm-build" (native ++ [ pkgs.wasm-pack pkgs.lld ]) ''
              export RUSTFLAGS="''${RUSTFLAGS:+$RUSTFLAGS }-C linker=wasm-ld"
              wasm-pack build wasm --target web --release --out-dir www/pkg -- --locked "$@"
              # The Datalog provider module that the example pages load.
              cargo build --locked --lib -p ergodis-plan --target wasm32-unknown-unknown
              cargo build --locked --release -p ergodis-datalog-module --target wasm32-unknown-unknown
              target_dir="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
              python3 wasm/scripts/package-datalog-module.py \
                "$target_dir/wasm32-unknown-unknown/release/ergodis_datalog_module.wasm" wasm/www/datalog-module
            '';
            wasm-test = command "ergodis-wasm-test" (native ++ [ pkgs.nodejs pkgs.lld ]) ''
              cargo test --locked --manifest-path wasm/Cargo.toml "$@"
              python3 wasm/scripts/check-python-parity.py
              python3 scripts/check-certificate-codec-wasm.py
            '';
            wasm-smoke = command "ergodis-wasm-smoke" ([ pkgs.nodejs ] ++ pkgs.lib.optionals pkgs.stdenv.isLinux [ pkgs.chromium ]) ''
              if [[ ! -f wasm/www/pkg/ergodis_wasm.js || ! -f wasm/www/datalog-module/manifest.json ]]; then
                echo "Build the browser package first: nix run path:./nix#wasm-build" >&2
                exit 2
              fi
              if [[ $(uname -s) == Linux ]]; then
                export CHROMIUM="${if pkgs.stdenv.isLinux then "${pkgs.chromium}/bin/chromium" else ""}"
              else
                : "''${CHROMIUM:?Set CHROMIUM to an installed Chromium browser executable}"
              fi
              exec node wasm/scripts/browser-smoke.mjs "$@"
            '';
            inherit npm-pack;
            npm-test = command "ergodis-npm-test" (native ++ [ npm-pack pkgs.typescript pkgs.esbuild ]) ''
              cargo test --locked --manifest-path wasm/Cargo.toml --package ergodis-npm
              cargo build --locked --release --bin ergodis
              target_dir="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
              export ERGODIS_BIN="$target_dir/release/ergodis"
              project="$(mktemp -d)"
              trap 'rm -rf "$project"' EXIT
              ergodis-npm-pack "$project"
              (cd "$project" && npm init --yes >/dev/null && npm install --offline ./ergodis-*.tgz)
              cp -r wasm/npm/test "$project/test"
              ERGODIS_FIXTURES="$PWD" node --test "$project"/test/*.test.mjs
              # Node 22 runs the solver and Worker tests too; the pinned nixpkgs marks Node 20 insecure.
              ERGODIS_FIXTURES="$PWD" ${pkgs.nodejs_22}/bin/node --test "$project"/test/solve.test.mjs
            '';
            serve = command "ergodis-serve" native ''
              exec cargo run --locked --release --quiet -p ergodis-serve -- "$@"
            '';
            wasm-bundle-fixtures = command "ergodis-wasm-bundle-fixtures" native ''
              cargo run --locked --quiet --manifest-path wasm/Cargo.toml \
                --example bundle-fixtures > wasm/tests/fixtures/bundles.json
            '';
            wasm-demo-bundle = command "ergodis-wasm-demo-bundle" [ pkgs.nodejs ] ''
              exec node wasm/scripts/extract-demo-bundle.mjs "$@"
            '';
          };
        };
    in
    {
      apps = forSystems (system:
        let tools = toolsFor system;
        in builtins.mapAttrs (_: package: {
          type = "app";
          program = "${package}/bin/${package.name}";
        }) tools.commands);
      packages = forSystems (system: (toolsFor system).commands);
      devShells = forSystems (system:
        let tools = toolsFor system;
        in {
          default =
            let
              # Cargo reads rustflags for a target triple from this variable
              # and merges them with the rustflags in its configuration files.
              rustflagsVar =
                if tools.pkgs.stdenv.isAarch64
                then "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS"
                else "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS";
            in
            tools.pkgs.mkShell {
              packages = tools.native;
              # Native Linux builds made in this shell link with packed
              # relative relocations, which the loader applies faster than one
              # entry per relocation; the binaries then need glibc 2.36 or
              # later. The existing value and the configuration files'
              # linker selection are kept. Builds outside the shell and the
              # wasm shell are unchanged.
              # Entering the shell again from inside it adds nothing, so the
              # flags (and cargo's build fingerprints) stay the same.
              shellHook = tools.pkgs.lib.optionalString tools.pkgs.stdenv.isLinux ''
                case " ''${${rustflagsVar}:-} " in
                  *" link-arg=-Wl,-z,pack-relative-relocs "*) ;;
                  *) export ${rustflagsVar}="''${${rustflagsVar}:+''$${rustflagsVar} }-C link-arg=-Wl,-z,pack-relative-relocs" ;;
                esac
              '';
            };
          wasm = tools.pkgs.mkShell { packages = tools.native ++ tools.browser; };
        });
      checks = forSystems (system: (toolsFor system).commands);
    };
}
