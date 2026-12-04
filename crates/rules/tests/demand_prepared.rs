//! The prepared-source constructor: the same plan, the same closure and the
//! same accepted certificates as the wire path, with an identity of its own.
//!
//! Every test here compares the two constructions of one program rather than
//! checking the prepared one against a written-down expectation. That is the
//! only comparison worth making: the prepared path is a second construction of
//! the same `RelationPlan`, `Step` and `Index` structures from the same
//! information, so the way it can be wrong is by building them differently, and
//! the wire path is the thing to be different from. The one exception pins the
//! identities and certificate digests of both routes to recorded values, so
//! that a change to either route's bytes is seen even when it changes both.
//!
//! The last tests take both routes' certificates to the recording checker
//! entries: the verification records they issue, and how a stored record
//! replays.

use ergodis_contract::datalog::{
    self, max_domain_for_arity, PreparedAtom, PreparedRelation, PreparedRule, PreparedSource, Slot,
    SourceForm, DATALOG_SCHEMA, MAX_ARITY, MAX_BODY, MAX_RELATIONS, MAX_RULES, MAX_VARIABLES,
};
use ergodis_contract::derivation::{
    decode_derivation_certificate, DerivationCertificate, Rejection as DerivationRejection,
    DERIVATION_SCHEMA,
};
use ergodis_contract::ranked::{RankedCertificate, Rejection as RankedRejection, RANKED_SCHEMA};
use ergodis_contract::rule_contract::{self as contract, Error, Fact, Program, Relation, Term};
use ergodis_rules::Demand;
use ergodis_verify::datalog_record::{
    self, decode_verification_record, replay_derivation, replay_ranked, RecordField, ReplayError,
    Source, VerificationRecord, RECORD_SCHEMA,
};
use ergodis_verify::{derivation, ranked, DIRECT_LIMIT};
use sha2::{Digest, Sha256};

/// An owned prepared source, so a test can hold one and borrow it.
#[derive(Clone)]
struct Owned {
    names: Vec<String>,
    arities: Vec<u8>,
    inputs: Vec<bool>,
    slots: Vec<Vec<Slot>>,
    /// Per rule: the index into `slots` of the head, then of each body atom,
    /// each with its relation, plus the rule's variable count.
    rules: Vec<(Vec<(u32, usize)>, u8)>,
    facts: Vec<Vec<u32>>,
}

impl Owned {
    fn relations(&self) -> Vec<PreparedRelation<'_>> {
        (0..self.names.len())
            .map(|i| PreparedRelation {
                name: self.names[i].as_str(),
                arity: self.arities[i],
                input: self.inputs[i],
            })
            .collect()
    }
    /// Each rule's body atoms, owned by the caller so the rules can borrow them.
    fn bodies(&self) -> Vec<Vec<PreparedAtom<'_>>> {
        self.rules
            .iter()
            .map(|(atoms, _)| {
                atoms[1..]
                    .iter()
                    .map(|&(relation, at)| PreparedAtom {
                        relation,
                        slots: &self.slots[at],
                    })
                    .collect()
            })
            .collect()
    }
    fn rules<'a>(&'a self, bodies: &'a [Vec<PreparedAtom<'a>>]) -> Vec<PreparedRule<'a>> {
        self.rules
            .iter()
            .zip(bodies)
            .map(|((atoms, variables), body)| PreparedRule {
                head: PreparedAtom {
                    relation: atoms[0].0,
                    slots: &self.slots[atoms[0].1],
                },
                body,
                variables: *variables,
            })
            .collect()
    }
    fn facts(&self) -> Vec<&[u32]> {
        self.facts.iter().map(Vec::as_slice).collect()
    }
}

/// The prepared form of a wire program: relations resolved to indices, terms
/// resolved to slots with the canonical numbering (each variable numbered by
/// first occurrence in body order), and each relation's present tuples
/// concatenated.
fn owned(program: &Program) -> Owned {
    let names: Vec<String> = program.relations.iter().map(|r| r.name.clone()).collect();
    let index_of = |name: &str| names.iter().position(|n| n == name).unwrap() as u32;
    let mut slots: Vec<Vec<Slot>> = Vec::new();
    let mut rules = Vec::new();
    for rule in &program.rules {
        let mut variables: Vec<String> = Vec::new();
        let mut resolve = |atom: &contract::Atom, bind: bool| -> (u32, usize) {
            let mut resolved = Vec::with_capacity(atom.terms.len());
            for term in &atom.terms {
                resolved.push(match term {
                    Term::Constant(value) => Slot::Constant(*value),
                    Term::Variable(name) => {
                        let at = match variables.iter().position(|v| v == name) {
                            Some(at) => at,
                            None => {
                                assert!(bind, "head variable {name} is not bound by the body");
                                variables.push(name.clone());
                                variables.len() - 1
                            }
                        };
                        Slot::Variable(at as u8)
                    }
                });
            }
            slots.push(resolved);
            (index_of(&atom.relation), slots.len() - 1)
        };
        let mut atoms = vec![(0u32, 0usize)];
        for atom in &rule.body {
            atoms.push(resolve(atom, true));
        }
        atoms[0] = resolve(&rule.head, false);
        rules.push((atoms, variables.len() as u8));
    }
    let mut facts = vec![Vec::new(); program.relations.len()];
    for fact in &program.facts {
        if fact.cost == 1 {
            facts[index_of(&fact.relation) as usize].extend_from_slice(&fact.tuple);
        }
    }
    Owned {
        names,
        arities: program.relations.iter().map(|r| r.arity).collect(),
        inputs: program.relations.iter().map(|r| r.input).collect(),
        slots,
        rules,
        facts,
    }
}

fn prepared_plan(owned: &Owned, domain: u32) -> Result<Demand, Error> {
    let relations = owned.relations();
    let bodies = owned.bodies();
    let rules = owned.rules(&bodies);
    let facts = owned.facts();
    Demand::prepared_builder(&PreparedSource {
        domain,
        relations: &relations,
        rules: &rules,
        facts: &facts,
    })
    .build()
}

/// A grounded-language fixture's rules and facts under the Datalog schema,
/// which the demand-driven admission requires.
fn datalog(bytes: &[u8]) -> Program {
    let mut program = contract::decode_program(bytes).unwrap();
    program.schema = DATALOG_SCHEMA.to_owned();
    program
}

