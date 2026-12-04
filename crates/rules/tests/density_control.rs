//! The competitive fixture is a real negative control: its frontier stays
//! dense, which the sparse and dense fixtures do not.

#[path = "support/density.rs"]
mod density;

use density::Density;
use ergodis_contract::rule_contract;
use ergodis_rules::WeightedRulePlan;

#[test]
fn the_competitive_fixture_keeps_at_least_half_the_outputs_improving() {
    for domain in [8u32, 16, 32] {
        let source = density::program(domain, Density::Competitive);
        let changed = density::changed_per_round(&source);
        let half = domain as usize / 2;
        assert!(
            changed.len() >= half,
            "domain {domain}: only {} changing rounds",
            changed.len()
        );
        for (round, &count) in changed.iter().take(half).enumerate() {
            assert!(
                count >= half,
                "domain {domain}, round {}: {count} of {domain} outputs changed",
                round + 1
            );
        }
    }
}

/// By contrast the shipped sparse and dense fixtures have a single improving
/// coordinate per round after the first wave, which is why neither is a
/// negative control for the frontier.
#[test]
fn the_ring_fixtures_collapse_to_a_thin_frontier() {
    for density in [Density::Sparse, Density::Dense] {
        let changed = density::changed_per_round(&density::program(32, density));
        let tail: usize = changed[4..].iter().sum();
        assert_eq!(
            tail,
            changed.len() - 4,
            "{density:?} stayed dense: {changed:?}"
        );
    }
}

/// The full-scan reference and the frontier producer compute the same least
/// solution and the same round count on every fixture, so the two differ in
/// how much work they do and in nothing else.
#[test]
fn the_full_scan_control_agrees_with_the_frontier_producer() {
    for density in [Density::Sparse, Density::Dense, Density::Competitive] {
        for domain in [4u32, 16, 32] {
            let source = density::program(domain, density);
            let grounded = rule_contract::ground(&source).unwrap();
            let plan = WeightedRulePlan::new(source.clone()).unwrap();
            let mut workspace = plan.workspace();
            let evaluation = plan.evaluate_into(&mut workspace).unwrap();
            let (values, rounds, _) =
                density::full_scan(grounded.inputs(), grounded.products(), plan.round_bound());
            assert_eq!(values, workspace.values(), "{density:?} at {domain}");
            assert_eq!(rounds, evaluation.rounds, "{density:?} at {domain}");
            assert_eq!(
                &values[density::distance_slots(domain)],
                density::expected_distances(domain, density).as_slice()
            );
            let certificate = plan.current_certificate(&workspace).unwrap();
            assert_eq!(plan.verify(&certificate), Ok(()));
            assert!(certificate.rounds <= plan.round_bound());
        }
    }
}
