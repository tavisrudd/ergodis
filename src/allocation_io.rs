//! Shared cold JSON documents of the allocation solvers: assigning jobs
//! under capacities and selecting within a budget, with a report for every
//! mistake and limit, and the older `schedule` document. Serialization stays
//! outside the solvers.

use crate::allocation_surface::{
    room, score_excess, score_shape, Excess, ScoreRetention, ScoreSurface, SurfaceError,
};
use crate::document::{limit, mistakes, over, read, timed_out, Object, UNTIL_FOUND};
use crate::scheduler::WeightedRepairChoice;
use crate::{
    ScheduleLimits, SchedulerError, WeightedParallelRepairResult, WeightedRepairProblem,
    WeightedRepairWorkspace, WeightedSchedulerBackend,
};
use anyhow::{bail, Context, Result};
use ergodis_contract::capacity_selection::{
    Error as SelectionError, Instance, MAX_FAMILIES, MAX_OPTIONS, MAX_PRIORITY, NO_OPTION,
};
use ergodis_report::{memory, Diagnostic, Key, Kind, LimitValue, Report};
use ergodis_sat::outcome::{Refusal, Resource};
use ergodis_verify::capacity_selection::{comparisons, Checked, Claim};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::ops::RangeInclusive;
use std::result::Result as StdResult;
use std::time::{Duration, Instant};

/// Most `choices` entries, budgets times groups, in one selection output.
const MAX_OUTPUT_CHOICES: u64 = 1 << 20;
/// Most comparisons of one selection's check. A certificate of the largest
/// size that can be written needs fewer.
const MAX_COMPARISONS: u64 = 1 << 33;
/// Table updates or comparisons of a selection between two readings of the
/// clock. One slice may have more: a pass of one option over a row of the table,
/// or the reading of a row, which can take tens of milliseconds.
const CLOCK_STRIDE: u64 = 1 << 16;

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
    /// `first-fit` when a plan made by adding demands while they fit, and
    /// perhaps improved, was shown optimal and nothing was searched,
    /// otherwise the recommended backend, `sparse-pareto` or `dense-lattice`.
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

/// Per job, the option that a plan gives it, and the plan's load on each
/// capacity.
type Placed = (Vec<Option<usize>>, Vec<u64>);

/// Checks that `assignment` is a plan for `input`: it gives no job two options
/// and none an option that is not its own, and its loads, added up here from the
/// caller's numbers, fit. `sizes` are the numbers of jobs that agree with what
/// the search counted. It does not check that no other plan has more jobs.
fn placed(
    input: &ScheduleInput,
    assignment: &[WeightedRepairChoice],
    sizes: RangeInclusive<usize>,
) -> StdResult<Placed, Report> {
    let mut choices = vec![None; input.families.len()];
    let mut total_loads = vec![0_u64; input.capacities.len()];
    for choice in assignment {
        let job = choice.demand as usize;
        let options = input.families.get(job).map_or(&[][..], Vec::as_slice);
        // Options with equal loads are the same choice; name the first.
        let option = (options.iter()).position(|loads| **loads == *choice.loads);
        if option.is_none() {
            let reason = format!("a plan with loads that no option of job {job} has");
            return Err(Report::fault(reason));
        }
        if std::mem::replace(&mut choices[job], option).is_some() {
            return Err(Report::fault(format!("a plan with job {job} twice")));
        }
        for (total, &load) in total_loads.iter_mut().zip(&choice.loads) {
            *total += u64::from(load);
        }
    }
    let loads = total_loads.iter().zip(&input.capacities).enumerate();
    for (index, (&total, &capacity)) in loads {
        if total > u64::from(capacity) {
            let reason =
                format!("a plan with a load of {total} where capacity {index} is {capacity}");
            return Err(Report::fault(reason));
        }
    }
    if !sizes.contains(&assignment.len()) {
        let (least, most) = (sizes.start(), sizes.end());
        let counted = match least == most {
            true => format!("{least}"),
            false => format!("{least} to {most}"),
        };
        let size = assignment.len();
        let reason = format!("a plan with {size} assigned where the search counted {counted}");
        return Err(Report::fault(reason));
    }
    Ok((choices, total_loads))
}

