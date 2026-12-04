use ergodis_contract::datalog::Slot;
use ergodis_contract::weighted::{
    self, Addend, PreparedWeightedAtom as Atom, PreparedWeightedFacts,
    PreparedWeightedRule as Rule, PreparedWeightedSource, RelationKind, TypedValue,
    WeightedEnvelope, WeightedRelation, WeightedResult,
};
use ergodis_rules::{WeightedPlan, WeightedWorkspace};
use std::collections::BTreeMap;

const SEED_X: [Slot; 1] = [Slot::Variable(0)];
const DIST_Y: [Slot; 1] = [Slot::Variable(1)];
const DIST_Z: [Slot; 1] = [Slot::Variable(2)];
const DIST_T: [Slot; 1] = [Slot::Variable(3)];
const DIST_X: [Slot; 1] = [Slot::Variable(0)];
const EDGE_XYW: [Slot; 3] = [Slot::Variable(0), Slot::Variable(1), Slot::Variable(2)];
const EDGE_XYW2: [Slot; 3] = [Slot::Variable(1), Slot::Variable(3), Slot::Variable(4)];
const GUARD_XY: [Slot; 2] = [Slot::Variable(0), Slot::Variable(1)];
const GUARD_YZ: [Slot; 2] = [Slot::Variable(1), Slot::Variable(2)];
const EDGE_YZW: [Slot; 3] = [Slot::Variable(1), Slot::Variable(2), Slot::Variable(3)];
const EDGE_ZTW: [Slot; 3] = [Slot::Variable(2), Slot::Variable(3), Slot::Variable(4)];
const RULE1_BODY: [Atom<'static>; 2] = [
    Atom {
        relation: 0,
        slots: &SEED_X,
    },
    Atom {
        relation: 2,
        slots: &EDGE_XYW,
    },
];
const RULE2_BODY: [Atom<'static>; 3] = [
    Atom {
        relation: 1,
        slots: &DIST_X,
    },
    Atom {
        relation: 2,
        slots: &EDGE_XYW,
    },
    Atom {
        relation: 2,
        slots: &EDGE_XYW2,
    },
];
const RULE3_BODY: [Atom<'static>; 3] = [
    Atom {
        relation: 1,
        slots: &DIST_X,
    },
    Atom {
        relation: 3,
        slots: &GUARD_XY,
    },
    Atom {
        relation: 2,
        slots: &EDGE_YZW,
    },
];
const RULE4_BODY: [Atom<'static>; 4] = [
    Atom {
        relation: 1,
        slots: &DIST_X,
    },
    Atom {
        relation: 3,
        slots: &GUARD_XY,
    },
    Atom {
        relation: 3,
        slots: &GUARD_YZ,
    },
    Atom {
        relation: 2,
        slots: &EDGE_ZTW,
    },
];
const EDGE_WEIGHT: [Addend; 1] = [Addend::BodyField {
    body_atom: 1,
    column: 2,
}];
const EDGE_WEIGHT_2: [Addend; 1] = [Addend::BodyField {
    body_atom: 2,
    column: 2,
}];
const EDGE_WEIGHT_3: [Addend; 1] = [Addend::BodyField {
    body_atom: 3,
    column: 2,
}];
const TWO_EDGE_WEIGHTS: [Addend; 2] = [
    Addend::BodyField {
        body_atom: 1,
        column: 2,
    },
    Addend::BodyField {
        body_atom: 2,
        column: 2,
    },
];
const RULES: [Rule<'static>; 4] = [
    Rule {
        head: Atom {
            relation: 1,
            slots: &DIST_Y,
        },
        body: &RULE1_BODY,
        variables: 3,
        addends: &EDGE_WEIGHT,
    },
    Rule {
        head: Atom {
            relation: 1,
            slots: &DIST_T,
        },
        body: &RULE2_BODY,
        variables: 5,
        addends: &TWO_EDGE_WEIGHTS,
    },
    Rule {
        head: Atom {
            relation: 1,
            slots: &DIST_Z,
        },
        body: &RULE3_BODY,
        variables: 4,
        addends: &EDGE_WEIGHT_2,
    },
    Rule {
        head: Atom {
            relation: 1,
            slots: &DIST_T,
        },
        body: &RULE4_BODY,
        variables: 5,
        addends: &EDGE_WEIGHT_3,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    Overflow,
    Budget,
}

fn reference(
    source: &weighted::AdmittedWeighted,
    work_limit: u64,
) -> Result<WeightedResult, Refusal> {
    let mut rows: Vec<BTreeMap<Vec<u32>, u32>> =
        source.relations.iter().map(|_| BTreeMap::new()).collect();
    for (relation, meta) in source.relations.iter().enumerate() {
        let arity = usize::from(meta.key_arity);
        let costs = source.costs[relation].as_ref();
        for (row, tuple) in source.tuples[relation].chunks_exact(arity).enumerate() {
            rows[relation].insert(tuple.to_vec(), costs.map_or(0, |all| all[row]));
        }
    }
    let mut work = 0u64;
    for _round in 0..64 {
        let snapshot: Vec<Vec<(Vec<u32>, u32)>> = rows
            .iter()
            .map(|r| r.iter().map(|(k, &v)| (k.clone(), v)).collect())
            .collect();
        let mut changed = false;
        for rule in &source.rules {
            let mut lengths = [0usize; 4];
            for (i, atom) in rule.body.iter().enumerate() {
                lengths[i] = snapshot[atom.relation as usize].len();
            }
            if lengths[..rule.body.len()].contains(&0) {
                continue;
            }
            let mut choice = [0usize; 4];
            loop {
                work = work.checked_add(1).ok_or(Refusal::Budget)?;
                if work > work_limit {
                    return Err(Refusal::Budget);
                }
                let mut bindings = [u32::MAX; 8];
                let mut tuples: [&[u32]; 4] = [&[]; 4];
                let mut costs = [None; 4];
                let mut matches = true;
                for (i, atom) in rule.body.iter().enumerate() {
                    let r = atom.relation as usize;
                    let (tuple, cost) = &snapshot[r][choice[i]];
                    tuples[i] = tuple;
                    if source.relations[r].kind == RelationKind::Weighted {
                        costs[i] = Some(*cost);
                    }
                    if !unify(&atom.slots, tuple, &mut bindings) {
                        matches = false;
                        break;
                    }
                }
                if matches {
                    let head: Vec<u32> = rule
                        .head
                        .slots
                        .iter()
                        .map(|slot| match *slot {
                            Slot::Constant(value) => value,
                            Slot::Variable(variable) => bindings[variable as usize],
                        })
                        .collect();
                    let mut total = 0u32;
                    for (i, atom) in rule.body.iter().enumerate() {
                        if source.relations[atom.relation as usize].kind == RelationKind::Weighted {
                            total = total
                                .checked_add(costs[i].ok_or(Refusal::Overflow)?)
                                .filter(|&x| x != u32::MAX)
                                .ok_or(Refusal::Overflow)?;
                        }
                    }
                    for addend in &rule.addends {
                        let value = match *addend {
                            Addend::Literal(value) => value,
                            Addend::BodyField { body_atom, column } => {
                                let id = tuples[body_atom as usize][column as usize] as usize;
                                match source.values.get(id) {
                                    Some(TypedValue::Integer(value))
                                        if *value >= 0 && *value < i64::from(u32::MAX) =>
                                    {
                                        *value as u32
                                    }
                                    _ => return Err(Refusal::Overflow),
                                }
                            }
                        };
                        total = total
                            .checked_add(value)
                            .filter(|&x| x != u32::MAX)
                            .ok_or(Refusal::Overflow)?;
                    }
                    let target = &mut rows[rule.head.relation as usize];
                    match target.get_mut(&head) {
                        Some(old) if total < *old => {
                            *old = total;
                            changed = true;
                        }
                        None => {
                            target.insert(head, total);
                            changed = true;
                        }
                        _ => {}
                    }
                }
                let mut position = rule.body.len();
                while position != 0 {
                    position -= 1;
                    choice[position] += 1;
                    if choice[position] < lengths[position] {
                        break;
                    }
                    choice[position] = 0;
                }
                if position == 0 && choice[0] == 0 {
                    break;
                }
            }
        }
        if !changed {
            return Ok(to_result(source, &rows));
        }
    }
    Err(Refusal::Budget)
}

fn unify(slots: &[Slot], tuple: &[u32], bindings: &mut [u32; 8]) -> bool {
    for (slot, &value) in slots.iter().zip(tuple) {
        match *slot {
            Slot::Constant(c) if c != value => return false,
            Slot::Constant(_) => {}
            Slot::Variable(v) => {
                let bound = &mut bindings[v as usize];
                if *bound == u32::MAX {
                    *bound = value;
                } else if *bound != value {
                    return false;
                }
            }
        }
    }
    true
}

fn to_result(
    source: &weighted::AdmittedWeighted,
    rows: &[BTreeMap<Vec<u32>, u32>],
) -> WeightedResult {
    let mut out = WeightedResult {
        relation_counts: Vec::with_capacity(rows.len()),
        tuples: Vec::new(),
        costs: Vec::new(),
    };
    for (relation, entries) in rows.iter().enumerate() {
        if source.relations[relation].kind == RelationKind::Structural {
            out.relation_counts.push(0);
            continue;
        }
        out.relation_counts.push(entries.len() as u32);
        for (tuple, cost) in entries {
            out.tuples.extend(tuple);
            out.costs.push(*cost);
        }
    }
    out
}

struct Fixture {
    values: Vec<TypedValue>,
    relations: Vec<WeightedRelation<'static>>,
    seed_tuples: Vec<u32>,
    seed_costs: Vec<u32>,
    dist_tuples: Vec<u32>,
    dist_costs: Vec<u32>,
    edges: Vec<u32>,
    guards: Vec<u32>,
}

struct EvaluatedCase {
    source_bytes: Vec<u8>,
    result_bytes: Vec<u8>,
    envelope: Vec<u8>,
    result: WeightedResult,
}

fn source_for(seed: u64) -> Fixture {
    let mut state = seed;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % 100) as u32
    };
    let values = vec![
        TypedValue::Other,
        TypedValue::Other,
        TypedValue::Other,
        TypedValue::Other,
        TypedValue::Integer(0),
        TypedValue::Integer(1),
    ];
    let relations = vec![
        WeightedRelation {
            name: "seed",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: true,
        },
        WeightedRelation {
            name: "dist",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: false,
        },
        WeightedRelation {
            name: "edge",
            key_arity: 3,
            kind: RelationKind::Structural,
            input: true,
        },
        WeightedRelation {
            name: "guard",
            key_arity: 2,
            kind: RelationKind::Structural,
            input: true,
        },
    ];
    let seed_tuples = vec![0, 0, 1];
    let seed_costs = vec![8, 4, 2];
    let dist_tuples = vec![2, 2];
    let dist_costs = vec![12, 7];
    let mut edges = Vec::new();
    let mut guards = Vec::new();
    for from in 0..4u32 {
        for to in 0..4u32 {
            if next() % 3 == 0 {
                edges.extend([from, to, 4 + next() % 2]);
            }
            if from != to && next() % 2 == 0 {
                guards.extend([from, to]);
            }
        }
    }
    edges.extend([0, 1, 4, 1, 0, 4, 1, 2, 4]);
    Fixture {
        values,
        relations,
        seed_tuples,
        seed_costs,
        dist_tuples,
        dist_costs,
        edges,
        guards,
    }
}

