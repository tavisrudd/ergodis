//! Looks for a plan of a given number of demands among choices that need not
//! fit.
//!
//! The search holds that number of demands at an option each, from the start
//! to the end, and lets their loads pass the capacities. Each step takes one
//! demand off a resource that is overfull, by the change that lowers the
//! weighted excess most, or raises it least: another option of the demand,
//! another demand instead, or an exchange of places with another demand. A
//! demand just moved stays for a few steps, and a resource that stays
//! overfull weighs more and more, which leads the search out of dead ends.
//!
//! A plan it returns fits, but that no plan is found proves nothing. A fixed
//! generator makes the choices, so a problem always gives the same plan.
//!
//! The work of the search is every demand it visits and every load it reads,
//! whether or not a move comes of them, so a limit on the work is one on the
//! time.

use rustc_hash::FxHashMap;

use super::improve::Random;
use super::{Governor, Plan, WeightedRepairProblem, WorkPass, NONE};

/// Work between charges, at most. A step that takes this much makes the best
/// of the moves it has scored.
const BLOCK: u64 = 1 << 12;
/// Work charged for a step, beside its loops over demands, and for each demand
/// whose moves it scores, beside its loops over those.
const STEP_WORK: u64 = 32;
const DEMAND_WORK: u64 = 8;
/// The least weight of a resource.
const LEAST_WEIGHT: u32 = 16;
/// The weight at which all weights are divided by four.
const MOST_WEIGHT: u32 = 1 << 14;
/// The least number of steps for which a moved demand stays.
const LEAST_STAY: u64 = 4;
/// The number of different stays, each longer by one step.
const STAYS: usize = 8;

/// A load of an option on a resource that it uses. Loads and their sums over
/// [`MAX_BOUND_DEMANDS`](super::MAX_BOUND_DEMANDS) demands are whole numbers
/// below 2^44, which `f64` holds exactly.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Load {
    amount: f64,
    resource: u32,
    padding: u32,
}

const _: () = assert!(std::mem::size_of::<Load>() == 16);
const _: () = assert!(std::mem::align_of::<Load>() == 8);

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct ResourceState {
    /// The load of all demands held.
    used: f64,
    /// The same without the demand that the current moves take away.
    without: f64,
    capacity: f64,
    /// What a unit of excess costs: the resource's weight over its capacity.
    rate: f64,
}

const _: () = assert!(std::mem::size_of::<ResourceState>() == 32);
const _: () = assert!(std::mem::align_of::<ResourceState>() == 8);

impl ResourceState {
    /// The cost of `load`. The comparison compiles to a maximum, without a
    /// branch, because its outcome is hard to predict.
    #[inline(always)]
    fn cost(&self, load: f64) -> f64 {
        let excess = load - self.capacity;
        (if excess > 0.0 { excess } else { 0.0 }) * self.rate
    }

    /// The change of cost when `more` is added to the load without the
    /// demand taken away.
    #[inline(always)]
    fn added(&self, more: f64) -> f64 {
        self.cost(self.without + more) - self.cost(self.without)
    }
}

/// What a demand holds.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Held {
    /// The first step that may move the demand again.
    free_from: u64,
    /// The option held, or [`NONE`].
    option: u32,
    /// The demand's options.
    first: u32,
    end: u32,
    /// Where the demand is in the list of those left out, when it is.
    left_out: u32,
    /// Whether two of the options are at different places.
    exchanges: bool,
    padding: [u8; 7],
}

const _: () = assert!(std::mem::size_of::<Held>() == 32);
const _: () = assert!(std::mem::align_of::<Held>() == 8);

/// A demand with its option at some place.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Guest {
    demand: u32,
    option: u32,
}

const _: () = assert!(std::mem::size_of::<Guest>() == 8);
const _: () = assert!(std::mem::align_of::<Guest>() == 4);

/// A change of one demand or two that keeps the number of demands.
#[derive(Clone, Copy, Debug)]
struct Move {
    /// The change of cost.
    score: f64,
    demand: u32,
    /// The demand's new option, or [`NONE`] to leave it out.
    option: u32,
    /// The demand that changes too, or [`NONE`].
    partner: u32,
    partner_option: u32,
}

/// What a step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// So much work, and the best move that it scored, if any.
    Worked(u64),
    /// So much work to see that no change is possible.
    Stuck(u64),
}

