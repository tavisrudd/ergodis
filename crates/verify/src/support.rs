//! The independent native check of a support certificate.
//!
//! A valuation is the least fixed point in information order exactly when it
//! is locally fixed and every coordinate is supported: the additive zero, the
//! base fact, or the product of one listed rule whose two factors have
//! strictly smaller rank. The rank excludes unsupported cycles, which are
//! fixed but not least. Checking preflights rule endpoints, then checks the
//! coordinates and rule equations, and last that no coordinate at zero has a
//! derivation too large for the carrier. These passes over the rules do not
//! replay the iteration, so checking cost is independent of the round count. The argument uses only the idempotent-semiring laws, so
//! the same checker serves bounded min-plus and Boolean reachability. The
//! formal statement and its proof live in the Lean `WeightedRules.Support`
//! module. The certificate record and the producer that derives it are
//! `ergodis_contract::support`; wire decoding of certificate values is the
//! caller's obligation.

use ergodis_contract::composition_graph::ProductRule;
use ergodis_contract::weight::{Stability, TransitionWeight};

use crate::composition_graph::saturated;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// A list length differs from the coordinate count.
    Coverage,
    /// A rule endpoint is outside the coordinate domain.
    Endpoint(u32),
    /// A certified value does not absorb its base fact.
    Fact(u32),
    /// A listed product is not absorbed by its output's certified value.
    Product(u32),
    /// A coordinate has no valid justification.
    Unsupported(u32),
    /// The values are least, but a coordinate at zero has a derivation whose
    /// exact value the carrier cannot hold.
    Saturated(u32),
}

