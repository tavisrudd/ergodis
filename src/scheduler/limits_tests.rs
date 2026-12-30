use super::reference_tests::reference;
use super::tests::{brute_force_repairs, generic_load_instance, split_mix};
use super::*;

const HOUR: Option<Duration> = Some(Duration::from_secs(3600));

fn work_refusal(limit: u64) -> SchedulerError {
    SchedulerError::Refused(Refusal::capacity(Resource::Work, limit))
}

fn limits(max_work: u64) -> ScheduleLimits {
    ScheduleLimits {
        max_work,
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
        let work = expected.work();
        let mut workspace = WeightedRepairWorkspace::new();
        let answer = problem
            .solve_adaptive_limited_with_workspace(&mut workspace, limits(work))
            .unwrap();
        assert_eq!(answer, expected);
        assert_eq!(answer.work(), work);
        assert_eq!(answer.dominance, expected.dominance);
        assert_eq!(answer.dominance_witnesses, expected.dominance_witnesses);
        assert_eq!(
            problem.solve_adaptive_limited_with_workspace(&mut workspace, limits(work - 1)),
            Err(work_refusal(work - 1))
        );
    }
}

#[test]
fn general_dense_kernels_honour_the_work_limit() {
    let problem = generic_load_instance(0x5eed, 3, 6, 3, 4, 9);
    let right = reference(&problem.capacities, &problem.materialize_families()).answer;
    for solve in [
        WeightedRepairProblem::solve_dense::<false, false>,
        WeightedRepairProblem::solve_dense::<true, false>,
        WeightedRepairProblem::solve_dense::<true, true>,
    ] {
        let expected = solve(
            &problem,
            false,
            &mut Governor::new(ScheduleLimits::UNLIMITED),
        )
        .unwrap();
        assert_eq!(expected, right);
        let work = expected.work();
        let mut governor = Governor::new(limits(work));
        let answer = solve(&problem, false, &mut governor).unwrap();
        assert_eq!((answer.work(), answer), (work, expected));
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
        max_work: u64::MAX,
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
        max_work: u64::MAX,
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
        max_work: u64::MAX,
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
                limits(expected.work()),
            )
        });
        assert_eq!(answer.unwrap(), expected);
        let refused = pool.install(|| {
            problem.solve_adaptive_parallel_limited_with_workspace(&mut workspace, limits(1))
        });
        assert_eq!(refused, Err(work_refusal(1)));
    }
}

/// Problems of one to eight kinds of job, each of which comes up four to nine
/// times, on one to three resources.
#[cfg(feature = "parallel")]
fn problems_of_few_kinds(count: u64) -> impl Iterator<Item = WeightedRepairProblem> {
    (0..count).map(|seed| {
        let mut state = 0x4b1d_0000 + seed;
        let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
        let width = 1 + (seed % 3) as usize;
        let kinds = 1 + below(8) as usize;
        let most = [200, 24, 9][width - 1];
        let capacities = (0..width).map(|_| 6 + below(most)).collect::<Vec<_>>();
        let largest = capacities.iter().min().unwrap() / (1 + below(4));
        let kinds = (0..kinds)
            .map(|_| {
                (0..1 + below(3))
                    .map(|_| (0..width).map(|_| below(u64::from(largest) + 1)).collect())
                    .collect()
            })
            .collect::<Vec<Vec<Vec<u32>>>>();
        let jobs = kinds.len() * (4 + below(6)) as usize;
        let families = kinds.into_iter().cycle().take(jobs).collect::<Vec<_>>();
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        match seed % 2 {
            0 => problem.with_adaptive_count_bound(),
            _ => problem,
        }
    })
}

