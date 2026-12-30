//! The checkers of the grounded rule contract for sources whose products are
//! too many to list.
//!
//! `grounded` replays a source from its list of products. Here the claimed
//! values are checked instead, in two steps that together say that they are
//! the least solution.
//!
//! 1. *Nothing is missing.* Every value is at least as good as its input, and
//!    every product of every rule is absorbed by the value of its output. The
//!    values therefore satisfy the equations, and no derivation of any fact is
//!    better than its value.
//! 2. *Nothing is made up.* Every value that is not zero is an input, or equals
//!    a product of two factors that were shown to have derivations before it.
//!    Each such value therefore has a derivation.
//!
//! The first step visits all products. The second only looks for products to
//! justify a value, so a product that it missed could refuse a true claim but
//! could not accept a false one. Last, no fact at zero may have a derivation
//! that is too costly for the carrier.
//!
//! The checker reads the admitted atoms of the source and the claim. It works
//! out slots and product numbers itself and takes no order, height or number
//! from an evaluator, except those in a support certificate, which it checks.

use ergodis_contract::composition_graph::Error as ReplayError;
use ergodis_contract::datalog::Slot;
use ergodis_contract::rule_contract::{
    decode_values, Carrier, Certificate, Error, Program, WireValue,
};
use ergodis_contract::support::SupportCertificate;
use ergodis_contract::unlisted::{admit, PlacedAtom, PlacedRule, Unlisted};
use ergodis_contract::weight::{Boolean, BoundedMinPlus, Stability};

/// A label for each variable of a rule. Entries past its variables are unused.
type Labels = [u32; 3];

/// Consecutive products of one rule: the slots of the first product's output
/// and factors, and the distances to those of the next.
struct Run {
    output: u32,
    left: u32,
    right: u32,
    steps: [u32; 3],
    count: u32,
}

impl Run {
    fn products(&self) -> impl Iterator<Item = [usize; 3]> + '_ {
        let [output, left, right] = self.steps;
        (0..self.count).map(move |index| {
            [
                (self.output + index * output) as usize,
                (self.left + index * left) as usize,
                (self.right + index * right) as usize,
            ]
        })
    }
}

/// The slot of an atom's tuple under these labels.
fn slot(atom: &PlacedAtom, labels: &Labels, domain: u32) -> u32 {
    let terms = &atom.terms[..usize::from(atom.arity)];
    let position = terms.iter().fold(0, |position, term| {
        let label = match *term {
            Slot::Constant(label) => label,
            Slot::Variable(variable) => labels[usize::from(variable)],
        };
        position * domain + label
    });
    atom.start + position
}

/// The slots of the output, the left factor and the right factor.
fn slots(rule: &PlacedRule, labels: &Labels, domain: u32) -> [u32; 3] {
    [&rule.head, &rule.left, &rule.right].map(|atom| slot(atom, labels, domain))
}

/// The labels with which the atom's tuple has this slot, or `None` if there are
/// none. A variable that the atom does not have stays free.
fn labels_at(atom: &PlacedAtom, slot: u32, domain: u32) -> Option<[Option<u32>; 3]> {
    let mut position = slot.checked_sub(atom.start)?;
    let mut labels = [None; 3];
    for term in atom.terms[..usize::from(atom.arity)].iter().rev() {
        let label = position % domain;
        position /= domain;
        let expected = match *term {
            Slot::Constant(constant) => constant,
            Slot::Variable(variable) => *labels[usize::from(variable)].get_or_insert(label),
        };
        if label != expected {
            return None;
        }
    }
    // A slot past the relation leaves a remainder.
    (position == 0).then_some(labels)
}

/// Visit the products of a rule that have the given labels, in order.
fn each_run(rule: &PlacedRule, given: [Option<u32>; 3], domain: u32, mut visit: impl FnMut(&Run)) {
    let mut labels = given.map(Option::unwrap_or_default);
    let mut free = [0; 3];
    let mut count = 0;
    let variables = given.iter().take(usize::from(rule.variables));
    for (variable, label) in variables.enumerate() {
        if label.is_none() {
            free[count] = variable;
            count += 1;
        }
    }
    let Some((&last, outer)) = free[..count].split_last() else {
        let [output, left, right] = slots(rule, &labels, domain);
        return visit(&Run {
            output,
            left,
            right,
            steps: [0; 3],
            count: 1,
        });
    };
    let origin = slots(rule, &[0; 3], domain);
    let mut one = [0; 3];
    one[last] = 1;
    let beside = slots(rule, &one, domain);
    let steps = std::array::from_fn(|part| beside[part] - origin[part]);
    for choice in 0..domain.pow(outer.len() as u32) {
        let mut rest = choice;
        for &variable in outer.iter().rev() {
            labels[variable] = rest % domain;
            rest /= domain;
        }
        let [output, left, right] = slots(rule, &labels, domain);
        visit(&Run {
            output,
            left,
            right,
            steps,
            count: domain,
        });
    }
}

