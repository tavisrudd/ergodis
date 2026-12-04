use crate::dense::header_length;
use ergodis::bounded_subset_sum::{
    BoundedSubsetSumBounds, BoundedSubsetSumCertificate, BoundedSubsetSumError,
    BoundedSubsetSumPlan,
};
use ergodis::subset_dense::{SubsetPayload, SubsetQuery, SubsetSource, DECODERS};
use ergodis::subset_sum_feasibility::{
    SubsetSumFeasibilityBounds, SubsetSumFeasibilityPlan, SubsetSumMethod,
};
use ergodis_certificate_codec::{
    write_dense, DecodeLimits, DensePayload, DenseReader, Error, Registry,
};
use serde_json::{json, Value};

fn bounds() -> BoundedSubsetSumBounds {
    BoundedSubsetSumBounds {
        maximum_items: 4096,
        maximum_sum_width: 1_048_576,
        maximum_reachability_words: 4_194_304,
        maximum_transitions: 134_217_728,
    }
}
fn limits() -> DecodeLimits {
    DecodeLimits {
        input_bytes: 4096,
        records: 64,
        nesting: 3,
        json_bytes: 8192,
    }
}
fn encode(payload: &impl DensePayload) -> Vec<u8> {
    let mut bytes = Vec::new();
    write_dense(&mut bytes, payload).unwrap();
    bytes
}
fn decode(bytes: &[u8], source: &SubsetSource) -> Result<Value, Error> {
    let mut output = Vec::new();
    let metadata = DenseReader::new(bytes).decode_json(
        &Registry::new(DECODERS)?,
        limits(),
        Some(source.identity()),
        &mut output,
    )?;
    assert_eq!(
        metadata.authority,
        ergodis_certificate_codec::Authority::None
    );
    Ok(serde_json::from_slice::<Value>(&output)?["payload"].clone())
}
fn words(value: &Value) -> Box<[u64]> {
    value["witness_words"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().parse().unwrap())
        .collect()
}
fn check_count(value: &Value, weights: &[i64], target: i64) -> Result<(), BoundedSubsetSumError> {
    assert_eq!(value["query"], "count");
    assert_eq!(value["item_count"].as_u64().unwrap(), weights.len() as u64);
    assert_eq!(
        value["target"].as_str().unwrap().parse::<i64>().unwrap(),
        target
    );
    let plan = BoundedSubsetSumPlan::compile(weights, target, bounds())?;
    let cert = BoundedSubsetSumCertificate {
        target,
        subset_count: value["subset_count"].as_str().unwrap().parse().unwrap(),
        witness_words: words(value),
    };
    plan.verify_certificate(&mut plan.workspace(), &cert)
}

pub fn count_golden_and_exact_wide_projection() {
    let source = SubsetSource::new(&[-3, 4], -3, SubsetQuery::Count).unwrap();
    let cert = BoundedSubsetSumCertificate {
        target: -3,
        subset_count: 1,
        witness_words: vec![1].into(),
    };
    let bytes = encode(&SubsetPayload::count(&source, &cert));
    let golden = [
        1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 253, 255, 255, 255, 255, 255, 255, 255, 1,
        0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(&bytes[header_length(&bytes)..], golden);
    assert_eq!(
        decode(&bytes, &source).unwrap(),
        json!({"query":"count","status":"complete","item_count":2,
        "target":"-3","feasible":true,"subset_count":"1","refusal":null,"witness_words":["1"]})
    );
    assert_eq!(
        check_count(&decode(&bytes, &source).unwrap(), &[-3, 4], -3),
        Ok(())
    );
    // Each zero-weight item is a distinct original index, including duplicates.
    let weights = [0; 53];
    let plan = BoundedSubsetSumPlan::compile(&weights, 0, bounds()).unwrap();
    let cert = plan.certificate(&mut plan.workspace()).unwrap();
    assert_eq!(cert.subset_count, 1u64 << 53);
    assert_eq!(&*cert.witness_words, &[0]);
    let source = SubsetSource::new(&weights, 0, SubsetQuery::Count).unwrap();
    let actual = decode(&encode(&SubsetPayload::count(&source, &cert)), &source).unwrap();
    assert_eq!(actual["subset_count"], (1u64 << 53).to_string());
    assert_eq!(check_count(&actual, &weights, 0), Ok(()));
}

pub fn count_results_replay_original_indices_and_negative_claims() {
    let weights = [-3, -1, 0, 2, 2, 5];
    for target in -5..=12 {
        let plan = BoundedSubsetSumPlan::compile(&weights, target, bounds()).unwrap();
        let cert = plan.certificate(&mut plan.workspace()).unwrap();
        let brute = (0u64..1 << weights.len())
            .filter(|mask| {
                weights
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask >> i & 1 != 0)
                    .map(|(_, w)| w)
                    .sum::<i64>()
                    == target
            })
            .count() as u64;
        assert_eq!(cert.subset_count, brute);
        let source = SubsetSource::new(&weights, target, SubsetQuery::Count).unwrap();
        let actual = decode(&encode(&SubsetPayload::count(&source, &cert)), &source).unwrap();
        assert_eq!(
            actual,
            json!({"query":"count","status":"complete","item_count":weights.len(),
            "target":cert.target.to_string(),"feasible":cert.subset_count>0,
            "subset_count":cert.subset_count.to_string(),"refusal":null,
            "witness_words":cert.witness_words.iter().map(u64::to_string).collect::<Vec<_>>() })
        );
        assert_eq!(check_count(&actual, &weights, target), Ok(()));
        // The count-based driver's advertised readout is also feasibility.
        let source = SubsetSource::new(&weights, target, SubsetQuery::Feasibility).unwrap();
        let projected = decode(
            &encode(&SubsetPayload::feasibility(
                &source,
                cert.subset_count > 0,
                &cert.witness_words,
            )),
            &source,
        )
        .unwrap();
        assert_eq!(projected["feasible"], cert.subset_count > 0);
        assert_eq!(projected["subset_count"], Value::Null);
        assert_eq!(words(&projected), cert.witness_words);
    }
}

