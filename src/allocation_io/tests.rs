use super::*;
use ergodis_test_alloc::stop_after;
use serde_json::json;
use std::cell::Cell;
use std::time::Duration;

/// A fault put into the plan that a search returns.
#[derive(Clone, Copy, Debug)]
enum Damage {
    None,
    /// The first job at its other option.
    Moved,
    /// The first job left out.
    Dropped,
    /// The first job again in place of the last.
    Repeated,
    /// A load that no option has.
    Foreign,
    /// The plan as it was, with wrong total loads and unmatched jobs beside it.
    Summary,
}

thread_local! {
    static DAMAGE: Cell<Damage> = const { Cell::new(Damage::None) };
    static AVAILABLE: Cell<Option<u64>> = const { Cell::new(None) };
}

/// The memory that the running test makes the system report.
pub(super) fn available_bytes() -> Option<u64> {
    AVAILABLE.get()
}

/// `assignment` with the damage of the running test. Every job of the tests that
/// ask for one has two options, with the loads of the other in reverse.
pub(super) fn damaged(assignment: &[WeightedRepairChoice]) -> Vec<WeightedRepairChoice> {
    let mut plan = assignment.to_vec();
    match DAMAGE.get() {
        Damage::None | Damage::Summary => {}
        Damage::Moved => plan[0].loads.reverse(),
        Damage::Dropped => drop(plan.remove(0)),
        Damage::Repeated => *plan.last_mut().unwrap() = plan[0].clone(),
        Damage::Foreign => plan[0].loads[0] += 1,
    }
    plan
}

pub(super) fn damaged_answer(
    mut answer: WeightedParallelRepairResult,
) -> WeightedParallelRepairResult {
    answer.assignment = damaged(&answer.assignment).into();
    if let Damage::Summary = DAMAGE.get() {
        answer.total_loads[0] += 1;
        answer.unmatched_demands = Box::default();
    }
    answer
}

#[test]
fn a_compiled_problem_gets_the_same_check() {
    let input = searched_schedule();
    let problem = WeightedRepairProblem::from_families(&input.capacities, &input.families);
    let problem = problem.unwrap();
    let answer = solve_checked(&problem).unwrap();
    assert_eq!(answer.repaired_count(), 2);
    assert_eq!(*answer.total_loads, [2, 2]);
    // The two jobs of the plan take one resource each, so either of them moved
    // to its other option loads that one with 4 of 3 units.
    for (damage, reason) in [
        (Damage::Moved, "a plan with a load of 4 where capacity"),
        (
            Damage::Dropped,
            "a plan with 1 assigned where the search counted 2",
        ),
        (Damage::Repeated, "twice"),
        (Damage::Foreign, "a plan with loads that no option of job"),
    ] {
        DAMAGE.set(damage);
        let answer = solve_checked(&problem);
        DAMAGE.set(Damage::None);
        let report = answer.unwrap_err().downcast::<Report>().unwrap();
        assert_eq!(report.diagnostics[0].code, "internal", "{damage:?}");
        assert!(report.to_string().contains(reason), "{damage:?}: {report}");
    }
}

#[test]
fn a_search_stops_before_it_takes_most_of_the_available_memory() {
    // More resources than the count bound takes, so that the frontier search runs alone.
    let option = |job: usize, option: usize| -> Vec<u32> {
        let load = |k: usize| 1 + ((job * 7 + option * 13 + k * (option + 3)) % 11) as u32;
        (0..70).map(load).collect()
    };
    let families: Vec<Vec<_>> = (0..12)
        .map(|job| (0..6).map(|k| option(job, k)).collect())
        .collect();
    let input = ScheduleInput {
        capacities: vec![24; 70],
        families,
        positive_grading: None,
    };
    let document = json!({"capacities": input.capacities, "jobs": input.families}).to_string();
    let solve = || assign_or_best(document.as_bytes(), false, ScheduleLimits::UNLIMITED);
    let whole = solve().unwrap();
    AVAILABLE.set(Some(100_000));
    let stop = solve().unwrap_err();
    let refusal = schedule(&input, false, ScheduleLimits::UNLIMITED);
    AVAILABLE.set(None);
    let best = stop.best.unwrap();
    let (assigned, most) = (best.assigned, best.at_most.unwrap());
    assert!(assigned > 0 && assigned <= whole.assigned && whole.assigned <= most);
    // Three quarters of 100,000 bytes.
    assert_eq!(stop.report.value, Some(LimitValue::Count(75_000)));
    let [diagnostic] = &stop.report.diagnostics[..] else {
        panic!("a limit is reported alone: {}", stop.report);
    };
    assert_eq!(diagnostic.code, "memory");
    let most = match most < 12 {
        true => format!(", and no plan assigns more than {most}"),
        false => String::new(),
    };
    assert_eq!(
        diagnostic.headline(),
        format!(
            "stopped before the search would use more than 75000 bytes of memory, three \
             quarters of what was available; the best plan found assigns {assigned} of 12 \
             jobs{most}"
        )
    );
    assert_eq!(
        serde_json::to_value(refusal.unwrap().unwrap_err()).unwrap(),
        json!({"refused": "memory", "limit": 75_000})
    );
}

