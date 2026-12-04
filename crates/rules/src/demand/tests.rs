use super::*;

#[cfg(feature = "instrument")]
const POLICIES: &[Policy] = &[
    Policy::Auto,
    Policy::CompactMembership,
    Policy::Direct,
    Policy::Sparse,
    Policy::SparseIndexes,
    Policy::SparseMembership,
];
#[cfg(not(feature = "instrument"))]
const POLICIES: &[Policy] = &[Policy::Auto, Policy::CompactMembership];
use ergodis_contract::datalog::DATALOG_SCHEMA;
use ergodis_contract::rule_contract::{self as contract, Fact, Relation};

#[test]
fn certificate_column_refuses_an_unrepresentable_reservation() {
    assert!(matches!(
        certificate_column::<u32>(usize::MAX),
        Err(Error::DatalogBudget(BudgetRefusal {
            bound: BudgetBound::Reservation,
            object: BudgetObject::Workspace,
            limit: None,
            ..
        }))
    ));
}

#[test]
fn certificate_fills_are_allocation_free_for_every_arity_and_body_stride() {
    for arity in 1..=MAX_ARITY {
        for body_len in 1..=4 {
            let variables = ["a", "b", "c", "d", "e", "f", "g", "h"];
            let columns = variables[..arity].join(",");
            let atom = format!("input({columns})");
            let body = vec![atom; body_len].join(", ");
            let source = Program {
                schema: DATALOG_SCHEMA.to_owned(),
                semiring: "boolean".to_owned(),
                stability: 0,
                domain: 2,
                relations: vec![
                    Relation {
                        name: "input".to_owned(),
                        arity: arity as u8,
                        input: true,
                    },
                    Relation {
                        name: "output".to_owned(),
                        arity: arity as u8,
                        input: false,
                    },
                ],
                facts: (0..2)
                    .map(|value| Fact {
                        relation: "input".to_owned(),
                        tuple: vec![value; arity],
                        cost: 1,
                    })
                    .collect(),
                rules: contract::parse_rules(&format!("output({columns}) :- {body}. ")).unwrap(),
                symmetries: Vec::new(),
            };
            let plan = Demand::builder(source).build().unwrap();
            let mut workspace = plan.workspace().unwrap();
            plan.evaluate_into(&mut workspace).unwrap();
            let expected = plan.certificate(&workspace).unwrap();
            plan.verify(&expected).unwrap();
            assert_eq!(expected.tuples.len(), 2 * arity);
            assert_eq!(expected.premises.len(), 2 * premise_stride(body_len));
            let positions = plan.positions();
            let mut runs = plan.runs(&workspace).unwrap();
            let mut next = vec![0u32; plan.relations.len()];
            let mut cursors = next.clone();
            let mut proof_next = vec![0u32; plan.relations.len()];
            let mut certificate = expected.clone();
            let ((), allocations) = ergodis_test_alloc::counted(|| {
                for _ in 0..8 {
                    for relation in 0..plan.relations.len() {
                        next[relation] = plan.relations[relation].count;
                        cursors[relation] = runs.offsets[relation];
                    }
                    plan.fill_runs(&workspace, &mut runs, &mut next, &mut cursors);
                    plan.fill_certificate(
                        &workspace,
                        &positions,
                        &runs,
                        &mut proof_next,
                        &mut certificate,
                    );
                }
            });
            assert_eq!(allocations, 0, "arity {arity}, body {body_len}");
            assert_eq!(certificate, expected);
        }
    }
}

#[test]
fn prepared_tuple_placement_is_exact_and_allocation_free() {
    for arity in 1..=MAX_ARITY {
        let facts: Vec<u32> = (0..32 * arity as u32).collect();
        let positions: Vec<u32> = (0..32).rev().collect();
        let mut tuples = vec![0u32; facts.len()];
        let ((), allocations) = ergodis_test_alloc::counted(|| {
            for _ in 0..8 {
                Demand::place_fact_tuples(arity, &facts, &positions, &mut tuples);
            }
        });
        assert_eq!(allocations, 0);
        for (tuple, row) in tuples.chunks_exact(arity).zip(positions) {
            assert_eq!(
                tuple,
                &facts[row as usize * arity..(row as usize + 1) * arity]
            );
        }
    }
}