fn run_case(seed: u64) -> Result<EvaluatedCase, Refusal> {
    let fixture = source_for(seed);
    let facts = [
        PreparedWeightedFacts {
            tuples: &fixture.seed_tuples,
            costs: Some(&fixture.seed_costs),
        },
        PreparedWeightedFacts {
            tuples: &fixture.dist_tuples,
            costs: Some(&fixture.dist_costs),
        },
        PreparedWeightedFacts {
            tuples: &fixture.edges,
            costs: None,
        },
        PreparedWeightedFacts {
            tuples: &fixture.guards,
            costs: None,
        },
    ];
    let source = PreparedWeightedSource {
        domain: 6,
        values: &fixture.values,
        relations: &fixture.relations,
        rules: &RULES,
        facts: &facts,
    };
    let source_bytes = weighted::encode_weighted_prepared(&source)
        .unwrap_or_else(|e| panic!("source admission refusal {e:?}; seed={seed}"));
    let admitted = weighted::decode_weighted_prepared(&source_bytes)
        .unwrap_or_else(|e| panic!("source decode refusal {e:?}; seed={seed}"));
    let expected = reference(&admitted, 200_000)?;
    let producer = WeightedPlan::new(admitted.clone(), 64, 200_000)
        .unwrap_or_else(|e| panic!("producer plan refusal {e:?}; seed={seed}"));
    let mut workspace = producer
        .workspace()
        .unwrap_or_else(|e| panic!("producer workspace refusal {e:?}; seed={seed}"));
    let actual = producer
        .evaluate(&mut workspace)
        .unwrap_or_else(|e| panic!("producer evaluation refusal {e:?}; seed={seed}"));
    assert_eq!(actual, expected, "seed={seed}");
    let result_bytes = weighted::encode_weighted_result_for_source(&actual, &admitted)
        .unwrap_or_else(|e| panic!("result encoding refusal {e:?}; seed={seed}"));
    let envelope = weighted::encode_weighted_envelope(WeightedEnvelope {
        source_id: weighted::weighted_identity(&source_bytes),
        result_id: weighted::weighted_result_identity(&result_bytes),
    });
    ergodis_verify::weighted::verify(&source_bytes, &result_bytes, &envelope)
        .expect("independent verifier accepts reference-equal result");
    Ok(EvaluatedCase {
        source_bytes,
        result_bytes,
        envelope,
        result: actual,
    })
}

