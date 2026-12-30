//! The layered searches against one written out in the plainest way.

use std::collections::BTreeMap;

use super::tests::{brute_force_repairs, split_mix};
use super::*;

/// What [`reference`] found.
pub(super) struct Reference {
    /// The answer, without records of pruning.
    pub(super) answer: WeightedParallelRepairResult,
    /// How often a plan met another of the same length and loads.
    pub(super) equal_loads: u32,
    /// The states of the last layer with a longest plan.
    pub(super) longest: usize,
}

/// The answer of every layered search that deletes all dominated states. A state is
/// the loads of a plan and the plan: each demand with the place of its option among
/// the options kept. Every two states of a layer are compared. Of plans with equal
/// loads the longer stays, or else the earlier. Of the longest plans at the end, the
/// one is chosen that is last in the order of demands and options.
///
/// It calls no code of the solver, so that a fault there does not change it too.
pub(super) fn reference(capacities: &[u32], families: &[Vec<Vec<u32>>]) -> Reference {
    type State = (Vec<u64>, Vec<(u32, usize)>);
    let below = |left: &[u32], right: &[u32]| left.iter().zip(right).all(|(l, r)| l <= r);
    let kept_options: Vec<Vec<&Vec<u32>>> = families
        .iter()
        .map(|family| {
            let mut fitting: Vec<_> = (family.iter())
                .filter(|option| below(option, capacities))
                .collect();
            fitting.sort();
            fitting.dedup();
            let least = |option: &&&Vec<u32>| {
                !(fitting.iter()).any(|other| other != *option && below(other, option))
            };
            fitting.iter().filter(least).copied().collect()
        })
        .collect();
    let dominates = |(left, left_plan): &State, (right, right_plan): &State| {
        left != right
            && left_plan.len() >= right_plan.len()
            && left.iter().zip(right).all(|(l, r)| l <= r)
    };

    let mut states: Vec<State> = vec![(vec![0; capacities.len()], Vec::new())];
    let (mut transitions, mut peak, mut equal_loads) = (0, 1, 0);
    for (demand, options) in (0..).zip(&kept_options) {
        let mut layer = states.clone();
        for (loads, plan) in &states {
            for (place, option) in options.iter().enumerate() {
                transitions += 1;
                let sums: Vec<u64> = (loads.iter().zip(*option))
                    .map(|(&load, &more)| load + u64::from(more))
                    .collect();
                if (sums.iter().zip(capacities)).any(|(&sum, &most)| sum > u64::from(most)) {
                    continue;
                }
                let mut longer = plan.clone();
                longer.push((demand, place));
                match layer.iter_mut().find(|(loads, _)| *loads == sums) {
                    Some((_, plan)) if plan.len() < longer.len() => *plan = longer,
                    Some((_, plan)) => equal_loads += u32::from(plan.len() == longer.len()),
                    None => layer.push((sums, longer)),
                }
            }
        }
        states = (layer.iter())
            .filter(|state| !layer.iter().any(|other| dominates(other, state)))
            .cloned()
            .collect();
        peak = peak.max(states.len());
    }

    let most = states.iter().map(|(_, plan)| plan.len()).max().unwrap();
    let longest = states.iter().filter(|(_, plan)| plan.len() == most);
    let count = longest.clone().count();
    let (loads, plan) = longest.max_by(|left, right| left.1.cmp(&right.1)).unwrap();
    let assignment = plan.iter().map(|&(demand, place)| WeightedRepairChoice {
        demand,
        loads: kept_options[demand as usize][place].as_slice().into(),
    });
    let assigned = |demand: &u32| plan.iter().any(|(other, _)| other == demand);
    Reference {
        answer: WeightedParallelRepairResult {
            assignment: assignment.collect(),
            unmatched_demands: (0..families.len() as u32)
                .filter(|demand| !assigned(demand))
                .collect(),
            total_loads: loads.as_slice().into(),
            transitions_examined: transitions,
            pruning_work: 0,
            peak_pareto_states: peak as u32,
            dominance: DominanceCounters::default(),
            dominance_layout: None,
            dominance_witnesses: Box::default(),
            dominance_layer_starts: Box::default(),
            count_bound: CountBoundCertificate::default(),
        },
        equal_loads,
        longest: count,
    }
}