/// Same generation over a small binary tree: three rules, a relation that
/// grows and is indexed on each of its columns, and enough rounds that the
/// chains are walked after they have been rebuilt. That last property is
/// what makes this program the one the reset has to be exercised on: a
/// chain index whose delta atom is an input relation is consulted only in
/// the first round, where the mode's limit is zero and the step is skipped,
/// so a closure program never walks it at all.
fn same_generation(domain: u32, depth: u32) -> Program {
    let mut facts = Vec::new();
    let mut node = 1u32;
    for _ in 0..depth {
        let next = node * 2;
        if next + 1 >= domain {
            break;
        }
        for child in [next, next + 1] {
            facts.push(Fact {
                relation: "edge".to_owned(),
                tuple: vec![node, child],
                cost: 1,
            });
        }
        node = next;
    }
    for leaf in 1..domain.min(16) {
        facts.push(Fact {
            relation: "flat".to_owned(),
            tuple: vec![leaf, leaf],
            cost: 1,
        });
    }
    let binary = |name: &str, input: bool| Relation {
        name: name.to_owned(),
        arity: 2,
        input,
    };
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            binary("edge", true),
            binary("flat", true),
            binary("same", false),
            binary("up", false),
        ],
        facts,
        rules: contract::parse_rules(
            "same(x,y) :- flat(x,y). up(x,y) :- edge(x,y). \
                 same(x,y) :- up(x,z), same(z,y).",
        )
        .unwrap(),
        symmetries: Vec::new(),
    }
}

/// Three derived relations with sparse ranks in `sparse_rank`. The two
/// edges deliberately make each rank's evaluator row order descend by key,
/// so the JSON-run and binary-round-block outputs exercise their distinct
/// ordering rules.
fn ranked_runs_with_gaps() -> Program {
    let unary = |name: &str, input: bool| Relation {
        name: name.to_owned(),
        arity: 1,
        input,
    };
    let binary = |name: &str, input: bool| Relation {
        name: name.to_owned(),
        arity: 2,
        input,
    };
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 6,
        relations: vec![
            unary("seed", true),
            binary("edge", true),
            unary("sparse_rank", false),
            unary("stage_one", false),
            unary("stage_two", false),
        ],
        facts: vec![
            Fact {
                relation: "seed".to_owned(),
                tuple: vec![0],
                cost: 1,
            },
            Fact {
                relation: "seed".to_owned(),
                tuple: vec![1],
                cost: 1,
            },
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![0, 5],
                cost: 1,
            },
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![1, 3],
                cost: 1,
            },
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![3, 2],
                cost: 1,
            },
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![5, 4],
                cost: 1,
            },
        ],
        rules: contract::parse_rules(
            "sparse_rank(x) :- seed(x). \
                 stage_one(y) :- seed(x), edge(x,y). \
                 stage_two(z) :- stage_one(y), edge(y,z). \
                 sparse_rank(z) :- stage_two(z).",
        )
        .unwrap(),
        symmetries: Vec::new(),
    }
}

/// An input-only source has no ranked output, even though its input row
/// stores are populated.
/// The first-witness stop each step of a program takes, in step order,
/// over one input relation `edge` and the named derived relations.
fn stops(rules: &str, heads: &[(&str, u8)]) -> Vec<u8> {
    let mut relations = vec![Relation {
        name: "edge".to_owned(),
        arity: 2,
        input: true,
    }];
    relations.extend(heads.iter().map(|&(name, arity)| Relation {
        name: name.to_owned(),
        arity,
        input: false,
    }));
    let source = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 8,
        relations,
        facts: vec![Fact {
            relation: "edge".to_owned(),
            tuple: vec![0, 1],
            cost: 1,
        }],
        rules: contract::parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    };
    let plan = Demand::builder(source).build().unwrap();
    plan.steps.iter().map(Demand::stop_of).collect()
}

/// A step stops at its first witness exactly when the join levels from
/// some point down bind no head variable, and it returns to the deepest
/// level that binds one.
#[test]
fn each_step_takes_the_stop_its_head_variables_allow() {
    // Delta `edge(x,y)` binds both head variables, so the WCOJ intersection on
    // `z` stops at the first witness (`STOP_ROW`). The other two steps intersect
    // on a head variable (`x` or `y`) with no deeper level below it.
    assert_eq!(
        stops(
            "tri(x,y) :- edge(x,y), edge(y,z), edge(z,x).",
            &[("tri", 2)]
        ),
        [STOP_ROW, STOP_NONE, STOP_NONE]
    );
    // Listing every triangle binds the intersected variable into the head at
    // the WCOJ level with no deeper level below it.
    assert_eq!(
        stops("t(x,y,z) :- edge(x,y), edge(y,z), edge(z,x).", &[("t", 3)]),
        [STOP_NONE, STOP_NONE, STOP_NONE]
    );
    // Every link binds a head variable: no stop.
    assert_eq!(
        stops("p(x,z) :- edge(x,y), edge(y,z).", &[("p", 2)]),
        [STOP_NONE, STOP_NONE]
    );
    // Two atoms whose other atom binds only an existential, and the
    // reverse step, whose other atom binds `x`.
    assert_eq!(
        stops("m(x,y) :- edge(x,y), edge(y,z).", &[("m", 2)]),
        [STOP_ROW, STOP_NONE]
    );
    // Recursive: step 0 binds `z` at link 0 then checks existential `w` at link 1
    // (`STOP_LEVEL`); step 1 picks the 1-row static `edge(z,w)` before growing
    // `h(x,y)`, so its deepest link binds head variable `x` (`STOP_NONE`);
    // step 2 binds `x` at the deepest link (`STOP_NONE`).
    assert_eq!(
        stops("h(x,z) :- h(x,y), edge(y,z), edge(z,w).", &[("h", 2)]),
        [STOP_LEVEL, STOP_NONE, STOP_NONE]
    );
}

