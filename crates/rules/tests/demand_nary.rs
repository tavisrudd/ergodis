//! Bodies of three and four atoms in the demand-driven evaluator, against a
//! naive oracle that shares nothing with it.
//!
//! The oracle below enumerates every assignment of a rule's variables over the
//! finite domain and tests each body atom for membership, iterating whole
//! passes until one adds nothing. It has no index, no delta, no join order, no
//! addressing policy and no body-length bound: it reads the wire `Program`
//! directly and holds each relation as a `BTreeSet`. So an agreement is
//! evidence about the evaluator rather than about one implementation compared
//! with itself, and in particular it is evidence about the **semi-naive
//! decomposition**, which is the part of an n-ary body that can silently derive
//! too little.
//!
//! Beside that, every program is also run through its **hand-binarized
//! equivalent** — the chain of two-atom rules through auxiliary relations that
//! the Rel lowering would build — and the two must agree on every relation the
//! source named. That is the core-level form of the differential the private
//! workspace runs over generated Rel sources.

use ergodis_contract::datalog::{self, Slot, DATALOG_SCHEMA};
use ergodis_contract::derivation::{premise_stride, Rejection};
use ergodis_contract::rule_contract::{self as contract, Fact, Program, Relation, Term};
use ergodis_rules::demand::{Policy, MAX_ROWS};
use ergodis_rules::Demand;
use ergodis_verify::datalog_record::Source as CheckSource;
use ergodis_verify::{derivation, ranked};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(feature = "instrument")]
const POLICIES: [Policy; 5] = [
    Policy::Auto,
    Policy::Direct,
    Policy::Sparse,
    Policy::SparseIndexes,
    Policy::SparseMembership,
];

#[cfg(not(feature = "instrument"))]
const POLICIES: [Policy; 1] = [Policy::Auto];

/// The naive least fixed point: every assignment of every rule's variables over
/// the domain, tested atom by atom, iterated to saturation.
fn naive(program: &Program) -> BTreeMap<String, BTreeSet<Vec<u32>>> {
    let mut relations: BTreeMap<String, BTreeSet<Vec<u32>>> = program
        .relations
        .iter()
        .map(|relation| (relation.name.clone(), BTreeSet::new()))
        .collect();
    for fact in &program.facts {
        if fact.cost != 0 {
            relations
                .get_mut(&fact.relation)
                .expect("declared relation")
                .insert(fact.tuple.clone());
        }
    }
    loop {
        let mut added = false;
        for rule in &program.rules {
            // The rule's distinct variables, in first-occurrence order.
            let mut names: Vec<&str> = Vec::new();
            for atom in rule.body.iter().chain(std::iter::once(&rule.head)) {
                for term in &atom.terms {
                    if let Term::Variable(name) = term {
                        if !names.contains(&name.as_str()) {
                            names.push(name);
                        }
                    }
                }
            }
            let domain = program.domain as usize;
            let total = domain.pow(names.len() as u32);
            let ground = |atom: &contract::Atom, assignment: &[u32]| -> Vec<u32> {
                atom.terms
                    .iter()
                    .map(|term| match term {
                        Term::Constant(value) => *value,
                        Term::Variable(name) => {
                            assignment[names.iter().position(|held| held == name).unwrap()]
                        }
                    })
                    .collect()
            };
            for index in 0..total {
                let mut remainder = index;
                let mut assignment = vec![0u32; names.len()];
                for slot in assignment.iter_mut() {
                    *slot = (remainder % domain) as u32;
                    remainder /= domain;
                }
                if !rule
                    .body
                    .iter()
                    .all(|atom| relations[&atom.relation].contains(&ground(atom, &assignment)))
                {
                    continue;
                }
                let head = ground(&rule.head, &assignment);
                if relations
                    .get_mut(&rule.head.relation)
                    .expect("declared head")
                    .insert(head)
                {
                    added = true;
                }
            }
        }
        if !added {
            return relations;
        }
    }
}

/// The evaluator's closure of every declared relation, by name.
fn evaluated(program: &Program, policy: Policy) -> BTreeMap<String, BTreeSet<Vec<u32>>> {
    let plan = Demand::builder(program.clone())
        .max_rows(MAX_ROWS)
        .policy(policy)
        .build()
        .expect("plan");
    let mut workspace = plan.workspace().expect("workspace");
    plan.evaluate_into(&mut workspace).expect("evaluation");
    // Both independent checkers, on the certificates this evaluation produced.
    let certificate = plan.certificate(&workspace).expect("certificate");
    let replay =
        derivation::check(CheckSource::Wire(program), &certificate).expect("derivation checker");
    let ranked_certificate = plan.ranked_certificate(&workspace).expect("ranked");
    let ranked_replay =
        ranked::check(CheckSource::Wire(program), &ranked_certificate).expect("ranked checker");
    let mut out = BTreeMap::new();
    for (index, relation) in program.relations.iter().enumerate() {
        let arity = usize::from(relation.arity);
        let rows = plan
            .rows(&workspace, index as u32)
            .expect("rows")
            .chunks(arity)
            .map(<[u32]>::to_vec)
            .collect::<BTreeSet<Vec<u32>>>();
        // Every checker's replay must hold the same tuple set, not merely the
        // same count.
        for replayed in [&replay[index], &ranked_replay[index]] {
            let held: BTreeSet<Vec<u32>> = replayed.chunks(arity).map(<[u32]>::to_vec).collect();
            assert_eq!(held, rows, "{} replay", relation.name);
        }
        out.insert(relation.name.clone(), rows);
    }
    out
}

fn relation(name: &str, arity: u8, input: bool) -> Relation {
    Relation {
        name: name.to_owned(),
        arity,
        input,
    }
}

