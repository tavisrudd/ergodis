use crate::allocation_counter;
use ergodis_datalog_module::repair::{self, Policy};
use sha2::{Digest, Sha256};
use std::process::Command;

#[test]
fn default_organisation_has_checked_full_universe_minimum() {
    let output = Command::new("node")
        .arg("tests/access-repair-source.mjs")
        .current_dir(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/crates/datalog-module"
        ))
        .output()
        .unwrap_or_else(|error| match error.kind() {
            std::io::ErrorKind::NotFound => panic!(
                "this test runs `node tests/access-repair-source.mjs` to build its input, \
                 and no `node` executable is on PATH; run the tests inside the pinned \
                 development shell (`nix develop path:./nix`), which provides Node.js"
            ),
            _ => panic!("could not start `node tests/access-repair-source.mjs`: {error}"),
        });
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let input: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let bytes: Vec<u8> = serde_json::from_value(input["encoding"].clone()).unwrap();
    let manifest = input["obligations"].as_str().unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(manifest.as_bytes())),
        "ffdcfe89eb98d736d5688feef70068e9ede00609623feb2dd0fa1107faa142e5"
    );
    let admitted = ergodis_contract::datalog::decode_prepared(&bytes).unwrap();
    assert_eq!(bytes.len(), 529076);
    assert_eq!(
        admitted
            .source_id()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        "98169354ec07463a2b582b113bdff4c9697ba22bba9afc8360fb00132b1f203f"
    );
    assert_eq!(admitted.fact_count(), 66094);
    let obligations: serde_json::Value = serde_json::from_str(manifest).unwrap();
    let categories: Vec<u32> = serde_json::from_value(obligations["categories"].clone()).unwrap();
    let required: Vec<u32> = serde_json::from_value(obligations["required"].clone()).unwrap();
    let target = obligations["target"].as_u64().unwrap() as u32;
    let policy = Policy {
        relation: 6,
        forbidden: categories
            .iter()
            .enumerate()
            .filter(|(_, mask)| **mask & 130 == 0)
            .map(|(u, _)| [u as u32, target])
            .collect(),
        required: required.chunks_exact(2).map(|p| [p[0], p[1]]).collect(),
    };
    let proof = repair::produce(&bytes, 413656, &policy).unwrap();
    assert_eq!(proof.candidates, [64336, 64338, 64359, 66080]);
    assert_eq!(proof.clauses, [3, 12]);
    assert_eq!(proof.deletions, [64336, 66080]);
    assert_eq!(proof.families.members.len(), 415575);
    if let Ok(path) = std::env::var("ERGODIS_REPAIR_FIXTURE") {
        let path = std::path::Path::new(&path);
        std::fs::write(path.join("source.bin"), &bytes).unwrap();
        std::fs::write(
            path.join("certificate.json"),
            serde_json::to_vec(&proof.original).unwrap(),
        )
        .unwrap();
    }
    repair::check(&bytes, &policy, &proof).unwrap();
    let dense = ergodis::family_dense::to_bytes(&proof.families).unwrap();
    assert!(dense.len() < 24 * 1024 * 1024);
    let original_bytes = serde_json::to_vec(&proof.original).unwrap().len();
    let repaired_bytes = serde_json::to_vec(&proof.repaired).unwrap().len();
    let obligation_bytes = serde_json::to_vec(&proof.policy).unwrap().len();
    assert!(original_bytes < ergodis_datalog_module::HOST_IO_MAX_BYTES);
    assert!(repaired_bytes < ergodis_datalog_module::HOST_IO_MAX_BYTES);
    assert!(
        dense.len()
            + original_bytes
            + repaired_bytes
            + obligation_bytes
            + bytes.len()
            + manifest.len()
            + proof.lower_bounds.iter().map(Vec::len).sum::<usize>()
            < 64 * 1024 * 1024
    );
    let decoded = ergodis::family_dense::from_bytes(&dense, &proof.source_id).unwrap();
    assert_eq!(decoded, proof.families);
    let mut trailing = dense.clone();
    trailing.push(0);
    assert!(ergodis::family_dense::from_bytes(&trailing, &proof.source_id).is_err());
    assert!(
        ergodis::family_dense::from_bytes(&dense[..dense.len() - 1], &proof.source_id).is_err()
    );
    assert!(ergodis::family_dense::from_bytes(&dense, &[0; 32]).is_err());
    let mut oversized = proof.clone();
    oversized
        .repaired
        .rules
        .resize(ergodis_contract::family::MAX_NODES + 1, 0);
    let (verdict, allocations) =
        allocation_counter::counted(|| repair::check(&bytes, &policy, &oversized));
    assert!(matches!(
        verdict,
        Err(ergodis_contract::family::Error::Bound)
    ));
    assert_eq!(
        allocations, 0,
        "oversized repaired models must refuse before allocating checker stores"
    );
    drop(oversized);
    let mut broken = proof.clone();
    broken.lower_bounds[1][0] ^= 1;
    assert!(repair::check(&bytes, &policy, &broken).is_err());
    let mut wrong_policy = policy.clone();
    wrong_policy.required.pop();
    assert!(repair::check(&bytes, &wrong_policy, &proof).is_err());
    let mut omitted = proof.clone();
    omitted.families.members.pop();
    assert!(repair::check(&bytes, &policy, &omitted).is_err());
    let mut broken = proof.clone();
    broken.clauses[0] = 1;
    assert!(repair::check(&bytes, &policy, &broken).is_err());
    println!(
        "checked minimum {}; family nodes {}, IDs {}",
        proof.deletions.len(),
        proof.families.nodes.len(),
        proof.families.ids.len()
    );
}
