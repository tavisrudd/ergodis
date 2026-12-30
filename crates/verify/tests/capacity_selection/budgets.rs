//! Answers at every budget checked against the bounds of one certificate.
use super::*;
use ergodis_verify::capacity_selection::{check_bounds, Claim, RowCheck};

/// `certificate` as its bounds prove `budget`: each layer cut at the budget's
/// capacity in divisors, and the identity of that budget. Its claim is left
/// for the caller to replace.
fn cut(instance: &Instance, certificate: &Certificate, budget: u32) -> Certificate {
    let full = budget / certificate.divisor;
    let width = certificate.priority as usize + 1;
    let mut cut = Certificate {
        source_id: instance.source_identity(budget),
        budget,
        top: certificate.top.min(full),
        layers: vec![],
        times: vec![],
        values: vec![],
        ..certificate.clone()
    };
    let mut start = 0;
    for &count in &certificate.layers {
        let end = start + count as usize;
        let within = certificate.times[start..end].partition_point(|&t| t <= full);
        cut.layers.push(within as u32);
        cut.times
            .extend_from_slice(&certificate.times[start..start + within]);
        cut.values
            .extend_from_slice(&certificate.values[start * width..(start + within) * width]);
        start = end;
    }
    cut.breakpoints = cut.times.len() as u32;
    cut
}

/// One selection with its true score and load.
struct Choice {
    witness: Vec<u32>,
    score: Vec<i64>,
    load: u64,
}

/// Every selection of `case`, whatever its load, in rank order: no option,
/// then each option by index, the first family most significant.
fn selections(case: &Case) -> Vec<Choice> {
    let instance = case.instance();
    let mut all = vec![Choice {
        witness: vec![],
        score: vec![0; case.priority as usize],
        load: 0,
    }];
    for j in 0..instance.families() {
        let options = instance.options(j);
        all = all
            .iter()
            .flat_map(|head| {
                let options = options.clone();
                std::iter::once(None)
                    .chain(options.clone().map(Some))
                    .map(move |option| {
                        let mut witness = head.witness.clone();
                        witness.push(option.map_or(NONE, |o| (o - options.start) as u32));
                        let mut score = head.score.clone();
                        if let Some(o) = option {
                            let row = case.scores.chunks_exact(score.len()).nth(o).unwrap();
                            score.iter_mut().zip(row).for_each(|(s, add)| *s += add);
                        }
                        let load = head.load + option.map_or(0, |o| u64::from(case.loads[o]));
                        Choice {
                            witness,
                            score,
                            load,
                        }
                    })
            })
            .collect();
    }
    all
}

/// The first selection in rank order of greatest score, then least load,
/// among those within `budget`.
fn best(all: &[Choice], budget: u32) -> usize {
    let mut best = 0;
    for (at, choice) in all.iter().enumerate() {
        let value = (&choice.score, std::cmp::Reverse(choice.load));
        if choice.load <= budget.into()
            && value > (&all[best].score, std::cmp::Reverse(all[best].load))
        {
            best = at;
        }
    }
    best
}

/// Up to three families of up to three options, with equal scores, zero loads
/// and common divisors frequent.
fn random_case(random: &mut impl FnMut(u32) -> u32, k: u32) -> Case {
    let mut case = Case::new(k, &[]);
    let unit = 1 + random(3);
    for _ in 0..1 + random(3) {
        for _ in 0..random(4) {
            case.loads.push(random(5) * unit);
            case.scores.extend((0..k).map(|_| i64::from(random(5)) - 1));
        }
        case.offsets.push(case.loads.len() as u32);
    }
    case
}

fn generator(mut state: u32) -> impl FnMut(u32) -> u32 {
    move |n| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    }
}