#[test]
fn seeded_tiny_programs_match_the_naive_reference_and_detached_checker() {
    for seed in (0u64..64).chain([0xC1194, 0x5eed_cafe, 0xdead_beef]) {
        run_case(seed).unwrap_or_else(|e| panic!("reference refusal {e:?}; seed={seed}"));
    }
    let result = run_case(1).unwrap().result;
    let seed_rows = result.relation_counts[0] as usize;
    let dist_count = result.relation_counts[1] as usize;
    let key2 = result.tuples[seed_rows..seed_rows + dist_count]
        .iter()
        .position(|&key| key == 2)
        .expect("the direct fact has a finite result row");
    assert!(
        result.costs[seed_rows + key2] < 7,
        "the recursive route improves the direct fact"
    );
}

#[test]
fn malformed_and_semantically_mutated_results_are_refused() {
    let EvaluatedCase {
        source_bytes,
        result_bytes,
        envelope: envelope_bytes,
        result: mut claim,
    } = run_case(0x1234).unwrap();
    assert!(ergodis_verify::weighted::verify(
        &source_bytes,
        &result_bytes[..result_bytes.len() - 1],
        &envelope_bytes
    )
    .is_err());
    let source = weighted::decode_weighted_prepared(&source_bytes).unwrap();
    let seed_rows = claim.relation_counts[0] as usize;
    assert!(claim.relation_counts[1] > 0);
    claim.costs[seed_rows] = 0;
    let changed = weighted::encode_weighted_result_for_source(&claim, &source).unwrap();
    let rebound = weighted::encode_weighted_envelope(WeightedEnvelope {
        source_id: weighted::weighted_identity(&source_bytes),
        result_id: weighted::weighted_result_identity(&changed),
    });
    assert!(ergodis_verify::weighted::verify(&source_bytes, &changed, &rebound).is_err());
}