#[test]
fn schedule_prints_the_loads_and_jobs_that_the_check_adds_up() {
    DAMAGE.set(Damage::Summary);
    let output = schedule(&searched_schedule(), false, ScheduleLimits::UNLIMITED);
    DAMAGE.set(Damage::None);
    let output = output.unwrap().unwrap();
    // Two of three jobs, each with two units on one resource of its own.
    assert_eq!(output.total_loads, [2, 2]);
    let mut jobs: Vec<u32> = output.assignment.iter().map(|job| job.demand).collect();
    jobs.extend(&output.unmatched_demands);
    jobs.sort_unstable();
    assert_eq!(jobs, [0, 1, 2]);
    assert!(!output.complete);
}

#[test]
fn scheduler_returns_complete_assignment_and_loads() {
    let output = schedule(
        &ScheduleInput {
            capacities: vec![1, 1],
            families: vec![vec![vec![1, 0], vec![0, 1]], vec![vec![1, 0], vec![0, 1]]],
            positive_grading: Some(vec![1, 1]),
        },
        false,
        ScheduleLimits::UNLIMITED,
    )
    .unwrap()
    .unwrap();
    assert!(output.complete);
    assert_eq!(output.repaired_count, 2);
    assert_eq!(output.total_loads, [1, 1]);
}

/// Three demands of two units on either of two resources that hold three
/// each. Two fit, but the six units have room for three, so the problem is
/// searched.
fn searched_schedule() -> ScheduleInput {
    ScheduleInput {
        capacities: vec![3, 3],
        families: vec![vec![vec![2, 0], vec![0, 2]]; 3],
        positive_grading: None,
    }
}

#[test]
fn schedule_names_what_answered_and_answers_a_first_fit_under_any_limit() {
    let none = ScheduleLimits {
        max_work: 0,
        timeout: None,
    };
    let empty = ScheduleInput {
        capacities: vec![],
        families: vec![],
        positive_grading: None,
    };
    let output = schedule(&empty, false, none).unwrap().unwrap();
    assert_eq!((output.repaired_count, output.backend), (0, "first-fit"));
    let output = schedule(&searched_schedule(), false, ScheduleLimits::UNLIMITED);
    let output = output.unwrap().unwrap();
    assert_eq!(
        (output.repaired_count, output.backend),
        (2, "dense-lattice")
    );
}

#[test]
fn scheduler_work_limit_reports_a_typed_refusal() {
    let limits = ScheduleLimits {
        max_work: 1,
        timeout: None,
    };
    let refusal = schedule(&searched_schedule(), false, limits)
        .unwrap()
        .unwrap_err();
    assert_eq!(
        serde_json::to_value(refusal).unwrap(),
        json!({"refused": "max-work", "limit": 1})
    );
}

#[test]
fn scheduler_timeout_beyond_the_clock_range_sets_no_deadline() {
    let limits = ScheduleLimits {
        max_work: u64::MAX,
        timeout: Some(Duration::from_secs_f64(1e19)),
    };
    assert!(schedule(&searched_schedule(), false, limits)
        .unwrap()
        .is_ok());
}

#[test]
fn scheduler_generous_limits_print_the_unlimited_answer() {
    let unlimited = schedule(&searched_schedule(), false, ScheduleLimits::UNLIMITED)
        .unwrap()
        .unwrap();
    let limits = ScheduleLimits {
        max_work: unlimited.work,
        timeout: Some(Duration::from_secs(3600)),
    };
    let limited = schedule(&searched_schedule(), false, limits)
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(limited).unwrap(),
        serde_json::to_value(unlimited).unwrap()
    );
}

/// What `select` returns for `input`: the answer, or the limit's code, its
/// value and its message.
fn selected(input: serde_json::Value, check: bool) -> serde_json::Value {
    match select(input.to_string().as_bytes(), check) {
        Ok(output) => serde_json::to_value(output).unwrap(),
        Err(report) => {
            let [diagnostic] = &report.diagnostics[..] else {
                panic!("a limit is reported alone: {report}");
            };
            assert_eq!(report.kind(), Kind::Limit, "{report}");
            json!([diagnostic.code, report.value, diagnostic.headline()])
        }
    }
}

fn answer(
    budget: u32,
    values: &[i64],
    cost: u32,
    choices: &[Option<u32>],
    certificate_checked: bool,
) -> serde_json::Value {
    json!({
        "budget": budget, "values": values, "cost": cost, "choices": choices,
        "certificate_checked": certificate_checked,
    })
}

#[test]
fn an_assignment_names_options_by_position() {
    let assigned = |document: serde_json::Value| {
        let output = assign(
            document.to_string().as_bytes(),
            false,
            ScheduleLimits::UNLIMITED,
        );
        let mut output = serde_json::to_value(output.unwrap()).unwrap();
        output["work"].take();
        output
    };
    // The second option of the first job equals the third; the lower is named.
    let jobs = json!([[[9, 9], [2, 0], [2, 0]], [[0, 1]], [], [[3, 3]]]);
    let expected = json!({
        "assigned": 2, "all_assigned": false, "choices": [1, 0, null, null],
        "total_loads": [2, 1], "work": null,
    });
    assert_eq!(
        assigned(json!({"capacities": [2, 1], "jobs": jobs})),
        expected
    );
    assert_eq!(
        assigned(json!({"capacities": [2, 1], "families": jobs})),
        expected
    );
    let empty = json!({"capacities": [], "jobs": [], "positive_grading": null});
    assert_eq!(assigned(empty)["all_assigned"], true);
}

