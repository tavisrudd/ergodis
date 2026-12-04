use crate::dense::header_length;
use ergodis::scheduler_bound::{
    solve_certified, verify_certificate, BoundChoice, CertifiedSchedule,
};
use ergodis::scheduler_dense::{root_source_identity, RootPayload, DECODERS};
use ergodis_certificate_codec::{write_dense, DecodeLimits, DenseReader, Error, Registry};
use serde_json::{json, Value};

fn limits() -> DecodeLimits {
    DecodeLimits {
        input_bytes: 1_000_000,
        records: 100_000,
        nesting: 5,
        json_bytes: 2_000_000,
    }
}
fn encode(payload: &impl ergodis_certificate_codec::DensePayload) -> Vec<u8> {
    let mut bytes = Vec::new();
    write_dense(&mut bytes, payload).unwrap();
    bytes
}
fn decode(bytes: &[u8], source: &[u8; 32]) -> Result<Value, Error> {
    let mut output = Vec::new();
    let metadata = DenseReader::new(bytes).decode_json(
        &Registry::new(DECODERS)?,
        limits(),
        Some(source),
        &mut output,
    )?;
    assert_eq!(
        metadata.authority,
        ergodis_certificate_codec::Authority::None
    );
    Ok(serde_json::from_slice::<Value>(&output)?["payload"].clone())
}
fn choices(value: &Value) -> Vec<BoundChoice> {
    value["assignment"]
        .as_array()
        .unwrap()
        .iter()
        .map(|choice| BoundChoice {
            demand: choice["demand"].as_u64().unwrap() as u32,
            option: choice["option"].as_u64().unwrap() as u32,
        })
        .collect()
}
fn prices(value: &Value) -> Vec<i64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap().parse().unwrap())
        .collect()
}
fn triangle_pair() -> (Vec<u32>, Vec<Vec<Vec<u32>>>) {
    (
        vec![1; 6],
        vec![
            vec![vec![1, 1, 0, 0, 0, 0]],
            vec![vec![1, 0, 1, 0, 0, 0]],
            vec![vec![0, 1, 1, 0, 0, 0]],
            vec![vec![0, 0, 0, 1, 1, 0]],
            vec![vec![0, 0, 0, 1, 0, 1]],
            vec![vec![0, 0, 0, 0, 1, 1]],
        ],
    )
}