/// `answer`, once its plan is shown to be one for `input` whose size is one of
/// `sizes`, with the loads and the unmatched jobs that the check found.
fn checked(
    input: &ScheduleInput,
    answer: WeightedParallelRepairResult,
    sizes: RangeInclusive<usize>,
) -> StdResult<WeightedParallelRepairResult, Report> {
    #[cfg(test)]
    let answer = tests::damaged_answer(answer);
    let (choices, total_loads) = placed(input, &answer.assignment, sizes)?;
    let unmatched = (0..).zip(&choices).filter(|(_, choice)| choice.is_none());
    Ok(WeightedParallelRepairResult {
        unmatched_demands: unmatched.map(|(job, _)| job).collect(),
        total_loads: total_loads.into(),
        ..answer
    })
}

/// The numbers of jobs that the answer of a solve with `workspace` may have.
fn answer_sizes(workspace: &WeightedRepairWorkspace) -> RangeInclusive<usize> {
    match workspace.counted_demands() {
        Some(counted) => counted as usize..=counted as usize,
        None => 0..=usize::MAX,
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
/// stop, `workspace` holds the best plan found. A search may take three quarters of
/// the memory that is available at its start, where the system says how much that is,
/// so that it ends with a plan before the system ends the process.
fn search(
    problem: &WeightedRepairProblem,
    parallel: bool,
    limits: ScheduleLimits,
    workspace: &mut WeightedRepairWorkspace,
) -> StdResult<WeightedParallelRepairResult, SchedulerError> {
    if !problem.first_fit_is_optimal() {
        workspace.limit_memory(available_bytes().map(memory::most_to_take));
    }
    #[cfg(feature = "parallel")]
    if parallel {
        return problem.solve_adaptive_parallel_limited_with_workspace(workspace, limits);
    }
    let _ = parallel;
    problem.solve_adaptive_limited_with_workspace(workspace, limits)
}

fn available_bytes() -> Option<u64> {
    #[cfg(test)]
    if let Some(bytes) = tests::available_bytes() {
        return Some(bytes);
    }
    memory::available_bytes()
}

/// The answer to `problem` without limits, once its plan passes the check of
/// [`schedule`]. The caller's numbers are gone, so the check takes the options
/// and capacities of the compiled problem. A plan that fails is a [`Report`] in
/// the error.
pub fn solve_checked(problem: &WeightedRepairProblem) -> Result<WeightedParallelRepairResult> {
    let workspace = &mut WeightedRepairWorkspace::new();
    let answer = search(problem, false, ScheduleLimits::UNLIMITED, workspace)?;
    let input = ScheduleInput {
        capacities: problem.capacities().to_vec(),
        families: problem.materialize_families(),
        positive_grading: None,
    };
    Ok(checked(&input, answer, answer_sizes(workspace))?)
}

/// Maximize the number of demands assigned an option under the capacities.
/// The outer error is an invalid request; the inner one is the limit that
/// stopped the search. `parallel` needs the `parallel` feature. Browser
/// WebAssembly has no clock, so a timeout there is refused as
/// `timeout-unsupported`. An answer whose plan does not fit is a [`Report`] of
/// a fault in the outer error.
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
    let refusal = |refused, limit| Ok(Err(LimitRefusal { refused, limit }));
    let workspace = &mut WeightedRepairWorkspace::new();
    let answer = match search(&problem, parallel, limits, workspace) {
        Err(SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::Work,
            limit,
        })) => return refusal("max-work", Some(limit)),
        Err(SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::WallTime,
            limit,
        })) => return refusal("timeout", Some(limit)),
        Err(SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::WorkspaceBytes,
            limit,
        })) => return refusal("memory", (limit > 0).then_some(limit)),
        answer => answer.context("failed to solve repair scheduler")?,
    };
    let answer = checked(input, answer, answer_sizes(workspace))?;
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
#[non_exhaustive]
pub struct AssignOutput {
    pub assigned: usize,
    pub all_assigned: bool,
    /// Per job, the index of its chosen option, or none.
    pub choices: Vec<Option<usize>>,
    /// The load placed on each capacity.
    pub total_loads: Vec<u64>,
    /// The work done, in the unit of `max_work`: a count of search steps and
    /// comparisons. It repeats exactly for the same input and options, with any
    /// number of threads. It grows with time, but the time for one unit differs
    /// between problems.
    pub work: u64,
    /// For the best plan of a stopped search, a number of jobs that no plan
    /// passes; see [`crate::StoppedPlan::at_most`]. None for an answer, which
    /// no plan passes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_most: Option<usize>,
}

