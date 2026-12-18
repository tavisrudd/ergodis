//! Shared cold JSON documents of the allocation solvers: assigning jobs
//! under capacities and selecting within a budget, with a report for every
//! mistake and limit, and the older `schedule` document. Serialization stays
//! outside the solvers.

use crate::allocation_surface::{score_excess, Excess, ScoreRetention, ScoreSurface, SurfaceError};
use crate::document::{limit, mistakes, over, read, Object};
use crate::scheduler::WeightedRepairChoice;
use crate::selection_dense::Payload;
use crate::{
    ScheduleLimits, SchedulerError, WeightedParallelRepairResult, WeightedRepairProblem,
    WeightedRepairWorkspace, WeightedSchedulerBackend,
};
use anyhow::{bail, Context, Result};
use ergodis_contract::capacity_selection::{
    Instance, MAX_FAMILIES, MAX_OPTIONS, MAX_PRIORITY, NO_OPTION,
};
use ergodis_report::{Diagnostic, Key, Kind, LimitValue, Report};
use ergodis_sat::outcome::{Refusal, Resource};
use ergodis_verify::capacity_selection::check as check_certificate;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::result::Result as StdResult;

/// Most `choices` entries, budgets times groups, in one selection output.
const MAX_OUTPUT_CHOICES: u64 = 1 << 20;

/// The limit that stopped a request before it had an answer, and its value
/// when one number states it.
#[derive(Debug, Serialize)]
pub struct LimitRefusal {
    pub refused: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleInput {
    pub capacities: Vec<u32>,
    /// Per demand, the loads of each of its options.
    pub families: Vec<Vec<Vec<u32>>>,
    #[serde(default)]
    pub positive_grading: Option<Vec<u32>>,
}

#[derive(Debug, Serialize)]
pub struct ScheduleChoiceOutput {
    pub demand: u32,
    pub loads: Vec<u32>,
}

#[derive(Debug, Serialize)]
pub struct ScheduleOutput {
    pub repaired_count: usize,
    pub complete: bool,
    pub assignment: Vec<ScheduleChoiceOutput>,
    pub unmatched_demands: Vec<u32>,
    pub total_loads: Vec<u64>,
    /// `first-fit` when a plan made in one pass over the demands was shown
    /// optimal and nothing was searched, otherwise the recommended backend,
    /// `sparse-pareto` or `dense-lattice`.
    pub backend: &'static str,
    /// Search steps and comparisons, in the unit of `max_work`.
    pub work: u64,
    pub peak_pareto_states: u32,
}

impl ScheduleOutput {
    /// The document of `answer`, an adaptive solve of `problem`.
    pub fn new(problem: &WeightedRepairProblem, answer: &WeightedParallelRepairResult) -> Self {
        Self {
            repaired_count: answer.repaired_count(),
            complete: answer.complete(),
            assignment: answer
                .assignment
                .iter()
                .map(|choice| ScheduleChoiceOutput {
                    demand: choice.demand,
                    loads: choice.loads.to_vec(),
                })
                .collect(),
            unmatched_demands: answer.unmatched_demands.to_vec(),
            total_loads: answer.total_loads.to_vec(),
            backend: match problem.recommended_backend() {
                _ if problem.first_fit_is_optimal() => "first-fit",
                WeightedSchedulerBackend::SparsePareto => "sparse-pareto",
                WeightedSchedulerBackend::DenseLattice => "dense-lattice",
            },
            work: answer.work(),
            peak_pareto_states: answer.peak_pareto_states,
        }
    }
}

/// Compiles the problem and looks for a first-fit plan that is the answer
/// without a search. Otherwise the sparse frontier prunes with the count
/// bound, which leaves the optimal count unchanged.
fn compile(input: &ScheduleInput) -> StdResult<WeightedRepairProblem, SchedulerError> {
    let problem = match &input.positive_grading {
        Some(weights) => WeightedRepairProblem::from_families_with_positive_grading(
            &input.capacities,
            &input.families,
            weights,
        ),
        None => WeightedRepairProblem::from_families(&input.capacities, &input.families),
    };
    Ok(problem?.with_adaptive_count_bound())
}

/// `parallel` has no effect without the `parallel` feature. After a limit
/// stop, `workspace` holds the best plan found.
fn search(
    problem: &WeightedRepairProblem,
    parallel: bool,
    limits: ScheduleLimits,
    workspace: &mut WeightedRepairWorkspace,
) -> StdResult<WeightedParallelRepairResult, SchedulerError> {
    #[cfg(feature = "parallel")]
    if parallel {
        return problem.solve_adaptive_parallel_limited_with_workspace(workspace, limits);
    }
    let _ = parallel;
    problem.solve_adaptive_limited_with_workspace(workspace, limits)
}

/// Maximize the number of demands assigned an option under the capacities.
/// The outer error is an invalid request; the inner one is the limit that
/// stopped the search. `parallel` needs the `parallel` feature. Browser
/// WebAssembly has no clock, so a timeout there is refused as
/// `timeout-unsupported`.
pub fn schedule(
    input: &ScheduleInput,
    parallel: bool,
    limits: ScheduleLimits,
) -> Result<std::result::Result<ScheduleOutput, LimitRefusal>> {
    if cfg!(all(target_family = "wasm", target_os = "unknown")) && limits.timeout.is_some() {
        return Ok(Err(LimitRefusal {
            refused: "timeout-unsupported",
            limit: None,
        }));
    }
    let problem = compile(input).context("failed to compile repair scheduler")?;
    if parallel && !cfg!(feature = "parallel") {
        bail!("parallel execution requires building ergodis with --features parallel");
    }
    let refusal = |refused, limit| {
        let limit = Some(limit);
        Ok(Err(LimitRefusal { refused, limit }))
    };
    let workspace = &mut WeightedRepairWorkspace::new();
    let answer = match search(&problem, parallel, limits, workspace) {
        Err(SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::Work,
            limit,
        })) => return refusal("max-work", limit),
        Err(SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::WallTime,
            limit,
        })) => return refusal("timeout", limit),
        answer => answer.context("failed to solve repair scheduler")?,
    };
    Ok(Ok(ScheduleOutput::new(&problem, &answer)))
}

