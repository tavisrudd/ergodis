//! The default validation commands select the executable-provider package.

use std::process::Command;

#[test]
fn default_validation_includes_module_package() {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--offline",
            "--no-deps",
            "--format-version",
            "1",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("Cargo metadata is available during validation");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let modules = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["name"] == "ergodis-modules")
        .expect("the module package belongs to the workspace");
    assert!(
        metadata["workspace_default_members"]
            .as_array()
            .unwrap()
            .contains(&modules["id"]),
        "default cargo test and clippy must include the module package"
    );
}
