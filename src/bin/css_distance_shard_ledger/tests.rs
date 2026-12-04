use super::*;

fn encode_hex(bytes: [u8; 32]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn encode_lanes(lanes: [u64; 4]) -> String {
    let mut bytes = [0_u8; 32];
    for (chunk, lane) in bytes.chunks_exact_mut(8).zip(lanes) {
        chunk.copy_from_slice(&lane.to_le_bytes());
    }
    encode_hex(bytes)
}

fn frontier(index: u32, count: u32) -> ShardFrontierRecord {
    let mut buckets = (0..count)
        .map(|bucket| ShardFrontierRecord {
            anchor: 7,
            frontier_branches: u64::from(count) * 3,
            partition_blake3: String::new(),
            shard_branches: 3,
            shard_sum_le: encode_lanes([u64::from(bucket) + 1, 2, 3, 4]),
            shard_xor_le: encode_lanes([5, 6, 7, u64::from(bucket) + 8]),
        })
        .collect::<Vec<_>>();
    let (digest, branches) = reconstruct_frontier_digest(7, count, &buckets).unwrap();
    let digest = encode_hex(digest);
    for bucket in &mut buckets {
        bucket.frontier_branches = branches;
        bucket.partition_blake3.clone_from(&digest);
    }
    buckets[index as usize].clone()
}

fn loaded(index: u32, count: u32) -> LoadedRecord {
    LoadedRecord {
        evidence_blake3: format!("{:064x}", index + 1),
        record: ShardRecord {
            schema: EXPECTED_SCHEMA.to_owned(),
            completion_status: "complete".to_owned(),
            input_blake3: "1".repeat(64),
            problem_semantics_blake3: Some("4".repeat(64)),
            executable_blake3: "2".repeat(64),
            artifact_payload_blake3: Some("3".repeat(64)),
            search_kernel: "portable-wide".to_owned(),
            check_presentation_seed: None,
            maximum_weight: 8,
            mode: "bounded-search-shard".to_owned(),
            result_scope: "partial-shard".to_owned(),
            search_shard: Some(Shard { index, count }),
            shard_frontiers: Some(vec![frontier(index, count)]),
            search_seconds: vec![1.0],
            round_stats: vec![RoundStats {
                candidates: u64::from(index) + 10,
            }],
            result: ShardResult {
                distance: (index == 1).then_some(3),
                witness: if index == 1 { vec![0, 2, 4] } else { vec![] },
                searched_maximum_weight: 8,
                stats: ResultStats {
                    candidates: u64::from(index) + 10,
                },
            },
        },
    }
}

#[test]
fn complete_cover_is_sorted_and_aggregated() {
    let manifest = verify(vec![loaded(2, 3), loaded(0, 3), loaded(1, 3)]).unwrap();
    assert_eq!(manifest.completed_shards, 3);
    assert_eq!(manifest.aggregate_distance, Some(3));
    assert_eq!(manifest.aggregate_witness, vec![0, 2, 4]);
    assert_eq!(manifest.total_candidates, 33);
    assert_eq!(manifest.frontiers.len(), 1);
    assert_eq!(manifest.frontiers[0].anchor, 7);
    assert_eq!(manifest.frontiers[0].branches, 9);
    assert_eq!(
        manifest
            .shards
            .iter()
            .map(|entry| entry.index)
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
}

#[test]
fn missing_duplicate_and_mixed_records_fail_closed() {
    assert!(verify(vec![loaded(0, 2)]).is_err());
    assert!(verify(vec![loaded(0, 2), loaded(0, 2)]).is_err());
    let mut mixed = loaded(1, 2);
    mixed.record.maximum_weight = 10;
    assert!(verify(vec![loaded(0, 2), mixed]).is_err());
    let mut mixed_seed = loaded(1, 2);
    mixed_seed.record.check_presentation_seed = Some(7);
    assert!(verify(vec![loaded(0, 2), mixed_seed]).is_err());
}

#[test]
fn incomplete_round_and_inconsistent_witness_fail_closed() {
    let mut incomplete = loaded(1, 2);
    incomplete.record.completion_status = "interrupted".to_owned();
    assert!(verify(vec![loaded(0, 2), incomplete]).is_err());
    let mut bad_witness = loaded(1, 2);
    bad_witness.record.result.witness.pop();
    assert!(verify(vec![loaded(0, 2), bad_witness]).is_err());
}

#[test]
fn odd_requested_maximum_accepts_one_step_parity_normalization() {
    let mut left = loaded(0, 2);
    let mut right = loaded(1, 2);
    left.record.maximum_weight = 9;
    right.record.maximum_weight = 9;
    let manifest = verify(vec![left, right]).unwrap();
    assert_eq!(manifest.maximum_weight, 9);
    assert_eq!(manifest.searched_maximum_weight, 8);
}

#[test]
fn incompatible_or_invalid_effective_maxima_fail_closed() {
    let mut mixed = loaded(1, 2);
    mixed.record.result.searched_maximum_weight = 6;
    assert!(verify(vec![loaded(0, 2), mixed]).is_err());

    let mut skipped_even = loaded(0, 1);
    skipped_even.record.result.searched_maximum_weight = 7;
    assert!(verify(vec![skipped_even]).is_err());

    let mut skipped_two = loaded(0, 1);
    skipped_two.record.maximum_weight = 9;
    skipped_two.record.result.searched_maximum_weight = 7;
    assert!(verify(vec![skipped_two]).is_err());
}

#[test]
fn legacy_cover_remains_readable_and_v7_requires_semantics() {
    let mut legacy_left = loaded(0, 2);
    let mut legacy_right = loaded(1, 2);
    for record in [&mut legacy_left, &mut legacy_right] {
        record.record.schema = LEGACY_SCHEMA.to_owned();
        record.record.problem_semantics_blake3 = None;
    }
    let manifest = verify(vec![legacy_left, legacy_right]).unwrap();
    assert_eq!(manifest.schema, "ergodis-css-distance-shard-coverage-v3");
    assert_eq!(manifest.problem_semantics_blake3, None);

    let mut missing = loaded(0, 1);
    missing.record.problem_semantics_blake3 = None;
    assert!(verify(vec![missing]).is_err());
}

#[test]
fn mutated_or_cross_anchor_frontier_buckets_fail_closed() {
    let mut bad_bucket = loaded(1, 2);
    bad_bucket.record.shard_frontiers.as_mut().unwrap()[0].shard_sum_le = "f".repeat(64);
    assert!(verify(vec![loaded(0, 2), bad_bucket]).is_err());

    let mut bad_partition = loaded(1, 2);
    bad_partition.record.shard_frontiers.as_mut().unwrap()[0].partition_blake3 = "a".repeat(64);
    assert!(verify(vec![loaded(0, 2), bad_partition]).is_err());

    let mut wrong_anchor = loaded(1, 2);
    wrong_anchor.record.shard_frontiers.as_mut().unwrap()[0].anchor = 8;
    assert!(verify(vec![loaded(0, 2), wrong_anchor]).is_err());
}

fn transport_fixture() -> (CoverageManifest, Vec<u8>, Vec<u8>, Vec<u8>) {
    let source = serde_json::to_vec(&serde_json::json!({
        "coordinate_count": 6,
        "physical_checks": [[1, 3]],
        "logical_observations": [[0]]
    }))
    .unwrap();
    let target = serde_json::to_vec(&serde_json::json!({
        "coordinate_count": 6,
        "physical_checks": [[0, 4]],
        "logical_observations": [[3]]
    }))
    .unwrap();
    let source_digest = blake3::hash(&source).to_hex().to_string();
    let target_digest = blake3::hash(&target).to_hex().to_string();
    let admission = serde_json::to_vec(&serde_json::json!({
        "schema": "ergodis-css-isomorphism-admission-v1",
        "backend": "fixture",
        "source_blake3": source_digest,
        "target_blake3": target_digest,
        "coordinate_count": 6,
        "physical_rank": 1,
        "observable_rank": 2,
        "coordinate_images": [3, 4, 5, 0, 1, 2],
        "verifier": "exact-physical-and-observable-row-spaces"
    }))
    .unwrap();
    let mut manifest = verify(vec![loaded(0, 2), loaded(1, 2)]).unwrap();
    manifest.input_blake3 = blake3::hash(&source).to_hex().to_string();
    let parsed: SparseProblem = serde_json::from_slice(&source).unwrap();
    manifest.problem_semantics_blake3 = Some(
        blake3::Hash::from(
            css_search_semantics_blake3(
                &dense_matrix(&parsed.physical_checks, 6).unwrap(),
                &dense_matrix(&parsed.logical_observations, 6).unwrap(),
            )
            .unwrap(),
        )
        .to_hex()
        .to_string(),
    );
    (manifest, source, target, admission)
}

#[test]
fn exact_transport_maps_complete_cover_and_witness() {
    let (manifest, source, target, admission) = transport_fixture();
    let transported = transport_coverage(
        &manifest,
        &source,
        blake3::hash(&source).to_hex().to_string(),
        &target,
        blake3::hash(&target).to_hex().to_string(),
        &admission,
        blake3::hash(&admission).to_hex().to_string(),
    )
    .unwrap();
    assert_eq!(transported.aggregate_distance, Some(3));
    assert_eq!(transported.aggregate_witness, [1, 3, 5]);
    assert_eq!(transported.physical_rank, 1);
    assert_eq!(transported.observable_rank, 2);
}

#[test]
fn transport_rejects_forged_source_and_observable() {
    let (manifest, source, target, admission) = transport_fixture();
    assert!(transport_coverage(
        &manifest,
        &source,
        "0".repeat(64),
        &target,
        blake3::hash(&target).to_hex().to_string(),
        &admission,
        blake3::hash(&admission).to_hex().to_string(),
    )
    .is_err());

    let incompatible_target = serde_json::to_vec(&serde_json::json!({
        "coordinate_count": 6,
        "physical_checks": [[0, 4]],
        "logical_observations": [[2]]
    }))
    .unwrap();
    let mut forged: serde_json::Value = serde_json::from_slice(&admission).unwrap();
    forged["target_blake3"] =
        serde_json::Value::String(blake3::hash(&incompatible_target).to_hex().to_string());
    let forged = serde_json::to_vec(&forged).unwrap();
    assert!(transport_coverage(
        &manifest,
        &source,
        blake3::hash(&source).to_hex().to_string(),
        &incompatible_target,
        blake3::hash(&incompatible_target).to_hex().to_string(),
        &forged,
        blake3::hash(&forged).to_hex().to_string(),
    )
    .is_err());
}
