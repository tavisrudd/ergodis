//! Certified Lagrangian bounds for the weighted repair scheduler.
//!
//! The layered dynamic program in [`crate::scheduler`] carries a Pareto
//! frontier of load vectors. Generic wide loads can make pairwise dominance
//! comparisons much more expensive than the transitions that produce states.
//! An upper bound on the remaining repair count can reject a partial state
//! before that frontier is materialized.
//!
//! This module supplies that missing information as a *certified* bound, and
//! with it a branch-and-bound search that never materializes a frontier.
//!
//! # The bound
//!
//! Relax the scheduling problem to its linear program: choose `x[d][i] >= 0`
//! with `sum_i x[d][i] <= 1` for each demand `d` and
//! `sum_{d,i} load[d][i][r] * x[d][i] <= capacity[r]` for each resource `r`,
//! maximizing `sum x`. For any nonnegative resource multipliers `y` the
//! Lagrangian
//!
//! ```text
//!   g(y) = sum_r capacity[r] * y[r] + sum_d max(0, max_i (1 - load[d][i] . y))
//! ```
//!
//! is an upper bound on the linear-programming optimum, hence on the integer
//! optimum. The inner `max` *defines* the per-demand multiplier `u[d]`, so
//! dual feasibility holds by construction: **every** `y >= 0` yields a valid
//! bound. Bound quality depends on `y`; bound *validity* does not. That is what
//! makes the certificate cheap — a checker never has to trust how `y` was
//! found. It checks nonnegativity and the declared integer arithmetic range.
//!
//! Multipliers are carried as integer numerators over [`DUAL_DENOMINATOR`], so
//! the bound and its floor are computed in exact integer arithmetic on both the
//! solver side and the checker side. No floating-point value enters the
//! certificate or the proof.
//!
//! # The certificate
//!
//! A certified answer is a pair: the dual vector `y` and a primal assignment.
//! It proves optimality exactly when
//!
//! * the assignment is feasible (each demand used at most once, each chosen
//!   load vector really is one of that demand's options, every capacity
//!   respected), and
//! * `floor(g(y))` equals the number of demands the assignment repairs.
//!
//! Then no schedule repairs more than `floor(g(y))` demands and one schedule
//! repairs exactly that many, so the assignment is optimal. The whole object is
//! one integer per resource plus one record per repaired demand; the check is a
//! few hundred integer multiplications. When the root bound does not meet the
//! primal value the search still returns the exact optimum, but reports
//! [`CertifiedSchedule::certified`] as false: this scheme has no compact proof
//! for that case and the caller must fall back to the frontier certificate.

use std::{fmt, hash::Hasher};

use rustc_hash::FxHasher;

/// Denominator of every dual multiplier. A power of two so the snap from the
/// fitted floating-point vector is exact and the products stay small.
pub const DUAL_DENOMINATOR: i64 = 4_096;

/// Largest instance this module accepts, so every workspace can be presized and
/// every intermediate product is provably inside `i64`.
pub const MAX_BOUND_DEMANDS: usize = 4_096;
/// Largest resource count this module accepts.
pub const MAX_BOUND_RESOURCES: usize = 64;

/// Largest admitted sum of nonnegative multiplier numerators.
///
/// Any `u32` load or capacity dot product is at most `u32::MAX` times this
/// mass. Reserving one denominator of slack per supported demand keeps both
/// those products and every capacity-plus-suffix sum inside `i64`.
pub const MAX_DUAL_MULTIPLIER_SUM: i64 = max_multiplier_sum(DUAL_DENOMINATOR);

/// Largest denominator of a certificate's multipliers: the total load of an
/// option of [`MAX_BOUND_RESOURCES`] loads.
pub const MAX_PRICE_DENOMINATOR: i64 = MAX_BOUND_RESOURCES as i64 * u32::MAX as i64;

/// [`MAX_DUAL_MULTIPLIER_SUM`] for numerators over `denominator`, which is at
/// most [`MAX_PRICE_DENOMINATOR`].
const fn max_multiplier_sum(denominator: i64) -> i64 {
    (i64::MAX - MAX_BOUND_DEMANDS as i64 * denominator) / u32::MAX as i64
}

/// Reasons a certified solve or a certificate check is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoundError {
    /// The instance exceeds a declared bound of this module.
    TooLarge,
    /// The instance is malformed: an option whose width is not the resource
    /// count, or a demand with no options.
    Malformed,
    /// A multiplier was negative, so the Lagrangian is not an upper bound.
    NegativeMultiplier,
    /// The multiplier mass exceeds the declared exact-arithmetic envelope.
    ArithmeticRange,
    /// The certificate's multiplier vector is not one per resource.
    MultiplierWidth,
    /// The certificate names a demand twice, or names a demand that does not
    /// exist.
    DemandReused,
    /// A certified load vector is not an option of the demand it is filed
    /// under.
    NotAnOption,
    /// The certified assignment exceeds a capacity.
    CapacityExceeded,
    /// The dual bound does not meet the primal value, so the pair proves
    /// nothing.
    BoundDoesNotClose {
        /// `floor(g(y))`, the largest repair count the dual admits.
        dual: u32,
        /// The number of demands the primal assignment repairs.
        primal: u32,
    },
}

impl fmt::Display for BoundError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(formatter, "instance exceeds the declared bounds"),
            Self::Malformed => write!(formatter, "instance is malformed"),
            Self::NegativeMultiplier => write!(formatter, "a dual multiplier is negative"),
            Self::ArithmeticRange => {
                write!(
                    formatter,
                    "dual multiplier mass exceeds the arithmetic range"
                )
            }
            Self::MultiplierWidth => {
                write!(formatter, "multiplier count is not the resource count")
            }
            Self::DemandReused => write!(formatter, "a demand is scheduled more than once"),
            Self::NotAnOption => write!(formatter, "a certified load vector is not an option"),
            Self::CapacityExceeded => {
                write!(formatter, "the certified assignment exceeds a capacity")
            }
            Self::BoundDoesNotClose { dual, primal } => write!(
                formatter,
                "dual bound {dual} does not meet primal value {primal}"
            ),
        }
    }
}

impl std::error::Error for BoundError {}

/// A nonnegative dual vector together with the per-demand slack it induces.
///
/// The slack `u[d]` is derived from the multipliers, never supplied, so a
/// `LagrangianDual` is dual-feasible by construction.
#[derive(Clone, Debug)]
pub struct LagrangianDual {
    /// One numerator per resource, over [`DUAL_DENOMINATOR`], nonnegative.
    multipliers: Vec<i64>,
    /// `suffix[d]` is `sum_{j >= d} u[j]`, numerators over the same denominator.
    suffix_slack: Vec<i64>,
}

impl LagrangianDual {
    /// Builds the dual induced by an explicit multiplier vector.
    ///
    /// This is the checker's entry point: it recomputes every per-demand slack
    /// from the multipliers alone. The nonnegative multiplier sum must not
    /// exceed [`MAX_DUAL_MULTIPLIER_SUM`], so all supported `u32` load and
    /// capacity vectors have exact `i64` bounds, even when capacities are not
    /// yet known at construction.
    pub fn from_multipliers(
        multipliers: &[i64],
        families: &[Vec<Vec<u32>>],
    ) -> Result<Self, BoundError> {
        Self::over(multipliers, DUAL_DENOMINATOR, families)
    }