#[test]
fn producer_and_reference_both_refuse_overflowing_paths() {
    // The smallest fixed fixture that reaches the same checked offset in both paths.
    let relations = [
        WeightedRelation {
            name: "seed",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: true,
        },
        WeightedRelation {
            name: "dist",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: false,
        },
        WeightedRelation {
            name: "edge",
            key_arity: 3,
            kind: RelationKind::Structural,
            input: true,
        },
        WeightedRelation {
            name: "guard",
            key_arity: 2,
            kind: RelationKind::Structural,
            input: true,
        },
    ];
    let values = [
        TypedValue::Other,
        TypedValue::Other,
        TypedValue::Other,
        TypedValue::Other,
        TypedValue::Integer(0),
        TypedValue::Integer(1),
    ];
    let seed_tuple = [0u32];
    let seed_cost = [u32::MAX - 1];
    let edge_tuple = [0u32, 1, 5];
    let facts = [
        PreparedWeightedFacts {
            tuples: &seed_tuple,
            costs: Some(&seed_cost),
        },
        PreparedWeightedFacts {
            tuples: &[],
            costs: Some(&[]),
        },
        PreparedWeightedFacts {
            tuples: &edge_tuple,
            costs: None,
        },
        PreparedWeightedFacts {
            tuples: &[],
            costs: None,
        },
    ];
    let source = PreparedWeightedSource {
        domain: 6,
        values: &values,
        relations: &relations,
        rules: &RULES,
        facts: &facts,
    };
    let bytes = weighted::encode_weighted_prepared(&source).unwrap();
    let admitted = weighted::decode_weighted_prepared(&bytes).unwrap();
    assert_eq!(reference(&admitted, 200_000), Err(Refusal::Overflow));
    let plan = WeightedPlan::new(admitted, 16, 200_000).unwrap();
    let mut workspace: WeightedWorkspace = plan.workspace().unwrap();
    assert!(plan.evaluate(&mut workspace).is_err());
}

