use crate::allocation_counter;
use ergodis_contract::{
    datalog,
    rule_contract::{self, Fact, Program},
};
use ergodis_rules::{family::Workspace, Demand};
use ergodis_verify::{
    datalog_record::Source,
    derivation::{self, Matches},
};
use std::collections::BTreeSet;

fn source() -> Program {
    let mut program: Program = serde_json::from_slice(include_bytes!("closure.json")).unwrap();
    program.schema = datalog::DATALOG_SCHEMA.to_owned();
    program.facts.retain(|fact| fact.cost == 1);
    program
}

/// Independent assignment enumeration and set-valued fixed point; no join or
/// support-family implementation is used by this deletion oracle.
fn replay(program: &Program, kept: u32) -> BTreeSet<(String, Vec<u32>)> {
    let mut rows: BTreeSet<_> = program
        .facts
        .iter()
        .enumerate()
        .filter(|(i, _)| kept & (1 << i) != 0)
        .map(|(_, f)| (f.relation.clone(), f.tuple.clone()))
        .collect();
    loop {
        let mut changed = false;
        for rule in &program.rules {
            let mut variables = Vec::new();
            for atom in rule.body.iter().chain([&rule.head]) {
                for term in &atom.terms {
                    if let rule_contract::Term::Variable(v) = term {
                        if !variables.contains(v) {
                            variables.push(v.clone());
                        }
                    }
                }
            }
            for assignment in 0..program.domain.pow(variables.len() as u32) {
                let tuple = |atom: &rule_contract::Atom| {
                    atom.terms
                        .iter()
                        .map(|term| match term {
                            rule_contract::Term::Constant(v) => *v,
                            rule_contract::Term::Variable(v) => {
                                assignment
                                    / program
                                        .domain
                                        .pow(variables.iter().position(|n| n == v).unwrap() as u32)
                                    % program.domain
                            }
                        })
                        .collect::<Vec<_>>()
                };
                if rule
                    .body
                    .iter()
                    .all(|a| rows.contains(&(a.relation.clone(), tuple(a))))
                {
                    changed |= rows.insert((rule.head.relation.clone(), tuple(&rule.head)));
                }
            }
        }
        if !changed {
            return rows;
        }
    }
}

#[test]
fn support_union_refuses_a_ninth_distinct_fact() {
    use ergodis_contract::family::{Error, Set, MAX_WIDTH};

    let facts = [1, 2, 3, 4, 5, 6, 7, 8];
    assert_eq!(facts.len(), MAX_WIDTH);
    let mut set = Set::default();
    assert_eq!(set.extend(&facts), Ok(()));
    assert_eq!(set.extend(&[4]), Ok(()));
    assert_eq!(set.as_slice(), facts);
    assert_eq!(set.extend(&[9]), Err(Error::Bound));
    assert_eq!(set.as_slice(), facts);
}