#[test]
fn the_reference_gives_the_answers_worked_out_by_hand() {
    // Two jobs for one place. The first job makes one transition and a second state.
    // From both states the second job makes one more: from the empty one it meets the
    // plan of the first job, which stays, and from the other it does not fit.
    let one = reference(&[1], &[vec![vec![1]], vec![vec![1]]]);
    assert_eq!(one.answer.assignment.len(), 1);
    assert_eq!(one.answer.assignment[0].demand, 0);
    assert_eq!(*one.answer.unmatched_demands, [1]);
    assert_eq!(*one.answer.total_loads, [1]);
    assert_eq!(
        (
            one.answer.transitions_examined,
            one.answer.peak_pareto_states
        ),
        (3, 2)
    );
    assert_eq!((one.equal_loads, one.longest), (1, 1));

    // One job with an option on either resource, of which the later is chosen. The
    // option that takes both is dropped before the search, and so is the one that does
    // not fit.
    let options = vec![vec![1, 1], vec![1, 0], vec![0, 1], vec![0, 2]];
    let two = reference(&[1, 1], &[options]);
    assert_eq!(*two.answer.assignment[0].loads, [1, 0]);
    assert_eq!(
        (
            two.answer.transitions_examined,
            two.answer.peak_pareto_states
        ),
        (2, 3)
    );
    assert_eq!((two.equal_loads, two.longest), (0, 2));

    // A job without load dominates the empty plan, so one state is left.
    let free = reference(&[1], &[vec![vec![0], vec![1]]]);
    assert_eq!(*free.answer.assignment[0].loads, [0]);
    assert_eq!(
        (
            free.answer.transitions_examined,
            free.answer.peak_pareto_states
        ),
        (1, 1)
    );
}

/// Small problems with many equal loads and longest plans, for each dense search and
/// each width of its packed loads in turn: jobs come up more than once, and some
/// options have no load.
fn tied_problems() -> impl Iterator<Item = (Vec<u32>, Vec<Vec<Vec<u32>>>)> {
    (0..660_u64).map(|seed| {
        let mut state = 0x7135 + seed;
        let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
        let form = seed % 6;
        let graded = form == 2 || form == 3;
        // The shell search is for a box of capacities that is too large for a table.
        let scale = if form == 3 { 100 } else { 1 };
        let mut capacities: Vec<u32> = (0..3).map(|_| (3 + below(3)) * scale).collect();
        let mut families: Vec<Vec<Vec<u32>>> = Vec::new();
        for _ in 0..4 + below(4) {
            if let (Some(last), 0) = (families.last(), below(3)) {
                families.push(last.clone());
                continue;
            }
            let options = (0..1 + below(3)).map(|_| {
                let mut loads = vec![0; 3];
                if graded {
                    (0..4).for_each(|_| loads[below(3) as usize] += scale);
                } else {
                    loads.fill_with(|| below(4));
                }
                loads
            });
            families.push(options.collect());
        }
        // The bits that the packed loads take, one of them a guard for each resource:
        // more than one word, all of it, or more than two.
        let bits = match form {
            1 => 65 + below(64),
            4 => 64,
            5 => 129 + below(9),
            _ => return (capacities, families),
        };
        // Resources without capacity take a bit each. Those in front of the others move
        // the loads to the upper bits.
        let idle = bits - dense_packed_bits(&capacities).unwrap();
        let front = below(u64::from(idle) + 1) as usize;
        let pad = |row: &mut Vec<u32>| {
            row.splice(0..0, vec![0; front]);
            row.resize(idle as usize + 3, 0);
        };
        pad(&mut capacities);
        families.iter_mut().flatten().for_each(pad);
        (capacities, families)
    })
}

#[test]
fn every_layered_search_gives_the_answer_of_the_reference() {
    // For each dense search, and for the wide one also where the loads are too wide to
    // pack: the problems, those where plans had equal loads, those with several longest
    // plans, and those with an option without load.
    let mut seen = BTreeMap::<String, [u32; 4]>::new();
    for (seed, (capacities, families)) in tied_problems().enumerate() {
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let legacy = (problem.clone()).with_dominance_mode(DominanceMode::Legacy);
        let expected = reference(&capacities, &families);
        let optimum = brute_force_repairs(&capacities, &families);
        assert_eq!(expected.answer.repaired_count(), optimum, "seed {seed}");

        let mut answers = vec![
            ("frontier", problem.solve()),
            ("frontier without records", legacy.solve()),
            ("dense", problem.solve_dense_lattice()),
            ("mixed radix", problem.solve_mixed_radix()),
        ];
        if problem.dense_state_space().is_some() {
            answers.push(("unpacked", problem.solve_dense_lattice_unpacked()));
            answers.push(("wide", problem.solve_dense_lattice_wide()));
        }
        for (name, answer) in answers {
            assert_eq!(answer.unwrap(), expected.answer, "{name}, seed {seed}");
        }

        let mut route = format!("{:?}", problem.dense_route().unwrap());
        if dense_packed_bits(&capacities).unwrap() > 128 {
            route += " without packing";
        }
        let counts = seen.entry(route).or_default();
        let free = (families.iter().flatten()).any(|loads| loads.iter().all(|&load| load == 0));
        let found = [true, expected.equal_loads > 0, expected.longest > 1, free];
        for (count, found) in counts.iter_mut().zip(found) {
            *count += u32::from(found);
        }
    }
    let routes: Vec<_> = seen.keys().map(String::as_str).collect();
    let expected = ["General", "Narrow", "Shell", "Wide", "Wide without packing"];
    assert_eq!(routes, expected);
    for (route, [problems, equal_loads, longest, free]) in seen {
        // A graded problem has no option without load.
        let free = free > 5 || route == "Narrow" || route == "Shell";
        assert!(
            problems > 100 && equal_loads > 30 && longest > 30 && free,
            "{route}: {problems} {equal_loads} {longest} {free}"
        );
    }
}
