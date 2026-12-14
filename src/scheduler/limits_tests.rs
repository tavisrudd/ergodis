use super::tests::generic_load_instance;
use super::*;

const HOUR: Option<Duration> = Some(Duration::from_secs(3600));

fn work_refusal(limit: u64) -> SchedulerError {
    SchedulerError::Refused(Refusal::capacity(Resource::Work, limit))
}

fn limits(max_transitions: u64) -> ScheduleLimits {
    ScheduleLimits {
        max_transitions,
        timeout: HOUR,
    }
}

fn unit_load_families(demands: usize, resources: usize) -> Vec<Vec<Vec<u32>>> {
    (0..demands)
        .map(|demand| {
            (0..resources)
                .map(|resource| {
                    let mut loads = vec![0_u32; resources];
                    loads[resource] = 1 + u32::from((demand + resource) % 3 == 0);
                    loads
                })
                .collect()
        })
        .collect()
}

fn counted_type_families() -> Vec<Vec<Vec<u32>>> {
    (0..64)
        .map(|demand| match demand % 3 {
            0 => vec![vec![1, 0], vec![0, 2]],
            1 => vec![vec![2, 0], vec![1, 1]],
            _ => vec![vec![0, 3], vec![1, 2]],
        })
        .collect()
}

/// One instance per backend the adaptive solve selects: sparse Pareto,
/// graded narrow dense lattice, graded shell, and the counted-type scan.
fn instances() -> Vec<WeightedRepairProblem> {
    let shell = (0..4)
        .map(|_| vec![vec![1, 0], vec![0, 1]])
        .collect::<Vec<_>>();
    vec![
        generic_load_instance(0x5eed, 6, 8, 4, 9, 40),
        WeightedRepairProblem::from_families(&[5; 6], &unit_load_families(8, 6)).unwrap(),
        WeightedRepairProblem::from_families(&[4_096, 4_096], &shell).unwrap(),
        WeightedRepairProblem::from_families(&[12, 12], &counted_type_families()).unwrap(),
    ]
}

#[test]
fn the_instances_reach_each_adaptive_backend() {
    let [sparse, dense, shell, counted] = <[_; 4]>::try_from(instances()).ok().unwrap();
    assert_eq!(
        sparse.recommended_backend(),
        WeightedSchedulerBackend::SparsePareto
    );
    assert!(sparse.solve_counted_types().unwrap().is_none());
    for problem in [&dense, &shell] {
        assert_eq!(
            problem.recommended_backend(),
            WeightedSchedulerBackend::DenseLattice
        );
        assert!(problem.solve_counted_types().unwrap().is_none());
    }
    assert!(dense.dense_state_space().is_some() && shell.dense_state_space().is_none());
    assert!(counted.solve_counted_types().unwrap().is_some());
}

#[test]
fn a_tiny_work_limit_stops_every_backend_with_a_work_refusal() {
    for problem in instances() {
        let mut workspace = WeightedRepairWorkspace::new();
        assert_eq!(
            problem.solve_adaptive_limited_with_workspace(&mut workspace, limits(1)),
            Err(work_refusal(1))
        );
    }
}

/// Four demands of each of two types: the relaxation takes the lighter type
/// eight times, which exceeds its multiplicity, so the counted-type scan
/// declines and a general backend solves.
fn declined_counted_type_instance() -> WeightedRepairProblem {
    let families = (0..8)
        .map(|demand| vec![vec![1 + u32::from(demand % 2 == 1)]])
        .collect::<Vec<_>>();
    WeightedRepairProblem::from_families(&[8], &families).unwrap()
}

#[test]
fn a_declined_counted_scan_counts_in_transitions_examined() {
    let problem = declined_counted_type_instance();
    assert!(problem.solve_counted_types().unwrap().is_none());
    let backend = match problem.recommended_backend() {
        WeightedSchedulerBackend::SparsePareto => problem.solve().unwrap(),
        WeightedSchedulerBackend::DenseLattice => problem.solve_dense_lattice().unwrap(),
    };
    let adaptive = problem.solve_adaptive().unwrap();
    assert_eq!(adaptive.repaired_count(), 6);
    assert_eq!(adaptive.assignment, backend.assignment);
    assert!(adaptive.transitions_examined > backend.transitions_examined);
}

#[test]
fn a_work_limit_equal_to_the_work_reproduces_the_unlimited_answer() {
    let mut problems = instances();
    problems.push(declined_counted_type_instance());
    for problem in problems {
        let expected = problem.solve_adaptive().unwrap();
        let work = expected.transitions_examined;
        let mut workspace = WeightedRepairWorkspace::new();
        let answer = problem
            .solve_adaptive_limited_with_workspace(&mut workspace, limits(work))
            .unwrap();
        assert_eq!(answer, expected);
        assert_eq!(answer.dominance, expected.dominance);
        assert_eq!(answer.dominance_witnesses, expected.dominance_witnesses);
        assert_eq!(
            problem.solve_adaptive_limited_with_workspace(&mut workspace, limits(work - 1)),
            Err(work_refusal(work - 1))
        );
    }
}

