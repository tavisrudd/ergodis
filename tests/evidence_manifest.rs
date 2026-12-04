//! `SHA256SUMS` must describe the tree it hashes, and the evidence trees must
//! pass the public lint.
//!
//! The manifest is the only thing tying a published byte to the revision that
//! produced it, so the check belongs inside `cargo test`, which every change
//! already has to pass, rather than at publication time alone. The manifest
//! walks the source, fixture, script and evidence trees,
//! so a published checkout with no `evidence/` still has a manifest to verify:
//! the export regenerates it for the filtered tree, and the check runs there
//! too.
//!
//! The evidence lint runs here too, so a task identifier or a private path in
//! a new evidence file is caught at commit rather than at publication. The
//! lint and its allowlist are private tooling that the export drops, so that
//! half skips in a published checkout.

use std::path::Path;
use std::process::Command;

#[test]
fn checksum_manifest_is_current() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let generator = root.join("python/generate_evidence.py");
    assert!(
        generator.is_file(),
        "python/generate_evidence.py is missing; the manifest cannot be verified"
    );

    let output = Command::new("python3")
        .arg(&generator)
        .arg("--check")
        .current_dir(root)
        .output()
        .expect(
            "python3 is required to verify SHA256SUMS; it is the differential oracle's \
             interpreter and is present in the development shell",
        );

    assert!(
        output.status.success(),
        "SHA256SUMS or evidence/results.json is stale; run \
         `python3 python/generate_evidence.py --write`\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[test]
fn evidence_trees_pass_the_public_lint() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lint = root.join("scripts/public-lint.sh");
    if !lint.is_file() {
        eprintln!(
            "skipping: no scripts/public-lint.sh in this checkout (expected in a published tree)"
        );
        return;
    }
    let allow = root.join(".public-lint-allow");

    for tree in ["evidence", "proptest-regressions"] {
        let dir = root.join(tree);
        if !dir.is_dir() {
            continue;
        }
        let mut command = Command::new(&lint);
        command.arg(&dir).current_dir(root);
        if allow.is_file() {
            command.arg("--allow").arg(&allow);
        }
        let output = command
            .output()
            .expect("bash is required to run scripts/public-lint.sh");
        assert!(
            output.status.success(),
            "{tree}/ does not pass the public lint; fix the finding or add an exact \
             PATH:TOKEN entry to .public-lint-allow\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
}
