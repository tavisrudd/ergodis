use super::*;

#[test]
fn binary_gl_probe_orbits_are_exact_row_spaces() {
    let action = BinaryGlProbeAction::new(2, 3).unwrap();
    let partition = compile_permutation_orbits(&action).unwrap();
    let rref = compile_binary_gl_rref(action);
    assert_eq!(action.point_count(), 64);
    assert_eq!(action.generator_count(), 3);
    assert_eq!(action.expected_orbit_count().unwrap(), 15);
    assert_eq!(partition.representatives().len(), 15);
    assert_eq!(rref.orbit_count(), 15);
    assert_eq!(rref.storage_bytes(), 16);
    assert_eq!(rref.representatives().count(), 15);
    let selected = rref.representatives().collect::<Vec<_>>();
    for orbit in 0..rref.orbit_count() {
        assert_eq!(
            rref.orbit_representative(orbit),
            selected.get(orbit as usize).copied()
        );
    }
    for point in 0..action.point_count() {
        assert_eq!(
            rref.representative(point),
            Some(action.rref_representative(point))
        );
    }
    verify_binary_gl_rref(&rref).unwrap();
    verify_permutation_orbits(&action, &partition).unwrap();

    let observations = (0..action.point_count())
        .map(|point| rref.orbit(point).unwrap())
        .collect::<Vec<_>>();
    let generators = (0..action.generator_count())
        .map(|generator| GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: (0..action.point_count())
                .map(|point| action.apply(generator, point).unwrap())
                .collect(),
        })
        .collect::<Vec<_>>();
    let presentation =
        FinitePresentation::new([action.point_count()], observations, generators).unwrap();
    let generic = quotient_presentation_by_orbits(&presentation, &partition).unwrap();
    let compressed = quotient_presentation_by_binary_gl_rref(&presentation, &rref).unwrap();
    assert_eq!(generic.sorts(), compressed.sorts());
    let compressed_to_generic = (0..rref.orbit_count())
        .map(|orbit| {
            partition
                .orbit(rref.orbit_representative(orbit).unwrap())
                .unwrap()
        })
        .collect::<Vec<_>>();
    for (compressed_state, &generic_state) in compressed_to_generic.iter().enumerate() {
        assert_eq!(
            compressed.observations()[compressed_state],
            generic.observations()[generic_state as usize]
        );
    }
    for context in 0..action.generator_count() {
        for (compressed_state, &generic_state) in compressed_to_generic.iter().enumerate() {
            let compressed_target = compressed
                .transition(context, compressed_state as u32)
                .unwrap();
            let generic_target = generic.transition(context, generic_state).unwrap();
            assert_eq!(
                compressed_to_generic[compressed_target as usize],
                generic_target
            );
        }
    }
}

#[test]
fn direct_rref_matches_generic_gl_orbits_across_small_shapes() {
    for (rows, columns) in [(1, 4), (2, 4), (3, 4)] {
        let action = BinaryGlProbeAction::new(rows, columns).unwrap();
        let generic = compile_permutation_orbits_with_deferred_verification(&action).unwrap();
        let direct = compile_binary_gl_rref(action);
        assert_eq!(
            direct.orbit_count() as usize,
            generic.representatives().len()
        );
        assert_eq!(
            u64::from(direct.orbit_count()),
            action.expected_orbit_count().unwrap()
        );
        let mut generic_to_direct = vec![u32::MAX; generic.representatives().len()];
        for point in 0..action.point_count() {
            let generic_orbit = generic.orbit(point).unwrap() as usize;
            let direct_orbit = direct.orbit(point).unwrap();
            let expected = &mut generic_to_direct[generic_orbit];
            if *expected == u32::MAX {
                *expected = direct_orbit;
            } else {
                assert_eq!(*expected, direct_orbit);
            }
        }
        generic_to_direct.sort_unstable();
        assert_eq!(
            generic_to_direct,
            (0..direct.orbit_count()).collect::<Vec<_>>()
        );
        verify_binary_gl_rref(&direct).unwrap();
    }
}