#[test]
fn selection_answers_budgets_in_request_order() {
    let families = json!([
        [{"load": 3, "score": 5}, {"load": 4, "score": [6]}],
        [{"load": 4, "score": 7}],
        [{"load": 2, "score": 3}]
    ]);
    for check in [true, false] {
        let many = selected(json!({"budget": [7, 0, 5, 7], "families": families}), check);
        let seven = answer(7, &[12], 7, &[Some(0), Some(0), None], check);
        assert_eq!(
            many["answers"],
            json!([
                seven,
                answer(0, &[0], 0, &[None; 3], check),
                answer(5, &[8], 5, &[Some(0), None, Some(0)], check),
                seven
            ])
        );
        let one = selected(json!({"budget": 7, "families": families}), check);
        assert_eq!(one["answers"], json!([seven]));
    }
}

#[test]
fn selection_handles_empty_families_negative_scores_and_zero_capacity() {
    for (input, expected) in [
        (
            json!({"budget": 3, "families": []}),
            answer(3, &[0], 0, &[], true),
        ),
        (
            json!({"budget": 3, "families": [[], []]}),
            answer(3, &[0], 0, &[None, None], true),
        ),
        (
            json!({"budget": 4, "families": [
                [{"load": 0, "score": -1}, {"load": 0, "score": 0}],
                [],
                [{"load": 5, "score": 2}]
            ]}),
            answer(4, &[0], 0, &[None; 3], true),
        ),
        (
            json!({"budget": 0, "families": [
                [{"load": 1, "score": [9, 0]}, {"load": 0, "score": [2, -1]}]
            ]}),
            answer(0, &[2, -1], 0, &[Some(1)], true),
        ),
    ] {
        assert_eq!(selected(input, true)["answers"], json!([expected]));
    }
}

#[test]
fn selection_refuses_each_limit_just_past_its_boundary() {
    let option = json!({"cost": 1, "value": 1});
    let wide = |values: usize| json!([[], [{"cost": 1, "value": vec![1; values]}]]);
    let signed = |first: i64, second: i64| json!([[{"cost": 1, "value": first}], [{"cost": 1, "value": second}]]);
    for (inside, outside, limit) in [
        (
            json!(vec![json!([]); MAX_FAMILIES]),
            json!(vec![json!([]); MAX_FAMILIES + 1]),
            json!([
                "groups",
                65535,
                "there are 65536 groups, but select takes at most 65535"
            ]),
        ),
        (
            json!([vec![option.clone(); MAX_OPTIONS as usize]]),
            json!([vec![option; MAX_OPTIONS as usize + 1]]),
            json!([
                "options-per-group",
                255,
                "groups[0] has 256 options, but a group can have at most 255"
            ]),
        ),
        (
            wide(MAX_PRIORITY as usize),
            wide(MAX_PRIORITY as usize + 1),
            json!([
                "values-per-option",
                4,
                "groups[1][0] has 5 values, but an option can have at most 4"
            ]),
        ),
        (
            signed(i64::MAX, 0),
            signed(i64::MAX, 1),
            json!([
                "value-total",
                null,
                "the values of the groups are too large to add up in 64 bits"
            ]),
        ),
        (
            signed(i64::MIN, 0),
            signed(i64::MIN, -1),
            json!([
                "value-total",
                null,
                "the values of the groups are too large to add up in 64 bits"
            ]),
        ),
    ] {
        let answered = selected(json!({"budget": 1, "groups": inside}), true);
        assert_eq!(answered["answers"][0]["certificate_checked"], true);
        assert_eq!(
            selected(json!({"budget": 1, "groups": outside}), true),
            limit
        );
    }
    let low = json!({"budget": 1, "groups": signed(i64::MIN, -1)}).to_string();
    let report = select(low.as_bytes(), true).unwrap_err();
    assert!(report.to_string().ends_with(
        "\n  = found: the groups' smallest values below 0 add up to -9223372036854775809\
         \n  = expected: at least -9223372036854775808"
    ));
}

#[test]
fn selection_limits_state_what_the_table_needs() {
    // Two coprime costs make the table as wide as the larger one.
    let groups = |cost: u32, empty: usize| {
        let mut groups = vec![
            json!([{"cost": 1, "value": 1}]),
            json!([{"cost": cost, "value": 1}]),
        ];
        groups.resize(2 + empty, json!([]));
        groups
    };
    let code = |found: &serde_json::Value| found[0].as_str().unwrap().to_owned();
    for check in [true, false] {
        // 20 groups keep every choice: a byte of each group and two layers of
        // two words, 52 bytes, at 6000001 capacities, with two options of 24
        // bytes and 20 groups of 8.
        let request = json!({"budget": 6_000_000, "groups": groups(6_000_000, 18)});
        let message = "the table needs 312000260 bytes, but select uses at most 268435456";
        let found = selected(request, check);
        assert_eq!(found, json!(["memory", 1 << 28, message]));
        let mut busy = groups(1_999_999, 0);
        let options: Vec<_> = (1..=MAX_OPTIONS)
            .map(|cost| json!({"cost": cost, "value": cost}))
            .collect();
        busy.resize(19, json!(options));
        let found = selected(json!({"budget": 1_999_999, "groups": busy}), check);
        assert_eq!(
            (code(&found), &found[1]),
            ("work".into(), &json!(1u64 << 33))
        );
    }
}

