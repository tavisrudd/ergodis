//! Where the per-update cost of `RecursiveQuery::replace` actually goes.
//!
//! Ignored by default: it is a measurement, not an assertion about timing.
//! Run it with
//! `cargo test -p ergodis-runtime --release --test perf update_cost::per_update_cost_split -- --ignored --exact --nocapture --test-threads=1`.
//! Every stage below is the same work `replace` performs internally, driven
//! through the same public entry points and in the same order, plus a full
//! re-grounding of the updated source as the control the incremental rebind
//! replaced.

use ergodis_contract::rule_contract::{self as contract, Fact, Program, Relation, SCHEMA};
use ergodis_contract::weight::BoundedMinPlus;
use ergodis_rules::WeightedRulePlan;
use ergodis_runtime::recursive::{FactReplacement, RecursiveQuery};
use ergodis_verify::grounded::{verify as verify_grounded, Verified};
use std::time::{Duration, Instant};

/// A unit-cost ring on `domain` vertices with every chord at cost 1,000, the
/// shape the replay profile uses. `dist(0)` is the only origin.
fn ring(domain: u32) -> Program {
    let mut facts = vec![Fact {
        relation: "dist".into(),
        tuple: vec![0],
        cost: 0,
    }];
    for x in 0..domain {
        for y in 0..domain {
            let chain = y == (x + 1) % domain;
            facts.push(Fact {
                relation: "edge".into(),
                tuple: vec![x, y],
                cost: if chain { 1 } else { 1_000 },
            });
        }
    }
    Program {
        schema: SCHEMA.into(),
        semiring: "bounded-min-plus-u32".into(),
        stability: 0,
        domain,
        relations: vec![
            Relation {
                name: "edge".into(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "dist".into(),
                arity: 1,
                input: false,
            },
        ],
        facts,
        rules: contract::parse_rules("dist(y) :- dist(x), edge(x,y).").unwrap(),
        symmetries: vec![],
    }
}

fn mean_ns(total: Duration, updates: u32) -> u128 {
    total.as_nanos() / u128::from(updates)
}

#[test]
#[ignore = "measurement, not an assertion"]
fn per_update_cost_split() {
    const UPDATES: u32 = 200;
    println!("domain,stage,mean_ns");
    for domain in [16u32, 24, 32] {
        let source = ring(domain);
        // End to end, through the public transactional entry point.
        let mut query = RecursiveQuery::new(source.clone(), UPDATES + 1).unwrap();
        let start = Instant::now();
        for step in 0..UPDATES {
            let request = FactReplacement {
                schema: 1,
                expected_sequence: query.sequence(),
                expected_source: query.source_id(),
                relation: "edge".into(),
                tuple: vec![0, 1],
                expected_old: query.input("edge", &[0, 1]).unwrap(),
                value: 1 + step % 3,
            };
            query.replace(&request).unwrap();
        }
        let end_to_end = start.elapsed();

        // The same work, stage by stage.
        let mut plan = WeightedRulePlan::new(source.clone()).unwrap();
        let mut workspace = plan.workspace();
        plan.evaluate_into(&mut workspace).unwrap();
        let mut certificate = plan.current_certificate(&workspace).unwrap();
        certificate.rounds = plan.round_bound();
        let mut checked = match verify_grounded(plan.source(), &certificate).unwrap() {
            Verified::BoundedMinPlus(graph) => graph,
            Verified::Boolean(_) => unreachable!("min-plus source"),
        };
        let slot = plan.fact_slot("edge", &[0, 1]).unwrap();
        let mut with_fact = Duration::ZERO;
        let mut regrounding = Duration::ZERO;
        let mut program_clone = Duration::ZERO;
        let mut facts_json = Duration::ZERO;
        let mut workspace_clone = Duration::ZERO;
        let mut producer = Duration::ZERO;
        let mut certificate_build = Duration::ZERO;
        let mut checker = Duration::ZERO;
        let mut serialization = Duration::ZERO;
        for step in 0..UPDATES {
            let old = plan.input(slot).unwrap();
            let value = 1 + step % 3;

            let at = Instant::now();
            let updated = plan.with_fact("edge", &[0, 1], value).unwrap();
            with_fact += at.elapsed();

            // Control: what the same step cost before the incremental rebind.
            let at = Instant::now();
            contract::ground(updated.source()).unwrap();
            regrounding += at.elapsed();

            // The two irreducible pieces inside `with_fact`: it holds the typed
            // source, and the identity is defined over the facts array.
            let at = Instant::now();
            let cloned = plan.source().clone();
            program_clone += at.elapsed();
            let at = Instant::now();
            serde_json::to_vec(&cloned.facts).unwrap();
            facts_json += at.elapsed();

            let at = Instant::now();
            let mut candidate = workspace.clone();
            workspace_clone += at.elapsed();

            let at = Instant::now();
            plan.update_into(&updated, &mut candidate).unwrap();
            producer += at.elapsed();

            let at = Instant::now();
            let mut next = updated.current_certificate(&candidate).unwrap();
            next.rounds = updated.round_bound();
            certificate_build += at.elapsed();

            let claim: Vec<_> = next.values.iter().copied().map(BoundedMinPlus).collect();
            let at = Instant::now();
            let mut candidate_checked = checked.clone();
            candidate_checked
                .replace_input(
                    checked.sequence(),
                    slot,
                    BoundedMinPlus(old),
                    BoundedMinPlus(value),
                    &claim,
                )
                .unwrap();
            checker += at.elapsed();

            let at = Instant::now();
            serde_json::to_string(&next).unwrap();
            serialization += at.elapsed();

            plan = updated;
            workspace = candidate;
            checked = candidate_checked;
        }
        for (stage, total) in [
            ("replace_end_to_end", end_to_end),
            ("with_fact_source_and_identity", with_fact),
            ("full_regrounding_control", regrounding),
            ("program_clone_control", program_clone),
            ("facts_serialization_control", facts_json),
            ("workspace_clone", workspace_clone),
            ("producer_update_into", producer),
            ("certificate_build", certificate_build),
            ("checked_clone_and_replace_input", checker),
            ("certificate_serialization", serialization),
        ] {
            println!("{domain},{stage},{}", mean_ns(total, UPDATES));
        }
    }
}