#[test]
fn right_linear_contexts_compile_directly_on_row_spaces() {
    let action = BinaryGlProbeAction::new(2, 3).unwrap();
    let quotient = compile_binary_gl_rref(action);
    let contexts = [
        BinaryRightLinearMap::new(3, [2, 4, 1]).unwrap(),
        BinaryRightLinearMap::new(3, [3, 2, 0]).unwrap(),
    ];
    let observations = (0..action.point_count())
        .map(|point| quotient.representative(point).unwrap())
        .collect::<Vec<_>>();
    let generators = contexts.iter().map(|context| GeneratorSpec {
        source_sort: 0,
        target_sort: 0,
        transitions: (0..action.point_count())
            .map(|point| context.apply(&action, point).unwrap())
            .collect(),
    });
    let concrete =
        FinitePresentation::new([action.point_count()], observations, generators).unwrap();
    let checked = quotient_presentation_by_binary_gl_rref(&concrete, &quotient).unwrap();
    let direct = quotient
        .compile_right_linear_presentation(&contexts, |representative| representative)
        .unwrap();
    assert_eq!(checked.observations(), direct.observations());
    for context in 0..contexts.len() as u32 {
        for state in 0..quotient.orbit_count() {
            assert_eq!(
                checked.transition(context, state),
                direct.transition(context, state)
            );
        }
    }
}
use crate::observational::{compile_observational, GeneratorSpec};
use std::convert::Infallible;

struct TableAction<const N: usize, const G: usize>([[u32; N]; G]);

impl<const N: usize, const G: usize> FinitePermutationAction for TableAction<N, G> {
    type Error = Infallible;

    fn point_count(&self) -> u32 {
        N as u32
    }

    fn generator_count(&self) -> u32 {
        G as u32
    }

    fn apply(&self, generator: u32, point: u32) -> Result<u32, Self::Error> {
        Ok(self.0[generator as usize][point as usize])
    }
}

#[test]
fn generators_compile_canonical_orbits_and_replay_certificate() {
    let action = TableAction([[1, 2, 3, 0, 5, 4], [0, 3, 2, 1, 4, 5]]);
    let partition = compile_permutation_orbits(&action).unwrap();
    assert_eq!(partition.representatives(), &[0, 4]);
    assert_eq!(partition.point_orbits(), &[0, 0, 0, 0, 1, 1]);
    assert_eq!(partition.representative(3), Some(0));
    assert_eq!(partition.representative(5), Some(4));
    assert_eq!(
        partition.storage(),
        OrbitStorage {
            quotient_bytes: 32,
            certificate_bytes: 72
        }
    );
    verify_permutation_orbits(&action, &partition).unwrap();

    let deferred = compile_permutation_orbits_with_deferred_verification(&action).unwrap();
    assert_eq!(deferred.point_orbits(), partition.point_orbits());
    assert_eq!(deferred.representatives(), partition.representatives());
    verify_permutation_orbits(&action, &deferred).unwrap();
}

#[test]
fn generator_closure_visits_only_seeded_orbits() {
    let action = TableAction([[1, 2, 3, 0, 5, 4], [0, 3, 2, 1, 4, 5]]);
    let first = compile_generator_closure(&action, &[2]).unwrap();
    assert_eq!(first.discovery_order(), &[2, 3, 0, 1]);
    assert!(first.contains(0));
    assert!(!first.contains(4));
    assert_eq!(first.storage_bytes(), 8 + 4 * 4);

    let both = compile_generator_closure(&action, &[2, 4, 2]).unwrap();
    assert_eq!(both.len(), 6);
    assert!((0..6).all(|point| both.contains(point)));
    assert_eq!(
        compile_generator_closure(&action, &[6]).unwrap_err(),
        OrbitCompileError::Seed { point: 6 }
    );

    let mut labels = [0u8; 6];
    let mut workspace = GeneratorClosureWorkspace::new(6);
    let visited = workspace
        .visit(&action, &[4], |point| {
            let label = &mut labels[point as usize];
            if *label != 0 {
                return false;
            }
            *label = 7;
            true
        })
        .unwrap();
    assert_eq!(visited, &[4, 5]);
    assert_eq!(labels, [0, 0, 0, 0, 7, 7]);
}