pub fn feasibility_methods_preserve_empty_witness_and_original_order() {
    let inputs = [
        (vec![4, -3, 4, 2], 1),
        (vec![4, -3, 4, 2], 20),
        (vec![4, -3, 4, 2], 0),
        (vec![0; 65], 0),
        (vec![1; 65], 65),
    ];
    for (weights, target) in inputs {
        for method in [SubsetSumMethod::Bitmap, SubsetSumMethod::MeetInTheMiddle] {
            if weights.len() > 64 && method == SubsetSumMethod::MeetInTheMiddle {
                continue;
            }
            let plan = SubsetSumFeasibilityPlan::compile(
                &weights,
                target,
                SubsetSumFeasibilityBounds::default(),
                method,
            )
            .unwrap();
            let mut witness = vec![0; plan.witness_words()];
            let feasible = plan
                .solve_into(&mut plan.workspace(), &mut witness)
                .unwrap();
            let source = SubsetSource::new(&weights, target, SubsetQuery::Feasibility).unwrap();
            let actual = decode(
                &encode(&SubsetPayload::feasibility(&source, feasible, &witness)),
                &source,
            )
            .unwrap();
            assert_eq!(
                actual,
                json!({"query":"feasibility","status":"complete","item_count":weights.len(),
                "target":target.to_string(),"feasible":feasible,"subset_count":null,"refusal":null,
                "witness_words":witness.iter().map(u64::to_string).collect::<Vec<_>>() })
            );
            if feasible {
                assert_eq!(plan.verify_witness(&words(&actual)), Ok(()));
            } else {
                assert_eq!(target, 20);
                assert!(witness.iter().all(|&w| w == 0));
            }
        }
    }
}

pub fn frozen_forty_item_witness_replays_original_input() {
    let input: Value =
        serde_json::from_str(include_str!("../fixtures/subset-witness.json")).unwrap();
    let weights: Vec<i64> = serde_json::from_value(input["weights"].clone()).unwrap();
    let target = input["target"].as_i64().unwrap();
    assert_eq!(weights.len(), 40);
    let plan = SubsetSumFeasibilityPlan::compile(
        &weights,
        target,
        SubsetSumFeasibilityBounds::default(),
        SubsetSumMethod::Automatic,
    )
    .unwrap();
    let expected: Box<[u64]> = serde_json::from_value(input["witness_words"].clone()).unwrap();
    assert_eq!(plan.verify_witness(&expected), Ok(()));
    let source = SubsetSource::new(&weights, target, SubsetQuery::Feasibility).unwrap();
    let replay = decode(
        &encode(&SubsetPayload::feasibility(&source, true, &expected)),
        &source,
    )
    .unwrap();
    assert_eq!(words(&replay), expected);
    assert_eq!(plan.verify_witness(&words(&replay)), Ok(()));
    let mut witness = vec![0; plan.witness_words()];
    assert!(plan
        .solve_into(&mut plan.workspace(), &mut witness)
        .unwrap());
    assert_eq!(&*expected, witness.as_slice());
    let source = SubsetSource::new(&weights, target, SubsetQuery::Feasibility).unwrap();
    let actual = decode(
        &encode(&SubsetPayload::feasibility(&source, true, &witness)),
        &source,
    )
    .unwrap();
    assert_eq!(plan.verify_witness(&words(&actual)), Ok(()));
    assert_eq!(words(&actual), witness.into_boxed_slice());
}