/// A step whose other atom's index holds no rows is skipped before its
/// delta scan: the dependency facts are not scanned in the first round,
/// while `affected` is still empty, and the derivations are unchanged.
#[test]
fn a_step_against_an_empty_index_scans_no_delta() {
    let fact = |relation: &str, tuple: Vec<u32>| Fact {
        relation: relation.to_owned(),
        tuple,
        cost: 1,
    };
    let source = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 4,
        relations: vec![
            Relation {
                name: "depends".to_owned(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "vulnerable".to_owned(),
                arity: 1,
                input: true,
            },
            Relation {
                name: "affected".to_owned(),
                arity: 1,
                input: false,
            },
        ],
        facts: vec![
            fact("depends", vec![1, 0]),
            fact("depends", vec![2, 1]),
            fact("vulnerable", vec![0]),
        ],
        rules: contract::parse_rules(
            "affected(p) :- vulnerable(p). affected(p) :- depends(p,q), affected(q).",
        )
        .unwrap(),
        symmetries: Vec::new(),
    };
    for &policy in POLICIES {
        let plan = Demand::builder(source.clone())
            .policy(policy)
            .build()
            .unwrap();
        let mut workspace = plan.workspace().unwrap();
        let evaluation = plan.evaluate_into(&mut workspace).unwrap();
        // One `vulnerable` row in the first round, then one `affected`
        // delta row in each of the three rounds after it.
        assert_eq!(evaluation.probes, 4, "{policy:?}");
        assert_eq!(evaluation.derived, 3, "{policy:?}");
        assert_eq!(evaluation.candidates, 3, "{policy:?}");
        assert_eq!(plan.rows(&workspace, 2).unwrap(), &[0, 1, 2]);
        let certificate = plan.certificate(&workspace).unwrap();
        assert!(plan.verify(&certificate).is_ok());
    }
}

/// An index over a growing relation that only steps with a static delta
/// relation probe takes the relation's initial rows and no later ones: the
/// closure's index on `path(y, _)` is probed by the `edge` delta step of
/// the first round only. Its heads stay empty, since `path` has no initial
/// rows, and every evaluation, repeated into one workspace, is exact.
#[test]
fn an_index_probed_only_in_the_first_round_is_not_maintained() {
    let source = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 64,
        relations: vec![
            Relation {
                name: "edge".to_owned(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "path".to_owned(),
                arity: 2,
                input: false,
            },
        ],
        facts: (0..63u32)
            .flat_map(|x| [vec![x, x + 1], vec![x, (x * 7 + 3) % 64]])
            .map(|tuple| Fact {
                relation: "edge".to_owned(),
                tuple,
                cost: 1,
            })
            .collect(),
        rules: contract::parse_rules("path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z).")
            .unwrap(),
        symmetries: Vec::new(),
    };
    for &policy in POLICIES {
        let plan = Demand::builder(source.clone())
            .policy(policy)
            .build()
            .unwrap();
        let growing: Vec<usize> = (0..plan.indexes.len())
            .filter(|&i| !plan.indexes[i].is_static())
            .collect();
        assert!(!growing.is_empty(), "{policy:?}");
        assert!(
            growing.iter().all(|&i| !plan.indexes[i].recurring),
            "{policy:?}"
        );
        let mut workspace = plan.workspace().unwrap();
        let first = plan.evaluate_into(&mut workspace).unwrap();
        let rows = plan.rows(&workspace, 1).unwrap().to_vec();
        assert!(rows.len() / 2 > 63 * 32, "{policy:?}");
        for &i in &growing {
            assert!(workspace.indexes[i].head.iter().all(|&h| h == 0));
        }
        let again = plan.evaluate_into(&mut workspace).unwrap();
        assert_eq!(first, again, "{policy:?}");
        assert_eq!(plan.rows(&workspace, 1).unwrap(), &rows[..]);
        let certificate = plan.certificate(&workspace).unwrap();
        assert!(plan.verify(&certificate).is_ok(), "{policy:?}");
    }
}