#[test]
fn non_permutations_are_rejected_before_orbit_search() {
    let action = TableAction([[0, 0, 2]]);
    assert_eq!(
        compile_permutation_orbits(&action).unwrap_err(),
        OrbitCompileError::NotPermutation {
            generator: 0,
            target: 0
        }
    );
}

#[test]
fn verifier_rejects_corrupted_reachability_and_closure() {
    let action = TableAction([[1, 2, 3, 0]]);
    let mut edge = compile_permutation_orbits(&action).unwrap();
    edge.predecessor_points[2] = 2;
    assert_eq!(
        verify_permutation_orbits(&action, &edge),
        Err(OrbitCompileError::CertificateEdge { point: 2 })
    );

    let mut closure = compile_permutation_orbits(&action).unwrap();
    closure.point_orbits[3] = 1;
    closure.representatives = vec![0, 3].into_boxed_slice();
    assert!(matches!(
        verify_permutation_orbits(&action, &closure),
        Err(OrbitCompileError::NotClosed { .. }) | Err(OrbitCompileError::CertificateEdge { .. })
    ));
}

#[test]
fn invariant_presentation_quotients_to_one_state_per_orbit() {
    let action = TableAction([[1, 2, 3, 0, 5, 4], [0, 3, 2, 1, 4, 5]]);
    let partition = compile_permutation_orbits(&action).unwrap();
    let generators = action.0.map(|transitions| GeneratorSpec {
        source_sort: 0,
        target_sort: 0,
        transitions: transitions.into(),
    });
    let presentation = FinitePresentation::new([6], [7, 7, 7, 7, 9, 9], generators).unwrap();
    let quotient = quotient_presentation_by_orbits(&presentation, &partition).unwrap();

    assert_eq!(quotient.sorts()[0].len, 2);
    assert_eq!(quotient.observations(), &[7, 9]);
    for context in 0..2 {
        assert_eq!(quotient.transition(context, 0), Some(0));
        assert_eq!(quotient.transition(context, 1), Some(1));
    }
    let direct = compile_observational(&presentation).unwrap();
    let reduced = compile_observational(&quotient).unwrap();
    for left in 0..6 {
        for right in 0..6 {
            let direct_equal = direct.state_classes()[left] == direct.state_classes()[right];
            let left_orbit = partition.point_orbits()[left] as usize;
            let right_orbit = partition.point_orbits()[right] as usize;
            let reduced_equal =
                reduced.state_classes()[left_orbit] == reduced.state_classes()[right_orbit];
            assert_eq!(direct_equal, reduced_equal);
        }
    }
}

#[test]
fn quotient_rejects_noninvariant_observations() {
    let action = TableAction([[1, 0]]);
    let partition = compile_permutation_orbits(&action).unwrap();
    let presentation = FinitePresentation::new([2], [0, 1], []).unwrap();
    assert!(matches!(
        quotient_presentation_by_orbits(&presentation, &partition),
        Err(OrbitQuotientError::Observation { orbit: 0 })
    ));
}

#[test]
fn quotient_rejects_contexts_that_do_not_descend_to_orbits() {
    let action = TableAction([[1, 0, 2]]);
    let partition = compile_permutation_orbits(&action).unwrap();
    let presentation = FinitePresentation::new(
        [3],
        [0, 0, 0],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: [0, 2, 2].into(),
        }],
    )
    .unwrap();
    assert!(matches!(
        quotient_presentation_by_orbits(&presentation, &partition),
        Err(OrbitQuotientError::Context {
            context: 0,
            orbit: 0
        })
    ));
}