fn facts(name: &str, tuples: &[&[u32]]) -> Vec<Fact> {
    tuples
        .iter()
        .map(|tuple| Fact {
            relation: name.to_owned(),
            tuple: tuple.to_vec(),
            cost: 1,
        })
        .collect()
}

/// A deterministic digraph over `domain` nodes: `x -> (x * 3 + 1) % domain` and
/// `x -> (x * x + 2) % domain`, which has triangles, multi-hop paths and a few
/// self-loops without needing a random stream.
fn edges(domain: u32) -> Vec<Vec<u32>> {
    (0..domain)
        .flat_map(|x| [vec![x, (x * 3 + 1) % domain], vec![x, (x * x + 2) % domain]])
        .collect()
}

fn digraph(domain: u32, relations: Vec<Relation>, rules: &str) -> Program {
    let rows = edges(domain);
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations,
        facts: facts(
            "edge",
            &rows.iter().map(Vec::as_slice).collect::<Vec<&[u32]>>(),
        ),
        rules: contract::parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    }
}

/// The corpus: `(name, the n-ary program, the hand-binarized equivalent, the
/// relations the two must agree on)`.
///
/// Each binarized twin is the chain of two-atom rules through auxiliary
/// relations that the Rel lowering's binarization builds for the same body, with
/// the auxiliary carrying exactly the variables the rest of the chain and the
/// head still need. Every auxiliary is named `aux…` and is not in the agreement
/// list, because the source did not name it.
// Each case is a readable block of its own, so the corpus is appended rather
// than written as one `vec!`.
#[allow(clippy::vec_init_then_push)]
fn corpus() -> Vec<(&'static str, Program, Program, Vec<&'static str>)> {
    let binary = |name: &str, input: bool| relation(name, 2, input);
    let mut out = Vec::new();
    // Triangle: the intermediate carries all three variables and the result is
    // the handful of edges that close one, so the intermediate dominates.
    out.push((
        "triangle",
        digraph(
            12,
            vec![binary("edge", true), binary("tri", false)],
            "tri(x,y) :- edge(x,y), edge(y,z), edge(z,x).",
        ),
        digraph(
            12,
            vec![
                binary("edge", true),
                binary("tri", false),
                relation("aux", 3, false),
            ],
            "aux(x,y,z) :- edge(x,y), edge(y,z). tri(x,y) :- aux(x,y,z), edge(z,x).",
        ),
        vec!["edge", "tri"],
    ));

    // Path of three: the intermediate is the two-hop relation.
    out.push((
        "path3",
        digraph(
            12,
            vec![binary("edge", true), binary("p3", false)],
            "p3(x,w) :- edge(x,y), edge(y,z), edge(z,w).",
        ),
        digraph(
            12,
            vec![
                binary("edge", true),
                binary("p3", false),
                binary("aux", false),
            ],
            "aux(x,z) :- edge(x,y), edge(y,z). p3(x,w) :- aux(x,z), edge(z,w).",
        ),
        vec!["edge", "p3"],
    ));

    // Path of four: two auxiliaries in the binarized twin.
    out.push((
        "path4",
        digraph(
            8,
            vec![binary("edge", true), binary("p4", false)],
            "p4(x,v) :- edge(x,y), edge(y,z), edge(z,w), edge(w,v).",
        ),
        digraph(
            8,
            vec![
                binary("edge", true),
                binary("p4", false),
                binary("aux", false),
                binary("aux2", false),
            ],
            "aux(x,z) :- edge(x,y), edge(y,z). aux2(x,w) :- aux(x,z), edge(z,w). \
             p4(x,v) :- aux2(x,w), edge(w,v).",
        ),
        vec!["edge", "p4"],
    ));

    // A recursive n-ary body: the delta atom is a relation that grows, at every
    // one of the three positions, so all three semi-naive steps run and two of
    // them have a link that must see only the rows older than the delta.
    out.push((
        "recursive",
        digraph(
            10,
            vec![
                binary("edge", true),
                binary("path", false),
                binary("wide", false),
            ],
            "path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z). \
             wide(x,w) :- path(x,y), path(y,z), path(z,w).",
        ),
        digraph(
            10,
            vec![
                binary("edge", true),
                binary("path", false),
                binary("wide", false),
                binary("aux", false),
            ],
            "path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z). \
             aux(x,z) :- path(x,y), path(y,z). wide(x,w) :- aux(x,z), path(z,w).",
        ),
        vec!["edge", "path", "wide"],
    ));

    // A three-atom body whose second link is fully bound, so it is a membership
    // probe and not a bucket walk, with a constant in a key column and a
    // repeated variable inside one atom.
    out.push((
        "constants",
        digraph(
            9,
            vec![binary("edge", true), binary("hit", false)],
            "hit(x,y) :- edge(x,y), edge(y,2), edge(x,x).",
        ),
        digraph(
            9,
            vec![
                binary("edge", true),
                binary("hit", false),
                binary("aux", false),
            ],
            "aux(x,y) :- edge(x,y), edge(y,2). hit(x,y) :- aux(x,y), edge(x,x).",
        ),
        vec!["edge", "hit"],
    ));

    // A four-atom body over a ternary relation, which is where the arity of an
    // auxiliary and the variable budget both bite.
    let ternary = |domain: u32, relations: Vec<Relation>, rules: &str| {
        let rows: Vec<Vec<u32>> = (0..domain)
            .flat_map(|x| (0..domain).map(move |y| vec![x, y, (x + y) % domain]))
            .collect();
        Program {
            schema: DATALOG_SCHEMA.to_owned(),
            semiring: "boolean".to_owned(),
            stability: 0,
            domain,
            relations,
            facts: facts(
                "edge",
                &rows.iter().map(Vec::as_slice).collect::<Vec<&[u32]>>(),
            ),
            rules: contract::parse_rules(rules).unwrap(),
            symmetries: Vec::new(),
        }
    };
    out.push((
        "ternary",
        ternary(
            5,
            vec![relation("edge", 3, true), binary("sum", false)],
            "sum(a,d) :- edge(a,b,c), edge(b,c,d), edge(c,d,a), edge(d,a,b).",
        ),
        ternary(
            5,
            vec![
                relation("edge", 3, true),
                binary("sum", false),
                relation("aux", 4, false),
                relation("aux2", 3, false),
            ],
            "aux(a,b,c,d) :- edge(a,b,c), edge(b,c,d). \
             aux2(a,b,d) :- aux(a,b,c,d), edge(c,d,a). \
             sum(a,d) :- aux2(a,b,d), edge(d,a,b).",
        ),
        vec!["edge", "sum"],
    ));

    // A body whose written order is not the order the plan joins it in: at the
    // first delta position the third atom is the only one with a bound key
    // column, so the plan places it second and the second atom last. Every
    // other case in this corpus happens to have link order equal to body order,
    // which is why this one exists: it is the only case that discriminates a
    // witness written by link order from a witness written by body position.
    out.push((
        "reordered",
        digraph(
            10,
            vec![binary("edge", true), binary("q", false)],
            "q(x,w) :- edge(z,w), edge(x,y), edge(y,z).",
        ),
        digraph(
            10,
            vec![
                binary("edge", true),
                binary("q", false),
                binary("aux", false),
            ],
            "aux(x,z) :- edge(x,y), edge(y,z). q(x,w) :- aux(x,z), edge(z,w).",
        ),
        vec!["edge", "q"],
    ));

    // A one-atom rule beside a four-atom one over the same head, which is what
    // makes a relation's premise column wider than any single rule needs.
    out.push((
        "mixed",
        digraph(
            10,
            vec![binary("edge", true), binary("reach", false)],
            "reach(x,y) :- edge(x,y). \
             reach(x,v) :- edge(x,y), edge(y,z), edge(z,w), edge(w,v).",
        ),
        digraph(
            10,
            vec![
                binary("edge", true),
                binary("reach", false),
                binary("aux", false),
                binary("aux2", false),
            ],
            "reach(x,y) :- edge(x,y). aux(x,z) :- edge(x,y), edge(y,z). \
             aux2(x,w) :- aux(x,z), edge(z,w). reach(x,v) :- aux2(x,w), edge(w,v).",
        ),
        vec!["edge", "reach"],
    ));

    // Recursive, with an existential last atom: the steps whose delta is `hop`
    // or the middle `edge` bind the last head variable one level above the
    // deepest, so the kernel returns to that level after each witness.
    out.push((
        "hop",
        digraph(
            12,
            vec![binary("edge", true), binary("hop", false)],
            "hop(x,y) :- edge(x,y). hop(x,z) :- hop(x,y), edge(y,z), edge(z,w).",
        ),
        digraph(
            12,
            vec![
                binary("edge", true),
                binary("hop", false),
                binary("aux", false),
            ],
            "hop(x,y) :- edge(x,y). aux(x,z) :- hop(x,y), edge(y,z). \
             hop(x,z) :- aux(x,z), edge(z,w).",
        ),
        vec!["edge", "hop"],
    ));

    // A four-cycle through each edge: two existential variables, so every
    // step stops at the next delta row after its first witness.
    out.push((
        "cycle4",
        digraph(
            12,
            vec![binary("edge", true), binary("c4", false)],
            "c4(x,y) :- edge(x,y), edge(y,z), edge(z,w), edge(w,x).",
        ),
        digraph(
            12,
            vec![
                binary("edge", true),
                binary("c4", false),
                relation("aux", 3, false),
                relation("aux2", 3, false),
            ],
            "aux(x,y,z) :- edge(x,y), edge(y,z). aux2(x,y,w) :- aux(x,y,z), edge(z,w). \
             c4(x,y) :- aux2(x,y,w), edge(w,x).",
        ),
        vec!["edge", "c4"],
    ));
    out
}