#[test]
fn weighted_graph_kernel_matches_independent_python_bellman_ford() {
    use std::process::Command;

    let output = Command::new("python3")
        .args(["-c", include_str!("weighted_oracle.py")])
        .output()
        .expect("Python Bellman-Ford oracle must run");
    assert!(
        output.status.success(),
        "oracle stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cases: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert!(cases.len() >= 16);
    for case in cases {
        let seed = case["seed"].as_u64().unwrap();
        let n = case["n"].as_u64().unwrap() as u32;
        let mut seeds: Vec<[u32; 2]> = serde_json::from_value(case["seeds"].clone()).unwrap();
        let mut edges: Vec<[u32; 3]> = serde_json::from_value(case["edges"].clone()).unwrap();
        seeds.sort_unstable();
        edges.sort_unstable();
        let expected: Vec<Option<u32>> = serde_json::from_value(case["distances"].clone()).unwrap();
        let values: Vec<_> = (0..n).map(|x| TypedValue::Integer(i64::from(x))).collect();
        let relations = [
            WeightedRelation {
                name: "seed",
                key_arity: 1,
                kind: RelationKind::Weighted,
                input: true,
            },
            WeightedRelation {
                name: "dist",
                key_arity: 1,
                kind: RelationKind::Weighted,
                input: false,
            },
            WeightedRelation {
                name: "edge",
                key_arity: 3,
                kind: RelationKind::Structural,
                input: true,
            },
        ];
        let seed_tuples: Vec<u32> = seeds.iter().map(|row| row[0]).collect();
        let seed_costs: Vec<u32> = seeds.iter().map(|row| row[1]).collect();
        let edge_tuples: Vec<u32> = edges.iter().flat_map(|row| row.iter().copied()).collect();
        let facts = [
            PreparedWeightedFacts {
                tuples: &seed_tuples,
                costs: Some(&seed_costs),
            },
            PreparedWeightedFacts {
                tuples: &[],
                costs: Some(&[]),
            },
            PreparedWeightedFacts {
                tuples: &edge_tuples,
                costs: None,
            },
        ];
        let dist_x = [Slot::Variable(0)];
        let dist_y = [Slot::Variable(1)];
        let edge_xyw = [Slot::Variable(0), Slot::Variable(1), Slot::Variable(2)];
        let seed_x = [Slot::Variable(0)];
        let seed_body = [Atom {
            relation: 0,
            slots: &seed_x,
        }];
        let recursive_body = [
            Atom {
                relation: 1,
                slots: &dist_x,
            },
            Atom {
                relation: 2,
                slots: &edge_xyw,
            },
        ];
        let no_addends = [];
        let addends = [Addend::BodyField {
            body_atom: 1,
            column: 2,
        }];
        let rules = [
            Rule {
                head: Atom {
                    relation: 1,
                    slots: &dist_x,
                },
                body: &seed_body,
                variables: 1,
                addends: &no_addends,
            },
            Rule {
                head: Atom {
                    relation: 1,
                    slots: &dist_y,
                },
                body: &recursive_body,
                variables: 3,
                addends: &addends,
            },
        ];
        let source = PreparedWeightedSource {
            domain: n,
            values: &values,
            relations: &relations,
            rules: &rules,
            facts: &facts,
        };
        let encoded = weighted::encode_weighted_prepared(&source)
            .unwrap_or_else(|e| panic!("source admission {e:?}; seed={seed}"));
        let admitted = weighted::decode_weighted_prepared(&encoded)
            .unwrap_or_else(|e| panic!("source decode {e:?}; seed={seed}"));
        let plan = WeightedPlan::new(admitted, n * n, 100_000)
            .unwrap_or_else(|e| panic!("plan refusal {e:?}; seed={seed}"));
        let mut workspace = plan
            .workspace()
            .unwrap_or_else(|e| panic!("workspace refusal {e:?}; seed={seed}"));
        let result = plan
            .evaluate(&mut workspace)
            .unwrap_or_else(|e| panic!("evaluation refusal {e:?}; seed={seed}"));
        let dist_rows = result.relation_counts[1] as usize;
        let tuple_offset = result.relation_counts[0] as usize;
        let cost_offset = result.relation_counts[0] as usize;
        let actual_rows: Vec<(u32, u32)> = (0..dist_rows)
            .map(|row| {
                (
                    result.tuples[tuple_offset + row],
                    result.costs[cost_offset + row],
                )
            })
            .collect();
        let expected_rows: Vec<(u32, u32)> = expected
            .into_iter()
            .enumerate()
            .filter_map(|(key, cost)| cost.map(|cost| (key as u32, cost)))
            .collect();
        assert_eq!(
            actual_rows, expected_rows,
            "Bellman-Ford disagreement; seed={seed}"
        );
    }
}
