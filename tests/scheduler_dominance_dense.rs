use ergodis::{
    scheduler::WeightedRepairProblem,
    scheduler_dominance::DominanceMode,
    scheduler_dominance_dense::{self, DominancePayload, DominanceSource},
};
use ergodis_certificate_codec::{write_dense, DecodeLimits, DenseReader, Registry};

#[test]
fn public_adapter_retains_and_replays_every_sparse_dominance_record() {
    let capacities = vec![12; 4];
    let mut state = 0u64;
    let mut next = || {
        state = state.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((z ^ (z >> 31)) % 6 + 1) as u32
    };
    let families = (0..8)
        .map(|_| (0..3).map(|_| (0..4).map(|_| next()).collect()).collect())
        .collect::<Vec<_>>();
    let source = DominanceSource::new(&capacities, &families).unwrap();
    let limits = DecodeLimits {
        input_bytes: 1 << 24,
        records: 1 << 20,
        nesting: 32,
        json_bytes: 1 << 24,
    };
    for mode in [
        DominanceMode::Legacy,
        DominanceMode::Exact,
        DominanceMode::ClampedSuffix,
    ] {
        let mut plan = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        plan.set_dominance_mode(mode);
        let result = plan.solve().unwrap();
        if mode != DominanceMode::Legacy {
            assert!(!result.dominance_witnesses.is_empty());
        }
        let payload = DominancePayload::new(&source, &result, mode).unwrap();
        let mut bytes = Vec::new();
        write_dense(&mut bytes, &payload).unwrap();
        scheduler_dominance_dense::replay_bytes(&bytes, &capacities, &families, limits).unwrap();
        let decoded = scheduler_dominance_dense::decode_payload(&bytes, limits).unwrap();
        let mut again = Vec::new();
        write_dense(&mut again, &decoded).unwrap();
        assert_eq!(bytes, again);
        let mut json = Vec::new();
        DenseReader::new(bytes.as_slice())
            .decode_json(
                &Registry::new(&scheduler_dominance_dense::DECODERS).unwrap(),
                limits,
                None,
                &mut json,
            )
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(
            json["payload"]["dominance"]["witnesses"]
                .as_array()
                .unwrap()
                .len(),
            result.dominance_witnesses.len()
        );
        let mut wrong = capacities.clone();
        wrong[0] += 1;
        assert!(
            scheduler_dominance_dense::replay_bytes(&bytes, &wrong, &families, limits).is_err()
        );
    }
}

#[path = "support/scheduler_dominance_dense.rs"]
mod corrupt_source;

#[test]
fn decoded_family_counts_cannot_replace_the_original_source() {
    assert_eq!(corrupt_source::run(), 2);
}
