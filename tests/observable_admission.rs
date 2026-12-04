use ergodis::observable_admission::{AdmissionError, ValidatedQuotient};
use ergodis::observational::{compile_observational, FinitePresentation, GeneratorSpec};

fn fixture() -> FinitePresentation {
    FinitePresentation::new(
        [4],
        [0, 0, 1, 1],
        [
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: [1, 0, 3, 2].into(),
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: [2, 3, 0, 1].into(),
            },
        ],
    )
    .unwrap()
}

#[test]
fn compatible_observable_replays_concrete_trajectory_through_quotient() {
    let presentation = fixture();
    let compiled = compile_observational(&presentation).unwrap();
    let quotient = ValidatedQuotient::new(&presentation, &compiled).unwrap();
    let admitted = quotient.admit(&[10, 10, 20, 20]).unwrap();

    for class in 0..compiled.metrics().classes as u32 {
        let representative = compiled.class_representatives()[class as usize];
        assert_eq!(
            admitted.output(class),
            Some([10, 10, 20, 20][representative as usize])
        );
    }

    let transitions = [[1_u32, 0, 3, 2], [2, 3, 0, 1]];
    for initial in 0..4_u32 {
        for length in 0..=6_u32 {
            for encoded in 0..(1_u32 << length) {
                let mut state = initial;
                for step in 0..length {
                    let generator = ((encoded >> step) & 1) as usize;
                    let class = compiled.state_classes()[state as usize];
                    assert_eq!(
                        admitted.output(class),
                        Some([10, 10, 20, 20][state as usize])
                    );
                    let next = transitions[generator][state as usize];
                    let next_class = compiled.state_classes()[next as usize];
                    assert_eq!(
                        admitted.transition(generator as u32, class),
                        Some(next_class)
                    );
                    assert_eq!(presentation.transition(generator as u32, state), Some(next));
                    state = next;
                }
                let class = compiled.state_classes()[state as usize];
                assert_eq!(
                    admitted.output(class),
                    Some([10, 10, 20, 20][state as usize])
                );
            }
        }
    }

    let mut mutable_values = vec![30, 30, 40, 40];
    let snapshot = quotient.admit(&mutable_values).unwrap();
    mutable_values.fill(99);
    assert_eq!(snapshot.output(0), Some(30));
    assert_eq!(snapshot.output(1), Some(40));
    let coarser = quotient.admit(&[7, 7, 7, 7]).unwrap();
    assert_eq!(coarser.output(0), Some(7));
    assert_eq!(coarser.output(1), Some(7));
}

#[test]
fn finer_observable_is_rejected_with_distinguishing_states() {
    let presentation = fixture();
    let compiled = compile_observational(&presentation).unwrap();
    let quotient = ValidatedQuotient::new(&presentation, &compiled).unwrap();
    match quotient.admit(&[0, 1, 2, 3]) {
        Err(AdmissionError::DistinguishingStates {
            class,
            left,
            right,
            left_value,
            right_value,
            ..
        }) => {
            assert_eq!(class, compiled.state_classes()[0]);
            let mut states = [left, right];
            states.sort_unstable();
            let mut values = [left_value, right_value];
            values.sort_unstable();
            assert_eq!(states, [0, 1]);
            assert_eq!(values, [0, 1]);
        }
        other => panic!("expected a distinguishing pair, got {other:?}"),
    }
}

#[test]
fn malformed_length_and_compiled_source_mismatch_are_rejected() {
    let presentation = fixture();
    let compiled = compile_observational(&presentation).unwrap();
    let quotient = ValidatedQuotient::new(&presentation, &compiled).unwrap();
    assert_eq!(
        quotient.admit(&[10, 10, 20]).unwrap_err(),
        AdmissionError::ObservationCount {
            expected: 4,
            actual: 3,
        }
    );

    let changed = FinitePresentation::new(
        [4],
        [0, 1, 0, 1],
        [
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: [1, 0, 3, 2].into(),
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: [2, 3, 0, 1].into(),
            },
        ],
    )
    .unwrap();
    assert!(ValidatedQuotient::new(&changed, &compiled).is_err());
}