#[test]
fn one_certificate_answers_every_smaller_budget_by_hand() {
    let one = example_one();
    let instance = one.instance();
    for top in TOPS {
        let certificate = exact(&one, 7, top);
        let bounds = check_bounds(&instance, &certificate).unwrap();
        for (budget, score, load, witness) in [
            (0, 0, 0, [NONE, NONE, NONE]),
            (1, 0, 0, [NONE, NONE, NONE]),
            (2, 3, 2, [NONE, NONE, 0]),
            (3, 5, 3, [0, NONE, NONE]),
            (4, 7, 4, [NONE, 0, NONE]),
            (5, 8, 5, [0, NONE, 0]),
            (6, 10, 6, [NONE, 0, 0]),
            (7, 12, 7, [0, 0, NONE]),
        ] {
            let score = [score];
            let checked = bounds.check_answer(budget, &score, load, &witness).unwrap();
            assert_eq!(
                (
                    checked.budget(),
                    checked.score(),
                    checked.load(),
                    checked.witness()
                ),
                (budget, &score[..], load, &witness[..])
            );
        }
    }
    // Loads 6, 9 and 15 have divisor 3: budgets 14 and 16 fall between two
    // multiples, and score 13 at load 15 has two selections.
    let four = Case::singles(1, &[(6, &[5]), (9, &[8]), (15, &[13])]);
    let (instance, certificate) = (four.instance(), exact(&four, 20, Top::Full));
    let bounds = check_bounds(&instance, &certificate).unwrap();
    let answer = |budget, score: i64, load, witness: [u32; 3]| {
        bounds
            .check_answer(budget, &[score], load, &witness)
            .map(|checked| checked.load())
    };
    assert_eq!(answer(5, 0, 0, [NONE; 3]), Ok(0));
    assert_eq!(answer(8, 5, 6, [0, NONE, NONE]), Ok(6));
    assert_eq!(answer(14, 8, 9, [NONE, 0, NONE]), Ok(9));
    assert_eq!(answer(16, 13, 15, [NONE, NONE, 0]), Ok(15));
    assert_eq!(answer(16, 13, 15, [0, 0, NONE]), Err(Error::Canonical));
    assert_eq!(answer(14, 13, 15, [NONE, NONE, 0]), Err(Error::Witness));
}

/// One pass over the layers of `certificate` proves the best of `all` at every
/// budget together, and refuses them all when one claim is another selection.
fn assert_rows_prove(instance: &Instance, certificate: &Certificate, all: &[Choice]) {
    let c = certificate;
    let claim = |budget, at: usize| Claim {
        budget,
        score: &all[at].score,
        load: all[at].load,
        witness: &all[at].witness,
    };
    let right: Vec<_> = (0..=c.budget).map(|b| claim(b, best(all, b))).collect();
    let verdict = |claims: &[Claim]| {
        let mut rows = RowCheck::new(instance, c.budget, c.divisor, c.top, claims).unwrap();
        let (width, mut end) = (c.priority as usize + 1, c.times.len());
        for &count in c.layers.iter().rev() {
            let start = end - count as usize;
            let values = &c.values[start * width..end * width];
            rows.layer(&c.times[start..end], values, |_| true).unwrap();
            end = start;
        }
        rows.finish().map(|checked| checked.len())
    };
    assert_eq!(verdict(&right), Ok(right.len()));
    for (at, choice) in all.iter().enumerate() {
        let budget = c.budget;
        if choice.load <= budget.into() && at != best(all, budget) {
            let mut wrong = right.clone();
            wrong[budget as usize] = claim(budget, at);
            assert!(verdict(&wrong).is_err());
        }
    }
}

/// Every selection offered as the answer at every budget: one is accepted, the
/// one enumeration finds, and the refusals are those of the certificate cut to
/// that budget.
#[test]
fn every_budget_accepts_only_the_enumerated_answer() {
    let mut random = generator(0x3c6e_f372);
    let (mut ties, mut between) = (0, 0);
    for trial in 0..24 {
        let case = random_case(&mut random, 1 + trial % 4);
        let (instance, all) = (case.instance(), selections(&case));
        let maximum = random(14);
        for top in TOPS {
            let certificate = exact(&case, maximum, top);
            let bounds = check_bounds(&instance, &certificate).unwrap();
            assert_rows_prove(&instance, &certificate, &all);
            for budget in 0..=maximum {
                let answer = best(&all, budget);
                between += usize::from(!budget.is_multiple_of(certificate.divisor));
                let mut cut = cut(&instance, &certificate, budget);
                for (at, choice) in all.iter().enumerate() {
                    let expected = if at == answer {
                        None
                    } else if choice.load <= budget.into()
                        && (&choice.score, choice.load) == (&all[answer].score, all[answer].load)
                    {
                        ties += 1;
                        Some(Error::Canonical)
                    } else {
                        Some(Error::Witness)
                    };
                    let found =
                        bounds.check_answer(budget, &choice.score, choice.load, &choice.witness);
                    assert_eq!(
                        found.err(),
                        expected,
                        "trial {trial}, budget {budget} of {maximum}, {:?}",
                        choice.witness
                    );
                    (cut.score, cut.load) = (choice.score.clone(), choice.load);
                    cut.witness.clone_from(&choice.witness);
                    assert_eq!(check(&instance, &cut).err(), expected);
                }
            }
        }
    }
    assert!(ties > 0 && between > 0);
}

