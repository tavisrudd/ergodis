use super::*;
use crate::field::Gf4;

#[test]
fn sparse_scalar_tables_agree_between_direct_and_cached_queries() {
    let zero = Matrix::new::<2>(1, 1, vec![0]).unwrap();
    let table = CostTable::from_entries::<2>(1, 1, [(zero, 0)]).unwrap();
    let basis = Matrix::new::<2>(1, 2, vec![1, 1]).unwrap();
    let mut cache =
        RankOneProbeCache::<crate::field::Prime<2>>::new(&table, &table, 2, 0, 1).unwrap();
    let direct = cache
        .context_cost_planned(&basis, ContextStrategy::Direct)
        .unwrap();
    assert_eq!(direct.result.cost, 1);
    let cached = cache.context_cost_cached(&basis);
    assert!(
        cached.is_ok(),
        "unavailable local labels must skip a probe, as in direct mode: {cached:?}"
    );
    assert_eq!(cached.unwrap().cost, direct.result.cost);
}

#[test]
fn sparse_scalar_probes_discard_infeasible_partial_costs() {
    let target = scalar_table::<Gf4>(&[10, 0, 1, 2]);
    let basis = Matrix::new_field::<Gf4>(1, 2, vec![1, 1]).unwrap();
    for include_nonzero_label in [false, true] {
        let mut entries = vec![(Matrix::new_field::<Gf4>(1, 1, vec![0]).unwrap(), 0)];
        if include_nonzero_label {
            entries.push((Matrix::new_field::<Gf4>(1, 1, vec![1]).unwrap(), 2));
        }
        let inner = CostTable::from_entries_field::<Gf4>(1, 1, entries).unwrap();
        let mut cache = RankOneProbeCache::<Gf4>::new(&inner, &target, 2, 0, 1).unwrap();
        let direct = cache
            .context_cost_planned(&basis, ContextStrategy::Direct)
            .unwrap()
            .result;
        assert_eq!(direct.cost, if include_nonzero_label { 2 } else { 11 });
        let cold = cache.context_cost_cached(&basis).unwrap();
        let warm = cache.context_cost_cached(&basis).unwrap();
        assert_eq!((cold.cost, cold.sector), (direct.cost, direct.sector));
        assert_eq!((warm.cost, warm.sector), (direct.cost, direct.sector));
        assert_eq!(warm.work.scalar_probes, 0);
        assert_eq!(warm.work.cache_hits, warm.work.distinct_subspaces);
    }
}

#[test]
fn canonical_context_refuses_a_target_outside_its_columns() {
    let basis = Matrix::new::<2>(1, 2, vec![1, 1]).unwrap();
    for target in [2, usize::MAX] {
        let result = std::panic::catch_unwind(|| {
            CanonicalContextBasis::new::<crate::field::Prime<2>>(&basis, 2, target)
        });
        assert!(result.is_ok(), "out-of-range target must not panic");
        assert!(matches!(result.unwrap(), Err(ContextualError::Shape)));
    }
    let empty = Matrix::zeros::<2>(0, 0).unwrap();
    assert!(matches!(
        CanonicalContextBasis::new::<crate::field::Prime<2>>(&empty, 0, 0),
        Err(ContextualError::Shape)
    ));
}

#[test]
fn rank_bounded_cache_refuses_an_overflowing_key_width() {
    for rank in [2, 1] {
        let zero = Matrix::zeros::<2>(1, rank).unwrap();
        let table = CostTable::from_entries::<2>(1, rank, [(zero, 0)]).unwrap();
        let (result, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            std::panic::catch_unwind(|| {
                RankBoundedContextCache::<crate::field::Prime<2>>::new(
                    &table,
                    &table,
                    usize::MAX,
                    0,
                    1,
                )
            })
        });
        assert!(result.is_ok(), "key-width overflow must not panic");
        assert!(matches!(result.unwrap(), Err(ContextualError::Overflow)));
        assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    }
}

