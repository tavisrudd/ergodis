use crate::allocation_counter;

/// Serializes the gates that read `ergodis_rules::reservations()`.
///
/// That counter is one process-wide atomic, so a sibling test reserving a
/// workspace on another thread inflates it and the gate fails for a reason that
/// has nothing to do with the loop under test. Allocation scopes serialize
/// their own measurement; this lock also covers workspace reservation.
static RESERVATIONS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn repeated_real_evaluation_has_no_allocation() {
    let source =
        ergodis_contract::rule_contract::decode_program(include_bytes!("distance.json")).unwrap();
    let plan = ergodis_rules::WeightedRulePlan::new(source).unwrap();
    let mut workspace = plan.workspace();
    let (checks, allocations) = allocation_counter::counted(|| {
        let mut checks = 0;
        for _ in 0..100 {
            checks += plan.evaluate_into(&mut workspace).unwrap().product_checks;
        }
        checks
    });
    assert_eq!(checks, 2700);
    assert_eq!(allocations, 0);
}

#[test]
fn repeated_demand_evaluation_has_no_allocation() {
    let _held = RESERVATIONS.lock().expect("reservation gate");
    for policy in [
        ergodis_rules::demand::Policy::Auto,
        ergodis_rules::demand::Policy::CompactMembership,
        #[cfg(feature = "instrument")]
        ergodis_rules::demand::Policy::AutoUndemoted,
        #[cfg(feature = "instrument")]
        ergodis_rules::demand::Policy::Direct,
        #[cfg(feature = "instrument")]
        ergodis_rules::demand::Policy::Sparse,
        #[cfg(feature = "instrument")]
        ergodis_rules::demand::Policy::SparseIndexes,
        #[cfg(feature = "instrument")]
        ergodis_rules::demand::Policy::SparseMembership,
    ] {
        // The fixture is a grounded-language program; the demand-driven
        // admission takes the same rules and facts under the Datalog schema.
        let mut source =
            ergodis_contract::rule_contract::decode_program(include_bytes!("same_generation.json"))
                .unwrap();
        source.schema = ergodis_contract::datalog::DATALOG_SCHEMA.to_owned();
        let plan = ergodis_rules::Demand::builder(source)
            .max_rows(ergodis_rules::demand::MAX_ROWS)
            .policy(policy)
            .build()
            .unwrap();
        let mut workspace = plan.workspace().unwrap();
        // The workspace's tables are mappings rather than allocations, so a
        // counting allocator alone is not a complete gate: the loop must also
        // make no reservation, and that is counted separately.
        #[cfg(feature = "instrument")]
        let reserved = ergodis_rules::reservations();
        let (candidates, allocations) = allocation_counter::counted(|| {
            let mut candidates = 0;
            for _ in 0..100 {
                candidates += plan.evaluate_into(&mut workspace).unwrap().candidates;
            }
            candidates
        });
        assert!(candidates > 0);
        // The sparse tables are presized with the rest of the workspace, so
        // the derivation loop allocates nothing under any addressing kind.
        assert_eq!(allocations, 0, "{policy:?}");
        #[cfg(feature = "instrument")]
        assert_eq!(ergodis_rules::reservations(), reserved, "{policy:?}");
    }
}