pub fn refusals_preserve_no_answer_and_never_become_unsat() {
    use BoundedSubsetSumError::*;
    let errors = [
        InvalidBounds,
        InvalidWeights,
        SumRange,
        WorkLimit,
        WorkspaceShape,
        WitnessShape,
        CountOverflow,
        SnapshotVersion,
        InvalidCertificate,
        ItemLimit,
        WidthLimit,
        ReachabilityLimit,
        TransitionLimit,
        WindowLimit,
        StorageLimit,
    ];
    let empty = SubsetSource::new(&[], 0, SubsetQuery::Count).unwrap();
    assert_eq!(
        BoundedSubsetSumPlan::compile(&[], 0, bounds()).unwrap_err(),
        InvalidWeights
    );
    assert_eq!(
        SubsetSumFeasibilityPlan::compile(
            &[],
            0,
            SubsetSumFeasibilityBounds::default(),
            SubsetSumMethod::Automatic
        )
        .unwrap_err(),
        InvalidWeights
    );
    let old_refusal = encode(&SubsetPayload::refused(&empty, WorkLimit));
    let mut old_payload = [0_u8; 40];
    old_payload[0..4].copy_from_slice(&1_u32.to_le_bytes());
    old_payload[8..12].copy_from_slice(&2_u32.to_le_bytes());
    old_payload[36..40].copy_from_slice(&4_u32.to_le_bytes());
    assert_eq!(&old_refusal[header_length(&old_refusal)..], &old_payload);
    assert_eq!(
        decode(&old_refusal, &empty).unwrap()["refusal"],
        WorkLimit.to_string()
    );
    for error in errors {
        let actual = decode(&encode(&SubsetPayload::refused(&empty, error)), &empty).unwrap();
        assert_eq!(
            actual,
            json!({"query":"count","status":"refused","item_count":0,
            "target":"0","feasible":null,"subset_count":null,"refusal":error.to_string(),"witness_words":[]})
        );
    }
    let weights = [0; 64];
    let plan = BoundedSubsetSumPlan::compile(&weights, 0, bounds()).unwrap();
    let error = plan.certificate(&mut plan.workspace()).unwrap_err();
    assert_eq!(error, CountOverflow);
    let source = SubsetSource::new(&weights, 0, SubsetQuery::Count).unwrap();
    assert_eq!(
        decode(&encode(&SubsetPayload::refused(&source, error)), &source).unwrap()["feasible"],
        Value::Null
    );
    let tiny = SubsetSumFeasibilityBounds {
        maximum_bitmap_words: 0,
        maximum_half_sums: 0,
        ..SubsetSumFeasibilityBounds::default()
    };
    assert_eq!(
        SubsetSumFeasibilityPlan::compile(&[1], 1, tiny, SubsetSumMethod::Automatic).unwrap_err(),
        WorkLimit
    );
    let source = SubsetSource::new(&[1], 1, SubsetQuery::Feasibility).unwrap();
    assert_eq!(
        decode(
            &encode(&SubsetPayload::refused(&source, WorkLimit)),
            &source
        )
        .unwrap()["subset_count"],
        Value::Null
    );
}

