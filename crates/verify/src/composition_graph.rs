//! Independent, bounded least-summary replay for DAGs and cyclic graphs.
//!
//! The equations, the admission limits and the refusals are
//! `ergodis_contract::composition_graph`; this module replays them. No
//! topological order is required. This cold checker is not a runtime executor
//! or a serialized rule IR. Source lowering remains the caller's obligation.

use ergodis_contract::composition_graph::{Error, Limits, ProductRule};
use ergodis_contract::weight::{semi_naive_product, Stability, TransitionWeight};

/// Verified in-memory replay state. Graph and inputs are owned and never
/// accepted from an update proof. This establishes only the supplied equations'
/// least solution over W, and that every variable at zero has no derivation, not
/// external optimality or publication authenticity.
#[derive(Clone, Debug)]
pub struct VerifiedGraph<W: TransitionWeight> {
    rules: Vec<ProductRule>,
    inputs: Vec<W>,
    values: Vec<W>,
    sequence: u64,
    rounds: u32,
    limits: Limits,
}

fn copy<T: Copy>(source: &[T]) -> Result<Vec<T>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(source.len())
        .map_err(|_| Error::Allocation)?;
    out.extend_from_slice(source);
    Ok(out)
}

/// Replay from zero before comparing every claimed variable. Checking only
/// F(claim)=claim is unsound for cycles with unsupported self-justifying values.
/// A least solution that hides a derivable variable is refused as `Saturated`.
pub fn verify<W: TransitionWeight>(
    inputs: &[W],
    rules: &[ProductRule],
    claim: &[W],
    limits: Limits,
) -> Result<VerifiedGraph<W>, Error> {
    const {
        assert!(
            matches!(W::PROPERTIES.stability, Stability::Uniform(0)) && W::PROPERTIES.idempotent,
            "replay caps rounds at the scalar count and skips rules whose factors are both \
             unchanged; both steps are the uniformly 0-stable idempotent bound",
        );
    }
    if inputs.len() > limits.max_variables as usize || rules.len() > limits.max_rules as usize {
        return Err(Error::Budget);
    }
    if inputs.is_empty()
        || claim.len() != inputs.len()
        || rules.iter().any(|r| {
            [r.output, r.left, r.right]
                .iter()
                .any(|&i| i as usize >= inputs.len())
        })
    {
        return Err(Error::Shape);
    }
    let mut values = copy(inputs)?;
    let mut previous = copy(inputs)?;
    previous.fill(W::zero());
    let delta = copy(inputs)?;
    let rounds = propagate(rules, &mut values, previous, delta, limits.max_rounds)?;
    if values != claim {
        return Err(Error::Claim);
    }
    if let Some(output) = saturated(rules, &values) {
        return Err(Error::Saturated(output));
    }
    Ok(VerifiedGraph {
        rules: copy(rules)?,
        inputs: copy(inputs)?,
        values,
        sequence: 0,
        rounds,
        limits,
    })
}

