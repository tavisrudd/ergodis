//! Decides depth first whether any plan is larger than the one at hand.
//!
//! At the count bound's prices, leaving a demand out, or giving it any option
//! but its cheapest, loses a fixed amount of the bound. The bound of a partial
//! plan is therefore the bound of the whole problem less what its decisions
//! lost, whatever their order. A larger plan can lose no more than the bound
//! exceeds it by, the slack, so a decision that loses more than is left is
//! ruled out by one comparison, without a look at the loads.

use super::{
    CountBound, CountBoundCertificate, Governor, Plan, SchedulerError, WeightedRepairProblem,
    WorkPass, NONE,
};

/// Decisions tried between charges of work.
const BLOCK: u64 = 1 << 12;

/// One way to decide a demand.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Decision {
    /// What it loses of the bound, over the bound's denominator. The last
    /// record of each demand loses [`i64::MAX`], more than any slack.
    loss: i64,
    /// The option, or [`NONE`] to leave the demand out.
    option: u32,
    padding: u32,
}

const _: () = assert!(std::mem::size_of::<Decision>() == 16);
const _: () = assert!(std::mem::align_of::<Decision>() == 8);

/// The state before the decision of one position of the order.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Level {
    /// What the decisions from here on may still lose.
    slack: i64,
    /// The next decision to try.
    next: u32,
    /// The demands assigned so far.
    assigned: u32,
    /// The row of `free` that holds the capacity left.
    row: u32,
    /// The first decision.
    first: u32,
    padding: [u32; 2],
}

const _: () = assert!(std::mem::size_of::<Level>() == 32);
const _: () = assert!(std::mem::align_of::<Level>() == 8);

/// A search that can be stopped after any block and continued.
pub(super) struct Descent<'a> {
    problem: &'a WeightedRepairProblem,
    bound: &'a CountBound,
    width: usize,
    denominator: i64,
    /// The demands with an option, those that lose most by any but their best
    /// decision first, so that few decisions near the root are open.
    order: Vec<u32>,
    decisions: Vec<Decision>,
    /// Per option, its loads.
    loads: Vec<u32>,
    levels: Vec<Level>,
    /// Rows of capacity left; row `depth` belongs to the first level at or
    /// after `depth` that a chosen option leads to.
    free: Vec<u32>,
    depth: usize,
    /// The decisions tried.
    tried: u64,
    /// The size of the largest plan so far, and its choices when this search
    /// found it, by position in `order`.
    largest: u32,
    choices: Vec<u32>,
    finished: bool,
}

impl<'a> Descent<'a> {
    /// A search for a plan of more than `plan` demands.
    pub(super) fn new(
        problem: &'a WeightedRepairProblem,
        bound: &'a CountBound,
        plan: usize,
    ) -> Self {
        let width = problem.capacities.len();
        let multipliers = bound.bound.multipliers();
        let denominator = bound.bound.denominator();
        let price = |option| problem.price(multipliers, option) as i64;
        // Per demand with an option: the second least loss, and the decisions
        // by rising loss.
        let mut rows = Vec::with_capacity(problem.families.len());
        for (demand, family) in problem.families.iter().enumerate() {
            let Some(least) = family.options().map(price).min() else {
                continue;
            };
            // What the demand adds to the bound.
            let gain = (denominator - least).max(0);
            let mut row: Vec<Decision> = (family.options())
                .map(|option| (gain - denominator + price(option), option))
                .chain([(gain, NONE), (i64::MAX, NONE)])
                .map(|(loss, option)| Decision {
                    loss,
                    option,
                    padding: 0,
                })
                .collect();
            row.sort_by_key(|decision| decision.loss);
            rows.push((row[1].loss, demand as u32, row));
        }
        rows.sort_by_key(|&(second, demand, _)| (std::cmp::Reverse(second), demand));
        let mut decisions = Vec::new();
        let mut levels = Vec::with_capacity(rows.len() + 1);
        for (_, _, row) in &rows {
            levels.push(Level {
                first: decisions.len() as u32,
                next: decisions.len() as u32,
                ..Level::default()
            });
            decisions.extend_from_slice(row);
        }
        levels.push(Level::default());
        let mut free = vec![0; levels.len() * width];
        free[..width].copy_from_slice(&problem.capacities);
        let whole = bound.bound.numerator(&problem.capacities);
        levels[0].slack = whole - (plan as i64 + 1) * denominator;
        Self {
            problem,
            bound,
            width,
            denominator,
            order: rows.iter().map(|&(_, demand, _)| demand).collect(),
            decisions,
            loads: (0..problem.option_count)
                .flat_map(|option| problem.option_load_box(option))
                .collect(),
            finished: levels[0].slack < 0,
            levels,
            free,
            depth: 0,
            tried: 0,
            largest: plan as u32,
            choices: vec![NONE; rows.len()],
        }
    }