/// Bounds raised at random and still valid: every selection gets the verdict
/// of the certificate cut to its budget, and only the enumerated answer passes.
#[test]
fn loosened_bounds_accept_no_more_at_any_budget() {
    let mut random = generator(0xa54f_f53a);
    let (mut accepted, mut refused) = (0, 0);
    for trial in 0..200 {
        let case = random_case(&mut random, 1 + trial % 2);
        let (instance, all) = (case.instance(), selections(&case));
        let maximum = 4 + random(8);
        let mut certificate = exact(&case, maximum, TOPS[trial as usize % 3]);
        for _ in 0..1 + random(2) {
            let word = random(certificate.values.len() as u32) as usize;
            certificate.values[word] += 1;
        }
        let Ok(bounds) = check_bounds(&instance, &certificate) else {
            continue;
        };
        for budget in 0..=maximum {
            let answer = best(&all, budget);
            let mut cut = cut(&instance, &certificate, budget);
            for (at, choice) in all.iter().enumerate() {
                let found =
                    bounds.check_answer(budget, &choice.score, choice.load, &choice.witness);
                (cut.score, cut.load) = (choice.score.clone(), choice.load);
                cut.witness.clone_from(&choice.witness);
                assert_eq!(found.as_ref().err(), check(&instance, &cut).as_ref().err());
                assert!(found.is_err() || at == answer);
                if at == answer {
                    accepted += usize::from(found.is_ok());
                    refused += usize::from(found.is_err());
                }
            }
        }
    }
    assert!(accepted > 0 && refused > 0);
}

#[test]
fn a_loose_bound_does_not_admit_a_selection_over_the_budget() {
    // One option of load 2 and score 5. Layer 0 claims that value from
    // capacity 0, which is loose and valid, so below budget 2 only the budget
    // itself refuses the option, and the true answer misses the bound.
    let case = Case::singles(1, &[(2, &[5])]);
    let instance = case.instance();
    let certificate = Certificate {
        layers: vec![1, 1],
        times: vec![0, 0],
        values: vec![5, -2, 0, 0],
        breakpoints: 2,
        ..exact(&case, 2, Top::Full)
    };
    let bounds = check_bounds(&instance, &certificate).unwrap();
    assert!(bounds.check_answer(2, &[5], 2, &[0]).is_ok());
    for budget in [0, 1] {
        for (score, load, witness) in [(5, 2, 0), (0, 0, NONE)] {
            assert_eq!(
                bounds
                    .check_answer(budget, &[score], load, &[witness])
                    .err(),
                Some(Error::Witness)
            );
        }
    }
}

#[test]
fn a_lower_ranked_choice_over_the_budget_does_not_refuse_the_answer() {
    // Only the second option fits budget 4, so the divisor is 4. The first
    // has load 5, which is no multiple of it and would round down to fit.
    let case = Case::new(1, &[&[(5, &[9]), (4, &[1])]]);
    let instance = case.instance();
    let certificate = exact(&case, 4, Top::Full);
    assert_eq!(certificate.divisor, 4);
    let bounds = check_bounds(&instance, &certificate).unwrap();
    let checked = bounds.check_answer(4, &[1], 4, &[1]).unwrap();
    assert_eq!((checked.load(), checked.witness()), (4, &[1][..]));
}