/// The labels of the variables in the product with this number, and its rule.
fn product(equations: &Unlisted, number: u32) -> Option<(&PlacedRule, Labels)> {
    if number >= equations.products() {
        return None;
    }
    let rules = equations.rules();
    let after = rules.partition_point(|rule| rule.first <= number);
    let rule = rules[..after].last()?;
    let mut rest = number - rule.first;
    let mut labels = [0; 3];
    for label in labels[..usize::from(rule.variables)].iter_mut().rev() {
        *label = rest % equations.domain();
        rest /= equations.domain();
    }
    Some((rule, labels))
}

/// A claim over an admitted source.
struct Claim<'a, W> {
    equations: &'a Unlisted,
    inputs: Vec<W>,
    values: Vec<W>,
}

impl<'a, W: WireValue> Claim<'a, W> {
    fn new(equations: &'a Unlisted, values: &[u32]) -> Result<Self, Error> {
        const {
            assert!(
                matches!(W::PROPERTIES.stability, Stability::Uniform(0))
                    && W::PROPERTIES.idempotent,
                "a value that absorbs every product is an upper bound only for an \
                 idempotent alternative, and finite derivations reach the least \
                 solution by the uniformly 0-stable bound",
            );
        }
        Ok(Self {
            equations,
            inputs: decode_values(equations.inputs())?,
            values: decode_values(values)?,
        })
    }

    /// Whether every value absorbs its input and every product that derives it.
    /// If so, also the first output at zero with a product of two present
    /// factors, whose exact value the carrier cannot hold.
    fn closed(&self) -> Option<Option<u32>> {
        let values = &self.values[..];
        let mut absorbed = self
            .inputs
            .iter()
            .zip(values)
            .all(|(input, value)| input.plus(*value) == *value);
        let mut hidden = None;
        for rule in self.equations.rules() {
            each_run(rule, [None; 3], self.equations.domain(), |run| {
                // A zero factor makes each product zero, which adds nothing.
                let [_, left, right] = run.steps;
                if (left == 0 && values[run.left as usize] == W::zero())
                    || (right == 0 && values[run.right as usize] == W::zero())
                {
                    return;
                }
                for [output, left, right] in run.products() {
                    let (left, right, value) = (values[left], values[right], values[output]);
                    let product = left.times(right);
                    absorbed &= product.plus(value) == value;
                    if !W::PROPERTIES.exact_carrier
                        && value == W::zero()
                        && left != W::zero()
                        && right != W::zero()
                        && hidden.is_none()
                    {
                        hidden = Some(output as u32);
                    }
                }
            });
        }
        absorbed.then_some(hidden)
    }

    /// The rounds from zero that reach the values, with the last one, which
    /// finds no change. `None` if a value has no derivation.
    ///
    /// A value is reached in round zero if it is its input, and otherwise one
    /// round after both factors of the first product that equals it.
    fn rounds(&self) -> Option<u32> {
        const NEVER: u32 = u32::MAX;
        let (values, domain) = (&self.values[..], self.equations.domain());
        let mut rounds = vec![NEVER; values.len()];
        let mut reached = Vec::with_capacity(values.len());
        for (index, value) in values.iter().enumerate() {
            if *value != W::zero() && *value == self.inputs[index] {
                rounds[index] = 0;
                reached.push(index as u32);
            }
        }
        let mut next = 0;
        let mut last = 0;
        while let Some(&fact) = reached.get(next) {
            next += 1;
            // Facts are reached in the order of their rounds.
            last = rounds[fact as usize];
            for rule in self.equations.rules() {
                for factor in [&rule.left, &rule.right] {
                    let Some(labels) = labels_at(factor, fact, domain) else {
                        continue;
                    };
                    each_run(rule, labels, domain, |run| {
                        for [output, left, right] in run.products() {
                            if rounds[output] == NEVER
                                && rounds[left] <= last
                                && rounds[right] <= last
                                && values[output] != W::zero()
                                && values[left].times(values[right]) == values[output]
                            {
                                rounds[output] = last + 1;
                                reached.push(output as u32);
                            }
                        }
                    });
                }
            }
        }
        let present = values.iter().filter(|value| **value != W::zero()).count();
        (reached.len() == present).then_some(last + 1)
    }

    /// Whether the certificate names a derivation of every value: its input,
    /// or a product that equals it and whose factors have smaller ranks.
    fn supported(&self, ranks: &[u32], witnesses: &[u32]) -> bool {
        let values = &self.values[..];
        (0..values.len()).all(|index| {
            if values[index] == W::zero() {
                return true;
            }
            let Some(number) = witnesses[index].checked_sub(1) else {
                return values[index] == self.inputs[index];
            };
            product(self.equations, number).is_some_and(|(rule, labels)| {
                let found = slots(rule, &labels, self.equations.domain());
                let [output, left, right] = found.map(|slot| slot as usize);
                output == index
                    && values[left].times(values[right]) == values[index]
                    && ranks[left] < ranks[index]
                    && ranks[right] < ranks[index]
            })
        })
    }
}

