use super::*;
use crate::observational::{compile_observational, GeneratorSpec};

#[test]
fn flat_dag_replays_and_verifies() {
    let mut arena = ProvenanceArena::default();
    let left = arena.push(1, &[10], &[]).unwrap();
    let right = arena.push(1, &[20], &[]).unwrap();
    let root = arena.push(2, &[30, 40], &[left, right]).unwrap();
    arena.verify().unwrap();
    let view = arena.get(root).unwrap();
    assert_eq!(view.kind(), 2);
    assert_eq!(view.payload(), [30, 40]);
    assert_eq!(view.children().collect::<Vec<_>>(), [left, right]);
}

#[test]
fn rejects_forward_edges_and_corruption() {
    let mut arena = ProvenanceArena::default();
    let imaginary = ProvenanceId(0);
    assert_eq!(
        arena.push(1, &[], &[imaginary]),
        Err(ProvenanceError::UnknownChild { child: 0 })
    );
    let root = arena.push(1, &[7], &[]).unwrap();
    arena.nodes[root.0 as usize].payload_start = u32::MAX;
    assert!(matches!(
        arena.verify(),
        Err(ProvenanceError::Corrupt { .. })
    ));
}

#[test]
fn replay_sidecar_binds_profile_adapter_and_concrete_trace() {
    let presentation = FinitePresentation::new(
        [2],
        vec![0, 1],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: vec![0, 1].into_boxed_slice(),
        }],
    )
    .unwrap();
    let compiled = compile_observational(&presentation).unwrap();
    let mut sidecar = ReplaySidecar::new(presentation.fingerprint(), 7, 9);
    let root = sidecar.arena_mut().push(11, &[0], &[]).unwrap();
    sidecar.bind(0, &[0], 0, 0, Some(root)).unwrap();
    sidecar.verify(7, &presentation, &compiled).unwrap();

    let mut wrong_profile = sidecar.clone();
    wrong_profile.fingerprint.low ^= 1;
    assert_eq!(
        wrong_profile.verify(7, &presentation, &compiled),
        Err(ReplayError::PresentationMismatch)
    );
    assert_eq!(
        sidecar.verify(8, &presentation, &compiled),
        Err(ReplayError::AdapterId)
    );

    let mut wrong_generator = sidecar.clone();
    wrong_generator.paths[0] = u32::MAX;
    assert!(matches!(
        wrong_generator.verify(7, &presentation, &compiled),
        Err(ReplayError::Record { .. })
    ));

    let mut missing_witness = sidecar.clone();
    missing_witness.records[0].provenance = NO_PROVENANCE;
    assert!(matches!(
        missing_witness.verify(7, &presentation, &compiled),
        Err(ReplayError::Record { .. })
    ));

    let mut wrong_observation = sidecar;
    wrong_observation.records[0].observation = 1;
    assert!(matches!(
        wrong_observation.verify(7, &presentation, &compiled),
        Err(ReplayError::Record { .. })
    ));
}
