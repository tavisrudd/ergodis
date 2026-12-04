//! Emit the Lean/Rust boundary fixture family: seeded admitted sources, their
//! Rust grounding, the from-zero certificate, one pointwise improvement with
//! its incremental sweep count, and rejected single-mutation certificates.
//!
//! Every number in the output is produced by the same code the provider ships;
//! the Lean side re-derives the claims by kernel reduction against its own
//! definition of the synchronous iterate. Usage:
//!
//! ```text
//! cargo run --release -p ergodis-rules --example lean_boundary_fixtures -- <output-dir>
//! ```
//!
//! The generator is deterministic: one file per domain size, cases seeded by
//! `(domain, index)`, no ambient randomness.

use ergodis_contract::rule_contract::{
    self as contract, Atom, Fact, Program, Relation, Rule, Term,
};
use ergodis_rules::WeightedRulePlan;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;

const CASES_PER_DOMAIN: u64 = 10;
const DOMAINS: [u32; 4] = [3, 4, 5, 6];
const MAX_COST: u32 = 20;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

fn source(domain: u32, facts: Vec<Fact>) -> Program {
    let variable = |name: &str| Term::Variable(name.to_owned());
    Program {
        schema: contract::SCHEMA.to_owned(),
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
        rules: vec![Rule {
            head: Atom {
                relation: "dist".to_owned(),
                terms: vec![variable("y")],
            },
            body: vec![
                Atom {
                    relation: "dist".to_owned(),
                    terms: vec![variable("x")],
                },
                Atom {
                    relation: "edge".to_owned(),
                    terms: vec![variable("x"), variable("y")],
                },
            ],
        }],
        symmetries: Vec::new(),
    }
}

fn random_source(rng: &mut Rng, domain: u32) -> Program {
    let mut facts = Vec::new();
    for x in 0..domain {
        for y in 0..domain {
            if rng.below(10) < 7 {
                let cost = rng.below(u64::from(MAX_COST) + 1) as u32;
                facts.push(Fact {
                    relation: "edge".to_owned(),
                    tuple: vec![x, y],
                    cost,
                });
            }
        }
    }
    facts.push(Fact {
        relation: "dist".to_owned(),
        tuple: vec![0],
        cost: 0,
    });
    source(domain, facts)
}

/// Lower a random nonempty subset of edge coordinates; absent edges may appear.
fn improve(rng: &mut Rng, base: &Program) -> Program {
    let mut facts = base.facts.clone();
    let domain = base.domain;
    let mut changed = false;
    while !changed {
        for x in 0..domain {
            for y in 0..domain {
                if rng.below(10) >= 3 {
                    continue;
                }
                let slot = facts
                    .iter()
                    .position(|f| f.relation == "edge" && f.tuple == [x, y]);
                match slot {
                    Some(i) if facts[i].cost > 0 => {
                        facts[i].cost = rng.below(u64::from(facts[i].cost)) as u32;
                        changed = true;
                    }
                    Some(_) => {}
                    None => {
                        let cost = rng.below(u64::from(MAX_COST) + 1) as u32;
                        facts.push(Fact {
                            relation: "edge".to_owned(),
                            tuple: vec![x, y],
                            cost,
                        });
                        changed = true;
                    }
                }
            }
        }
    }
    // Keep declaration order stable: edges first in (x, y) order, then dist.
    let mut edges: Vec<Fact> = facts
        .iter()
        .filter(|f| f.relation == "edge")
        .cloned()
        .collect();
    edges.sort_by_key(|f| (f.tuple[0], f.tuple[1]));
    let dist: Vec<Fact> = facts
        .iter()
        .filter(|f| f.relation == "dist")
        .cloned()
        .collect();
    edges.extend(dist);
    source(domain, edges)
}

fn grounding(program: &Program) -> Value {
    let grounded = contract::ground(program).expect("admitted source");
    let products: Vec<Vec<u32>> = grounded
        .products()
        .iter()
        .map(|p| vec![p.output, p.left, p.right])
        .collect();
    let outputs: BTreeSet<u32> = grounded.products().iter().map(|p| p.output).collect();
    json!({
        "scalar_count": grounded.inputs().len(),
        "inputs": grounded.inputs(),
        "products": products.concat(),
        "product_count": products.len(),
        "distinct_outputs": outputs.len(),
    })
}

fn mutations(rng: &mut Rng, values: &[u32]) -> Vec<(String, Vec<u32>)> {
    let n = values.len();
    let mut out = Vec::new();
    // Perturb one finite coordinate by one in a direction that stays in range.
    let finite: Vec<usize> = (0..n).filter(|&i| values[i] != u32::MAX).collect();
    if let Some(&i) = finite.get(rng.below(finite.len() as u64) as usize) {
        let mut v = values.to_vec();
        v[i] = if v[i] == 0 { 1 } else { v[i] - 1 };
        out.push(("perturb".to_owned(), v));
    }
    // Swap two coordinates with distinct values.
    for _ in 0..16 {
        let a = rng.below(n as u64) as usize;
        let b = rng.below(n as u64) as usize;
        if values[a] != values[b] {
            let mut v = values.to_vec();
            v.swap(a, b);
            out.push(("swap".to_owned(), v));
            break;
        }
    }
    // Drop the last entry; the checker requires exact length.
    let mut dropped = values.to_vec();
    dropped.pop();
    out.push(("drop".to_owned(), dropped));
    out
}