impl<W: TransitionWeight> VerifiedGraph<W> {
    pub fn values(&self) -> &[W] {
        &self.values
    }
    pub fn inputs(&self) -> &[W] {
        &self.inputs
    }
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }
    /// Rule scans the last accepted replay performed. This is the least
    /// `max_rounds` that would have been accepted for it: one fewer leaves a
    /// nonzero delta, which the post-loop check refuses with `Budget`. It is a
    /// measurement of this replay, not a property of the supplied claim.
    pub const fn rounds(&self) -> u32 {
        self.rounds
    }

    /// Check an explicitly admitted input replacement and all resulting values.
    /// Improvements propagate only new contributions. Retractions (including
    /// deletion) replay from zero so unsupported cycles cannot retain old values.
    /// Every failure preserves all held state. No source-event meaning is inferred.
    pub fn replace_input(
        &mut self,
        sequence: u64,
        input: u32,
        expected_old: W,
        new: W,
        claim: &[W],
    ) -> Result<(), Error> {
        if sequence != self.sequence || self.inputs.get(input as usize) != Some(&expected_old) {
            return Err(Error::Stale);
        }
        if claim.len() != self.values.len() {
            return Err(Error::Shape);
        }
        let next_sequence = sequence.checked_add(1).ok_or(Error::SequenceOverflow)?;
        let mut inputs = copy(&self.inputs)?;
        inputs[input as usize] = new;
        let mut values;
        let mut previous;
        let mut delta;
        if expected_old.plus(new) == new {
            values = copy(&self.values)?;
            previous = copy(&self.values)?;
            delta = copy(&self.values)?;
            delta.fill(W::zero());
            delta[input as usize] = new.minus(values[input as usize]);
            values[input as usize] = values[input as usize].plus(new);
        } else {
            values = copy(&inputs)?;
            previous = copy(&inputs)?;
            previous.fill(W::zero());
            delta = copy(&inputs)?;
        }
        let rounds = propagate(
            &self.rules,
            &mut values,
            previous,
            delta,
            self.limits.max_rounds,
        )?;
        if values != claim {
            return Err(Error::Claim);
        }
        if let Some(output) = saturated(&self.rules, &values) {
            return Err(Error::Saturated(output));
        }
        self.inputs = inputs;
        self.values = values;
        self.sequence = next_sequence;
        self.rounds = rounds;
        Ok(())
    }
}

/// A variable whose exact value the carrier cannot hold, given the least
/// solution `values` of these rules.
///
/// In a carrier whose costs stop at a largest value, two present factors can
/// compose to zero, which is also the value of an absent variable. One scan
/// decides whether that hides any variable. If it hides some, take a finite
/// derivation of one and, in it, a hidden variable below which none is hidden.
/// Inputs are representable, so that variable comes from a rule; both factors
/// are present, their product is zero, and the variable itself is zero, which
/// is what the scan looks for. Conversely, a rule that matches derives its
/// output, and no derivation gave that output a representable value.
/// Variables that are derivable only through a hidden one need no rule of
/// their own here, because the hidden one is found.
pub(crate) fn saturated<W: TransitionWeight>(rules: &[ProductRule], values: &[W]) -> Option<u32> {
    if W::PROPERTIES.exact_carrier {
        return None;
    }
    let zero = W::zero();
    rules
        .iter()
        .find(|rule| {
            let (left, right) = (values[rule.left as usize], values[rule.right as usize]);
            values[rule.output as usize] == zero
                && left != zero
                && right != zero
                && left.times(right) == zero
        })
        .map(|rule| rule.output)
}

/// Replay to fixedness within `max_rounds` rule scans, returning the number of
/// scans performed. That count is the least budget this replay would accept:
/// every earlier scan left a nonzero delta.
fn propagate<W: TransitionWeight>(
    rules: &[ProductRule],
    values: &mut [W],
    mut previous: Vec<W>,
    mut delta: Vec<W>,
    max_rounds: u32,
) -> Result<u32, Error> {
    // All storage is allocated before the iterative replay loop.
    let mut next = copy(&delta)?;
    let mut scans = 0;
    for _ in 0..max_rounds {
        if delta.iter().all(|&v| v == W::zero()) {
            return Ok(scans);
        }
        scans += 1;
        next.fill(W::zero());
        for rule in rules {
            let (left, right, output) = (
                rule.left as usize,
                rule.right as usize,
                rule.output as usize,
            );
            // Skipping a rule with two unchanged factors is exactly the
            // annihilation law `zero * x = x * zero = zero`: the semi-naive
            // contribution of a rule whose deltas are both zero is zero, and
            // zero is absorbed by the running alternative.
            if delta[left] == W::zero() && delta[right] == W::zero() {
                continue;
            }
            let contribution =
                semi_naive_product(previous[left], previous[right], delta[left], delta[right]);
            next[output] = next[output].plus(contribution);
        }
        previous.copy_from_slice(values);
        for (slot, value) in next.iter_mut().zip(values.iter_mut()) {
            *slot = slot.minus(*value);
            *value = value.plus(*slot);
        }
        std::mem::swap(&mut delta, &mut next);
    }
    if delta.iter().all(|&v| v == W::zero()) {
        Ok(scans)
    } else {
        Err(Error::Budget)
    }
}
