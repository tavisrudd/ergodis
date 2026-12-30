//! Evaluation of a grounded source without a list of its products.
//!
//! `WeightedRulePlan` keeps every product and improves values in rounds. Its
//! memory grows with the products, and its time with the products times the
//! rounds. Here a fact is settled once, in order of its cost and then of the
//! height of its derivation. A product adds two costs that are not negative
//! and one to the larger height, so it never comes before its factors in this
//! order, and the first unsettled fact in the order has its final value. This
//! is Knuth's generalization of Dijkstra's algorithm. A product is tried when
//! one of its factors settles, so at most twice, whatever the costs are.
//!
//! The height is the least one among the derivations of least cost. It is the
//! round in which `WeightedRulePlan` reaches the value, so both give the same
//! certificate with values and rounds. Their support certificates differ in
//! the choice between equal derivations.

use crate::{lift, unlift};
use ergodis_contract::datalog::Slot;
use ergodis_contract::rule_contract::{Certificate, Error, Program};
use ergodis_contract::support::SupportCertificate;
use ergodis_contract::unlisted::{self, PlacedAtom, PlacedRule, Unlisted};
use std::cmp::Reverse;

/// The number, output, left factor and right factor of a product.
type Product = [u32; 4];

fn moved(from: Product, step: Product, labels: u32) -> Product {
    std::array::from_fn(|i| from[i] + step[i] * labels)
}

/// The products of a rule: `first` with label 0 for every variable, and what
/// one label more for each variable adds. An unused variable adds nothing.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(64))]
struct Lines {
    first: Product,
    steps: [Product; 3],
}
const _: () = assert!(size_of::<Lines>() == 64 && align_of::<Lines>() == 64);

/// An occurrence of a relation as a factor of a rule.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Use {
    terms: [Slot; 3],
    rule: u32,
    arity: u32,
}
const _: () = assert!(size_of::<Use>() == 32 && align_of::<Use>() == 4);

/// The slots of a relation that is a factor, and its range in the uses.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Span {
    start: u32,
    end: u32,
    first_use: u32,
    last_use: u32,
}
const _: () = assert!(size_of::<Span>() == 16 && align_of::<Span>() == 4);

/// A fact that has a derivation but is not settled.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Entry {
    cost: u32,
    height: u32,
    slot: u32,
    witness: u32,
}
const _: () = assert!(size_of::<Entry>() == 16 && align_of::<Entry>() == 4);

impl Entry {
    fn key(&self) -> u64 {
        u64::from(self.cost) << 32 | u64::from(self.height)
    }
}

const ABSENT: u32 = u32::MAX;

#[derive(Debug)]
pub struct OrderedPlan {
    source: Program,
    equations: Unlisted,
    lines: Vec<Lines>,
    uses: Vec<Use>,
    spans: Vec<Span>,
}

/// The storage of one evaluation, sized by the slots alone.
#[derive(Debug)]
pub struct OrderedWorkspace {
    /// Settled min-plus costs, `ABSENT` until then.
    values: Vec<u32>,
    heights: Vec<u32>,
    witnesses: Vec<u32>,
    /// A binary heap by `Entry::key`, and the place of each slot in it.
    heap: Vec<Entry>,
    places: Vec<u32>,
}

fn lines(rule: &PlacedRule, domain: u32) -> Lines {
    let mut lines = Lines {
        first: [
            rule.first,
            rule.head.start,
            rule.left.start,
            rule.right.start,
        ],
        steps: [[0; 4]; 3],
    };
    for variable in 0..rule.variables {
        let later = rule.variables - 1 - variable;
        lines.steps[usize::from(variable)][0] = domain.pow(later.into());
    }
    for (part, atom) in [(1, &rule.head), (2, &rule.left), (3, &rule.right)] {
        for (index, term) in atom.terms[..atom.arity.into()].iter().enumerate() {
            let weight = domain.pow(u32::from(atom.arity) - 1 - index as u32);
            match *term {
                Slot::Constant(label) => lines.first[part] += label * weight,
                Slot::Variable(variable) => {
                    lines.steps[usize::from(variable)][part] += weight;
                }
            }
        }
    }
    lines
}

impl OrderedPlan {
    pub fn new(source: Program) -> Result<Self, Error> {
        let equations = unlisted::admit(&source)?;
        let domain = equations.domain();
        let rules = equations.rules();
        let lines = rules.iter().map(|rule| lines(rule, domain)).collect();
        let factor = |rule: usize, atom: PlacedAtom| {
            let place = Use {
                terms: atom.terms,
                rule: rule as u32,
                arity: atom.arity.into(),
            };
            (atom.start, place)
        };
        let unit = equations.inputs().len() as u32 - 1;
        let factors = rules.iter().enumerate();
        let mut factors: Vec<(u32, Use)> = factors
            .flat_map(|(index, rule)| [factor(index, rule.left), factor(index, rule.right)])
            .filter(|&(start, _)| start != unit)
            .collect();
        factors.sort_by_key(|&(start, _)| start);
        let mut spans: Vec<Span> = Vec::new();
        for (index, &(start, place)) in factors.iter().enumerate() {
            let next = index as u32 + 1;
            match spans.last_mut() {
                Some(span) if span.start == start => span.last_use = next,
                _ => spans.push(Span {
                    start,
                    end: start + domain.pow(place.arity),
                    first_use: index as u32,
                    last_use: next,
                }),
            }
        }
        Ok(Self {
            source,
            lines,
            uses: factors.into_iter().map(|(_, place)| place).collect(),
            spans,
            equations,
        })
    }

