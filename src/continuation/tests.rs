use super::*;
use crate::observational::GeneratorSpec;

fn information_lattice_fixture(q: u32, stratum_sizes: [u32; 3]) -> FinitePresentation {
    assert_eq!(stratum_sizes.into_iter().sum::<u32>(), q);
    let state_count = 2 * q;
    let mut observations = vec![0; state_count as usize];
    observations.extend(0..state_count);

    let target_start = state_count;
    let sheet = (0..state_count)
        .map(|state| target_start + u32::from(state >= q))
        .collect();
    let mut profile = Vec::with_capacity(state_count as usize);
    for sheet_index in 0..2_u32 {
        for (stratum, &size) in stratum_sizes.iter().enumerate() {
            profile.extend(std::iter::repeat_n(
                target_start + 3 * sheet_index + stratum as u32,
                size as usize,
            ));
        }
    }
    let identity = (0..state_count).map(|state| target_start + state).collect();
    FinitePresentation::new(
        [state_count, state_count],
        observations,
        [
            GeneratorSpec {
                source_sort: 0,
                target_sort: 1,
                transitions: sheet,
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 1,
                transitions: profile.into_boxed_slice(),
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 1,
                transitions: identity,
            },
        ],
    )
    .unwrap()
}

fn check_information_lattice(q: u32, sizes: [u32; 3]) {
    let presentation = information_lattice_fixture(q, sizes);
    let hierarchy = compile_continuation_hierarchy(
        &presentation,
        &[&[], &[0], &[0, 1], &[0, 1, 2]],
        CertificatePolicy::AdaptiveTranscript,
    )
    .unwrap();
    assert_eq!(hierarchy.level_count(), 4);
    assert_eq!(
        (0..4)
            .map(|level| hierarchy.level(level).unwrap().class_count(0).unwrap())
            .collect::<Vec<_>>(),
        [1, 2, 6, 2 * q]
    );
    assert_eq!(hierarchy.level_for_generators(&[]), Some(0));
    assert_eq!(hierarchy.level_for_generators(&[0]), Some(1));
    assert_eq!(hierarchy.level_for_generators(&[1, 0]), Some(2));
    assert_eq!(hierarchy.level_for_generators(&[2]), Some(3));
    for level in 0..4_u32 {
        hierarchy.verify_level(level).unwrap();
    }
    for state in 0..2 * q {
        let fine = hierarchy.level(3).unwrap().class_of_state(state).unwrap();
        for target in 0..4_u32 {
            let direct = hierarchy
                .level(target)
                .unwrap()
                .class_of_state(state)
                .unwrap();
            assert_eq!(hierarchy.project_class(3, fine, target), Some(direct));
        }
    }
}

#[test]
fn b3_and_h3_information_lattices_share_one_exact_hierarchy() {
    check_information_lattice(7, [1, 2, 4]);
    check_information_lattice(11, [1, 4, 6]);
}

#[test]
fn rejects_a_non_nested_alphabet() {
    let presentation = information_lattice_fixture(7, [1, 2, 4]);
    assert_eq!(
        compile_continuation_hierarchy(
            &presentation,
            &[&[0, 1], &[1]],
            CertificatePolicy::QuotientOnly,
        )
        .unwrap_err(),
        ContinuationHierarchyError::NonNested {
            level: 1,
            generator: 0,
        }
    );
}