/// Solves with one thread and through the parallel entry with two, three and
/// four, at limits spread over the work and without one: the answer or the
/// stop, its plan, and the number of jobs that the search counted are the same.
#[cfg(feature = "parallel")]
#[test]
fn any_number_of_threads_gives_the_same_plan_work_and_stop() {
    let pools = [2, 3, 4].map(|threads| {
        (rayon::ThreadPoolBuilder::new().num_threads(threads))
            .build()
            .unwrap()
    });
    let mut problems = vec![instances().remove(3), declined_counted_type_instance()];
    problems.extend(pruning_instances().into_iter().map(|(_, problem)| problem));
    // The legacy mode of the first of them, whose search uses one thread too.
    problems.remove(3);
    // Its table has enough places to divide among the threads.
    problems.push(generic_load_instance(0x0dd, 3, 6, 6, 14, 40));
    problems.extend(problems_of_few_kinds(30));
    let (mut answered_by_kinds, mut declined, mut stops) = (0, 0, 0);
    for (index, problem) in problems.iter().enumerate() {
        let mut workspace = WeightedRepairWorkspace::new();
        let work = problem.solve_adaptive().unwrap().work();
        if work != 0 {
            match problem.solve_counted_types().unwrap() {
                Some(_) => answered_by_kinds += 1,
                None => declined += 1,
            }
        }
        for step in 0..=4 {
            let limits = limits(work * step / 3);
            let one = problem.solve_adaptive_limited_with_workspace(&mut workspace, limits);
            let stopped = workspace.plan_before_stop().cloned();
            let counted = workspace.counted_demands();
            stops += usize::from(one.is_err());
            for pool in &pools {
                let many = pool.install(|| {
                    problem.solve_adaptive_parallel_limited_with_workspace(&mut workspace, limits)
                });
                let place = format!("problem {index}, {limits:?}, {pool:?}");
                let works = [&one, &many].map(|answer| answer.as_ref().ok().map(|a| a.work()));
                assert_eq!(works[0], works[1], "{place}");
                assert_eq!(many, one, "{place}");
                assert_eq!(workspace.plan_before_stop(), stopped.as_ref(), "{place}");
                assert_eq!(workspace.counted_demands(), counted, "{place}");
            }
        }
    }
    assert!(answered_by_kinds > 0 && declined > 0 && stops > 0);
}

#[test]
fn dominance_pruning_counts_toward_the_work_limit() {
    let problem = instances().swap_remove(0);
    let expected = problem.solve_adaptive().unwrap();
    assert!(expected.pruning_work > 0);
    assert_eq!(
        expected.work(),
        expected.transitions_examined + expected.pruning_work
    );
    let mut workspace = WeightedRepairWorkspace::new();
    let limit = expected.transitions_examined;
    assert_eq!(
        problem.solve_adaptive_limited_with_workspace(&mut workspace, limits(limit)),
        Err(work_refusal(limit))
    );
}

/// The plan left after a work-limit stop: distinct demands in order, each
/// with one of its own options, within the capacities, no larger than the
/// optimum, and with the work past the limit.
fn assert_feasible_plan(
    problem: &WeightedRepairProblem,
    plan: &StoppedPlan,
    optimum: usize,
    limit: u64,
) {
    let families = problem.materialize_families();
    let mut totals = vec![0_u64; problem.capacities.len()];
    for pair in plan.assignment.windows(2) {
        assert!(pair[0].demand < pair[1].demand);
    }
    for choice in &plan.assignment {
        assert!(families[choice.demand as usize]
            .iter()
            .any(|loads| **loads == *choice.loads));
        for (total, &load) in totals.iter_mut().zip(&choice.loads) {
            *total += u64::from(load);
        }
    }
    for (&total, &capacity) in totals.iter().zip(&problem.capacities) {
        assert!(total <= u64::from(capacity));
    }
    assert!(!plan.assignment.is_empty() && plan.assignment.len() <= optimum);
    // The block that crossed the limit is counted.
    assert!(plan.work > limit);
    // The prices prove the bound, which the optimum cannot pass: the price of
    // all the capacity, plus what each demand's cheapest option costs below
    // one demand.
    let denominator = i128::from(plan.denominator);
    assert!(denominator > 0 && plan.multipliers.iter().all(|&price| price >= 0));
    let cost = |loads: &[u32]| -> i128 {
        let products = loads.iter().zip(&plan.multipliers);
        products.map(|(&l, &p)| i128::from(l) * i128::from(p)).sum()
    };
    let below_one = families.iter().map(|options| {
        let least = options.iter().map(|loads| cost(loads)).min();
        least.map_or(0, |least| (denominator - least).max(0))
    });
    let proved = (cost(&problem.capacities) + below_one.sum::<i128>()) / denominator;
    assert_eq!(plan.at_most as i128, proved);
    assert!(plan.assignment.len() <= plan.at_most);
    // A caller that does not know the optimum gives the number of demands.
    assert!(optimum <= plan.at_most || optimum == families.len());
}

