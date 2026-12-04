use ergodis_modules::{EXECUTE, PREPARE, RELEASE, STALE, WORKSPACE};
use sha2::{Digest, Sha256};

const SOURCE: &[u8] = b"def seed = {1}\ndef output(x) = ext(x) and seed(x)\n";
const WORKSPACE_JSON: &[u8] = br#"{"version":1,"max_rows":64,"externals":[{"relation":"ext","rows":[[{"kind":1,"text":"1"}]]}]}"#;

fn call(
    provider: &mut ergodis_modules::native::Provider,
    op: u32,
    handle: u64,
    input: &[u8],
    capacity: usize,
) -> Vec<u8> {
    let mut output = vec![0; capacity];
    let written = provider.call(op, handle, input, &mut output).unwrap();
    output.truncate(written);
    output
}

fn readout(selector: u32, suffix: &[u8]) -> Vec<u8> {
    let mut input = selector.to_le_bytes().to_vec();
    input.extend_from_slice(suffix);
    input
}

fn get_handle(
    provider: &mut ergodis_modules::native::Provider,
    op: u32,
    parent: u64,
    input: &[u8],
) -> u64 {
    u64::from_le_bytes(call(provider, op, parent, input, 8).try_into().unwrap())
}

#[test]
fn loads_separately_built_private_rel_cdylib_through_public_host() {
    let Some(path) = std::env::var_os("ERGODIS_REL_MODULE_PATH") else {
        eprintln!("skipping native host load: ERGODIS_REL_MODULE_PATH is unset");
        return;
    };
    let artifact = std::path::PathBuf::from(path);
    let directory = artifact.parent().expect("artifact parent");
    let basename = artifact.file_name().unwrap().to_string_lossy().into_owned();
    let bytes = std::fs::read(&artifact).unwrap();
    let manifest = ergodis_modules::native::Manifest {
        abi: ergodis_modules::ABI,
        capability: "private.rel-evaluation".into(),
        schema: "rel-source.utf8.v1".into(),
        target: format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
        artifact: basename,
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        imports: Vec::new(),
    };
    // SAFETY: this integration test loads the artifact it was explicitly given.
    let mut provider =
        unsafe { ergodis_modules::native::Provider::load(directory, &manifest) }.unwrap();
    assert_eq!(
        provider.descriptor()["capability"],
        "private.rel-evaluation"
    );

    let plan = get_handle(&mut provider, PREPARE, 0, SOURCE);
    let workspace = get_handle(&mut provider, WORKSPACE, plan, WORKSPACE_JSON);
    // SAFETY: this second host instance loads the same explicitly selected artifact.
    let mut foreign_provider =
        unsafe { ergodis_modules::native::Provider::load(directory, &manifest) }.unwrap();
    assert_eq!(
        foreign_provider.call(EXECUTE, workspace, &readout(0, &[]), &mut [0; 65_536]),
        Err(STALE),
        "a handle from another native Provider instance is nonce-bound"
    );
    let summary = call(&mut provider, EXECUTE, workspace, &readout(0, &[]), 65_536);
    let summary: serde_json::Value = serde_json::from_slice(&summary).unwrap();
    assert_eq!(summary["schema"], "rel-evaluation-summary.v1");
    assert_eq!(summary["total_rows"], 3);

    let certificate = call(
        &mut provider,
        EXECUTE,
        workspace,
        &readout(1, &[]),
        16 * 1024 * 1024,
    );
    let verification = call(&mut provider, EXECUTE, 0, &readout(2, &certificate), 65_536);
    let verification: serde_json::Value = serde_json::from_slice(&verification).unwrap();
    assert_eq!(verification["verified"], true);

    assert_eq!(
        call(&mut provider, RELEASE, workspace, &[], 0),
        Vec::<u8>::new()
    );
    assert_eq!(call(&mut provider, RELEASE, plan, &[], 0), Vec::<u8>::new());
    let source = "def words = {\"é\"}\ndef seed(x) = {1}\ndef output(x, y) = seed(x, y)\n";
    let failure = provider
        .call_with_diagnostic(PREPARE, 0, source.as_bytes(), &mut [0; 8])
        .unwrap_err();
    assert_eq!(failure.status, ergodis_modules::INVALID);
    let diagnostic = failure.diagnostic.unwrap();
    assert_eq!(diagnostic.code, "REL0402");
    assert!(diagnostic.subject.span.is_some());
}
