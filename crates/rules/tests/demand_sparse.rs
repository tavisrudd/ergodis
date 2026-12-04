//! The demand evaluator's two addressing kinds answer the same queries.
//!
//! A join index and a relation's membership test are each direct-addressed or
//! sparse, chosen once at preparation by `Policy` from the key space and the
//! rows. The kinds must be indistinguishable from outside: the same rows, the
//! same work counts, and — because a sparse bucket yields the rows of its key
//! in the same order a direct bucket does — the **same certificate bytes**.
//! That is a stronger agreement than a set comparison and it is what these
//! tests assert.
//!
//! Running the corpus a second time with the policy forced to `Sparse` is the
//! load-bearing evidence here: a corpus that exercises a query cannot tell two
//! representations that agree apart, so the corpus is run in both.

use ergodis_contract::datalog::{max_domain_for_arity, DATALOG_SCHEMA, MAX_DOMAIN};
use ergodis_contract::rule_contract::{
    self as contract, Error, Fact, Program, Relation, Rule, Term,
};
#[cfg(feature = "instrument")]
use ergodis_rules::demand::{
    Evaluation, DEMOTE_BUCKET_ROWS, DIRECT_INDEX_DENSITY, DIRECT_STATIC_PROBES, MAX_DIRECT_KEYS,
    MAX_DIRECT_UNIVERSE, MAX_ROWS, MAX_ROW_BOUND,
};
use ergodis_rules::demand::{Policy, MAX_WORKSPACE_BYTES};
use ergodis_rules::Demand;

#[cfg(feature = "instrument")]
use crate::allocation_counter;

/// A fixture's rules and facts under the Datalog schema. The fixtures are
/// grounded-language programs, which the demand-driven admission refuses.
#[cfg(feature = "instrument")]
fn datalog(bytes: &[u8]) -> Program {
    let mut program = contract::decode_program(bytes).unwrap();
    program.schema = DATALOG_SCHEMA.to_owned();
    program
}

#[cfg(feature = "instrument")]
fn closure() -> Program {
    datalog(include_bytes!("closure.json"))
}

#[cfg(feature = "instrument")]
fn same_generation() -> Program {
    datalog(include_bytes!("same_generation.json"))
}

fn binary(name: &str, input: bool) -> Relation {
    Relation {
        name: name.to_owned(),
        arity: 2,
        input,
    }
}

/// `edges` as a closure program over the domain.
fn closure_program(domain: u32, edges: &[(u32, u32)]) -> Program {
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![binary("edge", true), binary("path", false)],
        facts: edges
            .iter()
            .map(|&(x, y)| Fact {
                relation: "edge".to_owned(),
                tuple: vec![x, y],
                cost: 1,
            })
            .collect(),
        rules: contract::parse_rules("path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z).")
            .unwrap(),
        symmetries: Vec::new(),
    }
}

