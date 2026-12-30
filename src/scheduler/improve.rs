//! Improves a plan before a search: take a few demands out, put in as many as
//! fit, and keep the result unless it is smaller.
//!
//! The plan only has to fit, so nothing here affects what is proved. A fixed
//! generator makes the choices, so a problem always gives the same plan.

use super::{Plan, Ranking, WeightedRepairProblem, NONE};

/// The most demands one round takes out.
const MOST_REMOVED: usize = 3;
/// Fraction bits of an option's price in units of one demand.
const PRICE_BITS: u32 = 16;
/// Largest price kept, so that a varied price fits 64 bits.
const MOST_PRICE: i128 = 1 << 32;
/// A round raises the price of each option by a random share below one half,
/// in steps of one over twice this number.
const PRICE_STEPS: u64 = 1 << 10;

/// Marsaglia's xorshift generator with 64 bits of state.
pub(super) struct Random(u64);

impl Random {
    /// The generator that every plan search starts from.
    pub(super) fn new() -> Self {
        Self(0x9E37_79B9_7F4A_7C15)
    }

    pub(super) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number below `most`, which is not zero and fits 32 bits.
    pub(super) fn below(&mut self, most: usize) -> usize {
        (((self.next() >> 32) * most as u64) >> 32) as usize
    }
}

/// A plan under change, with every buffer sized before the first round.
struct Improver<'a> {
    problem: &'a WeightedRepairProblem,
    width: usize,
    /// The demands by ascending cheapest option.
    order: &'a [u32],
    /// Per option, its loads.
    loads: Vec<u32>,
    /// Per option, its price.
    prices: Vec<u64>,
    /// The capacity left.
    free: Vec<u32>,
    /// Per demand, its option or [`NONE`].
    chosen: Vec<u32>,
    /// The demands that have an option.
    placed: Vec<u32>,
    /// Per demand, the last round that found no option for it.
    refused: Vec<u32>,
    random: Random,
    /// The options examined so far.
    examined: u64,
}

impl<'a> Improver<'a> {
    fn new(
        problem: &'a WeightedRepairProblem,
        plan: &[(u32, u32)],
        ranking: Ranking<'a>,
        shift: u32,
    ) -> Self {
        let width = problem.capacities.len();
        let demands = problem.families.len();
        let options = 0..problem.option_count;
        let mut improver = Self {
            problem,
            width,
            order: ranking.order,
            loads: (options.clone())
                .flat_map(|option| problem.option_load_box(option))
                .collect(),
            prices: options
                .map(|option| {
                    let price = problem.price(ranking.multipliers, option);
                    ((price << PRICE_BITS) >> shift).min(MOST_PRICE) as u64 + 1
                })
                .collect(),
            free: problem.capacities.to_vec(),
            chosen: vec![NONE; demands],
            placed: Vec::with_capacity(demands),
            refused: vec![0; demands],
            random: Random::new(),
            examined: 0,
        };
        for &(demand, option) in plan {
            improver.place(demand, option);
        }
        improver
    }

    fn loads(&self, option: u32) -> &[u32] {
        let start = option as usize * self.width;
        &self.loads[start..start + self.width]
    }

    fn place(&mut self, demand: u32, option: u32) {
        let start = option as usize * self.width;
        for (free, load) in self.free.iter_mut().zip(&self.loads[start..]) {
            *free -= load;
        }
        self.chosen[demand as usize] = option;
        self.placed.push(demand);
    }

    /// Takes out the demand at `index` of `placed`.
    fn remove(&mut self, index: usize) -> (u32, u32) {
        let demand = self.placed.swap_remove(index);
        let option = std::mem::replace(&mut self.chosen[demand as usize], NONE);
        let start = option as usize * self.width;
        for (free, load) in self.free.iter_mut().zip(&self.loads[start..]) {
            *free += load;
        }
        (demand, option)
    }

    /// The option of `demand` that fits at the least price, each price raised
    /// by a random share.
    fn cheapest_fit(&mut self, demand: u32) -> Option<u32> {
        let mut best = None;
        let mut least = u64::MAX;
        for option in self.problem.families[demand as usize].options() {
            self.examined += 1;
            let loads = self.loads(option);
            if loads.iter().zip(&self.free).any(|(load, free)| load > free) {
                continue;
            }
            let raise = self.random.next() % PRICE_STEPS;
            let price = self.prices[option as usize] * (2 * PRICE_STEPS + raise);
            if price < least {
                least = price;
                best = Some(option);
            }
        }
        best
    }

    /// One round: out with up to [`MOST_REMOVED`] demands, and in with those
    /// that fit, in two passes by ascending price of which the first leaves
    /// out about half. Undone when it leaves fewer demands.
    fn round(&mut self, round: u32) {
        let mut removed = [(NONE, NONE); MOST_REMOVED];
        let before = self.placed.len();
        let count = match before {
            0 => 0,
            _ => 1 + self.random.below(MOST_REMOVED.min(before)),
        };
        for slot in &mut removed[..count] {
            let index = self.random.below(self.placed.len());
            *slot = self.remove(index);
        }
        let kept = self.placed.len();
        for all in [false, true] {
            for index in 0..self.order.len() {
                let demand = self.order[index];
                if self.chosen[demand as usize] != NONE || self.refused[demand as usize] == round {
                    continue;
                }
                if !all && self.random.next() >> 63 == 0 {
                    continue;
                }
                match self.cheapest_fit(demand) {
                    Some(option) => self.place(demand, option),
                    None => self.refused[demand as usize] = round,
                }
            }
        }
        if self.placed.len() < before {
            while self.placed.len() > kept {
                self.remove(self.placed.len() - 1);
            }
            for &(demand, option) in &removed[..count] {
                self.place(demand, option);
            }
        }
    }

    /// Rounds until the plan has `most` demands or `work` load comparisons
    /// and demand visits are spent. A round never leaves a smaller plan, so
    /// the last plan is the largest.
    fn run(&mut self, most: usize, work: u64) {
        for round in 1..=u32::MAX {
            let visits = u64::from(round) * self.order.len() as u64;
            let spent = visits.saturating_add(self.examined * self.width as u64);
            if self.placed.len() >= most || spent >= work {
                break;
            }
            self.round(round);
        }
    }
}

impl WeightedRepairProblem {
    /// A plan at least as large as `plan`, found by rounds of removing and
    /// adding demands until it has `most` or `work` runs out, and the options
    /// examined. `ranking` has prices over two to the power `shift`.
    #[cold]
    pub(super) fn improved_plan(
        &self,
        plan: &[(u32, u32)],
        ranking: Ranking<'_>,
        shift: u32,
        most: usize,
        work: u64,
    ) -> (Plan, u64) {
        let mut improver = Improver::new(self, plan, ranking, shift);
        improver.run(most, work);
        let chosen = improver.chosen.iter().enumerate();
        let plan = chosen
            .filter(|&(_, &option)| option != NONE)
            .map(|(demand, &option)| (demand as u32, option));
        (plan.collect(), improver.examined)
    }
}

#[cfg(test)]
mod tests;