fn closure() -> Program {
    datalog(include_bytes!("closure.json"))
}

fn same_generation() -> Program {
    datalog(include_bytes!("same_generation.json"))
}

/// Two mutually recursive relations beside a nonlinear transitive closure,
/// so that more than one recursive rule fires in a round.
fn mutual_recursion() -> Program {
    contract::decode_program(include_bytes!("mutual_recursion.json")).unwrap()
}

/// Every relation's tuples as sorted sets, from the evaluator's own rows.
fn rows_of(plan: &Demand, relations: usize, arities: &[u8]) -> Vec<Vec<Vec<u32>>> {
    let mut workspace = plan.workspace().unwrap();
    plan.evaluate_into(&mut workspace).unwrap();
    (0..relations)
        .map(|r| {
            let mut tuples: Vec<Vec<u32>> = plan
                .rows(&workspace, r as u32)
                .unwrap()
                .chunks(usize::from(arities[r]))
                .map(<[u32]>::to_vec)
                .collect();
            tuples.sort_unstable();
            tuples
        })
        .collect()
}

#[test]
fn the_two_constructions_evaluate_to_the_same_closure_and_the_same_work() {
    for program in [closure(), same_generation(), mutual_recursion()] {
        let arities: Vec<u8> = program.relations.iter().map(|r| r.arity).collect();
        let count = program.relations.len();
        let wire = Demand::builder(program.clone()).build().unwrap();
        let owned = owned(&program);
        let prepared = prepared_plan(&owned, program.domain).unwrap();

        let mut wire_space = wire.workspace().unwrap();
        let wire_work = wire.evaluate_into(&mut wire_space).unwrap();
        let mut prepared_space = prepared.workspace().unwrap();
        let prepared_work = prepared.evaluate_into(&mut prepared_space).unwrap();
        // Not only the same closure: the same rounds, derivations, probes and
        // candidates, which says the two plans compiled to the same steps and
        // the same indexes and not merely to the same fixed point.
        assert_eq!(wire_work, prepared_work);
        assert_eq!(
            rows_of(&wire, count, &arities),
            rows_of(&prepared, count, &arities)
        );

        // Both certificates are accepted by both of the core's independent
        // checkers, and both checkers establish the same relations.
        let certificate = prepared.certificate(&prepared_space).unwrap();
        let checked = prepared.verify(&certificate).unwrap();
        let ranked = prepared.ranked_certificate(&prepared_space).unwrap();
        assert_eq!(prepared.verify_ranked(&ranked).unwrap(), checked);
        assert_eq!(
            wire.verify(&wire.certificate(&wire_space).unwrap())
                .unwrap(),
            checked
        );

        // The certificates bind to their own source and to no other.
        assert_eq!(certificate.source_id, prepared.source_id());
        assert_ne!(certificate.source_id, wire.source_id());
        assert_eq!(
            wire.verify(&certificate).err(),
            Some(Error::Derivation(
                ergodis_contract::derivation::Rejection::Binding
            ))
        );
    }
}

#[test]
fn a_prepared_plan_has_no_wire_program_and_says_so() {
    let program = closure();
    let owned = owned(&program);
    let prepared = prepared_plan(&owned, program.domain).unwrap();
    assert_eq!(prepared.source(), &SourceForm::Prepared);
    let wire = Demand::builder(program.clone()).build().unwrap();
    assert_eq!(wire.source(), &SourceForm::Wire(program));
    assert_eq!(wire.prepared_encoding().err(), Some(Error::Schema));
}

/// A prepared plan hands out its source as bytes, and both of the core's
/// checkers admit those bytes for themselves and accept the plan's own
/// certificates through them, establishing the relations the in-process path
/// establishes. The bytes decode to the plan's admitted source and hash to its
/// identity.
#[test]
fn a_prepared_plan_is_checked_from_its_encoding_alone() {
    for program in [closure(), same_generation(), mutual_recursion()] {
        let owned = owned(&program);
        let plan = prepared_plan(&owned, program.domain).unwrap();
        let encoding = plan.prepared_encoding().unwrap();
        assert_eq!(datalog::prepared_identity(&encoding), plan.source_id());
        assert_eq!(
            datalog::decode_prepared(&encoding).unwrap().source_id(),
            plan.source_id()
        );
        let mut workspace = plan.workspace().unwrap();
        plan.evaluate_into(&mut workspace).unwrap();
        let certificate = plan.certificate(&workspace).unwrap();
        let ranked = plan.ranked_certificate(&workspace).unwrap();
        let checked = plan.verify(&certificate).unwrap();
        assert_eq!(
            ergodis_verify::derivation::check(Source::Prepared(&encoding), &certificate).unwrap(),
            checked
        );
        assert_eq!(
            ergodis_verify::ranked::check(Source::Prepared(&encoding), &ranked).unwrap(),
            checked
        );
    }
}

/// A plan built from the encoding alone is the plan built from the prepared
/// source: the same identity, relations, work and certificate. Bytes the
/// decoder refuses are refused by the builder with the decoder's value.
#[test]
fn a_plan_built_from_an_encoding_matches_the_prepared_plan() {
    for program in [closure(), same_generation(), mutual_recursion()] {
        let owned = owned(&program);
        let plan = prepared_plan(&owned, program.domain).unwrap();
        let encoding = plan.prepared_encoding().unwrap();
        let encoded = Demand::encoded_builder(&encoding)
            .prepare_proofs()
            .build()
            .unwrap();
        assert_eq!(encoded.source(), &SourceForm::Prepared);
        assert_eq!(encoded.source_id(), plan.source_id());
        assert_eq!(encoded.relations(), plan.relations());
        assert_eq!(encoded.prepared_encoding().unwrap(), encoding);
        let mut workspace = plan.workspace().unwrap();
        let work = plan.evaluate_into(&mut workspace).unwrap();
        let mut encoded_workspace = encoded.workspace().unwrap();
        assert_eq!(encoded.evaluate_into(&mut encoded_workspace).unwrap(), work);
        assert_eq!(
            encoded.certificate(&encoded_workspace).unwrap(),
            plan.certificate(&workspace).unwrap()
        );
        let truncated = &encoding[..encoding.len() - 1];
        assert_eq!(
            Demand::encoded_builder(truncated).build().err(),
            datalog::decode_prepared(truncated).err()
        );
    }
}