    /// Tries up to `most` more decisions, charging them to `governor` as they
    /// are made. Returns whether no plan is larger than the largest so far.
    pub(super) fn run(
        &mut self,
        most: u64,
        governor: &mut Governor,
    ) -> Result<bool, SchedulerError> {
        governor.enter(WorkPass::Descent);
        let end = self.tried.saturating_add(most);
        while !self.finished && self.tried < end {
            // The first decision past the work limit ends its block.
            let left = (governor.limit.saturating_sub(governor.used)).saturating_add(1);
            let before = self.tried;
            self.advance(BLOCK.min(end - before).min(left));
            governor.charge::<true>(self.tried - before)?;
        }
        Ok(self.finished)
    }

    /// Tries `count` decisions, or fewer when the search finishes.
    fn advance(&mut self, count: u64) {
        let width = self.width;
        let demands = self.order.len();
        let end = self.tried + count;
        let mut depth = self.depth;
        while self.tried < end {
            if depth == demands {
                // Capacity that nothing uses still has its price in the
                // slack, so what is left does not show a larger plan.
                if self.levels[depth].assigned > self.largest {
                    self.keep(depth);
                    if self.finished {
                        break;
                    }
                }
                depth -= 1;
                continue;
            }
            let level = self.levels[depth];
            let decision = self.decisions[level.next as usize];
            if decision.loss > level.slack {
                self.levels[depth].next = level.first;
                if depth == 0 {
                    self.finished = true;
                    break;
                }
                depth -= 1;
                continue;
            }
            self.levels[depth].next += 1;
            self.tried += 1;
            let below = &mut self.levels[depth + 1];
            below.slack = level.slack - decision.loss;
            below.assigned = level.assigned;
            below.row = level.row;
            if decision.option != NONE {
                let row = depth + 1;
                let (above, here) = self.free.split_at_mut(row * width);
                let from = level.row as usize * width;
                let start = decision.option as usize * width;
                let loads = &self.loads[start..start + width];
                let mut fits = true;
                for ((left, &free), &load) in here.iter_mut().zip(&above[from..]).zip(loads) {
                    fits &= load <= free;
                    *left = free.wrapping_sub(load);
                }
                if !fits {
                    continue;
                }
                below.assigned += 1;
                below.row = row as u32;
            }
            depth += 1;
        }
        self.depth = depth;
    }

    /// Keeps the plan that the levels above `depth` decide, and asks for a
    /// larger one from here on.
    #[cold]
    fn keep(&mut self, depth: usize) {
        self.depth = depth;
        self.raise(self.levels[depth].assigned as usize);
        for (choice, level) in self.choices.iter_mut().zip(&self.levels) {
            *choice = self.decisions[level.next as usize - 1].option;
        }
    }

    /// Asks for a plan of more than `plan` demands from here on, when that is
    /// more than the largest so far.
    pub(super) fn raise(&mut self, plan: usize) {
        let raise = (plan as i64 - i64::from(self.largest)).max(0) * self.denominator;
        self.largest = self.largest.max(plan as u32);
        for level in &mut self.levels[..=self.depth] {
            level.slack -= raise;
        }
        self.finished |= self.levels[0].slack < 0;
        if raise != 0 {
            self.choices.fill(NONE);
        }
    }

    /// The number of demands of the largest plan, whoever found it.
    pub(super) fn largest(&self) -> u32 {
        self.largest
    }

    /// The largest plan, when this search found it, in demand order.
    pub(super) fn plan(&self) -> Option<Plan> {
        let choices = self.order.iter().copied().zip(self.choices.iter().copied());
        let mut plan: Plan = choices.filter(|&(_, option)| option != NONE).collect();
        plan.sort_unstable();
        (!plan.is_empty()).then_some(plan)
    }

    /// The record that no plan is larger than the largest: the bound alone
    /// when that is enough, and otherwise the order, from which
    /// [`WeightedRepairProblem::replay_count_bounds`] repeats the search.
    pub(super) fn certificate(&self) -> CountBoundCertificate {
        let (most, prices) = self.bound.whole(&self.problem.capacities);
        if self.largest as usize >= most {
            return self.problem.whole_bound_record(&prices, most);
        }
        // The replay wants every demand; those without an option come last.
        let mut order = self.order.clone();
        let families = self.problem.families.iter().enumerate();
        order.extend(
            families
                .filter(|(_, family)| family.option_len == 0)
                .map(|(demand, _)| demand as u32),
        );
        CountBoundCertificate {
            multipliers: prices.multipliers,
            denominator: prices.denominator,
            order: order.into(),
            exhausted: self.tried.max(1),
            ..CountBoundCertificate::default()
        }
    }
}

#[cfg(test)]
mod tests;