/// A deterministic edge set: `degree` out-edges per node from a xorshift
/// stream seeded by the domain, self-loops dropped.
#[cfg(feature = "instrument")]
fn generated_edges(domain: u32, degree: u32) -> Vec<(u32, u32)> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64 ^ u64::from(domain);
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut edges = Vec::new();
    for x in 0..domain {
        for _ in 0..degree {
            let y = (next() % u64::from(domain)) as u32;
            if y != x {
                edges.push((x, y));
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();
    edges
}

/// Evaluate under one policy and return everything a caller can observe.
#[cfg(feature = "instrument")]
fn run(program: &Program, max_rows: u32, policy: Policy) -> (Evaluation, Vec<Vec<u32>>, Vec<u8>) {
    let plan = Demand::builder(program.clone())
        .max_rows(max_rows)
        .policy(policy)
        .build()
        .unwrap();
    let mut workspace = plan.workspace().unwrap();
    let evaluation = plan.evaluate_into(&mut workspace).unwrap();
    let rows: Vec<Vec<u32>> = (0..program.relations.len() as u32)
        .map(|r| plan.rows(&workspace, r).unwrap().to_vec())
        .collect();
    let certificate = plan.certificate(&workspace).unwrap();
    // Both independent checkers accept it, in this representation.
    let checked = plan.verify(&certificate).unwrap();
    for (r, listed) in checked.iter().enumerate() {
        assert_eq!(listed, &rows[r], "checker rows, relation {r}");
    }
    let ranked = plan.ranked_certificate(&workspace).unwrap();
    plan.verify_ranked(&ranked).unwrap();
    let bytes = serde_json::to_vec(&certificate).unwrap();
    (evaluation, rows, bytes)
}

/// The three policies agree on every observable, including the certificate
/// bytes, and the forced kinds really are the kinds they claim.
#[cfg(feature = "instrument")]
fn agrees(program: &Program, max_rows: u32) {
    let auto = run(program, max_rows, Policy::Auto);
    let direct = run(program, max_rows, Policy::Direct);
    let sparse = run(program, max_rows, Policy::Sparse);
    let undemoted = run(program, max_rows, Policy::AutoUndemoted);
    assert_eq!(
        auto.0, undemoted.0,
        "work counts, auto against auto-undemoted"
    );
    assert_eq!(auto.1, undemoted.1, "rows, auto against auto-undemoted");
    assert_eq!(
        auto.2, undemoted.2,
        "certificate, auto against auto-undemoted"
    );
    assert_eq!(auto.0, direct.0, "work counts, auto against direct");
    assert_eq!(auto.0, sparse.0, "work counts, auto against sparse");
    assert_eq!(auto.1, direct.1, "rows, auto against direct");
    assert_eq!(auto.1, sparse.1, "rows, auto against sparse");
    assert_eq!(auto.2, direct.2, "certificate, auto against direct");
    assert_eq!(auto.2, sparse.2, "certificate, auto against sparse");

    let forced = Demand::builder(program.clone())
        .max_rows(max_rows)
        .policy(Policy::Sparse)
        .build()
        .unwrap();
    assert!(
        forced.index_plans().iter().all(|index| !index.direct),
        "every index is sparse under Policy::Sparse"
    );
    assert!(
        forced.membership_plans().iter().all(|m| !m.bitmap),
        "no membership bitmap under Policy::Sparse"
    );
    let preferred = Demand::builder(program.clone())
        .max_rows(max_rows)
        .policy(Policy::Direct)
        .build()
        .unwrap();
    assert!(
        preferred
            .index_plans()
            .iter()
            .all(|index| index.direct || index.key_space > MAX_DIRECT_KEYS),
        "every index the ceiling allows is direct under Policy::Direct"
    );
}

#[test]
#[cfg(feature = "instrument")]
fn the_fixtures_agree_under_every_policy() {
    agrees(&closure(), 1 << 20);
    agrees(&same_generation(), 1 << 20);
}

#[test]
#[cfg(feature = "instrument")]
fn the_generated_closure_family_agrees_under_every_policy() {
    for domain in [4u32, 7, 16, 24, 64, 128] {
        let program = closure_program(domain, &generated_edges(domain, 3));
        agrees(&program, 1 << 20);
        // And at a row bound that makes the sparse tables small relative to
        // the rows, so buckets collide and the key comparison is exercised.
        agrees(&program, (domain * domain).max(16));
    }
}

/// A program over input relations that no live step scans as a delta, each
/// joined through one index on a column other than the first, so a direct
/// policy stores them in index order and a sparse one does not. `rules` reads
/// `seed(x)` and the binary `link` and `hop`; the facts are listed in
/// descending order so that neither fact order matches an index order.
#[cfg(feature = "instrument")]
fn index_ordered_program(rules: &str, domain: u32, edges: &[(u32, u32)]) -> Program {
    let unary = |name: &str, input: bool| Relation {
        name: name.to_owned(),
        arity: 1,
        input,
    };
    let fact = |relation: &str, tuple: Vec<u32>| Fact {
        relation: relation.to_owned(),
        tuple,
        cost: 1,
    };
    let mut facts: Vec<Fact> = edges
        .iter()
        .rev()
        .map(|&(x, y)| fact("link", vec![x, y]))
        .collect();
    facts.extend(
        edges
            .iter()
            .rev()
            .map(|&(x, y)| fact("hop", vec![y, (x + y) % domain])),
    );
    facts.extend([fact("seed", vec![0]), fact("seed", vec![domain / 2])]);
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            binary("link", true),
            binary("hop", true),
            unary("seed", true),
            unary("reach", false),
        ],
        facts,
        rules: contract::parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    }
}

/// A static relation stored in the order of its one join index renumbers its
/// rows, and the derivations, their order, the certificate bytes and the
/// rows a caller reads are those of the sparse policy, which keeps the fact
/// order. The blast-radius shape is a two-atom join on the second column; the
/// chain is a three-atom join through two such relations.
#[test]
#[cfg(feature = "instrument")]
fn the_index_ordered_relations_agree_under_every_policy() {
    for domain in [16u32, 64, 128] {
        let edges = generated_edges(domain, 3);
        for rules in [
            "reach(p) :- seed(p). reach(p) :- link(p,q), reach(q).",
            "reach(x) :- seed(x). reach(y) :- reach(x), link(z,x), hop(z,y).",
        ] {
            agrees(&index_ordered_program(rules, domain, &edges), 1 << 20);
        }
    }
}