/// Lists of items for a number of keys, one after the other.
struct Lists<T> {
    /// Where the list of each key starts, and the end.
    starts: Vec<u32>,
    items: Vec<T>,
}

impl<T: Copy> Lists<T> {
    /// The lists of `count` keys, each with its items of `pairs` in order.
    fn new(count: usize, mut pairs: Vec<(u32, T)>) -> Self {
        let mut starts = vec![0; count + 1];
        for &(key, _) in &pairs {
            starts[key as usize + 1] += 1;
        }
        for key in 0..count {
            starts[key + 1] += starts[key];
        }
        pairs.sort_by_key(|&(key, _)| key);
        let items = pairs.into_iter().map(|(_, item)| item).collect();
        Self { starts, items }
    }

    #[inline(always)]
    fn of(&self, key: u32) -> &[T] {
        let key = key as usize;
        &self.items[self.starts[key] as usize..self.starts[key + 1] as usize]
    }
}

/// A choice of options under change, with every buffer sized before the first
/// step.
struct Search {
    /// Per option its loads that are not zero, by ascending resource.
    rows: Lists<Load>,
    /// Per option the resources that it loads, a bit for each.
    loaded: Vec<u64>,
    /// Per option its place: options that load the same resources share one.
    places: Vec<u32>,
    /// The number of places, or zero when there are too many for exchanges.
    place_count: usize,
    /// Per demand and place, the demand's first option there or [`NONE`].
    at_place: Vec<u32>,
    /// Per place the demands with an option there and one elsewhere.
    guests: Lists<Guest>,
    /// Per resource the demands with an option that loads it.
    users: Lists<u32>,
    resources: Vec<ResourceState>,
    weights: Vec<u32>,
    /// The number of resources whose load passes the capacity.
    overfull: usize,
    demands: Vec<Held>,
    /// The demands that have an option and hold none.
    left_out: Vec<u32>,
    /// The number of the step.
    time: u64,
    /// Whether a demand moved since the last step without a move.
    moved: bool,
    random: Random,
    /// Rounds of the loops over demands, counted apart from the work.
    #[cfg(test)]
    visits: u64,
}

impl Search {
    /// The choices of `plan`. Reads every load of the problem.
    fn new(problem: &WeightedRepairProblem, plan: &[(u32, u32)]) -> Self {
        let (demands, width) = (problem.families.len(), problem.capacities.len());
        let options = problem.option_count as usize;
        let mut loads = Vec::new();
        let mut loaded = Vec::with_capacity(options);
        let mut places = Vec::with_capacity(options);
        let mut known = FxHashMap::default();
        for option in 0..problem.option_count {
            let mut mask = 0_u64;
            for resource in 0..width {
                let amount = problem.option_load_coordinate(option, resource);
                if amount != 0 {
                    mask |= 1 << resource;
                    let load = Load {
                        amount: f64::from(amount),
                        resource: resource as u32,
                        padding: 0,
                    };
                    loads.push((option, load));
                }
            }
            let next = known.len() as u32;
            loaded.push(mask);
            places.push(*known.entry(mask).or_insert(next));
        }
        // With many places the table would be mostly empty, and so would the
        // exchanges be.
        let place_count = match known.len() as u64 * demands as u64 {
            cells if cells <= 4 * options as u64 => known.len(),
            _ => 0,
        };
        let mut at_place = vec![NONE; demands * place_count];
        let mut guests = Vec::new();
        let mut users = Vec::new();
        let mut held = Vec::with_capacity(demands);
        let mut left_out = Vec::with_capacity(demands);
        for (demand, family) in problem.families.iter().enumerate() {
            let demand = demand as u32;
            let family = family.options();
            let place = |option: u32| places[option as usize];
            let exchanges = place_count != 0
                && (family.clone()).any(|option| place(option) != place(family.start));
            if place_count != 0 {
                let row = &mut at_place[demand as usize * place_count..][..place_count];
                for option in family.clone() {
                    let first = &mut row[place(option) as usize];
                    if *first == NONE {
                        *first = option;
                        if exchanges {
                            guests.push((place(option), Guest { demand, option }));
                        }
                    }
                }
            }
            let mut mask = (family.clone()).fold(0, |mask, option| mask | loaded[option as usize]);
            while mask != 0 {
                users.push((mask.trailing_zeros(), demand));
                mask &= mask - 1;
            }
            held.push(Held {
                free_from: 0,
                option: NONE,
                first: family.start,
                end: family.end,
                left_out: left_out.len() as u32,
                exchanges,
                padding: [0; 7],
            });
            if !family.is_empty() {
                left_out.push(demand);
            }
        }
        let resource = |&capacity: &u32| ResourceState {
            used: 0.0,
            without: 0.0,
            capacity: f64::from(capacity),
            rate: rate(LEAST_WEIGHT, f64::from(capacity)),
        };
        let mut search = Self {
            rows: Lists::new(options, loads),
            loaded,
            guests: Lists::new(place_count, guests),
            places,
            place_count,
            at_place,
            users: Lists::new(width, users),
            resources: problem.capacities.iter().map(resource).collect(),
            weights: vec![LEAST_WEIGHT; width],
            overfull: 0,
            demands: held,
            left_out,
            time: 0,
            moved: false,
            random: Random::new(),
            #[cfg(test)]
            visits: 0,
        };
        for &(demand, option) in plan {
            search.set(demand, option);
        }
        search
    }