#[test]
fn the_prepared_identity_is_a_function_of_the_fact_set() {
    let program = same_generation();
    let base = owned(&program);
    let identity = prepared_plan(&base, program.domain).unwrap().source_id();

    // Reversing every relation's tuples, and repeating each one, is the same
    // source: admission sorts and deduplicates before the identity is taken.
    let mut shuffled = owned(&program);
    for (rows, &arity) in shuffled.facts.iter_mut().zip(&base.arities) {
        let mut tuples: Vec<Vec<u32>> = rows
            .chunks(usize::from(arity))
            .map(<[u32]>::to_vec)
            .collect();
        tuples.reverse();
        let doubled: Vec<u32> = tuples
            .iter()
            .chain(tuples.iter())
            .flatten()
            .copied()
            .collect();
        *rows = doubled;
    }
    assert_ne!(shuffled.facts, base.facts);
    assert_eq!(
        prepared_plan(&shuffled, program.domain)
            .unwrap()
            .source_id(),
        identity
    );

    // One tuple different is a different source.
    let mut moved = owned(&program);
    let at = moved
        .facts
        .iter()
        .position(|rows| !rows.is_empty())
        .unwrap();
    moved.facts[at][0] ^= 1;
    assert_ne!(
        prepared_plan(&moved, program.domain).unwrap().source_id(),
        identity
    );

    // So is one more value in the domain, although no fact uses it.
    assert_ne!(
        prepared_plan(&base, program.domain + 1)
            .unwrap()
            .source_id(),
        identity
    );

    // The prepared identity is not the wire identity of the same program. The
    // two encodings are domain separated by their own tags, so this is a
    // property of the construction rather than an accident of the fields.
    assert_ne!(
        identity,
        Demand::builder(program).build().unwrap().source_id()
    );
}

/// A minimal prepared source, and the mutations that make it fail. Each
/// mutation is one field, so the error it names is the bound it breaks.
fn minimal() -> Owned {
    Owned {
        names: vec!["edge".to_owned(), "path".to_owned()],
        arities: vec![2, 2],
        inputs: vec![true, false],
        slots: vec![
            vec![Slot::Variable(0), Slot::Variable(1)],
            vec![Slot::Variable(0), Slot::Variable(1)],
        ],
        rules: vec![(vec![(1, 0), (0, 1)], 2)],
        facts: vec![vec![0, 1, 1, 2], Vec::new()],
    }
}