#[test]
fn general_dense_and_flat_kernels_honour_the_work_limit() {
    let problem = generic_load_instance(0x5eed, 3, 6, 3, 4, 9);
    for solve in [
        WeightedRepairProblem::solve_impl::<false, false, false>,
        WeightedRepairProblem::solve_impl::<true, false, false>,
        WeightedRepairProblem::solve_impl::<true, true, false>,
        WeightedRepairProblem::solve_impl::<true, true, true>,
    ] {
        let expected = solve(
            &problem,
            false,
            &mut Governor::new(ScheduleLimits::UNLIMITED),
        )
        .unwrap();
        let work = expected.transitions_examined;
        let mut governor = Governor::new(limits(work));
        assert_eq!(solve(&problem, false, &mut governor).unwrap(), expected);
        let mut governor = Governor::new(limits(work - 1));
        assert_eq!(
            solve(&problem, false, &mut governor),
            Err(work_refusal(work - 1))
        );
    }
}

#[test]
fn an_unrepresentable_timeout_sets_no_deadline() {
    let problem = generic_load_instance(0x5eed, 4, 24, 6, 5, 30);
    let expected = problem.solve_adaptive().unwrap();
    let limits = ScheduleLimits {
        max_transitions: u64::MAX,
        timeout: Some(Duration::MAX),
    };
    assert_eq!(Governor::new(limits).deadline, None);
    let mut workspace = WeightedRepairWorkspace::new();
    assert_eq!(
        problem
            .solve_adaptive_limited_with_workspace(&mut workspace, limits)
            .unwrap(),
        expected
    );
}

#[test]
fn a_sub_millisecond_timeout_reports_a_whole_millisecond() {
    let problem = generic_load_instance(0x5eed, 4, 24, 6, 5, 30);
    let limits = ScheduleLimits {
        max_transitions: u64::MAX,
        timeout: Some(Duration::from_nanos(1)),
    };
    let mut workspace = WeightedRepairWorkspace::new();
    assert_eq!(
        problem.solve_adaptive_limited_with_workspace(&mut workspace, limits),
        Err(SchedulerError::Refused(Refusal::capacity(
            Resource::WallTime,
            1
        )))
    );
}

#[test]
fn an_elapsed_deadline_stops_the_search_with_a_wall_time_refusal() {
    let problem = generic_load_instance(0x5eed, 4, 24, 6, 5, 30);
    assert!(problem.solve().unwrap().transitions_examined >= DEADLINE_STRIDE);
    let limits = ScheduleLimits {
        max_transitions: u64::MAX,
        timeout: Some(Duration::ZERO),
    };
    let mut workspace = WeightedRepairWorkspace::new();
    assert_eq!(
        problem.solve_adaptive_limited_with_workspace(&mut workspace, limits),
        Err(SchedulerError::Refused(Refusal::capacity(
            Resource::WallTime,
            0
        )))
    );
}

#[test]
fn warm_limited_solves_allocate_nothing() {
    for problem in [instances().swap_remove(0), instances().swap_remove(3)] {
        let mut workspace = WeightedRepairWorkspace::new();
        let limits = limits(u64::MAX / 2);
        let expected = problem
            .solve_adaptive_limited_with_workspace(&mut workspace, limits)
            .unwrap();
        let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
            let mut last = None;
            for _ in 0..4 {
                last = Some(
                    problem
                        .solve_adaptive_limited_with_workspace(&mut workspace, limits)
                        .unwrap(),
                );
            }
            last.unwrap()
        });
        assert_eq!(answer, expected);
        assert_eq!(events, Default::default());
    }
}

#[cfg(feature = "parallel")]
#[test]
fn parallel_limited_solves_match_the_unlimited_answer_and_refuse_tiny_limits() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(3)
        .build()
        .unwrap();
    for problem in instances() {
        let mut workspace = WeightedRepairWorkspace::new();
        let expected = pool.install(|| problem.solve_adaptive_parallel().unwrap());
        let answer = pool.install(|| {
            problem.solve_adaptive_parallel_limited_with_workspace(
                &mut workspace,
                limits(expected.transitions_examined),
            )
        });
        assert_eq!(answer.unwrap(), expected);
        let refused = pool.install(|| {
            problem.solve_adaptive_parallel_limited_with_workspace(&mut workspace, limits(1))
        });
        assert_eq!(refused, Err(work_refusal(1)));
    }
}