    /// [`Self::from_multipliers`] with numerators over `denominator`. Only
    /// [`Self::bound_numerator`] is meaningful for a denominator other than
    /// [`DUAL_DENOMINATOR`].
    fn over(
        multipliers: &[i64],
        denominator: i64,
        families: &[Vec<Vec<u32>>],
    ) -> Result<Self, BoundError> {
        if !(1..=MAX_PRICE_DENOMINATOR).contains(&denominator) {
            return Err(BoundError::ArithmeticRange);
        }
        if multipliers.len() > MAX_BOUND_RESOURCES {
            return Err(BoundError::TooLarge);
        }
        if families.len() > MAX_BOUND_DEMANDS {
            return Err(BoundError::TooLarge);
        }
        if multipliers.iter().any(|&value| value < 0) {
            return Err(BoundError::NegativeMultiplier);
        }
        let mut remaining_mass = max_multiplier_sum(denominator);
        for &multiplier in multipliers {
            if multiplier > remaining_mass {
                return Err(BoundError::ArithmeticRange);
            }
            remaining_mass -= multiplier;
        }
        let width = multipliers.len();
        let mut suffix_slack = vec![0_i64; families.len() + 1];
        for (demand, options) in families.iter().enumerate().rev() {
            if options.is_empty() {
                return Err(BoundError::Malformed);
            }
            let mut slack = 0_i64;
            for option in options {
                if option.len() != width {
                    return Err(BoundError::Malformed);
                }
                let mut dual_load = 0_i64;
                for (&load, &multiplier) in option.iter().zip(multipliers.iter()) {
                    dual_load += i64::from(load) * multiplier;
                }
                slack = slack.max(denominator - dual_load);
            }
            suffix_slack[demand] = suffix_slack[demand + 1] + slack.max(0);
        }
        Ok(Self {
            multipliers: multipliers.to_vec(),
            suffix_slack,
        })
    }

    /// Fits a dual by projected subgradient descent on `g`, then snaps it to the
    /// [`DUAL_DENOMINATOR`] grid.
    ///
    /// Only the *quality* of the result depends on this search; the snapped
    /// vector is clamped nonnegative, so whatever it returns induces a valid
    /// bound. Floating point is confined to this function and never reaches the
    /// bound, the search, or the certificate.
    pub fn fit(
        capacities: &[u32],
        families: &[Vec<Vec<u32>>],
        iterations: u32,
    ) -> Result<Self, BoundError> {
        Self::fit_with_workspace(capacities, families, iterations, &mut BoundWorkspace::new())
    }

    fn fit_with_workspace(
        capacities: &[u32],
        families: &[Vec<Vec<u32>>],
        iterations: u32,
        workspace: &mut BoundWorkspace,
    ) -> Result<Self, BoundError> {
        let width = capacities.len();
        if width > MAX_BOUND_RESOURCES || families.len() > MAX_BOUND_DEMANDS {
            return Err(BoundError::TooLarge);
        }
        if families
            .iter()
            .any(|options| options.is_empty() || options.iter().any(|option| option.len() != width))
        {
            return Err(BoundError::Malformed);
        }

        // If the starting resource prices alone exceed the trivial all-demand
        // bound, use capacity-scaled coordinates rather than an oversized step.
        let capacity_mass: u64 = capacities.iter().map(|&capacity| u64::from(capacity)).sum();
        if !families.is_empty() && capacity_mass >= 20 * families.len() as u64 {
            return fit_normalized(capacities, families, iterations, workspace);
        }

        let mut point = vec![0.05_f64; width];
        let mut subgradient = vec![0.0_f64; width];
        let mut best_point = point.clone();
        let mut best_value = objective_subgradient(capacities, families, &point, &mut subgradient);
        #[cfg(test)]
        let allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        for step_index in 0..iterations {
            let step = 0.005 / (1.0 + f64::from(step_index)).sqrt();
            for (coordinate, &slope) in point.iter_mut().zip(subgradient.iter()) {
                *coordinate = (*coordinate - step * slope).max(0.0);
            }
            let value = objective_subgradient(capacities, families, &point, &mut subgradient);
            if value < best_value {
                best_value = value;
                best_point.copy_from_slice(&point);
            }
        }

        #[cfg(test)]
        drop(allocation_guard);
        #[cfg(test)]
        {
            workspace.fit_point_bits = best_point.iter().map(|value| value.to_bits()).collect();
        }
        let multipliers: Vec<i64> = best_point
            .iter()
            .map(|&coordinate| {
                let scaled = (coordinate * DUAL_DENOMINATOR as f64).round();
                if scaled.is_finite() && scaled > 0.0 {
                    (scaled as i64).min(DUAL_DENOMINATOR)
                } else {
                    0
                }
            })
            .collect();
        Self::from_multipliers(&multipliers, families)
    }

    /// The multiplier numerators, over [`DUAL_DENOMINATOR`].
    pub fn multipliers(&self) -> &[i64] {
        &self.multipliers
    }

    /// `DUAL_DENOMINATOR * g(y)` restricted to demands `from_demand..`, with
    /// `residual` in place of the full capacities. Exact integer arithmetic.
    ///
    /// The caller must supply exactly one residual capacity per multiplier.
    /// Certificate verification and the solver validate this width at entry.
    pub fn bound_numerator(&self, residual: &[u32], from_demand: usize) -> i64 {
        let mut total = self.suffix_slack[from_demand.min(self.suffix_slack.len() - 1)];
        for (&capacity, &multiplier) in residual.iter().zip(self.multipliers.iter()) {
            total += i64::from(capacity) * multiplier;
        }
        total
    }

    /// The largest number of demands in `from_demand..` that any schedule can
    /// repair inside `residual`.
    ///
    /// The caller must supply exactly one residual capacity per multiplier,
    /// as required by [`Self::bound_numerator`].
    pub fn bound(&self, residual: &[u32], from_demand: usize) -> u32 {
        let numerator = self.bound_numerator(residual, from_demand);
        if numerator <= 0 {
            return 0;
        }
        let floor = numerator / DUAL_DENOMINATOR;
        u32::try_from(floor).unwrap_or(u32::MAX)
    }

    #[inline]
    fn search_bound<const WIDTH: usize>(&self, residual: &[u32], from_demand: usize) -> u32 {
        if WIDTH == 0 {
            return self.bound(residual, from_demand);
        }
        let mut numerator = self.suffix_slack[from_demand];
        for (coordinate, &capacity) in residual[..WIDTH].iter().enumerate() {
            numerator += i64::from(capacity) * self.multipliers[coordinate];
        }
        if numerator <= 0 {
            return 0;
        }
        u32::try_from(numerator / DUAL_DENOMINATOR).unwrap_or(u32::MAX)
    }
}

#[cold]
#[inline(never)]
fn fit_normalized(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    iterations: u32,
    workspace: &mut BoundWorkspace,
) -> Result<LagrangianDual, BoundError> {
    let width = capacities.len();
    let scales: Vec<f64> = capacities
        .iter()
        .map(|&capacity| f64::from(capacity.max(1)))
        .collect();
    workspace.reserve_seed(families.len(), width, families.iter().map(Vec::len).sum());
    let (lower, _) = greedy_seed::<false>(capacities, families, &scales, workspace);

    let mut point = vec![1.0_f64; width];
    let mut best_point = point.clone();
    let mut prices: Vec<f64> = scales.iter().map(|&scale| 1.0 / scale).collect();
    let mut gradient = vec![0.0_f64; width];
    let mut snapped = vec![0_i64; width];
    let mut best_prices = vec![0_i64; width];
    let mut value = objective_subgradient(capacities, families, &prices, &mut gradient);
    let mut best_value = value;
    let mut checkpoint = best_value;
    let mut delta = ((best_value - f64::from(lower)) / 4.0).max(0.01);
    let mut best_numerator = i64::MAX;
    #[cfg(test)]
    let allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for step_index in 0..=iterations {
        if step_index == 0 || value < best_value {
            best_value = value;
            best_point.copy_from_slice(&point);
            for (numerator, &price) in snapped.iter_mut().zip(&prices) {
                *numerator = (price * DUAL_DENOMINATOR as f64)
                    .round()
                    .clamp(0.0, DUAL_DENOMINATOR as f64) as i64;
            }
            let numerator = grid_bound(capacities, families, &snapped);
            if numerator < best_numerator {
                best_numerator = numerator;
                best_prices.copy_from_slice(&snapped);
            }
        }
        if step_index == iterations {
            break;
        }
        let mut norm = 0.0;
        for (slope, &scale) in gradient.iter_mut().zip(&scales) {
            *slope /= scale;
            norm += *slope * *slope;
        }
        if norm == 0.0 {
            break;
        }
        let step = ((value - best_value + delta) / norm).max(0.0);
        for (coordinate, &slope) in point.iter_mut().zip(&gradient) {
            *coordinate = (*coordinate - step * slope).max(0.0);
        }
        for ((price, &coordinate), &scale) in prices.iter_mut().zip(&point).zip(&scales) {
            *price = coordinate / scale;
        }
        let next_value = objective_subgradient(capacities, families, &prices, &mut gradient);
        if next_value < best_value {
            best_value = next_value;
            best_point.copy_from_slice(&point);
            for (numerator, &price) in snapped.iter_mut().zip(&prices) {
                *numerator = (price * DUAL_DENOMINATOR as f64)
                    .round()
                    .clamp(0.0, DUAL_DENOMINATOR as f64) as i64;
            }
            let numerator = grid_bound(capacities, families, &snapped);
            if numerator < best_numerator {
                best_numerator = numerator;
                best_prices.copy_from_slice(&snapped);
            }
        }
        value = next_value;
        if (step_index + 1) % 50 == 0 {
            if checkpoint - best_value < delta / 4.0 {
                delta /= 2.0;
            }
            checkpoint = best_value;
            point.copy_from_slice(&best_point);
            for ((price, &coordinate), &scale) in prices.iter_mut().zip(&point).zip(&scales) {
                *price = coordinate / scale;
            }
            value = objective_subgradient(capacities, families, &prices, &mut gradient);
        }
    }
    #[cfg(test)]
    drop(allocation_guard);
    #[cfg(test)]
    {
        workspace.fit_point_bits = best_point.iter().map(|value| value.to_bits()).collect();
    }
    LagrangianDual::from_multipliers(&best_prices, families)
}