pub fn corruption_limits_and_source_binding_remain_strict() {
    let weights = [-3, -1, 0, 2, 2, 5];
    let source = SubsetSource::new(&weights, 4, SubsetQuery::Count).unwrap();
    let plan = BoundedSubsetSumPlan::compile(&weights, 4, bounds()).unwrap();
    let cert = plan.certificate(&mut plan.workspace()).unwrap();
    let bytes = encode(&SubsetPayload::count(&source, &cert));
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
    for offset in [0, 4, 8, 12, 32, 36] {
        let mut bad = bytes.clone();
        bad[start + offset..start + offset + 4].fill(255);
        assert!(matches!(decode(&bad, &source), Err(Error::NonCanonical(_))));
    }
    let mut bad = bytes.clone();
    bad[start + 24..start + 32].fill(0);
    assert!(matches!(
        decode(&bad, &source),
        Err(Error::NonCanonical("subset result shape"))
    ));
    let mut bad = bytes.clone();
    bad[start + 47] = 128;
    assert!(matches!(
        decode(&bad, &source),
        Err(Error::NonCanonical("subset witness mask"))
    ));
    let mut bad = bytes.clone();
    bad[start + 40..start + 48].fill(0);
    let actual = decode(&bad, &source).unwrap();
    assert_eq!(
        check_count(&actual, &weights, 4),
        Err(BoundedSubsetSumError::InvalidCertificate)
    );
    let mut bad = bytes.clone();
    bad[start + 24..start + 32].copy_from_slice(&9u64.to_le_bytes());
    assert_eq!(
        check_count(&decode(&bad, &source).unwrap(), &weights, 4),
        Err(BoundedSubsetSumError::InvalidCertificate)
    );
    for limit in [
        DecodeLimits {
            records: 0,
            ..limits()
        },
        DecodeLimits {
            json_bytes: 1,
            ..limits()
        },
        DecodeLimits {
            nesting: 2,
            ..limits()
        },
    ] {
        assert!(matches!(
            DenseReader::new(&bytes[..]).decode_json(
                &Registry::new(DECODERS).unwrap(),
                limit,
                Some(source.identity()),
                &mut Vec::new()
            ),
            Err(Error::Limit(_))
        ));
    }
    let mut changed = weights;
    changed.swap(0, 1);
    assert_ne!(
        source.identity(),
        SubsetSource::new(&changed, 4, SubsetQuery::Count)
            .unwrap()
            .identity()
    );
    assert_ne!(
        source.identity(),
        SubsetSource::new(&weights, 5, SubsetQuery::Count)
            .unwrap()
            .identity()
    );
    assert_ne!(
        source.identity(),
        SubsetSource::new(&weights, 4, SubsetQuery::Feasibility)
            .unwrap()
            .identity()
    );
    let mut invalid = cert.clone();
    invalid.witness_words[0] = 1 << 63;
    let mut sink = Vec::new();
    assert!(write_dense(&mut sink, &SubsetPayload::count(&source, &invalid)).is_err());
    assert!(sink.is_empty());
    let wrong = SubsetSource::new(&weights, 5, SubsetQuery::Count).unwrap();
    assert!(matches!(
        write_dense(&mut sink, &SubsetPayload::count(&wrong, &cert)),
        Err(Error::SourceMismatch)
    ));
    assert!(sink.is_empty());
    let wrong = SubsetSource::new(&weights, 4, SubsetQuery::Feasibility).unwrap();
    assert!(write_dense(&mut sink, &SubsetPayload::count(&wrong, &cert)).is_err());
    assert!(sink.is_empty());
    let negative = SubsetPayload::feasibility(&wrong, false, &[1]);
    assert!(write_dense(&mut sink, &negative).is_err());
    assert!(sink.is_empty());
    let empty = SubsetSource::new(&[], 0, SubsetQuery::Feasibility).unwrap();
    assert!(write_dense(&mut sink, &SubsetPayload::feasibility(&empty, true, &[])).is_err());
    assert!(sink.is_empty());
}

#[cfg(target_arch = "wasm32")]
pub fn run() -> u32 {
    count_golden_and_exact_wide_projection();
    count_results_replay_original_indices_and_negative_claims();
    feasibility_methods_preserve_empty_witness_and_original_order();
    refusals_preserve_no_answer_and_never_become_unsat();
    corruption_limits_and_source_binding_remain_strict();
    frozen_forty_item_witness_replays_original_input();
    example_serde_record_round_trips_through_decoder_projection();
    feasibility_and_refusal_golden_payloads();
    direct_refusal_and_feasibility_field_refusals();
    9
}

#[path = "../../examples/negative_control_tier/record.rs"]
mod example_record;

