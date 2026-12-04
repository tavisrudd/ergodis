use super::*;
use ergodis_contract::weighted::{AdmittedWeightedRule, TypedValue, WeightedRelationOwned};
fn atom(relation: u32, slots: &[u8]) -> AtomRef {
    AtomRef {
        relation,
        slots: slots.iter().map(|&v| Slot::Variable(v)).collect(),
    }
}

fn relation(name: &str, arity: u8, kind: RelationKind) -> WeightedRelationOwned {
    WeightedRelationOwned {
        name: name.into(),
        key_arity: arity,
        kind,
        input: true,
    }
}

fn source(
    domain: u32,
    values: Vec<TypedValue>,
    relations: Vec<WeightedRelationOwned>,
    rules: Vec<AdmittedWeightedRule>,
    tuples: Vec<Vec<u32>>,
    costs: Vec<Option<Vec<u32>>>,
) -> AdmittedWeighted {
    AdmittedWeighted {
        domain,
        values,
        relations,
        rules,
        tuples,
        costs,
        source_id: [7; 32],
    }
}

fn evaluate(source: AdmittedWeighted) -> Result<WeightedResult, Error> {
    let plan = WeightedPlan::new(source, 128, 100_000)?;
    let mut workspace = plan.workspace()?;
    plan.evaluate(&mut workspace)
}

#[test]
fn workspace_layout_mismatch_is_refused_before_reset() {
    let src = source(
        1,
        vec![TypedValue::Integer(0)],
        vec![relation("cost", 1, RelationKind::Weighted)],
        vec![],
        vec![vec![0]],
        vec![Some(vec![7])],
    );
    for ((own_capacity, own_arity), (other_capacity, other_arity)) in [
        ((1, 1), (2, 1)),
        ((2, 1), (1, 1)),
        ((1, 1), (1, 2)),
        ((1, 2), (1, 1)),
    ] {
        let mut own_source = src.clone();
        own_source.relations[0].key_arity = own_arity;
        own_source.tuples[0] = vec![0; usize::from(own_arity)];
        let mut other_source = src.clone();
        other_source.relations[0].key_arity = other_arity;
        other_source.tuples[0] = vec![0; usize::from(other_arity)];
        let own = WeightedPlan::new(own_source, own_capacity, 100).unwrap();
        let other = WeightedPlan::new(other_source, other_capacity, 100).unwrap();
        let mut workspace = own.workspace().unwrap();
        let result = own.evaluate(&mut workspace).unwrap();
        let snapshot = |w: &WeightedWorkspace| {
            (
                vec![
                    w.tuples.to_vec(),
                    w.costs.to_vec(),
                    w.hashes.to_vec(),
                    w.links.to_vec(),
                    w.buckets.to_vec(),
                    w.queue.to_vec(),
                    w.scheduled.to_vec(),
                ],
                w.counts.clone(),
                w.queue_head,
                w.queue_len,
            )
        };
        let before = snapshot(&workspace);
        assert_eq!(other.evaluate(&mut workspace), Err(Error::Binding));
        assert_eq!(snapshot(&workspace), before);
        assert_eq!(own.evaluate(&mut workspace).unwrap(), result);
        assert_eq!(result.costs, [7]);
        assert_eq!(result.tuples, vec![0; usize::from(own_arity)]);
    }
}