/// Check local fixedness and well-founded support against the grounded
/// equations. Absorption `a + v = v` is the information order `a ≤ v`; for
/// bounded min-plus it is reversed numerical order.
pub fn check<W: TransitionWeight>(
    inputs: &[W],
    products: &[ProductRule],
    values: &[W],
    ranks: &[u32],
    witnesses: &[u32],
) -> Result<(), Rejection> {
    const {
        assert!(
            matches!(W::PROPERTIES.stability, Stability::Uniform(0)) && W::PROPERTIES.idempotent,
            "absorption `a + v = v` is the information order only for an idempotent \
             alternative, and leastness from well-founded support is the uniformly \
             0-stable argument",
        );
    }
    let n = inputs.len();
    if values.len() != n || ranks.len() != n || witnesses.len() != n {
        return Err(Rejection::Coverage);
    }
    for (k, rule) in products.iter().enumerate() {
        if [rule.left, rule.right, rule.output]
            .iter()
            .any(|&endpoint| endpoint as usize >= n)
        {
            return Err(Rejection::Endpoint(k as u32));
        }
    }
    for i in 0..n {
        if inputs[i].plus(values[i]) != values[i] {
            return Err(Rejection::Fact(i as u32));
        }
    }
    for (k, rule) in products.iter().enumerate() {
        let product = values[rule.left as usize].times(values[rule.right as usize]);
        let output = values[rule.output as usize];
        if product.plus(output) != output {
            return Err(Rejection::Product(k as u32));
        }
    }
    for i in 0..n {
        if values[i] == W::zero() {
            continue;
        }
        let supported = match witnesses[i] {
            0 => values[i] == inputs[i],
            w => match products.get(w as usize - 1) {
                Some(rule) => {
                    let (l, r) = (rule.left as usize, rule.right as usize);
                    rule.output as usize == i
                        && values[l].times(values[r]) == values[i]
                        && ranks[l] < ranks[i]
                        && ranks[r] < ranks[i]
                }
                None => false,
            },
        };
        if !supported {
            return Err(Rejection::Unsupported(i as u32));
        }
    }
    match saturated(products, values) {
        Some(output) => Err(Rejection::Saturated(output)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ergodis_contract::support::derive;
    use ergodis_contract::weight::{Boolean, BoundedMinPlus};

    fn rule(o: u32, l: u32, r: u32) -> ProductRule {
        ProductRule::new(o, l, r)
    }

    fn costs(values: &[u32]) -> Vec<BoundedMinPlus> {
        values.iter().copied().map(BoundedMinPlus).collect()
    }

    #[test]
    fn malformed_rule_endpoints_are_refused() {
        for invalid in [1, u32::MAX] {
            for product in [
                rule(invalid, 0, 0),
                rule(0, invalid, 0),
                rule(0, 0, invalid),
            ] {
                assert_eq!(
                    check(&[Boolean(true)], &[product], &[Boolean(true)], &[0], &[0]),
                    Err(Rejection::Endpoint(0))
                );
            }
        }
        assert_eq!(
            check::<Boolean>(&[], &[rule(0, 0, 0)], &[], &[], &[]),
            Err(Rejection::Endpoint(0))
        );
    }

    #[test]
    fn derived_support_is_accepted_and_unsupported_cycle_rejected() {
        // dist(1) = dist(0) + edge, edge = 2, dist(0) = 0, unit = 0.
        let inputs = costs(&[2, 0, u32::MAX, 0]);
        let products = [rule(2, 1, 0)];
        let values = costs(&[2, 0, 2, 0]);
        let (ranks, witnesses) = derive(&inputs, &products, &values).unwrap();
        assert_eq!(
            (ranks.as_slice(), witnesses.as_slice()),
            ([0, 0, 1, 0].as_slice(), [0, 0, 1, 0].as_slice())
        );
        check(&inputs, &products, &values, &ranks, &witnesses).unwrap();
        // A zero self-loop is fixed but unsupported.
        let loop_inputs = costs(&[u32::MAX]);
        let loop_products = [rule(0, 0, 0)];
        assert_eq!(derive(&loop_inputs, &loop_products, &costs(&[0])), None);
        assert_eq!(
            check(&loop_inputs, &loop_products, &costs(&[0]), &[0], &[1]),
            Err(Rejection::Unsupported(0))
        );
        assert_eq!(
            check(&loop_inputs, &loop_products, &costs(&[0]), &[0], &[0]),
            Err(Rejection::Unsupported(0))
        );
        check(
            &loop_inputs,
            &loop_products,
            &costs(&[u32::MAX]),
            &[0],
            &[0],
        )
        .unwrap();
        // A value below the derived one violates local fixedness in the other direction.
        assert_eq!(
            check(
                &inputs,
                &products,
                &costs(&[2, 0, 1, 0]),
                &ranks,
                &witnesses
            ),
            Err(Rejection::Unsupported(2))
        );
        assert_eq!(
            check(
                &inputs,
                &products,
                &costs(&[2, 0, 3, 0]),
                &ranks,
                &witnesses
            ),
            Err(Rejection::Product(0))
        );
    }

    #[test]
    fn boolean_support_rejects_a_self_justifying_cycle() {
        let truth = |values: &[bool]| values.iter().copied().map(Boolean).collect::<Vec<_>>();
        // reach(1) = reach(0) and edge; edge, reach(0) and the unit are facts.
        let inputs = truth(&[true, true, false, true]);
        let products = [rule(2, 1, 0)];
        let values = truth(&[true, true, true, true]);
        let (ranks, witnesses) = derive(&inputs, &products, &values).unwrap();
        assert_eq!(
            (ranks.as_slice(), witnesses.as_slice()),
            (&[0, 0, 1, 0][..], &[0, 0, 1, 0][..])
        );
        check(&inputs, &products, &values, &ranks, &witnesses).unwrap();
        // A true self-loop with no fact is fixed but unsupported.
        let loop_products = [rule(0, 0, 0)];
        assert_eq!(
            derive(&truth(&[false]), &loop_products, &truth(&[true])),
            None
        );
        assert_eq!(
            check(
                &truth(&[false]),
                &loop_products,
                &truth(&[true]),
                &[0],
                &[1]
            ),
            Err(Rejection::Unsupported(0))
        );
        check(
            &truth(&[false]),
            &loop_products,
            &truth(&[false]),
            &[0],
            &[0],
        )
        .unwrap();
        // Dropping a true fact from the certified value violates absorption.
        assert_eq!(
            check(
                &inputs,
                &products,
                &truth(&[true, false, true, true]),
                &ranks,
                &witnesses
            ),
            Err(Rejection::Fact(1))
        );
    }
}