/// Every corpus program's closure equals the naive oracle's, under every
/// addressing policy, with both checkers accepting and both replays holding the
/// same tuple sets.
#[test]
fn every_n_ary_body_agrees_with_the_naive_oracle_under_every_policy() {
    for (name, program, _, _) in corpus() {
        let expected = naive(&program);
        for relation in &program.relations {
            // The oracle must have something to say about each derived
            // relation, or the case is vacuous.
            if !relation.input {
                assert!(
                    !expected[&relation.name].is_empty(),
                    "{name}: {} is empty in the oracle, so the case proves nothing",
                    relation.name
                );
            }
        }
        for policy in POLICIES {
            let actual = evaluated(&program, policy);
            for relation in &program.relations {
                assert_eq!(
                    actual[&relation.name], expected[&relation.name],
                    "{name} {policy:?} {}",
                    relation.name
                );
            }
        }
    }
}

/// The n-ary body and its hand-binarized equivalent agree on every relation the
/// source named, and the binarized twin derives strictly more tuples.
#[test]
fn the_n_ary_body_and_its_binarized_equivalent_agree() {
    for (name, program, binarized, visible) in corpus() {
        let direct = evaluated(&program, Policy::Auto);
        let chained = evaluated(&binarized, Policy::Auto);
        for &relation in &visible {
            assert_eq!(
                direct[relation], chained[relation],
                "{name}: {relation} differs between the two body policies"
            );
        }
        // The auxiliaries are the work the n-ary body does not do, so the
        // binarized twin must derive more. A case where it does not would mean
        // the binarization in this file is not the one the lowering builds.
        let plan = Demand::builder(program.clone()).build().unwrap();
        let mut workspace = plan.workspace().unwrap();
        let nary = plan.evaluate_into(&mut workspace).unwrap();
        let chain_plan = Demand::builder(binarized.clone()).build().unwrap();
        let mut chain_workspace = chain_plan.workspace().unwrap();
        let chain = chain_plan.evaluate_into(&mut chain_workspace).unwrap();
        assert!(
            chain.derived > nary.derived,
            "{name}: binarized derived {} against n-ary {}",
            chain.derived,
            nary.derived
        );
    }
}

