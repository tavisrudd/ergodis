//! Demand-driven Datalog: agreement with the grounded evaluator on the
//! retained fixtures, the transitive-closure generator family and generated
//! programs; derivation certificates checked independently, with every
//! mutation class rejected; capacity and admission boundaries.

use ergodis_contract::datalog::DATALOG_SCHEMA;
use ergodis_contract::derivation::{decode_derivation_certificate, Rejection, DERIVATION_SCHEMA};
use ergodis_contract::ranked::{
    decode_ranked_certificate, Rejection as RankedRejection, RANKED_SCHEMA,
};
use ergodis_contract::rule_contract::{
    self as contract, Error, Fact, Program, Relation, Rule, Term, SCHEMA,
};
use ergodis_rules::demand::Policy;
#[cfg(feature = "instrument")]
use ergodis_rules::demand::MAX_ROWS;
use ergodis_rules::{Demand, WeightedRulePlan};
use ergodis_verify::datalog_record::Source as CheckSource;
use ergodis_verify::{derivation, ranked};
use proptest::collection::vec;
use proptest::prelude::*;
use std::collections::BTreeSet;

/// The same rules and facts under the Datalog schema, which the demand-driven
/// admission requires.
fn datalog(program: &Program) -> Program {
    let mut program = program.clone();
    program.schema = DATALOG_SCHEMA.to_owned();
    program
}

/// The same rules and facts under the grounded schema, which the grounded
/// evaluator requires.
fn grounded(program: &Program) -> Program {
    let mut program = program.clone();
    program.schema = SCHEMA.to_owned();
    program
}

type Sets = Vec<BTreeSet<Vec<u32>>>;

/// The closure fixture, a grounded-language program, under the Datalog schema.
fn closure() -> Program {
    datalog(&contract::decode_program(include_bytes!("closure.json")).unwrap())
}

/// The same-generation fixture under the Datalog schema.
fn same_generation() -> Program {
    datalog(&contract::decode_program(include_bytes!("same_generation.json")).unwrap())
}

/// The grounded evaluator's tuples of every relation, as sorted sets, for the
/// program's rules and facts under the grounded schema.
fn grounded_relations(program: &Program) -> Sets {
    let plan = WeightedRulePlan::new(grounded(program)).unwrap();
    let mut workspace = plan.workspace();
    plan.evaluate_into(&mut workspace).unwrap();
    let values = plan.wire_values(&workspace).unwrap();
    let domain = program.domain as usize;
    let mut offset = 0;
    let mut out = Vec::new();
    for relation in &program.relations {
        let arity = usize::from(relation.arity);
        let count = domain.pow(arity as u32);
        let mut set = BTreeSet::new();
        for (i, &value) in values[offset..offset + count].iter().enumerate() {
            if value == 1 {
                let mut tuple = vec![0u32; arity];
                let mut rest = i;
                for column in (0..arity).rev() {
                    tuple[column] = (rest % domain) as u32;
                    rest /= domain;
                }
                set.insert(tuple);
            }
        }
        out.push(set);
        offset += count;
    }
    out
}

fn sets(program: &Program, rows: &[Vec<u32>]) -> Sets {
    program
        .relations
        .iter()
        .zip(rows)
        .map(|(relation, rows)| {
            rows.chunks(usize::from(relation.arity))
                .map(<[u32]>::to_vec)
                .collect()
        })
        .collect()
}