impl AssignOutput {
    /// The output of `assignment`, once it is shown to be a plan for `input`
    /// whose size is one of `sizes`.
    fn new(
        input: &ScheduleInput,
        assignment: &[WeightedRepairChoice],
        sizes: RangeInclusive<usize>,
        work: u64,
    ) -> StdResult<Self, Report> {
        #[cfg(test)]
        let assignment = &tests::damaged(assignment);
        let (choices, total_loads) = placed(input, assignment, sizes)?;
        Ok(Self {
            assigned: assignment.len(),
            all_assigned: assignment.len() == input.families.len(),
            choices,
            total_loads,
            work,
            at_most: None,
        })
    }
}

/// Why a call gave no answer.
#[derive(Debug)]
pub struct Stop<T> {
    pub report: Report,
    /// What a call that a limit stopped had found by then.
    pub best: Option<Box<T>>,
}

/// Why [`assign_or_best`] gave no answer. `best` is the best plan found, which
/// has fewer than `at_most` jobs; another plan may assign more jobs.
pub type AssignStop = Stop<AssignOutput>;

/// Why [`select_within`] gave no answer. When the timeout stopped the check,
/// `best` has the answers to every budget, none of them marked as checked.
pub type SelectStop = Stop<SelectOutput>;

impl<T> From<Report> for Stop<T> {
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

/// [`assign`], with the best plan found before a limit stopped the search, or before
/// it could not have more memory.
/// Only the number of jobs assigned is optimized, so a stopped search whose
/// best plan has as many jobs as any plan can have, by the bound in its
/// `at_most`, returns that plan as the answer. A plan is returned only if it
/// fits; one that does not is a fault of the solver, reported as `internal`.
pub fn assign_or_best(
    document: &[u8],
    parallel: bool,
    limits: ScheduleLimits,
) -> StdResult<AssignOutput, AssignStop> {
    has_clock(limits.timeout)?;
    let input: AssignInput = read(document, mistakes::Reader::assign)?;
    let input = ScheduleInput {
        capacities: input.capacities,
        families: input.jobs,
        positive_grading: input.positive_grading,
    };
    let walk = mistakes::Reader::assign;
    let jobs = input.families.len();
    // What a limit leaves: the number of jobs the best plan assigns, if any,
    // and the most that any plan can, when that is news.
    let outcome = |best: Option<&AssignOutput>| {
        let noun = if jobs == 1 { "job" } else { "jobs" };
        let assigned = best.map_or(0, |best| best.assigned);
        let most = best.and_then(|best| best.at_most);
        let most = most
            .filter(|&most| most < jobs)
            .map_or_else(String::new, |most| {
                format!(", and no plan assigns more than {most}")
            });
        format!("the best plan found assigns {assigned} of {jobs} {noun}{most}")
    };
    let refused = |error: SchedulerError, best: Option<&AssignOutput>| match error {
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
            let message = format!("stopped at {{option}}, {most}; {}", outcome(best));
            let help = "work on a finished assignment shows how much a similar problem takes";
            limit(
                over("max-work", message).help(help).option("max_work"),
                most,
            )
        }
        SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::WorkspaceBytes,
            limit: bytes,
        }) => {
            let bytes = (bytes > 0).then_some(bytes);
            let stopped = match bytes {
                None => "the system refused the memory that the search needs".to_owned(),
                Some(bytes) => format!(
                    "stopped before the search would use more than {bytes} bytes of memory, \
                     three quarters of what was available"
                ),
            };
            let message = format!("{stopped}; {}", outcome(best));
            let help = "{option} stops a search at the same point on every machine; outside a \
                        browser, more memory for the process helps too";
            let diagnostic = over("memory", message).help(help).option("max_work");
            Report::limit(diagnostic, bytes.map(LimitValue::Count))
        }
        SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::WallTime,
            ..
        }) => {
            let best = format!("; {}", outcome(best));
            timed_out(limits.timeout.unwrap_or_default(), &best, UNTIL_FOUND)
        }
        SchedulerError::TooLarge => {
            let message = "the problem, or the search it needs, is too large for the solver";
            over("problem-size", message).into()
        }
        error => Report::fault(error),
    };
    let problem = compile(&input).map_err(|error| refused(error, None))?;
    let mut workspace = WeightedRepairWorkspace::new();
    match search(&problem, parallel, limits, &mut workspace) {
        Ok(answer) => {
            let sizes = answer_sizes(&workspace);
            Ok(AssignOutput::new(
                &input,
                &answer.assignment,
                sizes,
                answer.work(),
            )?)
        }
        Err(error) => {
            let stopped = workspace.plan_before_stop();
            // Every limit stop leaves a plan.
            debug_assert_eq!(
                stopped.is_some(),
                matches!(error, SchedulerError::Refused(_))
            );
            let least = workspace.counted_demands().unwrap_or(0) as usize;
            let best = stopped.map(|plan| {
                let sizes = least..=plan.at_most;
                AssignOutput::new(&input, &plan.assignment, sizes, plan.work).map(|best| {
                    AssignOutput {
                        at_most: Some(plan.at_most),
                        ..best
                    }
                })
            });
            // A plan that is wrong is not shown, whatever stopped the search.
            match best.transpose()? {
                // The objective is the number of jobs assigned, so a plan
                // with as many as any plan can have is an optimal answer.
                Some(best) if best.at_most == Some(best.assigned) => Ok(AssignOutput {
                    at_most: None,
                    ..best
                }),
                best => Err(AssignStop {
                    report: refused(error, best.as_ref()),
                    best: best.map(Box::new),
                }),
            }
        }
    }
}

