use super::*;
use ergodis_rules::Demand;
use sha2::{Digest, Sha256};
use ergodis_test_alloc as allocation_counter;

#[test]
fn weighted_route_bytes_replay_fresh_deletions_and_refuse_tampering() {
    let links = b"0\t1\t1\n1\t2\t2\n0\t2\t4\n2\t1\t1\n";
    let source = build_route(5, links, b"0\n").unwrap();
    let evidence = evaluate(&source, 8, 1000).unwrap();
    assert_eq!(
        verify_route(&source, &evidence.result, &evidence.envelope).unwrap(),
        [0, 1, 3, u32::MAX, u32::MAX]
    );
    let edited = build_route(5, b"0\t2\t4\n2\t1\t1\n", b"0\n").unwrap();
    let next = evaluate(&edited, 8, 1000).unwrap();
    assert_eq!(
        verify_route(&edited, &next.result, &next.envelope).unwrap(),
        [0, 5, 4, u32::MAX, u32::MAX]
    );
    assert!(verify_route(&edited, &evidence.result, &evidence.envelope).is_err());
    let admitted = weighted::decode_weighted_prepared(&source).unwrap();
    let mut altered =
        weighted::decode_weighted_result_for_source(&evidence.result, &admitted).unwrap();
    altered.costs[2] += 1;
    let bytes = weighted::encode_weighted_result_for_source(&altered, &admitted).unwrap();
    let envelope = weighted::encode_weighted_envelope(weighted::WeightedEnvelope {
        source_id: admitted.source_id,
        result_id: weighted::weighted_result_identity(&bytes),
    });
    assert!(verify_route(&source, &bytes, &envelope).is_err());
    assert!(build_route(5, b"0\t1\n", b"0\n").is_err());
    assert!(evaluate(&source, 8, 1).is_err());
    assert!(evaluate(&source, 6145, 1000).is_err());
    assert!(verify_route(&source, &vec![0; RESULT_BYTES + 1], &evidence.envelope).is_err());
}

#[test]
fn frozen_route_graph_and_source_cut_have_checked_costs() {
    let links = include_bytes!("../../www/hardening/link.facts");
    let sources = include_bytes!("../../www/hardening/source.facts");
    let manifest: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../www/hardening/manifest.json")).unwrap();
    let mut digest = Sha256::new();
    digest.update(links);
    digest.update(sources);
    assert_eq!(
        format!("{:x}", digest.finalize()),
        manifest["graph"]["sha256"].as_str().unwrap()
    );
    let source = build_route(2048, links, sources).unwrap();
    let evidence = evaluate(&source, 6144, 16_777_216).unwrap();
    let costs = verify_route(&source, &evidence.result, &evidence.envelope).unwrap();
    assert!(costs[118] <= 7 && costs[422] <= 4);
    let edited: Vec<_> = links
        .split_inclusive(|&b| b == b'\n')
        .filter(|line| !line.starts_with(b"0\t"))
        .flatten()
        .copied()
        .collect();
    let source = build_route(2048, &edited, sources).unwrap();
    let evidence = evaluate(&source, 6144, 16_777_216).unwrap();
    let costs = verify_route(&source, &evidence.result, &evidence.envelope).unwrap();
    assert_eq!((costs[118], costs[422]), (u32::MAX, u32::MAX));
}

struct Fixture {
    source: Vec<u8>,
    model: Vec<u8>,
    families: Vec<u8>,
    required: Vec<u32>,
    candidates: Vec<u32>,
}
fn fixture() -> Fixture {
    let output = std::process::Command::new("node")
        .arg("../crates/datalog-module/tests/access-repair-source.mjs")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let fixture: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let source: Vec<u8> = serde_json::from_value(fixture["encoding"].clone()).unwrap();
    let obligations: serde_json::Value =
        serde_json::from_str(fixture["obligations"].as_str().unwrap()).unwrap();
    let required: Vec<u32> = serde_json::from_value(obligations["required"].clone()).unwrap();
    let plan = Demand::encoded_builder(&source)
        .max_rows(413656)
        .build()
        .unwrap();
    assert!(plan.workspace_bytes() <= 64 << 20);
    let mut workspace = plan.workspace().unwrap();
    plan.evaluate_into(&mut workspace).unwrap();
    let model = serde_json::to_vec(&plan.certificate(&workspace).unwrap()).unwrap();
    drop(workspace);
    drop(plan);
    let families = produce(&source, &model).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../www/hardening/manifest.json")).unwrap();
    let candidates = manifest["edits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| edit["fact_id"].as_u64().unwrap() as u32)
        .collect();
    Fixture {
        source,
        model,
        families,
        required,
        candidates,
    }
}

#[test]
fn complete_original_supports_reject_required_loss_and_changed_evidence() {
    let Fixture {
        source,
        model,
        families,
        required,
        candidates,
    } = fixture();
    let supports =
        AccessFamilies::admit(&source, &model, &families, 6, &required, &candidates).unwrap();
    assert_eq!(supports.missing(0).unwrap(), u32::MAX);
    assert_eq!(
        supports.missing((1 << 0) | (1 << 5) | (1 << 6)).unwrap(),
        u32::MAX
    );
    assert!(supports.missing(1 << 7).unwrap() < required.len() as u32 / 2);
    assert!(supports.missing(256).is_err());
    let mut bad = families.clone();
    let last = bad.len() - 1;
    bad[last] ^= 1;
    assert!(AccessFamilies::admit(&source, &model, &bad, 6, &required, &candidates).is_err());
    let admitted = datalog::decode_prepared(&source).unwrap();
    let mut omitted = ergodis::family_dense::from_bytes(&families, &admitted.source_id()).unwrap();
    omitted.members.pop();
    let omitted = ergodis::family_dense::to_bytes(&omitted).unwrap();
    assert!(AccessFamilies::admit(&source, &model, &omitted, 6, &required, &candidates).is_err());
    assert_eq!(
        required_access(&source, &model, 6, &required).unwrap(),
        u32::MAX
    );
    let (_, allocations) = allocation_counter::counted(|| {
        for _ in 0..32 {
            for mask in 0..256 {
                std::hint::black_box(supports.missing(mask).unwrap());
            }
        }
    });
    assert_eq!(allocations, 0);
}

#[test]
#[ignore = "counter-only scan guard; no operation clock"]
fn access_support_counter_guard() {
    let repeats: u32 = std::env::var("ERGODIS_SUPPORT_GUARD_REPEATS")
        .unwrap()
        .parse()
        .unwrap();
    let fixture = fixture();
    let supports = AccessFamilies::admit(
        &fixture.source,
        &fixture.model,
        &fixture.families,
        6,
        &fixture.required,
        &fixture.candidates,
    )
    .unwrap();
    drop(fixture);
    let masks = (0u32..256)
        .filter(|mask| mask.count_ones() <= 3)
        .collect::<Vec<_>>();
    assert_eq!(masks.len(), 93);
    let mut fingerprint = 0u64;
    for _ in 0..repeats {
        for &mask in &masks {
            fingerprint = fingerprint.wrapping_add(u64::from(
                std::hint::black_box(&supports)
                    .missing(std::hint::black_box(mask))
                    .unwrap(),
            ));
        }
    }
    println!("SUPPORT_GUARD {{\"repeats\":{repeats},\"masks\":93,\"fingerprint\":{fingerprint}}}");
}
