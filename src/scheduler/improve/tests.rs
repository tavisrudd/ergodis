use super::super::tests::{assert_fits, brute_force_repairs, split_mix};
use super::super::Filling;
use super::*;

/// `problem` improved from an empty plan at a price of one unit in 64.
fn improved(problem: &WeightedRepairProblem, most: usize, work: u64) -> Plan {
    let multipliers = vec![1; problem.capacities.len()];
    let order = problem.cheapest_first(&multipliers);
    let ranking = Ranking {
        multipliers: &multipliers,
        order: &order,
    };
    problem.improved_plan(&[], ranking, 6, most, work).0
}

#[test]
fn an_improved_plan_fits_and_reaches_the_brute_force_optimum() {
    for seed in 0..80 {
        let mut state = seed;
        let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
        let width = 1 + below(3) as usize;
        let capacities: Vec<u32> = (0..width).map(|_| 5 + below(10)).collect();
        let families: Vec<Vec<Vec<u32>>> = (0..7)
            .map(|_| {
                let options = 0..1 + below(3);
                options
                    .map(|_| (0..width).map(|_| below(9)).collect())
                    .collect()
            })
            .collect();
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let optimum = brute_force_repairs(&capacities, &families);
        let plan = improved(&problem, optimum, 1 << 20);
        assert_fits(&problem, &plan);
        assert_eq!(plan.len(), optimum, "{capacities:?} {families:?}");
    }
}

#[test]
fn an_improved_plan_is_never_smaller_and_repeats() {
    // Three jobs of 2 units fill the 6; first fit takes the 4 and one 2.
    let families = [4, 2, 2, 2].map(|size| vec![vec![size]]);
    let problem = WeightedRepairProblem::from_families(&[6], &families).unwrap();
    let start = Filling::new(&problem, &[]).in_demand_order().plan;
    assert_eq!(start.len(), 2);
    let ranking = Ranking {
        multipliers: &[1],
        order: &[1, 2, 3, 0],
    };
    let from = |work| problem.improved_plan(&start, ranking, 3, 4, work);
    assert_eq!(from(0), (start.clone(), 0));
    for work in [1, 10, 100, 1000] {
        let (plan, examined) = from(work);
        assert_fits(&problem, &plan);
        assert!(plan.len() >= start.len());
        assert_eq!(from(work), (plan, examined));
    }
    assert_eq!(from(1000).0.len(), 3);
}

#[test]
fn improving_a_plan_allocates_nothing_in_its_rounds() {
    let families = vec![vec![vec![3, 1], vec![1, 3]]; 9];
    let problem = WeightedRepairProblem::from_families(&[10, 10], &families).unwrap();
    let multipliers = [1, 1];
    let order = problem.cheapest_first(&multipliers);
    let ranking = Ranking {
        multipliers: &multipliers,
        order: &order,
    };
    let mut improver = Improver::new(&problem, &[], ranking, 3);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for round in 1..=1_000 {
            improver.round(round);
        }
    });
    assert_eq!(events, Default::default());
}