    /// Whether every load is within its capacity.
    #[inline(always)]
    fn fits(&self) -> bool {
        self.overfull == 0
    }

    /// The choices, as (demand, option) pairs in demand order.
    fn plan(&self) -> Plan {
        let held = self.demands.iter().enumerate();
        held.filter(|(_, held)| held.option != NONE)
            .map(|(demand, held)| (demand as u32, held.option))
            .collect()
    }

    /// Gives `demand` the option `option`, or none.
    #[inline(always)]
    fn set(&mut self, demand: u32, option: u32) {
        let held = &mut self.demands[demand as usize];
        let before = std::mem::replace(&mut held.option, option);
        if before == NONE && option != NONE {
            let at = held.left_out;
            self.left_out.swap_remove(at as usize);
            if let Some(&last) = self.left_out.get(at as usize) {
                self.demands[last as usize].left_out = at;
            }
        } else if before != NONE && option == NONE {
            held.left_out = self.left_out.len() as u32;
            self.left_out.push(demand);
        }
        for (option, sign) in [(before, -1.0), (option, 1.0)] {
            if option == NONE {
                continue;
            }
            for load in self.rows.of(option) {
                let resource = &mut self.resources[load.resource as usize];
                self.overfull -= usize::from(resource.used > resource.capacity);
                resource.used += sign * load.amount;
                resource.without = resource.used;
                self.overfull += usize::from(resource.used > resource.capacity);
            }
        }
    }

    /// Adds a demand at the option that costs least. Returns whether there
    /// was one. Reads each option of the demands left out.
    fn add(&mut self) -> bool {
        let mut best = (f64::INFINITY, NONE, NONE);
        for &demand in &self.left_out {
            let held = self.demands[demand as usize];
            for option in held.first..held.end {
                let (cost, _) = self.added(option);
                if cost < best.0 {
                    best = (cost, demand, option);
                }
            }
        }
        if best.1 != NONE {
            self.set(best.1, best.2);
        }
        best.1 != NONE
    }

    /// The change of cost when `option` is added, and the work of finding it.
    #[inline(always)]
    fn added(&self, option: u32) -> (f64, u64) {
        let row = self.rows.of(option);
        let mut cost = 0.0;
        for load in row {
            cost += self.resources[load.resource as usize].added(load.amount);
        }
        (cost, 1 + row.len() as u64)
    }

    /// The change of cost when `option` replaces `other`, which loads the
    /// same resources.
    #[inline(always)]
    fn replaced(&self, option: u32, other: u32) -> f64 {
        let mut cost = 0.0;
        for (load, less) in self.rows.of(option).iter().zip(self.rows.of(other)) {
            let resource = &self.resources[load.resource as usize];
            cost += resource.added(load.amount - less.amount);
        }
        cost
    }

    /// One of the overfull resources, each as likely.
    #[inline(always)]
    fn an_overfull_resource(&mut self) -> Option<u32> {
        let mut found = None;
        let mut count = 0;
        for (index, resource) in self.resources.iter().enumerate() {
            if resource.used > resource.capacity {
                count += 1;
                if self.random.below(count) == 0 {
                    found = Some(index as u32);
                }
            }
        }
        found
    }