/// A key column that is a **constant** rather than a bound variable is folded
/// into the packed key by a direct index and must be compared per row by a
/// sparse one, because a hash bucket may hold rows carrying another constant.
#[test]
#[cfg(feature = "instrument")]
fn a_constant_key_column_is_verified_in_a_sparse_bucket() {
    let domain = 64u32;
    let mut program = closure_program(domain, &generated_edges(domain, 4));
    program.relations.push(binary("hit", false));
    program.relations.push(binary("mark", true));
    // `hit(x, y) :- path(x, y), mark(y, 3).` The other atom's second column is
    // the constant 3, its first is bound, so the key has both columns and a
    // sparse bucket may hold rows with another constant in column two.
    program.rules.extend(
        contract::parse_rules("hit(x,y) :- path(x,y), mark(y,3). hit(x,y) :- mark(x,y).").unwrap(),
    );
    // `seen(x) :- mark(x,c), path(3,x).` The other atom is a **growing**
    // relation whose first key column is a constant, so this is the index a
    // hash bucket must compare a constant against. Without that comparison a
    // colliding row `(a, b)` would be accepted as `(3, x)`; the table holds one
    // slot per row here, so about a third of the buckets collide.
    program.relations.push(Relation {
        name: "seen".to_owned(),
        arity: 1,
        input: false,
    });
    program.rules.push(Rule {
        head: contract::Atom {
            relation: "seen".to_owned(),
            terms: vec![Term::Variable("x".to_owned())],
        },
        body: vec![
            contract::Atom {
                relation: "mark".to_owned(),
                terms: vec![
                    Term::Variable("x".to_owned()),
                    Term::Variable("c".to_owned()),
                ],
            },
            contract::Atom {
                relation: "path".to_owned(),
                terms: vec![Term::Constant(3), Term::Variable("x".to_owned())],
            },
        ],
    });
    for y in 0..domain {
        for c in 0..8u32 {
            program.facts.push(Fact {
                relation: "mark".to_owned(),
                tuple: vec![y, c],
                cost: 1,
            });
        }
    }
    agrees(&program, 1 << 16);
    let sparse = Demand::builder(program.clone())
        .max_rows(1 << 16)
        .policy(Policy::Sparse)
        .build()
        .unwrap();
    // The `mark` index really does key on both columns, which is what makes
    // the constant a key column rather than a filter.
    assert!(sparse
        .index_plans()
        .iter()
        .any(|index| index.mask.count_ones() == 2));
}

/// A repeated variable in the other atom, and a relation of arity three, both
/// under a forced sparse index.
#[test]
#[cfg(feature = "instrument")]
fn repeated_variables_and_arity_three_agree_under_every_policy() {
    let program = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 12,
        relations: vec![
            Relation {
                name: "triple".to_owned(),
                arity: 3,
                input: true,
            },
            binary("pair", true),
            binary("out", false),
            Relation {
                name: "wide".to_owned(),
                arity: 3,
                input: false,
            },
        ],
        facts: (0..12u32)
            .flat_map(|a| {
                (0..12u32).map(move |b| Fact {
                    relation: if (a + b) % 3 == 0 { "triple" } else { "pair" }.to_owned(),
                    tuple: if (a + b) % 3 == 0 {
                        vec![a, b, (a * b) % 12]
                    } else {
                        vec![a, b]
                    },
                    cost: 1,
                })
            })
            .collect(),
        rules: contract::parse_rules(
            "out(x,z) :- pair(x,y), triple(y,z,z). \
             wide(x,y,z) :- triple(x,y,z), pair(z,x). \
             out(x,y) :- wide(x,y,y).",
        )
        .unwrap(),
        symmetries: Vec::new(),
    };
    agrees(&program, 1 << 14);
}