/// The `ergodis assign` document, which also takes a `schedule` document.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssignInput {
    capacities: Vec<u32>,
    #[serde(alias = "families")]
    jobs: Vec<Vec<Vec<u32>>>,
    #[serde(default)]
    positive_grading: Option<Vec<u32>>,
}

/// The largest possible set of jobs that fits the capacities.
#[derive(Debug, Serialize)]
pub struct AssignOutput {
    pub assigned: usize,
    pub all_assigned: bool,
    /// Per job, the index of its chosen option, or none.
    pub choices: Vec<Option<usize>>,
    /// The load placed on each capacity.
    pub total_loads: Vec<u64>,
    /// The work done, in the unit of `max_work`: a count of search steps and
    /// comparisons. It repeats exactly for the same input and options and
    /// grows with time, but the time for one unit differs between problems.
    pub work: u64,
}

impl AssignOutput {
    /// The output of `assignment`, a plan for `jobs` under `capacities`.
    fn new(
        jobs: &[Vec<Vec<u32>>],
        width: usize,
        assignment: &[WeightedRepairChoice],
        work: u64,
    ) -> Self {
        let mut choices = vec![None; jobs.len()];
        let mut total_loads = vec![0_u64; width];
        for choice in assignment {
            let job = choice.demand as usize;
            // Options with equal loads are the same choice; name the first.
            choices[job] = (jobs[job].iter()).position(|loads| **loads == *choice.loads);
            for (total, &load) in total_loads.iter_mut().zip(&choice.loads) {
                *total += u64::from(load);
            }
        }
        Self {
            assigned: assignment.len(),
            all_assigned: assignment.len() == jobs.len(),
            choices,
            total_loads,
            work,
        }
    }
}

/// Why [`assign_or_best`] gave no answer.
#[derive(Debug)]
pub struct AssignStop {
    pub report: Report,
    /// When a limit stopped the search, the best plan it had found, which
    /// leaves at least one job out; another plan may assign more jobs.
    pub best: Option<Box<AssignOutput>>,
}

impl From<Report> for AssignStop {
    fn from(report: Report) -> Self {
        Self { report, best: None }
    }
}