/// The n-ary derivation loop, entered a hundred times after setup, allocates
/// nothing and reserves nothing.
///
/// A body of three or four atoms runs a different kernel from a body of two:
/// it descends an explicit frame stack whose variable arrays, bucket cursors and
/// premise slots are stack arrays of constant length. That is the claim this
/// gate binds, and it binds it under every addressing policy, because the frames
/// hold a cursor into a bucket whose shape the policy decides.
#[test]
fn repeated_n_ary_evaluation_has_no_allocation() {
    let _held = RESERVATIONS.lock().expect("reservation gate");
    // A triangle over a deterministic digraph beside a three-atom recursive
    // rule, so both a static and a growing relation are linked, and a four-atom
    // body beside them. The last four rules drop a body variable from the head,
    // so between them they take every first-witness stop: to the next delta row
    // in the two-, three- and four-atom kernels, and back to a level.
    let domain = 24u32;
    let edges: Vec<Vec<u32>> = (0..domain)
        .flat_map(|x| [vec![x, (x * 3 + 1) % domain], vec![x, (x * x + 2) % domain]])
        .collect();
    let binary = |name: &str, input: bool| ergodis_contract::rule_contract::Relation {
        name: name.to_owned(),
        arity: 2,
        input,
    };
    let source = ergodis_contract::rule_contract::Program {
        schema: ergodis_contract::datalog::DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            binary("edge", true),
            binary("path", false),
            binary("tri", false),
            binary("wide", false),
            binary("hop", false),
            binary("mid", false),
            binary("src", false),
            binary("c4", false),
        ],
        facts: edges
            .iter()
            .map(|tuple| ergodis_contract::rule_contract::Fact {
                relation: "edge".to_owned(),
                tuple: tuple.clone(),
                cost: 1,
            })
            .collect(),
        rules: ergodis_contract::rule_contract::parse_rules(
            "path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z). \
             tri(x,y) :- edge(x,y), edge(y,z), edge(z,x). \
             wide(x,v) :- path(x,y), edge(y,z), edge(z,w), edge(w,v). \
             hop(x,z) :- path(x,y), edge(y,z), edge(z,w). \
             mid(x,y) :- path(x,y), edge(y,z). \
             src(x,y) :- edge(x,y), path(y,z). \
             c4(x,y) :- edge(x,y), edge(y,z), edge(z,w), edge(w,x).",
        )
        .unwrap(),
        symmetries: Vec::new(),
    };
    for policy in [
        ergodis_rules::demand::Policy::Auto,
        ergodis_rules::demand::Policy::CompactMembership,
        #[cfg(feature = "instrument")]
        ergodis_rules::demand::Policy::AutoUndemoted,
        #[cfg(feature = "instrument")]
        ergodis_rules::demand::Policy::Direct,
        #[cfg(feature = "instrument")]
        ergodis_rules::demand::Policy::Sparse,
        #[cfg(feature = "instrument")]
        ergodis_rules::demand::Policy::SparseIndexes,
        #[cfg(feature = "instrument")]
        ergodis_rules::demand::Policy::SparseMembership,
    ] {
        let plan = ergodis_rules::Demand::builder(source.clone())
            .max_rows(ergodis_rules::demand::MAX_ROWS)
            .policy(policy)
            .build()
            .unwrap();
        let mut workspace = plan.workspace().unwrap();
        #[cfg(feature = "instrument")]
        let reserved = ergodis_rules::reservations();
        let (candidates, allocations) = allocation_counter::counted(|| {
            let mut candidates = 0u64;
            for _ in 0..100 {
                candidates += plan.evaluate_into(&mut workspace).unwrap().candidates;
            }
            candidates
        });
        assert!(candidates > 0, "{policy:?}");
        assert_eq!(allocations, 0, "{policy:?}");
        #[cfg(feature = "instrument")]
        assert_eq!(ergodis_rules::reservations(), reserved, "{policy:?}");
        // The loop really entered every kernel: each derived relation is
        // non-empty, including those whose steps take a first-witness stop.
        for relation in 1..source.relations.len() as u32 {
            let rows = plan.rows(&workspace, relation).unwrap().len();
            assert!(rows > 0, "{policy:?} relation {relation}");
        }
    }
}

#[test]
fn repeated_improvement_and_retraction_have_no_allocation() {
    let source =
        ergodis_contract::rule_contract::decode_program(include_bytes!("distance.json")).unwrap();
    let original = ergodis_rules::WeightedRulePlan::new(source).unwrap();
    let improved = original.with_fact("edge", &[0, 1], 1).unwrap();
    let mut workspace = original.workspace();
    original.evaluate_into(&mut workspace).unwrap();
    let (checks, allocations) = allocation_counter::counted(|| {
        let mut checks = 0;
        for _ in 0..100 {
            checks += original
                .update_into(&improved, &mut workspace)
                .unwrap()
                .product_checks;
            checks += improved
                .update_into(&original, &mut workspace)
                .unwrap()
                .product_checks;
        }
        checks
    });
    assert_eq!(checks, 3600);
    assert_eq!(allocations, 0);
}

/// The two-atom and n-ary loops over a relation stored in the order of its one
/// join index, entered a hundred times after setup, allocate nothing. Both
/// programs read `link` only through one index on its second column and never
/// scan it as a delta, which is the shape that layout is chosen for.
#[test]
fn repeated_index_ordered_evaluation_has_no_allocation() {
    let _held = RESERVATIONS.lock().expect("reservation gate");
    let domain = 64u32;
    let relation = |name: &str, arity: u8, input: bool| ergodis_contract::rule_contract::Relation {
        name: name.to_owned(),
        arity,
        input,
    };
    let fact = |relation: &str, tuple: Vec<u32>| ergodis_contract::rule_contract::Fact {
        relation: relation.to_owned(),
        tuple,
        cost: 1,
    };
    let mut facts: Vec<_> = (0..domain)
        .flat_map(|x| [(x, (x * 5 + 3) % domain), (x, (x * x + 1) % domain)])
        .map(|(x, y)| fact("link", vec![x, y]))
        .collect();
    facts.extend((0..domain).map(|x| fact("hop", vec![x, (x * 7 + 2) % domain])));
    facts.push(fact("seed", vec![1]));
    for rules in [
        "reach(p) :- seed(p). reach(p) :- link(p,q), reach(q).",
        "reach(x) :- seed(x). reach(y) :- reach(x), link(z,x), hop(z,y).",
    ] {
        let source = ergodis_contract::rule_contract::Program {
            schema: ergodis_contract::datalog::DATALOG_SCHEMA.to_owned(),
            semiring: "boolean".to_owned(),
            stability: 0,
            domain,
            relations: vec![
                relation("link", 2, true),
                relation("hop", 2, true),
                relation("seed", 1, true),
                relation("reach", 1, false),
            ],
            facts: facts.clone(),
            rules: ergodis_contract::rule_contract::parse_rules(rules).unwrap(),
            symmetries: Vec::new(),
        };
        let plan = ergodis_rules::Demand::builder(source).build().unwrap();
        let mut workspace = plan.workspace().unwrap();
        let (candidates, allocations) = allocation_counter::counted(|| {
            let mut candidates = 0u64;
            for _ in 0..100 {
                candidates += plan.evaluate_into(&mut workspace).unwrap().candidates;
            }
            candidates
        });
        assert!(candidates > 100, "{rules}");
        assert_eq!(allocations, 0, "{rules}");
    }
}