/// A tuple universe far above any bitmap the evaluator would allocate is
/// evaluated rather than refused: the relation's membership test is a hash
/// table over its rows, and the universe bounds the representation only.
#[test]
fn a_universe_above_the_bitmap_ceiling_evaluates() {
    let domain = MAX_DOMAIN;
    // Sixteen disjoint four-cycles at the top of the representable domain:
    // the closure is 256 tuples over a universe close to 2^64.
    let edges: Vec<(u32, u32)> = (0..16u32)
        .flat_map(|block| {
            let base = domain - 1 - block * 4;
            (0..4u32).map(move |i| (base - i, base - (i + 1) % 4))
        })
        .collect();
    let program = closure_program(domain, &edges);
    assert_eq!(
        ergodis_contract::datalog::universe(domain, 2),
        u64::from(u32::MAX).pow(2)
    );
    let plan = Demand::builder(program)
        .max_rows(1 << 12)
        .policy(Policy::Auto)
        .build()
        .unwrap();
    #[cfg(feature = "instrument")]
    {
        let membership = plan.membership_plans();
        assert_eq!(membership[1].universe, u64::from(domain).pow(2));
        assert!(
            !membership[1].bitmap,
            "a universe near 2^64 is above MAX_DIRECT_UNIVERSE"
        );
        assert!(MAX_DIRECT_UNIVERSE < membership[1].universe);
    }
    let mut workspace = plan.workspace().unwrap();
    let evaluation = plan.evaluate_into(&mut workspace).unwrap();
    let path = plan.relation("path").unwrap();
    assert_eq!(plan.rows(&workspace, path).unwrap().len() / 2, 16 * 16);
    assert_eq!(evaluation.derived, 16 * 16);
    let certificate = plan.certificate(&workspace).unwrap();
    let checked = plan.verify(&certificate).unwrap();
    assert_eq!(checked[path as usize].len() / 2, 16 * 16);
    let ranked = plan.ranked_certificate(&workspace).unwrap();
    assert_eq!(
        plan.verify_ranked(&ranked).unwrap()[path as usize].len() / 2,
        16 * 16
    );
    // The workspace is sized from the rows, not from the near-2^64 universe.
    assert!(
        plan.workspace_bytes() < 1 << 20,
        "{}",
        plan.workspace_bytes()
    );
}

/// A row bound above the default is honoured up to `MAX_ROW_BOUND` and
/// clamped above it, and at the ceiling the workspace reservation itself is
/// refused before any row number could leave its range.
#[cfg(feature = "instrument")]
#[test]
fn a_row_bound_above_the_default_is_honoured_up_to_the_ceiling() {
    let edges: Vec<(u32, u32)> = (0..64u32).map(|x| (x, (x + 1) % 64)).collect();
    let program = closure_program(MAX_DOMAIN, &edges);
    let capacity = |max_rows: u32| {
        Demand::builder(program.clone())
            .max_rows(max_rows)
            .build()
            .unwrap()
            .membership_plans()[1]
            .capacity
    };
    assert_eq!(capacity(MAX_ROWS << 1), MAX_ROWS << 1);
    assert_eq!(capacity(u32::MAX), MAX_ROW_BOUND);
    let wide = Demand::builder(program.clone())
        .max_rows(MAX_ROWS << 1)
        .build()
        .unwrap();
    let mut workspace = wide.workspace().unwrap();
    let evaluation = wide.evaluate_into(&mut workspace).unwrap();
    assert_eq!(evaluation.derived, 64 * 64);
    let certificate = wide.certificate(&workspace).unwrap();
    wide.verify(&certificate).unwrap();
    let ceiling = Demand::builder(program)
        .max_rows(MAX_ROW_BOUND)
        .build()
        .unwrap();
    assert!(ceiling.workspace_bytes() > MAX_WORKSPACE_BYTES);
    assert!(matches!(
        ceiling.workspace(),
        Err(Error::DatalogBudget(refusal))
            if refusal.bound == ergodis_contract::datalog::BudgetBound::WorkspaceBytes
    ));
}