/// Evaluating an n-ary program repeatedly into one workspace gives the same
/// answer, which is what exercises the reset over a plan with more indexes than
/// a two-atom program has.
#[test]
fn repeated_evaluation_of_an_n_ary_program_is_exact() {
    for (name, program, _, _) in corpus() {
        for policy in POLICIES {
            let plan = Demand::builder(program.clone())
                .max_rows(MAX_ROWS)
                .policy(policy)
                .build()
                .unwrap();
            let mut workspace = plan.workspace().unwrap();
            let first = plan.evaluate_into(&mut workspace).unwrap();
            let rows: Vec<Vec<u32>> = (0..program.relations.len())
                .map(|r| plan.rows(&workspace, r as u32).unwrap().to_vec())
                .collect();
            let certificate = plan.certificate(&workspace).unwrap();
            for round in 1..4 {
                let again = plan.evaluate_into(&mut workspace).unwrap();
                assert_eq!(first, again, "{name} {policy:?} round {round}");
                for (r, held) in rows.iter().enumerate() {
                    assert_eq!(
                        plan.rows(&workspace, r as u32).unwrap(),
                        held.as_slice(),
                        "{name} {policy:?} round {round} relation {r}"
                    );
                }
                assert_eq!(
                    plan.certificate(&workspace).unwrap(),
                    certificate,
                    "{name} {policy:?} round {round} certificate"
                );
            }
        }
    }
}

/// A derivation of an n-ary rule names one premise per body atom, in body
/// order, and the checker refuses every single-slot corruption of every one of
/// them.
#[test]
fn every_premise_slot_of_an_n_ary_derivation_is_load_bearing() {
    let (_, program, _, _) = corpus().swap_remove(0);
    let plan = Demand::builder(program.clone()).build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    plan.evaluate_into(&mut workspace).unwrap();
    let certificate = plan.certificate(&workspace).unwrap();
    let admitted = datalog::admit(&program).unwrap();
    // The premise block of each derivation is as wide as its own rule's body.
    let mut widths = Vec::new();
    for &rule in &certificate.rules {
        widths.push(premise_stride(admitted.rules()[rule as usize].body.len()));
    }
    assert_eq!(
        certificate.premises.len(),
        widths.iter().sum::<usize>(),
        "the premise list is the sum of the per-rule strides"
    );
    assert!(widths.contains(&3), "no three-atom rule");
    derivation::check(CheckSource::Wire(&program), &certificate).unwrap();
    let mut rejected = 0usize;
    for slot in 0..certificate.premises.len() {
        let original = certificate.premises[slot];
        if original == 0 {
            continue;
        }
        let mut forged = certificate.clone();
        forged.premises[slot] = if original == 1 { 2 } else { original - 1 };
        assert!(
            derivation::check(CheckSource::Wire(&program), &forged).is_err(),
            "premise slot {slot} is not load bearing"
        );
        rejected += 1;
    }
    assert!(rejected >= 3 * certificate.rules.len() / 2);
    // Dropping one premise reference shortens the last block and is a coverage
    // failure rather than an accepted certificate.
    let mut short = certificate.clone();
    short.premises.pop();
    assert!(derivation::check(CheckSource::Wire(&program), &short).is_err());
    let mut long = certificate.clone();
    long.premises.push(0);
    assert!(derivation::check(CheckSource::Wire(&program), &long).is_err());
    // Dropping the **last derivation** entirely leaves a well-formed
    // certificate whose relations are not closed under the three-atom rule, so
    // only the closed-world pass can reject it. That is what makes this
    // assertion the gate on the pass having been generalized: a closed-world
    // pass that skips a body longer than two atoms accepts this.
    let mut truncated = certificate.clone();
    let dropped = truncated.rules.pop().expect("a derivation to drop");
    let stride = premise_stride(admitted.rules()[dropped as usize].body.len());
    let arity =
        admitted.relations()[admitted.rules()[dropped as usize].head.relation as usize].arity;
    truncated
        .premises
        .truncate(truncated.premises.len() - stride);
    truncated
        .tuples
        .truncate(truncated.tuples.len() - usize::from(arity));
    assert!(
        matches!(
            derivation::check(CheckSource::Wire(&program), &truncated),
            Err(Rejection::Incomplete(_) | Rejection::Premise(_))
        ),
        "a certificate missing its last derivation was accepted"
    );
}

/// The workspace a plan whose longest body is two atoms reserves is the same
/// size it was before n-ary bodies existed: the premise column of stride two
/// occupies exactly the two words the separate witness columns occupied.
#[test]
fn a_two_atom_plan_reserves_what_it_always_reserved() {
    let program = digraph(
        64,
        vec![relation("edge", 2, true), relation("path", 2, false)],
        "path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z).",
    );
    let plan = Demand::builder(program).build().unwrap();
    // `path` is the only relation that grows, and its capacity is its tuple
    // universe rather than the row bound. Per row it reserves rows (2) +
    // premises (2) = four words, and one eight-byte segment-log entry per row
    // it can derive, which is every row since it has no facts; beside that its
    // membership bitmap over `domain^2`, and the bucket heads and chain links of
    // the one **dynamic** index the program needs — `edge`'s index is static and
    // lives in the plan, not the workspace.
    let capacity = 64u64 * 64;
    let bitmap = capacity / 8;
    let dynamic = 4 * (64 + capacity);
    assert_eq!(
        plan.workspace_bytes(),
        4 * capacity * 4 + 8 * capacity + bitmap + dynamic
    );
    // The premise column is two words wide here, because every rule heading
    // `path` has a body of two atoms.
    #[cfg(feature = "instrument")]
    assert!(plan
        .membership_plans()
        .iter()
        .all(|membership| membership.capacity <= capacity as u32));
}