/// Assign as many jobs as fit, each by at most one of its options, from the
/// JSON `document`. `parallel` uses the current thread pool when the
/// `parallel` feature is on.
pub fn assign(
    document: &[u8],
    parallel: bool,
    limits: ScheduleLimits,
) -> StdResult<AssignOutput, Report> {
    assign_or_best(document, parallel, limits).map_err(|stop| stop.report)
}

/// [`assign`], with the best plan found before a limit stopped the search.
/// Only the number of jobs assigned is optimized, so a stopped search whose
/// best plan assigns every job returns that plan as the answer.
pub fn assign_or_best(
    document: &[u8],
    parallel: bool,
    limits: ScheduleLimits,
) -> StdResult<AssignOutput, AssignStop> {
    if cfg!(all(target_family = "wasm", target_os = "unknown")) && limits.timeout.is_some() {
        let message = "a timeout needs a clock, and WebAssembly in a browser has none";
        let diagnostic = Diagnostic::new(Kind::Unsupported, "timeout-unsupported", message);
        return Err(Report::from(diagnostic).into());
    }
    let input: AssignInput = read(document, mistakes::Reader::assign)?;
    let input = ScheduleInput {
        capacities: input.capacities,
        families: input.jobs,
        positive_grading: input.positive_grading,
    };
    let walk = mistakes::Reader::assign;
    let jobs = input.families.len();
    // What a limit leaves: the number of jobs the best plan assigns, if any.
    let outcome = |assigned: usize| {
        let noun = if jobs == 1 { "job" } else { "jobs" };
        format!("the best plan found assigns {assigned} of {jobs} {noun}")
    };
    let refused = |error: SchedulerError, assigned: usize| match error {
        SchedulerError::WidthMismatch => mistakes::find(document, walk, &error.to_string()),
        SchedulerError::InvalidGrading => {
            let weights = input.positive_grading.as_deref().unwrap_or_default();
            // The reader names a wrong number of weights or a weight of zero.
            if weights.len() != input.capacities.len() || weights.contains(&0) {
                return mistakes::find(document, walk, &error.to_string());
            }
            grading(document, &input, weights)
                .help("leave it out; it only changes speed")
                .into()
        }
        SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::Work,
            limit: most,
        }) => {
            let message = format!("stopped at {{option}}, {most}; {}", outcome(assigned));
            let help = "work on a finished assignment shows how much a similar problem takes";
            limit(
                over("max-work", message).help(help).option("max_work"),
                most,
            )
        }
        SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::WallTime,
            ..
        }) => {
            let seconds = limits.timeout.unwrap_or_default().as_secs_f64();
            let unit = if seconds == 1.0 { "second" } else { "seconds" };
            let message = format!(
                "stopped after the timeout of {seconds} {unit}; {}",
                outcome(assigned)
            );
            let diagnostic = over("timeout", message)
                .help("raise {option}, or leave it out to run until the answer is found")
                .option("timeout");
            Report::limit(diagnostic, Some(LimitValue::seconds(seconds)))
        }
        SchedulerError::TooLarge => {
            let message = "the problem, or the search it needs, is too large for the solver";
            over("problem-size", message).into()
        }
        error => Report::fault(error),
    };
    let problem = compile(&input).map_err(|error| refused(error, 0))?;
    let mut workspace = WeightedRepairWorkspace::new();
    let width = input.capacities.len();
    let output = |assignment: &[WeightedRepairChoice], work| {
        AssignOutput::new(&input.families, width, assignment, work)
    };
    match search(&problem, parallel, limits, &mut workspace) {
        Ok(answer) => Ok(output(&answer.assignment, answer.work())),
        Err(error) => {
            let best = (workspace.plan_before_stop())
                .map(|plan| Box::new(output(&plan.assignment, plan.work)));
            // Every limit stop leaves a plan.
            debug_assert_eq!(best.is_some(), matches!(error, SchedulerError::Refused(_)));
            match best {
                // The objective is the number of jobs assigned, so a plan
                // that assigns every job is an optimal answer.
                Some(best) if best.all_assigned => Ok(*best),
                best => {
                    let report = refused(error, best.as_ref().map_or(0, |best| best.assigned));
                    Err(AssignStop { report, best })
                }
            }
        }
    }
}

