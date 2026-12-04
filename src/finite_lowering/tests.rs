use super::*;

fn refinement_model(impossible: bool) -> Model {
    let mut lowering: Vec<_> = (0..64).collect();
    let mut steps = vec![1; 64];
    if impossible {
        lowering.push(0);
        steps.push(2);
    }
    Model::new(1, 64, lowering, steps).unwrap()
}

fn exercise_refinements(model: &Model, impossible: bool, repeats: usize) -> [u8; 32] {
    let mut fingerprint = [0; 32];
    for _ in 0..repeats {
        let (refinements, identity) = match synthesize(std::hint::black_box(model)).unwrap() {
            Outcome::Square {
                certificate,
                checked,
                refinements,
            } => {
                assert!(!impossible);
                assert_eq!(certificate.summary_steps, [1; 64]);
                assert_eq!(checked.checked_cells(), 64);
                assert_eq!(checked.model_id(), model.id());
                assert_eq!(
                    checked.certificate_id(),
                    check::verify(model, &certificate).unwrap().certificate_id()
                );
                (refinements, checked.certificate_id())
            }
            Outcome::Impossible {
                obstruction,
                refinements,
            } => {
                assert!(impossible);
                assert_eq!(
                    obstruction,
                    Obstruction {
                        schema: 1,
                        model_id: model.id(),
                        left: 0,
                        right: 64,
                        event: 0,
                    }
                );
                check::verify_obstruction(model, &obstruction).unwrap();
                (refinements, model.id())
            }
        };
        assert_eq!(refinements.len(), 64);
        for (source, &counterexample) in refinements.iter().enumerate() {
            assert_eq!(
                counterexample,
                Counterexample {
                    source: source as u32,
                    event: 0,
                    summary: source as u32,
                    expected: 1,
                    claimed: 0,
                }
            );
        }
        fingerprint = identity;
        std::hint::black_box(refinements);
    }
    fingerprint
}

#[test]
fn refinement_traces_replay_success_and_obstruction() {
    for impossible in [false, true] {
        let model = refinement_model(impossible);
        exercise_refinements(&model, impossible, 100);
    }
}

#[test]
#[ignore]
fn refinement_counter_probe() {
    let repeats = std::env::var("ERGODIS_LOWERING_REPEATS")
        .ok()
        .map(|value| value.parse::<usize>().unwrap())
        .unwrap_or(1_000);
    let impossible = std::env::var("ERGODIS_LOWERING_CASE").as_deref() == Ok("obstruction");
    assert!(repeats > 0);
    let model = refinement_model(impossible);
    let fingerprint = exercise_refinements(&model, impossible, repeats);
    println!("READOUT obstruction={impossible} source_cells={} refinements=64 queries=65 fingerprint={fingerprint:02x?}", model.source_count());
}

#[test]
fn refinement_loops_do_not_allocate() {
    let (_, events) =
        ergodis_test_alloc::measure_allocations(refinement_traces_replay_success_and_obstruction);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn refinement_trace_preserves_the_admitted_cell_limit() {
    let model = Model::new(256, 4096, (0..4096).collect(), vec![0; 1_048_576]).unwrap();
    let (outcome, events) = ergodis_test_alloc::measure_allocations(|| synthesize(&model));
    let Outcome::Square {
        checked,
        refinements,
        ..
    } = outcome.unwrap()
    else {
        panic!("the zero transition table must commute");
    };
    assert!(refinements.is_empty());
    assert_eq!(checked.checked_cells(), 1_048_576);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    assert!(matches!(
        Model::new(256, 4097, (0..4097).collect(), vec![0; 4097 * 256]),
        Err(Error::Model)
    ));
}
