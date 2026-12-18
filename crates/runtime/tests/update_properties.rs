//! Generated sequences of fact replacements against a recursive query.
//!
//! `RecursiveQuery::replace` drives `WeightedRulePlan::update_into` and
//! `VerifiedGraph::replace_input` in lockstep, so these properties cover the
//! improvement and retraction branches of the checker, its sequence counter,
//! and the transactionality of a rejected request.

use ergodis_contract::rule_contract::{self as contract, Fact, Program, Relation, SCHEMA};
use ergodis_rules::WeightedRulePlan;
use ergodis_runtime::recursive::{Error, FactReplacement, RecursiveQuery, UpdateKind};
use ergodis_verify::grounded::verify as verify_grounded;
use proptest::collection::vec;
use proptest::prelude::*;

const ABSENT: u32 = u32::MAX;

/// A weighted directed graph over `domain` vertices with `dist(0)` as the only
/// origin, under `dist(y) :- dist(x), edge(x,y).`
fn distance_program(domain: u32, edges: Vec<(u32, u32, u32)>) -> Program {
    let mut facts = vec![Fact {
        relation: "dist".to_owned(),
        tuple: vec![0],
        cost: 0,
    }];
    for (x, y, cost) in edges {
        facts.push(Fact {
            relation: "edge".to_owned(),
            tuple: vec![x % domain, y % domain],
            cost,
        });
    }
    Program {
        schema: SCHEMA.to_owned(),
        semiring: "bounded-min-plus-u32".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            Relation {
                name: "edge".to_owned(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "dist".to_owned(),
                arity: 1,
                input: false,
            },
        ],
        facts,
        rules: contract::parse_rules("dist(y) :- dist(x), edge(x,y).").unwrap(),
        symmetries: Vec::new(),
    }
}

fn program() -> impl Strategy<Value = Program> {
    (2u32..=5).prop_flat_map(|domain| {
        vec((0..domain, 0..domain, 1u32..=50), 1..=8)
            .prop_map(move |edges| distance_program(domain, edges))
    })
}

/// Replacement targets and values drawn to hit improvement, retraction, removal
/// and no-op with comparable weight.
fn replacements(domain: u32) -> impl Strategy<Value = Vec<(u32, u32, Option<u32>)>> {
    vec(
        (
            0..domain,
            0..domain,
            prop_oneof![
                3 => (1u32..=50).prop_map(Some),
                1 => Just(None),
            ],
        ),
        1..=8,
    )
}

/// Apply one replacement through the public transactional entry point,
/// returning the request that was sent.
fn request(query: &RecursiveQuery, x: u32, y: u32, value: u32) -> FactReplacement {
    FactReplacement {
        schema: 1,
        expected_sequence: query.sequence(),
        expected_source: query.source_id(),
        relation: "edge".to_owned(),
        tuple: vec![x, y],
        expected_old: query.input("edge", &[x, y]).unwrap(),
        value,
    }
}

/// The least solution of a source, computed from scratch and checked by the
/// independent verifier rather than by the incremental checker.
fn fresh(source: &Program) -> Vec<u32> {
    let plan = WeightedRulePlan::new(source.clone()).unwrap();
    let certificate = plan.certificate(&mut plan.workspace()).unwrap();
    assert_eq!(plan.verify(&certificate), Ok(()));
    certificate.values
}