fn grid_bound(capacities: &[u32], families: &[Vec<Vec<u32>>], prices: &[i64]) -> i64 {
    let mut numerator: i64 = capacities
        .iter()
        .zip(prices)
        .map(|(&capacity, &price)| i64::from(capacity) * price)
        .sum();
    for options in families {
        let mut slack = 0;
        for option in options {
            let load: i64 = option
                .iter()
                .zip(prices)
                .map(|(&load, &price)| i64::from(load) * price)
                .sum();
            slack = slack.max(DUAL_DENOMINATOR - load);
        }
        numerator += slack;
    }
    numerator
}

fn dual_load(option: &[u32], point: &[f64]) -> f64 {
    option
        .iter()
        .zip(point.iter())
        .map(|(&load, &coordinate)| f64::from(load) * coordinate)
        .sum()
}

// Objective additions and gradient subtractions keep their original orders.
#[inline(always)]
fn objective_subgradient(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    point: &[f64],
    gradient: &mut [f64],
) -> f64 {
    let mut total: f64 = capacities
        .iter()
        .zip(point.iter())
        .map(|(&capacity, &coordinate)| f64::from(capacity) * coordinate)
        .sum();
    for (slope, &capacity) in gradient.iter_mut().zip(capacities) {
        *slope = f64::from(capacity);
    }
    for options in families {
        let mut slack = 0.0_f64;
        let mut active = None;
        for option in options {
            let candidate = 1.0 - dual_load(option, point);
            if candidate > slack {
                active = Some(option);
            }
            slack = slack.max(candidate);
        }
        total += slack;
        if let Some(option) = active {
            for (slope, &load) in gradient.iter_mut().zip(option) {
                *slope -= f64::from(load);
            }
        }
    }
    total
}

// Fixed scores and monotone residuals make a rejected option permanent.
fn greedy_seed<const TRACE: bool>(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    scales: &[f64],
    workspace: &mut BoundWorkspace,
) -> (u32, u64) {
    let width = capacities.len();
    workspace.residual[..width].copy_from_slice(capacities);
    workspace.choice.fill(NO_OPTION);
    let mut index = 0;
    for (demand, options) in families.iter().enumerate() {
        for (option, loads) in options.iter().enumerate() {
            let score = loads
                .iter()
                .zip(scales)
                .map(|(&load, &scale)| f64::from(load) / scale)
                .sum();
            workspace.seed_order[index] = SeedOption {
                score,
                option,
                demand: demand as u16,
                padding: [0; 7],
            };
            index += 1;
        }
    }
    workspace.seed_order.sort_unstable_by(|a, b| {
        a.score
            .total_cmp(&b.score)
            .then(a.demand.cmp(&b.demand))
            .then(a.option.cmp(&b.option))
    });
    let mut lower = 0;
    let mut checks = 0;
    for (index, entry) in workspace.seed_order.iter().enumerate() {
        let demand = entry.demand as usize;
        if workspace.choice[demand] != NO_OPTION {
            continue;
        }
        if TRACE {
            checks += 1;
        }
        let option = &families[demand][entry.option];
        if option
            .iter()
            .zip(&workspace.residual[..width])
            .any(|(&load, &remaining)| load > remaining)
        {
            continue;
        }
        workspace.choice[demand] = 0;
        if TRACE {
            workspace.order_base[lower as usize] = index;
        }
        lower += 1;
        for (remaining, &load) in workspace.residual[..width].iter_mut().zip(option) {
            *remaining -= load;
        }
    }
    (lower, checks)
}

/// One scheduled demand: which demand, and which of its options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundChoice {
    /// Index into the family list.
    pub demand: u32,
    /// Index into that demand's option list.
    pub option: u32,
}

/// The answer of a certified branch-and-bound solve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertifiedSchedule {
    /// The optimal assignment, in increasing demand order.
    pub assignment: Vec<BoundChoice>,
    /// Dual multiplier numerators over [`DUAL_DENOMINATOR`].
    pub multipliers: Vec<i64>,
    /// `floor(g(y))` at the full capacities.
    pub root_bound: u32,
    /// Whether the dual bound meets the primal value, i.e. whether the pair
    /// `(multipliers, assignment)` is a complete optimality proof.
    pub certified: bool,
    /// Search nodes expanded, for the performance A/B.
    pub nodes: u64,
}

impl CertifiedSchedule {
    /// Number of demands repaired.
    pub fn repaired_count(&self) -> u32 {
        self.assignment.len() as u32
    }

    /// Serialized size of the certificate: the multipliers plus the assignment.
    pub fn certificate_bytes(&self) -> u64 {
        (self.multipliers.len() * std::mem::size_of::<i64>()
            + self.assignment.len() * std::mem::size_of::<BoundChoice>()) as u64
    }
}