/// Refuse a timeout where there is no clock.
fn has_clock(timeout: Option<Duration>) -> StdResult<(), Report> {
    if cfg!(all(target_family = "wasm", target_os = "unknown")) && timeout.is_some() {
        let message = "a timeout needs a clock, and WebAssembly in a browser has none";
        return Err(Diagnostic::new(Kind::Unsupported, "timeout-unsupported", message).into());
    }
    Ok(())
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
    /// Whether the independent verifier accepted a proof of this answer, by
    /// bounds that it checked, at this budget or at a larger requested
    /// budget whose answer still fits this one and so stays the optimum;
    /// false only when the caller asked for no check, or a timeout stopped it.
    pub certificate_checked: bool,
}

impl SelectAnswer {
    /// The answer at `budget` that no check has seen, or `MemoryRefused`.
    fn unproved(
        budget: u32,
        score: &[i64],
        cost: u32,
        witness: &[u32],
    ) -> StdResult<Self, SurfaceError> {
        let mut choices = room(witness.len())?;
        let chosen = witness.iter();
        choices.extend(chosen.map(|&choice| (choice != NO_OPTION).then_some(choice)));
        let mut values = room(score.len())?;
        values.extend(score);
        Ok(Self {
            budget,
            values,
            cost,
            choices,
            certificate_checked: false,
        })
    }
    /// The answer at `budget` that the verifier's `checked` proves: the optimum
    /// at a budget is also the optimum at a smaller one that its cost fits.
    /// Only this function marks an answer as checked, and only the verifier
    /// makes a `Checked`.
    fn proved(budget: u32, checked: Option<&Checked>) -> StdResult<Self, Unanswered> {
        let checked = checked
            .filter(|c| c.load() <= budget.into() && budget <= c.budget())
            .ok_or(Unanswered::Proof(SelectionError::Binding))?;
        let (score, witness) = (checked.score(), checked.witness());
        let answer = Self::unproved(budget, score, checked.load() as u32, witness);
        Ok(Self {
            certificate_checked: true,
            ..answer.map_err(Unanswered::Table)?
        })
    }
}

/// Why a table that was built gave no answers.
#[derive(Debug, PartialEq)]
enum Unanswered {
    Table(SurfaceError),
    Proof(SelectionError),
}