/// The policy's three decisions, pinned at the constants that carry them.
#[test]
#[cfg(feature = "instrument")]
fn the_policy_chooses_from_the_key_space_and_the_rows() {
    // Closure over a domain of 1,024: every index keys on one column, so its
    // key space is the domain and it stays direct at any row bound; the `path`
    // membership is a universe of 2^20, under the ceiling, so it is a bitmap.
    let program = closure_program(1024, &generated_edges(1024, 2));
    let path = {
        let plan = Demand::builder(program.clone())
            .max_rows(1 << 20)
            .policy(Policy::Auto)
            .build()
            .unwrap();
        let path = plan.relation("path").unwrap() as usize;
        assert!(plan.index_plans().iter().all(|index| index.direct));
        assert!(plan.membership_plans()[path].bitmap);
        path
    };

    // **The membership test has no density rule**: the ceiling decides alone,
    // because a bitmap probe is one bit against a hash, a chained load and a
    // tuple comparison. A row bound of a thousand against a universe of
    // 1,048,576 is a density of 1,048, and the membership is still a bitmap.
    let tight = Demand::builder(program)
        .max_rows(1000)
        .policy(Policy::Auto)
        .build()
        .unwrap();
    assert!(tight.membership_plans()[path].bitmap);
    assert!(tight.index_plans().iter().all(|index| index.direct));

    // **A join index over a relation that grows has its own crossover**,
    // `DIRECT_INDEX_DENSITY`, a density of key space per row.
    // `cycle`: the closure, and then the pairs of it that close a cycle, whose
    // other atom is `path` with both columns bound — a key space of `domain^2`
    // over a relation that grows.
    let domain = 512u32;
    let mut program = closure_program(domain, &generated_edges(domain, 2));
    program.relations.push(binary("back", false));
    program
        .rules
        .extend(contract::parse_rules("back(x,y) :- path(x,y), path(y,x).").unwrap());
    let key_space = u64::from(domain) * u64::from(domain);
    // Just inside the crossover, and just outside it.
    let inside = key_space.div_ceil(DIRECT_INDEX_DENSITY) as u32;
    for (rows, direct) in [(inside, true), (inside - 1, false)] {
        let plan = Demand::builder(program.clone())
            .max_rows(rows)
            .policy(Policy::Auto)
            .build()
            .unwrap();
        let index = plan
            .index_plans()
            .iter()
            .find(|index| index.key_space == key_space)
            .copied()
            .expect("the index on both of path's columns");
        assert!(index.grows);
        assert_eq!(index.direct, direct, "rows {rows}, key space {key_space}");
    }

    // **A join index over an input relation has its own crossover**, which is
    // `DIRECT_STATIC_PROBES`. It is a separate rule from the one above, and in
    // different units, because only a static index has a build at preparation:
    // a counting sort proportional to the key space and not to the rows, where
    // an index over a relation that grows is filled from each round's delta and
    // builds nothing at preparation. So what a static index's build is weighed
    // against is the **probes** it receives, and not a density.
    //
    // The quantity a static index is ruled on is therefore the bucket lookups
    // the plan estimates it receives. For `sym(x,y) :- edge(x,y), edge(y,x)`
    // that is exactly the fact count: the step whose delta atom is at body
    // position zero probes the index once per fact, and the step at position
    // one never runs, because `edge` never grows and an atom before the delta
    // bounds it to no rows. So this bracket moves the fact count, and the
    // domain is chosen from the constant so that the crossover sits at a few
    // thousand facts whatever the constant's value.
    //
    // The generated edges are concentrated on the lowest-numbered sources, so
    // a demoted key on column zero would have buckets of about `domain` rows
    // and `Demand::demote`'s guard refuses it; the index on both columns is the
    // one the rule decides here, which is what the lookup below asserts.
    let domain = u32::try_from((2048 * DIRECT_STATIC_PROBES).isqrt())
        .unwrap()
        .max(16);
    let key_space = u64::from(domain) * u64::from(domain);
    let inside = usize::try_from(key_space.div_ceil(DIRECT_STATIC_PROBES)).unwrap();
    let all = generated_edges(domain, domain);
    assert!(
        all.len() >= inside,
        "{} facts for a bracket at {inside}",
        all.len()
    );
    for (facts, direct) in [(inside, true), (inside - 1, false)] {
        let mut mutual = closure_program(domain, &all[..facts]);
        mutual.relations.push(binary("sym", false));
        mutual
            .rules
            .extend(contract::parse_rules("sym(x,y) :- edge(x,y), edge(y,x).").unwrap());
        let plan = Demand::builder(mutual)
            .max_rows(1 << 10)
            .policy(Policy::Auto)
            .build()
            .unwrap();
        let index = plan
            .index_plans()
            .iter()
            .find(|index| index.key_space == key_space && !index.grows)
            .copied()
            .expect("the index on both of edge's columns");
        assert_eq!(
            index.direct,
            direct,
            "facts {facts}, key space {key_space}, key space per probe {}",
            key_space as f64 / facts as f64
        );
    }
}

/// A reservation the machine cannot back is a refusal through the ordinary
/// result path rather than a ceiling on the program.
#[test]
fn the_workspace_byte_ceiling_is_a_refusal() {
    let count = 40usize;
    let relations: Vec<Relation> = (0..count)
        .map(|r| Relation {
            name: format!("r{r}"),
            arity: 4,
            input: r == 0,
        })
        .collect();
    let rules: Vec<Rule> = (1..count)
        .map(|r| Rule {
            head: contract::Atom {
                relation: format!("r{r}"),
                terms: vec![
                    Term::Variable("w".to_owned()),
                    Term::Variable("x".to_owned()),
                    Term::Variable("y".to_owned()),
                    Term::Variable("z".to_owned()),
                ],
            },
            body: vec![contract::Atom {
                relation: format!("r{}", r - 1),
                terms: vec![
                    Term::Variable("w".to_owned()),
                    Term::Variable("x".to_owned()),
                    Term::Variable("y".to_owned()),
                    Term::Variable("z".to_owned()),
                ],
            }],
        })
        .collect();
    let program = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: max_domain_for_arity(4),
        relations,
        facts: Vec::new(),
        rules,
        symmetries: Vec::new(),
    };
    let plan = Demand::builder(program.clone()).build().unwrap();
    assert!(plan.workspace_bytes() > MAX_WORKSPACE_BYTES);
    match plan.workspace().err().unwrap() {
        Error::DatalogBudget(refusal) => {
            assert_eq!(
                refusal.bound,
                ergodis_contract::datalog::BudgetBound::WorkspaceBytes
            );
            assert_eq!(
                refusal.object,
                ergodis_contract::datalog::BudgetObject::Workspace
            );
            assert_eq!(refusal.limit, Some(MAX_WORKSPACE_BYTES));
            assert_eq!(refusal.observed, plan.workspace_bytes());
            assert_eq!(refusal.unit, ergodis_contract::datalog::BudgetUnit::Bytes);
            assert_eq!(refusal.round, None);
            assert_eq!(
                refusal.knob,
                Some(ergodis_contract::datalog::BudgetKnob::MaxRows)
            );
        }
        other => panic!("expected a workspace reservation refusal, got {other:?}"),
    }
    // The same program with a row bound the machine can back is accepted, and
    // the reported figure is the one that was checked.
    let small = Demand::builder(program)
        .max_rows(1 << 10)
        .policy(Policy::Auto)
        .build()
        .unwrap();
    assert!(small.workspace_bytes() < MAX_WORKSPACE_BYTES);
    small.workspace().unwrap();
}