#[test]
fn selection_answers_tables_past_the_entry_limits() {
    let groups = |cost: u32, empty: usize| {
        let mut groups = vec![
            json!([{"cost": 1, "value": 1}]),
            json!([{"cost": cost, "value": 3}]),
        ];
        groups.resize(2 + empty, json!([]));
        groups
    };
    // More than 2,000,000 entries for one group, and more than 32,000,000 in
    // all, where 120 groups are kept only at checkpoints.
    for (cost, empty) in [(2_000_000, 0), (270_000, 118)] {
        let budgets = [cost, cost + 1, cost - 1];
        let found = selected(
            json!({"budget": budgets, "groups": groups(cost, empty)}),
            false,
        );
        let choices = |first, second| {
            let mut choices = vec![first, second];
            choices.resize(2 + empty, None);
            choices
        };
        assert_eq!(
            found["answers"],
            json!([
                answer(cost, &[3], cost, &choices(None, Some(0)), false),
                answer(cost + 1, &[4], cost + 1, &choices(Some(0), Some(0)), false),
                answer(cost - 1, &[1], 1, &choices(Some(0), None), false),
            ])
        );
    }
}

#[test]
fn an_answer_is_marked_checked_only_when_the_checker_accepts_it() {
    // Costs 3 and 2 with values 5 and 3: at budget 4 the first alone is best,
    // and at budget 5 both fit.
    let (offsets, loads, scores) = ([0, 1, 2], [3, 2], [5, 3]);
    let instance = Instance::new(1, &offsets, &loads, &scores).unwrap();
    let mut surface = ScoreSurface::new(&instance, 7, ScoreRetention::Witness).unwrap();
    let claim = |budget, score, load, witness| Claim {
        budget,
        score,
        load,
        witness,
    };
    let claims = [
        claim(7, &[8], 5, &[0, 0]),
        claim(4, &[5], 3, &[0, NO_OPTION]),
    ];
    let checked = surface.prove(&instance, &claims, |_| true).unwrap();
    for (budget, place, value, cost, second) in [
        (7, 0, 8, 5, Some(0)),
        (5, 0, 8, 5, Some(0)),
        (4, 1, 5, 3, None),
        (3, 1, 5, 3, None),
    ] {
        let found = SelectAnswer::proved(budget, checked.get(place)).unwrap();
        assert_eq!((found.budget, found.cost), (budget, cost));
        assert_eq!(found.values, [value]);
        assert_eq!(found.choices, [Some(0), second]);
        assert!(found.certificate_checked);
    }
    // Above the budget of its proof, below its cost, and without a proof.
    for (budget, place) in [(8, 0), (4, 0), (5, 1), (2, 1), (4, 2)] {
        let found = SelectAnswer::proved(budget, checked.get(place)).err();
        assert_eq!(found, Some(Unanswered::Proof(SelectionError::Binding)));
    }
    let unproved = SelectAnswer::unproved(4, &[5], 3, &[0, NO_OPTION]).unwrap();
    assert!(!unproved.certificate_checked);
}

#[test]
fn an_answer_that_the_checker_rejects_is_a_fault() {
    let report = unproved(SelectionError::Canonical);
    assert_eq!(report.kind(), Kind::Fault);
    assert_eq!(report.diagnostics[0].code, "answer-rejected");
}

#[test]
fn a_table_past_its_limits_is_refused_before_its_proof() {
    // The same 4098 choices as in the test below, at more capacities, or with
    // options that all have to be built. Without the check the request is
    // refused too, so advice to leave the check out would be wrong.
    let groups = |step: i64| {
        let wide: Vec<_> = (0..255)
            .map(|i| json!({"cost": 500_000 + step * i, "value": 1 + step * i}))
            .collect();
        let mut groups = vec![json!(wide); 16];
        groups.push(json!([{"cost": 1, "value": 1}]));
        groups
    };
    for (budget, step, code) in [(8_000_000u32, 0, "memory"), (3_000_000, 1, "work")] {
        let request = json!({"budget": budget, "groups": groups(step)});
        assert!(4098 * u64::from(budget) > MAX_COMPARISONS);
        for check in [true, false] {
            assert_eq!(selected(request.clone(), check)[0], code);
        }
    }
}

#[test]
fn a_proof_with_too_many_comparisons_is_refused_before_the_build() {
    // Sixteen groups of 255 equal options and one of a single option: 17 + 16
    // * 255 + 1 choices at 2097152 capacities and for one budget.
    let mut groups = vec![json!(vec![json!({"cost": 500_000, "value": 1}); 255]); 16];
    groups.push(json!([{"cost": 1, "value": 1}]));
    let request = json!({"budget": 2_097_151, "groups": groups});
    let needed = 4098 * 2_097_153u64;
    assert!(needed > 1 << 33);
    let message = format!(
        "the proof of this answer needs up to {needed} comparisons, but select makes at most 8589934592"
    );
    let expected = json!(["certificate-work", 1u64 << 33, message]);
    assert_eq!(selected(request, true), expected);
    assert!(within_comparisons(1 << 33).is_ok());
    let report = within_comparisons((1 << 33) + 1).unwrap_err();
    assert_eq!(report.kind(), Kind::Limit);
    let help = report.diagnostics[0].help.as_ref().unwrap();
    assert_eq!(
        help.text,
        "pass {option} for the same answer without a checked proof"
    );
}