#[test]
fn a_changed_answer_is_refused_at_every_budget() {
    let six = Case::new(2, &[&[(2, &[3, -4]), (2, &[3, 1])], &[(0, &[0, 2])]]);
    for (case, maximum) in [(example_one(), 9), (six, 4)] {
        let (instance, all) = (case.instance(), selections(&case));
        let certificate = exact(&case, maximum, Top::Full);
        let bounds = check_bounds(&instance, &certificate).unwrap();
        for budget in 0..=maximum {
            let Choice {
                witness,
                score,
                load,
            } = &all[best(&all, budget)];
            let refusal = |budget, score: &[i64], load, witness: &[u32]| {
                bounds.check_answer(budget, score, load, witness).err()
            };
            assert_eq!(refusal(budget, score, *load, witness), None);
            for delta in [1, u64::MAX, 1 << 32] {
                let load = load.wrapping_add(delta);
                assert_eq!(
                    refusal(budget, score, load, witness),
                    Some(Error::Witness),
                    "load {load}"
                );
            }
            for i in 0..score.len() {
                for delta in [-1, 1] {
                    let mut score = score.clone();
                    score[i] += delta;
                    assert_eq!(
                        refusal(budget, &score, *load, witness),
                        Some(Error::Witness)
                    );
                }
            }
            for j in 0..witness.len() {
                for entry in [0, 1, 2, u32::MAX - 1, NONE] {
                    let mut changed = witness.clone();
                    changed[j] = entry;
                    assert_eq!(
                        refusal(budget, score, *load, &changed).is_some(),
                        changed != *witness
                    );
                }
            }
            let long: Vec<u32> = witness.iter().copied().chain([NONE]).collect();
            for witness in [&long[..], &witness[1..], &[]] {
                assert_eq!(
                    refusal(budget, score, *load, witness),
                    Some(Error::Structure)
                );
            }
            let long: Vec<i64> = score.iter().copied().chain([0]).collect();
            for score in [&long[..], &score[1..]] {
                assert_eq!(
                    refusal(budget, score, *load, witness),
                    Some(Error::Structure)
                );
            }
            // Above the certificate's budget the bounds prove nothing, even
            // where the table no longer changes.
            for above in [maximum + 1, u32::MAX] {
                assert_eq!(
                    refusal(above, score, *load, witness),
                    Some(Error::Binding),
                    "budget {above}"
                );
            }
            // The answer at another budget passes only where it is the answer.
            for other in 0..=maximum {
                assert_eq!(
                    refusal(other, score, *load, witness).is_none(),
                    all[best(&all, other)].witness == *witness
                );
            }
        }
    }
}

#[test]
fn tampered_bounds_give_no_checked_bounds() {
    let one = example_one();
    let instance = one.instance();
    let certificate = exact(&one, 7, Top::UnitDivisor);
    for (changed, reason) in changed_fields(&one, &certificate) {
        // A changed answer leaves the bounds proved, and only the bounds.
        let bounds = match reason {
            Error::Witness | Error::Canonical => None,
            _ => Some(reason),
        };
        assert_eq!(check_bounds(&instance, &changed).err(), bounds);
    }
    for word in 0..certificate.values.len() {
        let mut lowered = certificate.clone();
        lowered.values[word] -= 1;
        assert_eq!(
            check_bounds(&instance, &lowered).err(),
            Some(lowered_reason(&certificate, word)),
            "word {word}"
        );
    }
    // One score, one load or the family split changed names another problem.
    let another = [
        Case::new(1, &[&[(3, &[5]), (4, &[6])], &[(4, &[7])], &[(2, &[4])]]),
        Case::new(1, &[&[(3, &[5]), (4, &[6])], &[(4, &[7])], &[(1, &[3])]]),
        Case::new(1, &[&[(3, &[5])], &[(4, &[6]), (4, &[7])], &[(2, &[3])]]),
    ];
    for case in &another {
        assert_eq!(
            check_bounds(&case.instance(), &certificate).err(),
            Some(Error::Binding)
        );
    }
}

#[test]
fn answering_many_budgets_allocates_nothing() {
    let one = example_one();
    let instance = one.instance();
    // The table is constant past capacity 10, so its breakpoints prove the
    // answer at every budget up to the largest.
    let mut certificate = exact(&one, u32::MAX, Top::Saturated);
    certificate.top = u32::MAX;
    let (_, events) = test_alloc::measure_current_thread_allocations(|| {
        let guard = test_alloc::HotLoopAllocationGuard::enter();
        let bounds = check_bounds(&instance, &certificate).unwrap();
        for budget in (10..200).chain([1 << 31, u32::MAX - 1, u32::MAX]) {
            assert!(bounds.check_answer(budget, &[16], 10, &[1, 0, 0]).is_ok());
            let late = bounds.check_answer(budget, &[12], 7, &[0, 0, NONE]);
            assert_eq!(late.err(), Some(Error::Witness));
        }
        drop(guard);
    });
    assert_eq!(events, test_alloc::AllocationEvents::default());
}