/// A four-atom body over relations wide enough to exceed the variable budget is
/// refused on the variables and not on the body length, and the refusal is a
/// budget rather than a wrong answer.
#[test]
fn the_variable_budget_is_what_bounds_a_wide_n_ary_body() {
    let mut program = digraph(
        6,
        vec![relation("edge", 2, true), relation("wide", 2, false)],
        "wide(a,b) :- edge(a,b).",
    );
    program.rules =
        contract::parse_rules("wide(a,h) :- edge(a,b), edge(c,d), edge(e,f), edge(g,h).").unwrap();
    assert!(Demand::builder(program.clone()).build().is_ok());
    program.relations[0].arity = 3;
    program.relations[1].arity = 3;
    program.facts.clear();
    program.rules =
        contract::parse_rules("wide(a,b,c) :- edge(a,b,c), edge(d,e,f), edge(g,h,i), edge(a,b,c).")
            .unwrap();
    assert!(
        matches!(
            Demand::builder(program).build().err(),
            Some(contract::Error::DatalogBudget(_))
        ),
        "nine distinct variables is one over the budget"
    );
}

#[test]
fn n_ary_capacity_exhaustion_is_attributed_after_the_kernel_returns() {
    let program = digraph(
        2,
        vec![relation("edge", 2, true), relation("out", 1, false)],
        "out(x) :- edge(x,0), edge(x,0), edge(x,0).",
    );
    for policy in POLICIES {
        let plan = Demand::builder(program.clone())
            .max_rows(1)
            .policy(policy)
            .build()
            .unwrap();
        let mut workspace = plan.workspace().unwrap();
        match plan.evaluate_into(&mut workspace).unwrap_err() {
            contract::Error::DatalogBudget(refusal) => {
                assert_eq!(refusal.bound, datalog::BudgetBound::MaxRows);
                assert_eq!(refusal.object, datalog::BudgetObject::Relation { index: 1 });
                assert_eq!(refusal.limit, Some(1));
                assert_eq!(refusal.observed, 2);
                assert_eq!(refusal.unit, datalog::BudgetUnit::Rows);
                assert!(refusal.round.is_some());
                assert_eq!(refusal.knob, Some(datalog::BudgetKnob::MaxRows));
            }
            other => panic!("expected a structured n-ary capacity refusal, got {other:?}"),
        }
    }
}

/// The join order a plan chooses for a step's links is a join order and nothing
/// else: permuting the body atoms of a rule changes the plan and not the
/// closure.
#[test]
fn permuting_the_body_changes_the_plan_and_not_the_closure() {
    let orders = [
        "tri(x,y) :- edge(x,y), edge(y,z), edge(z,x).",
        "tri(x,y) :- edge(y,z), edge(x,y), edge(z,x).",
        "tri(x,y) :- edge(z,x), edge(y,z), edge(x,y).",
    ];
    let mut closures = Vec::new();
    for rules in orders {
        let program = digraph(
            12,
            vec![relation("edge", 2, true), relation("tri", 2, false)],
            rules,
        );
        let held = evaluated(&program, Policy::Auto);
        closures.push(held["tri"].clone());
        assert_eq!(held["tri"], naive(&program)["tri"], "{rules}");
    }
    assert!(!closures[0].is_empty());
    assert!(closures.iter().all(|held| *held == closures[0]));
}

/// Every step of a rule with `k` body atoms carries the semi-naive mode of each
/// of its links, and the plan reports one step per body position. Read through
/// the public plan reports rather than the private records, which is what a
/// consumer can see.
#[cfg(feature = "instrument")]
#[test]
fn a_k_atom_rule_plans_one_step_per_body_position() {
    let program = digraph(
        10,
        vec![relation("edge", 2, true), relation("p3", 2, false)],
        "p3(x,w) :- edge(x,y), edge(y,z), edge(z,w).",
    );
    let plan = Demand::builder(program).build().unwrap();
    // Three body atoms over one binary relation give three steps and six links,
    // and the plan needs exactly **two** indexes for them: the chain's atoms
    // share one variable with each neighbour, so every link is keyed on one
    // column or the other. That is the plan being tight rather than the plan
    // being small: the count is an upper bound of `k(k - 1) = 6` and the join
    // order collapses it to two.
    let indexes = plan.index_plans();
    assert_eq!(indexes.len(), 2, "{indexes:?}");
    assert!(indexes.iter().all(|index| index.relation == 0));
    let masks: Vec<u8> = {
        let mut masks: Vec<u8> = indexes.iter().map(|index| index.mask).collect();
        masks.sort_unstable();
        masks
    };
    assert_eq!(masks, vec![0b01, 0b10]);
    // A mask with no bound column is a single bucket over the whole relation,
    // which is a full scan and correct; the plan must not need one here,
    // because every atom of a chain shares a variable with its predecessor.
    assert!(
        indexes.iter().all(|index| index.mask != 0),
        "the chain planned a full scan: {indexes:?}"
    );
    // A body one of whose atoms shares no variable with any other does need
    // one, and the plan says so rather than refusing. `edge(v,v)` is a
    // disconnected component of the body — and its repeated variable also puts
    // a link through the bind-then-check path.
    //
    // Reordering alone cannot save it, and the distinction is narrow:
    // `pair(x,w) :- edge(x,y), edge(z,w), edge(y,z).` *looks* disconnected in
    // body order and is not — `y` joins the
    // first and third atoms and `z` the third and second — so the greedy order
    // places the third atom second at every delta position and no link is keyed
    // on nothing.
    let disjoint = digraph(
        8,
        vec![relation("edge", 2, true), relation("pair", 2, false)],
        "pair(x,w) :- edge(x,y), edge(z,w), edge(v,v).",
    );
    let plan = Demand::builder(disjoint.clone()).build().unwrap();
    assert!(
        plan.index_plans().iter().any(|index| index.mask == 0),
        "a disconnected body should need a full scan: {:?}",
        plan.index_plans()
    );
    assert_eq!(evaluated(&disjoint, Policy::Auto), naive(&disjoint));
}

