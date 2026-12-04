//! Generated law checks for every admitted scalar carrier.
//!
//! These are the laws `composition_graph::propagate`, `support::check` and the
//! rules-crate producer rely on, stated once over random triples of each
//! carrier rather than over a hand-picked value list. The annihilation clause
//! is the load-bearing one: the replay skips a rule whose two factors are both
//! unchanged, which reproduces the round only because `zero * x = zero`.

use ergodis_contract::weight::{
    semi_naive_product, Boolean, BoundedMinPlus, Stability, TransitionWeight,
};
use proptest::prelude::*;

/// Costs drawn across the whole range, with the unit, the absent value and the
/// saturating boundary oversampled.
fn cost() -> impl Strategy<Value = BoundedMinPlus> {
    prop_oneof![
        3 => any::<u32>(),
        1 => Just(0u32),
        1 => Just(1u32),
        1 => u32::MAX - 4..=u32::MAX,
        1 => (1u32 << 31) - 4..=(1u32 << 31) + 4,
        1 => (1u32 << 31)..=u32::MAX,
    ]
    .prop_map(BoundedMinPlus)
}

fn truth() -> impl Strategy<Value = Boolean> {
    any::<bool>().prop_map(Boolean)
}

/// Every law the checkers depend on, as one conjunction over a triple.
fn laws<W: TransitionWeight + std::fmt::Debug>(a: W, b: W, c: W) -> Result<(), TestCaseError> {
    const {
        assert!(
            matches!(W::PROPERTIES.stability, Stability::Uniform(0)) && W::PROPERTIES.idempotent
        )
    };
    // Alternative: associative, commutative, idempotent, unit zero, and one
    // absorbing (the information order has `one` at the top for both carriers).
    prop_assert_eq!(a.plus(b).plus(c), a.plus(b.plus(c)));
    prop_assert_eq!(a.plus(b), b.plus(a));
    prop_assert_eq!(a.plus(a), a);
    prop_assert_eq!(a.plus(W::zero()), a);
    // Composition: associative, unital, distributing over the alternative on
    // both sides, and annihilated by zero on both sides.
    prop_assert_eq!(a.times(b).times(c), a.times(b.times(c)));
    prop_assert_eq!(a.times(W::one()), a);
    prop_assert_eq!(W::one().times(a), a);
    prop_assert_eq!(a.times(b.plus(c)), a.times(b).plus(a.times(c)));
    prop_assert_eq!(b.plus(c).times(a), b.times(a).plus(c.times(a)));
    prop_assert_eq!(a.times(W::zero()), W::zero());
    prop_assert_eq!(W::zero().times(a), W::zero());
    // Comparison minus, exactly as the delta loop uses it.
    prop_assert_eq!(a.plus(b.minus(a)), a.plus(b));
    prop_assert_eq!(b.minus(a) == W::zero(), a.plus(b) == a);
    // One semi-naive round equals one naive round.
    prop_assert_eq!(
        a.times(b).plus(semi_naive_product(a, b, c, W::zero())),
        a.plus(c).times(b)
    );
    prop_assert_eq!(
        a.times(b).plus(semi_naive_product(a, b, c, c)),
        a.plus(c).times(b.plus(c))
    );
    // A rule whose two factors are unchanged contributes nothing: this is the
    // skip in `composition_graph::propagate`.
    prop_assert_eq!(semi_naive_product(a, b, W::zero(), W::zero()), W::zero());
    // Canonical codec.
    let mut bytes = vec![0u8; W::ENCODED_BYTES];
    prop_assert!(a.encode(&mut bytes));
    prop_assert_eq!(W::decode(&bytes), Some(a));
    for length in 0..=W::ENCODED_BYTES + 2 {
        if length != W::ENCODED_BYTES {
            prop_assert_eq!(W::decode(&vec![0u8; length]), None);
        }
    }
    prop_assert!(!a.encode(&mut vec![0u8; W::ENCODED_BYTES + 1]));
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Bounded min-plus satisfies every law the checkers rely on.
    #[test]
    fn bounded_min_plus_satisfies_the_admitted_laws(
        a in cost(), b in cost(), c in cost(),
    ) {
        laws(a, b, c)?;
    }

    /// Boolean reachability satisfies the same laws.
    #[test]
    fn boolean_satisfies_the_admitted_laws(a in truth(), b in truth(), c in truth()) {
        laws(a, b, c)?;
        prop_assert_eq!(Boolean::decode(&[2]), None);
    }

    /// The saturating boundary of the bounded carrier agrees with an exact
    /// `u128` sum clamped at `u32::MAX`, which is the declared
    /// `exact_carrier: false` precondition of the whole contract: finite costs
    /// above the boundary are indistinguishable from the absent value.
    #[test]
    fn saturating_composition_matches_a_clamped_exact_sum(a in cost(), b in cost()) {
        let exact = u128::from(a.0) + u128::from(b.0);
        let clamped = u32::try_from(exact.min(u128::from(u32::MAX))).unwrap();
        prop_assert_eq!(a.times(b).0, clamped);
        // Saturation is absorbing: once a coordinate reaches the sentinel no
        // further composition moves it, so the checker cannot distinguish an
        // expensive path from an absent one.
        prop_assert_eq!(BoundedMinPlus(u32::MAX).times(a), BoundedMinPlus(u32::MAX));
        prop_assert!(!BoundedMinPlus::PROPERTIES.exact_carrier);
    }
}
