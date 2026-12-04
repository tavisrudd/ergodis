//! Generic artifact recipient: no domain or private crate dependency.
#[cfg(feature = "native")]
#[test]
#[ignore = "requires a separately built package and transcript"]
fn loaded_transcript() {
    use ergodis_modules::native::{Manifest, Provider};
    let directory = std::env::var_os("ERGODIS_MODULE_CASE").expect("ERGODIS_MODULE_CASE");
    let directory = std::path::PathBuf::from(directory);
    let manifest =
        Manifest::inspect(&std::fs::read(directory.join("manifest.json")).unwrap()).unwrap();
    let transcript: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.join("calls.json")).unwrap()).unwrap();
    for kind in 0..5 {
        let mut invalid = manifest.clone();
        match kind {
            0 => invalid.abi = 99,
            1 => invalid.target = "unavailable".into(),
            2 => invalid.sha256 = "0".repeat(64),
            3 => invalid.imports = vec!["unavailable".into()],
            _ => invalid.schema = "incompatible".into(),
        }
        // SAFETY: any library reached here is still the same trusted test artifact.
        assert!(unsafe { Provider::load(&directory, &invalid) }.is_err());
    }
    // SAFETY: the test runner supplies only its own built, immutable artifacts.
    let mut provider = unsafe { Provider::load(&directory, &manifest) }.unwrap();
    let mut handles = Vec::new();
    for call in transcript.as_array().unwrap() {
        let op = call["op"].as_u64().unwrap() as u32;
        let handle = call["handle"].as_u64().map_or(0, |i| handles[i as usize]);
        let input: Vec<u8> = call["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as u8)
            .collect();
        let mut output = vec![0; call["capacity"].as_u64().unwrap() as usize];
        let result = provider.call(op, handle, &input, &mut output);
        let status = call["status"].as_u64().unwrap() as u32;
        if status != 0 {
            assert_eq!(result, Err(status));
            continue;
        }
        let written = result.unwrap();
        output.truncate(written);
        if op == ergodis_modules::PREPARE || op == ergodis_modules::WORKSPACE {
            assert_eq!(written, 8);
            handles.push(u64::from_le_bytes(output.try_into().unwrap()));
        } else {
            let expected: Vec<u8> = call["output"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as u8)
                .collect();
            assert_eq!(output, expected);
        }
    }
}