#[test]
fn a_search_stopped_by_a_limit_leaves_its_best_plan() {
    for problem in instances() {
        let expected = problem.solve_adaptive().unwrap();
        let limit = expected.work() / 2;
        let mut workspace = WeightedRepairWorkspace::new();
        assert_eq!(
            problem.solve_adaptive_limited_with_workspace(&mut workspace, limits(limit)),
            Err(work_refusal(limit))
        );
        let plan = workspace.plan_before_stop().unwrap();
        assert_feasible_plan(&problem, plan, expected.repaired_count(), limit);
        problem
            .solve_adaptive_limited_with_workspace(&mut workspace, limits(u64::MAX))
            .unwrap();
        assert_eq!(workspace.plan_before_stop(), None);
    }
}

#[test]
fn a_stop_before_the_first_layer_leaves_a_first_fit_plan() {
    // The first layer is charged one transition, so a limit of zero stops
    // before it; each job's one option fits beside the other's.
    let families = vec![vec![vec![1, 0]], vec![vec![0, 1]]];
    let problem = WeightedRepairProblem::from_families(&[1, 1], &families).unwrap();
    let mut workspace = WeightedRepairWorkspace::new();
    assert_eq!(
        problem.solve_adaptive_limited_with_workspace(&mut workspace, limits(0)),
        Err(work_refusal(0))
    );
    let choice = |demand, loads: [u32; 2]| WeightedRepairChoice {
        demand,
        loads: loads.into(),
    };
    let plan = StoppedPlan {
        assignment: [choice(0, [1, 0]), choice(1, [0, 1])].into(),
        // The first layer's one transition crossed the limit.
        work: 1,
        // Both demands have an option, which prices of zero count.
        at_most: 2,
        multipliers: [0, 0].into(),
        denominator: 1,
    };
    assert_eq!(workspace.plan_before_stop(), Some(&plan));
}

/// Instances whose stops fall in each pruning pass: the certified scan, the
/// scan without records that the legacy dominance mode runs, the dense lattice
/// pass, and the scan without records in the dense backend.
fn pruning_instances() -> Vec<(&'static str, WeightedRepairProblem)> {
    let legacy =
        generic_load_instance(0x5eed, 5, 8, 3, 9, 30).with_dominance_mode(DominanceMode::Legacy);
    vec![
        ("certified", generic_load_instance(0x5eed, 5, 8, 3, 9, 30)),
        ("kept only", legacy),
        (
            "dense lattice",
            generic_load_instance(0x0dd, 2, 12, 3, 4, 15),
        ),
        (
            "dense kept only",
            generic_load_instance(0xbead, 2, 10, 4, 40, 200),
        ),
    ]
}

/// Stop `solve` at eight work limits spread over the unlimited work; check
/// each stop's plan, then that the same workspace solves without a limit
/// exactly as a fresh one does. Returns the pass each stop fell in.
fn assert_stops_and_reuse(
    name: &str,
    problem: &WeightedRepairProblem,
    solve: impl Fn(
        &mut WeightedRepairWorkspace,
        ScheduleLimits,
    ) -> Result<WeightedParallelRepairResult, SchedulerError>,
) -> Vec<WorkPass> {
    let expected = solve(&mut WeightedRepairWorkspace::new(), limits(u64::MAX / 2)).unwrap();
    assert!(expected.pruning_work > 0, "{name}");
    let mut workspace = WeightedRepairWorkspace::new();
    let mut passes = Vec::new();
    for step in 1..=8 {
        let limit = expected.work() * step / 9;
        assert_eq!(
            solve(&mut workspace, limits(limit)),
            Err(work_refusal(limit)),
            "{name}, limit {limit}"
        );
        passes.push(workspace.stop_pass.unwrap());
        let plan = workspace.plan_before_stop().unwrap();
        assert_feasible_plan(problem, plan, expected.repaired_count(), limit);
        let again = solve(&mut workspace, limits(u64::MAX / 2)).unwrap();
        assert_eq!(
            (again.work(), &again),
            (expected.work(), &expected),
            "{name}"
        );
        assert_eq!(again.dominance, expected.dominance, "{name}");
        assert_eq!(
            again.dominance_witnesses, expected.dominance_witnesses,
            "{name}"
        );
        assert_eq!(workspace.plan_before_stop(), None);
        assert_eq!(workspace.stop_pass, None);
    }
    passes
}