/// A static relation is stored in the order of its one direct index only
/// when no live step scans it as a delta: the blast radius's `depends`
/// is, the closure's `edge` is not, because `path(x,y) :- edge(x,y)`
/// scans it.
#[test]
fn only_a_relation_no_live_step_scans_is_stored_in_index_order() {
    let source = |rules: &str, head: &str| Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 8,
        relations: vec![
            Relation {
                name: "edge".to_owned(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "seed".to_owned(),
                arity: 1,
                input: true,
            },
            Relation {
                name: head.to_owned(),
                arity: if head == "path" { 2 } else { 1 },
                input: false,
            },
        ],
        facts: [[3, 1], [1, 0], [2, 0], [0, 2]]
            .iter()
            .map(|tuple| Fact {
                relation: "edge".to_owned(),
                tuple: tuple.to_vec(),
                cost: 1,
            })
            .chain([Fact {
                relation: "seed".to_owned(),
                tuple: vec![0],
                cost: 1,
            }])
            .collect(),
        rules: contract::parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    };
    let blast = Demand::builder(source(
        "affected(p) :- seed(p). affected(p) :- edge(p,q), affected(q).",
        "affected",
    ))
    .build()
    .unwrap();
    assert!(blast.relations[0].ordered);
    assert_eq!(blast.relations[0].rows[..], [1, 0, 2, 0, 3, 1, 0, 2]);
    assert!(blast.indexes.iter().any(|index| index.kind == KIND_RUN));
    let mut workspace = blast.workspace().unwrap();
    blast.evaluate_into(&mut workspace).unwrap();
    assert_eq!(
        blast.rows(&workspace, 0).unwrap(),
        &[3, 1, 1, 0, 2, 0, 0, 2]
    );
    assert_eq!(blast.rows(&workspace, 2).unwrap(), &[0, 1, 2, 3]);
    let certificate = blast.certificate(&workspace).unwrap();
    assert!(blast.verify(&certificate).is_ok());

    let proof = Demand::builder(source(
        "affected(p) :- seed(p). affected(p) :- edge(p,q), affected(q).",
        "affected",
    ))
    .prepare_proofs()
    .build()
    .unwrap();
    assert!(blast.record.proof_positions.is_none());
    assert_eq!(proof.positions(), blast.positions());
    let mut proof_workspace = proof.workspace().unwrap();
    assert_eq!(
        proof.evaluate_into(&mut proof_workspace).unwrap(),
        blast.evaluate_into(&mut workspace).unwrap()
    );
    assert_eq!(proof.certificate(&proof_workspace).unwrap(), certificate);
    let runs = proof.runs(&proof_workspace).unwrap();
    let mut next = vec![0u32; proof.relations.len()];
    let mut filled = certificate.clone();
    let ((), allocations) = ergodis_test_alloc::counted(|| {
        for _ in 0..8 {
            let positions = proof.positions();
            assert!(matches!(positions, Cow::Borrowed(_)));
            proof.fill_certificate(&proof_workspace, &positions, &runs, &mut next, &mut filled);
        }
    });
    assert_eq!(allocations, 0);
    assert_eq!(filled, certificate);

    let closure = Demand::builder(source(
        "path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z).",
        "path",
    ))
    .build()
    .unwrap();
    assert!(!closure.relations[0].ordered);
    assert!(closure.indexes.iter().all(|index| index.kind != KIND_RUN));
}

/// The fact order of a relation stored in index order is rebuilt by a
/// radix sort over a small domain and a comparison sort over a large one,
/// and both are the ascending order of the tuples.
#[test]
fn both_fact_order_rebuilds_sort_the_tuples() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move |bound: u32| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % u64::from(bound)) as u32
    };
    for (domain, arity) in [
        (50u32, 1usize),
        (50, 2),
        (50, 3),
        (u32::MAX, 2),
        (1 << 20, 4),
    ] {
        let mut tuples: Vec<Vec<u32>> = (0..500)
            .map(|_| (0..arity).map(|_| next(domain)).collect())
            .collect();
        tuples.sort_unstable();
        tuples.dedup();
        let expected: Vec<u32> = tuples.iter().flatten().copied().collect();
        tuples.reverse();
        let third = tuples.len() / 3;
        tuples.rotate_left(third);
        let shuffled: Vec<u32> = tuples.iter().flatten().copied().collect();
        assert_eq!(
            sorted_tuples(domain, arity, &shuffled)[..],
            expected[..],
            "domain {domain} arity {arity}"
        );
    }
}

fn input_only_program() -> Program {
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 3,
        relations: vec![
            Relation {
                name: "seed".to_owned(),
                arity: 1,
                input: true,
            },
            Relation {
                name: "empty".to_owned(),
                arity: 1,
                input: true,
            },
        ],
        facts: vec![Fact {
            relation: "seed".to_owned(),
            tuple: vec![2],
            cost: 1,
        }],
        rules: Vec::new(),
        symmetries: Vec::new(),
    }
}