pub fn example_serde_record_round_trips_through_decoder_projection() {
    use example_record::SolveRecord;
    for (weights, target) in [(vec![1], 1), (vec![1], 2), (vec![], 0)] {
        let compiled = SubsetSumFeasibilityPlan::compile(
            &weights,
            target,
            SubsetSumFeasibilityBounds::default(),
            SubsetSumMethod::Automatic,
        );
        let mut witness = vec![];
        let (status, answer, detail, refusal) = match &compiled {
            Ok(plan) => {
                witness.resize(plan.witness_words(), 0);
                let feasible = plan
                    .solve_into(&mut plan.workspace(), &mut witness)
                    .unwrap();
                (
                    "ok",
                    i64::from(feasible),
                    format!("width={}", weights.iter().sum::<i64>() + 1),
                    None,
                )
            }
            Err(error) => ("declined", 0, error.to_string(), Some(*error)),
        };
        // Use the same serde type that the example emits after its clock.
        let record = SolveRecord {
            row: "subset",
            side: "ergodis",
            status,
            detail: &detail,
            repetitions: 1,
            elapsed_ns: "0".into(),
            answer,
            work: 0,
            representation: 0,
            certificate_bytes: 0,
            replay_ns: "0".into(),
            peak_rss_kib: 0,
            dominance: &Value::Null,
        };
        let output = serde_json::to_vec(&record).unwrap();
        let driver: Value = serde_json::from_slice(&output).unwrap();
        let source = SubsetSource::new(&weights, target, SubsetQuery::Feasibility).unwrap();
        let payload = if driver["status"] == "declined" {
            assert_eq!(driver["detail"], refusal.unwrap().to_string());
            SubsetPayload::refused(&source, refusal.unwrap())
        } else {
            let feasible = match driver["answer"].as_i64().unwrap() {
                0 => false,
                1 => true,
                _ => panic!("not a Boolean answer"),
            };
            SubsetPayload::feasibility(&source, feasible, &witness)
        };
        let decoded = decode(&encode(&payload), &source).unwrap();
        assert_eq!(decoded["query"], "feasibility");
        assert_eq!(decoded["target"], target.to_string());
        assert_eq!(decoded["item_count"], weights.len() as u64);
        assert_eq!(decoded["subset_count"], Value::Null);
        let mut restored = record.clone();
        if decoded["status"] == "refused" {
            // The generic driver leaves its numeric default answer in place;
            // status still maps it to no answer rather than a negative result.
            assert_eq!(decoded["feasible"], Value::Null);
            restored.status = "declined";
            restored.answer = 0;
            restored.detail = decoded["refusal"].as_str().unwrap();
        } else {
            assert_eq!(decoded["refusal"], Value::Null);
            restored.status = "ok";
            restored.answer = i64::from(decoded["feasible"].as_bool().unwrap());
            assert_eq!(words(&decoded), witness.into_boxed_slice());
        }
        assert_eq!(serde_json::to_value(restored).unwrap(), driver);
    }
}

pub fn feasibility_and_refusal_golden_payloads() {
    let source = SubsetSource::new(&[4, -3], 1, SubsetQuery::Feasibility).unwrap();
    let bytes = encode(&SubsetPayload::feasibility(&source, true, &[3]));
    let golden = [
        1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(&bytes[header_length(&bytes)..], golden);
    let decoded = decode(&bytes, &source).unwrap();
    assert_eq!(decoded["feasible"], true);
    assert_eq!(words(&decoded), vec![3].into_boxed_slice());
    let source = SubsetSource::new(&[], 0, SubsetQuery::Feasibility).unwrap();
    let bytes = encode(&SubsetPayload::refused(
        &source,
        BoundedSubsetSumError::InvalidWeights,
    ));
    let golden = [
        1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 2, 0, 0, 0,
    ];
    assert_eq!(&bytes[header_length(&bytes)..], golden);
    let decoded = decode(&bytes, &source).unwrap();
    assert_eq!(decoded["status"], "refused");
    assert_eq!(decoded["feasible"], Value::Null);
    assert!(words(&decoded).is_empty());
}

pub fn direct_refusal_and_feasibility_field_refusals() {
    let source = SubsetSource::new(&[], 0, SubsetQuery::Feasibility).unwrap();
    let bytes = encode(&SubsetPayload::refused(
        &source,
        BoundedSubsetSumError::InvalidWeights,
    ));
    let start = header_length(&bytes);
    for offset in [24, 32] {
        let mut bad = bytes.clone();
        bad[start + offset] = 1;
        assert!(matches!(
            decode(&bad, &source),
            Err(Error::NonCanonical("subset refusal result"))
        ));
    }
    let mut bad = bytes.clone();
    bad[start + 36..start + 40].copy_from_slice(&16u32.to_le_bytes());
    assert!(matches!(
        decode(&bad, &source),
        Err(Error::NonCanonical("subset refusal code"))
    ));
    let source = SubsetSource::new(&[1], 1, SubsetQuery::Feasibility).unwrap();
    let mut bad = encode(&SubsetPayload::feasibility(&source, true, &[1]));
    let start = header_length(&bad);
    bad[start + 24] = 1;
    assert!(matches!(
        decode(&bad, &source),
        Err(Error::NonCanonical("subset result shape"))
    ));
}