impl From<SurfaceError> for Unanswered {
    fn from(error: SurfaceError) -> Self {
        Self::Table(error)
    }
}

#[derive(Debug, Serialize)]
pub struct SelectOutput {
    /// One answer per requested budget, in request order.
    pub answers: Vec<SelectAnswer>,
    /// Table cells the one build updated, whatever the number of budgets.
    pub transitions_examined: u64,
}

/// The budgets to solve, in descending order, and for each of `budgets` the
/// place of its answer among them: an optimum of cost `l` at one budget is
/// also the optimum at every smaller budget down to `l`, because the
/// selections that fit there are a subset that still contains it.
fn budgets_to_solve(
    budgets: &[u32],
    cost: impl Fn(u32) -> StdResult<u32, SurfaceError>,
) -> StdResult<(Vec<u32>, Vec<usize>), SurfaceError> {
    let mut order = room(budgets.len())?;
    order.extend(0..budgets.len());
    // Sorting in place takes no memory; equal budgets have one answer.
    order.sort_unstable_by_key(|&at: &usize| Reverse(budgets[at]));
    let (mut solved, mut places) = (room(budgets.len())?, blank(budgets.len())?);
    let mut covered = None;
    for at in order {
        if covered.is_none_or(|cost| budgets[at] < cost) {
            solved.push(budgets[at]);
            covered = Some(cost(budgets[at])?);
        }
        places[at] = solved.len() - 1;
    }
    Ok((solved, places))
}

/// A list of `length` zeros, or `MemoryRefused`.
fn blank<T: Clone + Default>(length: usize) -> StdResult<Vec<T>, SurfaceError> {
    let mut list = room(length)?;
    list.resize(length, T::default());
    Ok(list)
}

/// The answer to each request, in order. `answer` makes that of one request;
/// it is called for the last of the solved budgets first, by `places`.
fn in_request_order(
    places: &[usize],
    mut answer: impl FnMut(usize) -> StdResult<SelectAnswer, Unanswered>,
) -> StdResult<Vec<SelectAnswer>, Unanswered> {
    let mut order = room(places.len())?;
    order.extend(0..places.len());
    order.sort_unstable_by_key(|&at: &usize| Reverse(places[at]));
    let mut answers = room(places.len())?;
    for &at in &order {
        answers.push(answer(at)?);
    }
    // Move each answer to its request in place, which takes no memory.
    for i in 0..order.len() {
        while order[i] != i {
            let at = order[i];
            answers.swap(i, at);
            order.swap(i, at);
        }
    }
    Ok(answers)
}

/// Read the answers at `budgets` from the built table of `surface`, and with
/// `check` have the verifier prove them. When `proceed` stops the proof, none
/// is proved, and the second result is true. Every list that grows with the
/// budgets is one that the system can refuse, and is freed when this returns.
fn answers(
    surface: &mut ScoreSurface,
    instance: &Instance,
    budgets: &[u32],
    check: bool,
    mut proceed: impl FnMut(u64) -> bool,
) -> StdResult<(Vec<SelectAnswer>, bool), Unanswered> {
    let (solved, places) = budgets_to_solve(budgets, |budget| surface.load(budget))?;
    let (n, k) = (instance.families(), instance.priority() as usize);
    let mut costs = blank(solved.len())?;
    let mut values = blank(solved.len() * k)?;
    let mut witnesses = blank(solved.len() * n)?;
    surface.answers(
        &solved,
        &mut values,
        &mut costs,
        &mut witnesses,
        &mut proceed,
    )?;
    if check {
        let mut claims = room(solved.len())?;
        claims.extend((0..solved.len()).map(|i| Claim {
            budget: solved[i],
            score: &values[i * k..][..k],
            load: costs[i].into(),
            witness: &witnesses[i * n..][..n],
        }));
        match surface.prove(instance, &claims, &mut proceed) {
            Ok(checked) => {
                let proved = in_request_order(&places, |at| {
                    SelectAnswer::proved(budgets[at], checked.get(places[at]))
                });
                return Ok((proved?, false));
            }
            Err(SelectionError::Stopped) => {}
            Err(error) => return Err(Unanswered::Proof(error)),
        }
    }
    let unproved = in_request_order(&places, |at| {
        let i = places[at];
        // Give back the choices of the answers that are made.
        witnesses.truncate((i + 1) * n);
        witnesses.shrink_to_fit();
        let (score, witness) = (&values[i * k..][..k], &witnesses[i * n..]);
        Ok(SelectAnswer::unproved(
            budgets[at],
            score,
            costs[i],
            witness,
        )?)
    });
    // With a check, only a stop of the proof leads here.
    let stopped = check;
    Ok((unproved?, stopped))
}