/// The reset returns every table to empty, asserted directly on the tables
/// rather than through a later evaluation's answer.
///
/// This is the one gate that fails **fast** when a reset clears too little.
/// The downstream symptom does not: a bucket head left holding the previous
/// evaluation's last row for a slot makes `next[row]` point at that row
/// again when the row is reinserted, so the chain becomes self-referential
/// and the next walk of it does not terminate. A suite that only evaluates
/// twice therefore hangs rather than failing, which is a far weaker signal.
#[test]
fn the_reset_returns_every_table_to_empty_under_every_policy() {
    for &policy in POLICIES {
        let program = same_generation(64, 5);
        let plan = Demand::builder(program)
            .max_rows(MAX_ROWS)
            .policy(policy)
            .build()
            .unwrap();
        let mut workspace = plan.workspace().unwrap();
        let evaluation = plan.evaluate_into(&mut workspace).unwrap();
        assert!(evaluation.derived > 0, "{policy:?} derives nothing");
        assert!(
            plan.indexes.iter().any(|index| !index.is_static()),
            "{policy:?} has no index the reset has to clear"
        );

        // Exactly what `evaluate_into` does at entry, on a workspace the
        // previous evaluation filled.
        plan.clear_indexes(&mut workspace);
        for (r, relation) in plan.relations.iter().enumerate() {
            if relation.grows {
                Demand::clear_membership(plan.domain, relation, &mut workspace.relations[r]);
            }
        }

        for (i, index) in plan.indexes.iter().enumerate() {
            assert!(
                workspace.indexes[i].head.iter().all(|&head| head == 0),
                "{policy:?} index {i} kind {} keeps a bucket head",
                index.kind
            );
        }
        for (r, relation) in plan.relations.iter().enumerate() {
            let state = &workspace.relations[r];
            assert!(
                state.bits.iter().all(|&word| word == 0),
                "{policy:?} relation {r} keeps a membership bit"
            );
            assert!(
                state.member_head.iter().all(|&head| head == 0),
                "{policy:?} relation {r} keeps a membership head"
            );
            assert!(relation.grows || state.rows.is_empty());
        }
    }
}

/// Failed equality/constant filters and absent joins cannot leave bindings
/// that alter later projected heads or their independent support checks.
#[test]
fn fresh_bindings_survive_rejected_rows_and_projected_heads() {
    let relation = |name: &str, arity, input| Relation {
        name: name.to_owned(),
        arity,
        input,
    };
    let fact = |name: &str, tuple: &[u32]| Fact {
        relation: name.to_owned(),
        tuple: tuple.to_vec(),
        cost: 1,
    };
    let source = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 8,
        relations: vec![
            relation("edge", 4, true),
            relation("flag", 1, true),
            relation("pick", 1, false),
            relation("pair", 2, false),
            relation("fixed", 1, false),
        ],
        facts: vec![
            fact("edge", &[0, 1, 7, 3]),
            fact("edge", &[0, 0, 5, 2]),
            fact("edge", &[2, 2, 4, 3]),
            fact("edge", &[3, 3, 6, 3]),
            fact("edge", &[4, 4, 5, 3]),
            fact("flag", &[4]),
            fact("flag", &[5]),
        ],
        rules: contract::parse_rules(
            "pick(z) :- flag(z), edge(x,x,z,3). \
                 pair(z,x) :- edge(x,x,z,3), flag(z). \
                 fixed(7) :- edge(x,x,z,3), flag(z).",
        )
        .unwrap(),
        symmetries: Vec::new(),
    };
    for &policy in POLICIES {
        let plan = Demand::builder(source.clone())
            .policy(policy)
            .build()
            .unwrap();
        let mut workspace = plan.workspace().unwrap();
        let mut previous = None;
        for _ in 0..3 {
            plan.evaluate_into(&mut workspace).unwrap();
            let mut pick = plan.rows(&workspace, 2).unwrap().to_vec();
            pick.sort_unstable();
            assert_eq!(pick, [4, 5], "{policy:?}");
            let mut pair: Vec<_> = plan
                .rows(&workspace, 3)
                .unwrap()
                .chunks_exact(2)
                .map(|row| [row[0], row[1]])
                .collect();
            pair.sort_unstable();
            assert_eq!(pair, [[4, 2], [5, 4]], "{policy:?}");
            assert_eq!(plan.rows(&workspace, 4).unwrap(), [7], "{policy:?}");
            let certificate = plan.certificate(&workspace).unwrap();
            plan.verify(&certificate).unwrap();
            if let Some(prior) = previous.replace(certificate.clone()) {
                assert_eq!(certificate, prior, "{policy:?}");
            }
        }
    }
}

/// Evaluating the same program repeatedly into one workspace gives the same
/// answer, on a program whose chain indexes really are walked.
#[test]
fn repeated_evaluation_of_an_indexed_recursion_is_exact() {
    for &policy in POLICIES {
        let program = same_generation(64, 5);
        let plan = Demand::builder(program)
            .max_rows(MAX_ROWS)
            .policy(policy)
            .build()
            .unwrap();
        let mut workspace = plan.workspace().unwrap();
        let first = plan.evaluate_into(&mut workspace).unwrap();
        let rows: Vec<u32> = plan.rows(&workspace, 2).unwrap().to_vec();
        for round in 1..4 {
            let again = plan.evaluate_into(&mut workspace).unwrap();
            assert_eq!(first, again, "{policy:?} round {round}");
            assert_eq!(rows, plan.rows(&workspace, 2).unwrap(), "{policy:?} rows");
        }
    }
}