/// Presized scratch for [`solve_certified_with_workspace`].
///
/// The search loop touches nothing outside this workspace, so a warmed
/// workspace makes the loop allocation-free.
#[derive(Debug, Default)]
pub struct BoundWorkspace {
    /// `(depth + 1) * width` residual capacities, one row per stack frame.
    residual: Vec<u32>,
    /// Per frame: which option index is being tried next.
    cursor: Vec<u32>,
    /// Per frame: repairs accumulated on the path to it.
    repairs: Vec<u32>,
    /// Per frame: the option chosen to reach the next frame, or `NO_OPTION`.
    choice: Vec<u32>,
    /// The incumbent path, same shape as `choice`.
    best_choice: Vec<u32>,
    /// Per demand, its option indexes in ascending dual load.
    order: Vec<u32>,
    /// Start of each demand's slice of `order`, plus a terminator.
    order_base: Vec<usize>,
    /// Flat option rows in original per-demand order, prepared before search.
    option_loads: Vec<u32>,
    /// Fixed open-addressed slots and full residual keys, separate from frames.
    dominance: Vec<ResidualEntry>,
    dominance_keys: Vec<u32>,
    /// Fixed-score option records reused by normalized fitting.
    seed_order: Vec<SeedOption>,
    #[cfg(test)]
    fit_point_bits: Vec<u64>,
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct SeedOption {
    score: f64,
    // Option counts have no declared u32 limit.
    option: usize,
    demand: u16,
    padding: [u16; 7],
}

const _: () =
    assert!(std::mem::size_of::<SeedOption>() == 32 && std::mem::align_of::<SeedOption>() == 8);

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct ResidualEntry {
    hash: u64,
    depth: u16,
    repairs: u16,
    padding: u32,
}

const _: () = assert!(
    std::mem::size_of::<ResidualEntry>() == 16 && std::mem::align_of::<ResidualEntry>() == 8
);
const EMPTY_RESIDUAL: ResidualEntry = ResidualEntry {
    hash: 0,
    depth: 0,
    repairs: u16::MAX,
    padding: 0,
};

const NO_OPTION: u32 = u32::MAX;

impl BoundWorkspace {
    /// A workspace with no capacity reserved yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reserves every buffer for an instance of this shape, so a later solve of
    /// the same shape allocates nothing.
    pub fn reserve(&mut self, demands: usize, width: usize, options: usize) {
        self.residual.resize((demands + 1) * width, 0);
        self.cursor.resize(demands + 1, 0);
        self.repairs.resize(demands + 1, 0);
        self.choice.resize(demands + 1, NO_OPTION);
        self.best_choice.resize(demands + 1, NO_OPTION);
        self.order.resize(options, 0);
        self.order_base.resize(demands + 1, 0);
        self.option_loads.resize(options * width, 0);
        // At most 4,096 keys; leave half the slots empty to bound probe cost.
        let slots = (demands.saturating_mul(16))
            .clamp(64, 8_192)
            .next_power_of_two();
        self.dominance.resize(slots, EMPTY_RESIDUAL);
        self.dominance_keys.resize(slots * width, 0);
        self.reserve_seed(demands, width, options);
    }

    fn reserve_seed(&mut self, demands: usize, width: usize, options: usize) {
        if self.residual.len() < width {
            self.residual.resize(width, 0);
        }
        if self.choice.len() < demands + 1 {
            self.choice.resize(demands + 1, NO_OPTION);
        }
        if self.order_base.len() < demands + 1 {
            self.order_base.resize(demands + 1, 0);
        }
        self.seed_order.resize(
            options,
            SeedOption {
                score: 0.0,
                option: 0,
                demand: 0,
                padding: [0; 7],
            },
        );
    }

    // Only equal-depth siblings can match: their earlier subtree has already
    // returned, and its bound used an incumbent no greater than today's.
    #[inline(always)]
    fn dominated(&mut self, depth: usize, width: usize, admitted: &mut usize) -> bool {
        let residual = &self.residual[depth * width..(depth + 1) * width];
        let repairs = self.repairs[depth] as u16;
        let mut hasher = FxHasher::default();
        hasher.write_u16(depth as u16);
        for &value in residual {
            hasher.write_u32(value);
        }
        let hash = hasher.finish();
        let mask = self.dominance.len() - 1;
        let mut slot = hash as usize & mask;
        // A long collision chain is an optional-filter miss, never a rejection.
        for _ in 0..16 {
            let entry = &mut self.dominance[slot];
            let key = &mut self.dominance_keys[slot * width..(slot + 1) * width];
            if entry.repairs == u16::MAX {
                if *admitted < self.dominance.len() / 2 {
                    self.dominance[slot] = ResidualEntry {
                        hash,
                        depth: depth as u16,
                        repairs,
                        padding: 0,
                    };
                    for (target, &value) in key.iter_mut().zip(residual) {
                        *target = value;
                    }
                    *admitted += 1;
                }
                return false;
            }
            if entry.hash == hash && entry.depth == depth as u16 {
                let mut equal = true;
                for (&stored, &value) in key.iter().zip(residual) {
                    if stored != value {
                        equal = false;
                        break;
                    }
                }
                if equal {
                    if repairs <= entry.repairs {
                        return true;
                    }
                    entry.repairs = repairs;
                    return false;
                }
            }
            slot = (slot + 1) & mask;
        }
        false
    }

