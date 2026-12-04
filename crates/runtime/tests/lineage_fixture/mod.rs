use ergodis_contract::SearchMode;
use ergodis_runtime::run_record::{ContentRef, ReferenceKind, RunId, RunRecord, RunSpec};
use uuid::Uuid;

pub fn run_id(seed: u8) -> RunId {
    let mut bytes = [seed; 16];
    bytes[0] = 1;
    bytes[6] = 0x70 | (seed & 0x0f);
    bytes[8] = 0x80 | (seed & 0x3f);
    RunId::new(Uuid::from_bytes(bytes)).unwrap()
}

pub fn records(count: u8) -> Vec<RunRecord> {
    let reference = |kind, payload: &[u8]| ContentRef::new(kind, "json", payload).unwrap();
    let spec = RunSpec::new(
        SearchMode::ProofGenerating,
        reference(ReferenceKind::Model, b"model"),
        reference(ReferenceKind::Query, b"query"),
        reference(ReferenceKind::Representation, b"representation"),
        reference(ReferenceKind::Semantics, b"semantics"),
        vec![],
    )
    .unwrap();
    let mut records = Vec::new();
    let mut latest = Vec::new();
    for i in 0..count {
        let source = reference(ReferenceKind::SourceState, &[i]);
        let start = if i == 0 {
            RunRecord::start(run_id(i), &spec, source, None, vec![]).unwrap()
        } else {
            RunRecord::fork(
                run_id(i),
                &latest[usize::from((i - 1) / 2)],
                &spec,
                source,
                None,
                vec![],
            )
            .unwrap()
        };
        let update = RunRecord::update(
            &start,
            reference(ReferenceKind::SourceState, &[i, 1]),
            reference(ReferenceKind::Event, &[i]),
            None,
            vec![],
        )
        .unwrap();
        records.push(start);
        records.push(update.clone());
        latest.push(update);
    }
    records
}