#[test]
fn complete_families_match_every_deletion_subset() {
    for seed in 0..24u32 {
        let mut program = source();
        program.domain = 3;
        program.facts = (0..9)
            .filter(|i| (seed.wrapping_mul(37) + 19) & (1 << (i % 6)) != 0)
            .take(8)
            .map(|i| Fact {
                relation: "edge".to_owned(),
                tuple: vec![i / 3, i % 3],
                cost: 1,
            })
            .collect();
        program.rules.extend(rule_contract::parse_rules("path(x,x) :- path(x,y), path(y,x), edge(x,y). path(x,z) :- path(x,y), path(y,z), edge(x,y), edge(y,z).").unwrap());
        let admitted = datalog::admit(&program).unwrap();
        let plan = Demand::builder(program.clone())
            .max_rows(16)
            .build()
            .unwrap();
        let mut work = plan.workspace().unwrap();
        plan.evaluate_into(&mut work).unwrap();
        let model = plan.certificate(&work).unwrap();
        let rows = derivation::check(Source::Wire(&program), &model).unwrap();
        let matches = Matches::new(&admitted, &rows).unwrap();
        let mut workspace = Workspace::new(matches.count()).unwrap();
        let (result, allocations) =
            allocation_counter::counted(|| workspace.derive(&admitted, &matches));
        result.unwrap();
        assert_eq!(allocations, 0);
        let certificate = workspace.certificate(admitted.source_id());
        if seed == 0 {
            let mut oversized = model.clone();
            oversized
                .rules
                .resize(ergodis_contract::family::MAX_NODES + 1, 0);
            let (verdict, allocations) = allocation_counter::counted(|| {
                ergodis_verify::family::check(Source::Wire(&program), &oversized, &certificate)
            });
            assert!(matches!(
                verdict,
                Err(ergodis_contract::family::Error::Bound)
            ));
            assert_eq!(
                allocations, 0,
                "oversized models must refuse before checker storage is reserved"
            );
        }
        let mut starts = vec![0; matches.count() + 1];
        let (verdict, allocations) = allocation_counter::counted(|| {
            ergodis_verify::family::check_into(&admitted, &matches, &certificate, &mut starts)
        });
        verdict.unwrap();
        assert_eq!(allocations, 0);
        let checked =
            ergodis_verify::family::check(Source::Wire(&program), &model, &certificate).unwrap();
        for kept in 0..1u32 << program.facts.len() {
            let oracle = replay(&program, kept);
            for id in 0..matches.count() as u32 {
                let (relation, tuple) = matches.tuple(id).unwrap();
                let actual = checked
                    .supports(id)
                    .any(|s| s.iter().all(|&fact| kept & (1 << (fact - 1)) != 0));
                assert_eq!(
                    actual,
                    oracle.contains(&(
                        program.relations[relation as usize].name.clone(),
                        tuple.to_vec()
                    )),
                    "seed {seed}, kept {kept}"
                );
            }
        }
        if seed == 0 {
            // A source the family checker cannot admit keeps admission's reason.
            let mut empty_domain = program.clone();
            empty_domain.domain = 0;
            let reason =
                datalog::AdmissionRefusal::from(datalog::admit(&empty_domain).unwrap_err());
            assert_eq!(
                ergodis_verify::family::check(Source::Wire(&empty_domain), &model, &certificate)
                    .err(),
                Some(ergodis_contract::family::Error::Admission(reason))
            );
        }
        if !certificate.members.is_empty() {
            let mut omitted = certificate.clone();
            omitted.members.remove(0);
            assert!(
                ergodis_verify::family::check(Source::Wire(&program), &model, &omitted).is_err()
            );
            let mut forged = certificate.clone();
            forged.ids[0] = 0;
            assert!(
                ergodis_verify::family::check(Source::Wire(&program), &model, &forged).is_err()
            );
            let mut duplicate = certificate.clone();
            duplicate.members.insert(0, duplicate.members[0]);
            assert!(
                ergodis_verify::family::check(Source::Wire(&program), &model, &duplicate).is_err()
            );
        }
    }
}