/// Every key column is compared against the row a bucket yields.
///
/// A direct bucket holds one key, so an index probe that reaches it has
/// already established every key column. A hash bucket holds whatever collides
/// with it, so the join step must compare the key columns itself — including
/// one that is a **constant**, which is the easiest column to miss, because a
/// constant is folded into the packed key and so looks like part of the
/// addressing rather than part of the query.
///
/// The collision is constructed rather than hoped for. The plan's row bound is
/// one, so every derived relation holds at most one row and every hash table
/// has exactly one slot: the single row of `p`, which is `(1, 5)`, is what the
/// probe for `p(7, x)` reaches whatever `x` is. `q` is derived rather than
/// given, so its delta arrives in the round after `p` has been indexed, which
/// is what makes the probe reach the row at all. The answer is empty, because
/// `p(7, 5)` is not a tuple of `p`. The second rule is the same probe with a
/// bound **variable** in both key columns rather than a constant in one.
///
/// Both comparisons are verified as load bearing: deleting the `OP_CONST` arm
/// of `Demand::join` derives `s(5)` here and fails, and deleting the `OP_KEY`
/// arm derives `t(5)` and fails. Nothing else in this suite catches either
/// deletion, because the multiply-shift hash is close to injective on the key
/// ranges the other programs here use and their buckets therefore hold one key.
#[test]
#[cfg(feature = "instrument")]
fn a_constant_key_column_is_compared_against_a_colliding_row() {
    let unary = |name: &str, input: bool| Relation {
        name: name.to_owned(),
        arity: 1,
        input,
    };
    let atom = |relation: &str, terms: Vec<Term>| contract::Atom {
        relation: relation.to_owned(),
        terms,
    };
    let var = |name: &str| Term::Variable(name.to_owned());
    let program = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 8,
        relations: vec![
            unary("qin", true),
            unary("q", false),
            binary("seed", true),
            binary("p", false),
            unary("s", false),
            unary("t", false),
        ],
        facts: vec![
            Fact {
                relation: "qin".to_owned(),
                tuple: vec![5],
                cost: 1,
            },
            Fact {
                relation: "seed".to_owned(),
                tuple: vec![1, 5],
                cost: 1,
            },
        ],
        rules: vec![
            Rule {
                head: atom("q", vec![var("x")]),
                body: vec![atom("qin", vec![var("x")])],
            },
            Rule {
                head: atom("p", vec![var("a"), var("b")]),
                body: vec![atom("seed", vec![var("a"), var("b")])],
            },
            Rule {
                head: atom("s", vec![var("x")]),
                body: vec![
                    atom("q", vec![var("x")]),
                    atom("p", vec![Term::Constant(7), var("x")]),
                ],
            },
            Rule {
                head: atom("t", vec![var("x")]),
                body: vec![
                    atom("q", vec![var("x")]),
                    atom("p", vec![var("x"), var("x")]),
                ],
            },
        ],
        symmetries: Vec::new(),
    };
    let sparse = Demand::builder(program.clone())
        .max_rows(1)
        .policy(Policy::Sparse)
        .build()
        .unwrap();
    let hashed = sparse
        .index_plans()
        .iter()
        .find(|index| index.mask == 0b11)
        .copied()
        .expect("the index on both of p's columns");
    assert!(!hashed.direct && hashed.grows && hashed.slots == 1 && hashed.key_space == 64);
    let mut workspace = sparse.workspace().unwrap();
    sparse.evaluate_into(&mut workspace).unwrap();
    let p = sparse.relation("p").unwrap();
    let s = sparse.relation("s").unwrap();
    assert_eq!(sparse.rows(&workspace, p).unwrap(), &[1, 5]);
    let t = sparse.relation("t").unwrap();
    assert!(
        sparse.rows(&workspace, s).unwrap().is_empty(),
        "p(7, 5) is not a tuple of p"
    );
    assert!(
        sparse.rows(&workspace, t).unwrap().is_empty(),
        "p(5, 5) is not a tuple of p"
    );
    agrees(&program, 1);
}