/// How to make a selection table smaller without passing the real budget.
const COARSER: &str = "use a coarser unit for the costs and the budget, rounding each cost up \
     and the budget down; the best choice for the rounded costs may differ from the best for the \
     exact ones";

/// What to do when only the proof of an answer is too large.
const UNPROVED: &str = "pass {option} for the same answer without a checked proof";

/// An empty table for `instance` at budgets up to `maximum`.
fn table(instance: &Instance, maximum: u32) -> StdResult<ScoreSurface, Report> {
    let mut retention = ScoreRetention::Witness;
    let mut table = ScoreSurface::new(instance, maximum, retention);
    // Only size leads to checkpoints, never memory that the system refused.
    if matches!(table, Err(SurfaceError::WorkspaceLimit)) {
        retention = ScoreRetention::Checkpoints;
        table = ScoreSurface::new(instance, maximum, retention);
    }
    table.map_err(|error| match score_excess(instance, maximum, retention) {
        Some(excess) => table_limit(instance, maximum, excess),
        None => match (error, score_shape(instance, maximum, retention)) {
            (SurfaceError::MemoryRefused, Ok(shape)) => table_refused(shape.workspace_bytes),
            _ => Report::fault(error),
        },
    })
}

/// The limit that refuses a selection table, with the amounts.
fn table_limit(instance: &Instance, maximum: u32, excess: Excess) -> Report {
    let Excess {
        error,
        needed,
        limit: most,
        unit,
    } = excess;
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
        SurfaceError::WorkspaceLimit => {
            let message =
                format!("the table needs {needed} {unit}, but select uses at most {most}");
            let help = format!(
                "the table grows with the budget and, more slowly, with the number of groups; \
                 {COARSER}"
            );
            limit(over("memory", message).help(help), most)
        }
        error => Report::fault(error),
    }
}

/// The limit that the system set by refusing the memory for a table of
/// `bytes` bytes.
fn table_refused(bytes: usize) -> Report {
    let message = format!("the system refused the memory for the table, which needs {bytes} bytes");
    let help = format!("{COARSER}; outside a browser, more memory for the process helps too");
    Report::limit(over("memory", message).help(help), None)
}

/// The limit that the system set by refusing the memory for the answers, which
/// have `choices` choices in all.
fn answers_refused(choices: u64) -> Report {
    let message =
        format!("the system refused the memory for the answers, which have {choices} choices");
    let help =
        "ask for fewer budgets at once; outside a browser, more memory for the process helps too";
    Report::limit(over("memory", message).help(help), None)
}

/// Refuse a check that needs up to `needed` comparisons when that is too many.
fn within_comparisons(needed: u64) -> StdResult<(), Report> {
    if needed <= MAX_COMPARISONS {
        return Ok(());
    }
    let message = format!(
        "the proof of this answer needs up to {needed} comparisons, but select makes at most {MAX_COMPARISONS}"
    );
    let diagnostic = over("certificate-work", message);
    Err(limit(
        diagnostic.help(UNPROVED).option("check"),
        MAX_COMPARISONS,
    ))
}