    /// Sets the loads without `option`, which a demand holds, and returns the
    /// change of cost when it goes.
    #[inline(always)]
    fn take_away(&mut self, option: u32) -> f64 {
        let mut cost = 0.0;
        for load in self.rows.of(option) {
            let resource = &mut self.resources[load.resource as usize];
            resource.without = resource.used - load.amount;
            cost += resource.cost(resource.without) - resource.cost(resource.used);
        }
        cost
    }

    /// Sets the loads with `option` again.
    #[inline(always)]
    fn put_back(&mut self, option: u32) {
        for load in self.rows.of(option) {
            let resource = &mut self.resources[load.resource as usize];
            resource.without = resource.used;
        }
    }

    /// Counts a round of a loop over demands, for tests.
    #[inline(always)]
    fn visit(&mut self) {
        #[cfg(test)]
        {
            self.visits += 1;
        }
    }

    /// Scores moves that take a demand off an overfull resource until all are
    /// scored or the work passes `most`, which it does by less than the loads
    /// of two options, and makes the best.
    fn step(&mut self, most: u64) -> Step {
        let Some(overfull) = self.an_overfull_resource() else {
            return Step::Worked(0);
        };
        self.time += 1;
        let mut work = STEP_WORK + self.resources.len() as u64;
        let mut best = Move {
            score: f64::INFINITY,
            demand: NONE,
            option: NONE,
            partner: NONE,
            partner_option: NONE,
        };
        let start = self.users.starts[overfull as usize] as usize;
        let count = self.users.of(overfull).len();
        let first = self.random.below(count.max(1));
        let mut all = false;
        'work: {
            for at in (first..count).chain(0..first) {
                self.visit();
                work += 1;
                if work >= most {
                    break 'work;
                }
                let demand = self.users.items[start + at];
                let held = self.demands[demand as usize];
                if held.option == NONE || self.loaded[held.option as usize] >> overfull & 1 == 0 {
                    continue;
                }
                work += DEMAND_WORK;
                let gone = self.take_away(held.option);
                let done = self.score_moves(demand, held, gone, most, &mut work, &mut best);
                self.put_back(held.option);
                if !done {
                    break 'work;
                }
            }
            all = true;
        }
        if best.demand == NONE {
            if !all {
                return Step::Worked(work);
            }
            // Every change waits for a demand to be free, or there is none.
            self.time += LEAST_STAY + STAYS as u64;
            return match std::mem::take(&mut self.moved) {
                true => Step::Worked(work),
                false => Step::Stuck(work),
            };
        }
        if best.score >= 0.0 {
            self.raise_weights();
        }
        for (demand, option) in [
            (best.demand, best.option),
            (best.partner, best.partner_option),
        ] {
            if demand != NONE {
                self.set(demand, option);
                let stay = LEAST_STAY + self.random.below(STAYS) as u64;
                self.demands[demand as usize].free_from = self.time + stay;
            }
        }
        self.moved = true;
        Step::Worked(work)
    }

    /// Scores the moves of `demand`, which holds `held` and whose loads are
    /// taken away at a change of cost of `gone`. Returns whether all of them
    /// were scored before `work` passed `most`.
    #[inline(always)]
    fn score_moves(
        &mut self,
        demand: u32,
        held: Held,
        gone: f64,
        most: u64,
        work: &mut u64,
        best: &mut Move,
    ) -> bool {
        let time = self.time;
        let mut consider = |random: &mut Random, score: f64, option, partner, partner_option| {
            if score < best.score || (score == best.score && random.next() >> 63 == 0) {
                *best = Move {
                    score,
                    demand,
                    option,
                    partner,
                    partner_option,
                };
            }
        };
        let free = held.free_from <= time;
        if free {
            for option in held.first..held.end {
                if option != held.option {
                    let (cost, loads) = self.added(option);
                    consider(&mut self.random, gone + cost, option, NONE, NONE);
                    *work += loads;
                }
                if *work >= most {
                    return false;
                }
            }
        }
        // A demand left out comes in.
        let count = self.left_out.len();
        let first = self.random.below(count.max(1));
        for at in (first..count).chain(0..first) {
            self.visit();
            *work += 1;
            let partner = self.left_out[at];
            let theirs = self.demands[partner as usize];
            if free || theirs.free_from <= time {
                for option in theirs.first..theirs.end {
                    let (cost, loads) = self.added(option);
                    consider(&mut self.random, gone + cost, NONE, partner, option);
                    *work += loads;
                    if *work >= most {
                        return false;
                    }
                }
            }
            if *work >= most {
                return false;
            }
        }
        if !held.exchanges {
            return true;
        }
        // Two demands exchange places.
        let place = self.places[held.option as usize];
        let start = self.guests.starts[place as usize] as usize;
        let count = self.guests.of(place).len();
        let first = self.random.below(count.max(1));
        for at in (first..count).chain(0..first) {
            self.visit();
            *work += 1;
            if *work >= most {
                return false;
            }
            let guest = self.guests.items[start + at];
            let theirs = self.demands[guest.demand as usize];
            if theirs.option == NONE || !(free || theirs.free_from <= time) {
                continue;
            }
            // This also passes over the demand itself.
            let there = self.places[theirs.option as usize];
            if there == place {
                continue;
            }
            let option = self.at_place[demand as usize * self.place_count + there as usize];
            if option == NONE {
                continue;
            }
            // Exact when the two places have no resource in common, and
            // otherwise a guess; the loads are kept exactly.
            let (cost, loads) = self.added(guest.option);
            let score = gone + self.replaced(option, theirs.option) + cost;
            consider(&mut self.random, score, option, guest.demand, guest.option);
            *work += loads + self.rows.of(option).len() as u64;
        }
        true
    }

    /// Makes the overfull resources weigh more.
    #[inline(always)]
    fn raise_weights(&mut self) {
        let mut most = 0;
        for (weight, resource) in self.weights.iter_mut().zip(&mut self.resources) {
            if resource.used > resource.capacity {
                *weight += 1 + *weight / 16;
                resource.rate = rate(*weight, resource.capacity);
            }
            most = most.max(*weight);
        }
        if most > MOST_WEIGHT {
            for (weight, resource) in self.weights.iter_mut().zip(&mut self.resources) {
                *weight = (*weight / 4).max(LEAST_WEIGHT);
                resource.rate = rate(*weight, resource.capacity);
            }
        }
    }
}