#[test]
#[cfg(feature = "instrument")]
fn compact_membership_preserves_automatic_traversal() {
    for domain in [16, 64, 256] {
        for threads in [1, 4] {
            let source = same_generation(domain, 5);
            let automatic = Demand::builder(source.clone())
                .threads(threads)
                .build()
                .unwrap();
            let compact = Demand::builder(source)
                .threads(threads)
                .policy(Policy::CompactMembership)
                .build()
                .unwrap();
            assert_eq!(automatic.index_plans(), compact.index_plans());
            let mut a = automatic.workspace().unwrap();
            let mut b = compact.workspace().unwrap();
            let expected = automatic.evaluate_into(&mut a).unwrap();
            for _ in 0..3 {
                let actual = if threads == 1 {
                    let (result, allocations) =
                        ergodis_test_alloc::counted(|| compact.evaluate_into(&mut b));
                    assert_eq!(allocations, 0);
                    result.unwrap()
                } else {
                    compact.evaluate_into(&mut b).unwrap()
                };
                assert_eq!(expected, actual);
                assert_eq!(
                    automatic.certificate(&a).unwrap(),
                    compact.certificate(&b).unwrap()
                );
                for relation in 0..4 {
                    assert_eq!(
                        automatic.rows(&a, relation).unwrap(),
                        compact.rows(&b, relation).unwrap()
                    );
                }
            }
        }
    }
}