    pub fn source(&self) -> &Program {
        &self.source
    }

    pub fn into_source(self) -> Program {
        self.source
    }

    pub fn workspace(&self) -> OrderedWorkspace {
        let slots = self.equations.inputs().len();
        OrderedWorkspace {
            values: vec![ABSENT; slots],
            heights: vec![0; slots],
            witnesses: vec![0; slots],
            heap: Vec::with_capacity(slots),
            places: vec![ABSENT; slots],
        }
    }

    /// Find the least cost of every slot. No storage is allocated here, unless
    /// a derivable fact costs `u32::MAX` or more, which is refused with
    /// `Error::CostLimit`.
    pub fn evaluate_into(&self, workspace: &mut OrderedWorkspace) -> Result<(), Error> {
        let inputs = self.equations.inputs();
        if workspace.values.len() != inputs.len() {
            return Err(Error::Source);
        }
        workspace.values.fill(ABSENT);
        workspace.heights.fill(0);
        workspace.witnesses.fill(0);
        workspace.heap.clear();
        workspace.places.fill(ABSENT);
        let carrier = self.equations.carrier();
        let unit = inputs.len() - 1;
        for (slot, &input) in inputs[..unit].iter().enumerate() {
            let cost = lift(carrier, input);
            if cost != ABSENT {
                workspace.offer(Entry {
                    cost,
                    height: 0,
                    slot: slot as u32,
                    witness: 0,
                });
            }
        }
        // The unit is no rule's output, and a rule with one condition is tried
        // when that condition settles.
        workspace.values[unit] = lift(carrier, inputs[unit]);
        if self.settle(workspace) {
            self.check_cost_limit(&workspace.values)?;
        }
        Ok(())
    }

    /// Settle every derivable fact. Returns whether a sum of two costs reached
    /// `u32::MAX`, which may have hidden a fact.
    #[inline(never)]
    fn settle(&self, workspace: &mut OrderedWorkspace) -> bool {
        let mut saturated = false;
        while let Some(entry) = workspace.take() {
            let slot = entry.slot;
            workspace.values[slot as usize] = entry.cost;
            workspace.heights[slot as usize] = entry.height;
            workspace.witnesses[slot as usize] = entry.witness;
            let after = self.spans.partition_point(|span| span.start <= slot);
            let Some(span) = self.spans[..after].last().filter(|span| slot < span.end) else {
                continue;
            };
            let uses = &self.uses[span.first_use as usize..span.last_use as usize];
            for place in uses {
                self.each_run(place, slot - span.start, |mut product, step, count| {
                    for _ in 0..count {
                        saturated |= workspace.apply(product);
                        product = moved(product, step, 1);
                    }
                });
            }
        }
        saturated
    }

    /// Give `visit` the products of the used rule that have the tuple at
    /// `position` as this factor, as runs: the first product, the step to the
    /// next one, and their number.
    #[inline(always)]
    fn each_run(&self, place: &Use, position: u32, mut visit: impl FnMut(Product, Product, u32)) {
        let domain = self.equations.domain();
        let lines = &self.lines[place.rule as usize];
        let mut bound = [ABSENT; 3];
        let mut rest = position;
        for term in place.terms[..place.arity as usize].iter().rev() {
            let label = rest % domain;
            rest /= domain;
            match *term {
                Slot::Constant(constant) if constant != label => return,
                Slot::Constant(_) => {}
                Slot::Variable(variable) => {
                    let held = &mut bound[usize::from(variable)];
                    if *held != ABSENT && *held != label {
                        return;
                    }
                    *held = label;
                }
            }
        }
        let mut start = lines.first;
        // The free variables, the last one in the innermost loop.
        let mut loops = [([0; 4], 1); 3];
        let mut outer = 3;
        for (&step, &label) in lines.steps.iter().zip(&bound).rev() {
            // Every variable of the rule moves the product's number.
            if step[0] == 0 {
                continue;
            }
            if label == ABSENT {
                outer -= 1;
                loops[outer] = (step, domain);
            } else {
                start = moved(start, step, label);
            }
        }
        let [(first, firsts), (second, seconds), (step, count)] = loops;
        for _ in 0..firsts {
            let mut run = start;
            for _ in 0..seconds {
                visit(run, step, count);
                run = moved(run, second, 1);
            }
            start = moved(start, first, 1);
        }
    }

