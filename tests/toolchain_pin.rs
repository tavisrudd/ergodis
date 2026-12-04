//! The compiler running the gate is the one `rust-toolchain.toml` pins.
//!
//! `cargo fmt --check` only means something when every run uses the same
//! rustfmt, and rustfmt ships with the compiler release. rustup applies the
//! pin on its own; the Nix toolchain does not read the file, so this test is
//! what notices a drift between the pin and `nixpkgs`. When it fails, either
//! use the pinned release or bump the pin and reformat in the same commit.

use std::path::Path;
use std::process::Command;

fn pinned_channel(root: &Path) -> String {
    let text = std::fs::read_to_string(root.join("rust-toolchain.toml"))
        .expect("rust-toolchain.toml is tracked at the crate root");
    text.lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("channel"))
        .and_then(|rest| rest.trim_start().strip_prefix('='))
        .map(|rest| rest.trim().trim_matches('"').to_string())
        .expect("rust-toolchain.toml names a channel")
}

#[test]
fn compiler_matches_the_pinned_toolchain() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let channel = pinned_channel(root);
    assert!(
        channel.split('.').count() == 3 && channel.chars().all(|c| c.is_ascii_digit() || c == '.'),
        "the pin must be an exact release such as 1.95.0, not a channel name; got {channel}"
    );

    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(&rustc)
        .arg("--version")
        .current_dir(root)
        .output()
        .expect("rustc is on PATH whenever cargo test runs");
    let version = String::from_utf8_lossy(&output.stdout);
    let actual = version.split_whitespace().nth(1).unwrap_or("");
    assert_eq!(
        actual, channel,
        "the gate runs under rustc {actual} but rust-toolchain.toml pins {channel}; \
         `cargo fmt --check` is not comparable across releases, so use the pinned \
         toolchain or bump the pin and reformat in the same commit"
    );
}

#[test]
fn isolated_environment_has_the_same_toolchain_pin() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert_eq!(
        std::fs::read(root.join("rust-toolchain.toml")).unwrap(),
        std::fs::read(root.join("nix/rust-toolchain.toml")).unwrap(),
        "update the isolated Nix environment pin with the root toolchain pin"
    );
}