/// The most rounds that any inputs need with these rules: one for each slot
/// that is the output of a product and one that finds no change, or one for
/// each slot if that is less.
fn round_bound(equations: &Unlisted) -> u32 {
    let mut outputs = vec![false; equations.inputs().len()];
    for rule in equations.rules() {
        let terms = &rule.head.terms[..usize::from(rule.head.arity)];
        let given = [0, 1, 2].map(|variable| {
            let used = terms.contains(&Slot::Variable(variable));
            (!used).then_some(0)
        });
        each_run(rule, given, equations.domain(), |run| {
            for [output, _, _] in run.products() {
                outputs[output] = true;
            }
        });
    }
    let derived = outputs.iter().filter(|output| **output).count();
    outputs.len().min(derived + 1) as u32
}

/// Admit the source for a claim with this schema, identity and length.
fn bound(
    program: &Program,
    schema: impl Fn(Carrier) -> &'static str,
    claimed: (&str, [u8; 32], u32, usize),
) -> Result<Unlisted, Error> {
    let carrier = Carrier::from_declaration(&program.semiring).ok_or(Error::Schema)?;
    let (claimed_schema, source_id, scalar_count, values) = claimed;
    if claimed_schema != schema(carrier) {
        return Err(Error::Schema);
    }
    let equations = admit(program)?;
    let slots = equations.inputs().len();
    if source_id != equations.source_id() || scalar_count as usize != slots || values != slots {
        return Err(Error::Binding);
    }
    Ok(equations)
}

fn check_values<W: WireValue>(
    program: &Program,
    equations: &Unlisted,
    certificate: &Certificate,
) -> Result<u32, Error> {
    let claim = Claim::<W>::new(equations, &certificate.values)?;
    let hidden = claim.closed().ok_or(ReplayError::Claim)?;
    let rounds = claim.rounds().ok_or(ReplayError::Claim)?;
    if let Some(slot) = hidden {
        return Err(Error::cost_limit(program, slot));
    }
    if rounds > certificate.rounds {
        return Err(ReplayError::Budget.into());
    }
    Ok(rounds)
}

/// Check a certificate with values and rounds, up to the bounds of
/// `ergodis_contract::unlisted`. It is accepted when `grounded::verify` would
/// accept it without that function's smaller bounds. Returns the rounds from
/// zero that reach the values, which the certificate may exceed up to the
/// bound for the source.
pub fn verify(program: &Program, certificate: &Certificate) -> Result<u32, Error> {
    let claimed = (
        certificate.schema.as_str(),
        certificate.source_id,
        certificate.scalar_count,
        certificate.values.len(),
    );
    let equations = bound(program, Carrier::certificate_schema, claimed)?;
    if certificate.rounds > round_bound(&equations) {
        return Err(Error::Budget);
    }
    match equations.carrier() {
        Carrier::BoundedMinPlus => check_values::<BoundedMinPlus>(program, &equations, certificate),
        Carrier::Boolean => check_values::<Boolean>(program, &equations, certificate),
    }
}

fn check_support<W: WireValue>(
    program: &Program,
    equations: &Unlisted,
    certificate: &SupportCertificate,
) -> Result<(), Error> {
    let claim = Claim::<W>::new(equations, &certificate.values)?;
    let hidden = claim.closed().ok_or(Error::Support)?;
    if !claim.supported(&certificate.ranks, &certificate.witnesses) {
        return Err(Error::Support);
    }
    match hidden {
        Some(slot) => Err(Error::cost_limit(program, slot)),
        None => Ok(()),
    }
}

/// Check a support certificate up to the same bounds. It is accepted when
/// `grounded::verify_support` would accept it without its smaller bounds.
pub fn verify_support(program: &Program, certificate: &SupportCertificate) -> Result<(), Error> {
    let claimed = (
        certificate.schema.as_str(),
        certificate.source_id,
        certificate.scalar_count,
        certificate.values.len(),
    );
    let equations = bound(program, Carrier::support_schema, claimed)?;
    let slots = certificate.values.len();
    if certificate.ranks.len() != slots || certificate.witnesses.len() != slots {
        return Err(Error::Support);
    }
    match equations.carrier() {
        Carrier::BoundedMinPlus => {
            check_support::<BoundedMinPlus>(program, &equations, certificate)
        }
        Carrier::Boolean => check_support::<Boolean>(program, &equations, certificate),
    }
}

#[cfg(test)]
#[path = "../tests/unit/unlisted.rs"]
mod tests;