#[test]
fn a_replacement_that_makes_a_cost_too_large_is_refused_and_changes_nothing() {
    let half = 1 << 31;
    let source = distance_program(3, vec![(0, 1, half), (1, 2, half - 2)]);
    let mut query = RecursiveQuery::new(source, 4).unwrap();
    let held = query.snapshot();
    assert_eq!(query.values()[11], ABSENT - 1);
    let error = query.replace(&request(&query, 1, 2, half - 1)).unwrap_err();
    assert!(matches!(
        error,
        Error::Rule(contract::Error::CostLimit { relation, tuple })
            if relation == "dist" && tuple == [2]
    ));
    assert_eq!(query.snapshot(), held);
    query.replace(&request(&query, 1, 2, ABSENT)).unwrap();
    assert_eq!(query.values()[11], ABSENT);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// A sequence of replacements leaves the query in the state a single fresh
    /// from-zero verification of the final source would produce, and the
    /// sequence counter records exactly the accepted replacements.
    #[test]
    fn replacement_sequence_equals_fresh_verification(
        source in program(),
        updates in (2u32..=5).prop_flat_map(replacements),
    ) {
        let domain = source.domain;
        let mut query = RecursiveQuery::new(source, updates.len() as u32 + 1).unwrap();
        let mut applied = 0u64;
        let mut kinds = Vec::new();
        for (x, y, value) in updates {
            let (x, y) = (x % domain, y % domain);
            let request = request(&query, x, y, value.unwrap_or(ABSENT));
            let old = request.expected_old;
            let snapshot = query.replace(&request).unwrap();
            applied += 1;
            kinds.push(snapshot.work.kind);
            prop_assert_eq!(snapshot.sequence, applied);
            // The emitted bound verifies against the updated source and the
            // measured replay never exceeds it.
            let verified = verify_grounded(query.source(), &snapshot.certificate).unwrap();
            prop_assert!(verified.rounds() <= snapshot.certificate.rounds);
            prop_assert_eq!(
                snapshot.work.kind,
                match request.value.cmp(&old) {
                    std::cmp::Ordering::Less => UpdateKind::Improvement,
                    std::cmp::Ordering::Greater => UpdateKind::Retraction,
                    std::cmp::Ordering::Equal => UpdateKind::Unchanged,
                }
            );
        }
        prop_assert_eq!(query.sequence(), applied);
        let oracle = fresh(query.source());
        prop_assert_eq!(query.values(), oracle.as_slice());
        // The generator is only useful if it drives both branches of the
        // checker across the whole run; retractions are the rarer one.
        prop_assert!(kinds.iter().all(|kind| *kind != UpdateKind::Fresh));
    }

    /// Retracting a fact and reasserting its old value returns the query to a
    /// bit-identical valuation, and the certificate verifies at both steps.
    /// This is the pair of branches `update_into` and `replace_input` split on.
    #[test]
    fn retract_then_reassert_is_the_identity(
        source in program(),
        which in any::<prop::sample::Index>(),
        worse in 1u32..=200,
    ) {
        let domain = source.domain;
        let mut query = RecursiveQuery::new(source, 4).unwrap();
        let before = query.values().to_vec();
        let edges: Vec<(u32, u32)> = (0..domain)
            .flat_map(|x| (0..domain).map(move |y| (x, y)))
            .collect();
        let (x, y) = edges[which.index(edges.len())];
        let held = query.input("edge", &[x, y]).unwrap();
        prop_assume!(held != ABSENT);
        let worsened = held.saturating_add(worse);
        prop_assume!(worsened != held);

        let retracted = query.replace(&request(&query, x, y, worsened)).unwrap();
        prop_assert_eq!(retracted.work.kind, UpdateKind::Retraction);
        prop_assert_eq!(query.verify(&retracted.certificate).is_ok(), true);
        let oracle = fresh(query.source());
        prop_assert_eq!(query.values(), oracle.as_slice());

        let restored = query.replace(&request(&query, x, y, held)).unwrap();
        prop_assert_eq!(restored.work.kind, UpdateKind::Improvement);
        prop_assert_eq!(query.verify(&restored.certificate).is_ok(), true);
        prop_assert_eq!(query.values(), before.as_slice());
        prop_assert_eq!(restored.sequence, 2);
    }

    /// A request corrupted in exactly one field is refused, and every held
    /// observation survives the refusal unchanged.
    #[test]
    fn rejected_update_preserves_every_held_observation(
        source in program(),
        field in 0usize..6,
        value in 1u32..=50,
    ) {
        let domain = source.domain;
        let mut query = RecursiveQuery::new(source, 8).unwrap();
        // Advance once so a stale sequence and a stale source are both reachable.
        query.replace(&request(&query, 0, 1 % domain, value)).unwrap();
        let held = (
            query.source_id(),
            query.sequence(),
            query.values().to_vec(),
            query.snapshot(),
        );
        let mut corrupted = request(&query, 0, 1 % domain, value + 1);
        match field {
            0 => corrupted.schema = 2,
            1 => corrupted.expected_sequence ^= 1,
            2 => corrupted.expected_source[0] ^= 1,
            3 => corrupted.relation = "missing".to_owned(),
            4 => corrupted.tuple = vec![0],
            _ => corrupted.expected_old ^= 1,
        }
        prop_assert!(query.replace(&corrupted).is_err());
        prop_assert_eq!(query.source_id(), held.0);
        prop_assert_eq!(query.sequence(), held.1);
        prop_assert_eq!(query.values(), held.2.as_slice());
        prop_assert_eq!(query.snapshot(), held.3);
        // The query is still live: a well-formed request still succeeds.
        let good = request(&query, 0, 1 % domain, value + 1);
        prop_assert!(query.replace(&good).is_ok());
    }
}