    /// Releases reserved capacity.
    pub fn shrink_to_fit(&mut self) {
        self.residual.shrink_to_fit();
        self.cursor.shrink_to_fit();
        self.repairs.shrink_to_fit();
        self.choice.shrink_to_fit();
        self.best_choice.shrink_to_fit();
        self.order.shrink_to_fit();
        self.order_base.shrink_to_fit();
        self.option_loads.shrink_to_fit();
        self.dominance.shrink_to_fit();
        self.dominance_keys.shrink_to_fit();
        self.seed_order.shrink_to_fit();
        #[cfg(test)]
        self.fit_point_bits.shrink_to_fit();
    }
}

/// Solves exactly by depth-first branch and bound under the certified
/// Lagrangian bound, allocating a fresh workspace.
pub fn solve_certified(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    iterations: u32,
) -> Result<CertifiedSchedule, BoundError> {
    let mut workspace = BoundWorkspace::new();
    solve_certified_with_workspace(capacities, families, iterations, &mut workspace)
}

/// Solves exactly by depth-first branch and bound under the certified
/// Lagrangian bound, reusing `workspace`.
///
/// The traversal is iterative: the search stack lives in the workspace, so no
/// recursion depth tracks the instance. After the dual fit, which is cold, the
/// search loop performs no allocation.
pub fn solve_certified_with_workspace(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    iterations: u32,
    workspace: &mut BoundWorkspace,
) -> Result<CertifiedSchedule, BoundError> {
    let budget = iterations.max(1);
    let dual = LagrangianDual::fit_with_workspace(capacities, families, budget, workspace)?;
    prepare(capacities, families, &dual, workspace);
    // A small residual universe offers repeated suffixes; wide generic loads
    // retain the original kernel without a per-node policy branch.
    let universe = capacities.iter().try_fold(1_u64, |product, &capacity| {
        product.checked_mul(u64::from(capacity) + 1)
    });
    let dominance = universe.is_some_and(|size| size <= workspace.order.len() as u64);
    let nodes = match (capacities.len(), dominance) {
        (6, true) => search::<6, true>(capacities, &dual, workspace),
        (6, false) => search::<6, false>(capacities, &dual, workspace),
        (_, true) => search::<0, true>(capacities, &dual, workspace),
        (_, false) => search::<0, false>(capacities, &dual, workspace),
    };
    let answer = finish(capacities, families, dual, workspace, nodes);
    if answer.certified {
        return Ok(answer);
    }
    refine_certificate(capacities, families, budget, answer, workspace)
}

// The completed search establishes the optimum. Later fits only seek a
// closing dual; retain the source assignment independently of workspace
// ordering and do not traverse the exact tree again. Keep this cold retry
// path separate from the first-fit search's code generation.
#[cold]
#[inline(never)]
fn refine_certificate(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    mut budget: u32,
    mut answer: CertifiedSchedule,
    workspace: &mut BoundWorkspace,
) -> Result<CertifiedSchedule, BoundError> {
    for _ in 1..MAX_DUAL_FIT_ROUNDS {
        budget = budget.saturating_mul(2);
        let dual = LagrangianDual::fit_with_workspace(capacities, families, budget, workspace)?;
        match verify_certificate(capacities, families, &dual.multipliers, &answer.assignment) {
            Ok(_) | Err(BoundError::BoundDoesNotClose { .. }) => {}
            Err(error) => return Err(error),
        }
        let bound = dual.bound(capacities, 0);
        if bound < answer.root_bound {
            answer.root_bound = bound;
            answer.multipliers = dual.multipliers;
            answer.certified = bound == answer.repaired_count();
        }
        if answer.certified {
            break;
        }
    }
    Ok(answer)
}

/// How many times the dual-fit budget may double before the solve gives up on
/// producing a compact proof and returns the exact optimum uncertified.
pub const MAX_DUAL_FIT_ROUNDS: u32 = 4;

/// Cold setup: sizes every workspace buffer and fixes the option order.
///
/// Options are tried cheapest-first in the dual metric, so the first dive
/// reaches a strong incumbent before any bound is tested. The order is a
/// heuristic; exactness does not depend on it.
fn prepare(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    dual: &LagrangianDual,
    workspace: &mut BoundWorkspace,
) {
    let width = capacities.len();
    let demands = families.len();
    let option_total: usize = families.iter().map(Vec::len).sum();
    workspace.reserve(demands, width, option_total);

    let mut cursor = 0_usize;
    for (demand, options) in families.iter().enumerate() {
        workspace.order_base[demand] = cursor;
        let slice = &mut workspace.order[cursor..cursor + options.len()];
        for (index, slot) in slice.iter_mut().enumerate() {
            *slot = index as u32;
            for (coordinate, &load) in options[index].iter().enumerate() {
                workspace.option_loads[(cursor + index) * width + coordinate] = load;
            }
        }
        slice.sort_unstable_by_key(|&index| {
            let option = &options[index as usize];
            option
                .iter()
                .zip(dual.multipliers.iter())
                .map(|(&load, &multiplier)| i64::from(load) * multiplier)
                .sum::<i64>()
        });
        cursor += options.len();
    }
    workspace.order_base[demands] = cursor;
}

/// The allocation-free depth-first branch-and-bound loop.
///
/// Reads `capacities`, the prepared option pool and `dual`; writes only into
/// the traversal buffers in `workspace`.
/// Returns the number of nodes expanded, leaving the incumbent path in
/// `workspace.best_choice`.
fn search<const WIDTH: usize, const DOMINANCE: bool>(
    capacities: &[u32],
    dual: &LagrangianDual,
    workspace: &mut BoundWorkspace,
) -> u64 {
    let width = if WIDTH == 0 { capacities.len() } else { WIDTH };
    let demands = workspace.order_base.len() - 1;
    assert_eq!(dual.multipliers.len(), width);
    assert_eq!(dual.suffix_slack.len(), demands + 1);
    workspace.residual[0..width].copy_from_slice(capacities);
    workspace.cursor[0] = 0;
    workspace.repairs[0] = 0;
    workspace.choice.fill(NO_OPTION);
    workspace.best_choice.fill(NO_OPTION);

    let mut best = 0_u32;
    let mut nodes = 0_u64;
    let mut depth = 0_usize;
    let mut admitted = 0_usize;
    if DOMINANCE {
        workspace.dominance.fill(EMPTY_RESIDUAL);
    }

    loop {
        if depth == demands {
            if workspace.repairs[depth] > best {
                best = workspace.repairs[depth];
                retain_choices(&workspace.choice, &mut workspace.best_choice);
            }
            if depth == 0 {
                break;
            }
            depth -= 1;
            continue;
        }

        if workspace.cursor[depth] == 0 {
            nodes += 1;
            if workspace.repairs[depth] > best {
                best = workspace.repairs[depth];
                retain_choices(&workspace.choice, &mut workspace.best_choice);
            }
            let residual = &workspace.residual[depth * width..depth * width + width];
            // No fewer than `best`, so the difference is not negative; the
            // bound can be `u32::MAX`, to which nothing can be added.
            if dual.search_bound::<WIDTH>(residual, depth) <= best - workspace.repairs[depth]
                || (DOMINANCE && workspace.dominated(depth, width, &mut admitted))
            {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                continue;
            }
        }

        let base = workspace.order_base[depth];
        let options = workspace.order_base[depth + 1] - base;
        let slot = workspace.cursor[depth] as usize;
        if slot > options {
            workspace.cursor[depth] = 0;
            workspace.choice[depth] = NO_OPTION;
            if depth == 0 {
                break;
            }
            depth -= 1;
            continue;
        }
        workspace.cursor[depth] += 1;

        if slot == options {
            // The skip branch: this demand goes unrepaired.
            workspace.choice[depth] = NO_OPTION;
            let (here, next) = workspace.residual.split_at_mut((depth + 1) * width);
            if WIDTH == 6 {
                for coordinate in 0..6 {
                    next[coordinate] = here[depth * 6 + coordinate];
                }
            } else {
                for coordinate in 0..width {
                    let value = here[depth * width + coordinate];
                    if next[coordinate] != value {
                        next[coordinate] = value;
                    }
                }
            }
            workspace.repairs[depth + 1] = workspace.repairs[depth];
            workspace.cursor[depth + 1] = 0;
            depth += 1;
            continue;
        }

        let option = (base + workspace.order[base + slot] as usize) * width;
        let (here, next) = workspace.residual.split_at_mut((depth + 1) * width);
        let residual = &here[depth * width..depth * width + width];
        let mut feasible = true;
        for coordinate in 0..width {
            let load = workspace.option_loads[option + coordinate];
            if load > residual[coordinate] {
                feasible = false;
                break;
            }
            next[coordinate] = residual[coordinate] - load;
        }
        if !feasible {
            continue;
        }
        workspace.choice[depth] = workspace.order[base + slot];
        workspace.repairs[depth + 1] = workspace.repairs[depth] + 1;
        workspace.cursor[depth + 1] = 0;
        depth += 1;
    }

    nodes
}

#[inline]
fn retain_choices(source: &[u32], target: &mut [u32]) {
    for (source, target) in source.iter().zip(target) {
        if *target != *source {
            *target = *source;
        }
    }
}

/// Cold assembly of the answer from the incumbent path.
fn finish(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    dual: LagrangianDual,
    workspace: &BoundWorkspace,
    nodes: u64,
) -> CertifiedSchedule {
    let demands = families.len();
    let assignment: Vec<BoundChoice> = workspace.best_choice[..demands]
        .iter()
        .enumerate()
        .filter_map(|(demand, &option)| {
            (option != NO_OPTION).then_some(BoundChoice {
                demand: demand as u32,
                option,
            })
        })
        .collect();
    let root_bound = dual.bound(capacities, 0);
    CertifiedSchedule {
        certified: root_bound == assignment.len() as u32,
        assignment,
        multipliers: dual.multipliers,
        root_bound,
        nodes,
    }
}

/// Independently checks a certificate and returns the optimum it proves.
///
/// The checker never solves the instance and never sees the search. It rebuilds
/// the dual slacks from the multipliers, checks the primal assignment against
/// the instance, and reports success only when the two meet.
pub fn verify_certificate(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    multipliers: &[i64],
    assignment: &[BoundChoice],
) -> Result<u32, BoundError> {
    let width = capacities.len();
    if multipliers.len() != width {
        return Err(BoundError::MultiplierWidth);
    }
    let dual = LagrangianDual::from_multipliers(multipliers, families)?;

    let mut totals = vec![0_u64; width];
    let mut previous: Option<u32> = None;
    for choice in assignment {
        let demand = choice.demand as usize;
        if demand >= families.len() {
            return Err(BoundError::DemandReused);
        }
        if previous.is_some_and(|last| last >= choice.demand) {
            return Err(BoundError::DemandReused);
        }
        previous = Some(choice.demand);
        let options = &families[demand];
        let option = options
            .get(choice.option as usize)
            .ok_or(BoundError::NotAnOption)?;
        for (total, &load) in totals.iter_mut().zip(option.iter()) {
            *total += u64::from(load);
        }
    }
    for (&total, &capacity) in totals.iter().zip(capacities.iter()) {
        if total > u64::from(capacity) {
            return Err(BoundError::CapacityExceeded);
        }
    }

    let primal = assignment.len() as u32;
    let dual_value = dual.bound(capacities, 0);
    if dual_value != primal {
        return Err(BoundError::BoundDoesNotClose {
            dual: dual_value,
            primal,
        });
    }
    Ok(primal)
}

/// Largest number of load entries a solve keeps for deleted frontier states.
/// A full pool keeps states rather than deleting them without a record.
pub const BOUND_WITNESS_LOAD_CAPACITY: usize = 1 << 22;

/// One frontier state of the layered search deleted because the Lagrangian
/// bound shows that it cannot beat the incumbent plan.
///
/// The state had `repairs` demands assigned and the loads
/// `loads[load_start..load_start + width]` of its certificate's load pool.
/// The demands of the solve order from position `next_demand` were still
/// undecided, and `bound` is the most of them it could still assign. The
/// deletion is sound when `repairs + bound` does not exceed the number of
/// demands the returned plan assigns.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoundWitness {
    pub load_start: u32,
    pub next_demand: u32,
    pub repairs: u32,
    pub bound: u32,
}

