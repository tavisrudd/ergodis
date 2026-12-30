use ergodis::{
    scheduler::{WeightedParallelRepairResult, WeightedRepairChoice},
    scheduler_dominance::{DominanceCounters, DominanceMode},
    scheduler_dominance_dense::{decode_payload, replay_bytes, DominancePayload, DominanceSource},
};
use ergodis_certificate_codec::{write_dense, DecodeLimits, DenseReader, Error, Registry};

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
fn update_extent(bytes: &mut [u8], body: usize) {
    let length = (bytes.len() - body) as u64;
    bytes[24..32].copy_from_slice(&length.to_le_bytes());
}

pub fn run() -> u32 {
    let capacities = [1];
    let families = vec![vec![vec![1]], vec![vec![1]]];
    let source = DominanceSource::new(&capacities, &families).unwrap();
    let result = WeightedParallelRepairResult {
        assignment: vec![WeightedRepairChoice {
            demand: 0,
            loads: vec![1].into(),
        }]
        .into(),
        unmatched_demands: vec![1].into(),
        total_loads: vec![1].into(),
        transitions_examined: 0,
        pruning_work: 0,
        peak_pareto_states: 1,
        dominance: DominanceCounters::default(),
        dominance_layout: None,
        dominance_layer_starts: vec![].into(),
        dominance_witnesses: vec![].into(),
        count_bound: Default::default(),
    };
    // The format has no place for the proof of a depth-first answer.
    let mut searched = result.clone();
    searched.count_bound.exhausted = 1;
    assert!(matches!(
        DominancePayload::new(&source, &searched, DominanceMode::Legacy),
        Err(Error::Refused(_))
    ));
    let payload = DominancePayload::new(&source, &result, DominanceMode::Legacy).unwrap();
    let mut original = Vec::new();
    write_dense(&mut original, &payload).unwrap();
    let body = u32::from_le_bytes(original[12..16].try_into().unwrap()) as usize;
    let limits = DecodeLimits {
        input_bytes: 4096,
        records: 4096,
        nesting: 16,
        json_bytes: 4096,
    };
    replay_bytes(&original, &capacities, &families, limits).unwrap();

    // Keep the original family digest and source identity while omitting one demand.
    let mut lowered = original.clone();
    put32(&mut lowered, body + 8, 1);
    put32(&mut lowered, body + 20, 0);
    lowered.truncate(lowered.len() - 4);
    update_extent(&mut lowered, body);
    decode_payload(&lowered, limits).unwrap();
    let mut json = Vec::new();
    DenseReader::new(lowered.as_slice())
        .decode_json(
            &Registry::new(&ergodis::scheduler_dominance_dense::DECODERS).unwrap(),
            limits,
            None,
            &mut json,
        )
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(json["payload"]["complete"], true);
    assert!(matches!(
        replay_bytes(&lowered, &capacities, &families, limits),
        Err(Error::NonCanonical("dominance source family count"))
    ));

    // A structurally valid partition can still name a nonexistent original family.
    let mut inflated = original.clone();
    put32(&mut inflated, body + 8, 3);
    put32(&mut inflated, body + 20, 2);
    put32(&mut inflated, body + 132, 2);
    let unmatched = inflated.len() - 4;
    put32(&mut inflated, unmatched, 0);
    inflated.extend_from_slice(&1u32.to_le_bytes());
    update_extent(&mut inflated, body);
    decode_payload(&inflated, limits).unwrap();
    assert!(matches!(
        replay_bytes(&inflated, &capacities, &families, limits),
        Err(Error::NonCanonical("dominance source family count"))
    ));
    2
}