#[test]
fn a_proved_answer_covers_budgets_down_to_its_load() {
    let budgets = [3, 9, 6, 9, 5, 0];
    let (solved, places) = budgets_to_solve(&budgets, |budget| Ok(budget - budget % 6)).unwrap();
    // Cost 6 at budget 9 covers 9 and 6; cost 0 at budget 5 covers the rest.
    assert_eq!(solved, [9, 5]);
    assert_eq!(places, [1, 0, 0, 0, 1, 1]);
    // An optimum that costs all of its budget covers no smaller one.
    let (solved, places) = budgets_to_solve(&[1, 2], Ok).unwrap();
    assert_eq!((solved, places), (vec![2, 1], vec![1, 0]));
}

#[test]
fn selection_bounds_the_choices_it_prints() {
    let request = |budgets: usize, groups: usize| json!({"budget": vec![0; budgets], "groups": vec![json!([]); groups]});
    let budgets = MAX_OUTPUT_CHOICES as usize / MAX_FAMILIES;
    let inside = selected(request(budgets, MAX_FAMILIES), true);
    assert_eq!(inside["answers"].as_array().unwrap().len(), budgets);
    assert_eq!(
        selected(request(budgets + 1, MAX_FAMILIES), true)[2],
        "17 budgets times 65535 groups make 1114095 choices, but one call returns at most 1048576"
    );
    let many = MAX_OUTPUT_CHOICES as usize + 1;
    assert_eq!(
        selected(request(many, 0), false)[2],
        "there are 1048577 budgets, but one call answers at most 1048576"
    );
}

#[test]
fn an_assignment_stopped_by_a_limit_gives_its_best_plan() {
    // Six units of capacity have room for three jobs of two, so counting
    // units does not show that two jobs are the most. A limit of zero stops
    // at the first layer, whose two transitions are counted. The options of a
    // job are tried in ascending order of their loads, so the first job takes
    // the second capacity and the second the first.
    let job = json!([[2, 0], [0, 2]]);
    let document = json!({"capacities": [3, 3], "jobs": [job, job, job]});
    let limits = ScheduleLimits {
        max_work: 0,
        timeout: None,
    };
    let stop = assign_or_best(document.to_string().as_bytes(), false, limits).unwrap_err();
    assert_eq!(stop.report.diagnostics[0].code, "max-work");
    assert_eq!(
        stop.report.diagnostics[0].message,
        "stopped at {option}, 0; the best plan found assigns 2 of 3 jobs"
    );
    assert_eq!(
        serde_json::to_value(stop.best.unwrap()).unwrap(),
        json!({
            "assigned": 2, "all_assigned": false, "choices": [1, 0, null],
            "total_loads": [2, 2], "work": 2, "at_most": 3,
        })
    );
}

#[test]
fn a_stopped_assignment_says_how_many_jobs_are_possible_at_most() {
    // Six units of capacity pay for three jobs of two units, whatever the
    // plan, although each capacity has room for only one.
    let job = json!([[2, 0], [0, 2]]);
    let document = json!({"capacities": [3, 3], "jobs": vec![job; 5]});
    let limits = |max_work| ScheduleLimits {
        max_work,
        timeout: None,
    };
    let text = document.to_string();
    let stop = assign_or_best(text.as_bytes(), false, limits(0)).unwrap_err();
    assert_eq!(
        stop.report.diagnostics[0].message,
        "stopped at {option}, 0; the best plan found assigns 2 of 5 jobs, \
         and no plan assigns more than 3"
    );
    assert_eq!(stop.best.unwrap().at_most, Some(3));
    // An answer has no such number, because no plan has more jobs.
    let answer = assign_or_best(text.as_bytes(), false, limits(u64::MAX)).unwrap();
    assert_eq!((answer.assigned, answer.at_most), (2, None));
    let answer = serde_json::to_value(answer).unwrap();
    assert_eq!(answer.get("at_most"), None);
}