/// The prepared constructor plans the same n-ary steps as the wire path, so a
/// producer that never serializes its program still gets the evaluation the
/// wire path would give it.
#[test]
fn the_prepared_constructor_plans_the_same_n_ary_body() {
    let program = digraph(
        10,
        vec![relation("edge", 2, true), relation("p3", 2, false)],
        "p3(x,w) :- edge(x,y), edge(y,z), edge(z,w).",
    );
    let admitted = datalog::admit(&program).unwrap();
    let arities: Vec<u8> = program.relations.iter().map(|r| r.arity).collect();
    let names: Vec<datalog::PreparedRelation<'_>> = program
        .relations
        .iter()
        .map(|relation| datalog::PreparedRelation {
            name: relation.name.as_str(),
            arity: relation.arity,
            input: relation.input,
        })
        .collect();
    let slots: Vec<Vec<Slot>> = admitted
        .rules()
        .iter()
        .flat_map(|rule| {
            std::iter::once(rule.head.slots.clone())
                .chain(rule.body.iter().map(|atom| atom.slots.clone()))
        })
        .collect();
    let mut cursor = 0usize;
    let mut bodies: Vec<Vec<datalog::PreparedAtom<'_>>> = Vec::new();
    let mut heads: Vec<datalog::PreparedAtom<'_>> = Vec::new();
    for rule in admitted.rules() {
        heads.push(datalog::PreparedAtom {
            relation: rule.head.relation,
            slots: &slots[cursor],
        });
        cursor += 1;
        let mut body = Vec::new();
        for atom in &rule.body {
            body.push(datalog::PreparedAtom {
                relation: atom.relation,
                slots: &slots[cursor],
            });
            cursor += 1;
        }
        bodies.push(body);
    }
    let rules: Vec<datalog::PreparedRule<'_>> = admitted
        .rules()
        .iter()
        .enumerate()
        .map(|(index, rule)| datalog::PreparedRule {
            head: heads[index],
            body: &bodies[index],
            variables: rule.variables,
        })
        .collect();
    let mut tuples: Vec<Vec<u32>> = vec![Vec::new(); program.relations.len()];
    for fact in &program.facts {
        let index = program
            .relations
            .iter()
            .position(|r| r.name == fact.relation)
            .unwrap();
        tuples[index].extend_from_slice(&fact.tuple);
    }
    let fact_rows: Vec<&[u32]> = tuples.iter().map(Vec::as_slice).collect();
    let source = datalog::PreparedSource {
        domain: program.domain,
        relations: &names,
        rules: &rules,
        facts: &fact_rows,
    };
    let prepared = Demand::prepared_builder(&source).build().unwrap();
    let wire = Demand::builder(program.clone()).build().unwrap();
    #[cfg(feature = "instrument")]
    {
        assert_eq!(prepared.index_plans(), wire.index_plans());
        assert_eq!(prepared.membership_plans(), wire.membership_plans());
    }
    assert_eq!(prepared.workspace_bytes(), wire.workspace_bytes());
    let mut workspace = prepared.workspace().unwrap();
    prepared.evaluate_into(&mut workspace).unwrap();
    let certificate = prepared.certificate(&workspace).unwrap();
    prepared.verify(&certificate).unwrap();
    let expected = naive(&program);
    for (index, relation) in program.relations.iter().enumerate() {
        let arity = usize::from(arities[index]);
        let rows: BTreeSet<Vec<u32>> = prepared
            .rows(&workspace, index as u32)
            .unwrap()
            .chunks(arity)
            .map(<[u32]>::to_vec)
            .collect();
        assert_eq!(rows, expected[&relation.name], "{}", relation.name);
    }
}

/// Every key column of an n-ary link is compared against the row a sparse
/// bucket yields, and the collision that makes that observable is constructed
/// rather than hoped for.
///
/// Deleting the comparison from `Demand::bind_link` leaves **every other test
/// in this file passing**, because the multiply-shift hash is close to
/// injective on the key ranges the corpus uses and its buckets therefore hold
/// one key each. What discriminates is a plan whose row bound is one, so every
/// derived relation holds at most one row and every hash table has exactly one
/// slot; the single row of `p`, which is `(1, 5)`, is then what the probe for
/// `p(7, x)` reaches whatever `x` is.
///
/// The rules are three atoms long, so the probe happens inside the nested join
/// and not in the two-atom kernel. `s` covers a **constant** key
/// column and `t` a key column bound by an earlier atom; both closures are
/// empty, because neither `p(7, 5)` nor `p(5, 5)` is a tuple of `p`.
#[test]
fn a_colliding_bucket_is_verified_inside_an_n_ary_join() {
    let unary = |name: &str, input: bool| relation(name, 1, input);
    let atom = |name: &str, terms: Vec<Term>| contract::Atom {
        relation: name.to_owned(),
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
            unary("rin", true),
            unary("r", false),
            relation("seed", 2, true),
            relation("p", 2, false),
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
                relation: "rin".to_owned(),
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
            contract::Rule {
                head: atom("q", vec![var("x")]),
                body: vec![atom("qin", vec![var("x")])],
            },
            contract::Rule {
                head: atom("r", vec![var("x")]),
                body: vec![atom("rin", vec![var("x")])],
            },
            contract::Rule {
                head: atom("p", vec![var("a"), var("b")]),
                body: vec![atom("seed", vec![var("a"), var("b")])],
            },
            contract::Rule {
                head: atom("s", vec![var("x")]),
                body: vec![
                    atom("q", vec![var("x")]),
                    atom("r", vec![var("x")]),
                    atom("p", vec![Term::Constant(7), var("x")]),
                ],
            },
            contract::Rule {
                head: atom("t", vec![var("x")]),
                body: vec![
                    atom("q", vec![var("x")]),
                    atom("r", vec![var("x")]),
                    atom("p", vec![var("x"), var("x")]),
                ],
            },
        ],
        symmetries: Vec::new(),
    };
    let expected = naive(&program);
    assert!(expected["s"].is_empty() && expected["t"].is_empty());
    assert_eq!(expected["p"].len(), 1, "one row is what makes one slot");
    for policy in POLICIES {
        // The row bound of one is the whole construction: it makes every hash
        // table a single slot.
        let plan = Demand::builder(program.clone())
            .max_rows(1)
            .policy(policy)
            .build()
            .expect("plan");
        let mut workspace = plan.workspace().expect("workspace");
        plan.evaluate_into(&mut workspace).expect("evaluation");
        let certificate = plan.certificate(&workspace).expect("certificate");
        derivation::check(CheckSource::Wire(&program), &certificate).expect("derivation checker");
        for (index, relation) in program.relations.iter().enumerate() {
            let rows = plan.rows(&workspace, index as u32).expect("rows");
            assert_eq!(
                rows.len() / usize::from(relation.arity),
                expected[&relation.name].len(),
                "{policy:?} {}",
                relation.name
            );
        }
    }
}

