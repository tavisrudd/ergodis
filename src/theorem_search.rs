//! Deterministic bounded evolution of candidate sufficient conditions.
//!
//! This is a runner-neutral campaign engine, not a solver hot path. The intended
//! live owner is a low-priority campaign-daemon worker; replay binaries may call
//! it offline for deterministic acceptance tests. Candidates are ranked by exact
//! false positives, covered true examples, and declared syntax cost. Long runs
//! can stream trials to bounded evidence storage instead of retaining them.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const SEPARATING_REPLAY_CORE_SNAPSHOT_VERSION: u16 = 1;
pub const DIAGNOSTIC_THEOREM_ARCHIVE_SNAPSHOT_VERSION: u16 = 1;
/// Hard cap for the cold diagnostic archive and its quadratic canonicality check.
///
/// The archive is a small Pareto frontier, not an unbounded observation log.
/// Keeping this bound explicit prevents a hostile snapshot from turning restore
/// into unbounded CPU work or memory residency.
pub const MAX_DIAGNOSTIC_THEOREM_ARCHIVE_POINTS: usize = 4_096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeparabilityBounds {
    pub maximum_rows: usize,
    pub maximum_groups: usize,
    pub maximum_projection_values: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SeparabilityReport {
    pub rows: u32,
    pub positive_rows: u32,
    pub projection_counts: Box<[u32]>,
    pub counterexample_row: Option<u32>,
}

impl SeparabilityReport {
    pub fn separable(&self) -> bool {
        self.counterexample_row.is_none()
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum SeparabilityError {
    #[error("separability bounds must be positive")]
    EmptyBound,
    #[error("separability row matrix or label vector has the wrong shape")]
    Shape,
    #[error("separability field groups must be nonempty, disjoint, and in range")]
    InvalidGroups,
    #[error("separability corpus exceeds its configured bound")]
    TooLarge,
}

/// Test exact factorization of a labelled corpus over disjoint field groups.
///
/// A positive relation is separable precisely when each corpus row is positive
/// iff every grouped projection occurs in some positive row. The first
/// disagreement is retained as a counterexample; no independent group search
/// is justified when one exists.
pub fn probe_structural_separability(
    input_width: usize,
    flat_rows: &[i64],
    labels: &[bool],
    groups: &[&[u16]],
    bounds: SeparabilityBounds,
) -> Result<SeparabilityReport, SeparabilityError> {
    if input_width == 0
        || bounds.maximum_rows == 0
        || bounds.maximum_groups == 0
        || bounds.maximum_projection_values == 0
    {
        return Err(SeparabilityError::EmptyBound);
    }
    if flat_rows.len() % input_width != 0 || flat_rows.len() / input_width != labels.len() {
        return Err(SeparabilityError::Shape);
    }
    let rows = labels.len();
    if rows > bounds.maximum_rows
        || rows > u32::MAX as usize
        || groups.len() > bounds.maximum_groups
    {
        return Err(SeparabilityError::TooLarge);
    }
    let mut seen_fields = vec![false; input_width];
    if groups.is_empty()
        || groups.iter().any(|group| {
            group.is_empty()
                || group.iter().any(|&field| {
                    let field = usize::from(field);
                    field >= input_width || std::mem::replace(&mut seen_fields[field], true)
                })
        })
    {
        return Err(SeparabilityError::InvalidGroups);
    }

    let mut projections = (0..groups.len())
        .map(|_| std::collections::BTreeSet::<Box<[i64]>>::new())
        .collect::<Vec<_>>();
    let maximum_group_width = groups.iter().map(|group| group.len()).max().unwrap();
    let mut scratch = Vec::with_capacity(maximum_group_width);
    let mut projection_values = 0_usize;
    for (row, &positive) in flat_rows.chunks_exact(input_width).zip(labels) {
        if !positive {
            continue;
        }
        for (group, values) in groups.iter().zip(&mut projections) {
            project_row(row, group, &mut scratch);
            if !values.contains(scratch.as_slice()) {
                if projection_values == bounds.maximum_projection_values {
                    return Err(SeparabilityError::TooLarge);
                }
                values.insert(scratch.clone().into_boxed_slice());
                projection_values += 1;
            }
        }
    }
    let mut counterexample_row = None;
    for (row_index, (row, &expected)) in flat_rows.chunks_exact(input_width).zip(labels).enumerate()
    {
        let predicted = groups.iter().zip(&projections).all(|(group, values)| {
            project_row(row, group, &mut scratch);
            values.contains(scratch.as_slice())
        });
        if predicted != expected {
            counterexample_row = Some(row_index as u32);
            break;
        }
    }
    let projection_counts = projections
        .iter()
        .map(|values| values.len() as u32)
        .collect::<Vec<_>>()
        .into_boxed_slice();
    Ok(SeparabilityReport {
        rows: rows as u32,
        positive_rows: labels.iter().filter(|&&label| label).count() as u32,
        projection_counts,
        counterexample_row,
    })
}

fn project_row(row: &[i64], group: &[u16], output: &mut Vec<i64>) {
    output.clear();
    output.extend(group.iter().map(|&field| row[usize::from(field)]));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvolutionConfig {
    pub generations: usize,
    pub beam_width: usize,
    pub max_candidates: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImplicationScore {
    pub examples: u32,
    pub conclusion_true: u32,
    pub covered_true: u32,
    pub false_positives: u32,
    pub complexity: u32,
}

/// Exact census reduction used to rank pruning theorems across shards.
///
/// Ordering should use [`CensusReduction::preferred_cmp`]. The floating-point
/// bit count is deliberately reporting-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CensusReduction {
    initial: u64,
    surviving: u64,
}

impl CensusReduction {
    pub fn new(initial: u64, surviving: u64) -> Result<Self, CensusReductionError> {
        if initial == 0 {
            return Err(CensusReductionError::EmptyCensus);
        }
        if surviving > initial {
            return Err(CensusReductionError::SurvivorOverflow);
        }
        Ok(Self { initial, surviving })
    }

    pub fn initial(self) -> u64 {
        self.initial
    }

    pub fn surviving(self) -> u64 {
        self.surviving
    }

    pub fn pruned(self) -> u64 {
        self.initial - self.surviving
    }

    /// Compare with the stronger reduction first.
    pub fn preferred_cmp(self, other: Self) -> std::cmp::Ordering {
        match (self.surviving, other.surviving) {
            (0, 0) => std::cmp::Ordering::Equal,
            (0, _) => std::cmp::Ordering::Less,
            (_, 0) => std::cmp::Ordering::Greater,
            _ => ((other.initial as u128) * (self.surviving as u128))
                .cmp(&((self.initial as u128) * (other.surviving as u128))),
        }
    }

    pub fn reduction_bits(self) -> f64 {
        if self.surviving == 0 {
            f64::INFINITY
        } else {
            (self.initial as f64).log2() - (self.surviving as f64).log2()
        }
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum CensusReductionError {
    #[error("census must contain at least one candidate")]
    EmptyCensus,
    #[error("surviving census exceeds its initial size")]
    SurvivorOverflow,
}

impl ImplicationScore {
    pub fn sound(self) -> bool {
        self.false_positives == 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateTrial<C> {
    pub generation: u32,
    pub candidate: C,
    pub score: ImplicationScore,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvolutionResult<C> {
    pub trials: Box<[CandidateTrial<C>]>,
    pub best_sound: Option<CandidateTrial<C>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvolutionSummary<C> {
    pub trials: usize,
    pub best_sound: Option<CandidateTrial<C>>,
}

/// One evaluated candidate from the runner-neutral evolution engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RankedCandidateTrial<C, S> {
    pub generation: u32,
    pub candidate: C,
    pub score: S,
}

/// Bounded-memory result from runner-neutral ranked evolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RankedEvolutionSummary<C, S> {
    pub trials: usize,
    pub best_admitted: Option<RankedCandidateTrial<C, S>>,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum EvolutionError {
    #[error("evolution bounds must all be positive")]
    EmptyBound,
    #[error("evolution generation count exceeds u32")]
    GenerationOverflow,
    #[error("evolution driver selected more parents than the beam bound")]
    ParentOverflow,
}

#[derive(Debug, Error)]
pub enum EvolutionRunError<E> {
    #[error(transparent)]
    Evolution(#[from] EvolutionError),
    #[error("candidate evidence sink failed")]
    Sink(E),
}

#[derive(Debug, Error)]
pub enum RankedEvolutionRunError<DriverError, SinkError> {
    #[error(transparent)]
    Evolution(#[from] EvolutionError),
    #[error("evolution driver failed")]
    Driver(DriverError),
    #[error("candidate evidence sink failed")]
    Sink(SinkError),
}

/// Policy hooks for the runner-neutral bounded evolution machine.
///
/// The runner owns generation/candidate bounds, structural deduplication,
/// trial numbering, retained-best admission, and evidence streaming. A driver
/// owns domain evaluation, parent selection, and mutation. This permits a
/// daemon to retain multiple semantic niches without flattening them into one
/// global beam score.
pub trait RankedEvolutionDriver<C, S> {
    type Error;

    fn begin_generation(
        &mut self,
        _generation: u32,
    ) -> Result<std::ops::ControlFlow<()>, Self::Error> {
        Ok(std::ops::ControlFlow::Continue(()))
    }

    fn should_continue(
        &mut self,
        _generation: u32,
        _completed_trials: usize,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }

    fn evaluate(&mut self, generation: u32, candidate: &C) -> Result<S, Self::Error>;

    fn compare_scores(&self, left: &S, right: &S) -> std::cmp::Ordering;

    fn admitted(&self, score: &S) -> bool;

    fn select_parents(
        &mut self,
        generation: u32,
        trials: &mut [RankedCandidateTrial<C, S>],
        beam_width: usize,
        output: &mut Vec<C>,
    ) -> Result<(), Self::Error>;

    fn mutate(
        &mut self,
        generation: u32,
        parent: &C,
        output: &mut Vec<C>,
    ) -> Result<(), Self::Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvolutionSelectionPhase {
    Exploit,
    Reseed,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum QualityDiversityError {
    #[error("quality-diversity phase lengths must be positive")]
    EmptyPhase,
    #[error("quality-diversity phase period overflowed")]
    PeriodOverflow,
}

/// Deterministic PatternBoost-style exploit/reseed cadence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QualityDiversitySchedule {
    exploit_generations: u32,
    reseed_generations: u32,
    period: u32,
}

impl QualityDiversitySchedule {
    pub fn new(
        exploit_generations: u32,
        reseed_generations: u32,
    ) -> Result<Self, QualityDiversityError> {
        if exploit_generations == 0 || reseed_generations == 0 {
            return Err(QualityDiversityError::EmptyPhase);
        }
        let period = exploit_generations
            .checked_add(reseed_generations)
            .ok_or(QualityDiversityError::PeriodOverflow)?;
        Ok(Self {
            exploit_generations,
            reseed_generations,
            period,
        })
    }

    pub fn phase(self, generation: u32) -> EvolutionSelectionPhase {
        if generation % self.period < self.exploit_generations {
            EvolutionSelectionPhase::Exploit
        } else {
            EvolutionSelectionPhase::Reseed
        }
    }

    pub fn exploit_generations(self) -> u32 {
        self.exploit_generations
    }

    pub fn reseed_generations(self) -> u32 {
        self.reseed_generations
    }
}

/// Select a global exploit beam or a deterministic best-per-niche reseed.
pub fn select_quality_diversity_parents<C, S, N, Compare, Niche>(
    generation: u32,
    trials: &mut [RankedCandidateTrial<C, S>],
    beam_width: usize,
    schedule: QualityDiversitySchedule,
    compare_scores: Compare,
    niche: Niche,
    output: &mut Vec<C>,
) where
    C: Clone + Ord,
    N: Ord,
    Compare: Fn(&S, &S) -> std::cmp::Ordering,
    Niche: Fn(&C, &S) -> N,
{
    output.clear();
    let preferred = |left: &RankedCandidateTrial<C, S>, right: &RankedCandidateTrial<C, S>| {
        compare_scores(&left.score, &right.score).then_with(|| left.candidate.cmp(&right.candidate))
    };
    if schedule.phase(generation) == EvolutionSelectionPhase::Exploit {
        trials.sort_unstable_by(preferred);
        output.extend(
            trials
                .iter()
                .take(beam_width)
                .map(|trial| trial.candidate.clone()),
        );
        return;
    }

    let mut niche_winners = std::collections::BTreeMap::<N, usize>::new();
    for (index, trial) in trials.iter().enumerate() {
        let descriptor = niche(&trial.candidate, &trial.score);
        match niche_winners.entry(descriptor) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(index);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                if preferred(trial, &trials[*entry.get()]).is_lt() {
                    entry.insert(index);
                }
            }
        }
    }
    let mut winners = niche_winners.into_values().collect::<Vec<_>>();
    winners.sort_unstable_by(|&left, &right| preferred(&trials[left], &trials[right]));
    let mut selected = vec![false; trials.len()];
    for index in winners.into_iter().take(beam_width) {
        selected[index] = true;
        output.push(trials[index].candidate.clone());
    }
    if output.len() < beam_width {
        let mut remainder = selected
            .iter()
            .enumerate()
            .filter_map(|(index, &selected)| (!selected).then_some(index))
            .collect::<Vec<_>>();
        remainder.sort_unstable_by(|&left, &right| preferred(&trials[left], &trials[right]));
        output.extend(
            remainder
                .into_iter()
                .take(beam_width - output.len())
                .map(|index| trials[index].candidate.clone()),
        );
    }
}

/// Drive bounded evolution with domain-specific generation selection.
pub fn drive_ranked_evolution_streaming<C, S, Driver, Sink, SinkError>(
    seeds: impl IntoIterator<Item = C>,
    config: EvolutionConfig,
    driver: &mut Driver,
    mut sink: Sink,
) -> Result<RankedEvolutionSummary<C, S>, RankedEvolutionRunError<Driver::Error, SinkError>>
where
    C: Clone + Ord,
    S: Clone,
    Driver: RankedEvolutionDriver<C, S>,
    Sink: FnMut(&RankedCandidateTrial<C, S>) -> Result<(), SinkError>,
{
    if config.generations == 0 || config.beam_width == 0 || config.max_candidates == 0 {
        return Err(EvolutionError::EmptyBound.into());
    }
    if config.generations > u32::MAX as usize {
        return Err(EvolutionError::GenerationOverflow.into());
    }
    let mut seen = BTreeSet::new();
    let mut current = seeds.into_iter().collect::<Vec<_>>();
    let mut trial_count = 0_usize;
    let mut best_admitted: Option<RankedCandidateTrial<C, S>> = None;
    let mut parents = Vec::with_capacity(config.beam_width);
    let mut mutations = Vec::new();

    'generations: for generation in 0..config.generations {
        let generation = generation as u32;
        if driver
            .begin_generation(generation)
            .map_err(RankedEvolutionRunError::Driver)?
            .is_break()
        {
            break;
        }
        current.sort_unstable();
        current.dedup();
        let mut ranked = Vec::new();
        for candidate in current.drain(..) {
            if trial_count == config.max_candidates
                || !driver
                    .should_continue(generation, trial_count)
                    .map_err(RankedEvolutionRunError::Driver)?
            {
                break 'generations;
            }
            if !seen.insert(candidate.clone()) {
                continue;
            }
            let trial = RankedCandidateTrial {
                generation,
                score: driver
                    .evaluate(generation, &candidate)
                    .map_err(RankedEvolutionRunError::Driver)?,
                candidate,
            };
            if driver.admitted(&trial.score)
                && best_admitted.as_ref().is_none_or(|best| {
                    driver
                        .compare_scores(&trial.score, &best.score)
                        .then_with(|| trial.candidate.cmp(&best.candidate))
                        .is_lt()
                })
            {
                best_admitted = Some(trial.clone());
            }
            sink(&trial).map_err(RankedEvolutionRunError::Sink)?;
            ranked.push(trial);
            trial_count += 1;
        }
        if trial_count == config.max_candidates || generation as usize + 1 == config.generations {
            break;
        }
        parents.clear();
        driver
            .select_parents(generation, &mut ranked, config.beam_width, &mut parents)
            .map_err(RankedEvolutionRunError::Driver)?;
        if parents.len() > config.beam_width {
            return Err(EvolutionError::ParentOverflow.into());
        }
        for parent in &parents {
            mutations.clear();
            driver
                .mutate(generation, parent, &mut mutations)
                .map_err(RankedEvolutionRunError::Driver)?;
            current.extend(
                mutations
                    .drain(..)
                    .filter(|candidate| !seen.contains(candidate)),
            );
        }
    }
    Ok(RankedEvolutionSummary {
        trials: trial_count,
        best_admitted,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecisionListConfig {
    pub maximum_rules: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionListRule<C> {
    pub candidate: C,
    pub newly_covered: u32,
    pub complexity: u32,
}

/// A cascade of independently sound sufficient conditions.
///
/// Rules may overlap syntactically, but `newly_covered` counts only examples
/// not matched by an earlier rule. The effective branches of the cascade are
/// therefore disjoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundDecisionList<C> {
    pub rules: Box<[DecisionListRule<C>]>,
    pub examples: u32,
    pub conclusion_true: u32,
    pub covered_true: u32,
}

impl<C> SoundDecisionList<C> {
    pub fn complete(&self) -> bool {
        self.covered_true == self.conclusion_true
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum DecisionListError {
    #[error("decision-list rule bound must be positive")]
    EmptyBound,
    #[error("decision-list example census exceeds u32")]
    TooManyExamples,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundTheoremPoint<C> {
    pub candidate: C,
    pub covered_true: u64,
    pub evaluation_cost: u32,
    coverage: Box<[u64]>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
/// Exact semantic identities required to reuse a diagnostic theorem frontier.
pub struct DiagnosticTheoremArchiveBinding {
    pub presentation_blake3: [u8; 32],
    pub feature_dag_blake3: [u8; 32],
    pub output_class_blake3: [u8; 32],
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
/// Cold, portable representation of one diagnostic Pareto point.
pub struct DiagnosticTheoremPointSnapshot<C> {
    pub candidate: C,
    pub evaluation_cost: u32,
    pub coverage: Box<[u64]>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
/// Portable diagnostic state with no proof or pruning authority.
///
/// Callers must impose a byte limit before deserializing untrusted storage.
pub struct DiagnosticTheoremArchiveSnapshot<C> {
    pub version: u16,
    pub proof_authority: bool,
    pub binding: DiagnosticTheoremArchiveBinding,
    pub rows: u32,
    pub maximum_points: u32,
    pub conclusion: Box<[u64]>,
    pub points: Box<[DiagnosticTheoremPointSnapshot<C>]>,
}

impl<C> SoundTheoremPoint<C> {
    pub fn coverage(&self) -> &[u64] {
        &self.coverage
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TheoremArchiveAdmission {
    Inserted { removed: usize, novel_rows: u64 },
    RejectedUnsound { false_positives: u64 },
    RejectedDominated,
    RejectedNoNovelCoverage,
    RejectedCapacity,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum TheoremArchiveError {
    #[error("theorem archive bounds must be positive")]
    EmptyBound,
    #[error("theorem archive bitmap has the wrong width")]
    BitmapWidth,
    #[error("theorem archive bitmap sets bits beyond the row domain")]
    BitmapTail,
    #[error("theorem archive candidate identity has conflicting semantics")]
    IdentityConflict,
    #[error("diagnostic theorem archive snapshot version is unsupported")]
    SnapshotVersion,
    #[error("diagnostic theorem archive snapshot binding does not match")]
    SnapshotBinding,
    #[error("diagnostic theorem archive snapshot bounds do not match")]
    SnapshotBounds,
    #[error("diagnostic theorem archive snapshot is not canonical")]
    NonCanonicalSnapshot,
    #[error("diagnostic theorem archive snapshot claims proof authority")]
    InvalidProofAuthority,
}

/// Bounded exact archive of sound pruning theorems.
///
/// Coverage is stored as one bit per corpus row. Dominance requires coverage
/// set inclusion and no greater evaluation cost, rather than comparing counts
/// alone. This preserves complementary rules. Dalmatian admission requires a
/// previously uncovered positive unless the new rule replaces dominated
/// archive points.
pub struct SoundTheoremArchive<C> {
    rows: usize,
    maximum_points: usize,
    conclusion: Box<[u64]>,
    covered_union: Box<[u64]>,
    points: Vec<SoundTheoremPoint<C>>,
}

impl<C: Clone + Ord> SoundTheoremArchive<C> {
    pub fn new(
        rows: usize,
        conclusion: &[u64],
        maximum_points: usize,
    ) -> Result<Self, TheoremArchiveError> {
        if rows == 0 || maximum_points == 0 {
            return Err(TheoremArchiveError::EmptyBound);
        }
        validate_archive_bitmap(rows, conclusion)?;
        Ok(Self {
            rows,
            maximum_points,
            conclusion: conclusion.into(),
            covered_union: vec![0_u64; conclusion.len()].into_boxed_slice(),
            points: Vec::with_capacity(maximum_points),
        })
    }

    pub fn points(&self) -> &[SoundTheoremPoint<C>] {
        &self.points
    }

    pub fn covered_union(&self) -> &[u64] {
        &self.covered_union
    }

    pub fn diagnostic_snapshot(
        &self,
        binding: DiagnosticTheoremArchiveBinding,
    ) -> Result<DiagnosticTheoremArchiveSnapshot<C>, TheoremArchiveError> {
        let rows = u32::try_from(self.rows).map_err(|_| TheoremArchiveError::SnapshotBounds)?;
        let maximum_points =
            u32::try_from(self.maximum_points).map_err(|_| TheoremArchiveError::SnapshotBounds)?;
        if self.maximum_points > MAX_DIAGNOSTIC_THEOREM_ARCHIVE_POINTS {
            return Err(TheoremArchiveError::SnapshotBounds);
        }
        Ok(DiagnosticTheoremArchiveSnapshot {
            version: DIAGNOSTIC_THEOREM_ARCHIVE_SNAPSHOT_VERSION,
            proof_authority: false,
            binding,
            rows,
            maximum_points,
            conclusion: self.conclusion.clone(),
            points: self
                .points
                .iter()
                .map(|point| DiagnosticTheoremPointSnapshot {
                    candidate: point.candidate.clone(),
                    evaluation_cost: point.evaluation_cost,
                    coverage: point.coverage.clone(),
                })
                .collect(),
        })
    }

    pub fn restore_diagnostic(
        snapshot: DiagnosticTheoremArchiveSnapshot<C>,
        expected_binding: DiagnosticTheoremArchiveBinding,
        configured_maximum_points: usize,
    ) -> Result<Self, TheoremArchiveError> {
        if snapshot.version != DIAGNOSTIC_THEOREM_ARCHIVE_SNAPSHOT_VERSION {
            return Err(TheoremArchiveError::SnapshotVersion);
        }
        if snapshot.proof_authority {
            return Err(TheoremArchiveError::InvalidProofAuthority);
        }
        if snapshot.binding != expected_binding {
            return Err(TheoremArchiveError::SnapshotBinding);
        }
        if configured_maximum_points == 0
            || configured_maximum_points > MAX_DIAGNOSTIC_THEOREM_ARCHIVE_POINTS
            || snapshot.maximum_points as usize != configured_maximum_points
            || snapshot.points.len() > configured_maximum_points
        {
            return Err(TheoremArchiveError::SnapshotBounds);
        }
        let rows = snapshot.rows as usize;
        validate_archive_bitmap(rows, &snapshot.conclusion)?;
        if rows == 0 {
            return Err(TheoremArchiveError::SnapshotBounds);
        }
        let mut previous: Option<&C> = None;
        for point in &snapshot.points {
            if previous.is_some_and(|candidate| candidate >= &point.candidate) {
                return Err(TheoremArchiveError::NonCanonicalSnapshot);
            }
            previous = Some(&point.candidate);
            validate_archive_bitmap(rows, &point.coverage)?;
            if point.coverage.iter().all(|&word| word == 0)
                || point
                    .coverage
                    .iter()
                    .zip(&snapshot.conclusion)
                    .any(|(&coverage, &conclusion)| coverage & !conclusion != 0)
            {
                return Err(TheoremArchiveError::NonCanonicalSnapshot);
            }
        }
        for (index, left) in snapshot.points.iter().enumerate() {
            if snapshot
                .points
                .iter()
                .enumerate()
                .any(|(other_index, right)| {
                    index != other_index
                        && coverage_superset(&left.coverage, &right.coverage)
                        && (left.evaluation_cost < right.evaluation_cost
                            || (left.evaluation_cost == right.evaluation_cost
                                && left.candidate <= right.candidate))
                })
            {
                return Err(TheoremArchiveError::NonCanonicalSnapshot);
            }
        }
        let mut covered_union = vec![0_u64; snapshot.conclusion.len()].into_boxed_slice();
        let mut points = Vec::with_capacity(configured_maximum_points);
        for point in snapshot.points {
            for (covered, &word) in covered_union.iter_mut().zip(&point.coverage) {
                *covered |= word;
            }
            points.push(SoundTheoremPoint {
                candidate: point.candidate,
                covered_true: point
                    .coverage
                    .iter()
                    .map(|word| u64::from(word.count_ones()))
                    .sum(),
                evaluation_cost: point.evaluation_cost,
                coverage: point.coverage,
            });
        }
        Ok(Self {
            rows,
            maximum_points: configured_maximum_points,
            conclusion: snapshot.conclusion,
            covered_union,
            points,
        })
    }

    pub fn admit(
        &mut self,
        candidate: C,
        coverage: &[u64],
        evaluation_cost: u32,
    ) -> Result<TheoremArchiveAdmission, TheoremArchiveError> {
        validate_archive_bitmap(self.rows, coverage)?;
        if let Some(point) = self
            .points
            .iter()
            .find(|point| point.candidate == candidate)
        {
            if point.evaluation_cost == evaluation_cost && point.coverage() == coverage {
                return Ok(TheoremArchiveAdmission::RejectedDominated);
            }
            return Err(TheoremArchiveError::IdentityConflict);
        }
        let false_positives = coverage
            .iter()
            .zip(&self.conclusion)
            .map(|(&coverage, &conclusion)| u64::from((coverage & !conclusion).count_ones()))
            .sum();
        if false_positives != 0 {
            return Ok(TheoremArchiveAdmission::RejectedUnsound { false_positives });
        }
        if self.points.iter().any(|point| {
            coverage_superset(point.coverage(), coverage)
                && (point.evaluation_cost < evaluation_cost
                    || (point.evaluation_cost == evaluation_cost && point.candidate <= candidate))
        }) {
            return Ok(TheoremArchiveAdmission::RejectedDominated);
        }
        let novel_rows = coverage
            .iter()
            .zip(&self.covered_union)
            .map(|(&coverage, &covered)| u64::from((coverage & !covered).count_ones()))
            .sum();
        let removed = self
            .points
            .iter()
            .filter(|point| {
                coverage_superset(coverage, point.coverage())
                    && (evaluation_cost < point.evaluation_cost
                        || (evaluation_cost == point.evaluation_cost
                            && candidate < point.candidate))
            })
            .count();
        if novel_rows == 0 && removed == 0 {
            return Ok(TheoremArchiveAdmission::RejectedNoNovelCoverage);
        }
        if self.points.len() - removed + 1 > self.maximum_points {
            return Ok(TheoremArchiveAdmission::RejectedCapacity);
        }
        self.points.retain(|point| {
            !(coverage_superset(coverage, point.coverage())
                && (evaluation_cost < point.evaluation_cost
                    || (evaluation_cost == point.evaluation_cost && candidate < point.candidate)))
        });
        let covered_true = coverage
            .iter()
            .map(|word| u64::from(word.count_ones()))
            .sum();
        self.points.push(SoundTheoremPoint {
            candidate,
            covered_true,
            evaluation_cost,
            coverage: coverage.into(),
        });
        self.points
            .sort_unstable_by(|left, right| left.candidate.cmp(&right.candidate));
        self.covered_union.fill(0);
        for point in &self.points {
            for (covered, &word) in self.covered_union.iter_mut().zip(point.coverage()) {
                *covered |= word;
            }
        }
        Ok(TheoremArchiveAdmission::Inserted {
            removed,
            novel_rows,
        })
    }

    /// Admit `antecedent && condition` as a class-restricted theorem.
    ///
    /// The candidate key must carry the antecedent identity for replay. The
    /// aggregate evaluation cost should include both predicates.
    pub fn admit_restricted(
        &mut self,
        candidate: C,
        antecedent: &[u64],
        condition: &[u64],
        evaluation_cost: u32,
    ) -> Result<TheoremArchiveAdmission, TheoremArchiveError> {
        validate_archive_bitmap(self.rows, antecedent)?;
        validate_archive_bitmap(self.rows, condition)?;
        let coverage = antecedent
            .iter()
            .zip(condition)
            .map(|(&antecedent, &condition)| antecedent & condition)
            .collect::<Vec<_>>();
        self.admit(candidate, &coverage, evaluation_cost)
    }
}

fn validate_archive_bitmap(rows: usize, bitmap: &[u64]) -> Result<(), TheoremArchiveError> {
    if bitmap.len() != rows.div_ceil(64) {
        return Err(TheoremArchiveError::BitmapWidth);
    }
    if rows % 64 != 0
        && bitmap
            .last()
            .is_some_and(|&word| word & !((1_u64 << (rows % 64)) - 1) != 0)
    {
        return Err(TheoremArchiveError::BitmapTail);
    }
    Ok(())
}

fn coverage_superset(left: &[u64], right: &[u64]) -> bool {
    left.iter()
        .zip(right)
        .all(|(&left, &right)| left & right == right)
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum FailureCoreKind {
    Unsound,
    Incomplete,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FailureCore<K> {
    pub key: K,
    pub kind: FailureCoreKind,
    coverage: Box<[u64]>,
}

impl<K> FailureCore<K> {
    pub fn coverage(&self) -> &[u64] {
        &self.coverage
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FailureCoreAdmission {
    Inserted {
        inserted: usize,
        removed: usize,
        false_positives: u64,
        false_negatives: u64,
    },
    RejectedNoFailure,
    RejectedRedundant {
        false_positives: u64,
        false_negatives: u64,
    },
    RejectedCapacity,
}

/// Bounded antichain of exact corpus failures.
///
/// Keys should be canonical plan-normal-form hashes. Coverage inclusion is the
/// checked weakening order: a generalization of an unsound core still covers
/// its false positive, while a specialization of an incomplete core still
/// misses its false negative. The bank contracts proposal space only; it does
/// not grant proof authority to a retained theorem.
pub struct FailureCoreBank<K> {
    rows: usize,
    maximum_cores: usize,
    conclusion: Box<[u64]>,
    cores: Vec<FailureCore<K>>,
}

impl<K: Clone + Ord> FailureCoreBank<K> {
    pub fn new(
        rows: usize,
        conclusion: &[u64],
        maximum_cores: usize,
    ) -> Result<Self, TheoremArchiveError> {
        if rows == 0 || maximum_cores == 0 {
            return Err(TheoremArchiveError::EmptyBound);
        }
        validate_archive_bitmap(rows, conclusion)?;
        Ok(Self {
            rows,
            maximum_cores,
            conclusion: conclusion.into(),
            cores: Vec::with_capacity(maximum_cores),
        })
    }

    pub fn cores(&self) -> &[FailureCore<K>] {
        &self.cores
    }

    pub fn blocking_core(
        &self,
        proposal_coverage: &[u64],
    ) -> Result<Option<&FailureCore<K>>, TheoremArchiveError> {
        validate_archive_bitmap(self.rows, proposal_coverage)?;
        Ok(self.cores.iter().find(|core| match core.kind {
            FailureCoreKind::Unsound => coverage_superset(proposal_coverage, core.coverage()),
            FailureCoreKind::Incomplete => coverage_superset(core.coverage(), proposal_coverage),
        }))
    }

    pub fn admit_failure(
        &mut self,
        key: K,
        coverage: &[u64],
    ) -> Result<FailureCoreAdmission, TheoremArchiveError> {
        validate_archive_bitmap(self.rows, coverage)?;
        let false_positives = coverage
            .iter()
            .zip(&self.conclusion)
            .map(|(&coverage, &conclusion)| u64::from((coverage & !conclusion).count_ones()))
            .sum();
        let false_negatives = coverage
            .iter()
            .zip(&self.conclusion)
            .map(|(&coverage, &conclusion)| u64::from((conclusion & !coverage).count_ones()))
            .sum();
        let mut kinds = [None, None];
        if false_positives != 0 {
            kinds[0] = Some(FailureCoreKind::Unsound);
        }
        if false_negatives != 0 {
            kinds[1] = Some(FailureCoreKind::Incomplete);
        }
        if kinds.iter().all(Option::is_none) {
            return Ok(FailureCoreAdmission::RejectedNoFailure);
        }

        let mut inserted = 0_usize;
        let mut removed = 0_usize;
        for kind in kinds.into_iter().flatten() {
            let redundant = self.cores.iter().any(|core| {
                core.kind == kind && core_subsumes_candidate(core, kind, &key, coverage)
            });
            if !redundant {
                inserted += 1;
                removed += self
                    .cores
                    .iter()
                    .filter(|core| {
                        core.kind == kind && candidate_subsumes_core(kind, &key, coverage, core)
                    })
                    .count();
            }
        }
        if inserted == 0 {
            return Ok(FailureCoreAdmission::RejectedRedundant {
                false_positives,
                false_negatives,
            });
        }
        if self.cores.len() - removed + inserted > self.maximum_cores {
            return Ok(FailureCoreAdmission::RejectedCapacity);
        }
        for kind in kinds.into_iter().flatten() {
            if self.cores.iter().any(|core| {
                core.kind == kind && core_subsumes_candidate(core, kind, &key, coverage)
            }) {
                continue;
            }
            self.cores.retain(|core| {
                core.kind != kind || !candidate_subsumes_core(kind, &key, coverage, core)
            });
            self.cores.push(FailureCore {
                key: key.clone(),
                kind,
                coverage: coverage.into(),
            });
        }
        self.cores.sort_unstable_by(|left, right| {
            left.kind.cmp(&right.kind).then(left.key.cmp(&right.key))
        });
        Ok(FailureCoreAdmission::Inserted {
            inserted,
            removed,
            false_positives,
            false_negatives,
        })
    }
}

fn core_subsumes_candidate<K: Ord>(
    core: &FailureCore<K>,
    kind: FailureCoreKind,
    key: &K,
    coverage: &[u64],
) -> bool {
    let inclusion = match kind {
        FailureCoreKind::Unsound => coverage_superset(coverage, core.coverage()),
        FailureCoreKind::Incomplete => coverage_superset(core.coverage(), coverage),
    };
    inclusion && (core.coverage() != coverage || &core.key <= key)
}

fn candidate_subsumes_core<K: Ord>(
    kind: FailureCoreKind,
    key: &K,
    coverage: &[u64],
    core: &FailureCore<K>,
) -> bool {
    let inclusion = match kind {
        FailureCoreKind::Unsound => coverage_superset(core.coverage(), coverage),
        FailureCoreKind::Incomplete => coverage_superset(coverage, core.coverage()),
    };
    inclusion && (core.coverage() != coverage || key < &core.key)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReplayRowCount {
    pub row: u32,
    pub failures: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SeparatingReplayCoreSnapshot {
    pub version: u16,
    pub row_count: u32,
    pub maximum_rows: u32,
    pub failure_counts: Box<[ReplayRowCount]>,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum SeparatingReplayCoreError {
    #[error("separating replay-core bounds must be positive")]
    EmptyBound,
    #[error("separating replay corpus exceeds u32 row IDs")]
    TooManyRows,
    #[error("separating replay row is out of range")]
    RowOutOfRange,
    #[error("separating replay failure counter overflowed")]
    CounterOverflow,
    #[error("separating replay examples have the wrong width")]
    ExampleWidth,
    #[error("unsupported separating replay-core snapshot version")]
    SnapshotVersion,
    #[error("separating replay-core snapshot is not canonical")]
    NonCanonicalSnapshot,
}

/// Persistent bounded front of repeatedly violated corpus rows.
///
/// The front is evaluated hardest-first. A mismatch is a conclusive rejection;
/// a pass only permits the mandatory full-corpus replay and never grants
/// theorem authority.
pub struct SeparatingReplayCore {
    row_count: usize,
    maximum_rows: usize,
    failure_counts: Box<[u32]>,
    rows: Vec<u32>,
}

impl SeparatingReplayCore {
    pub fn new(row_count: usize, maximum_rows: usize) -> Result<Self, SeparatingReplayCoreError> {
        if row_count == 0 || maximum_rows == 0 {
            return Err(SeparatingReplayCoreError::EmptyBound);
        }
        if row_count > u32::MAX as usize {
            return Err(SeparatingReplayCoreError::TooManyRows);
        }
        let maximum_rows = maximum_rows.min(row_count);
        Ok(Self {
            row_count,
            maximum_rows,
            failure_counts: vec![0_u32; row_count].into_boxed_slice(),
            rows: Vec::with_capacity(maximum_rows.min(row_count)),
        })
    }

    pub fn rows(&self) -> &[u32] {
        &self.rows
    }

    pub fn failure_count(&self, row: u32) -> Option<u32> {
        self.failure_counts.get(row as usize).copied()
    }

    pub fn observe_failure(&mut self, row: u32) -> Result<(), SeparatingReplayCoreError> {
        let count = self
            .failure_counts
            .get_mut(row as usize)
            .ok_or(SeparatingReplayCoreError::RowOutOfRange)?;
        *count = count
            .checked_add(1)
            .ok_or(SeparatingReplayCoreError::CounterOverflow)?;
        if self.rows.contains(&row) {
            sort_replay_rows(&mut self.rows, &self.failure_counts);
        } else if self.rows.len() < self.maximum_rows {
            self.rows.push(row);
            sort_replay_rows(&mut self.rows, &self.failure_counts);
        } else if replay_row_cmp(row, *self.rows.last().unwrap(), &self.failure_counts).is_lt() {
            *self.rows.last_mut().unwrap() = row;
            sort_replay_rows(&mut self.rows, &self.failure_counts);
        }
        Ok(())
    }

    pub fn first_mismatch<C, E, Predict, Expected>(
        &self,
        candidate: &C,
        examples: &[E],
        predict: Predict,
        expected: Expected,
    ) -> Result<Option<u32>, SeparatingReplayCoreError>
    where
        Predict: Fn(&C, &E) -> bool,
        Expected: Fn(&E) -> bool,
    {
        if examples.len() != self.row_count {
            return Err(SeparatingReplayCoreError::ExampleWidth);
        }
        Ok(self.rows.iter().copied().find(|&row| {
            let example = &examples[row as usize];
            predict(candidate, example) != expected(example)
        }))
    }

    pub fn snapshot(&self) -> SeparatingReplayCoreSnapshot {
        let failure_counts = self
            .failure_counts
            .iter()
            .enumerate()
            .filter(|(_, failures)| **failures != 0)
            .map(|(row, &failures)| ReplayRowCount {
                row: row as u32,
                failures,
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();
        SeparatingReplayCoreSnapshot {
            version: SEPARATING_REPLAY_CORE_SNAPSHOT_VERSION,
            row_count: self.row_count as u32,
            maximum_rows: self.maximum_rows as u32,
            failure_counts,
        }
    }

    pub fn from_snapshot(
        snapshot: &SeparatingReplayCoreSnapshot,
    ) -> Result<Self, SeparatingReplayCoreError> {
        if snapshot.version != SEPARATING_REPLAY_CORE_SNAPSHOT_VERSION {
            return Err(SeparatingReplayCoreError::SnapshotVersion);
        }
        let mut core = Self::new(snapshot.row_count as usize, snapshot.maximum_rows as usize)?;
        let mut previous = None;
        for entry in snapshot.failure_counts.iter().copied() {
            if entry.failures == 0
                || entry.row >= snapshot.row_count
                || previous.is_some_and(|previous| entry.row <= previous)
            {
                return Err(SeparatingReplayCoreError::NonCanonicalSnapshot);
            }
            core.failure_counts[entry.row as usize] = entry.failures;
            previous = Some(entry.row);
        }
        for entry in snapshot.failure_counts.iter() {
            if core.rows.len() < core.maximum_rows {
                core.rows.push(entry.row);
                sort_replay_rows(&mut core.rows, &core.failure_counts);
            } else if replay_row_cmp(entry.row, *core.rows.last().unwrap(), &core.failure_counts)
                .is_lt()
            {
                *core.rows.last_mut().unwrap() = entry.row;
                sort_replay_rows(&mut core.rows, &core.failure_counts);
            }
        }
        Ok(core)
    }
}

fn sort_replay_rows(rows: &mut [u32], failure_counts: &[u32]) {
    rows.sort_unstable_by(|&left, &right| replay_row_cmp(left, right, failure_counts));
}

fn replay_row_cmp(left: u32, right: u32, failure_counts: &[u32]) -> std::cmp::Ordering {
    failure_counts[right as usize]
        .cmp(&failure_counts[left as usize])
        .then_with(|| left.cmp(&right))
}

/// Greedily assemble a deterministic cascade from independently sound rules.
///
/// Candidate soundness is replayed against every example instead of trusted
/// from prior evolution metadata. Each round chooses the rule covering the
/// most previously uncovered true examples, then the lowest declared
/// complexity and structural candidate order. Rules with any false positive
/// are excluded, so every prefix and the final disjunction are sound.
pub fn assemble_sound_decision_list<C, E, Covers, Conclusion, Complexity>(
    candidates: impl IntoIterator<Item = C>,
    examples: &[E],
    config: DecisionListConfig,
    covers: Covers,
    conclusion: Conclusion,
    complexity: Complexity,
) -> Result<SoundDecisionList<C>, DecisionListError>
where
    C: Clone + Ord,
    Covers: Fn(&C, &E) -> bool,
    Conclusion: Fn(&E) -> bool,
    Complexity: Fn(&C) -> u32,
{
    if config.maximum_rules == 0 {
        return Err(DecisionListError::EmptyBound);
    }
    let example_count =
        u32::try_from(examples.len()).map_err(|_| DecisionListError::TooManyExamples)?;
    let labels = examples.iter().map(&conclusion).collect::<Vec<_>>();
    let conclusion_true = u32::try_from(labels.iter().filter(|&&label| label).count())
        .map_err(|_| DecisionListError::TooManyExamples)?;
    let mut candidates = candidates.into_iter().collect::<Vec<_>>();
    candidates.sort_unstable();
    candidates.dedup();
    let mut covered = vec![false; examples.len()];
    let mut rules = Vec::with_capacity(config.maximum_rules.min(candidates.len()));

    while rules.len() < config.maximum_rules {
        let mut best: Option<(usize, u32, u32)> = None;
        for (index, candidate) in candidates.iter().enumerate() {
            let mut newly_covered = 0_u32;
            let mut sound = true;
            for ((example, &label), &already_covered) in examples.iter().zip(&labels).zip(&covered)
            {
                if covers(candidate, example) {
                    if !label {
                        sound = false;
                        break;
                    }
                    newly_covered += u32::from(!already_covered);
                }
            }
            if !sound || newly_covered == 0 {
                continue;
            }
            let candidate_complexity = complexity(candidate);
            if best
                .as_ref()
                .is_none_or(|&(best_index, best_gain, best_complexity)| {
                    newly_covered
                        .cmp(&best_gain)
                        .reverse()
                        .then_with(|| candidate_complexity.cmp(&best_complexity))
                        .then_with(|| candidate.cmp(&candidates[best_index]))
                        .is_lt()
                })
            {
                best = Some((index, newly_covered, candidate_complexity));
            }
        }
        let Some((index, newly_covered, candidate_complexity)) = best else {
            break;
        };
        let candidate = candidates.remove(index);
        for ((example, &label), covered) in examples.iter().zip(&labels).zip(&mut covered) {
            *covered |= label && covers(&candidate, example);
        }
        rules.push(DecisionListRule {
            candidate,
            newly_covered,
            complexity: candidate_complexity,
        });
        if rules.iter().map(|rule| rule.newly_covered).sum::<u32>() == conclusion_true {
            break;
        }
    }
    let covered_true = rules.iter().map(|rule| rule.newly_covered).sum();
    Ok(SoundDecisionList {
        rules: rules.into_boxed_slice(),
        examples: example_count,
        conclusion_true,
        covered_true,
    })
}

/// Closure adapter for the default globally ranked beam policy.
struct ClosureEvolutionDriver<C, S, Mutate, Evaluate, Compare, Admitted> {
    mutate: Mutate,
    evaluate: Evaluate,
    compare_scores: Compare,
    admitted: Admitted,
    marker: std::marker::PhantomData<fn(C) -> S>,
}

impl<C, S, Mutate, Evaluate, Compare, Admitted> RankedEvolutionDriver<C, S>
    for ClosureEvolutionDriver<C, S, Mutate, Evaluate, Compare, Admitted>
where
    C: Clone + Ord,
    Mutate: Fn(&C, &mut Vec<C>),
    Evaluate: Fn(&C) -> S,
    Compare: Fn(&S, &S) -> std::cmp::Ordering,
    Admitted: Fn(&S) -> bool,
{
    type Error = std::convert::Infallible;

    fn evaluate(&mut self, _generation: u32, candidate: &C) -> Result<S, Self::Error> {
        Ok((self.evaluate)(candidate))
    }

    fn compare_scores(&self, left: &S, right: &S) -> std::cmp::Ordering {
        (self.compare_scores)(left, right)
    }

    fn admitted(&self, score: &S) -> bool {
        (self.admitted)(score)
    }

    fn select_parents(
        &mut self,
        _generation: u32,
        trials: &mut [RankedCandidateTrial<C, S>],
        beam_width: usize,
        output: &mut Vec<C>,
    ) -> Result<(), Self::Error> {
        trials.sort_unstable_by(|left, right| {
            (self.compare_scores)(&left.score, &right.score)
                .then_with(|| left.candidate.cmp(&right.candidate))
        });
        output.extend(
            trials
                .iter()
                .take(beam_width)
                .map(|trial| trial.candidate.clone()),
        );
        Ok(())
    }

    fn mutate(
        &mut self,
        _generation: u32,
        parent: &C,
        output: &mut Vec<C>,
    ) -> Result<(), Self::Error> {
        (self.mutate)(parent, output);
        Ok(())
    }
}

/// Evolve arbitrary ranked candidates while streaming every completed trial.
///
/// `compare_scores` returns the preferred score first, as in a sorting
/// comparator. Structural candidate order is the deterministic final tie
/// breaker. `admitted` defines which candidates may become the retained best;
/// inadmissible candidates may still survive in the beam and generate useful
/// mutations.
#[allow(clippy::too_many_arguments)]
pub fn evolve_ranked_streaming<C, S, Mutate, Evaluate, Compare, Admitted, Sink, SinkError>(
    seeds: impl IntoIterator<Item = C>,
    config: EvolutionConfig,
    mutate: Mutate,
    evaluate: Evaluate,
    compare_scores: Compare,
    admitted: Admitted,
    mut sink: Sink,
) -> Result<RankedEvolutionSummary<C, S>, EvolutionRunError<SinkError>>
where
    C: Clone + Ord,
    S: Clone,
    Mutate: Fn(&C, &mut Vec<C>),
    Evaluate: Fn(&C) -> S,
    Compare: Fn(&S, &S) -> std::cmp::Ordering,
    Admitted: Fn(&S) -> bool,
    Sink: FnMut(&RankedCandidateTrial<C, S>) -> Result<(), SinkError>,
{
    let mut driver = ClosureEvolutionDriver {
        mutate,
        evaluate,
        compare_scores,
        admitted,
        marker: std::marker::PhantomData,
    };
    match drive_ranked_evolution_streaming(seeds, config, &mut driver, &mut sink) {
        Ok(summary) => Ok(summary),
        Err(RankedEvolutionRunError::Evolution(error)) => Err(error.into()),
        Err(RankedEvolutionRunError::Driver(never)) => match never {},
        Err(RankedEvolutionRunError::Sink(error)) => Err(EvolutionRunError::Sink(error)),
    }
}

pub fn evolve_implications<C, E, Mutate, Covers, Conclusion, Complexity>(
    seeds: impl IntoIterator<Item = C>,
    examples: &[E],
    config: EvolutionConfig,
    mutate: Mutate,
    covers: Covers,
    conclusion: Conclusion,
    complexity: Complexity,
) -> Result<EvolutionResult<C>, EvolutionError>
where
    C: Clone + Ord,
    Mutate: Fn(&C, &mut Vec<C>),
    Covers: Fn(&C, &E) -> bool,
    Conclusion: Fn(&E) -> bool,
    Complexity: Fn(&C) -> u32,
{
    let mut trials = Vec::new();
    let result = evolve_implications_streaming(
        seeds,
        examples,
        config,
        mutate,
        covers,
        conclusion,
        complexity,
        |trial| {
            trials.push(trial.clone());
            Ok::<_, std::convert::Infallible>(())
        },
    );
    let summary = match result {
        Ok(summary) => summary,
        Err(EvolutionRunError::Evolution(error)) => return Err(error),
        Err(EvolutionRunError::Sink(never)) => match never {},
    };
    Ok(EvolutionResult {
        trials: trials.into_boxed_slice(),
        best_sound: summary.best_sound,
    })
}

/// Evolve candidates while handing each completed trial to a caller-owned sink.
///
/// Only the current generation, the structural deduplication set, and the best
/// sound trial remain resident. A JSONL/file sink can therefore retain a long
/// audit trail with bounded process memory.
#[allow(clippy::too_many_arguments)]
pub fn evolve_implications_streaming<
    C,
    E,
    Mutate,
    Covers,
    Conclusion,
    Complexity,
    Sink,
    SinkError,
>(
    seeds: impl IntoIterator<Item = C>,
    examples: &[E],
    config: EvolutionConfig,
    mutate: Mutate,
    covers: Covers,
    conclusion: Conclusion,
    complexity: Complexity,
    mut sink: Sink,
) -> Result<EvolutionSummary<C>, EvolutionRunError<SinkError>>
where
    C: Clone + Ord,
    Mutate: Fn(&C, &mut Vec<C>),
    Covers: Fn(&C, &E) -> bool,
    Conclusion: Fn(&E) -> bool,
    Complexity: Fn(&C) -> u32,
    Sink: FnMut(&CandidateTrial<C>) -> Result<(), SinkError>,
{
    let conclusion_true = examples.iter().filter(|row| conclusion(row)).count() as u32;
    let summary = evolve_ranked_streaming(
        seeds,
        config,
        mutate,
        |candidate| {
            let mut score = ImplicationScore {
                examples: examples.len() as u32,
                conclusion_true,
                complexity: complexity(candidate),
                ..ImplicationScore::default()
            };
            for example in examples {
                if covers(candidate, example) {
                    if conclusion(example) {
                        score.covered_true += 1;
                    } else {
                        score.false_positives += 1;
                    }
                }
            }
            score
        },
        compare_implication_scores,
        |score| score.sound(),
        |trial| {
            sink(&CandidateTrial {
                generation: trial.generation,
                candidate: trial.candidate.clone(),
                score: trial.score,
            })
        },
    )?;
    Ok(EvolutionSummary {
        trials: summary.trials,
        best_sound: summary.best_admitted.map(|trial| CandidateTrial {
            generation: trial.generation,
            candidate: trial.candidate,
            score: trial.score,
        }),
    })
}

fn compare_implication_scores(
    left: &ImplicationScore,
    right: &ImplicationScore,
) -> std::cmp::Ordering {
    left.false_positives
        .cmp(&right.false_positives)
        .then_with(|| right.covered_true.cmp(&left.covered_true))
        .then_with(|| left.complexity.cmp(&right.complexity))
}

#[cfg(test)]
mod tests;