fn case(domain: u32, index: u64) -> Value {
    let mut rng = Rng((u64::from(domain) << 32) | index);
    let base = random_source(&mut rng, domain);
    let plan = WeightedRulePlan::new(base.clone()).expect("admitted source");
    let mut workspace = plan.workspace();
    let certificate = plan.certificate(&mut workspace).expect("evaluation");
    plan.verify(&certificate).expect("self replay");
    let improved = improve(&mut rng, &base);
    let improved_plan = WeightedRulePlan::new(improved.clone()).expect("admitted improvement");
    let sweeps = plan
        .update_into(&improved_plan, &mut workspace)
        .expect("incremental update");
    let improved_values = workspace.values().to_vec();
    let fresh = improved_plan
        .certificate(&mut improved_plan.workspace())
        .expect("fresh");
    assert_eq!(fresh.values, improved_values, "incremental equals fresh");
    let rejected: serde_json::Map<String, Value> = mutations(&mut rng, &certificate.values)
        .into_iter()
        .map(|(kind, values)| (kind, json!(values)))
        .collect();
    let improved_support = improved_plan
        .support_certificate(&workspace)
        .expect("improved support");
    let mut base_workspace = plan.workspace();
    plan.evaluate_into(&mut base_workspace).expect("evaluation");
    let base_support = plan
        .support_certificate(&base_workspace)
        .expect("base support");
    plan.verify_support(&base_support)
        .expect("base support check");
    improved_plan
        .verify_support(&improved_support)
        .expect("improved support check");
    json!({
        "index": index,
        "source": base,
        "grounding": grounding(&base),
        "certificate": { "rounds": certificate.rounds, "values": certificate.values },
        "support": { "ranks": base_support.ranks, "witnesses": base_support.witnesses },
        "improvement": {
            "source": improved,
            "grounding": grounding(&improved),
            "sweeps": sweeps.rounds,
            "values": improved_values,
            "support": {
                "ranks": improved_support.ranks,
                "witnesses": improved_support.witnesses,
            },
        },
        "rejected": rejected,
    })
}

const RAW_CASES: u64 = 10;

/// A raw scalar program: `n` coordinates with the unit last, inputs from
/// `0..=1000` or absent, and up to `3n` products drawn uniformly, so that
/// cycles, self products and outputs reused as factors all occur.
fn raw_case(index: u64) -> Value {
    let mut rng = Rng((7u64 << 32) | index);
    let n = 6 + (rng.below(19) as usize); // 6..=24 coordinates
    let unit = n as u32 - 1;
    let mut inputs: Vec<u32> = (0..unit)
        .map(|_| {
            if rng.below(4) == 0 {
                u32::MAX
            } else {
                rng.below(1001) as u32
            }
        })
        .collect();
    inputs.push(0);
    let count = rng.below(3 * n as u64 + 1) as usize;
    let products: Vec<(u32, u32, u32)> = (0..count)
        .map(|_| {
            (
                rng.below(u64::from(unit)) as u32,
                rng.below(u64::from(unit)) as u32,
                rng.below(u64::from(unit) + 1) as u32,
            )
        })
        .collect();
    let plan = WeightedRulePlan::from_scalars(&inputs, &products).expect("raw program");
    let mut workspace = plan.workspace();
    let certificate = plan.certificate(&mut workspace).expect("evaluation");
    plan.verify(&certificate).expect("self replay");
    let support = plan.support_certificate(&workspace).expect("support");
    plan.verify_support(&support).expect("support check");
    let rejected: serde_json::Map<String, Value> = mutations(&mut rng, &certificate.values)
        .into_iter()
        .map(|(kind, values)| (kind, json!(values)))
        .collect();
    let flat: Vec<u32> = products.iter().flat_map(|&(o, l, r)| [o, l, r]).collect();
    json!({
        "index": index,
        "grounding": {
            "scalar_count": n,
            "inputs": inputs,
            "products": flat,
            "product_count": products.len(),
        },
        "certificate": { "rounds": certificate.rounds, "values": certificate.values },
        "support": { "ranks": support.ranks, "witnesses": support.witnesses },
        "rejected": rejected,
    })
}

fn main() {
    let output: PathBuf = std::env::args().nth(1).expect("output directory").into();
    std::fs::create_dir_all(&output).expect("create output directory");
    for domain in DOMAINS {
        // Keyed by case name so that a consumer walking JSON object keys can
        // address every table without array indexing.
        let cases: serde_json::Map<String, Value> = (0..CASES_PER_DOMAIN)
            .map(|i| (format!("case{i}"), case(domain, i)))
            .collect();
        let document = json!({
            "schema": "lean-boundary-fixtures.v1",
            "domain": domain,
            "cases": cases,
        });
        let path = output.join(format!("domain-{domain}.json"));
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&document).expect("json"),
        )
        .expect("write fixture");
        println!("{}", path.display());
    }
    let raw: serde_json::Map<String, Value> = (0..RAW_CASES)
        .map(|i| (format!("case{i}"), raw_case(i)))
        .collect();
    let path = output.join("raw.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "schema": "lean-boundary-fixtures.v1",
            "cases": raw,
        }))
        .expect("json"),
    )
    .expect("write fixture");
    println!("{}", path.display());
    // Further source files on the command line, typically the retained
    // hand-transcribed programs, get their grounding emitted for correspondence.
    for argument in std::env::args().skip(2) {
        let source_path = PathBuf::from(&argument);
        let text = std::fs::read_to_string(&source_path).expect("readable source");
        let program: Program = serde_json::from_str(&text).expect("admitted source");
        let stem = source_path
            .file_stem()
            .expect("file name")
            .to_string_lossy();
        let path = output.join(format!("{stem}-grounding.json"));
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&grounding(&program)).expect("json"),
        )
        .expect("write grounding");
        println!("{}", path.display());
    }
}