/// Why the verifier did not accept the proof: the system refused the memory
/// for it, or the solver is wrong.
fn unproved(error: SelectionError) -> Report {
    if error != SelectionError::Memory {
        return Report::rejected(error);
    }
    let message = "the system refused the memory for the proof of this answer";
    let diagnostic = over("certificate-memory", message);
    Report::limit(diagnostic.help(UNPROVED).option("check"), None)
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
/// With `check`, every answer is proved before it is returned. The table is
/// built a second time, and the verifier checks each of its layers as a bound,
/// and against them each answer read from the first build. A checked answer is
/// reused, without another check, at each smaller requested budget that its
/// cost still fits: the selections that fit there are a subset that contains
/// it, so it stays the optimum. The check takes most of the time, so a request
/// may be refused as `certificate-work` that would be answered without it.
pub fn select(document: &[u8], check: bool) -> StdResult<SelectOutput, Report> {
    select_within(document, check, None).map_err(|stop| stop.report)
}

/// What [`select_while`] had when it was told to stop.
struct Halt {
    /// Whether several budgets were asked.
    several: bool,
    /// The answers, when only their proof was missing.
    unchecked: Option<Box<SelectOutput>>,
}

impl Halt {
    /// The stop of a call that `timeout` ended.
    fn at(self, timeout: Duration) -> SelectStop {
        let (outcome, instead) = match (&self.unchecked, self.several) {
            (None, false) => (", before the answer was found", UNTIL_FOUND),
            (None, true) => (", before the answers were found", UNTIL_FOUND),
            (Some(_), false) => (
                ", before the answer was checked, so it is given unchecked",
                "leave it out to run until the answer is checked, or pass --no-check for the \
                 same answer without a checked proof",
            ),
            (Some(_), true) => (
                ", before the answers were checked, so they are given unchecked",
                "leave it out to run until the answers are checked, or pass --no-check for the \
                 same answers without a checked proof",
            ),
        };
        SelectStop {
            report: timed_out(timeout, outcome, instead),
            best: self.unchecked,
        }
    }
}

/// [`select`], which stops soon after `timeout`. The time counts from the call.
/// The clock is read between slices of the work on the table and of the check,
/// but not while the document is read and the memory reserved. An answer whose
/// check is complete is returned, whatever the clock says then.
pub fn select_within(
    document: &[u8],
    check: bool,
    timeout: Option<Duration>,
) -> StdResult<SelectOutput, SelectStop> {
    has_clock(timeout)?;
    // A time too long to count sets no limit.
    let deadline = timeout.and_then(|timeout| Instant::now().checked_add(timeout));
    let mut left = 0;
    let proceed = |work: u64| {
        if work < left {
            left -= work;
            return true;
        }
        let on = deadline.is_none_or(|deadline| Instant::now() < deadline);
        left = match (on, deadline) {
            (true, Some(_)) => CLOCK_STRIDE,
            (true, None) => u64::MAX,
            (false, _) => 0,
        };
        on
    };
    // Without a timeout nothing stops the call.
    select_while(document, check, proceed)?.map_err(|halt| halt.at(timeout.unwrap_or_default()))
}

/// [`select_within`], which asks `proceed` before each slice of work whether to
/// go on, with its size. The inner error is a stop by `proceed`.
fn select_while(
    document: &[u8],
    check: bool,
    mut proceed: impl FnMut(u64) -> bool,
) -> StdResult<StdResult<SelectOutput, Halt>, Report> {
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
    let mut surface = table(&instance, maximum)?;
    if check {
        let points = surface.shape().cells as u64;
        let budgets = budgets.len() as u64;
        within_comparisons(comparisons(&instance, maximum, points, budgets))?;
    }
    let built = surface.build_while(&mut proceed);
    let transitions_examined = surface.transitions();
    let found = built
        .map_err(Unanswered::Table)
        .and_then(|()| answers(&mut surface, &instance, budgets, check, &mut proceed));
    // A report needs memory too, which the table may have used up.
    drop(surface);
    let several = budgets.len() > 1;
    let (answers, stopped) = match found {
        Ok(found) => found,
        Err(Unanswered::Table(SurfaceError::Stopped)) => {
            let unchecked = None;
            return Ok(Err(Halt { several, unchecked }));
        }
        Err(Unanswered::Table(SurfaceError::MemoryRefused)) => {
            return Err(answers_refused(choices))
        }
        Err(Unanswered::Table(error)) => return Err(Report::fault(error)),
        Err(Unanswered::Proof(error)) => return Err(unproved(error)),
    };
    let output = SelectOutput {
        answers,
        transitions_examined,
    };
    Ok(match stopped {
        false => Ok(output),
        true => Err(Halt {
            several,
            unchecked: Some(Box::new(output)),
        }),
    })
}

#[cfg(test)]
mod tests;