/// Evaluate with the demand path, certify, verify, and return the relations
/// as sets computed from the evaluator's rows and from the checker's output.
fn demand_relations(program: &Program) -> (Sets, Sets) {
    let plan = Demand::builder(program.clone()).build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    let first = plan.evaluate_into(&mut workspace).unwrap();
    let second = plan.evaluate_into(&mut workspace).unwrap();
    assert_eq!(first, second);
    let rows: Vec<Vec<u32>> = (0..program.relations.len() as u32)
        .map(|r| plan.rows(&workspace, r).unwrap().to_vec())
        .collect();
    let certificate = plan.certificate(&workspace).unwrap();
    assert_eq!(certificate.rules.len(), first.derived as usize);
    // The same program a second time with every structure held sparsely. The
    // two addressing kinds yield the rows of a key in the same order, so the
    // certificate is identical byte for byte and not merely equivalent.
    #[cfg(feature = "instrument")]
    {
        let sparse = Demand::builder(program.clone())
            .max_rows(MAX_ROWS)
            .policy(Policy::Sparse)
            .build()
            .unwrap();
        let mut sparse_space = sparse.workspace().unwrap();
        assert_eq!(sparse.evaluate_into(&mut sparse_space).unwrap(), first);
        for r in 0..program.relations.len() as u32 {
            assert_eq!(
                sparse.rows(&sparse_space, r).unwrap(),
                plan.rows(&workspace, r).unwrap()
            );
        }
        assert_eq!(sparse.certificate(&sparse_space).unwrap(), certificate);
        sparse
            .verify(&sparse.certificate(&sparse_space).unwrap())
            .unwrap();
    }
    let checked = plan.verify(&certificate).unwrap();
    let bytes = serde_json::to_vec(&certificate).unwrap();
    derivation::check(
        CheckSource::Wire(program),
        &decode_derivation_certificate(&bytes).unwrap(),
    )
    .unwrap();
    // The ranked certificate establishes the same relations by search.
    let ranked = plan.ranked_certificate(&workspace).unwrap();
    let ranked_rows = plan.verify_ranked(&ranked).unwrap();
    assert_eq!(sets(program, &ranked_rows), sets(program, &checked));
    let bytes = serde_json::to_vec(&ranked).unwrap();
    ranked::check(
        CheckSource::Wire(program),
        &decode_ranked_certificate(&bytes).unwrap(),
    )
    .unwrap();
    // A direct-addressing budget of zero forces both checkers onto the sorted
    // key arrays and binary search instead of universe arrays and CSR.
    assert_eq!(
        derivation::check_bounded(CheckSource::Wire(program), &certificate, 0),
        Ok(checked.clone())
    );
    assert_eq!(
        ranked::check_bounded(CheckSource::Wire(program), &ranked, 0),
        Ok(ranked_rows)
    );
    (sets(program, &rows), sets(program, &checked))
}

fn assert_agrees(program: &Program) {
    let expected = grounded_relations(program);
    let (rows, checked) = demand_relations(program);
    assert_eq!(rows, expected);
    assert_eq!(checked, expected);
}

#[test]
fn fixtures_agree_with_the_grounded_evaluator() {
    assert_agrees(&closure());
    assert_agrees(&same_generation());
}

/// The closure-ballpark generator: xorshift64 seeded by the domain, `degree` distinct
/// targets per source, self-loops rejected.
fn generated_edges(domain: u32, degree: u32) -> Vec<(u32, u32)> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64 ^ u64::from(domain);
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut out = Vec::new();
    for x in 0..domain {
        let mut targets = Vec::new();
        let mut attempts = 0;
        while (targets.len() as u32) < degree && attempts < degree * 64 {
            attempts += 1;
            let y = (next() % u64::from(domain)) as u32;
            if y != x && !targets.contains(&y) {
                targets.push(y);
            }
        }
        targets.sort_unstable();
        out.extend(targets.into_iter().map(|y| (x, y)));
    }
    out
}