/// The per-link probe counter counts **bucket lookups**, one per delta tuple
/// that binds its atom and one per descent into a deeper level, and it is the
/// same number under every addressing policy.
///
/// The graph is the complete digraph on four nodes without self-loops: twelve
/// edges, out-degree three at every node, so every count below is arithmetic
/// rather than a recorded observation.
///
/// Only the step whose delta atom is at body position zero ever runs. Every
/// other step has a body atom **before** its delta atom on `edge`, which never
/// grows, so that atom's `delta_lo` is zero and the step is skipped — which is
/// why the top-level `probes` counter equals the fact count rather than a
/// multiple of it, and why the lookups below are one step's worth.
#[test]
#[cfg(feature = "instrument")]
fn the_probe_counter_counts_bucket_lookups_and_the_policies_agree() {
    let domain = 4u32;
    let edges: Vec<(u32, u32)> = (0..domain)
        .flat_map(|x| (0..domain).filter(move |&y| y != x).map(move |y| (x, y)))
        .collect();
    assert_eq!(edges.len(), 12);

    let one_rule = |head: &str, rule: &str| Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![binary("edge", true), binary(head, false)],
        facts: edges
            .iter()
            .map(|&(x, y)| Fact {
                relation: "edge".to_owned(),
                tuple: vec![x, y],
                cost: 1,
            })
            .collect(),
        rules: contract::parse_rules(rule).unwrap(),
        symmetries: Vec::new(),
    };
    // Two atoms: one lookup per delta row, into the index on both columns.
    let mutual = one_rule("sym", "sym(x,y) :- edge(x,y), edge(y,x).");
    // Three atoms: one lookup per delta row into the first link's index, then
    // With WCOJ, each of the 12 edges `(x, y)` performs two static bucket
    // lookups — `edge(y, _)` and `edge(_, x)` — and intersects them directly.
    let triangle = one_rule("tri", "tri(x,y) :- edge(x,y), edge(y,z), edge(z,x).");

    for (program, expected, name) in [(&mutual, 12u64, "sym"), (&triangle, 12 * 2, "tri")] {
        let mut seen = Vec::new();
        for policy in [Policy::Auto, Policy::Direct, Policy::Sparse] {
            let plan = Demand::builder(program.clone())
                .max_rows(1 << 10)
                .policy(policy)
                .build()
                .unwrap();
            let mut workspace = plan.workspace().unwrap();
            let uncounted = plan.evaluate_into(&mut workspace).unwrap();
            assert_eq!(
                uncounted.lookups, 0,
                "{name}: the production entry point compiles the counter out"
            );
            let evaluation = plan.evaluate_counted_into(&mut workspace).unwrap();
            assert_eq!(
                Evaluation {
                    lookups: 0,
                    ..evaluation
                },
                uncounted,
                "{name}: the counted evaluation agrees on every other observable"
            );
            assert_eq!(
                evaluation.lookups, expected,
                "{name}: bucket lookups under {policy:?}"
            );
            let split = plan.index_lookups(&workspace);
            assert_eq!(
                split.iter().sum::<u64>(),
                evaluation.lookups,
                "{name}: the per-index split sums to the total under {policy:?}"
            );
            assert_eq!(
                split.len(),
                plan.index_plans().len(),
                "{name}: one counter per index under {policy:?}"
            );
            seen.push(split.to_vec());
        }
        assert_eq!(seen[0], seen[1], "{name}: auto against direct, per index");
        assert_eq!(seen[0], seen[2], "{name}: auto against sparse, per index");
    }
}