#[test]
fn a_stopped_plan_that_meets_the_bound_is_the_answer() {
    // Two slots for three jobs, of which only the first can take the first
    // slot. Options are tried in ascending order of their loads, so the plans
    // made before the search give it the second slot, and leave both others
    // out; the search finds the plan of two jobs, the most that
    // two slots allow. With 65 capacities no prices are fitted, which would
    // answer without a search.
    let mut capacities = vec![0; 65];
    capacities[..2].fill(1);
    let slot = |slot: usize| {
        let mut loads = vec![0; 65];
        loads[slot] = 1;
        loads
    };
    let jobs = vec![vec![slot(0), slot(1)], vec![slot(1)], vec![slot(1)]];
    let document = json!({"capacities": capacities, "jobs": jobs}).to_string();
    let input = ScheduleInput {
        capacities,
        families: jobs,
        positive_grading: None,
    };
    let problem = compile(&input).unwrap();
    let (mut answered, mut refused) = (0, 0);
    for max_work in 0..100 {
        let limits = ScheduleLimits {
            max_work,
            timeout: None,
        };
        let mut workspace = WeightedRepairWorkspace::new();
        if search(&problem, false, limits, &mut workspace).is_ok() {
            break;
        }
        let stopped = workspace.plan_before_stop().unwrap();
        assert_eq!(stopped.at_most, 2);
        match assign_or_best(document.as_bytes(), false, limits) {
            Ok(answer) => {
                assert_eq!(stopped.assignment.len(), 2);
                assert_eq!((answer.assigned, answer.at_most), (2, None));
                assert!(!answer.all_assigned);
                assert_eq!(answer.choices[0], Some(0));
                assert_eq!(answer.total_loads[..2], [1, 1]);
                answered += 1;
            }
            Err(stop) => {
                let best = stop.best.unwrap();
                assert_eq!((best.assigned, best.at_most), (1, Some(2)));
                refused += 1;
            }
        }
    }
    assert!(answered > 0 && refused > 0, "{answered} {refused}");
}

#[test]
fn a_stopped_plan_that_assigns_every_job_is_the_answer() {
    // Each job's one option fits beside the other's, so first fit places
    // both, which no plan passes. It compares two options and checks the
    // bound once.
    let document = json!({"capacities": [1, 1], "jobs": [[[1, 0]], [[0, 1]]]});
    let limits = ScheduleLimits {
        max_work: 0,
        timeout: None,
    };
    let answer = assign_or_best(document.to_string().as_bytes(), false, limits).unwrap();
    assert_eq!(
        serde_json::to_value(answer).unwrap(),
        json!({
            "assigned": 2, "all_assigned": true, "choices": [0, 0],
            "total_loads": [1, 1], "work": 3,
        })
    );
}