    /// Refuse values that hide a derivable fact, by the first product in order
    /// that derives one. `WeightedRulePlan` says why one such scan is enough.
    #[cold]
    fn check_cost_limit(&self, values: &[u32]) -> Result<(), Error> {
        let domain = self.equations.domain();
        for lines in &self.lines {
            let labels = lines
                .steps
                .map(|step| if step[0] == 0 { 1 } else { domain });
            for choice in 0..labels.iter().product() {
                let [_, output, left, right] = [
                    choice / (labels[1] * labels[2]),
                    choice / labels[2] % labels[1],
                    choice % labels[2],
                ]
                .iter()
                .zip(lines.steps)
                .fold(lines.first, |at, (&label, step)| moved(at, step, label));
                let value = |slot: u32| values[slot as usize];
                if value(output) == ABSENT
                    && value(left) != ABSENT
                    && value(right) != ABSENT
                    && value(left).saturating_add(value(right)) == ABSENT
                {
                    return Err(Error::cost_limit(&self.source, output));
                }
            }
        }
        Ok(())
    }

    fn wire_values(&self, workspace: &OrderedWorkspace) -> Vec<u32> {
        let carrier = self.equations.carrier();
        let values = workspace.values.iter();
        values.map(|&value| unlift(carrier, value)).collect()
    }

    /// Evaluate, and state the values and the rounds that reach them.
    pub fn certificate(&self, workspace: &mut OrderedWorkspace) -> Result<Certificate, Error> {
        self.evaluate_into(workspace)?;
        Ok(Certificate {
            schema: self.equations.carrier().certificate_schema().to_owned(),
            source_id: self.equations.source_id(),
            scalar_count: workspace.values.len() as u32,
            // The last round finds no change.
            rounds: workspace.heights.iter().max().map_or(0, |last| last + 1),
            values: self.wire_values(workspace),
        })
    }

    /// Evaluate, and state the values with the height of each fact's
    /// derivation and the product that ends it.
    pub fn support_certificate(
        &self,
        workspace: &mut OrderedWorkspace,
    ) -> Result<SupportCertificate, Error> {
        self.evaluate_into(workspace)?;
        Ok(SupportCertificate {
            schema: self.equations.carrier().support_schema().to_owned(),
            source_id: self.equations.source_id(),
            scalar_count: workspace.values.len() as u32,
            values: self.wire_values(workspace),
            ranks: workspace.heights.clone(),
            witnesses: workspace.witnesses.clone(),
        })
    }
}

impl OrderedWorkspace {
    /// The min-plus cost of every slot, `u32::MAX` for a fact with no
    /// derivation. A Boolean source has cost 0 for each fact that follows.
    pub fn values(&self) -> &[u32] {
        &self.values
    }

    /// Offer the output of a product if both factors are settled. Returns
    /// whether their costs add up to `u32::MAX` or more.
    #[inline(always)]
    fn apply(&mut self, [number, output, left, right]: Product) -> bool {
        let (left, right) = (left as usize, right as usize);
        let (first, second) = (self.values[left], self.values[right]);
        // A settled output comes before this product in the order.
        if first == ABSENT || second == ABSENT || self.values[output as usize] != ABSENT {
            return false;
        }
        let cost = first.saturating_add(second);
        if cost == ABSENT {
            return true;
        }
        self.offer(Entry {
            cost,
            height: self.heights[left].max(self.heights[right]) + 1,
            slot: output,
            witness: number + 1,
        });
        false
    }

    /// Hold the entry unless its slot has one that is no worse.
    #[inline]
    fn offer(&mut self, entry: Entry) {
        let place = self.places[entry.slot as usize];
        if place == ABSENT {
            // One entry for each slot, so the capacity is enough.
            self.heap.push(entry);
            self.rise(self.heap.len() - 1, entry);
        } else if entry.key() < self.heap[place as usize].key() {
            self.rise(place as usize, entry);
        }
    }

    fn put(&mut self, place: usize, entry: Entry) {
        self.heap[place] = entry;
        self.places[entry.slot as usize] = place as u32;
    }

    fn rise(&mut self, mut place: usize, entry: Entry) {
        while place > 0 {
            let parent = self.heap[(place - 1) / 2];
            if parent.key() <= entry.key() {
                break;
            }
            self.put(place, parent);
            place = (place - 1) / 2;
        }
        self.put(place, entry);
    }

    /// Remove an entry with the least key.
    fn take(&mut self) -> Option<Entry> {
        let least = *self.heap.first()?;
        let last = self.heap.pop()?;
        let count = self.heap.len();
        if count > 0 {
            let mut place = 0;
            loop {
                let children = 2 * place + 1..(2 * place + 3).min(count);
                // The first of two equal children.
                let child = children.max_by_key(|&child| Reverse((self.heap[child].key(), child)));
                match child {
                    Some(child) if self.heap[child].key() < last.key() => {
                        self.put(place, self.heap[child]);
                        place = child;
                    }
                    _ => break,
                }
            }
            self.put(place, last);
        }
        Some(least)
    }
}