/// The transitive closure of one input relation, with `n` edges, in the two
/// source forms. The prepared form is what a producer that already holds its
/// program resolved hands over; the wire form is the same program serialized.
fn closure_forms(n: u32) -> (ergodis_contract::rule_contract::Program, Vec<u32>) {
    use ergodis_contract::datalog::DATALOG_SCHEMA;
    use ergodis_contract::rule_contract::{Atom, Fact, Program, Relation, Rule, Term};
    let domain = 1024;
    let tuples: Vec<u32> = (0..n)
        .flat_map(|i| [i % domain, (i + 1) % domain])
        .collect();
    let atom = |relation: &str, terms: [&str; 2]| Atom {
        relation: relation.to_owned(),
        terms: terms
            .iter()
            .map(|t| Term::Variable((*t).to_owned()))
            .collect(),
    };
    let program = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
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
        facts: tuples
            .chunks(2)
            .map(|tuple| Fact {
                relation: "edge".to_owned(),
                tuple: tuple.to_vec(),
                cost: 1,
            })
            .collect(),
        rules: vec![Rule {
            head: atom("path", ["x", "y"]),
            body: vec![atom("edge", ["x", "y"])],
        }],
        symmetries: Vec::new(),
    };
    (program, tuples)
}

/// Allocations made by one call, with the counter armed only around it.
fn allocations_of(body: impl FnOnce()) -> usize {
    allocation_counter::counted(body).1
}

#[test]
fn the_prepared_constructor_allocates_independently_of_the_fact_count() {
    use ergodis_contract::datalog::{
        PreparedAtom, PreparedRelation, PreparedRule, PreparedSource, Slot,
    };
    let relations = [
        PreparedRelation {
            name: "edge",
            arity: 2,
            input: true,
        },
        PreparedRelation {
            name: "path",
            arity: 2,
            input: false,
        },
    ];
    let slots = [Slot::Variable(0), Slot::Variable(1)];
    let body = [PreparedAtom {
        relation: 0,
        slots: &slots,
    }];
    let rules = [PreparedRule {
        head: PreparedAtom {
            relation: 1,
            slots: &slots,
        },
        body: &body,
        variables: 2,
    }];
    let mut counts = Vec::new();
    for n in [256u32, 512, 1024] {
        let (_, tuples) = closure_forms(n);
        let facts: [&[u32]; 2] = [&tuples, &[]];
        let source = PreparedSource {
            domain: 1024,
            relations: &relations,
            rules: &rules,
            facts: &facts,
        };
        // Enter the constructor repeatedly so a first-call effect cannot be
        // mistaken for the steady state, and read the last entry's count.
        let mut last = 0;
        for _ in 0..8 {
            last = allocations_of(|| {
                ergodis_rules::Demand::prepared_builder(&source)
                    .build()
                    .unwrap();
            });
        }
        counts.push(last);
    }
    // The count is a function of the relation, rule and index counts alone:
    // four times the fact count changes nothing. For a two-relation one-rule
    // program it is a couple of dozen — the row pool and the step and index
    // vectors.
    assert_eq!(counts[0], counts[1]);
    assert_eq!(counts[1], counts[2]);
    assert!(counts[2] < 64, "prepared counts {counts:?}");

    // And it is what the wire path is not. The same program through
    // `Demand::builder(...).build()` allocates a count that grows with the facts, which is the
    // owned relation name and owned tuple per `Fact`, the tuple again inside
    // the admitted fact, and the serialization the identity is hashed over.
    let mut wire = Vec::new();
    for n in [256u32, 512, 1024] {
        let (program, _) = closure_forms(n);
        wire.push(allocations_of(|| {
            ergodis_rules::Demand::builder(program.clone())
                .build()
                .unwrap();
        }));
    }
    // That is about two allocations per fact, against a flat count on the
    // prepared path.
    assert!(
        wire[0] < wire[1] && wire[1] < wire[2],
        "wire counts {wire:?}"
    );
    assert!(
        wire[2] > 4 * counts[2],
        "wire {} against prepared {}",
        wire[2],
        counts[2]
    );
}