/// Thirty jobs with two options on four capacities of 100, where only
/// fourteen fit. OR-Tools CP-SAT proves 14 optimal; the linear relaxation
/// gives 14.95.
#[test]
fn assign_answers_a_problem_where_few_jobs_fit_with_its_optimum() {
    let jobs = concat!(
        "[[[13,14,2,9],[17,16,13,10]],[[16,12,19,7],[17,5,10,5]],[[4,20,9,18],[20,5,10,4]],[[3,11",
        ",16,18],[4,12,14,11]],[[20,7,18,16],[15,17,9,2]],[[18,1,3,13],[1,20,16,11]],[[8,11,3,7],",
        "[19,8,8,5]],[[18,15,3,3],[11,17,16,4]],[[10,18,10,4],[18,11,18,7]],[[20,18,19,10],[15,3,",
        "20,13]],[[11,19,8,10],[6,7,6,2]],[[20,9,16,3],[3,5,5,2]],[[3,18,13,17],[9,17,8,7]],[[19,",
        "14,19,9],[15,16,12,3]],[[11,20,4,16],[19,11,7,8]],[[1,9,4,8],[12,6,11,14]],[[2,4,5,8],[2",
        ",19,18,20]],[[3,1,4,7],[20,19,4,13]],[[3,12,4,2],[20,1,7,6]],[[4,16,7,2],[1,18,14,20]],[",
        "[4,9,3,8],[3,10,12,14]],[[6,2,17,15],[2,20,4,13]],[[7,9,12,16],[19,6,7,2]],[[6,6,11,17],",
        "[9,4,20,15]],[[6,1,16,14],[19,17,10,12]],[[13,9,5,18],[1,15,3,11]],[[2,18,9,5],[8,16,12,",
        "20]],[[10,12,19,20],[5,10,13,14]],[[3,1,20,7],[11,6,8,8]],[[15,13,19,14],[2,13,19,14]]]",
    );
    let document = format!(r#"{{"capacities":[100,100,100,100],"jobs":{jobs}}}"#);
    let output = assign(document.as_bytes(), false, ScheduleLimits::UNLIMITED).unwrap();
    assert_eq!(output.assigned, 14);
    let problem = compile(&ScheduleInput {
        capacities: vec![100; 4],
        families: serde_json::from_str(jobs).unwrap(),
        positive_grading: None,
    })
    .unwrap();
    assert!(problem.count_bound_enabled());
    let answer = problem.solve().unwrap();
    assert_eq!(answer.repaired_count(), 14);
    assert!(!answer.count_bound.witnesses.is_empty());
    let records = answer.count_bound.witnesses.len() as u64;
    let replay = problem.replay_count_bounds(&answer);
    assert_eq!(
        replay,
        Ok(crate::CountBoundReplay::RecordsChecked { records })
    );
}

/// The reasons of a fault for each damage to a plan of two of the three jobs
/// of [`searched_schedule`]. Each capacity of 3 holds one job of 2.
const FAULTS: [(Damage, &str); 4] = [
    (Damage::Moved, "a plan with a load of 4 where capacity"),
    (
        Damage::Dropped,
        "a plan with 1 assigned where the search counted 2",
    ),
    (Damage::Repeated, "a plan with job 0 twice"),
    (
        Damage::Foreign,
        "a plan with loads that no option of job 0 has",
    ),
];

/// Runs `solve` with `damage` to the plan, and checks that its report is one
/// fault of the solver for `reason`.
fn assert_fault(damage: Damage, reason: &str, solve: impl FnOnce() -> Report) {
    DAMAGE.set(damage);
    let report = solve();
    DAMAGE.set(Damage::None);
    let [diagnostic] = &report.diagnostics[..] else {
        panic!("{damage:?}: {report}");
    };
    assert_eq!((report.kind(), diagnostic.code), (Kind::Fault, "internal"));
    assert!(report.to_string().contains(reason), "{damage:?}: {report}");
}

#[test]
fn a_plan_that_is_wrong_is_reported_and_not_returned() {
    let input = searched_schedule();
    let document = json!({"capacities": input.capacities, "jobs": input.families}).to_string();
    let none = ScheduleLimits::UNLIMITED;
    assert_eq!(
        assign(document.as_bytes(), false, none).unwrap().assigned,
        2
    );
    for (damage, reason) in FAULTS {
        assert_fault(damage, reason, || {
            let stop = assign_or_best(document.as_bytes(), false, none).unwrap_err();
            assert!(stop.best.is_none());
            stop.report
        });
        assert_fault(damage, reason, || {
            let error = schedule(&input, false, none).unwrap_err();
            error.downcast::<Report>().unwrap()
        });
    }
}

#[test]
fn a_wrong_best_plan_of_a_stopped_search_is_not_returned() {
    // The third job fills a capacity, so two is the most again, and the options
    // do not all have one total, which the search that notes no counts needs.
    let mut input = searched_schedule();
    input.families[2] = vec![vec![3, 0], vec![0, 3]];
    let document = json!({"capacities": input.capacities, "jobs": input.families}).to_string();
    let stop = |max_work| {
        let limits = ScheduleLimits {
            max_work,
            timeout: None,
        };
        assign_or_best(document.as_bytes(), false, limits).err()
    };
    let (mut stops, mut counted) = (0, 0);
    for max_work in 0.. {
        let Some(whole) = stop(max_work) else {
            break;
        };
        stops += 1;
        assert_eq!(whole.report.kind(), Kind::Limit);
        assert_eq!(whole.best.unwrap().assigned, 2);
        for (damage, reason) in FAULTS {
            let found = || {
                let stop = stop(max_work).unwrap();
                assert!(stop.best.is_none());
                stop.report
            };
            if !matches!(damage, Damage::Dropped) {
                assert_fault(damage, reason, found);
                continue;
            }
            // Until the search has counted two jobs in a partial plan, a plan of
            // one is not known to be wrong.
            DAMAGE.set(damage);
            let known = stop(max_work).unwrap().best.is_none();
            DAMAGE.set(Damage::None);
            if known {
                counted += 1;
                let reason = "a plan with 1 assigned where the search counted 2 to 3";
                assert_fault(damage, reason, found);
            }
        }
    }
    assert!(0 < counted && counted < stops, "{counted} of {stops}");
}

#[test]
fn memory_that_the_system_refuses_is_a_limit() {
    use crate::scheduler_dominance::tests::with_refusals;
    // Two groups at budget 5: two layers of six cells of two words.
    let input =
        json!({"budget": 5, "groups": [[{"cost": 3, "value": 5}], [{"cost": 2, "value": 3}]]});
    let found = |refusals, check| {
        with_refusals(refusals, || {
            let answer = select(input.to_string().as_bytes(), check);
            answer.map(|_| ()).map_err(|report| {
                assert!(report.value.is_none());
                let [diagnostic] = &report.diagnostics[..] else {
                    panic!("{report:?}");
                };
                assert_eq!(diagnostic.kind, Kind::Limit);
                let help = diagnostic.help.as_ref().unwrap();
                (
                    diagnostic.code,
                    diagnostic.message.clone(),
                    help.text.clone(),
                )
            })
        })
    };
    // Two options of 24 bytes, two groups of 8, and a byte a cell of a group.
    let table = |bytes: u64, help: &str| {
        let message =
            format!("the system refused the memory for the table, which needs {bytes} bytes");
        Err(("memory", message, help.to_owned()))
    };
    let proof = Err((
        "certificate-memory",
        "the system refused the memory for the proof of this answer".to_owned(),
        "pass {option} for the same answer without a checked proof".to_owned(),
    ));
    let coarser = format!("{COARSER}; outside a browser, more memory for the process helps too");
    for values_or_choices in [1, 2] {
        for check in [true, false] {
            let refused = (table(268, &coarser), 1);
            assert_eq!(found(values_or_choices, check), refused);
        }
    }
    let answers = (
        Err((
            "memory",
            "the system refused the memory for the answers, which have 2 choices".to_owned(),
            "ask for fewer budgets at once; outside a browser, more memory for the process helps too".to_owned(),
        )),
        1,
    );
    // Three lists find the budgets to solve, three hold what the walk reads and
    // one the claims. The proof has two. Then come the order of the requests,
    // the answers, and the choices and values of the only one.
    let proof = (proof, 1);
    let kinds = |check| match check {
        true => vec![(7, &answers), (2, &proof), (4, &answers)],
        false => vec![(6, &answers), (4, &answers)],
    };
    for check in [true, false] {
        let mut list = 2;
        for (count, expected) in kinds(check) {
            for _ in 0..count {
                assert_eq!(&found(1 << list, check), expected, "{check}: list {list}");
                list += 1;
            }
        }
        assert_eq!(found(1 << list, check), (Ok(()), 0));
    }
}

#[test]
fn more_than_4096_groups_are_answered_and_checked() {
    // Every group has one option of cost 1, and only the last is worth 5, so a
    // budget of 20 takes it and 19 others. Of equal choices the first in order
    // leaves out the earliest groups.
    let mut groups = vec![json!([{"cost": 1, "value": 1}]); 5000];
    groups[4999] = json!([{"cost": 1, "value": 5}]);
    let choices: Vec<_> = (0..5000).map(|j| (j >= 4980).then_some(0)).collect();
    assert_eq!(
        selected(json!({"budget": 20, "groups": groups}), true)["answers"],
        json!([answer(20, &[24], 20, &choices, true)])
    );
}

#[test]
fn a_stopped_selection_gives_all_answers_unchecked_or_none() {
    let groups = json!([
        [{"cost": 3, "value": 5}, {"cost": 4, "value": 6}],
        [{"cost": 4, "value": 7}],
        [{"cost": 2, "value": 3}]
    ]);
    let answers = |checked| {
        json!([
            answer(5, &[8], 5, &[Some(0), None, Some(0)], checked),
            answer(7, &[12], 7, &[Some(0), Some(0), None], checked),
        ])
    };
    let run = |budget: serde_json::Value, check, questions| {
        let document = json!({"budget": budget, "groups": groups}).to_string();
        let found = select_while(document.as_bytes(), check, stop_after(questions));
        found
            .unwrap()
            .map_err(|halt| halt.at(Duration::from_millis(1500)))
    };
    let headline = |stop: &SelectStop| {
        assert_eq!(stop.report.kind(), Kind::Limit);
        assert_eq!(stop.report.diagnostics[0].code, "timeout");
        stop.report.diagnostics[0].headline()
    };
    // The build asks once for each of the four options, all of which it keeps,
    // and reading the answers of this small table asks nothing.
    for questions in 0..4 {
        for check in [false, true] {
            let stop = run(json!([5, 7]), check, questions).unwrap_err();
            assert!(stop.best.is_none());
            let text = "stopped after the timeout of 1.5 seconds, before the answers were found";
            assert_eq!(headline(&stop), text);
        }
    }
    let output = run(json!([5, 7]), false, 4).unwrap();
    assert_eq!(json!(output.answers), answers(false));
    let transitions = output.transitions_examined;
    let mut stops = 0;
    let output = loop {
        let stop = match run(json!([5, 7]), true, 4 + stops) {
            Ok(output) => break output,
            Err(stop) => stop,
        };
        let text = "stopped after the timeout of 1.5 seconds, before the answers were checked, \
                    so they are given unchecked";
        assert_eq!(headline(&stop), text);
        let unchecked = stop.best.unwrap();
        assert_eq!(json!(unchecked.answers), answers(false));
        assert_eq!(unchecked.transitions_examined, transitions);
        stops += 1;
    };
    assert_eq!(json!(output.answers), answers(true));
    assert_eq!(output.transitions_examined, transitions);
    // The second build asks once for each of the four options, and the proof
    // before it reads each of the four layers. The check asks for each of the
    // seven choices, no option included, and for the two options in each of the
    // two answers. No question follows the last comparison.
    assert_eq!(stops, 4 + 4 + 7 + 4);
    for (questions, text) in [
        (
            0,
            "stopped after the timeout of 1.5 seconds, before the answer was found",
        ),
        (
            4,
            "stopped after the timeout of 1.5 seconds, before the answer was checked, \
             so it is given unchecked",
        ),
    ] {
        assert_eq!(headline(&run(json!(7), true, questions).unwrap_err()), text);
    }
}

#[test]
fn a_wrong_proof_is_never_reported_as_a_stop() {
    // The table is that of another instance, whose second option is worth less
    // than the first at budget 3. Here it is worth more, so the answer is wrong,
    // and the bounds are too low for the second option. A stop before the checker finds that out marks
    // nothing as checked; from then on the proof is refused, and no question
    // that could turn the refusal into a stop follows.
    let (offsets, loads) = ([0, 1, 2], [3, 2]);
    let made = Instance::new(1, &offsets, &loads, &[5, 3]).unwrap();
    let asked = Instance::new(1, &offsets, &loads, &[5, 6]).unwrap();
    let mut refused = 0;
    for questions in 0..40 {
        let mut surface = ScoreSurface::new(&made, 3, ScoreRetention::Witness).unwrap();
        surface.build();
        match answers(&mut surface, &asked, &[3], true, stop_after(questions)) {
            Ok((answers, stopped)) => {
                assert!(stopped && refused == 0);
                assert!(!answers[0].certificate_checked);
            }
            Err(error) => {
                assert_eq!(error, Unanswered::Proof(SelectionError::Bound));
                refused += 1;
            }
        }
    }
    assert!((1..40).contains(&refused));
}