#[test]
fn every_budget_and_every_refusal_is_reachable_and_named() {
    let base = minimal();
    assert!(prepared_plan(&base, 4).is_ok());

    // Domain.
    match prepared_plan(&base, 0).err().unwrap() {
        Error::DatalogBudget(refusal) => {
            assert_eq!(refusal.bound, datalog::BudgetBound::Domain);
            assert_eq!(refusal.object, datalog::BudgetObject::PreparedSource);
            assert_eq!(refusal.limit, Some(1));
            assert_eq!(refusal.observed, 0);
            assert_eq!(refusal.unit, datalog::BudgetUnit::Values);
            assert_eq!(refusal.round, None);
            assert_eq!(refusal.knob, None);
        }
        other => panic!("expected a zero domain refusal, got {other:?}"),
    }
    let relations = base.relations();
    let bodies = base.bodies();
    let rules = base.rules(&bodies);
    let facts = base.facts();
    match Demand::prepared_builder(&PreparedSource {
        domain: 4,
        relations: &relations,
        rules: &rules,
        facts: &facts,
    })
    .max_rows(0)
    .build()
    .err()
    .unwrap()
    {
        Error::DatalogBudget(refusal) => {
            assert_eq!(refusal.bound, datalog::BudgetBound::MaxRows);
            assert_eq!(refusal.object, datalog::BudgetObject::Program);
            assert_eq!(refusal.limit, Some(1));
            assert_eq!(refusal.observed, 0);
            assert_eq!(refusal.unit, datalog::BudgetUnit::Rows);
            assert_eq!(refusal.round, None);
            assert_eq!(refusal.knob, Some(datalog::BudgetKnob::MaxRows));
        }
        other => panic!("expected a zero row bound refusal, got {other:?}"),
    }
    let mut too_wide = base.clone();
    too_wide.arities = vec![3, 3];
    too_wide.slots = vec![
        vec![Slot::Variable(0), Slot::Variable(1), Slot::Variable(2)],
        vec![Slot::Variable(0), Slot::Variable(1), Slot::Variable(2)],
    ];
    too_wide.facts = vec![Vec::new(), Vec::new()];
    match prepared_plan(&too_wide, max_domain_for_arity(3) + 1)
        .err()
        .unwrap()
    {
        Error::DatalogBudget(refusal) => {
            assert_eq!(refusal.bound, datalog::BudgetBound::Domain);
            assert_eq!(refusal.object, datalog::BudgetObject::Relation { index: 0 });
            assert_eq!(refusal.limit, Some(u64::from(max_domain_for_arity(3))));
            assert_eq!(refusal.observed, u64::from(max_domain_for_arity(3) + 1));
            assert_eq!(refusal.unit, datalog::BudgetUnit::Values);
            assert_eq!(refusal.knob, None);
        }
        other => panic!("expected a domain refusal, got {other:?}"),
    }

    // Universe: `domain^arity` far above what a bitmap could address is
    // admitted, and the relation is addressed from its rows instead.
    let mut wide = minimal();
    wide.arities = vec![3, 3];
    wide.slots = vec![
        vec![Slot::Variable(0), Slot::Variable(1), Slot::Variable(2)],
        vec![Slot::Variable(0), Slot::Variable(1), Slot::Variable(2)],
    ];
    wide.facts = vec![Vec::new(), Vec::new()];
    wide.rules = vec![(vec![(1, 0), (0, 1)], 3)];
    let _plan = prepared_plan(&wide, 1 << 15).unwrap();
    #[cfg(feature = "instrument")]
    {
        let membership = _plan.membership_plans();
        assert_eq!(membership[0].universe, 1u64 << 45);
        assert!(!membership[0].bitmap);
    }

    // Arity, both ends.
    let mut nullary = minimal();
    nullary.arities[0] = 0;
    nullary.slots[1] = Vec::new();
    nullary.facts[0] = Vec::new();
    assert!(matches!(
        prepared_plan(&nullary, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut fat = minimal();
    fat.arities[0] = MAX_ARITY as u8 + 1;
    fat.slots[1] = (0..=MAX_ARITY as u8).map(Slot::Variable).collect();
    fat.facts[0] = Vec::new();
    assert!(matches!(
        prepared_plan(&fat, 4).err(),
        Some(Error::DatalogSource(_))
    ));

    // Relation count and rule count.
    let mut many = minimal();
    for i in 0..MAX_RELATIONS {
        many.names.push(format!("r{i}"));
        many.arities.push(1);
        many.inputs.push(true);
        many.facts.push(Vec::new());
    }
    assert!(matches!(
        prepared_plan(&many, 4).err(),
        Some(Error::DatalogBudget(_))
    ));
    let mut loud = minimal();
    for _ in 0..=MAX_RULES {
        loud.rules.push(loud.rules[0].clone());
    }
    assert!(matches!(
        prepared_plan(&loud, 4).err(),
        Some(Error::DatalogBudget(_))
    ));

    // Body length, both ends, read off `MAX_BODY` rather than written down: a
    // body of exactly `MAX_BODY` repeated atoms is admitted and one atom longer
    // is refused.
    let mut empty = minimal();
    empty.rules[0].0.truncate(1);
    assert!(matches!(
        prepared_plan(&empty, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut long = minimal();
    while long.rules[0].0.len() < MAX_BODY + 1 {
        long.rules[0].0.push((0, 1));
    }
    assert!(prepared_plan(&long, 4).is_ok());
    long.rules[0].0.push((0, 1));
    assert!(matches!(
        prepared_plan(&long, 4).err(),
        Some(Error::DatalogSource(_))
    ));

    // Variable count.
    let mut crowded = minimal();
    crowded.rules[0].1 = MAX_VARIABLES as u8 + 1;
    assert!(matches!(
        prepared_plan(&crowded, 4).err(),
        Some(Error::DatalogBudget(_))
    ));

    // A relation index no relation has, a slot count the arity does not match,
    // a constant outside the domain, a variable above the declared count, a
    // declared count no slot reaches, a head variable the body does not bind,
    // a head over an input relation, a duplicate relation name, a name that is
    // not an identifier, a facts list of the wrong length, a tuple that is not
    // a whole number of rows, and a value outside the domain.
    let mut dangling = minimal();
    dangling.rules[0].0[1].0 = 7;
    assert!(matches!(
        prepared_plan(&dangling, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut narrow = minimal();
    narrow.slots[1] = vec![Slot::Variable(0)];
    assert!(matches!(
        prepared_plan(&narrow, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut big = minimal();
    big.slots[1] = vec![Slot::Constant(9), Slot::Variable(0)];
    big.rules[0].1 = 1;
    big.slots[0] = vec![Slot::Variable(0), Slot::Variable(0)];
    assert!(matches!(
        prepared_plan(&big, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut high = minimal();
    high.slots[1] = vec![Slot::Variable(0), Slot::Variable(5)];
    assert!(matches!(
        prepared_plan(&high, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut slack = minimal();
    slack.rules[0].1 = 3;
    assert!(matches!(
        prepared_plan(&slack, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut unbound = minimal();
    unbound.slots[0] = vec![Slot::Variable(0), Slot::Variable(1)];
    unbound.slots[1] = vec![Slot::Variable(0), Slot::Variable(0)];
    unbound.rules[0].1 = 1;
    assert!(matches!(
        prepared_plan(&unbound, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut backwards = minimal();
    backwards.rules[0].0[0].0 = 0;
    assert!(matches!(
        prepared_plan(&backwards, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut twice = minimal();
    twice.names[1] = "edge".to_owned();
    assert!(matches!(
        prepared_plan(&twice, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut odd = minimal();
    odd.names[0] = "1edge".to_owned();
    assert!(matches!(
        prepared_plan(&odd, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut short = minimal();
    short.facts.pop();
    assert!(matches!(
        prepared_plan(&short, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut ragged = minimal();
    ragged.facts[0] = vec![0, 1, 2];
    assert!(matches!(
        prepared_plan(&ragged, 4).err(),
        Some(Error::DatalogSource(_))
    ));
    let mut outside = minimal();
    outside.facts[0] = vec![0, 9];
    assert!(matches!(
        prepared_plan(&outside, 4).err(),
        Some(Error::DatalogSource(_))
    ));

    // The variable numbering must be the canonical one — each variable
    // numbered by first occurrence in body order — so that a rule has one
    // prepared form and therefore one identity. A body that numbers its first
    // variable anything but zero is refused, however consistently it then uses
    // that numbering.
    let mut renumbered = minimal();
    renumbered.slots[1] = vec![Slot::Variable(1), Slot::Variable(0)];
    renumbered.slots[0] = vec![Slot::Variable(1), Slot::Variable(0)];
    assert!(matches!(
        prepared_plan(&renumbered, 4).err(),
        Some(Error::DatalogSource(_))
    ));
}

#[test]
fn a_prepared_source_is_admitted_to_the_same_shape_as_the_wire_source() {
    let program = closure();
    let owned = owned(&program);
    let relations = owned.relations();
    let bodies = owned.bodies();
    let rules = owned.rules(&bodies);
    let facts = owned.facts();
    let prepared = datalog::admit_prepared(&PreparedSource {
        domain: program.domain,
        relations: &relations,
        rules: &rules,
        facts: &facts,
    })
    .unwrap();
    let wire = datalog::admit(&program).unwrap();
    assert_eq!(prepared.domain(), wire.domain());
    assert_eq!(prepared.relations(), wire.relations());
    assert_eq!(prepared.rules(), wire.rules());
    // The fact sets agree as sets; the orders need not, because the wire path
    // keeps program order and the prepared path sorts.
    let tuples = |a: &datalog::Admitted| {
        let mut rows: Vec<(u32, Vec<u32>)> = a
            .facts()
            .iter()
            .map(|f| (f.relation, a.tuple(f).to_vec()))
            .collect();
        rows.sort();
        rows
    };
    assert_eq!(tuples(&prepared), tuples(&wire));
    assert_ne!(prepared.source_id(), wire.source_id());
}

/// A graph program in the wire form whose facts are distinct and listed in
/// ascending tuple order, as the fact files of a generated benchmark are.
fn sorted_graph_program(rules: &str, head: (&str, u8), domain: u32, degree: u32) -> Program {
    let mut facts = Vec::new();
    for x in 0..domain {
        let mut targets: Vec<u32> = (1..=degree)
            .map(|k| (x * 7 + k * 13) % domain)
            .filter(|&y| y != x)
            .collect();
        targets.sort_unstable();
        targets.dedup();
        facts.extend(targets.into_iter().map(|y| Fact {
            relation: "edge".to_owned(),
            tuple: vec![x, y],
            cost: 1,
        }));
    }
    Program {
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
                name: head.0.to_owned(),
                arity: head.1,
                input: false,
            },
        ],
        facts,
        rules: contract::parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    }
}

/// The blast-radius query over a sorted dependency graph: `link` is joined
/// only on its second column and never scanned as a delta, so it is stored in
/// index order. It is the second relation, so its fact-order tuples start
/// past the first relation's in a prepared admission's pool.
fn sorted_blast_program(domain: u32) -> Program {
    let mut program = sorted_graph_program(
        "reach(p) :- seed(p). reach(p) :- edge(p,q), reach(q).",
        ("reach", 1),
        domain,
        3,
    );
    program.relations.insert(
        0,
        Relation {
            name: "seed".to_owned(),
            arity: 1,
            input: true,
        },
    );
    let seeds = [0, domain / 3].map(|value| Fact {
        relation: "seed".to_owned(),
        tuple: vec![value],
        cost: 1,
    });
    program.facts.splice(0..0, seeds);
    program
}

/// When a wire program lists distinct present facts relation by relation in
/// ascending tuple order, its fact numbering is the canonical one prepared
/// admission assigns. The two routes then issue the same derivation and
/// ranked certificates apart from the source identity: the same fact count
/// and the same rule, premises and tuple for every derivation. Triangle rules
/// with and without a dropped body variable cover the first-witness stop;
/// the closure covers recursion, and the blast radius a relation stored in
/// index order.
#[test]
fn sorted_facts_give_both_routes_the_same_certificates_apart_from_the_identity() {
    let programs = [
        sorted_graph_program(
            "tri(x,y) :- edge(x,y), edge(y,z), edge(z,x).",
            ("tri", 2),
            64,
            16,
        ),
        sorted_graph_program(
            "tri3(x,y,z) :- edge(x,y), edge(y,z), edge(z,x).",
            ("tri3", 3),
            64,
            16,
        ),
        sorted_graph_program(
            "path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z).",
            ("path", 2),
            96,
            2,
        ),
        sorted_blast_program(96),
    ];
    for program in programs {
        let wire = Demand::builder(program.clone()).build().unwrap();
        let owned = owned(&program);
        let prepared = prepared_plan(&owned, program.domain).unwrap();
        let mut wire_space = wire.workspace().unwrap();
        let wire_work = wire.evaluate_into(&mut wire_space).unwrap();
        let mut prepared_space = prepared.workspace().unwrap();
        let prepared_work = prepared.evaluate_into(&mut prepared_space).unwrap();
        assert_eq!(wire_work, prepared_work);
        assert!(wire_work.derived > 0);
        // Every relation's rows in the same order, input relations included,
        // whichever order either plan stores them in.
        for relation in 0..program.relations.len() as u32 {
            assert_eq!(
                wire.rows(&wire_space, relation).unwrap(),
                prepared.rows(&prepared_space, relation).unwrap()
            );
        }

        let mut certificate = wire.certificate(&wire_space).unwrap();
        let prepared_certificate = prepared.certificate(&prepared_space).unwrap();
        assert_eq!(certificate.source_id, wire.source_id());
        assert_eq!(prepared_certificate.source_id, prepared.source_id());
        certificate.source_id = prepared.source_id();
        assert_eq!(certificate, prepared_certificate);

        let mut ranked = wire.ranked_certificate(&wire_space).unwrap();
        ranked.source_id = prepared.source_id();
        assert_eq!(
            ranked,
            prepared.ranked_certificate(&prepared_space).unwrap()
        );

        let encoding = prepared.prepared_encoding().unwrap();
        assert_eq!(
            derivation::check(Source::Prepared(&encoding), &prepared_certificate).unwrap(),
            derivation::check(
                Source::Wire(&program),
                &wire.certificate(&wire_space).unwrap()
            )
            .unwrap()
        );
    }
}

/// Preparing a static index must not retain additional full copies of its
/// caller-owned tuples. This counts calling-thread heap bytes, not peak RSS.
#[test]
fn prepared_blast_limits_serial_preparation_peak() {
    let program = sorted_blast_program(32_768);
    let input = owned(&program);
    let tuple_bytes = input.facts.iter().map(Vec::len).sum::<usize>() * std::mem::size_of::<u32>();
    // Allow two tuple-sized allocations for ordered rows and index row IDs,
    // eight bytes per domain value for index starts, and 128 KiB for metadata
    // and small relations. The caller's fact buffers precede this scope.
    let budget = 2 * tuple_bytes + program.domain as usize * 8 + 128 * 1024;
    let (plan, peak) =
        crate::allocation_counter::peak_bytes(|| prepared_plan(&input, program.domain).unwrap());
    assert_eq!(plan.source(), &SourceForm::Prepared);
    assert!(
        peak <= budget,
        "preparation peak {peak} exceeds {budget} bytes"
    );
}

/// A built plan retains the checked source even after the caller changes and
/// releases the buffers that were passed to the prepared constructor.
#[test]
fn a_prepared_plan_outlives_its_input_for_both_proof_modes() {
    let program = sorted_blast_program(96);
    let original = owned(&program);
    let baseline = prepared_plan(&original, program.domain).unwrap();
    let expected_source = baseline.prepared_encoding().unwrap();
    let mut baseline_space = baseline.workspace().unwrap();
    let expected_work = baseline.evaluate_into(&mut baseline_space).unwrap();
    let expected_certificate = baseline.certificate(&baseline_space).unwrap();
    let expected_ranked = baseline.ranked_certificate(&baseline_space).unwrap();
    let expected_certificate_bytes = serde_json::to_vec(&expected_certificate).unwrap();
    let expected_ranked_bytes = serde_json::to_vec(&expected_ranked).unwrap();
    let expected_blocks = baseline.ranked_round_blocks(&baseline_space).unwrap();

    for proof_preparation in [false, true] {
        let plan = {
            let mut input = original.clone();
            let relations = input.relations();
            let bodies = input.bodies();
            let rules = input.rules(&bodies);
            let facts = input.facts();
            let source = PreparedSource {
                domain: program.domain,
                relations: &relations,
                rules: &rules,
                facts: &facts,
            };
            let builder = Demand::prepared_builder(&source);
            let builder = if proof_preparation {
                builder.prepare_proofs()
            } else {
                builder
            };
            let plan = builder.build().unwrap();
            for rows in &mut input.facts {
                rows.fill(u32::MAX);
            }
            plan
        };
        let source = plan.prepared_encoding().unwrap();
        assert_eq!(source, expected_source);
        assert_eq!(plan.source_id(), baseline.source_id());
        let mut workspace = plan.workspace().unwrap();
        assert_eq!(plan.evaluate_into(&mut workspace).unwrap(), expected_work);
        let certificate = plan.certificate(&workspace).unwrap();
        let ranked_certificate = plan.ranked_certificate(&workspace).unwrap();
        assert_eq!(
            serde_json::to_vec(&certificate).unwrap(),
            expected_certificate_bytes
        );
        assert_eq!(
            serde_json::to_vec(&ranked_certificate).unwrap(),
            expected_ranked_bytes
        );
        let checked = derivation::check(Source::Prepared(&source), &certificate).unwrap();
        assert_eq!(plan.verify(&certificate).unwrap(), checked);
        assert_eq!(plan.verify_ranked(&ranked_certificate).unwrap(), checked);
        assert_eq!(
            plan.ranked_round_blocks(&workspace).unwrap(),
            expected_blocks
        );
        assert_eq!(
            ranked::check(Source::Prepared(&source), &ranked_certificate).unwrap(),
            checked
        );
    }
}

#[test]
fn a_fact_on_a_derived_relation_is_admitted_on_both_paths() {
    // The wire path admits a fact on any declared relation, derived ones
    // included, and so does the prepared path. A source that seeds a derived
    // relation with a certified closure from an earlier layer is exactly this
    // shape, so it is the one that matters to the caller this constructor was
    // written for.
    let program = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 4,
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
        facts: vec![
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![0, 1],
                cost: 1,
            },
            Fact {
                relation: "path".to_owned(),
                tuple: vec![2, 3],
                cost: 1,
            },
        ],
        rules: contract::parse_rules("path(x,y) :- edge(x,y).").unwrap(),
        symmetries: Vec::new(),
    };
    let arities = [2u8, 2];
    let wire = Demand::builder(program.clone()).build().unwrap();
    let owned = owned(&program);
    let prepared = prepared_plan(&owned, program.domain).unwrap();
    assert_eq!(rows_of(&wire, 2, &arities), rows_of(&prepared, 2, &arities));
    let mut space = prepared.workspace().unwrap();
    prepared.evaluate_into(&mut space).unwrap();
    prepared
        .verify(&prepared.certificate(&space).unwrap())
        .unwrap();
}

#[test]
fn a_rule_head_over_an_input_relation_is_refused_on_both_paths() {
    let mut program = closure();
    program.rules = contract::parse_rules("edge(x,y) :- path(x,y).").unwrap();
    assert!(matches!(
        Demand::builder(program.clone()).build().err(),
        Some(Error::DatalogSource(_))
    ));
    let owned = owned(&program);
    assert!(matches!(
        prepared_plan(&owned, program.domain).err(),
        Some(Error::DatalogSource(_))
    ));
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The source identities of both routes and a digest of every certificate
/// both routes emit, for the three fixture programs, against recorded values.
/// The prepared rows' certificate digests are also the evaluator's
/// certificates that `crates/verify/tests/prepared_source.rs` requires its
/// reference producer to differ from.
#[test]
fn the_identities_and_certificates_of_both_routes_are_pinned() {
    let mut seen = Vec::new();
    for program in [closure(), same_generation(), mutual_recursion()] {
        let wire = Demand::builder(program.clone()).build().unwrap();
        let owned = owned(&program);
        let prepared = prepared_plan(&owned, program.domain).unwrap();
        for plan in [&wire, &prepared] {
            let mut workspace = plan.workspace().unwrap();
            plan.evaluate_into(&mut workspace).unwrap();
            let derivation = serde_json::to_vec(&plan.certificate(&workspace).unwrap()).unwrap();
            let ranked = serde_json::to_vec(&plan.ranked_certificate(&workspace).unwrap()).unwrap();
            seen.push([
                hex(&plan.source_id()),
                hex(&contract::identity_of(&derivation)),
                hex(&contract::identity_of(&ranked)),
            ]);
        }
    }
    // Per plan: the source identity, then the digest of its derivation
    // certificate and of its ranked certificate, each `identity_of` over the
    // certificate's JSON. The rows are the closure's wire and prepared plans,
    // then the same generation's, then the mutual recursion's. The wire rows
    // are programs under the Datalog schema, whose identity is tagged with it.
    let recorded = [
        [
            "49e1436e1bfadd223f16ad679ec0825b8eb15354121f3f0b46d8606da60c5912",
            "de1edb060ed924b8a3459cc4a057a6a211ae8324f5b9973c19b07333ba4590f5",
            "01516b565abdd3c68d5d046b1d9c655af9ea9d23954d3153508dd6e2aea20227",
        ],
        [
            "7f987bdd2981d40cbdd1c91bd178a2f60c4749ed6893770a867150bfbebb6082",
            "5360dca7bb92cab93b1ce08e2917eca1660c8f7965d8e76e131865aedcd541b6",
            "e34e608216ed6b55660dd7a64a23cc0f0b1d1876475f36f873cc08cec24c1767",
        ],
        [
            "d22e47195a8bf85c11515f862e36b84a16adc81b3d52a4bd3da67f0ac21979ce",
            "2e62780e5f4f769a3bf27bef5bbc3b3af8f86e85613129b058c5d6be0df4a704",
            "f5c2e559727611bc481edefbc45a826cab691f3955b5f960ef16ebea00a4f687",
        ],
        [
            "0e333c4144dabdd3d79b1ec7cf65e042ea89d639a425606a12dabaa32e93d2f2",
            "45356bc3b92b2834ddcad94414e8451a43fe9345cd26a4d21c3c7d047827903e",
            "97d921fcbd4041036621ccb2df2db031a2b4d5b4c18f57a33ed2dc741a105660",
        ],
        [
            "58fe0d6d3c10f809b908309f433fb2775dfc06a40daf6896b99e47169cb42b60",
            "13b245906e85f84477334c13f16da3be3720d1c48525f51116063e62b6995495",
            "eb240022309413e55859f9dfd02396b4b37a8e08704847699c231a3e44665a6c",
        ],
        [
            "c49a237ec5958c1b5eafa83339c10ebef46722f821403055ab14c0d20dd1f9be",
            "935469a0048ac0d21394ddef552724ee6f18b027ac5c75241d761582054680f3",
            "00258c122ab44ebb52a514bcfdcb928ca2d26d79115315b74685187cfcf99512",
        ],
    ];
    assert_eq!(seen, recorded.map(|row| row.map(str::to_owned)));
    // The wire source identities these programs had under the grounded
    // schema, when both admissions shared it. No wire plan binds to them now.
    let grounded = [
        "f22e59189298314eca1c0c3174b503a7d3cac3f7583cd431cb3dc4279a1c3aa4",
        "691a34782de3f9f2bb289dc727f7be0842106099da2645267e3faf90728a50f8",
        "15cd155897d594eca2fb3432019da22f8d68a564fe824622a0a32d4dc8fc7b66",
    ];
    for (program, old) in [closure(), same_generation(), mutual_recursion()]
        .iter()
        .zip(grounded)
    {
        let mut shared = program.clone();
        shared.schema = contract::SCHEMA.to_owned();
        let encoded = contract::encode_source(&shared).unwrap();
        assert_eq!(hex(&contract::identity_of(&encoded)), old);
        assert_ne!(
            hex(&Demand::builder(program.clone())
                .build()
                .unwrap()
                .source_id()),
            old
        );
        assert_eq!(Demand::builder(shared).build().err(), Some(Error::Schema));
    }
}

/// One fixture's certificates from one plan, and the source form a checker
/// re-admits: the program for a wire plan, the encoding for a prepared one.
struct Emitted {
    derivation: DerivationCertificate,
    ranked: RankedCertificate,
    encoding: Option<Vec<u8>>,
    program: Program,
}

impl Emitted {
    fn of(plan: &Demand, program: &Program) -> Self {
        let mut workspace = plan.workspace().unwrap();
        plan.evaluate_into(&mut workspace).unwrap();
        let encoding = match plan.source() {
            SourceForm::Wire(_) => None,
            SourceForm::Prepared => Some(plan.prepared_encoding().unwrap()),
        };
        Self {
            derivation: plan.certificate(&workspace).unwrap(),
            ranked: plan.ranked_certificate(&workspace).unwrap(),
            encoding,
            program: program.clone(),
        }
    }
    fn source(&self) -> Source<'_> {
        match &self.encoding {
            None => Source::Wire(&self.program),
            Some(bytes) => Source::Prepared(bytes),
        }
    }
}

/// Every fixture's certificates from its wire plan and its prepared plan.
fn emitted() -> Vec<Emitted> {
    let mut out = Vec::new();
    for program in [closure(), same_generation(), mutual_recursion()] {
        let wire = Demand::builder(program.clone()).build().unwrap();
        out.push(Emitted::of(&wire, &program));
        let prepared = prepared_plan(&owned(&program), program.domain).unwrap();
        out.push(Emitted::of(&prepared, &program));
    }
    out
}

/// A change to one field of a stored record.
type Mutation = fn(&mut VerificationRecord);

fn tagged_digest(schema: &str, json: &[u8]) -> [u8; 32] {
    let mut bytes = schema.as_bytes().to_vec();
    bytes.push(0);
    bytes.extend_from_slice(json);
    Sha256::digest(&bytes).into()
}

/// The checker issues a record for both certificate families through both
/// doors, and every field is what it attests: the door, the identity its own
/// admission computed, the certificate by schema and digest, and the identities
/// of this build's contract and checker packages.
#[test]
fn a_successful_recorded_check_issues_the_record_it_attests() {
    for emitted in emitted() {
        let source = emitted.source();
        let derivation =
            derivation::check_recorded(source, &emitted.derivation, DIRECT_LIMIT).unwrap();
        let ranked = ranked::check_recorded(source, &emitted.ranked, DIRECT_LIMIT).unwrap();
        // The recorded entries return what the unrecorded ones return.
        let expected = match source {
            Source::Wire(program) => derivation::check(Source::Wire(program), &emitted.derivation),
            Source::Prepared(bytes) => {
                derivation::check(Source::Prepared(bytes), &emitted.derivation)
            }
        };
        assert_eq!(derivation.relations(), &expected.unwrap());
        for (verified, schema, json) in [
            (
                &derivation,
                DERIVATION_SCHEMA,
                serde_json::to_vec(&emitted.derivation).unwrap(),
            ),
            (
                &ranked,
                RANKED_SCHEMA,
                serde_json::to_vec(&emitted.ranked).unwrap(),
            ),
        ] {
            let record = verified.record();
            assert_eq!(record.schema, RECORD_SCHEMA);
            assert_eq!(record.source_schema, source.schema());
            assert_eq!(record.source_id, emitted.derivation.source_id);
            assert_eq!(record.certificate_schema, schema);
            assert_eq!(record.certificate, tagged_digest(schema, &json));
            assert_eq!(record.contract, ergodis_contract::implementation_identity());
            assert_eq!(record.checker, ergodis_verify::implementation_identity());
        }
        assert_eq!(
            derivation.record().certificate,
            datalog_record::derivation_digest(&emitted.derivation)
        );
        assert_eq!(
            ranked.record().certificate,
            datalog_record::ranked_digest(&emitted.ranked)
        );
        // The two families' records of one source agree on the source and the
        // build and differ in the certificate.
        let (d, r) = (derivation.record(), ranked.record());
        assert_eq!(
            (&d.source_schema, d.source_id, d.contract, d.checker),
            (&r.source_schema, r.source_id, r.contract, r.checker)
        );
        assert_ne!(d.certificate_schema, r.certificate_schema);
        assert_ne!(d.certificate, r.certificate);
    }
}

/// A refused certificate issues no record, and a certificate of one regime is
/// refused through the other door.
#[test]
fn a_refused_check_issues_no_record() {
    let all = emitted();
    for emitted in &all {
        let mut forged = emitted.derivation.clone();
        forged.source_id[0] ^= 1;
        assert_eq!(
            derivation::check_recorded(emitted.source(), &forged, DIRECT_LIMIT).err(),
            Some(DerivationRejection::Binding)
        );
        let mut forged = emitted.ranked.clone();
        forged.relations.pop();
        assert_eq!(
            ranked::check_recorded(emitted.source(), &forged, DIRECT_LIMIT).err(),
            Some(RankedRejection::Binding)
        );
    }
    // Each fixture's wire and prepared emissions are adjacent.
    for pair in all.chunks(2) {
        let (wire, prepared) = (&pair[0], &pair[1]);
        assert!(
            derivation::check_recorded(wire.source(), &prepared.derivation, DIRECT_LIMIT).is_err()
        );
        assert!(ranked::check_recorded(prepared.source(), &wire.ranked, DIRECT_LIMIT).is_err());
    }
}

/// A stored record replays when it is the record this build issues; each
/// single-field change is refused naming that field; a record of another
/// schema is refused before any checking; and a certificate that no longer
/// checks is a rejection, not a record mismatch.
#[test]
fn a_stored_record_replays_only_as_issued() {
    for emitted in emitted() {
        let source = emitted.source();
        let issued = derivation::check_recorded(source, &emitted.derivation, DIRECT_LIMIT)
            .unwrap()
            .record()
            .clone();
        let stored = serde_json::to_vec(&issued).unwrap();
        let decoded = decode_verification_record(&stored).unwrap();
        assert_eq!(decoded, issued);
        let replayed =
            replay_derivation(source, &emitted.derivation, &decoded, DIRECT_LIMIT).unwrap();
        assert_eq!(replayed.record(), &issued);

        let mutations: [(RecordField, Mutation); 7] = [
            (RecordField::Schema, |r| {
                r.schema = "finite-boolean-datalog-verification.v2".into()
            }),
            (RecordField::SourceSchema, |r| {
                r.source_schema = if r.source_schema == DATALOG_SCHEMA {
                    datalog::PREPARED_SCHEMA.into()
                } else {
                    DATALOG_SCHEMA.into()
                }
            }),
            (RecordField::SourceId, |r| r.source_id[31] ^= 1),
            (RecordField::CertificateSchema, |r| {
                r.certificate_schema = RANKED_SCHEMA.into()
            }),
            (RecordField::Certificate, |r| r.certificate[0] ^= 1),
            (RecordField::Contract, |r| r.contract[0] ^= 1),
            (RecordField::Checker, |r| r.checker[0] ^= 1),
        ];
        for (field, mutate) in mutations {
            let mut forged = issued.clone();
            mutate(&mut forged);
            assert_eq!(
                replay_derivation(source, &emitted.derivation, &forged, DIRECT_LIMIT).err(),
                Some(ReplayError::Record(field)),
                "{field:?}"
            );
        }
        // Unknown and malformed record schemas, with a certificate that would
        // not even check: the record schema is refused first.
        let mut broken = emitted.derivation.clone();
        broken.rules.clear();
        for schema in [
            "",
            "finite-boolean-datalog-verification",
            "v1",
            RANKED_SCHEMA,
        ] {
            let mut forged = issued.clone();
            forged.schema = schema.into();
            assert_eq!(
                replay_derivation(source, &broken, &forged, DIRECT_LIMIT).err(),
                Some(ReplayError::Record(RecordField::Schema)),
                "{schema:?}"
            );
        }
        assert!(matches!(
            replay_derivation(source, &broken, &issued, DIRECT_LIMIT),
            Err(ReplayError::Rejected(Error::Derivation(_)))
        ));

        // A different ranked certificate of the same source that also checks:
        // every rank doubled keeps every premise below its conclusion. The
        // stored record names the original, so it is a certificate mismatch.
        let ranked = ranked::check_recorded(source, &emitted.ranked, DIRECT_LIMIT)
            .unwrap()
            .record()
            .clone();
        replay_ranked(source, &emitted.ranked, &ranked, DIRECT_LIMIT).unwrap();
        let mut doubled = emitted.ranked.clone();
        for relation in &mut doubled.relations {
            for rank in &mut relation.ranks {
                *rank *= 2;
            }
        }
        if doubled != emitted.ranked {
            ranked::check_recorded(source, &doubled, DIRECT_LIMIT).unwrap();
            assert_eq!(
                replay_ranked(source, &doubled, &ranked, DIRECT_LIMIT).err(),
                Some(ReplayError::Record(RecordField::Certificate))
            );
        }
        // A derivation record does not replay as a ranked one.
        assert_eq!(
            replay_ranked(source, &emitted.ranked, &issued, DIRECT_LIMIT).err(),
            Some(ReplayError::Record(RecordField::CertificateSchema))
        );
    }
}

/// Stored records and certificates are decoded strictly: a record with a field
/// its schema does not define, bytes that are not a record, and input above the
/// bound are refused, and a certificate that carries a checker claim is not a
/// certificate.
#[test]
fn records_and_certificates_decode_strictly() {
    let emitted = &emitted()[0];
    let issued = derivation::check_recorded(emitted.source(), &emitted.derivation, DIRECT_LIMIT)
        .unwrap()
        .record()
        .clone();
    let mut value = serde_json::to_value(&issued).unwrap();
    value["verified_by"] = serde_json::json!("anyone");
    assert_eq!(
        decode_verification_record(&serde_json::to_vec(&value).unwrap()).err(),
        Some(Error::Source)
    );
    assert_eq!(
        decode_verification_record(b"not a record").err(),
        Some(Error::Source)
    );
    let mut oversized = serde_json::to_vec(&issued).unwrap();
    oversized.resize(contract::MAX_BYTES + 1, b' ');
    assert_eq!(
        decode_verification_record(&oversized).err(),
        Some(Error::Budget)
    );
    let mut certificate = serde_json::to_value(&emitted.derivation).unwrap();
    certificate["checker"] = serde_json::to_value(issued.checker).unwrap();
    assert_eq!(
        decode_derivation_certificate(&serde_json::to_vec(&certificate).unwrap()).err(),
        Some(Error::Source)
    );
}