#[test]
fn quotient_rejects_orbits_crossing_typed_sorts() {
    let action = TableAction([[1, 0]]);
    let partition = compile_permutation_orbits(&action).unwrap();
    let presentation = FinitePresentation::new([1, 1], [0, 0], []).unwrap();
    assert!(matches!(
        quotient_presentation_by_orbits(&presentation, &partition),
        Err(OrbitQuotientError::Sort { orbit: 0 })
    ));
}

fn next_permutation(values: &mut [u32]) -> bool {
    let Some(pivot) = (0..values.len().saturating_sub(1))
        .rev()
        .find(|&index| values[index] < values[index + 1])
    else {
        return false;
    };
    let successor = (pivot + 1..values.len())
        .rev()
        .find(|&index| values[pivot] < values[index])
        .unwrap();
    values.swap(pivot, successor);
    values[pivot + 1..].reverse();
    true
}

#[test]
fn all_pairs_of_four_point_permutations_match_transitive_closure() {
    let mut permutations = Vec::with_capacity(24);
    let mut permutation = [0, 1, 2, 3];
    loop {
        permutations.push(permutation);
        if !next_permutation(&mut permutation) {
            break;
        }
    }
    assert_eq!(permutations.len(), 24);

    for &first in &permutations {
        for &second in &permutations {
            let action = TableAction([first, second]);
            let partition = compile_permutation_orbits(&action).unwrap();
            let mut reachable = [[false; 4]; 4];
            for point in 0..4 {
                reachable[point][point] = true;
                reachable[point][first[point] as usize] = true;
                reachable[point][second[point] as usize] = true;
            }
            for middle in 0..4 {
                for left in 0..4 {
                    for right in 0..4 {
                        reachable[left][right] |=
                            reachable[left][middle] && reachable[middle][right];
                    }
                }
            }
            for (point, row) in reachable.iter().enumerate() {
                let expected = (0..4).find(|&candidate| row[candidate]).unwrap() as u32;
                assert_eq!(partition.representative(point as u32), Some(expected));
            }
        }
    }
}

/// Repeated real closure entry for retained counter and symbol-profile guards.
#[test]
#[ignore]
fn generator_closure_counter_probe() {
    let repeats = std::env::var("ERGODIS_CLOSURE_REPEATS")
        .ok()
        .map(|value| value.parse::<usize>().unwrap())
        .unwrap_or(1_000);
    let action = TableAction([std::array::from_fn::<_, 4096, _>(|point| {
        ((point + 1) % 4096) as u32
    })]);
    for _ in 0..repeats {
        let closure = compile_generator_closure(std::hint::black_box(&action), &[0]).unwrap();
        assert_eq!(closure.len(), 4096);
        for (point, &found) in closure.discovery_order().iter().enumerate() {
            assert_eq!(found, point as u32);
        }
        std::hint::black_box(closure);
    }
    println!("READOUT points=4096 transitions=4096 order=0..4096");
}

#[test]
fn generator_closure_traversals_do_not_allocate() {
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        generator_closure_counter_probe();
        generator_closure_visits_only_seeded_orbits();
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn generator_closure_preserves_empty_and_capacity_refusals() {
    let empty = TableAction::<0, 0>([]);
    assert!(compile_generator_closure(&empty, &[]).unwrap().is_empty());
    let isolated = TableAction::<4, 0>([]);
    assert_eq!(
        compile_generator_closure(&isolated, &[3, 0, 3])
            .unwrap()
            .discovery_order(),
        &[3, 0]
    );
    let mut workspace = GeneratorClosureWorkspace::new(3);
    assert_eq!(
        workspace.visit(&isolated, &[], |_| true),
        Err(OrbitCompileError::WorkspaceTooSmall)
    );
    let invalid = TableAction([[1, 2]]);
    assert!(matches!(
        compile_generator_closure(&invalid, &[0]),
        Err(OrbitCompileError::Target {
            generator: 0,
            point: 1,
            target: 2
        })
    ));
}