#[test]
fn sssp_strictly_improves_existing_key() {
    let rule = AdmittedWeightedRule {
        head: atom(0, &[1]),
        body: vec![atom(0, &[0]), atom(1, &[0, 1, 2])],
        variables: 3,
        addends: vec![weighted::Addend::BodyField {
            body_atom: 1,
            column: 2,
        }],
    };
    let src = source(
        4,
        vec![
            TypedValue::Integer(0),
            TypedValue::Integer(9),
            TypedValue::Integer(2),
            TypedValue::Integer(3),
        ],
        vec![
            relation("dist", 1, RelationKind::Weighted),
            relation("edge", 3, RelationKind::Structural),
        ],
        vec![rule],
        vec![vec![0, 2], vec![0, 2, 1, 0, 1, 2, 1, 2, 3]],
        vec![Some(vec![0, 9]), None],
    );
    let plan = WeightedPlan::new(src, 128, 100_000).unwrap();
    let mut workspace = plan.workspace().unwrap();
    let result = plan.evaluate(&mut workspace).unwrap();
    assert_eq!(result.relation_counts, [3, 0]);
    assert_eq!(result.tuples, [0, 1, 2]);
    assert_eq!(result.costs, [0, 2, 5]);
    assert_eq!(plan.evaluate(&mut workspace).unwrap(), result);
}

#[test]
fn unsupported_zero_cost_cycle_stays_empty() {
    let rules = vec![
        AdmittedWeightedRule {
            head: atom(0, &[0]),
            body: vec![atom(1, &[0])],
            variables: 1,
            addends: vec![],
        },
        AdmittedWeightedRule {
            head: atom(1, &[0]),
            body: vec![atom(0, &[0])],
            variables: 1,
            addends: vec![],
        },
    ];
    let src = source(
        2,
        vec![],
        vec![
            relation("p", 1, RelationKind::Weighted),
            relation("q", 1, RelationKind::Weighted),
        ],
        rules,
        vec![vec![], vec![]],
        vec![Some(vec![]), Some(vec![])],
    );
    let result = evaluate(src).unwrap();
    assert_eq!(result.relation_counts, [0, 0]);
}

#[test]
fn repeated_relaxation_loop_allocates_nothing() {
    let rule = AdmittedWeightedRule {
        head: atom(0, &[1]),
        body: vec![atom(0, &[0]), atom(1, &[0, 1, 2])],
        variables: 3,
        addends: vec![weighted::Addend::BodyField {
            body_atom: 1,
            column: 2,
        }],
    };
    let src = source(
        4,
        vec![TypedValue::Integer(0), TypedValue::Integer(2)],
        vec![
            relation("dist", 1, RelationKind::Weighted),
            relation("edge", 3, RelationKind::Structural),
        ],
        vec![rule],
        vec![vec![0], vec![0, 1, 1]],
        vec![Some(vec![0]), None],
    );
    let plan = WeightedPlan::new(src, 64, 10_000).unwrap();
    let mut workspace = plan.workspace().unwrap();
    let ((), allocations) = ergodis_test_alloc::counted(|| {
        for _ in 0..20 {
            plan.derive(&mut workspace).unwrap();
        }
    });
    assert_eq!(allocations, 0);
}

#[test]
fn zero_cost_component_labels_propagate_from_facts() {
    let rule = AdmittedWeightedRule {
        head: atom(0, &[1]),
        body: vec![atom(0, &[0]), atom(1, &[0, 1])],
        variables: 2,
        addends: vec![],
    };
    let src = source(
        5,
        vec![],
        vec![
            relation("label", 1, RelationKind::Weighted),
            relation("link", 2, RelationKind::Structural),
        ],
        vec![rule],
        vec![vec![0, 1, 2, 4], vec![0, 1, 1, 0, 1, 2, 2, 1]],
        vec![Some(vec![0, 1, 2, 4]), None],
    );
    let result = evaluate(src).unwrap();
    assert_eq!(result.tuples, [0, 1, 2, 4]);
    assert_eq!(result.costs, [0, 0, 0, 4]);
}

#[test]
fn dominated_overflow_is_still_refused() {
    let rules = vec![AdmittedWeightedRule {
        head: atom(2, &[0]),
        body: vec![atom(0, &[0]), atom(1, &[0])],
        variables: 1,
        addends: vec![weighted::Addend::Literal(u32::MAX - 1)],
    }];
    let src = source(
        1,
        vec![],
        vec![
            relation("a", 1, RelationKind::Weighted),
            relation("b", 1, RelationKind::Weighted),
            relation("h", 1, RelationKind::Weighted),
        ],
        rules,
        vec![vec![0], vec![0], vec![0]],
        vec![Some(vec![1]), Some(vec![0]), Some(vec![0])],
    );
    assert_eq!(evaluate(src), Err(Error::Source));
}

