#![cfg(not(target_arch = "wasm32"))]

use ergodis_contract::rule_contract::SCHEMA;
use ergodis_modules::{
    native::{DiagnosticUnavailable, Manifest, Provider},
    EXECUTE, PREPARE, RELEASE, WORKSPACE,
};
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};

fn artifact() -> PathBuf {
    let filename = format!(
        "{}ergodis_rules_module{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    );
    let executable = env::current_exe().expect("integration test executable path");
    let deps = executable.parent().expect("target deps directory");
    let target = deps.parent().expect("target profile directory");
    [deps.join(&filename), target.join(&filename)]
        .into_iter()
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("cdylib {filename} not found beside {deps:?} or {target:?}"))
}

#[test]
fn public_native_host_loads_finite_rules_module() {
    let artifact = artifact();
    let bytes = fs::read(&artifact).expect("provider artifact bytes");
    let manifest = Manifest {
        abi: ergodis_modules::ABI,
        capability: "finite-rules".to_owned(),
        schema: SCHEMA.to_owned(),
        target: format!("{}-{}", env::consts::ARCH, env::consts::OS),
        artifact: artifact
            .file_name()
            .expect("artifact filename")
            .to_string_lossy()
            .into_owned(),
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        imports: Vec::new(),
    };
    let manifest = Manifest::inspect(&serde_json::to_vec(&manifest).unwrap()).unwrap();
    // SAFETY: this cdylib is built by this package in the current test run.
    let mut provider = unsafe { Provider::load(artifact.parent().unwrap(), &manifest).unwrap() };

    assert_eq!(provider.descriptor()["capability"], "finite-rules");
    assert_eq!(provider.descriptor()["schema"], SCHEMA);

    let mut output = [0; 8];
    provider
        .call(
            PREPARE,
            0,
            include_bytes!("../../rules/tests/distance.json"),
            &mut output,
        )
        .unwrap();
    let plan = u64::from_le_bytes(output);
    provider.call(WORKSPACE, plan, &[], &mut output).unwrap();
    let workspace = u64::from_le_bytes(output);

    let mut certificate = vec![0; 1 << 20];
    let selector = 1u32.to_le_bytes();
    let written = provider
        .call(EXECUTE, workspace, &selector, &mut certificate)
        .unwrap();
    let certificate = certificate[..written].to_vec();
    let mut verify_input = 2u32.to_le_bytes().to_vec();
    verify_input.extend_from_slice(&certificate);
    assert_eq!(
        provider
            .call(EXECUTE, workspace, &verify_input, &mut [0; 64])
            .unwrap(),
        br#"{"verified":true}"#.len()
    );

    provider.call(RELEASE, workspace, &[], &mut []).unwrap();
    provider.call(RELEASE, plan, &[], &mut []).unwrap();
    let failure = provider
        .call_with_diagnostic(RELEASE, plan, &[], &mut [])
        .unwrap_err();
    assert_eq!(failure.status, ergodis_modules::STALE);
    assert_eq!(failure.operation, RELEASE);
    assert_eq!(
        failure.diagnostic,
        Err(DiagnosticUnavailable::MissingReadout)
    );
}
