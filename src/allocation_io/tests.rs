use super::*;
use serde_json::json;
use std::time::Duration;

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
                4096,
                "there are 4097 groups, but select takes at most 4096"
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
    // The answer fits the workspace, but its certificate does not.
    let request = json!({"budget": 1_900_000, "groups": groups(1_900_000, 7)});
    assert_eq!(code(&selected(request.clone(), true)), "certificate-memory");
    let answers = &selected(request, false)["answers"];
    assert_eq!(answers[0]["values"], json!([1]));
    assert_eq!(answers[0]["certificate_checked"], false);
    for check in [true, false] {
        for (budget, groups, message) in [
            (
                2_000_000,
                groups(2_000_000, 0),
                "the table needs 2000001 entries for each group, but select uses at most 2000000",
            ),
            (
                1_900_000,
                groups(1_900_000, 18),
                "the table needs 38000020 entries, but select uses at most 32000000",
            ),
        ] {
            let found = selected(json!({"budget": budget, "groups": groups}), check);
            assert_eq!(
                (code(&found), &found[2]),
                ("memory".into(), &json!(message))
            );
        }
        let mut busy = groups(1_999_999, 0);
        let options: Vec<_> = (1..=MAX_OPTIONS)
            .map(|cost| json!({"cost": cost, "value": cost}))
            .collect();
        busy.resize(7, json!(options));
        let found = selected(json!({"budget": 1_999_999, "groups": busy}), check);
        assert_eq!(
            (code(&found), &found[1]),
            ("work".into(), &json!(1u64 << 31))
        );
    }
}

#[test]
fn a_proved_answer_covers_budgets_down_to_its_load() {
    let mut solved = Vec::new();
    let answers = answer_budgets(&[3, 9, 6, 9, 5, 0], |budget| {
        solved.push(budget);
        Ok(SelectAnswer {
            budget,
            values: vec![budget.into()],
            cost: budget - budget % 6,
            choices: vec![],
            certificate_checked: true,
        })
    })
    .unwrap();
    // Cost 6 at budget 9 covers 9 and 6; cost 0 at budget 5 covers the rest.
    assert_eq!(solved, [9, 5]);
    let rows: Vec<_> = answers.iter().map(|a| (a.budget, a.values[0])).collect();
    assert_eq!(rows, [(3, 5), (9, 9), (6, 9), (9, 9), (5, 5), (0, 5)]);
}

#[test]
fn selection_bounds_the_choices_it_prints() {
    let request = |budgets: usize, groups: usize| json!({"budget": vec![0; budgets], "groups": vec![json!([]); groups]});
    let budgets = MAX_OUTPUT_CHOICES as usize / MAX_FAMILIES;
    let inside = selected(request(budgets, MAX_FAMILIES), true);
    assert_eq!(inside["answers"].as_array().unwrap().len(), budgets);
    assert_eq!(
        selected(request(budgets + 1, MAX_FAMILIES), true)[2],
        "257 budgets times 4096 groups make 1052672 choices, but one call returns at most 1048576"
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
            "total_loads": [2, 2], "work": 2,
        })
    );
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
    assert_eq!(
        problem.replay_count_bounds(&answer),
        Ok(answer.count_bound.witnesses.len() as u64)
    );
}