const _: () =
    assert!(std::mem::size_of::<BoundWitness>() == 16 && std::mem::align_of::<BoundWitness>() == 4);

/// A Lagrangian bound over the undecided suffix of a solve order whose demands
/// may have no option that fits.
///
/// Such a demand can never be assigned, so it is left out of the dual, and
/// `suffix[position]` is the dual index of the first remaining demand that has
/// one.
#[derive(Clone, Debug)]
pub struct SuffixBound {
    dual: LagrangianDual,
    suffix: Box<[u32]>,
    /// The multipliers are numerators over two to this power.
    shift: u32,
}

/// Largest power of two that [`SuffixBound::fit_above`] uses as a denominator, as an
/// exponent; it is below [`MAX_PRICE_DENOMINATOR`].
const MAX_FITTED_SHIFT: u32 = 37;
/// Share of the last direction added to each step of the fit.
const FIT_DEFLECTION: f64 = 0.7;
/// Steps of the fit without progress after which its step length halves.
const FIT_PATIENCE: u32 = 20;
/// Step length, as a share of the full step, at which the fit ends.
const FIT_LEAST_SCALE: f64 = 1.0 / 1024.0;
/// Most steps of a fit of one price for each group of resources.
const MOST_GROUPED_STEPS: u64 = 1024;
/// Decrease of the bound, in demands, that counts as progress of the fit.
const FIT_PROGRESS: f64 = 1e-3;

impl SuffixBound {
    /// Fits a bound for `families`, given in solve order, with options that
    /// exceed a capacity already removed, over [`DUAL_DENOMINATOR`] and as
    /// [`LagrangianDual::fit`] does. [`Self::fit_above`] is the better fit when
    /// the size of some plan is known.
    pub fn fit(
        capacities: &[u32],
        families: &[Vec<Vec<u32>>],
        iterations: u32,
    ) -> Result<Self, BoundError> {
        let (assignable, _) = assignable_suffix(families);
        let dual = LagrangianDual::fit(capacities, &assignable, iterations)?;
        Self::from_multipliers(dual.multipliers(), capacities, families)
    }

    /// Fits a bound for `families`, given in solve order, with options that
    /// exceed a capacity already removed. `plan` is the number of demands that
    /// some plan assigns; the fit ends early at prices that allow no more.
    ///
    /// The prices are found in floating point and then rounded to the finest
    /// power-of-two denominator that keeps the exact arithmetic in range, so
    /// prices of large capacities keep their precision.
    pub fn fit_above(
        capacities: &[u32],
        families: &[Vec<Vec<u32>>],
        plan: u32,
        iterations: u32,
    ) -> Result<Self, BoundError> {
        if capacities.len() > MAX_BOUND_RESOURCES || families.len() > MAX_BOUND_DEMANDS {
            return Err(BoundError::TooLarge);
        }
        let (assignable, _) = assignable_suffix(families);
        let prices = fit_above_plan(capacities, &assignable, plan, iterations);
        Self::over_prices(&prices, capacities, families)
    }

    /// [`Self::fit_above`] with one price for all resources that look equal:
    /// they have the same capacity, and the loads of each demand's options on
    /// them have the same sum and sum of squares. On equal machines the best
    /// prices are found among these, and with few prices the fit comes nearer
    /// to them. `None` when no two resources look equal, or when the capacity
    /// of equal ones together passes 32 bits. The steps of the fit read about
    /// `work` loads and demands in all; the rest is a few passes over the
    /// loads.
    ///
    /// Resources grouped wrongly cannot make the bound invalid. The groups
    /// only choose prices, every price that is not negative gives a valid
    /// bound, and the bound is worked out in whole numbers from the prices and
    /// the loads and capacities of the problem as it was given.
    pub(crate) fn fit_grouped(
        capacities: &[u32],
        families: &[Vec<Vec<u32>>],
        plan: u32,
        work: u64,
    ) -> Option<Self> {
        if capacities.len() > MAX_BOUND_RESOURCES || families.len() > MAX_BOUND_DEMANDS {
            return None;
        }
        let (groups, count) = resources_that_look_equal(capacities, families);
        if count == capacities.len() {
            return None;
        }
        Self::fit_in_groups(capacities, families, &groups, count, plan, work)
    }

    /// Fits one price for each of `count` groups of resources, where resource
    /// `r` is in group `groups[r]`, as if each group were one resource.
    fn fit_in_groups(
        capacities: &[u32],
        families: &[Vec<Vec<u32>>],
        groups: &[usize],
        count: usize,
        plan: u32,
        work: u64,
    ) -> Option<Self> {
        let together = |loads: &[u32]| -> Option<Vec<u32>> {
            let mut sums = vec![0_u32; count];
            for (&group, &load) in groups.iter().zip(loads) {
                sums[group] = sums[group].checked_add(load)?;
            }
            Some(sums)
        };
        let (assignable, _) = assignable_suffix(families);
        let smaller = assignable.iter().map(|options| {
            let mut sums: Vec<Vec<u32>> =
                (options.iter().map(|loads| together(loads))).collect::<Option<_>>()?;
            sums.sort_unstable();
            let mut distinct: Vec<Vec<u32>> = Vec::with_capacity(1);
            for loads in sums {
                if distinct.last() != Some(&loads) {
                    distinct.push(loads);
                }
            }
            Some(distinct)
        });
        let smaller: Vec<Vec<Vec<u32>>> = smaller.collect::<Option<_>>()?;
        let options: usize = smaller.iter().map(Vec::len).sum();
        let step = (options * count + smaller.len()).max(1) as u64;
        let steps = (work / step).clamp(1, MOST_GROUPED_STEPS) as u32;
        let fitted = fit_above_plan(&together(capacities)?, &smaller, plan, steps);
        let prices: Vec<f64> = groups.iter().map(|&group| fitted[group]).collect();
        Self::over_prices(&prices, capacities, families).ok()
    }

    /// The bound at `prices` rounded to numerators over a power of two.
    #[inline(always)]
    fn over_prices(
        prices: &[f64],
        capacities: &[u32],
        families: &[Vec<Vec<u32>>],
    ) -> Result<Self, BoundError> {
        let numerators = |shift: u32| -> Vec<i64> {
            let denominator = (1_i64 << shift) as f64;
            // A load is at least one unit where a price matters, so a price
            // above one is no better than one.
            let numerator = |price: &f64| (price.clamp(0.0, 1.0) * denominator).round() as i64;
            prices.iter().map(numerator).collect()
        };
        let mut shift = MAX_FITTED_SHIFT;
        let mut multipliers = numerators(shift);
        while multipliers.iter().sum::<i64>() > max_multiplier_sum(1 << shift) {
            shift -= 1;
            multipliers = numerators(shift);
        }
        Self::over(&multipliers, 1 << shift, capacities, families)
    }

    /// The dual induced by `multipliers` over `families`, as
    /// [`LagrangianDual::from_multipliers`] builds it, for a checker.
    pub fn from_multipliers(
        multipliers: &[i64],
        capacities: &[u32],
        families: &[Vec<Vec<u32>>],
    ) -> Result<Self, BoundError> {
        Self::over(multipliers, DUAL_DENOMINATOR, capacities, families)
    }

    /// [`Self::from_multipliers`] with numerators over `denominator`. Unless
    /// that is a power of two, only [`Self::bound_over`] is meaningful.
    pub(crate) fn over(
        multipliers: &[i64],
        denominator: i64,
        capacities: &[u32],
        families: &[Vec<Vec<u32>>],
    ) -> Result<Self, BoundError> {
        if multipliers.len() != capacities.len() {
            return Err(BoundError::MultiplierWidth);
        }
        let fitting = families
            .iter()
            .map(|options| {
                let fits = |loads: &&Vec<u32>| loads.iter().zip(capacities).all(|(l, c)| l <= c);
                options.iter().filter(fits).cloned().collect()
            })
            .collect::<Vec<Vec<Vec<u32>>>>();
        let (assignable, suffix) = assignable_suffix(&fitting);
        let dual = LagrangianDual::over(multipliers, denominator, &assignable)?;
        Ok(Self {
            dual,
            suffix,
            shift: denominator.ilog2(),
        })
    }