/// Why `weights`, one for each capacity and none zero, do not give every
/// option that the solver keeps one positive total of weight times load.
fn grading(document: &[u8], input: &ScheduleInput, weights: &[u32]) -> Diagnostic {
    let mistake = |message: &str| {
        let path = vec![Key::from("positive_grading")];
        Diagnostic::new(Kind::Input, "grading", message).at(path)
    };
    // Options that do not fit, or need no less than another, are dropped.
    let kept = WeightedRepairProblem::from_families(&input.capacities, &input.families)
        .map(|problem| problem.materialize_families())
        .unwrap_or_default();
    let jobs = mistakes::list_key(document, "jobs");
    let mut first: Option<(Vec<Key>, u128)> = None;
    for (job, options) in kept.iter().enumerate() {
        for loads in options {
            let products = loads.iter().zip(weights);
            let total = products.map(|(&load, &weight)| u128::from(load) * u128::from(weight));
            let total = total.sum::<u128>();
            let option = input.families[job].iter().position(|given| given == loads);
            let place = vec![jobs.clone(), job.into(), option.unwrap_or_default().into()];
            if total == 0 {
                return mistake("{0} needs a load on every option, but {1} has none")
                    .related(place, "an option without a load");
            }
            if total > u64::MAX.into() {
                return mistake("{0} gives {1} a total that passes the 64-bit range")
                    .related(place, "the option")
                    .found(total.to_string());
            }
            let (other, expected) = first.get_or_insert_with(|| (place.clone(), total));
            if total != *expected {
                let message = format!("{{0}} gives {{1}} the total {expected}, but {{2}} {total}");
                return mistake(&message)
                    .related(other.clone(), "one option")
                    .related(place, "another option")
                    .expected("the same total of weight times load for every option");
            }
        }
    }
    mistake("{0} needs at least one option that fits the capacities")
}