/// A fully bound atom demotes its index mask and the join verifies the dropped
/// columns per row, with everything observable unchanged.
///
/// The three policies still agree on the rows, the work counts and the
/// certificate **bytes**, which is the load-bearing check: `Policy::Sparse`
/// builds the undemoted index and walks the same buckets through a binary
/// search, so byte equality says the demoted bucket yields the same rows in the
/// same order.
#[test]
#[cfg(feature = "instrument")]
fn a_fully_bound_atom_demotes_its_index_mask() {
    let domain = 256u32;
    let edges = generated_edges(domain, 3);
    let key_space = u64::from(domain) * u64::from(domain);
    assert!(
        key_space > DIRECT_STATIC_PROBES * edges.len() as u64,
        "the full mask must be above the probe rule for demotion to apply"
    );
    let mut program = closure_program(domain, &edges);
    program.relations.push(binary("sym", false));
    program
        .rules
        .extend(contract::parse_rules("sym(x,y) :- edge(x,y), edge(y,x).").unwrap());

    let auto = Demand::builder(program.clone())
        .max_rows(1 << 20)
        .policy(Policy::Auto)
        .build()
        .unwrap();
    assert!(
        auto.index_plans()
            .iter()
            .all(|index| index.key_space != key_space),
        "no index keys on both columns under Auto: the atom demoted"
    );
    let demoted = auto
        .index_plans()
        .iter()
        .find(|index| !index.grows && index.mask == 0b01)
        .copied()
        .expect("the demoted index keys on column zero");
    assert!(demoted.direct && demoted.key_space == u64::from(domain));

    let sparse = Demand::builder(program.clone())
        .max_rows(1 << 20)
        .policy(Policy::Sparse)
        .build()
        .unwrap();
    assert!(
        sparse
            .index_plans()
            .iter()
            .any(|index| index.key_space == key_space),
        "a forced policy does not demote, so the four corners keep their meaning"
    );
    agrees(&program, 1 << 20);
}

/// Demotion is refused when the demoted buckets would be large, which is the
/// case a `min(key_space, rows)` estimate of the distinct keys gets wrong.
///
/// Every edge leaves node zero, so a key on column zero has **one** distinct
/// value and its bucket is the whole relation. The full mask is above the
/// density rule, so the undemoted answer is the sorted index, and the guard has
/// to leave it there.
#[test]
#[cfg(feature = "instrument")]
fn demotion_is_refused_when_the_demoted_bucket_is_the_whole_relation() {
    let domain = 256u32;
    let edges: Vec<(u32, u32)> = (1..domain).map(|y| (0, y)).collect();
    let key_space = u64::from(domain) * u64::from(domain);
    assert!(key_space > DIRECT_STATIC_PROBES * edges.len() as u64);
    assert!(edges.len() as u64 > DEMOTE_BUCKET_ROWS);
    let mut program = closure_program(domain, &edges);
    program.relations.push(binary("sym", false));
    program
        .rules
        .extend(contract::parse_rules("sym(x,y) :- edge(x,y), edge(y,x).").unwrap());
    let auto = Demand::builder(program.clone())
        .max_rows(1 << 20)
        .policy(Policy::Auto)
        .build()
        .unwrap();
    let full = auto
        .index_plans()
        .iter()
        .find(|index| index.key_space == key_space)
        .copied()
        .expect("the index on both columns survives the guard");
    assert!(!full.direct && !full.grows);
    agrees(&program, 1 << 20);
}

/// Sparse full keys keep exact buckets without a key-space-sized offset array.
#[test]
#[cfg(feature = "instrument")]
fn ranked_static_triangles_preserve_work_and_certificates() {
    let domain = 1024;
    let mut source = closure_program(domain, &generated_edges(domain, 16));
    source.rules = contract::parse_rules("path(x,y) :- edge(x,y), edge(y,z), edge(z,x).").unwrap();
    let direct = Demand::builder(source.clone())
        .policy(Policy::Direct)
        .three_atom_join_order(0, 0)
        .max_rows(1 << 20)
        .build()
        .unwrap();
    let mut baseline = direct.workspace().unwrap();
    let expected = direct.evaluate_into(&mut baseline).unwrap();
    let certificate = direct.certificate(&baseline).unwrap();
    for policy in [Policy::Auto, Policy::CompactMembership] {
        for threads in [1, 4] {
            let plan = Demand::builder(source.clone())
                .policy(policy)
                .three_atom_join_order(0, 0)
                .threads(threads)
                .max_rows(1 << 20)
                .build()
                .unwrap();
            assert!(plan
                .index_plans()
                .iter()
                .any(|index| index.key_space == u64::from(domain).pow(2)
                    && !index.direct
                    && !index.grows));
            let mut workspace = plan.workspace().unwrap();
            for _ in 0..3 {
                let actual = if threads == 1 {
                    let (result, allocations) =
                        allocation_counter::counted(|| plan.evaluate_into(&mut workspace));
                    assert_eq!(allocations, 0);
                    result.unwrap()
                } else {
                    plan.evaluate_into(&mut workspace).unwrap()
                };
                assert_eq!(actual, expected);
                let actual_certificate = plan.certificate(&workspace).unwrap();
                assert_eq!(actual_certificate, certificate);
                plan.verify(&actual_certificate).unwrap();
            }
        }
    }
}