/// Warm kernel entry for instruction guards and symbol profiling. Fixture
/// admission, model evaluation, index preparation and serialization are outside.
#[test]
#[ignore]
fn family_scans() {
    let repeats: u32 = std::env::var("ERGODIS_FAMILY_REPEATS")
        .unwrap_or_else(|_| "1000".to_owned())
        .parse()
        .unwrap();
    let mode = std::env::var("ERGODIS_FAMILY_MODE").unwrap_or_else(|_| "derive".to_owned());
    let program = source();
    let admitted = datalog::admit(&program).unwrap();
    let plan = Demand::builder(program.clone())
        .max_rows(32)
        .build()
        .unwrap();
    let mut work = plan.workspace().unwrap();
    plan.evaluate_into(&mut work).unwrap();
    let model = plan.certificate(&work).unwrap();
    let rows = derivation::check(Source::Wire(&program), &model).unwrap();
    let matches = Matches::new(&admitted, &rows).unwrap();
    let mut workspace = Workspace::new(matches.count()).unwrap();
    let products = workspace.derive(&admitted, &matches).unwrap();
    let certificate = workspace.certificate(admitted.source_id());
    let mut starts = vec![0; matches.count() + 1];
    let (result, allocations) = allocation_counter::counted(|| match mode.as_str() {
        "derive" => {
            for _ in 0..repeats {
                assert_eq!(
                    workspace
                        .derive(std::hint::black_box(&admitted), &matches)
                        .unwrap(),
                    products
                );
            }
        }
        "check" => {
            for _ in 0..repeats {
                ergodis_verify::family::check_into(
                    &admitted,
                    &matches,
                    std::hint::black_box(&certificate),
                    &mut starts,
                )
                .unwrap();
            }
        }
        _ => panic!("unknown family mode"),
    });
    std::hint::black_box(result);
    assert_eq!(allocations, 0);
    println!(
        "READOUT mode={mode} products={products} nodes={} ids={} allocations={allocations}",
        certificate.nodes.len(),
        certificate.ids.len()
    );
}

#[test]
fn a_sound_nonminimal_support_is_rejected() {
    let mut program = source();
    program
        .rules
        .extend(rule_contract::parse_rules("path(0,1) :- edge(0,1), edge(1,2).").unwrap());
    let admitted = datalog::admit(&program).unwrap();
    let plan = Demand::builder(program.clone())
        .max_rows(32)
        .build()
        .unwrap();
    let mut work = plan.workspace().unwrap();
    plan.evaluate_into(&mut work).unwrap();
    let model = plan.certificate(&work).unwrap();
    let rows = derivation::check(Source::Wire(&program), &model).unwrap();
    let matches = Matches::new(&admitted, &rows).unwrap();
    let mut workspace = Workspace::new(matches.count()).unwrap();
    workspace.derive(&admitted, &matches).unwrap();
    let mut certificate = workspace.certificate(admitted.source_id());
    let head = matches.locate(1, &[0, 1]).unwrap();
    let node = ergodis_contract::family::Node {
        head,
        rule: 2,
        premises: [1, 2, 0, 0],
        start: certificate.ids.len() as u32,
        length: 2,
    };
    certificate.nodes.push(node);
    certificate.ids.extend([1, 2]);
    let member = certificate.nodes.len() as u32;
    let position = certificate
        .members
        .iter()
        .position(|&r| certificate.nodes[(r - 1) as usize].head == head)
        .unwrap();
    certificate.members.insert(position + 1, member);
    assert!(matches!(
        ergodis_verify::family::check(Source::Wire(&program), &model, &certificate),
        Err(ergodis_contract::family::Error::Antichain)
    ));
}

#[test]
fn workspace_scales_to_program_and_derives_semi_naively() {
    let program = source();
    let admitted = datalog::admit(&program).unwrap();
    let plan = Demand::builder(program.clone())
        .max_rows(32)
        .build()
        .unwrap();
    let mut work = plan.workspace().unwrap();
    plan.evaluate_into(&mut work).unwrap();
    let model = plan.certificate(&work).unwrap();
    let rows = derivation::check(Source::Wire(&program), &model).unwrap();
    let matches = Matches::new(&admitted, &rows).unwrap();
    let mut workspace = Workspace::new(matches.count()).unwrap();
    // Program-sized workspace avoids the eager ~30 MiB MAX_NODES/MAX_IDS reservation.
    assert!(
        workspace.reserved_bytes() < 4 * 1024 * 1024,
        "small program workspace reserved {} bytes",
        workspace.reserved_bytes()
    );
    let (products, allocations) =
        allocation_counter::counted(|| workspace.derive(&admitted, &matches));
    let products = products.unwrap();
    assert_eq!(allocations, 0);
    assert!(workspace.rounds() >= 2);
    assert!(products > 0);
    let certificate = workspace.certificate(admitted.source_id());
    ergodis_verify::family::check(Source::Wire(&program), &model, &certificate).unwrap();
}