    /// The multiplier numerators, over [`Self::denominator`].
    pub fn multipliers(&self) -> &[i64] {
        self.dual.multipliers()
    }

    /// The denominator of the multipliers, a power of two.
    pub fn denominator(&self) -> i64 {
        1 << self.shift
    }

    /// The most demands from position `next_demand` of the solve order that
    /// any plan can still assign inside `residual`, one entry per resource.
    #[inline]
    pub fn bound(&self, residual: &[u32], next_demand: usize) -> u32 {
        let from = self.suffix[next_demand.min(self.suffix.len() - 1)] as usize;
        let most = self.dual.bound_numerator(residual, from) >> self.shift;
        u32::try_from(most).unwrap_or(u32::MAX)
    }

    /// The bound of all the demands inside `residual` before rounding down,
    /// over [`Self::denominator`].
    pub(crate) fn numerator(&self, residual: &[u32]) -> i64 {
        self.dual.bound_numerator(residual, 0)
    }

    /// Whether the bound of all the demands inside `capacities` is lower than
    /// that of `other`, before rounding down.
    pub(crate) fn is_lower_than(&self, other: &Self, capacities: &[u32]) -> bool {
        let scaled = |bound: &Self, by: &Self| {
            i128::from(bound.numerator(capacities)) * i128::from(by.denominator())
        };
        scaled(self, other) < scaled(other, self)
    }

    /// [`Self::bound`] for numerators over `denominator`.
    fn bound_over(&self, denominator: i64, residual: &[u32], next_demand: usize) -> u32 {
        let from = self.suffix[next_demand.min(self.suffix.len() - 1)] as usize;
        let most = self.dual.bound_numerator(residual, from) / denominator;
        u32::try_from(most).unwrap_or(u32::MAX)
    }
}

/// Per resource the index of its group, and the number of groups. Resources
/// share a group when their capacities are equal and so is, very likely, for
/// each family the sum of its options' loads on them and of the squares of
/// those loads. The sums go into a hash, in one pass over the loads.
fn resources_that_look_equal(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
) -> (Vec<usize>, usize) {
    let mut looks: Vec<FxHasher> = vec![FxHasher::default(); capacities.len()];
    let mut sums = vec![(0_u64, 0_u64); capacities.len()];
    for options in families {
        sums.fill((0, 0));
        for loads in options {
            for ((sum, squares), &load) in sums.iter_mut().zip(loads) {
                *sum += u64::from(load);
                *squares = squares.wrapping_add(u64::from(load) * u64::from(load));
            }
        }
        for (look, &(sum, squares)) in looks.iter_mut().zip(&sums) {
            look.write_u64(sum);
            look.write_u64(squares);
        }
    }
    let mut known: Vec<(u32, u64)> = Vec::with_capacity(capacities.len());
    let groups = capacities.iter().zip(&looks).map(|(&capacity, look)| {
        let look = (capacity, look.finish());
        known
            .iter()
            .position(|&other| other == look)
            .unwrap_or_else(|| {
                known.push(look);
                known.len() - 1
            })
    });
    let groups = groups.collect();
    (groups, known.len())
}

/// Prices for which the bound of the full problem is low, by subgradient steps
/// from equal shares of the capacities. Every family has an option.
///
/// A step is as long as Polyak's rule makes it for the target `plan`, a value
/// that the bound cannot pass, and goes along the subgradient with a share of
/// the last direction, which damps zigzags. After [`FIT_PATIENCE`] steps
/// without progress the fit returns to its best prices with half the step.
///
/// Inlined, because each of its callers' loops then keeps its own registers:
/// a shared copy takes about one per cent more instructions.
#[inline(always)]
fn fit_above_plan(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    plan: u32,
    iterations: u32,
) -> Vec<f64> {
    let width = capacities.len();
    let scales: Vec<f64> = (capacities.iter())
        .map(|&capacity| f64::from(capacity.max(1)))
        .collect();
    let target = f64::from(plan);
    // Prices are steered as the value of a whole capacity.
    let mut point = vec![(target + 1.0) / width.max(1) as f64; width];
    let mut prices: Vec<f64> = (point.iter().zip(&scales))
        .map(|(value, scale)| value / scale)
        .collect();
    let mut best_point = point.clone();
    let mut best_prices = prices.clone();
    let mut gradient = vec![0.0_f64; width];
    let mut direction = vec![0.0_f64; width];
    let mut best = f64::INFINITY;
    let mut scale = 1.0;
    let mut idle = 0;
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for step_index in 0..iterations {
        let mut value = objective_subgradient(capacities, families, &prices, &mut gradient);
        idle += 1;
        if value < best {
            if value < best - FIT_PROGRESS {
                idle = 0;
            }
            best = value;
            best_point.copy_from_slice(&point);
            best_prices.copy_from_slice(&prices);
        }
        // Below the next whole number the bound meets the plan. The margin
        // covers rounding; the exact bound decides.
        if best < target + 1.0 - 1e-6 {
            break;
        }
        let restarted = step_index == 0 || idle >= FIT_PATIENCE;
        if idle >= FIT_PATIENCE {
            idle = 0;
            scale /= 2.0;
            if scale < FIT_LEAST_SCALE {
                break;
            }
            point.copy_from_slice(&best_point);
            prices.copy_from_slice(&best_prices);
            direction.fill(0.0);
            value = objective_subgradient(capacities, families, &prices, &mut gradient);
        }
        let mut norm = 0.0;
        for (((slope, &unit), last), &at) in (gradient.iter().zip(&scales))
            .zip(&mut direction)
            .zip(&point)
        {
            *last = slope / unit + FIT_DEFLECTION * *last;
            // A price held at zero does not move.
            if at > 0.0 || *last < 0.0 {
                norm += *last * *last;
            }
        }
        if norm == 0.0 {
            // Along the subgradient alone nothing moves, so the prices are
            // the best; otherwise only the last directions held them.
            if restarted {
                break;
            }
            idle = FIT_PATIENCE;
            continue;
        }
        let step = scale * (value - target) / norm;
        for ((at, price), (&toward, &unit)) in
            (point.iter_mut().zip(&mut prices)).zip(direction.iter().zip(&scales))
        {
            *at = (*at - step * toward).max(0.0);
            *price = *at / unit;
        }
    }
    best_prices
}

/// The families with at least one option, and for each position of the
/// solve order, the index among them of the first such family from there on.
fn assignable_suffix(families: &[Vec<Vec<u32>>]) -> (Vec<Vec<Vec<u32>>>, Box<[u32]>) {
    let assignable: Vec<Vec<Vec<u32>>> = families
        .iter()
        .filter(|options| !options.is_empty())
        .cloned()
        .collect();
    let mut suffix = vec![0_u32; families.len() + 1];
    let mut index = assignable.len() as u32;
    suffix[families.len()] = index;
    for (position, options) in families.iter().enumerate().rev() {
        index -= u32::from(!options.is_empty());
        suffix[position] = index;
    }
    (assignable, suffix.into_boxed_slice())
}