#[test]
fn every_three_atom_join_order_matches_the_independent_least_model() {
    for (name, program, _, _) in corpus() {
        let Some(rule) = program.rules.iter().position(|rule| rule.body.len() == 3) else {
            continue;
        };
        let expected = naive(&program);
        for bits in 0..8 {
            for policy in [Policy::Auto, Policy::CompactMembership] {
                for threads in [1, 4] {
                    let plan = Demand::builder(program.clone())
                        .max_rows(MAX_ROWS)
                        .policy(policy)
                        .threads(threads)
                        .prepare_proofs()
                        .three_atom_join_order(rule as u32, bits)
                        .build()
                        .unwrap();
                    let mut workspace = plan.workspace().unwrap();
                    for _ in 0..2 {
                        plan.evaluate_into(&mut workspace).unwrap();
                        let certificate = plan.certificate(&workspace).unwrap();
                        let checked =
                            derivation::check(CheckSource::Wire(&program), &certificate).unwrap();
                        for (index, relation) in program.relations.iter().enumerate() {
                            let rows: BTreeSet<Vec<u32>> = checked[index]
                                .chunks_exact(usize::from(relation.arity))
                                .map(<[u32]>::to_vec)
                                .collect();
                            assert_eq!(
                                rows, expected[&relation.name],
                                "{name}, plan {bits}, {policy:?}, threads {threads}"
                            );
                        }
                        let mut corrupt = certificate.clone();
                        if let Some(premise) = corrupt.premises.first_mut() {
                            *premise = 0;
                            assert!(
                                derivation::check(CheckSource::Wire(&program), &corrupt).is_err()
                            );
                        }
                        corrupt = certificate;
                        corrupt.source_id[0] ^= 1;
                        assert!(derivation::check(CheckSource::Wire(&program), &corrupt).is_err());
                    }
                }
            }
        }
    }
}

#[test]
fn three_atom_join_order_rejects_an_invalid_rule_or_plan() {
    let program = digraph(
        4,
        vec![relation("edge", 2, true), relation("out", 2, false)],
        "out(x,z) :- edge(x,y), edge(y,z). out(x,w) :- edge(x,y), edge(y,z), edge(z,w).",
    );
    for (rule, bits) in [(0, 0), (2, 0), (1, 8), (1, u8::MAX)] {
        assert!(matches!(
            Demand::builder(program.clone())
                .three_atom_join_order(rule, bits)
                .build(),
            Err(ergodis_contract::rule_contract::Error::Source)
        ));
    }
}

#[test]
#[cfg(feature = "instrument")]
fn cardinality_aware_planner_avoids_skewed_join_blowup() {
    let domain = 64u32;
    let mk = |rel: &str, tuple: Vec<u32>| Fact {
        relation: rel.to_owned(),
        tuple,
        cost: 1,
    };
    let mut facts = Vec::new();
    for x in 0..domain {
        facts.push(mk("seed", vec![x]));
        for y in 0..32 {
            facts.push(mk("big", vec![x, y]));
        }
    }
    // Only two rows in `small`, so joining `small` first avoids probing `small`
    // 64 * 32 = 2048 times.
    facts.push(mk("small", vec![3, 7]));
    facts.push(mk("small", vec![11, 5]));
    let program = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            relation("seed", 1, true),
            relation("big", 2, true),
            relation("small", 2, true),
            relation("out", 3, false),
        ],
        facts,
        rules: contract::parse_rules("out(x,y,z) :- seed(x), big(x,y), small(x,z).").unwrap(),
        symmetries: Vec::new(),
    };
    let auto_plan = Demand::builder(program.clone())
        .max_rows(1 << 16)
        .build()
        .unwrap();
    let bad_order = Demand::builder(program.clone())
        .three_atom_join_order(0, 0)
        .max_rows(1 << 16)
        .build()
        .unwrap();
    let mut auto_ws = auto_plan.workspace().unwrap();
    let mut bad_ws = bad_order.workspace().unwrap();
    let auto_eval = auto_plan.evaluate_counted_into(&mut auto_ws).unwrap();
    let bad_eval = bad_order.evaluate_counted_into(&mut bad_ws).unwrap();
    assert_eq!(auto_eval.derived, bad_eval.derived);
    assert_eq!(auto_eval.derived, 64);
    assert!(
        auto_eval.lookups * 10 < bad_eval.lookups,
        "expected cardinality-aware plan ({} lookups) to beat syntactic order ({} lookups) by >10x",
        auto_eval.lookups,
        bad_eval.lookups
    );
    let cert = auto_plan.certificate(&auto_ws).unwrap();
    derivation::check(CheckSource::Wire(&program), &cert).unwrap();
}