#[test]
fn repeated_rank_checks_reuse_prepared_storage() {
    let matrices = [([1, 0, 1, 1], 2), ([1, 0, 1, 0], 1), ([0; 4], 0)];
    let mut scratch = [u8::MAX; 4];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..1_000 {
            for (matrix, expected) in &matrices {
                let matrix = std::hint::black_box(matrix);
                assert_eq!(
                    matrix_rank::<crate::field::Prime<2>>(matrix, 2, 2, &mut scratch),
                    *expected
                );
                assert_eq!(
                    matrix_rank::<crate::field::Prime<3>>(matrix, 2, 2, &mut scratch),
                    *expected
                );
                assert_eq!(matrix_rank::<Gf4>(matrix, 2, 2, &mut scratch), *expected);
            }
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn canonical_unit_membership_matches_rank_over_three_fields() {
    fn check<F: FiniteField>() {
        for encoded in 0..u32::from(F::ORDER).pow(6) {
            let mut remaining = encoded;
            let entries = (0..6)
                .map(|_| {
                    let entry = (remaining % u32::from(F::ORDER)) as u8;
                    remaining /= u32::from(F::ORDER);
                    entry
                })
                .collect::<Vec<_>>();
            let source = Matrix::new_field::<F>(2, 3, entries).unwrap();
            let basis = source.canonical_row_basis_field::<F>().unwrap();
            for coordinate in 0..3 {
                let mut unit = vec![0; 3];
                unit[coordinate] = 1;
                let unit = Matrix::new_field::<F>(1, 3, unit).unwrap();
                assert_eq!(
                    canonical_basis_contains_unit(&basis, coordinate),
                    source.row_space_contains_field::<F>(&unit).unwrap()
                );
            }
        }
    }
    check::<crate::field::Prime<2>>();
    check::<crate::field::Prime<3>>();
    check::<Gf4>();
}

#[test]
fn canonical_unit_membership_allocates_nothing() {
    let source = Matrix::new::<2>(2, 3, vec![1, 1, 0, 0, 0, 1]).unwrap();
    let basis = source.canonical_row_basis::<2>().unwrap();
    let (found, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        let mut found = 0;
        for _ in 0..32 {
            for coordinate in 0..3 {
                found += usize::from(canonical_basis_contains_unit(&basis, coordinate));
            }
        }
        found
    });
    assert_eq!(found, 32);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

pub(crate) fn scalar_table<F: FiniteField>(costs: &[u32]) -> CostTable {
    CostTable::from_entries_field::<F>(
        1,
        1,
        costs.iter().enumerate().map(|(label, &cost)| {
            (
                Matrix::new_field::<F>(1, 1, vec![label as u8]).unwrap(),
                cost,
            )
        }),
    )
    .unwrap()
}

#[test]
fn rank_one_projective_cache_matches_direct_context_cost() {
    let inner = scalar_table::<Gf4>(&[0, 1, 1, 2]);
    let target = scalar_table::<Gf4>(&[1, 0, 2, 1]);
    let dual = Matrix::new_field::<Gf4>(2, 3, vec![1, 1, 0, 0, 1, 1]).unwrap();
    let direct = confinement_by_generators_field::<Gf4>(&dual, 3, &inner, &target, 0, 2).unwrap();
    let mut cache = RankOneProbeCache::<Gf4>::new(&inner, &target, 3, 0, 2).unwrap();
    let first = cache.context_cost_cached(&dual).unwrap();
    let second = cache.context_cost_cached(&dual).unwrap();
    assert_eq!(first.cost, direct.cost);
    assert_eq!(second.cost, direct.cost);
    assert_eq!(second.work.scalar_probes, 0);
    assert_eq!(second.work.cache_hits, second.work.distinct_subspaces);
    let warm_default = cache
        .context_cost_planned(&dual, ContextStrategy::default())
        .unwrap();
    assert_eq!(warm_default.plan.execution, ContextExecution::Cached);
    assert_eq!(warm_default.result.work.scalar_probes, 0);
    assert_eq!(
        warm_default.result.work.cache_hits,
        warm_default.result.work.distinct_subspaces
    );
}

#[test]
fn rank_bounded_contexts_match_direct_rank_two_cost() {
    let entries = (0u8..4).map(|bits| {
        let label = Matrix::new::<2>(1, 2, vec![bits & 1, (bits >> 1) & 1]).unwrap();
        let cost = label.as_slice().iter().filter(|&&x| x != 0).count() as u32;
        (label, cost)
    });
    let inner = CostTable::from_entries::<2>(1, 2, entries).unwrap();
    let target = inner.clone();
    let dual = Matrix::new::<2>(3, 4, vec![1, 1, 0, 0, 0, 1, 1, 0, 0, 0, 1, 1]).unwrap();
    let direct =
        confinement_by_generators_field::<crate::field::Prime<2>>(&dual, 4, &inner, &target, 0, 2)
            .unwrap();
    let mut cache =
        RankBoundedContextCache::<crate::field::Prime<2>>::new(&inner, &target, 4, 0, 2).unwrap();
    let bounded = cache.context_cost_cached(&dual).unwrap();
    assert_eq!(bounded.cost, direct.cost);
    assert_eq!(bounded.work.generator_candidates, direct.transitions);
    assert_eq!(cache.compiled_kernel_payload_bytes(), 70);
    let warm_default = cache
        .context_cost_planned(&dual, ContextStrategy::default())
        .unwrap();
    assert_eq!(warm_default.plan.execution, ContextExecution::Cached);
    assert_eq!(warm_default.result.work.generator_candidates, 0);
    assert_eq!(
        warm_default.result.work.cache_hits,
        warm_default.result.work.distinct_subspaces
    );
    let mut planned =
        RankBoundedContextCache::<crate::field::Prime<2>>::new(&inner, &target, 4, 0, 2).unwrap();
    let one_shot = planned
        .context_cost_planned(
            &dual,
            ContextStrategy::Auto {
                expected_queries: 1,
                memory_budget_bytes: usize::MAX,
            },
        )
        .unwrap();
    assert_eq!(one_shot.plan.execution, ContextExecution::Direct);
    assert_eq!(planned.cached_context_count(), 0);
    assert_eq!(planned.compiled_kernel_payload_bytes(), 0);
    let default = planned.context_cost(&dual).unwrap();
    assert_eq!(default.cost, direct.cost);
    assert_eq!(planned.cached_context_count(), 0);
    assert_eq!(planned.compiled_kernel_payload_bytes(), 0);
}

#[test]
fn rank_stratified_envelope_matches_direct_contexts_and_replays_parent() {
    let inner = rank_two_table::<crate::field::Prime<2>>();
    let target = inner.clone();
    let mut cache =
        RankBoundedContextCache::<crate::field::Prime<2>>::new(&inner, &target, 4, 0, 2).unwrap();
    let envelope = cache.compile_full_span_envelope(3, 51).unwrap();
    let storage = envelope.storage();
    assert_eq!(storage.states, 51);
    assert_eq!(storage.restriction_edges, 154);
    assert_eq!(envelope.compilation_work().distinct_subspaces, 50);

    let mut contexts = vec![Matrix::new::<2>(2, 4, vec![1, 1, 0, 0, 0, 1, 1, 0]).unwrap()];
    for tail in 0..8usize {
        let mut data = vec![0u8; 12];
        for row in 0..3 {
            data[row * 4] = ((tail >> row) & 1) as u8;
            data[row * 4 + row + 1] = 1;
        }
        contexts.push(Matrix::new::<2>(3, 4, data).unwrap());
    }
    for context in contexts {
        let direct = confinement_by_generators_field::<crate::field::Prime<2>>(
            &context, 4, &inner, &target, 0, 2,
        )
        .unwrap();
        let answer = envelope
            .context_cost::<crate::field::Prime<2>>(&context)
            .unwrap();
        assert_eq!(answer.cost, direct.cost);
        assert!(answer.exact_rank <= 2);
        assert!(envelope
            .exact_basis(answer.exact_rank as usize, answer.exact_state)
            .is_some());
    }

    let retained_payload = envelope.storage().payload_bytes;
    let frozen = envelope.into_frozen();
    assert_eq!(frozen.compilation_work().distinct_subspaces, 50);
    assert_eq!(frozen.storage().states, 51);
    assert_eq!(frozen.storage().restriction_edges, 0);
    assert!(frozen.storage().payload_bytes < retained_payload);
    let context = Matrix::new::<2>(2, 4, vec![1, 1, 0, 0, 0, 1, 1, 0]).unwrap();
    let answer = frozen
        .context_cost::<crate::field::Prime<2>>(&context)
        .unwrap();
    let canonical = CanonicalContextBasis::new::<crate::field::Prime<2>>(&context, 4, 0).unwrap();
    assert_eq!(frozen.context_cost_canonical(&canonical).unwrap(), answer);
    assert!(frozen
        .exact_basis(answer.exact_rank as usize, answer.exact_state)
        .is_some());

    let mut direct_cache =
        RankBoundedContextCache::<crate::field::Prime<2>>::new(&inner, &target, 4, 0, 2).unwrap();
    let direct_frozen = direct_cache
        .compile_frozen_full_span_envelope(3, 51)
        .unwrap();
    assert_eq!(direct_frozen.storage(), frozen.storage());
    assert_eq!(
        direct_frozen
            .context_cost::<crate::field::Prime<2>>(&context)
            .unwrap(),
        answer
    );
}

fn rank_two_table<F: FiniteField>() -> CostTable {
    let mut entries = Vec::with_capacity(F::ORDER as usize * F::ORDER as usize);
    for left in 0..F::ORDER {
        for right in 0..F::ORDER {
            let label = Matrix::new_field::<F>(1, 2, [left, right]).unwrap();
            let cost = u32::from(left != 0) + u32::from(right != 0) + u32::from(left != right);
            entries.push((label, cost));
        }
    }
    CostTable::from_entries_field::<F>(1, 2, entries).unwrap()
}

fn assert_rank_two_cached_matches_direct<F: FiniteField>(expected_payload: usize) {
    let inner = rank_two_table::<F>();
    let target = inner.clone();
    let dual = Matrix::new_field::<F>(2, 4, [1, 1, 0, 0, 0, 1, 1, 0]).unwrap();
    let direct = confinement_by_generators_field::<F>(&dual, 4, &inner, &target, 0, 2).unwrap();
    let mut cache = RankBoundedContextCache::<F>::new(&inner, &target, 4, 0, 2).unwrap();
    let cold = cache.context_cost_cached(&dual).unwrap();
    let warm = cache.context_cost_cached(&dual).unwrap();
    assert_eq!(cold.cost, direct.cost);
    assert_eq!(cold.work.generator_candidates, direct.transitions);
    assert_eq!(warm.cost, direct.cost);
    assert_eq!(warm.work.cache_hits, warm.work.distinct_subspaces);
    assert_eq!(cache.compiled_kernel_payload_bytes(), expected_payload);
}

#[test]
fn rank_bounded_compiled_kernels_cover_prime_and_extension_fields() {
    assert_rank_two_cached_matches_direct::<crate::field::Prime<3>>(288);
    assert_rank_two_cached_matches_direct::<crate::field::Gf4>(886);
}

#[test]
fn auto_skips_cache_when_reuse_or_memory_is_too_small() {
    let inner = scalar_table::<Gf4>(&[0, 1, 1, 2]);
    let target = scalar_table::<Gf4>(&[1, 0, 2, 1]);
    let dual = Matrix::new_field::<Gf4>(2, 3, vec![1, 1, 0, 0, 1, 1]).unwrap();
    let mut cache = RankOneProbeCache::<Gf4>::new(&inner, &target, 3, 0, 2).unwrap();
    let one_shot = cache
        .context_cost_planned(
            &dual,
            ContextStrategy::Auto {
                expected_queries: 1,
                memory_budget_bytes: usize::MAX,
            },
        )
        .unwrap();
    assert_eq!(one_shot.plan.execution, ContextExecution::Cached);
    assert!(cache.cached_probe_count() > 0);
    let mut default_cache = RankOneProbeCache::<Gf4>::new(&inner, &target, 3, 0, 2).unwrap();
    assert_eq!(
        default_cache.context_cost(&dual).unwrap().cost,
        one_shot.result.cost
    );
    assert!(default_cache.cached_probe_count() > 0);
    let mut constrained_cache = RankOneProbeCache::<Gf4>::new(&inner, &target, 3, 0, 2).unwrap();
    let constrained = constrained_cache
        .context_cost_planned(
            &dual,
            ContextStrategy::Auto {
                expected_queries: 1,
                memory_budget_bytes: 0,
            },
        )
        .unwrap();
    assert_eq!(constrained.plan.execution, ContextExecution::Direct);
    assert_eq!(constrained_cache.cached_probe_count(), 0);
    let reused = constrained_cache
        .context_cost_planned(
            &dual,
            ContextStrategy::Auto {
                expected_queries: PROJECTIVE_AMORTIZATION_QUERIES,
                memory_budget_bytes: usize::MAX,
            },
        )
        .unwrap();
    assert_eq!(reused.plan.execution, ContextExecution::Cached);
    assert!(constrained_cache.cached_probe_count() > 0);
}

#[test]
fn auto_budget_boundary_and_long_keys_are_exact() {
    let inner = scalar_table::<Gf4>(&[0, 1, 1, 2]);
    let target = scalar_table::<Gf4>(&[1, 0, 2, 1]);
    let dual = Matrix::new_field::<Gf4>(2, 3, vec![1, 1, 0, 0, 1, 1]).unwrap();
    let estimate = RankOneProbeCache::<Gf4>::new(&inner, &target, 3, 0, 2)
        .unwrap()
        .context_cost_planned(&dual, ContextStrategy::Direct)
        .unwrap()
        .plan
        .estimated_cache_bytes;
    let mut below = RankOneProbeCache::<Gf4>::new(&inner, &target, 3, 0, 2).unwrap();
    let below_plan = below
        .context_cost_planned(
            &dual,
            ContextStrategy::Auto {
                expected_queries: 1,
                memory_budget_bytes: usize::try_from(estimate - 1).unwrap(),
            },
        )
        .unwrap();
    assert_eq!(below_plan.plan.execution, ContextExecution::Direct);
    assert_eq!(below.cached_probe_count(), 0);
    let mut boundary = RankOneProbeCache::<Gf4>::new(&inner, &target, 3, 0, 2).unwrap();
    let boundary_plan = boundary
        .context_cost_planned(
            &dual,
            ContextStrategy::Auto {
                expected_queries: 1,
                memory_budget_bytes: usize::try_from(estimate).unwrap(),
            },
        )
        .unwrap();
    assert_eq!(boundary_plan.plan.execution, ContextExecution::Cached);

    let mut long_vector = vec![0u8; 64];
    long_vector[1] = 1;
    let long_dual = Matrix::new_field::<Gf4>(1, 64, long_vector).unwrap();
    let long_plan = RankOneProbeCache::<Gf4>::new(&inner, &target, 64, 0, 2)
        .unwrap()
        .context_cost_planned(&long_dual, ContextStrategy::Direct)
        .unwrap();
    assert_eq!(long_plan.plan.estimated_cache_entries, 1);
    assert_eq!(long_plan.plan.estimated_cache_bytes, 64 + 32);

    let invalid = RankOneProbeCache::<Gf4>::new(&inner, &target, 3, 0, 2)
        .unwrap()
        .context_cost_planned(
            &dual,
            ContextStrategy::Auto {
                expected_queries: 0,
                memory_budget_bytes: usize::MAX,
            },
        );
    assert!(matches!(invalid, Err(ContextualError::Shape)));
}

#[test]
fn caches_complete_partial_nonempty_state() {
    let scalar = scalar_table::<crate::field::Prime<2>>(&[0, 1]);
    let first = Matrix::new::<2>(2, 4, vec![0, 1, 1, 0, 0, 0, 1, 1]).unwrap();
    let second = Matrix::new::<2>(2, 4, vec![0, 1, 0, 1, 0, 0, 0, 1]).unwrap();
    let direct = confinement_by_generators_field::<crate::field::Prime<2>>(
        &second, 4, &scalar, &scalar, 0, 2,
    )
    .unwrap();
    let mut projective =
        RankOneProbeCache::<crate::field::Prime<2>>::new(&scalar, &scalar, 4, 0, 2).unwrap();
    projective.context_cost_cached(&first).unwrap();
    let before = projective.cached_probe_count();
    let completed = projective.context_cost_cached(&second).unwrap();
    assert_eq!(completed.cost, direct.cost);
    assert!(projective.cached_probe_count() > before);
    let warm = projective.context_cost_cached(&second).unwrap();
    assert_eq!(warm.work.cache_hits, warm.work.distinct_subspaces);

    let entries = (0u8..4).map(|bits| {
        let label = Matrix::new::<2>(1, 2, vec![bits & 1, (bits >> 1) & 1]).unwrap();
        let cost = label.as_slice().iter().filter(|&&x| x != 0).count() as u32;
        (label, cost)
    });
    let rank_two = CostTable::from_entries::<2>(1, 2, entries).unwrap();
    let first = Matrix::new::<2>(2, 5, vec![0, 1, 1, 0, 0, 0, 0, 1, 1, 0]).unwrap();
    let second = Matrix::new::<2>(2, 5, vec![0, 1, 0, 1, 0, 0, 0, 1, 0, 1]).unwrap();
    let direct = confinement_by_generators_field::<crate::field::Prime<2>>(
        &second, 5, &rank_two, &rank_two, 0, 2,
    )
    .unwrap();
    let mut bounded =
        RankBoundedContextCache::<crate::field::Prime<2>>::new(&rank_two, &rank_two, 5, 0, 2)
            .unwrap();
    bounded.context_cost_cached(&first).unwrap();
    let before = bounded.cached_context_count();
    let completed = bounded.context_cost_cached(&second).unwrap();
    assert_eq!(completed.cost, direct.cost);
    assert!(bounded.cached_context_count() > before);
    let warm = bounded.context_cost_cached(&second).unwrap();
    assert_eq!(warm.work.cache_hits, warm.work.distinct_subspaces);
}

#[test]
fn prepared_scalar_probes_allocate_nothing() {
    let inner = scalar_table::<Gf4>(&[0, 1, 2, 3]);
    let target = scalar_table::<Gf4>(&[4, 0, 1, 2]);
    for target_block in 0..4 {
        let cache = RankOneProbeCache::<Gf4>::new(&inner, &target, 4, target_block, 3).unwrap();
        let tables = prepare_probe_tables(&inner, &target, target_block, 0..4);
        let mut work = ContextWork::default();
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            for _ in 0..16 {
                std::hint::black_box(
                    cache
                        .compute_probe(&[1, 2, 3, 1], &tables, &mut work)
                        .unwrap(),
                );
            }
        });
        assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
        assert_eq!(work.scalar_probes, 16 * 3);
    }
}