/// The cost of a unit of excess on a resource of `capacity`.
#[inline(always)]
fn rate(weight: u32, capacity: f64) -> f64 {
    f64::from(weight) / capacity.max(1.0)
}

impl WeightedRepairProblem {
    /// A plan of `target` demands that fits, looked for from `plan`, which
    /// fits and has fewer, or `None` when `work` or a limit of `governor` ends
    /// the search first. All the work is charged to `governor`. It keeps
    /// refusing after a limit, so the caller sees a stop at its next charge,
    /// and a plan found by the last work before the stop is not lost.
    ///
    /// The problem has at most [`MAX_BOUND_DEMANDS`](super::MAX_BOUND_DEMANDS)
    /// demands and [`MAX_BOUND_RESOURCES`](super::MAX_BOUND_RESOURCES)
    /// resources.
    #[cold]
    pub(super) fn plan_of(
        &self,
        target: usize,
        plan: &[(u32, u32)],
        work: u64,
        governor: &mut Governor,
    ) -> Option<Plan> {
        governor.enter(WorkPass::Target);
        // One pass over the loads makes the lists, and one more adds a demand.
        // A load counts twice here, for a pass also writes, or reads less in
        // order than a step does.
        let passes = 1 + target.saturating_sub(plan.len()) as u64;
        let start = self.pass_work().saturating_mul(2 * passes);
        if start > work {
            return None;
        }
        // The first work past the limit ends a block.
        let limit =
            |governor: &Governor| (governor.limit.saturating_sub(governor.used)).saturating_add(1);
        let block = start.min(limit(governor));
        governor.charge::<true>(block).ok()?;
        let mut search = Search::new(self, plan);
        for _ in plan.len()..target {
            if !search.add() {
                return None;
            }
        }
        let mut left = work - start;
        while !search.fits() && left != 0 {
            let (done, stuck) = match search.step(BLOCK.min(left).min(limit(governor))) {
                Step::Worked(done) => (done, false),
                Step::Stuck(done) => (done, true),
            };
            left = left.saturating_sub(done);
            if governor.charge::<true>(done).is_err() || stuck {
                break;
            }
        }
        #[cfg(test)]
        {
            governor.visits += search.visits;
        }
        search.fits().then(|| search.plan())
    }
}

#[cfg(test)]
mod tests;