pub fn root_golden_payload_and_wide_json_projection() {
    let source = root_source_identity(&[1], &[vec![vec![1]]]).unwrap();
    let result = CertifiedSchedule {
        assignment: vec![BoundChoice {
            demand: 0,
            option: 0,
        }],
        multipliers: vec![0],
        root_bound: 1,
        certified: true,
        nodes: u64::MAX,
    };
    let bytes = encode(&RootPayload::new(source, &result));
    let payload: &[u8] = &[
        1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255,
        255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(&bytes[header_length(&bytes)..], payload);
    assert_eq!(
        decode(&bytes, &source).unwrap(),
        json!({
            "answer":1, "root_bound":1, "certified":true, "work":u64::MAX.to_string(),
            "multipliers":["0"], "assignment":[{"demand":0,"option":0}],
        })
    );
    assert_eq!(
        verify_certificate(
            &[1],
            &[vec![vec![1]]],
            &result.multipliers,
            &result.assignment
        ),
        Ok(1)
    );
}

pub fn root_actual_certified_and_uncertified_results_preserve_every_result_field() {
    for (capacities, families) in [
        (vec![1], vec![vec![vec![1]]]),
        triangle_pair(),
        (vec![], vec![]),
    ] {
        let source = root_source_identity(&capacities, &families).unwrap();
        let result = solve_certified(&capacities, &families, 500).unwrap();
        let actual = decode(&encode(&RootPayload::new(source, &result)), &source).unwrap();
        let expected = json!({
            "answer":result.repaired_count(), "work":result.nodes.to_string(),
            "root_bound":result.root_bound, "certified":result.certified,
            "multipliers":result.multipliers.iter().map(i64::to_string).collect::<Vec<_>>(),
            "assignment":result.assignment.iter().map(|c| json!({"demand":c.demand,"option":c.option})).collect::<Vec<_>>(),
        });
        assert_eq!(actual, expected);
        let checked = verify_certificate(
            &capacities,
            &families,
            &prices(&actual["multipliers"]),
            &choices(&actual),
        );
        assert_eq!(checked.is_ok(), result.certified);
        if capacities.len() == 6 {
            assert!(!result.certified);
        } else {
            assert!(result.certified);
        }
    }
}

pub fn root_refuses_corrupt_framing_counts_prices_status_and_assignment() {
    let (capacities, families) = triangle_pair();
    let source = root_source_identity(&capacities, &families).unwrap();
    let result = solve_certified(&capacities, &families, 500).unwrap();
    let bytes = encode(&RootPayload::new(source, &result));
    let start = header_length(&bytes);
    for length in 0..bytes.len() {
        assert!(matches!(
            decode(&bytes[..length], &source),
            Err(Error::Truncated)
        ));
    }
    let mut bad = bytes.clone();
    bad[32] ^= 1;
    assert!(matches!(decode(&bad, &source), Err(Error::SourceMismatch)));
    let mut bad = bytes.clone();
    bad[start + 4..start + 8].fill(255);
    assert!(matches!(decode(&bad, &source), Err(Error::Limit(_))));
    let mut bad = bytes.clone();
    bad[start + 8..start + 12].copy_from_slice(&65u32.to_le_bytes());
    assert!(matches!(decode(&bad, &source), Err(Error::Limit(_))));
    let mut bad = bytes.clone();
    bad[start + 12..start + 16].copy_from_slice(&1u32.to_le_bytes());
    assert!(matches!(
        decode(&bad, &source),
        Err(Error::NonCanonical("root certification status"))
    ));
    let mut bad = bytes.clone();
    bad[start + 16] = 2;
    assert!(matches!(decode(&bad, &source), Err(Error::NonCanonical(_))));
    let mut bad = bytes.clone();
    bad[start + 17] = 1;
    assert!(matches!(decode(&bad, &source), Err(Error::Reserved)));
    let mut bad = bytes.clone();
    bad[start + 40..start + 44].fill(0);
    assert!(matches!(
        decode(&bad, &source),
        Err(Error::NonCanonical("assignment order"))
    ));
    {
        let mut invalid = result.clone();
        invalid.multipliers[0] = -1;
        let mut sink = Vec::new();
        assert!(write_dense(&mut sink, &RootPayload::new(source, &invalid)).is_err());
        assert!(sink.is_empty());
    }
    let mut invalid = result.clone();
    invalid.assignment.reverse();
    let mut sink = Vec::new();
    assert!(write_dense(&mut sink, &RootPayload::new(source, &invalid)).is_err());
    assert!(sink.is_empty());
    let price_start = start + 32 + result.assignment.len() * 8;
    let mut bad = bytes.clone();
    bad[price_start..price_start + 8].fill(255);
    assert!(matches!(
        decode(&bad, &source),
        Err(Error::NonCanonical("scheduling price range"))
    ));
    // A positive, well-framed false witness still has no authority.
    let good = solve_certified(&[1], &[vec![vec![1]]], 500).unwrap();
    let binding = root_source_identity(&[1], &[vec![vec![1]]]).unwrap();
    let mut bad = encode(&RootPayload::new(binding, &good));
    let start = header_length(&bad);
    bad[start + 36..start + 40].copy_from_slice(&1u32.to_le_bytes());
    let false_claim = decode(&bad, &binding).unwrap();
    assert!(verify_certificate(
        &[1],
        &[vec![vec![1]]],
        &prices(&false_claim["multipliers"]),
        &choices(&false_claim)
    )
    .is_err());
}

pub fn root_source_binding_includes_order_dimensions_counts_and_loads() {
    let capacities = [2, 3];
    let families = vec![vec![vec![1, 0], vec![0, 2]], vec![vec![1, 1]]];
    let original = root_source_identity(&capacities, &families).unwrap();
    let mut changed = families.clone();
    changed.swap(0, 1);
    assert_ne!(
        original,
        root_source_identity(&capacities, &changed).unwrap()
    );
    let mut changed = families.clone();
    changed[0].swap(0, 1);
    assert_ne!(
        original,
        root_source_identity(&capacities, &changed).unwrap()
    );
    let mut changed = families.clone();
    changed[0][0][0] += 1;
    assert_ne!(
        original,
        root_source_identity(&capacities, &changed).unwrap()
    );
    assert_ne!(original, root_source_identity(&[3, 2], &families).unwrap());
    assert!(root_source_identity(&[1], &[vec![]]).is_err());
    assert!(root_source_identity(&[1], &[vec![vec![]]]).is_err());
    assert!(root_source_identity(&[1; 65], &[]).is_err());
    let malformed = CertifiedSchedule {
        assignment: vec![],
        multipliers: vec![],
        root_bound: 1,
        certified: true,
        nodes: 0,
    };
    assert!(matches!(
        write_dense(&mut Vec::new(), &RootPayload::new(original, &malformed)),
        Err(Error::NonCanonical(_))
    ));
}

use ergodis::scheduler_dense::PartitionPayload;
use ergodis::scheduler_partition::{
    produce_partition, verify_partition, PartitionCertificate, PartitionError, PartitionLimits,
    PartitionNode, PartitionOutcome, PartitionSource, PartitionWorkspace,
};

fn partition_limits() -> PartitionLimits {
    PartitionLimits {
        nodes: 4095,
        depth: 4096,
        bytes: 4 * 1024 * 1024,
        fitting_passes: 50,
    }
}
fn check_partition_json(source: &PartitionSource, decoded: &Value) -> Result<u32, PartitionError> {
    let assignment = choices(decoded);
    let nodes: Vec<_> = decoded["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| PartitionNode {
            parent: r["parent"].as_u64().unwrap() as u32,
            demand: r["demand"].as_u64().unwrap() as u16,
            option: r["option"].as_u64().unwrap() as u16,
            kind: r["kind"].as_u64().unwrap() as u8,
            side: r["side"].as_u64().unwrap() as u8,
            reserved: [0; 22],
        })
        .collect();
    let prices: Vec<[i64; 8]> = decoded["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| prices(&r["prices"]).try_into().unwrap())
        .collect();
    let proof = PartitionCertificate {
        source: source.fingerprint(),
        nodes: &nodes,
        prices: &prices,
        assignment: &assignment,
    };
    verify_partition(
        source,
        &proof,
        &mut PartitionWorkspace::new(partition_limits()).unwrap(),
    )
}

pub fn partition_golden_payload_and_full_original_assignment() {
    let source = PartitionSource::new(&[1], &[vec![vec![1]]]).unwrap();
    let assignment = [BoundChoice {
        demand: 0,
        option: 0,
    }];
    let mut producer = PartitionWorkspace::new(partition_limits()).unwrap();
    assert_eq!(
        produce_partition(&source, &assignment, &mut producer),
        Ok(PartitionOutcome::Complete)
    );
    let proof = producer.certificate(&source, &assignment).unwrap();
    let bytes = encode(&PartitionPayload::complete(&proof));
    let mut expected = vec![
        1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    ];
    expected.extend([0; 8]);
    expected.extend([255, 255, 255, 255, 0, 0, 0, 0, 2, 0]);
    expected.extend([0; 86]);
    assert_eq!(&bytes[header_length(&bytes)..], expected);
    let actual = decode(&bytes, &source.fingerprint()).unwrap();
    assert_eq!(
        actual,
        json!({"complete":true,"outcome":"Complete","answer":1,"nodes":1,
            "assignment":[{"demand":0,"option":0}],
            "records":[{"parent":u32::MAX,"kind":2,"side":0,"demand":0,"option":0,"prices":["0","0","0","0","0","0","0","0"]}],
        })
    );
    assert_eq!(check_partition_json(&source, &actual), Ok(1));
}

pub fn partition_frozen_trees_preserve_every_record_price_and_choice() {
    let inputs: Value =
        serde_json::from_str(include_str!("../fixtures/scheduler-partition.json")).unwrap();
    for input in inputs.as_array().unwrap() {
        let capacities: Vec<u32> = serde_json::from_value(input["capacities"].clone()).unwrap();
        let families: Vec<Vec<Vec<u32>>> =
            serde_json::from_value(input["families"].clone()).unwrap();
        let assignment = choices(input);
        let source = PartitionSource::new(&capacities, &families).unwrap();
        let mut producer = PartitionWorkspace::new(partition_limits()).unwrap();
        assert_eq!(
            produce_partition(&source, &assignment, &mut producer),
            Ok(PartitionOutcome::Complete)
        );
        let proof = producer.certificate(&source, &assignment).unwrap();
        let actual = decode(
            &encode(&PartitionPayload::complete(&proof)),
            &source.fingerprint(),
        )
        .unwrap();
        let expected = json!({"complete":true,"outcome":"Complete","answer":assignment.len(),"nodes":proof.nodes.len(),
            "assignment":input["assignment"],
            "records":proof.nodes.iter().zip(proof.prices).map(|(node,prices)| json!({
                "parent":node.parent,"side":node.side,"kind":node.kind,"demand":node.demand,"option":node.option,
                "prices":prices.iter().map(i64::to_string).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        });
        assert_eq!(actual, expected, "{}", input["row"]);
        assert_eq!(
            check_partition_json(&source, &actual),
            Ok(assignment.len() as u32)
        );
    }
}

pub fn partition_exhaustion_is_explicit_and_resource_refusals_remain_errors() {
    let (capacities, families) = triangle_pair();
    let source = PartitionSource::new(&capacities, &families).unwrap();
    let assignment = [
        BoundChoice {
            demand: 0,
            option: 0,
        },
        BoundChoice {
            demand: 3,
            option: 0,
        },
    ];
    for envelope in [
        PartitionLimits {
            nodes: 1,
            ..partition_limits()
        },
        PartitionLimits {
            depth: 0,
            ..partition_limits()
        },
    ] {
        let mut producer = PartitionWorkspace::new(envelope).unwrap();
        assert_eq!(
            produce_partition(&source, &assignment, &mut producer),
            Ok(PartitionOutcome::Exhausted)
        );
        assert!(producer.certificate(&source, &assignment).is_none());
        let payload = PartitionPayload::exhausted(&source, &assignment, producer.nodes() as u32);
        let bytes = encode(&payload);
        assert_eq!(bytes.len() - header_length(&bytes), 40);
        assert_eq!(
            decode(&bytes, &source.fingerprint()).unwrap(),
            json!({
                "complete":false,"outcome":"Exhausted","answer":2,"nodes":producer.nodes(),"records":[],
                "assignment":[{"demand":0,"option":0},{"demand":3,"option":0}],
            })
        );
    }
    assert!(matches!(
        PartitionWorkspace::new(PartitionLimits {
            bytes: 1,
            ..partition_limits()
        }),
        Err(PartitionError::Limit)
    ));
    assert!(matches!(
        PartitionSource::new(&[1; 9], &[]),
        Err(PartitionError::SourceLimit)
    ));
    let bad_assignment = [assignment[0], assignment[0]];
    assert_eq!(
        produce_partition(
            &source,
            &bad_assignment,
            &mut PartitionWorkspace::new(partition_limits()).unwrap()
        ),
        Err(PartitionError::InvalidAssignment)
    );
    let mut sink = Vec::new();
    assert!(write_dense(
        &mut sink,
        &PartitionPayload::exhausted(&source, &assignment, 0)
    )
    .is_err());
    assert!(sink.is_empty());
}

pub fn partition_refuses_corrupt_counts_tree_links_reserved_bytes_and_prices() {
    let (capacities, families) = triangle_pair();
    let source = PartitionSource::new(&capacities, &families).unwrap();
    let assignment = [
        BoundChoice {
            demand: 0,
            option: 0,
        },
        BoundChoice {
            demand: 3,
            option: 0,
        },
    ];
    let mut producer = PartitionWorkspace::new(partition_limits()).unwrap();
    assert_eq!(
        produce_partition(&source, &assignment, &mut producer),
        Ok(PartitionOutcome::Complete)
    );
    let proof = producer.certificate(&source, &assignment).unwrap();
    assert!(proof.nodes.len() > 1);
    let bytes = encode(&PartitionPayload::complete(&proof));
    let start = header_length(&bytes);
    let first = start + 24 + assignment.len() * 8;
    for length in 0..bytes.len() {
        assert!(matches!(
            decode(&bytes[..length], &source.fingerprint()),
            Err(Error::Truncated)
        ));
    }
    let mut bad = bytes.clone();
    bad[32] ^= 1;
    assert!(matches!(
        decode(&bad, &source.fingerprint()),
        Err(Error::SourceMismatch)
    ));
    for offset in [4, 12, 16] {
        let mut bad = bytes.clone();
        bad[start + offset..start + offset + 4].fill(255);
        assert!(matches!(
            decode(&bad, &source.fingerprint()),
            Err(Error::NonCanonical(_))
        ));
    }
    let mut bad = bytes.clone();
    bad[start + 8..start + 12].fill(255);
    assert!(matches!(
        decode(&bad, &source.fingerprint()),
        Err(Error::Limit(_))
    ));
    let mut bad = bytes.clone();
    bad[start + 20] = 1;
    assert!(matches!(
        decode(&bad, &source.fingerprint()),
        Err(Error::Reserved)
    ));
    let mut bad = bytes.clone();
    bad[first + 10] = 1;
    assert!(matches!(
        decode(&bad, &source.fingerprint()),
        Err(Error::Reserved)
    ));
    let mut bad = bytes.clone();
    bad[first + 96..first + 100].copy_from_slice(&1u32.to_le_bytes());
    assert!(matches!(
        decode(&bad, &source.fingerprint()),
        Err(Error::NonCanonical("partition record"))
    ));
    let mut bad = bytes.clone();
    bad[first + 8] = 2;
    assert!(matches!(
        decode(&bad, &source.fingerprint()),
        Err(Error::NonCanonical("partition child coverage"))
    ));
    let mut bad = bytes.clone();
    bad[first + 32..first + 40].fill(255);
    assert!(matches!(
        decode(&bad, &source.fingerprint()),
        Err(Error::NonCanonical("scheduling price range"))
    ));
    let mut invalid_nodes = proof.nodes.to_vec();
    invalid_nodes[0].reserved[0] = 1;
    let invalid = PartitionCertificate {
        source: proof.source,
        nodes: &invalid_nodes,
        prices: proof.prices,
        assignment: proof.assignment,
    };
    let mut sink = Vec::new();
    assert!(matches!(
        write_dense(&mut sink, &PartitionPayload::complete(&invalid)),
        Err(Error::Reserved)
    ));
    assert!(sink.is_empty());
    invalid_nodes[0].reserved[0] = 0;
    invalid_nodes[0].side = 1;
    let invalid = PartitionCertificate {
        source: proof.source,
        nodes: &invalid_nodes,
        prices: proof.prices,
        assignment: proof.assignment,
    };
    assert!(write_dense(&mut sink, &PartitionPayload::complete(&invalid)).is_err());
    assert!(sink.is_empty());
    let mut invalid_prices = proof.prices.to_vec();
    invalid_prices[0][0] = -1;
    let invalid = PartitionCertificate {
        source: proof.source,
        nodes: proof.nodes,
        prices: &invalid_prices,
        assignment: proof.assignment,
    };
    assert!(write_dense(&mut sink, &PartitionPayload::complete(&invalid)).is_err());
    assert!(sink.is_empty());
    let incomplete = PartitionCertificate {
        nodes: &proof.nodes[..proof.nodes.len() - 1],
        prices: &proof.prices[..proof.prices.len() - 1],
        ..proof
    };
    assert!(matches!(
        decode(
            &encode(&PartitionPayload::complete(&incomplete)),
            &source.fingerprint()
        ),
        Err(Error::NonCanonical("partition child coverage"))
    ));
}

pub fn partition_false_but_well_framed_prices_and_assignment_fail_existing_checker() {
    let source = PartitionSource::new(&[0], &[vec![vec![1]]]).unwrap();
    let mut producer = PartitionWorkspace::new(partition_limits()).unwrap();
    assert_eq!(
        produce_partition(&source, &[], &mut producer),
        Ok(PartitionOutcome::Complete)
    );
    let proof = producer.certificate(&source, &[]).unwrap();
    let bytes = encode(&PartitionPayload::complete(&proof));
    let actual = decode(&bytes, &source.fingerprint()).unwrap();
    assert_eq!(check_partition_json(&source, &actual), Ok(0));
    let start = header_length(&bytes);
    let mut bad = bytes.clone();
    bad[start + 24 + 32..start + 24 + 96].fill(0);
    let actual = decode(&bad, &source.fingerprint()).unwrap();
    assert_eq!(
        check_partition_json(&source, &actual),
        Err(PartitionError::InvalidLeaf)
    );

    let source = PartitionSource::new(&[1], &[vec![vec![1]]]).unwrap();
    let assignment = [BoundChoice {
        demand: 0,
        option: 0,
    }];
    assert_eq!(
        produce_partition(&source, &assignment, &mut producer),
        Ok(PartitionOutcome::Complete)
    );
    let proof = producer.certificate(&source, &assignment).unwrap();
    let mut bad = encode(&PartitionPayload::complete(&proof));
    let start = header_length(&bad);
    bad[start + 28..start + 32].copy_from_slice(&1u32.to_le_bytes());
    let actual = decode(&bad, &source.fingerprint()).unwrap();
    assert_eq!(
        check_partition_json(&source, &actual),
        Err(PartitionError::InvalidAssignment)
    );
}

#[cfg(target_arch = "wasm32")]
pub fn run() -> u32 {
    root_golden_payload_and_wide_json_projection();
    root_actual_certified_and_uncertified_results_preserve_every_result_field();
    root_refuses_corrupt_framing_counts_prices_status_and_assignment();
    root_source_binding_includes_order_dimensions_counts_and_loads();
    partition_golden_payload_and_full_original_assignment();
    partition_frozen_trees_preserve_every_record_price_and_choice();
    partition_exhaustion_is_explicit_and_resource_refusals_remain_errors();
    partition_refuses_corrupt_counts_tree_links_reserved_bytes_and_prices();
    partition_false_but_well_framed_prices_and_assignment_fail_existing_checker();
    9
}
