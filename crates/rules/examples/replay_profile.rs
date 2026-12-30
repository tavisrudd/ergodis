//! Repeated warm rule evaluation over deterministic sparse, dense or
//! competitive distance inputs, under the compiled dependency frontier, a plain
//! contiguous full scan, or the evaluator that keeps no list of products. Compilation and worker setup are outside
//! the measured evaluator loop.
//!
//! `competitive` is the negative control: its frontier stays dense for the
//! whole run, so it is the case where the full scan is expected to win.

#[path = "../tests/support/density.rs"]
mod density;

use density::Density;
use ergodis_contract::rule_contract;
use ergodis_rules::ordered::OrderedPlan;
use ergodis_rules::WeightedRulePlan;
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert!(
        (5..=6).contains(&args.len()),
        "usage: replay_profile DOMAIN REPEATS WORKERS sparse|dense|competitive \
         [frontier|full-scan|ordered]"
    );
    let domain: u32 = args[1].parse().unwrap();
    let repeats: u64 = args[2].parse().unwrap();
    let workers: usize = args[3].parse().unwrap();
    assert!((2..=32).contains(&domain) && repeats > 0 && (1..=12).contains(&workers));
    let density = Density::parse(&args[4]).expect("density must be sparse, dense or competitive");
    let evaluator = args.get(5).map_or("frontier", String::as_str);
    assert!(
        matches!(evaluator, "frontier" | "full-scan" | "ordered"),
        "evaluator must be frontier, full-scan or ordered"
    );
    let source = density::program(domain, density);
    let grounded = rule_contract::ground(&source).unwrap();
    let ordered = OrderedPlan::new(source.clone()).unwrap();
    let plan = WeightedRulePlan::new(source).unwrap();
    let expected = density::expected_distances(domain, density);
    let slots = density::distance_slots(domain);
    let bound = plan.round_bound();
    let start = Instant::now();
    let results = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..workers {
            let plan = &plan;
            let ordered = &ordered;
            let grounded = &grounded;
            let expected = &expected;
            let slots = slots.clone();
            handles.push(scope.spawn(move || {
                let mut workspace = plan.workspace();
                let mut ordered_workspace = ordered.workspace();
                let mut product_checks = 0;
                let mut rounds = 0;
                let mut values = Vec::new();
                let timed = Instant::now();
                for _ in 0..repeats {
                    if evaluator == "frontier" {
                        let result = plan.evaluate_into(black_box(&mut workspace)).unwrap();
                        product_checks += result.product_checks;
                        rounds += u64::from(result.rounds);
                        black_box(workspace.values());
                        values = workspace.values().to_vec();
                    } else if evaluator == "ordered" {
                        let workspace = black_box(&mut ordered_workspace);
                        ordered.evaluate_into(workspace).unwrap();
                        values = black_box(workspace.values()).to_vec();
                    } else {
                        let (scanned, scan_rounds, checks) = density::full_scan(
                            black_box(grounded.inputs()),
                            grounded.products(),
                            bound,
                        );
                        product_checks += checks;
                        rounds += u64::from(scan_rounds);
                        values = black_box(scanned);
                    }
                }
                let elapsed_ns = timed.elapsed().as_nanos();
                assert_eq!(&values[slots], expected.as_slice());
                (product_checks, rounds, elapsed_ns)
            }));
        }
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    println!(
        "{}",
        serde_json::json!({
            "domain": domain, "repeats": repeats, "workers": workers, "density": args[4],
            "evaluator": evaluator, "round_bound": bound,
            "worker_results": results, "wall_ns": start.elapsed().as_nanos(),
        })
    );
}