fn closure_program(domain: u32, edges: &[(u32, u32)]) -> Program {
    Program {
        schema: DATALOG_SCHEMA.into(),
        semiring: "boolean".into(),
        stability: 0,
        domain,
        relations: vec![
            Relation {
                name: "edge".into(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "path".into(),
                arity: 2,
                input: false,
            },
        ],
        facts: edges
            .iter()
            .map(|&(x, y)| Fact {
                relation: "edge".into(),
                tuple: vec![x, y],
                cost: 1,
            })
            .collect(),
        rules: contract::parse_rules("path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z).")
            .unwrap(),
        symmetries: vec![],
    }
}

#[test]
fn closure_generator_family_agrees_up_to_the_grounding_ceiling() {
    for domain in (4..=24).step_by(4) {
        for degree in [3.min(domain - 1), (domain / 4).max(1)] {
            let program = closure_program(domain, &generated_edges(domain, degree));
            assert_agrees(&program);
        }
    }
}

#[test]
fn large_closure_evaluates_beyond_the_grounding_ceiling() {
    let domain = 256;
    let program = closure_program(domain, &generated_edges(domain, 3));
    assert_eq!(
        WeightedRulePlan::new(grounded(&program)).err(),
        Some(Error::Budget)
    );
    let plan = Demand::builder(program.clone()).build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    let evaluation = plan.evaluate_into(&mut workspace).unwrap();
    // The Soufflé count for N = 256 sparse, from the matched single-core comparison.
    let path = plan.relation("path").unwrap();
    assert_eq!(plan.rows(&workspace, path).unwrap().len() / 2, 62_979);
    assert_eq!(evaluation.derived, 62_979);
    let certificate = plan.certificate(&workspace).unwrap();
    let checked = plan.verify(&certificate).unwrap();
    assert_eq!(checked[path as usize].len() / 2, 62_979);
    // A workspace too small for the closure fails through the result path.
    let small_plan = Demand::builder(program)
        .max_rows(1000)
        .policy(Policy::Auto)
        .build()
        .unwrap();
    let mut small = small_plan.workspace().unwrap();
    match small_plan.evaluate_into(&mut small).unwrap_err() {
        Error::DatalogBudget(refusal) => {
            assert_eq!(
                refusal.bound,
                ergodis_contract::datalog::BudgetBound::MaxRows
            );
            assert_eq!(
                refusal.object,
                ergodis_contract::datalog::BudgetObject::Relation { index: path }
            );
            assert_eq!(refusal.limit, Some(1000));
            assert_eq!(refusal.observed, 1001);
            assert_eq!(refusal.unit, ergodis_contract::datalog::BudgetUnit::Rows);
            assert!(refusal.round.is_some());
            assert_eq!(
                refusal.knob,
                Some(ergodis_contract::datalog::BudgetKnob::MaxRows)
            );
        }
        other => panic!("expected a row capacity refusal, got {other:?}"),
    }
    assert!(matches!(
        small_plan.rows(&small, path),
        Err(Error::DatalogBinding(_))
    ));
    // A workspace of one plan is refused by another: the row bound is part of
    // the plan, because the addressing policy reads it.
    assert!(matches!(
        plan.evaluate_into(&mut small),
        Err(Error::DatalogBinding(_))
    ));
}

/// A program over relations of the given arities with the given rules, on a
/// fixed five-edge graph over four nodes.
fn higher_arity_program(arities: &[u8], rules: &str) -> Program {
    let names = ["e", "t", "q"];
    Program {
        schema: DATALOG_SCHEMA.into(),
        semiring: "boolean".into(),
        stability: 0,
        domain: 4,
        relations: arities
            .iter()
            .enumerate()
            .map(|(i, &arity)| Relation {
                name: names[i].into(),
                arity,
                input: i == 0,
            })
            .collect(),
        facts: [(0, 1), (1, 2), (2, 3), (3, 0), (1, 1)]
            .iter()
            .map(|&(x, y)| Fact {
                relation: "e".into(),
                tuple: vec![x, y],
                cost: 1,
            })
            .collect(),
        rules: contract::parse_rules(rules).unwrap(),
        symmetries: vec![],
    }
}

/// Arity-three relations with constants in body atoms as well as in heads.
/// The generated programs below draw arity one and two only, so nothing else
/// exercises a three-column mask, a CSR key space of `domain^3`, or a fully
/// bound probe on a three-column relation.
#[test]
fn arity_three_relations_with_constants_agree() {
    assert_agrees(&higher_arity_program(
        &[2, 3],
        "t(x,y,z) :- e(x,y), e(y,z). \
         t(x,y,1) :- e(x,y). \
         t(z,y,x) :- t(x,y,z), e(0,x).",
    ));
}

/// Arity four is beyond the grounded contract, which admits arity at most
/// three and three variables per rule, so the evaluator's own rows are the
/// oracle here: both checkers, in both store representations, must establish
/// them.
#[test]
fn arity_four_relations_with_constants_check() {
    let program = higher_arity_program(
        &[2, 3, 4],
        "t(x,y,z) :- e(x,y), e(y,z). \
         q(x,y,z,2) :- t(x,y,z). \
         q(x,y,3,w) :- t(x,y,z), e(0,w). \
         t(x,y,z) :- q(x,y,z,1). \
         t(x,3,z) :- q(x,y,z,w).",
    );
    assert_eq!(
        WeightedRulePlan::new(grounded(&program)).err(),
        Some(Error::Source)
    );
    let (rows, checked) = demand_relations(&program);
    assert_eq!(rows, checked);
    assert!(!rows[1].is_empty() && !rows[2].is_empty());
}

#[test]
fn derivation_certificate_rejects_every_mutation_class() {
    let program = closure();
    let plan = Demand::builder(program.clone()).build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    plan.evaluate_into(&mut workspace).unwrap();
    let certificate = plan.certificate(&workspace).unwrap();
    assert_eq!(certificate.schema, DERIVATION_SCHEMA);
    plan.verify(&certificate).unwrap();
    let count = certificate.rules.len();
    assert!(count >= 8);
    let facts = certificate.fact_count;
    // Every mutation is put to both store representations, which must agree.
    let check = |forged| {
        let direct = derivation::check(CheckSource::Wire(&program), &forged);
        assert_eq!(
            derivation::check_bounded(CheckSource::Wire(&program), &forged, 0),
            direct
        );
        direct
    };
    // Binding.
    let mut forged = certificate.clone();
    forged.schema = "other".into();
    assert_eq!(check(forged).err(), Some(Rejection::Binding));
    let mut forged = certificate.clone();
    forged.source_id[0] ^= 1;
    assert_eq!(check(forged).err(), Some(Rejection::Binding));
    let mut forged = certificate.clone();
    forged.fact_count += 1;
    assert_eq!(check(forged).err(), Some(Rejection::Binding));
    // Coverage.
    let mut forged = certificate.clone();
    forged.premises.pop();
    assert_eq!(check(forged).err(), Some(Rejection::Coverage));
    let mut forged = certificate.clone();
    forged.tuples.pop();
    assert_eq!(check(forged).err(), Some(Rejection::Coverage));
    // Rule out of range.
    let mut forged = certificate.clone();
    forged.rules[0] = 7;
    assert_eq!(check(forged).err(), Some(Rejection::Rule(0)));
    // Missing tuple: dropping the last derivation leaves the model unclosed
    // or a later premise dangling.
    let mut forged = certificate.clone();
    let last = forged.rules.len() - 1;
    forged.rules.truncate(last);
    forged.premises.truncate(2 * last);
    forged.tuples.truncate(forged.tuples.len() - 2);
    assert!(matches!(
        check(forged).err(),
        Some(Rejection::Incomplete(_) | Rejection::Premise(_))
    ));
    // Wrong rank: a premise naming the derivation itself or a later one.
    for index in 0..count {
        let mut forged = certificate.clone();
        forged.premises[2 * index] = facts + 1 + index as u32;
        assert_eq!(check(forged).err(), Some(Rejection::Rank(index as u32)));
    }
    // Corrupted witness: every premise reference moved to another tuple.
    let mut rejected = 0;
    for slot in 0..2 * count {
        let original = certificate.premises[slot];
        if original == 0 {
            continue;
        }
        let mut forged = certificate.clone();
        forged.premises[slot] = if original == 1 { 2 } else { original - 1 };
        let result = check(forged);
        assert!(result.is_err(), "premise slot {slot}");
        rejected += 1;
    }
    assert!(rejected >= 8);
    // Every derived value flipped.
    for index in 0..certificate.tuples.len() {
        let mut forged = certificate.clone();
        forged.tuples[index] = (forged.tuples[index] + 1) % program.domain;
        assert!(check(forged).is_err(), "tuple value {index}");
    }
    // Duplicate: a derivation listed twice.
    let mut forged = certificate.clone();
    forged.rules.push(certificate.rules[0]);
    forged
        .premises
        .extend_from_slice(&certificate.premises[..2]);
    forged.tuples.extend_from_slice(&certificate.tuples[..2]);
    assert_eq!(
        check(forged).err(),
        Some(Rejection::Duplicate(count as u32))
    );
    // A fact premise referring to an absent (cost-zero) fact.
    let absent = program.facts.iter().position(|f| f.cost == 0).unwrap() as u32;
    let mut forged = certificate.clone();
    forged.premises[0] = 1 + absent;
    assert_eq!(check(forged).err(), Some(Rejection::Premise(0)));
}

#[test]
fn admission_rejects_other_carriers_and_repeated_evaluation_is_bound() {
    let mut program = closure();
    program.semiring = "bounded-min-plus-u32".into();
    program.facts.retain(|f| f.cost == 1);
    for fact in &mut program.facts {
        fact.cost = 0;
    }
    assert_eq!(Demand::builder(program).build().err(), Some(Error::Schema));
    // A grounded-language program is refused with the same value: the
    // demand-driven admission takes only the Datalog schema.
    assert_eq!(
        Demand::builder(grounded(&closure())).build().err(),
        Some(Error::Schema)
    );
    let plan = Demand::builder(closure()).build().unwrap();
    let other = Demand::builder(same_generation()).build().unwrap();
    let mut workspace = other.workspace().unwrap();
    let shape_mismatch = Error::DatalogBinding(ergodis_contract::datalog::BindingRefusal {
        object: ergodis_contract::datalog::BindingObject::Workspace,
        reason: ergodis_contract::datalog::BindingReason::WorkspaceShapeMismatch,
    });
    let source_mismatch = Error::DatalogBinding(ergodis_contract::datalog::BindingRefusal {
        object: ergodis_contract::datalog::BindingObject::AdmittedSource,
        reason: ergodis_contract::datalog::BindingReason::IdentityMismatch,
    });
    assert_eq!(
        plan.evaluate_into(&mut workspace).err(),
        Some(shape_mismatch)
    );
    assert_eq!(
        plan.certificate(&workspace).err(),
        Some(source_mismatch.clone())
    );
    assert_eq!(
        plan.ranked_certificate(&workspace).err(),
        Some(source_mismatch)
    );
    let source = closure();
    let narrow = Demand::builder(source.clone())
        .max_rows(64)
        .build()
        .unwrap();
    let wider = Demand::builder(source).max_rows(128).build().unwrap();
    assert_eq!(narrow.source_id(), wider.source_id());
    let mut workspace = wider.workspace().unwrap();
    assert_eq!(
        narrow.evaluate_into(&mut workspace).err(),
        Some(Error::DatalogBinding(
            ergodis_contract::datalog::BindingRefusal {
                object: ergodis_contract::datalog::BindingObject::Workspace,
                reason: ergodis_contract::datalog::BindingReason::WorkspaceShapeMismatch,
            }
        ))
    );
    let mut workspace = plan.workspace().unwrap();
    plan.evaluate_into(&mut workspace).unwrap();
    assert_eq!(
        plan.rows(&workspace, u32::MAX).err(),
        Some(Error::DatalogSource(
            ergodis_contract::datalog::SourceRefusal {
                object: ergodis_contract::datalog::SourceObject::Relation { index: u32::MAX },
                requirement: ergodis_contract::datalog::SourceRequirement::RelationExists,
            }
        ))
    );
    let certificate = plan.certificate(&workspace).unwrap();
    assert_eq!(
        other.verify(&certificate).err(),
        Some(Error::Derivation(Rejection::Binding))
    );
}

/// Random positive programs inside the grounded contract's limits: two or
/// three relations of arity one or two, rules over at most three variables
/// with constants, and random facts.
fn programs() -> impl Strategy<Value = Program> {
    let names = ["a", "b", "c"];
    let variables = ["x", "y", "z"];
    (2u32..=5, 2usize..=3).prop_flat_map(move |(domain, relation_count)| {
        let relations = vec(
            (1u8..=2, any::<bool>()).prop_map(|(arity, input)| (arity, input)),
            relation_count,
        )
        .prop_map(move |shapes| {
            shapes
                .into_iter()
                .enumerate()
                .map(|(i, (arity, input))| Relation {
                    name: names[i].to_owned(),
                    arity,
                    input: input && i != 0,
                })
                .collect::<Vec<_>>()
        });
        relations.prop_flat_map(move |relations| {
            let count = relations.len();
            let term = (0u32..=3, 0u32..domain).prop_map(move |(kind, constant)| {
                if kind == 3 {
                    Term::Constant(constant)
                } else {
                    Term::Variable(variables[kind as usize].to_owned())
                }
            });
            let atom = {
                let relations = relations.clone();
                (0..count, vec(term.clone(), 2)).prop_map(move |(r, terms)| {
                    let relation = &relations[r];
                    contract::Atom {
                        relation: relation.name.clone(),
                        terms: terms[..usize::from(relation.arity)].to_vec(),
                    }
                })
            };
            let rule = {
                let relations = relations.clone();
                (vec(atom.clone(), 1..=2), atom).prop_filter_map(
                    "head must be derivable",
                    move |(body, head)| {
                        let bound: BTreeSet<&str> = body
                            .iter()
                            .flat_map(|a| a.terms.iter())
                            .filter_map(|t| match t {
                                Term::Variable(v) => Some(v.as_str()),
                                Term::Constant(_) => None,
                            })
                            .collect();
                        let declared = relations.iter().find(|r| r.name == head.relation).unwrap();
                        if declared.input
                            || head.terms.iter().any(
                                |t| matches!(t, Term::Variable(v) if !bound.contains(v.as_str())),
                            )
                        {
                            return None;
                        }
                        Some(Rule { head, body })
                    },
                )
            };
            let fact = {
                let relations = relations.clone();
                (0..count, vec(0u32..domain, 2), 0u32..=1).prop_map(move |(r, tuple, cost)| {
                    let relation = &relations[r];
                    Fact {
                        relation: relation.name.clone(),
                        tuple: tuple[..usize::from(relation.arity)].to_vec(),
                        cost,
                    }
                })
            };
            (vec(rule, 1..=4), vec(fact, 0..=8)).prop_map(move |(rules, facts)| Program {
                schema: SCHEMA.into(),
                semiring: "boolean".into(),
                stability: 0,
                domain,
                relations: relations.clone(),
                facts,
                rules,
                symmetries: vec![],
            })
        })
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    #[test]
    // The strategy generates grounded-language programs, because the grounded
    // evaluator is the oracle and must admit them; the demand-driven side
    // takes the same rules and facts under the Datalog schema.
    fn generated_programs_agree_and_certify(program in programs()) {
        prop_assume!(WeightedRulePlan::new(program.clone()).is_ok());
        assert_agrees(&datalog(&program));
    }
}

#[test]
fn ranked_certificate_rejects_every_mutation_class() {
    let program = closure();
    let plan = Demand::builder(program.clone()).build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    plan.evaluate_into(&mut workspace).unwrap();
    let certificate = plan.ranked_certificate(&workspace).unwrap();
    assert_eq!(certificate.schema, RANKED_SCHEMA);
    let path = plan.relation("path").unwrap() as usize;
    let listed = &certificate.relations[path];
    let count = listed.ranks.len();
    assert!(count >= 8 && listed.tuples.len() == 2 * count);
    assert!(certificate.relations[0].tuples.is_empty());
    // Ranks are the derivation rounds: base edges at rank 1, the rest above.
    assert_eq!(listed.ranks.iter().filter(|&&r| r == 1).count(), 4);
    // Every mutation is put to both store representations, which must agree.
    let check = |forged| {
        let direct = ranked::check(CheckSource::Wire(&program), &forged);
        assert_eq!(
            ranked::check_bounded(CheckSource::Wire(&program), &forged, 0),
            direct
        );
        direct
    };
    let mut forged = certificate.clone();
    forged.schema = "other".into();
    assert_eq!(check(forged).err(), Some(RankedRejection::Binding));
    let mut forged = certificate.clone();
    forged.source_id[0] ^= 1;
    assert_eq!(check(forged).err(), Some(RankedRejection::Binding));
    let mut forged = certificate.clone();
    forged.relations.pop();
    assert_eq!(check(forged).err(), Some(RankedRejection::Binding));
    // Coverage: a dangling value, a rank of zero, a value outside the domain.
    let mut forged = certificate.clone();
    forged.relations[path].tuples.pop();
    assert_eq!(
        check(forged).err(),
        Some(RankedRejection::Coverage(path as u32))
    );
    let mut forged = certificate.clone();
    forged.relations[path].ranks[0] = 0;
    assert_eq!(
        check(forged).err(),
        Some(RankedRejection::Coverage(path as u32))
    );
    let mut forged = certificate.clone();
    forged.relations[path].tuples[0] = program.domain;
    assert_eq!(
        check(forged).err(),
        Some(RankedRejection::Coverage(path as u32))
    );
    // A tuple on the input relation, a duplicate, and a listed fact.
    let mut forged = certificate.clone();
    forged.relations[0].tuples = vec![0, 1];
    forged.relations[0].ranks = vec![1];
    assert_eq!(check(forged).err(), Some(RankedRejection::Duplicate(0, 0)));
    let mut forged = certificate.clone();
    forged.relations[path]
        .tuples
        .extend_from_slice(&certificate.relations[path].tuples[..2]);
    forged.relations[path].ranks.push(1);
    assert_eq!(
        check(forged).err(),
        Some(RankedRejection::Duplicate(path as u32, count as u32))
    );
    // Every rank lowered below its justification is unjustified; ranks
    // shifted uniformly stay justified (they need only be well founded).
    let mut lowered = 0;
    for i in 0..count {
        let mut forged = certificate.clone();
        if forged.relations[path].ranks[i] > 1 {
            forged.relations[path].ranks[i] = 1;
            let result = check(forged);
            assert!(
                matches!(result, Err(RankedRejection::Unjustified(_, _))),
                "rank {i}: {result:?}"
            );
            lowered += 1;
        }
    }
    assert!(lowered >= 4);
    let mut shifted = certificate.clone();
    for rank in &mut shifted.relations[path].ranks {
        *rank += 5;
    }
    check(shifted).unwrap();
    // An underivable tuple is unjustified; a missing one leaves the model
    // unclosed (or a dependent tuple unjustified).
    let mut forged = certificate.clone();
    forged.relations[path].tuples.extend_from_slice(&[4, 0]);
    forged.relations[path].ranks.push(1);
    assert_eq!(
        check(forged).err(),
        Some(RankedRejection::Unjustified(path as u32, count as u32))
    );
    let mut forged = certificate.clone();
    forged.relations[path].tuples.drain(..2);
    forged.relations[path].ranks.remove(0);
    assert!(matches!(
        check(forged).err(),
        Some(RankedRejection::Incomplete(_) | RankedRejection::Unjustified(_, _))
    ));
    // The other checker's certificate does not bind here.
    assert_eq!(
        Demand::builder(same_generation())
            .build()
            .unwrap()
            .verify_ranked(&certificate)
            .err(),
        Some(Error::Ranked(RankedRejection::Binding))
    );
}