#[test]
fn round_boundary_cardinality_reordering_adapts_to_growing_relations() {
    let domain = 12u32;
    let mk = |rel: &str, tuple: Vec<u32>| Fact {
        relation: rel.to_owned(),
        tuple,
        cost: 1,
    };
    let mut facts = Vec::new();
    for x in 0..domain {
        facts.push(mk("seed", vec![x]));
        for y in 0..8 {
            facts.push(mk("dense", vec![x, y]));
        }
    }
    facts.push(mk("sparse", vec![5, 2]));
    let program = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            relation("seed", 1, true),
            relation("dense", 2, true),
            relation("sparse", 2, true),
            relation("gbig", 2, false),
            relation("gsmall", 2, false),
            relation("out", 3, false),
        ],
        facts,
        rules: contract::parse_rules(
            "gbig(x,y) :- dense(x,y). \
             gsmall(x,z) :- sparse(x,z). \
             out(x,y,z) :- seed(x), gbig(x,y), gsmall(x,z).",
        )
        .unwrap(),
        symmetries: Vec::new(),
    };
    let expected = naive(&program);
    let single = Demand::builder(program.clone())
        .threads(1)
        .max_rows(1 << 14)
        .build()
        .unwrap();
    let mut ws1 = single.workspace().unwrap();
    let eval1 = single.evaluate_into(&mut ws1).unwrap();
    let cert1 = single.certificate(&ws1).unwrap();
    let verified = derivation::check(CheckSource::Wire(&program), &cert1).unwrap();
    for (id, rel) in program.relations.iter().enumerate() {
        let actual: BTreeSet<Vec<u32>> = verified[id]
            .chunks_exact(usize::from(rel.arity))
            .map(|r| r.to_vec())
            .collect();
        assert_eq!(actual, expected[&rel.name], "relation {}", rel.name);
    }

    #[cfg(feature = "parallel")]
    {
        let multi = Demand::builder(program.clone())
            .threads(4)
            .max_rows(1 << 14)
            .build()
            .unwrap();
        let mut ws4 = multi.workspace().unwrap();
        let eval4 = multi.evaluate_into(&mut ws4).unwrap();
        assert_eq!(eval4, eval1);
        assert_eq!(multi.certificate(&ws4).unwrap(), cert1);
    }
}

#[test]
fn wcoj_two_way_three_way_and_tail_match_nested_loop_and_verify() {
    let domain = 8u32;
    let mk = |rel: &str, tuple: Vec<u32>| Fact {
        relation: rel.to_owned(),
        tuple,
        cost: 1,
    };
    // Deliberately unsorted wire facts to exercise WCOJ bucket sorting.
    let mut facts = Vec::new();
    for x in (0..domain).rev() {
        for y in (0..domain).rev() {
            if (x * 7 + y * 3) % 5 < 2 {
                facts.push(mk("e", vec![x, y]));
            }
            if (x * 5 + y * 11) % 7 < 3 {
                facts.push(mk("f", vec![x, y]));
            }
        }
        if x % 2 == 0 {
            facts.push(mk("t3", vec![x, (x + 1) % domain, (x + 2) % domain]));
        }
    }
    let rules = "\
        tri(x,y) :- e(x,y), e(y,z), e(z,x). \
        tri3(x,y,z) :- e(x,y), e(y,z), e(z,x). \
        tri_tail(x,y,z,w) :- e(x,y), e(y,z), e(z,x), f(z,w). \
        tri_tail_proj(x,y,z) :- e(x,y), e(y,z), e(z,x), f(z,w). \
        tri_tail_exist(x,y) :- e(x,y), e(y,z), e(z,x), f(z,w). \
        wcoj3(x,y,w,z) :- t3(x,y,w), e(x,z), e(y,z), f(w,z). \
        wcoj3_exist(x,y,w) :- t3(x,y,w), e(x,z), e(y,z), f(w,z).";
    let program = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            relation("e", 2, true),
            relation("f", 2, true),
            relation("t3", 3, true),
            relation("tri", 2, false),
            relation("tri3", 3, false),
            relation("tri_tail", 4, false),
            relation("tri_tail_proj", 3, false),
            relation("tri_tail_exist", 2, false),
            relation("wcoj3", 4, false),
            relation("wcoj3_exist", 3, false),
        ],
        facts,
        rules: contract::parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    };
    let expected = naive(&program);
    let plan = Demand::builder(program.clone())
        .threads(1)
        .max_rows(1 << 16)
        .build()
        .unwrap();
    let mut ws = plan.workspace().unwrap();
    let eval1 = plan.evaluate_into(&mut ws).unwrap();
    let cert1 = plan.certificate(&ws).unwrap();
    let verified = derivation::check(CheckSource::Wire(&program), &cert1).unwrap();
    for (id, rel) in program.relations.iter().enumerate() {
        let actual: BTreeSet<Vec<u32>> = verified[id]
            .chunks_exact(usize::from(rel.arity))
            .map(|r| r.to_vec())
            .collect();
        assert_eq!(actual, expected[&rel.name], "relation {}", rel.name);
    }

    #[cfg(feature = "parallel")]
    {
        let multi = Demand::builder(program.clone())
            .threads(4)
            .max_rows(1 << 16)
            .build()
            .unwrap();
        let mut ws4 = multi.workspace().unwrap();
        let eval4 = multi.evaluate_into(&mut ws4).unwrap();
        assert_eq!(eval4, eval1);
        assert_eq!(multi.certificate(&ws4).unwrap(), cert1);
    }
}