/// One value, or a list of values.
#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> OneOrMany<T> {
    fn as_slice(&self) -> &[T] {
        match self {
            Self::One(value) => std::slice::from_ref(value),
            Self::Many(values) => values,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectOption {
    #[serde(alias = "load")]
    cost: u32,
    /// Most important first; every option has the same number of values.
    #[serde(alias = "score")]
    value: OneOrMany<i64>,
}

/// The `ergodis select` document.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectInput {
    /// The budget, or several to answer from one preparation.
    budget: OneOrMany<u32>,
    /// Per group, the options of which at most one is chosen.
    #[serde(alias = "families")]
    groups: Vec<Vec<Object<SelectOption>>>,
}

/// The optimum at one budget.
#[derive(Clone, Debug, Serialize)]
pub struct SelectAnswer {
    pub budget: u32,
    /// The greatest total of each value, most important first.
    pub values: Vec<i64>,
    /// The smallest cost that reaches the values.
    pub cost: u32,
    /// Per group, the index of its chosen option, or none.
    pub choices: Vec<Option<u32>>,
    /// Whether a certificate the independent verifier accepted proves this
    /// answer; false only when the caller asked for no check.
    pub certificate_checked: bool,
}

#[derive(Debug, Serialize)]
pub struct SelectOutput {
    /// One answer per requested budget, in request order.
    pub answers: Vec<SelectAnswer>,
    /// Table cells the one build updated, whatever the number of budgets.
    pub transitions_examined: u64,
}

/// Answer `budgets` in order, calling `solve` in descending order and only
/// where needed: an optimum of cost `l` at one budget is also the optimum at
/// every smaller budget down to `l`, because the selections that fit there are
/// a subset that still contains it.
fn answer_budgets(
    budgets: &[u32],
    mut solve: impl FnMut(u32) -> StdResult<SelectAnswer, Report>,
) -> StdResult<Vec<SelectAnswer>, Report> {
    let mut order: Vec<_> = budgets.iter().copied().enumerate().collect();
    order.sort_by_key(|&(_, budget)| Reverse(budget));
    let mut answers: Vec<(usize, SelectAnswer)> = Vec::with_capacity(order.len());
    for (at, budget) in order {
        let answer = match answers.last() {
            Some((_, larger)) if larger.cost <= budget => SelectAnswer {
                budget,
                ..larger.clone()
            },
            _ => solve(budget)?,
        };
        answers.push((at, answer));
    }
    answers.sort_by_key(|&(at, _)| at);
    Ok(answers.into_iter().map(|(_, answer)| answer).collect())
}

/// How to make a selection table smaller without passing the real budget.
const COARSER: &str = "use a coarser unit for the costs and the budget, rounding each cost up \
     and the budget down; the best choice for the rounded costs may differ from the best for the \
     exact ones";

/// The limit that refuses a selection table, with the amounts.
fn table_limit(
    instance: &Instance,
    maximum: u32,
    check: bool,
    Excess {
        error,
        needed,
        limit: most,
        unit,
    }: Excess,
) -> Report {
    match error {
        SurfaceError::ScoreRange => value_total(instance, maximum),
        SurfaceError::WorkLimit => {
            let values = mistakes::counted(instance.priority() as usize, "value");
            let message = format!(
                "the problem needs {needed} table updates, but select does at most {most} for options with {values}"
            );
            let help = format!(
                "the updates are at most the budget plus 1, times the number of options; {COARSER}"
            );
            limit(over("work", message).help(help), most)
        }
        SurfaceError::WorkspaceLimit
            if check && score_excess(instance, maximum, ScoreRetention::Witness).is_none() =>
        {
            let message = "the proof of this answer needs more memory than select allows, but the answer does not";
            let help = "pass {option} for the same answer without a checked proof";
            limit(
                over("certificate-memory", message)
                    .help(help)
                    .option("check"),
                most,
            )
        }
        SurfaceError::WorkspaceLimit => {
            let message =
                format!("the table needs {needed} {unit}, but select uses at most {most}");
            let diagnostic = over("memory", message);
            let diagnostic = match unit {
                "entries" => diagnostic.help(format!(
                    "the entries are at most the budget plus 1, times the number of groups; \
                     {COARSER}"
                )),
                "entries for each group" => diagnostic.help(format!(
                    "the entries for each group are at most the budget plus 1; {COARSER}"
                )),
                _ => diagnostic,
            };
            limit(diagnostic, most)
        }
        error => Report::fault(error),
    }
}

/// The first total whose extremes pass the 64-bit range.
fn value_total(instance: &Instance, maximum: u32) -> Report {
    let total = |r: usize, extreme: fn(i64, i64) -> i64| -> i128 {
        let group = |j| {
            instance
                .options(j)
                .filter(|&o| instance.load(o) <= maximum)
                .fold(0, |most, o| extreme(most, instance.score(o)[r]))
        };
        (0..instance.families()).map(|j| i128::from(group(j))).sum()
    };
    // Only what a group can add counts, since it may also choose nothing.
    let count = instance.priority() as usize;
    let (found, expected) = (0..count)
        .find_map(|r| {
            let (high, low) = (total(r, i64::max), total(r, i64::min));
            let which = match count {
                1 => "values".to_owned(),
                _ => format!("values in position {r}"),
            };
            if high > i64::MAX.into() {
                let found = format!("the groups' largest {which} above 0 add up to {high}");
                Some((found, format!("at most {}", i64::MAX)))
            } else if low < i64::MIN.into() {
                let found = format!("the groups' smallest {which} below 0 add up to {low}");
                Some((found, format!("at least {}", i64::MIN)))
            } else {
                None
            }
        })
        .unwrap_or_default();
    let message = "the values of the groups are too large to add up in 64 bits";
    let diagnostic = over("value-total", message).found(found).expected(expected);
    Report::limit(diagnostic, None)
}

/// For each budget of the JSON `document`, choose at most one option per group
/// to maximize the summed values in lexicographic order, then minimize the
/// cost; among ties, the smallest choice vector, no option ranking first.
///
/// With `check`, every answer is proved by a verified certificate before it
/// is returned. Certificates need a larger table, so a request may be refused
/// as `certificate-memory` that would be answered without `check`.
pub fn select(document: &[u8], check: bool) -> StdResult<SelectOutput, Report> {
    let walk = mistakes::Reader::select;
    let input: SelectInput = read(document, walk)?;
    let (budgets, groups) = (input.budget.as_slice(), &input.groups);
    let widths = || {
        groups
            .iter()
            .flatten()
            .map(|option| option.0.value.as_slice().len())
    };
    // Without any option nothing states how many values there are; answer with one.
    let priority = widths().next().unwrap_or(1);
    let maximum = match budgets.iter().max() {
        Some(&maximum) if priority > 0 && widths().all(|width| width == priority) => maximum,
        _ => return Err(mistakes::find(document, walk, "unequal values")),
    };
    if groups.len() > MAX_FAMILIES {
        let found = groups.len();
        let message = format!("there are {found} groups, but select takes at most {MAX_FAMILIES}");
        return Err(limit(over("groups", message), MAX_FAMILIES as u64));
    }
    let place = |option: &[usize]| -> Vec<Key> {
        let groups = std::iter::once(mistakes::list_key(document, "groups"));
        groups
            .chain(option.iter().map(|&index| index.into()))
            .collect()
    };
    if let Some(j) = groups.iter().position(|g| g.len() > MAX_OPTIONS as usize) {
        let found = groups[j].len();
        let message =
            format!("{{0}} has {found} options, but a group can have at most {MAX_OPTIONS}");
        let diagnostic = over("options-per-group", message).at(place(&[j]));
        return Err(limit(diagnostic, MAX_OPTIONS.into()));
    }
    let choices = budgets.len() as u64 * groups.len().max(1) as u64;
    if choices > MAX_OUTPUT_CHOICES {
        let budgets = budgets.len();
        let message = match groups.len() {
            0 => format!(
                "there are {budgets} budgets, but one call answers at most {MAX_OUTPUT_CHOICES}"
            ),
            found => format!(
                "{budgets} budgets times {} make {choices} choices, but one call returns at most {MAX_OUTPUT_CHOICES}",
                mistakes::counted(found, "group"),
            ),
        };
        let diagnostic = over("output-size", message).help("ask for fewer budgets in each call");
        return Err(limit(diagnostic, MAX_OUTPUT_CHOICES));
    }
    if priority > MAX_PRIORITY as usize {
        let j = groups.iter().position(|group| !group.is_empty());
        let message =
            format!("{{0}} has {priority} values, but an option can have at most {MAX_PRIORITY}");
        let place = place(&[j.unwrap_or_default(), 0]);
        return Err(limit(
            over("values-per-option", message).at(place),
            MAX_PRIORITY.into(),
        ));
    }
    let (mut offsets, mut loads, mut scores) = (vec![0], Vec::new(), Vec::new());
    for group in groups {
        loads.extend(group.iter().map(|option| option.0.cost));
        scores.extend(group.iter().flat_map(|option| option.0.value.as_slice()));
        offsets.push(loads.len() as u32);
    }
    let instance =
        Instance::new(priority as u32, &offsets, &loads, &scores).map_err(Report::fault)?;
    let retention = if check {
        ScoreRetention::Certificate
    } else {
        ScoreRetention::Witness
    };
    let mut surface = ScoreSurface::new(&instance, maximum, retention).map_err(|error| {
        match score_excess(&instance, maximum, retention) {
            Some(excess) => table_limit(&instance, maximum, check, excess),
            None => Report::fault(error),
        }
    })?;
    surface.build();
    let answers = answer_budgets(budgets, |budget| {
        let (values, cost, witness) = if check {
            let payload = Payload::new(&surface, &instance, budget).map_err(Report::fault)?;
            let certificate = payload.certificate().map_err(Report::fault)?;
            check_certificate(&instance, &certificate).map_err(Report::rejected)?;
            // The check bounds the load by the budget.
            (
                certificate.score,
                certificate.load as u32,
                certificate.witness,
            )
        } else {
            let (mut values, mut witness) = (vec![0; priority], vec![0; groups.len()]);
            let cost = surface.query(budget, &mut values, &mut witness);
            (values, cost.map_err(Report::fault)?, witness)
        };
        Ok(SelectAnswer {
            budget,
            values,
            cost,
            choices: witness
                .into_iter()
                .map(|choice| (choice != NO_OPTION).then_some(choice))
                .collect(),
            certificate_checked: check,
        })
    })?;
    Ok(SelectOutput {
        answers,
        transitions_examined: surface.transitions(),
    })
}

#[cfg(test)]
mod tests;
