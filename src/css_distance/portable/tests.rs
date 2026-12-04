use super::*;
#[test]
fn packing_sidecar_reuses_only_its_exact_compiled_source() {
    let physical = Matrix::new::<2>(1, 8, vec![1; 8]).unwrap();
    let logical = Matrix::new::<2>(1, 8, vec![1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    let plan = Arc::new(CompiledWideCssDistance::compile(&physical, &logical).unwrap());
    let other = Arc::new(CompiledWideCssDistance::compile(&physical, &logical).unwrap());
    let packing = CssRootExecution::compile_packing(Arc::clone(&plan));
    for anchor in 0..8 {
        let mut run = CssRootExecution::new(Arc::clone(&plan), anchor, 6, 1).unwrap();
        assert!(run.install_packing(&packing));
        let (_, allocations) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            run.advance_with_compiled_packing(1).unwrap()
        });
        assert_eq!(allocations, Default::default());
    }
    let mut foreign = CssRootExecution::new(other, 0, 6, 1).unwrap();
    assert!(!foreign.install_packing(&packing));
    assert!(foreign.packing_tables.is_none());
}
#[test]
fn residual_inspection_is_bounded_read_only_and_allocation_free() {
    let physical =
        Matrix::new::<2>(2, 8, vec![1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1]).unwrap();
    let logical = Matrix::new::<2>(1, 8, vec![1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    let plan = Arc::new(CompiledWideCssDistance::compile(&physical, &logical).unwrap());
    let run = CssRootExecution::new(plan, 0, 6, 1).unwrap();
    let mut count = 0;
    let (_, allocations) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        run.inspect_pending_frontier(1, |view| {
            let branch = &run.branches[count];
            assert_eq!(view.syndrome_words(), &branch.syndrome.words);
            assert_eq!(view.selected_weight(), branch.weight);
            assert_eq!(
                view.remaining_budget(),
                run.best_weight.saturating_sub(branch.weight + 1)
            );
            for coordinate in 0..view.coordinate_count() {
                assert_eq!(
                    view.coordinate_available(coordinate),
                    !branch.support.contains(coordinate) && !branch.forbidden.contains(coordinate)
                );
                assert_eq!(
                    view.column_syndrome_words(coordinate),
                    Some(&run.compiled.columns[coordinate].syndrome.words)
                );
            }
            assert!(!view.coordinate_available(usize::MAX));
            assert_eq!(view.column_syndrome_words(usize::MAX), None);
            count += 1;
        });
    });
    assert_eq!(allocations, Default::default());
    assert_eq!(count, 1);
    assert_eq!(run.branches_completed(), 0);
    run.inspect_pending_frontier(0, |_| panic!("zero limit"));
}
#[test]
fn cooperative_frontiers_match_existing_kernel_without_hot_allocations() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    let mut seed = 98271u32;
    for case in 0..120 {
        let n = 3 + case % 7;
        let mut bit = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed & 1) as u8
        };
        let physical = Matrix::new::<2>(
            1 + case % 4,
            n,
            (0..(1 + case % 4) * n).map(|_| bit()).collect::<Vec<_>>(),
        )
        .unwrap();
        let logical = Matrix::new::<2>(
            1 + case % 3,
            n,
            (0..(1 + case % 3) * n).map(|_| bit()).collect::<Vec<_>>(),
        )
        .unwrap();
        let plan = Arc::new(CompiledWideCssDistance::compile(&physical, &logical).unwrap());
        for anchor in 0..n.min(3) {
            let expected = plan
                .search_bounded_syndrome_driven(&[anchor as u16], n as u16)
                .unwrap();
            for target in [1, 4, 32] {
                for mode in 0..8 {
                    let mut execution =
                        CssRootExecution::new(Arc::clone(&plan), anchor as u16, n as u16, target)
                            .unwrap();
                    if mode >= 3 {
                        execution.prepare_available_packing();
                    }
                    let mut parallel = if mode >= 5 {
                        Some(execution.prepare_parallel(1 << (mode - 5)).unwrap())
                    } else {
                        None
                    };
                    let run = || {
                        while !execution.complete() {
                            if mode >= 5 {
                                execution
                                    .advance_parallel_with_compiled_packing(
                                        parallel.as_mut().unwrap(),
                                        8,
                                    )
                                    .unwrap();
                            } else if mode == 3 || (mode == 4 && execution.branches_completed() > 0)
                            {
                                execution.advance_with_compiled_packing(1).unwrap();
                            } else if mode == 1 || (mode == 2 && execution.branches_completed() > 0)
                            {
                                execution.advance_with_available_packing(1).unwrap();
                            } else {
                                execution.advance(1).unwrap();
                            }
                        }
                    };
                    let measure = || ergodis_test_alloc::measure_current_thread_allocations(run);
                    // Enter once before counting caller and worker work in every advance.
                    let (_, events) = if mode >= 5 {
                        pool.install(measure)
                    } else {
                        measure()
                    };
                    assert_eq!(events, Default::default());
                    assert_eq!(execution.result().distance, expected.distance);
                }
            }
        }
    }
}
#[test]
fn parallel_scratch_reuse_and_depth_rejection() {
    let make_plan = |n: usize| {
        let physical = Matrix::new::<2>(1, n, vec![1; n]).unwrap();
        let mut row = vec![0; n];
        row[0] = 1;
        let logical = Matrix::new::<2>(1, n, row).unwrap();
        Arc::new(CompiledWideCssDistance::compile(&physical, &logical).unwrap())
    };
    let plan = make_plan(8);
    let source = CssRootExecution::new(Arc::clone(&plan), 0, 6, 1).unwrap();
    let mut scratch = source.prepare_parallel(2).unwrap();
    for n in [8, 7, 8] {
        let plan = make_plan(n);
        for depth in [6, 4] {
            for anchor in [0, 1] {
                let expected = plan
                    .search_bounded_syndrome_driven(&[anchor], depth)
                    .unwrap();
                let mut run = CssRootExecution::new(Arc::clone(&plan), anchor, depth, 4).unwrap();
                run.prepare_available_packing();
                while !run.complete() {
                    run.advance_parallel_with_compiled_packing(&mut scratch, 2)
                        .unwrap();
                }
                assert_eq!(run.result().distance, expected.distance);
            }
        }
    }
    let mut deeper = CssRootExecution::new(plan, 0, 8, 4).unwrap();
    deeper.prepare_available_packing();
    let before = deeper.stats();
    let distance = deeper.result().distance;
    assert!(deeper
        .advance_parallel_with_compiled_packing(&mut scratch, 1)
        .is_err());
    assert_eq!(deeper.branches_completed(), 0);
    assert_eq!(deeper.stats(), before);
    assert_eq!(deeper.result().distance, distance);
}
#[test]
fn invalid_step_leaves_frontier_unchanged() {
    let physical = Matrix::new::<2>(1, 8, vec![1; 8]).unwrap();
    let logical = Matrix::new::<2>(1, 8, vec![1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    let plan = Arc::new(CompiledWideCssDistance::compile(&physical, &logical).unwrap());
    let mut run = CssRootExecution::new(plan, 0, 4, 1).unwrap();
    let before = run.stats();
    assert_eq!(run.advance(0), Err(CssDistanceError::InvalidFrontierBudget));
    assert_eq!(
        run.advance_with_compiled_packing(1),
        Err(CssDistanceError::MissingResidualCompilation)
    );
    assert_eq!(before, run.stats());
    assert_eq!(run.branches_completed(), 0);
}