#[test]
fn stops_inside_each_pruning_pass_leave_feasible_plans_and_a_reusable_workspace() {
    let serial = [
        WorkPass::Certified,
        WorkPass::KeptOnly,
        WorkPass::DenseLattice,
        WorkPass::KeptOnly,
    ];
    for ((name, problem), pass) in pruning_instances().into_iter().zip(serial) {
        let passes = assert_stops_and_reuse(name, &problem, |workspace, limits| {
            problem.solve_adaptive_limited_with_workspace(workspace, limits)
        });
        assert!(passes.contains(&pass), "{name}: {passes:?}");
    }
}

#[cfg(feature = "parallel")]
#[test]
fn parallel_stops_leave_feasible_plans_and_a_reusable_workspace() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(3)
        .build()
        .unwrap();
    let parallel = [
        WorkPass::Certified,
        WorkPass::KeptOnly,
        WorkPass::DenseLattice,
        WorkPass::KeptOnly,
    ];
    for ((name, problem), pass) in pruning_instances().into_iter().zip(parallel) {
        let passes = pool.install(|| {
            assert_stops_and_reuse(name, &problem, |workspace, limits| {
                problem.solve_adaptive_parallel_limited_with_workspace(workspace, limits)
            })
        });
        assert!(passes.contains(&pass), "{name}: {passes:?}");
    }
}
#[test]
fn the_pruning_instances_reach_each_pruning_pass() {
    let [certified, legacy, lattice, kept_only] =
        <[_; 4]>::try_from(pruning_instances()).ok().unwrap();
    let sparse = WeightedSchedulerBackend::SparsePareto;
    let dense = WeightedSchedulerBackend::DenseLattice;
    assert_eq!(certified.1.recommended_backend(), sparse);
    assert!(certified.1.solve().unwrap().dominance.comparisons > 0);
    assert_eq!(legacy.1.recommended_backend(), sparse);
    assert_eq!(legacy.1.solve().unwrap().dominance.comparisons, 0);
    for (_, problem) in [&lattice, &kept_only] {
        assert_eq!(problem.recommended_backend(), dense);
        assert!(problem.positive_grading().is_none());
    }
}

/// The number of jobs that a short greedy loop assigns: it goes through every
/// option of every job by the largest share the option takes of any one
/// capacity, the smallest first, and takes each that fits for a job without
/// one.
fn greedy_count(problem: &WeightedRepairProblem) -> usize {
    let families = problem.materialize_families();
    let share = |loads: &[u32]| {
        loads
            .iter()
            .zip(&problem.capacities)
            .map(|(&load, &capacity)| {
                // Every two unequal shares differ by at least 1/2^64.
                (u128::from(load) << 64) / u128::from(capacity.max(1))
            })
            .max()
    };
    let mut choices = (families.iter().enumerate())
        .flat_map(|(job, options)| options.iter().map(move |loads| (job, loads)))
        .collect::<Vec<_>>();
    choices.sort_by_key(|(_, loads)| share(loads));
    let mut left = problem.capacities.to_vec();
    let mut assigned = vec![false; families.len()];
    for (job, loads) in choices {
        if !assigned[job] && loads.iter().zip(&left).all(|(load, room)| load <= room) {
            assigned[job] = true;
            left.iter_mut()
                .zip(loads)
                .for_each(|(room, load)| *room -= load);
        }
    }
    assigned.iter().filter(|&&assigned| assigned).count()
}

/// Stops the search at each of `limits`, which ascend, in turn, and checks
/// each plan: that it fits, that it assigns no more than `optimum`, and no
/// fewer than the greedy loop or the plan at the limit before. Returns the
/// number of stops, and of stops with a larger plan than the one before.
fn assert_plans_never_shrink(
    problem: &WeightedRepairProblem,
    optimum: usize,
    ascending: impl Iterator<Item = u64> + Clone,
) -> (usize, usize) {
    let (mut stops, mut grown) = (0, 0);
    for parallel in [false, cfg!(feature = "parallel")] {
        let mut least = greedy_count(problem);
        let mut workspace = WeightedRepairWorkspace::new();
        for (index, limit) in ascending.clone().enumerate() {
            #[cfg(feature = "parallel")]
            let answer = match parallel {
                true => problem
                    .solve_adaptive_parallel_limited_with_workspace(&mut workspace, limits(limit)),
                false => {
                    problem.solve_adaptive_limited_with_workspace(&mut workspace, limits(limit))
                }
            };
            #[cfg(not(feature = "parallel"))]
            let answer =
                problem.solve_adaptive_limited_with_workspace(&mut workspace, limits(limit));
            if let Ok(answer) = answer {
                assert_eq!(answer.repaired_count(), optimum);
                break;
            }
            let plan = workspace.plan_before_stop().unwrap();
            assert_feasible_plan(problem, plan, optimum, limit);
            let assigned = plan.assignment.len();
            assert!(assigned >= least, "{assigned} after {least} at {limit}");
            stops += 1;
            grown += usize::from(index != 0 && assigned > least);
            least = assigned;
        }
        let _ = parallel;
    }
    (stops, grown)
}