/// Why a bound-deletion record or its plan failed replay.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BoundReplayError {
    #[error("the multipliers do not give a bound: {0}")]
    Dual(BoundError),
    #[error("the plan does not fit: {0}")]
    Plan(BoundError),
    #[error("the plan names job {demand}, but the problem has {jobs} jobs")]
    UnknownJob { demand: u32, jobs: usize },
    #[error("the search order is not a permutation of the demands")]
    OrderNotPermutation,
    #[error("bound witness {index} names loads outside the load pool")]
    LoadsOutOfRange { index: usize },
    #[error("bound witness {index} has a load above its capacity on resource {coordinate}")]
    OverCapacity { index: usize, coordinate: usize },
    #[error("bound witness {index} names demand position {next_demand}, past the last demand")]
    DemandOutOfRange { index: usize, next_demand: u32 },
    #[error(
        "bound witness {index} claims the bound {claimed}, but the multipliers give {replayed}"
    )]
    BoundUnderstated {
        index: usize,
        claimed: u32,
        replayed: u32,
    },
    #[error(
        "bound witness {index} could still reach {reach} demands, more than the plan's {plan}"
    )]
    CanBeatPlan { index: usize, reach: u64, plan: u32 },
    #[error("the plan has {plan} demands, but another plan that fits has {larger}")]
    LargerPlan { larger: u32, plan: u32 },
    #[error("the result's total loads are not those of its plan")]
    TotalLoads,
    #[error("the result's unmatched demands are not those that its plan leaves out")]
    UnmatchedDemands,
}

/// Shows that no plan has more than `plan` demands by trying every one whose
/// bound allows more, and returns the partial plans bounded.
///
/// `families` are the demands' options in the order to decide them in, and the
/// multipliers numerators over `denominator`. Neither the prices nor the order
/// can make a false claim pass: they change only how long the check takes,
/// which at a solve's own prices and order is several times as long as its
/// search. The check shares no code with the solver. It works out the bound
/// itself, in 128 bits, from the capacity that each partial plan leaves, where
/// the search adds up what each decision loses. It does take `capacities` and
/// `families` as given, so it proves the claim for the problem they state.
pub fn replay_exhaustion(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    plan: u32,
    multipliers: &[i64],
    denominator: i64,
) -> Result<u64, BoundReplayError> {
    let width = capacities.len();
    let demands = families.len();
    let refuse = |error| Err(BoundReplayError::Dual(error));
    if multipliers.len() != width {
        return refuse(BoundError::MultiplierWidth);
    }
    if multipliers.iter().any(|&price| price < 0) {
        return refuse(BoundError::NegativeMultiplier);
    }
    if denominator < 1 {
        return refuse(BoundError::ArithmeticRange);
    }
    if families.iter().flatten().any(|loads| loads.len() != width) {
        return refuse(BoundError::Malformed);
    }
    let one = i128::from(denominator);
    let cost = |loads: &[u32]| -> i128 {
        let products = loads.iter().zip(multipliers);
        products.map(|(&l, &p)| i128::from(l) * i128::from(p)).sum()
    };
    // Per position, how far below one the cheapest options that fit cost, in
    // sum over the demands from there on.
    let mut below_one = vec![0_i128; demands + 1];
    for (position, options) in families.iter().enumerate().rev() {
        let fitting = options.iter().filter(|loads| {
            loads
                .iter()
                .zip(capacities)
                .all(|(load, most)| load <= most)
        });
        let least = fitting.map(|loads| cost(loads)).min();
        below_one[position] =
            below_one[position + 1] + least.map_or(0, |least| (one - least).max(0));
    }
    // Per position: the next choice, the demands assigned before it, and a row
    // of the capacity left before it.
    let mut next = vec![0_usize; demands + 1];
    let mut assigned = vec![0_u32; demands + 1];
    let mut left = vec![0_u32; (demands + 1) * width];
    left[..width].copy_from_slice(capacities);
    let larger = i128::from(plan) + 1;
    let mut position = 0;
    let mut bounded = 0;
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    loop {
        let choice = next[position];
        let (above, below) = left.split_at_mut((position + 1) * width);
        let here = &above[position * width..];
        if choice == 0 {
            bounded += 1;
            if assigned[position] > plan {
                return Err(BoundReplayError::LargerPlan {
                    larger: assigned[position],
                    plan,
                });
            }
        }
        let open = position < demands
            && choice <= families[position].len()
            && (choice != 0
                || i128::from(assigned[position]) * one + cost(here) + below_one[position]
                    >= larger * one);
        if !open {
            // Back to the position before, whose choice is already the next.
            let Some(before) = position.checked_sub(1) else {
                return Ok(bounded);
            };
            position = before;
            continue;
        }
        next[position] += 1;
        // The choice after the last option leaves the demand out.
        let option = families[position].get(choice);
        let mut fits = true;
        for coordinate in 0..width {
            let load = option.map_or(0, |loads| loads[coordinate]);
            fits &= load <= here[coordinate];
            below[coordinate] = here[coordinate].wrapping_sub(load);
        }
        if fits {
            assigned[position + 1] = assigned[position] + u32::from(option.is_some());
            next[position + 1] = 0;
            position += 1;
        }
    }
}

/// Checks a solve's plan and the arithmetic of each bound-deletion record.
///
/// `families` are the demands' options in solve order and `plan` the returned
/// assignment as (position, option index) pairs; the multipliers are
/// numerators over `denominator`. The check confirms that the
/// plan fits, rebuilds the dual from the multipliers, recomputes each record's
/// bound from its recorded loads and position, and confirms that its recorded
/// count plus that bound does not exceed the plan's count. Like
/// [`crate::scheduler_dominance::replay_dominance_witnesses`] it checks each
/// record on its own terms: it takes the recorded loads, counts and positions
/// as given, does not tie them to states the search reached, and does not show
/// that the records cover every deleted state. It is therefore not a proof that
/// the plan is optimal. Returns the number of records checked.
pub fn replay_bound_witnesses(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    plan: &[BoundChoice],
    multipliers: &[i64],
    denominator: i64,
    witnesses: &[BoundWitness],
    loads: &[u32],
) -> Result<u64, BoundReplayError> {
    let width = capacities.len();
    let mut used = vec![false; families.len()];
    let mut totals = vec![0_u64; width];
    for choice in plan {
        let options = families
            .get(choice.demand as usize)
            .ok_or(BoundReplayError::UnknownJob {
                demand: choice.demand,
                jobs: families.len(),
            })?;
        if std::mem::replace(&mut used[choice.demand as usize], true) {
            return Err(BoundReplayError::Plan(BoundError::DemandReused));
        }
        let option = options
            .get(choice.option as usize)
            .ok_or(BoundReplayError::Plan(BoundError::NotAnOption))?;
        for (total, &load) in totals.iter_mut().zip(option) {
            *total += u64::from(load);
        }
    }
    if totals
        .iter()
        .zip(capacities)
        .any(|(&t, &c)| t > u64::from(c))
    {
        return Err(BoundReplayError::Plan(BoundError::CapacityExceeded));
    }
    let plan_count = plan.len() as u32;
    // Without records there is no bound to rebuild, whatever the problem's
    // size.
    if witnesses.is_empty() {
        return Ok(0);
    }
    let bound = SuffixBound::over(multipliers, denominator, capacities, families)
        .map_err(BoundReplayError::Dual)?;
    let mut residual = vec![0_u32; width];
    for (index, witness) in witnesses.iter().enumerate() {
        let start = witness.load_start as usize;
        let state = loads
            .get(start..start.saturating_add(width))
            .ok_or(BoundReplayError::LoadsOutOfRange { index })?;
        for (coordinate, ((slot, &load), &capacity)) in
            residual.iter_mut().zip(state).zip(capacities).enumerate()
        {
            *slot = capacity
                .checked_sub(load)
                .ok_or(BoundReplayError::OverCapacity { index, coordinate })?;
        }
        if witness.next_demand as usize > families.len() {
            return Err(BoundReplayError::DemandOutOfRange {
                index,
                next_demand: witness.next_demand,
            });
        }
        let replayed = bound.bound_over(denominator, &residual, witness.next_demand as usize);
        if replayed > witness.bound {
            return Err(BoundReplayError::BoundUnderstated {
                index,
                claimed: witness.bound,
                replayed,
            });
        }
        let reach = u64::from(witness.repairs) + u64::from(witness.bound);
        if reach > u64::from(plan_count) {
            return Err(BoundReplayError::CanBeatPlan {
                index,
                reach,
                plan: plan_count,
            });
        }
    }
    Ok(witnesses.len() as u64)
}

#[cfg(test)]
mod tests;
