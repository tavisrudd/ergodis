use ergodis::observable_admission::{AdmissionError, ValidatedQuotient};
use ergodis::observational::{compile_observational, FinitePresentation, GeneratorSpec};
use proptest::prelude::*;

#[derive(Clone, Debug)]
struct Model {
    sort_sizes: Vec<u32>,
    observations: Vec<u32>,
    transitions: Vec<GeneratorSpec>,
    readout: Vec<u32>,
}

fn models() -> impl Strategy<Value = Model> {
    prop::collection::vec(1_u32..=4, 1..=3).prop_flat_map(|sort_sizes| {
        let n = sort_sizes.iter().sum::<u32>() as usize;
        let sizes = sort_sizes.clone();
        let generator = (0..sizes.len(), 0..sizes.len()).prop_flat_map(move |(source, target)| {
            let target_start = sizes[..target].iter().sum::<u32>();
            prop::collection::vec(
                target_start..target_start + sizes[target],
                sizes[source] as usize,
            )
            .prop_map(move |transitions| GeneratorSpec {
                source_sort: source as u32,
                target_sort: target as u32,
                transitions: transitions.into(),
            })
        });
        (
            Just(sort_sizes),
            prop_oneof![Just(vec![0; n]), prop::collection::vec(0_u32..3, n)],
            prop::collection::vec(generator, 0..=6),
            prop::collection::vec(0_u32..4, n),
        )
            .prop_map(|(sort_sizes, observations, transitions, readout)| Model {
                sort_sizes,
                observations,
                transitions,
                readout,
            })
    })
}

fn sort_of(model: &Model, state: usize) -> usize {
    let mut end = 0;
    model
        .sort_sizes
        .iter()
        .position(|&size| {
            end += size as usize;
            state < end
        })
        .unwrap()
}

// Independent oracle: explore pairs under every generator word until a pair
// with distinct observations is reachable. No compiler partition is consulted.
fn indistinguishable(model: &Model, left: usize, right: usize) -> bool {
    if sort_of(model, left) != sort_of(model, right) {
        return false;
    }
    let n = model.observations.len();
    let mut seen = vec![false; n * n];
    let mut pending = vec![(left, right)];
    while let Some((a, b)) = pending.pop() {
        if seen[a * n + b] {
            continue;
        }
        seen[a * n + b] = true;
        if model.observations[a] != model.observations[b] {
            return false;
        }
        for transition in &model.transitions {
            if transition.source_sort as usize == sort_of(model, a) {
                let start = model.sort_sizes[..transition.source_sort as usize]
                    .iter()
                    .sum::<u32>() as usize;
                pending.push((
                    transition.transitions[a - start] as usize,
                    transition.transitions[b - start] as usize,
                ));
            }
        }
    }
    true
}

proptest! {
    #[test]
    fn quotient_and_readout_agree_with_pair_reachability(model in models()) {
        let n = model.observations.len();
        let presentation = FinitePresentation::new(
            model.sort_sizes.clone(),
            model.observations.clone(),
            model.transitions.clone(),
        ).unwrap();
        let compiled = compile_observational(&presentation).unwrap();
        let classes = compiled.state_classes();
        for a in 0..n {
            for b in 0..n {
                prop_assert_eq!(classes[a] == classes[b], indistinguishable(&model, a, b));
            }
        }
        let quotient = ValidatedQuotient::new(&presentation, &compiled).unwrap();
        // Original observations must always be reusable; the independently
        // generated readout may require a finer quotient and must then reject.
        for readout in [&model.observations, &model.readout] {
            let compatible = (0..n).all(|a| (0..n).all(|b|
                !indistinguishable(&model, a, b) || readout[a] == readout[b]));
            match quotient.admit(readout) {
                Ok(admitted) => {
                    prop_assert!(compatible);
                    for state in 0..n {
                        prop_assert_eq!(admitted.output(classes[state]), Some(readout[state]));
                        for (generator, transitions) in model.transitions.iter().enumerate() {
                            let expected = if transitions.source_sort as usize == sort_of(&model, state) {
                                let start = model.sort_sizes[..transitions.source_sort as usize].iter().sum::<u32>() as usize;
                                Some(classes[transitions.transitions[state-start] as usize])
                            } else { None };
                            prop_assert_eq!(admitted.transition(generator as u32, classes[state]), expected);
                        }
                    }
                }
                Err(AdmissionError::DistinguishingStates { class, left, right, left_value, right_value }) => {
                    prop_assert!(!compatible);
                    let (left, right) = (left as usize, right as usize);
                    prop_assert!(left < n && right < n);
                    prop_assert!(indistinguishable(&model, left, right));
                    prop_assert_eq!(classes[left], class);
                    prop_assert_eq!(classes[right], class);
                    prop_assert_eq!(left_value, readout[left]);
                    prop_assert_eq!(right_value, readout[right]);
                    prop_assert_ne!(left_value, right_value);
                }
                Err(error) => prop_assert!(false, "unexpected readout error: {:?}", error),
            }
        }
    }
}