#[test]
fn a_larger_limit_never_leaves_a_smaller_plan() {
    let limits = || (0..18).map(|step| 5 * step * step * step);
    // A reported case: the plan shrank from 9 jobs to 8.
    let jobs = [
        [8, 6, 7],
        [1, 8, 3],
        [7, 6, 3],
        [2, 3, 2],
        [1, 2, 2],
        [5, 1, 5],
        [4, 7, 2],
        [5, 7, 8],
        [4, 7, 3],
        [2, 2, 4],
        [4, 4, 3],
        [8, 6, 3],
    ]
    .map(|loads| vec![loads.to_vec()]);
    let mut problems = vec![(vec![85, 42, 156], jobs.to_vec())];
    for seed in 0..12_u64 {
        let mut state = 0x57_0b + seed;
        let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
        let width = 1 + (seed % 3) as usize;
        // With one unit, every option loads one resource alike, which the
        // graded kernels take.
        let graded = seed % 4 == 0;
        let capacities = (0..width).map(|_| 9 + below(12)).collect::<Vec<_>>();
        let families = (0..7)
            .map(|_| {
                (0..1 + below(3))
                    .map(|_| match graded {
                        true => {
                            let mut loads = vec![0; width];
                            loads[below(width as u64) as usize] += 2;
                            loads[below(width as u64) as usize] += 3;
                            loads
                        }
                        false => (0..width).map(|_| below(9)).collect(),
                    })
                    .collect()
            })
            .collect();
        problems.push((capacities, families));
    }
    // Jobs packed onto two equal machines of two resources. For the first
    // problem the search finds a larger plan than the one it starts from.
    let on_either =
        |(first, second): (u32, u32)| vec![vec![first, second, 0, 0], vec![0, 0, first, second]];
    let jobs = [(3, 3), (8, 3), (10, 6), (6, 10), (4, 10), (8, 7), (3, 8)];
    problems.push((vec![20; 4], jobs.map(on_either).to_vec()));
    for seed in 0..10_u64 {
        let mut state = 0x9ac_0000 + seed;
        let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
        let jobs = (0..7).map(|_| on_either((3 + below(8), 3 + below(8))));
        problems.push((vec![20; 4], jobs.collect()));
    }
    let (mut stops, mut grown) = (0, 0);
    let mut backends = Vec::new();
    for (capacities, families) in &problems {
        let optimum = brute_force_repairs(capacities, families);
        let problem = WeightedRepairProblem::from_families(capacities, families).unwrap();
        backends.push((
            problem.recommended_backend(),
            problem.positive_grading().is_some(),
        ));
        for problem in [problem.clone(), problem.with_adaptive_count_bound()] {
            let counts = assert_plans_never_shrink(&problem, optimum, limits());
            stops += counts.0;
            grown += counts.1;
        }
    }
    assert!(stops > 0 && grown > 0, "{stops} {grown}");
    let dense = WeightedSchedulerBackend::DenseLattice;
    for route in [
        (dense, true),
        (dense, false),
        (WeightedSchedulerBackend::SparsePareto, false),
    ] {
        assert!(backends.contains(&route), "{route:?}");
    }
}

#[test]
fn plans_never_shrink_in_any_pruning_pass_or_when_few_layers_are_completed() {
    for (_, problem) in pruning_instances() {
        let optimum = problem.solve_adaptive().unwrap().repaired_count();
        let steps = (0..12).map(|step| (1 << (2 * step)) - 1);
        assert_plans_never_shrink(&problem, optimum, steps);
    }
    // 20 jobs of 100 options on 64 resources: completing all 20 layers takes
    // more than the work allowed for it.
    let problem = generic_load_instance(0x5eed, 64, 20, 100, 9, 30);
    assert!(2 * 64 * 20 * problem.option_count as usize > STOP_FILL_WORK);
    let steps = (0..5).map(|step| 10 << (3 * step));
    assert!(assert_plans_never_shrink(&problem, 20, steps).0 > 0);
}