#[test]
fn three_and_four_atom_indexed_joins() {
    // Body index 2 is declared after output and seed, so the first compiled
    // index ID does not follow relation declaration order.
    let rules = vec![
        AdmittedWeightedRule {
            head: atom(0, &[2]),
            body: vec![atom(2, &[0, 1]), atom(1, &[0]), atom(3, &[1, 2])],
            variables: 3,
            addends: vec![],
        },
        AdmittedWeightedRule {
            head: atom(0, &[4]),
            body: vec![
                atom(1, &[0]),
                atom(2, &[0, 1]),
                atom(3, &[1, 2]),
                atom(4, &[2, 4]),
            ],
            variables: 5,
            addends: vec![],
        },
    ];
    let src = source(
        5,
        vec![],
        vec![
            relation("out", 1, RelationKind::Weighted),
            relation("seed", 1, RelationKind::Weighted),
            relation("a", 2, RelationKind::Structural),
            relation("b", 2, RelationKind::Structural),
            relation("c", 2, RelationKind::Structural),
        ],
        rules,
        vec![vec![], vec![0], vec![0, 1], vec![1, 2], vec![2, 4]],
        vec![Some(vec![]), Some(vec![6]), None, None, None],
    );
    let result = evaluate(src).unwrap();
    assert_eq!(result.relation_counts, [2, 1, 0, 0, 0]);
    assert_eq!(result.tuples, [2, 4, 0]);
    assert_eq!(result.costs, [6, 6, 6]);
}

#[test]
fn hash_key_mixes_high_bits_on_max_domain() {
    let mask = 65_535u32;
    let mut distinct = std::collections::HashSet::new();
    for c0 in 0u64..1024 {
        let key = (c0 << 48) | (3u64 << 32) | (9u64 << 16) | 17u64;
        distinct.insert(hash_key(key) & mask);
    }
    assert!(
        distinct.len() > 900,
        "high-bit weighted keys collapsed to {} buckets",
        distinct.len()
    );
}

#[test]
fn non_first_weighted_event_uses_indexed_join_instead_of_full_scan() {
    // `edge` is body atom 0 (200 edges) and weighted `dist` is body atom 1.
    // With event-first joining, relaxing each `dist(x)` probes `edge(x, y)`
    // by bound `x` (degree 1), keeping total work O(N) instead of O(N^2).
    let n = 200u32;
    let mut edges = Vec::with_capacity((n as usize - 1) * 2);
    for i in 0..n - 1 {
        edges.push(i);
        edges.push(i + 1);
    }
    let rules = vec![AdmittedWeightedRule {
        head: atom(1, &[1]),
        body: vec![atom(0, &[0, 1]), atom(1, &[0])],
        variables: 2,
        addends: vec![weighted::Addend::Literal(1)],
    }];
    let src = source(
        n,
        vec![],
        vec![
            relation("edge", 2, RelationKind::Structural),
            relation("dist", 1, RelationKind::Weighted),
        ],
        rules,
        vec![edges, vec![0]],
        vec![None, Some(vec![0])],
    );
    // A full scan would need > 200 * 200 = 40,000 work units; indexed event-first
    // join finishes well under 2,000 work units.
    let plan = WeightedPlan::new(src, 256, 2_000).unwrap();
    let mut workspace = plan.workspace().unwrap();
    let result = plan.evaluate(&mut workspace).unwrap();
    assert_eq!(result.relation_counts, [0, n]);
    assert_eq!(result.costs[(n - 1) as usize], n - 1);
}