#[test]
fn failed_column_reservations_report_attempted_bytes_without_claiming_a_limit() {
    assert_eq!(
        reservation_refusal(BudgetObject::Relation { index: 3 }, 8192),
        Error::DatalogBudget(BudgetRefusal {
            bound: BudgetBound::Reservation,
            object: BudgetObject::Relation { index: 3 },
            limit: None,
            observed: 8192,
            unit: BudgetUnit::Bytes,
            round: None,
            knob: Some(BudgetKnob::MaxRows),
        })
    );
    let plan = Demand::builder(same_generation(64, 5)).build().unwrap();
    let index = plan
        .indexes
        .iter()
        .find(|index| !index.is_static())
        .unwrap();
    let requested_bytes = u64::from(index.slots) * std::mem::size_of::<u32>() as u64;
    assert_eq!(
        reservation_refusal(
            BudgetObject::Relation {
                index: index.relation,
            },
            requested_bytes,
        ),
        Error::DatalogBudget(BudgetRefusal {
            bound: BudgetBound::Reservation,
            object: BudgetObject::Relation {
                index: index.relation,
            },
            limit: None,
            observed: requested_bytes,
            unit: BudgetUnit::Bytes,
            round: None,
            knob: Some(BudgetKnob::MaxRows),
        })
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn repeated_evaluation_makes_no_new_reservations() {
    if std::env::var_os("ERGODIS_RESERVATION_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "demand::tests::repeated_evaluation_makes_no_new_reservations",
            ])
            .env("ERGODIS_RESERVATION_CHILD", "1")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    let plan = Demand::builder(same_generation(64, 5)).build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    let before = crate::pages::reservations();
    for _ in 0..10 {
        assert!(plan.evaluate_into(&mut workspace).unwrap().derived > 0);
    }
    assert_eq!(crate::pages::reservations(), before);
}

#[test]
fn ranked_runs_certificate_skips_facts_and_keeps_gapped_rounds_in_row_order() {
    let plan = Demand::builder(ranked_runs_with_gaps()).build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    plan.evaluate_into(&mut workspace).unwrap();

    let certificate = plan.ranked_runs_certificate(&workspace).unwrap();
    assert_eq!(certificate.schema, RANKED_RUNS_SCHEMA);
    assert_eq!(certificate.source_id, plan.source_id());
    assert_eq!(certificate.relations.len(), 5);
    assert!(certificate.relations[0].tuples.is_empty());
    assert!(certificate.relations[0].runs.is_empty());
    assert!(certificate.relations[1].tuples.is_empty());
    assert!(certificate.relations[1].runs.is_empty());
    assert_eq!(
        certificate.relations[2],
        RankedRunsRelation {
            tuples: vec![0, 1, 4, 2],
            runs: vec![RankRun { rank: 1, count: 2 }, RankRun { rank: 3, count: 2 }],
        }
    );
    assert_eq!(
        certificate.relations[3],
        RankedRunsRelation {
            tuples: vec![5, 3],
            runs: vec![RankRun { rank: 1, count: 2 }],
        }
    );
    assert_eq!(
        certificate.relations[4],
        RankedRunsRelation {
            tuples: vec![4, 2],
            runs: vec![RankRun { rank: 2, count: 2 }],
        }
    );
}

#[test]
fn ranked_round_blocks_round_trip_through_the_visitor_in_binary_order() {
    let plan = Demand::builder(ranked_runs_with_gaps()).build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    plan.evaluate_into(&mut workspace).unwrap();

    let row_order = plan.ranked_runs_certificate(&workspace).unwrap();
    assert_eq!(row_order.relations[2].tuples, vec![0, 1, 4, 2]);
    assert_eq!(row_order.relations[3].tuples, vec![5, 3]);
    assert_eq!(row_order.relations[4].tuples, vec![4, 2]);
    let bytes = plan.ranked_round_blocks(&workspace).unwrap();

    let mut relations: Vec<RankedRunsRelation> = (0..plan.relations.len())
        .map(|_| RankedRunsRelation {
            tuples: Vec::new(),
            runs: Vec::new(),
        })
        .collect();
    ergodis_contract::ranked::visit_ranked_round_blocks(
        &bytes,
        plan.admitted(),
        |relation, rank, tuple| {
            let relation = &mut relations[relation as usize];
            relation.tuples.extend_from_slice(tuple);
            if let Some(run) = relation.runs.last_mut().filter(|run| run.rank == rank) {
                run.count += 1;
            } else {
                relation.runs.push(RankRun { rank, count: 1 });
            }
            Ok::<(), std::convert::Infallible>(())
        },
    )
    .unwrap();

    let decoded = RankedRunsCertificate {
        schema: RANKED_RUNS_SCHEMA.to_owned(),
        source_id: plan.source_id(),
        relations,
    };
    assert_eq!(
        decoded.relations[2],
        RankedRunsRelation {
            tuples: vec![0, 1, 2, 4],
            runs: vec![RankRun { rank: 1, count: 2 }, RankRun { rank: 3, count: 2 }],
        }
    );
    assert_eq!(
        decoded.relations[3],
        RankedRunsRelation {
            tuples: vec![3, 5],
            runs: vec![RankRun { rank: 1, count: 2 }],
        }
    );
    assert_eq!(
        decoded.relations[4],
        RankedRunsRelation {
            tuples: vec![2, 4],
            runs: vec![RankRun { rank: 2, count: 2 }],
        }
    );
    assert_eq!(
        encode_ranked_round_blocks(&decoded, plan.admitted()).unwrap(),
        bytes
    );
}

#[test]
fn ranked_runs_for_input_only_evaluation_are_empty() {
    let plan = Demand::builder(input_only_program()).build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    let evaluation = plan.evaluate_into(&mut workspace).unwrap();
    assert_eq!(evaluation.derived, 0);

    let certificate = plan.ranked_runs_certificate(&workspace).unwrap();
    assert_eq!(certificate.relations.len(), 2);
    assert!(certificate
        .relations
        .iter()
        .all(|relation| relation.tuples.is_empty() && relation.runs.is_empty()));
    let bytes = plan.ranked_round_blocks(&workspace).unwrap();
    let mut visited = false;
    ergodis_contract::ranked::visit_ranked_round_blocks(&bytes, plan.admitted(), |_, _, _| {
        visited = true;
        Ok::<(), std::convert::Infallible>(())
    })
    .unwrap();
    assert!(!visited);
}

#[test]
fn ranked_runs_producers_reject_an_unbound_workspace_before_scanning() {
    let plan = Demand::builder(input_only_program()).build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    workspace.relations.clear();
    let refusal = Error::DatalogBinding(BindingRefusal {
        object: BindingObject::AdmittedSource,
        reason: BindingReason::IdentityMismatch,
    });

    assert_eq!(
        plan.ranked_runs_certificate(&workspace),
        Err(refusal.clone())
    );
    assert_eq!(plan.ranked_round_blocks(&workspace), Err(refusal));
}

#[test]
fn ranked_static_buckets_preserve_duplicate_keys_and_empty_words() {
    let plan = Demand::builder(same_generation(256, 5)).build().unwrap();
    let relation = &plan.relations[0];
    let facts = plan.fact_rows(0);
    for mask in [1, 2, 3] {
        let direct = Demand::index(
            256,
            Policy::Auto,
            0,
            mask,
            power(256, mask.count_ones()) / 2,
            relation,
            facts,
            None,
            1,
            None,
        );
        for key in 0..power(256, mask.count_ones()) {
            let (start, end) = if direct.kind == KIND_RANKED {
                direct.static_bucket::<KIND_RANKED>(key)
            } else {
                direct.static_bucket::<KIND_CSR>(key)
            };
            let expected: Vec<_> = facts
                .chunks_exact(2)
                .enumerate()
                .filter(|(_, tuple)| key_of(256, mask, tuple) == key)
                .map(|(row, _)| row as u32)
                .collect();
            assert_eq!(&direct.rows[start as usize..end as usize], expected);
        }
        assert_eq!(direct.kind == KIND_RANKED, mask == 3);
        let hot = Demand::index(
            256,
            Policy::Auto,
            0,
            mask,
            power(256, mask.count_ones()),
            relation,
            facts,
            None,
            1,
            None,
        );
        assert_eq!(hot.kind, KIND_CSR);
    }
}

#[test]
fn explicit_three_atom_orders_keep_delta_witness_positions_without_allocating() {
    let mut source = input_only_program();
    source.relations.push(Relation {
        name: "out".to_owned(),
        arity: 1,
        input: false,
    });
    source.rules = contract::parse_rules("out(x) :- seed(x), seed(y), seed(z).").unwrap();
    for bits in 0..8 {
        let plan = Demand::builder(source.clone())
            .prepare_proofs()
            .three_atom_join_order(0, bits)
            .build()
            .unwrap();
        for (position, step) in plan.steps.iter().enumerate() {
            let mut expected: Vec<_> = (0..3).filter(|&p| p != position).collect();
            if bits & (1 << position) != 0 {
                expected.reverse();
            }
            let resume = expected
                .iter()
                .position(|&atom| atom == 0)
                .map_or(0, |level| level + 1);
            assert_eq!(usize::from(step.resume), resume);
            let links = &plan.links[step.links as usize..step.links as usize + 2];
            for (link, expected) in links.iter().zip(expected) {
                assert_eq!(usize::from(link.position), expected);
                assert_eq!(link.old != 0, expected < position);
            }
        }
        let mut workspace = plan.workspace().unwrap();
        let (result, allocations) = ergodis_test_alloc::counted(|| {
            for _ in 0..4 {
                plan.evaluate_into(&mut workspace)?;
            }
            Ok::<_, Error>(())
        });
        result.unwrap();
        assert_eq!(allocations, 0);
        assert_eq!(plan.rows(&workspace, 2).unwrap(), [2]);
        plan.verify(&plan.certificate(&workspace).unwrap()).unwrap();
    }
}

#[test]
fn scatter_mixes_high_bits_and_reflexive_keys() {
    let mask = 65_535u32;
    let mut distinct = std::collections::HashSet::new();
    for c0 in 0u64..1024 {
        let key = (c0 << 48) | (7u64 << 32) | (13u64 << 16) | 29u64;
        distinct.insert(scatter(key, mask));
    }
    assert!(
        distinct.len() > 900,
        "high-bit keys collapsed to {} buckets",
        distinct.len()
    );

    let mut reflexive = std::collections::HashSet::new();
    for x in 1u64..256 {
        let half = (x << 16) | (x ^ 0x55);
        let key = (half << 32) | half;
        reflexive.insert(scatter(key, mask));
    }
    assert!(
        reflexive.len() > 200,
        "reflexive keys collapsed to {} buckets",
        reflexive.len()
    );
}

#[test]
fn prepared_source_ordered_relations_matches_wire_on_static_delta() {
    let source = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 6,
        relations: vec![
            Relation {
                name: "edge".to_owned(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "two_hop".to_owned(),
                arity: 2,
                input: false,
            },
        ],
        facts: vec![
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![0, 1],
                cost: 1,
            },
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![1, 2],
                cost: 1,
            },
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![2, 3],
                cost: 1,
            },
        ],
        rules: contract::parse_rules("two_hop(x,z) :- edge(x,y), edge(y,z).").unwrap(),
        symmetries: Vec::new(),
    };
    let wire_plan = Demand::builder(source).build().unwrap();
    let rels = [
        ergodis_contract::datalog::PreparedRelation {
            name: "edge",
            arity: 2,
            input: true,
        },
        ergodis_contract::datalog::PreparedRelation {
            name: "two_hop",
            arity: 2,
            input: false,
        },
    ];
    let edge_facts = [0u32, 1, 1, 2, 2, 3];
    let body = [
        ergodis_contract::datalog::PreparedAtom {
            relation: 0,
            slots: &[Slot::Variable(0), Slot::Variable(1)],
        },
        ergodis_contract::datalog::PreparedAtom {
            relation: 0,
            slots: &[Slot::Variable(1), Slot::Variable(2)],
        },
    ];
    let rules = [ergodis_contract::datalog::PreparedRule {
        head: ergodis_contract::datalog::PreparedAtom {
            relation: 1,
            slots: &[Slot::Variable(0), Slot::Variable(2)],
        },
        body: &body,
        variables: 3,
    }];
    let prepared = ergodis_contract::datalog::PreparedSource {
        domain: 6,
        relations: &rels,
        rules: &rules,
        facts: &[&edge_facts, &[]],
    };
    let prepared_plan = Demand::prepared_builder(&prepared).build().unwrap();
    assert!(!wire_plan.relations[0].ordered);
    assert!(!prepared_plan.relations[0].ordered);
}
