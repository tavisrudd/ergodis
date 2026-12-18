use ergodis_contract::rule_contract::{self as contract, Error, Fact, Program, Relation};
use ergodis_rules::WeightedRulePlan;
use ergodis_verify::grounded::verify as verify_grounded;

fn source() -> Program {
    contract::decode_program(include_bytes!("distance.json")).unwrap()
}

#[test]
fn recursive_source_parser_grounding_certificate_and_mutations() {
    let source = source();
    assert_eq!(
        contract::parse_rules(include_str!("distance.dl")).unwrap(),
        source.rules
    );
    let plan = WeightedRulePlan::new(source.clone()).unwrap();
    let mut workspace = plan.workspace();
    let stats = plan.evaluate_into(&mut workspace).unwrap();
    assert_eq!((stats.rounds, stats.product_checks), (4, 27));
    assert_eq!(&workspace.values()[16..20], &[0, 3, 2, 6]);
    let certificate = plan.certificate(&mut workspace).unwrap();
    let retained =
        contract::decode_certificate(include_bytes!("distance.certificate.json")).unwrap();
    plan.verify(&retained).unwrap();
    assert_eq!(certificate, retained);
    let bytes = serde_json::to_vec(&certificate).unwrap();
    let decoded = contract::decode_certificate(&bytes).unwrap();
    plan.verify(&decoded).unwrap();
    for index in 0..certificate.values.len() {
        let mut forged = certificate.clone();
        forged.values[index] ^= 1;
        assert!(plan.verify(&forged).is_err());
    }
    // Four `dist` outputs over 21 scalar slots: the admitted budget is
    // `min(21, 4 + 1) = 5`, and the measured replay takes the producer's four.
    assert_eq!((plan.round_bound(), certificate.rounds), (5, 4));
    let measured = |c| verify_grounded(plan.source(), c).unwrap().rounds();
    assert_eq!(measured(&certificate), 4);
    let mut forged = certificate.clone();
    forged.rounds = 3;
    assert!(plan.verify(&forged).is_err());
    forged.rounds = plan.round_bound();
    assert_eq!(measured(&forged), 4);
    forged.rounds = plan.round_bound() + 1;
    assert_eq!(plan.verify(&forged), Err(Error::Budget));
    forged.rounds = certificate.scalar_count + 1;
    assert_eq!(plan.verify(&forged), Err(Error::Budget));
    forged = certificate.clone();
    forged.source_id[0] ^= 1;
    assert_eq!(plan.verify(&forged), Err(Error::Binding));
    forged = certificate.clone();
    forged.scalar_count -= 1;
    assert_eq!(plan.verify(&forged), Err(Error::Binding));
    let mut other = source;
    other.facts[0].cost += 1;
    assert_eq!(
        verify_grounded(&other, &certificate).unwrap_err(),
        Error::Binding
    );
}

#[test]
fn grounding_checks_names_ranges_roles_and_bounds() {
    for mutation in 0..9 {
        let mut bad = source();
        match mutation {
            0 => bad.schema.push('x'),
            1 => bad.semiring = "unbounded-min-plus".into(),
            2 => bad.stability = 1,
            3 => bad.domain = 0,
            4 => bad.relations[1].input = true,
            5 => bad.facts[0].tuple[0] = 4,
            6 => bad.relations[1].name = "edge".into(),
            7 => bad.rules = contract::parse_rules("dist(z) :- dist(x), edge(x,y).").unwrap(),
            _ => bad.rules[0].head.relation = "missing".into(),
        }
        assert!(contract::ground(&bad).is_err(), "mutation {mutation}");
    }
    for text in [
        "dist(x) :- edge(x,x)",
        // Five atoms is one over `datalog::MAX_BODY`, which the textual form
        // bounds. Three and four atoms parse and are refused by `ground`
        // rather than by the parser, because a product rule is a binary
        // product; the row below asserts that.
        "dist(x) :- a(x), b(x), c(x), d(x), e(x).",
        "dist(x) :- a((x)).",
        "dist(x) :- a(x",
        "dist(x) :- a(x)).",
    ] {
        assert!(contract::parse_rules(text).is_err(), "{text}");
    }
    for text in [
        "dist(x) :- a(x), b(x), c(x).",
        "dist(x) :- a(x), b(x), c(x), d(x).",
    ] {
        let mut long = source();
        long.rules = contract::parse_rules(text).unwrap();
        assert!(contract::ground(&long).is_err(), "{text}");
    }
    let mut unknown: serde_json::Value =
        serde_json::from_slice(include_bytes!("distance.json")).unwrap();
    unknown["hidden"] = 1.into();
    assert!(contract::decode_program(&serde_json::to_vec(&unknown).unwrap()).is_err());
    assert_eq!(
        contract::decode_program(&vec![b' '; contract::MAX_BYTES + 1]),
        Err(Error::Budget)
    );
}

#[test]
fn unary_nonlinear_constants_and_repeated_variables() {
    let mut p = source();
    p.domain = 2;
    p.relations = vec![
        Relation {
            name: "a".into(),
            arity: 1,
            input: true,
        },
        Relation {
            name: "b".into(),
            arity: 1,
            input: false,
        },
        Relation {
            name: "c".into(),
            arity: 1,
            input: false,
        },
    ];
    p.rules = contract::parse_rules("b(x) :- a(x). c(x) :- b(x), b(x). c(0) :- b(1).").unwrap();
    p.facts = vec![
        Fact {
            relation: "a".into(),
            tuple: vec![0],
            cost: 5,
        },
        Fact {
            relation: "a".into(),
            tuple: vec![1],
            cost: 3,
        },
    ];
    let plan = WeightedRulePlan::new(p).unwrap();
    let mut workspace = plan.workspace();
    let cert = plan.certificate(&mut workspace).unwrap();
    assert_eq!(cert.values, [5, 3, 5, 3, 3, 6, 0]);
    plan.verify(&cert).unwrap();
}

#[test]
fn declared_nontrivial_symmetry_is_checked_against_equations() {
    let mut p = source();
    p.facts = (0..4)
        .map(|v| Fact {
            relation: "dist".into(),
            tuple: vec![v],
            cost: 0,
        })
        .collect();
    let swap = [1, 0, 2, 3];
    let mut permutation = Vec::new();
    for i in 0..4 {
        for j in 0..4 {
            permutation.push(4 * swap[i] + swap[j]);
        }
    }
    permutation.extend(swap.map(|v| 16 + v));
    permutation.push(20);
    p.symmetries.push(permutation);
    let plan = WeightedRulePlan::new(p.clone()).unwrap();
    let mut workspace = plan.workspace();
    let cert = plan.certificate(&mut workspace).unwrap();
    plan.verify(&cert).unwrap();
    // Slots 16 and 17 are the swapped `dist(0)`, `dist(1)`; slot 18 is fixed.
    // Breaking the orbit is refused before any replay; breaking a fixed
    // coordinate is refused by the replay itself.
    let mut forged = cert.clone();
    forged.values[16] += 1;
    assert_eq!(plan.verify(&forged), Err(Error::Invariance));
    forged = cert.clone();
    forged.values[18] += 1;
    assert!(matches!(plan.verify(&forged), Err(Error::Replay(_))));
    let support = plan.support_certificate(&workspace).unwrap();
    plan.verify_support(&support).unwrap();
    let mut forged_support = support.clone();
    forged_support.values[16] += 1;
    assert_eq!(plan.verify_support(&forged_support), Err(Error::Invariance));
    p.symmetries[0].swap(16, 20);
    assert_eq!(contract::ground(&p).unwrap_err(), Error::Symmetry);
    p.symmetries[0][0] = 100;
    assert_eq!(contract::ground(&p).unwrap_err(), Error::Symmetry);
}

#[test]
fn independent_python_shortest_path_oracle() {
    let output = std::process::Command::new("python3")
        .args(["-c", include_str!("oracle.py")])
        .output()
        .expect("Python oracle must run");
    assert!(output.status.success());
    let cases: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(cases.len(), 128);
    let mut refused = 0;
    for case in cases {
        let mut p = source();
        p.domain = case["n"].as_u64().unwrap() as u32;
        p.facts = serde_json::from_value(case["facts"].clone()).unwrap();
        let plan = WeightedRulePlan::new(p.clone()).unwrap();
        let exact: Vec<Option<u64>> = serde_json::from_value(case["distances"].clone()).unwrap();
        let outcome = plan.certificate(&mut plan.workspace());
        if exact.iter().flatten().any(|&d| d >= u64::from(u32::MAX)) {
            assert!(matches!(outcome, Err(Error::CostLimit { .. })));
            refused += 1;
            continue;
        }
        let cert = outcome.unwrap();
        plan.verify(&cert).unwrap();
        let start = (p.domain * p.domain) as usize;
        let expected: Vec<u32> = exact
            .iter()
            .map(|d| d.map_or(u32::MAX, |d| d as u32))
            .collect();
        assert_eq!(&cert.values[start..start + p.domain as usize], expected);
        assert!(cert.rounds <= cert.scalar_count);
    }
    assert!(refused > 0 && refused < 64, "{refused}");
}

#[test]
fn independent_workspaces_have_identical_single_and_parallel_results() {
    let plan = WeightedRulePlan::new(source()).unwrap();
    let expected = plan.certificate(&mut plan.workspace()).unwrap();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    let mut workspace = plan.workspace();
                    let stats = plan.evaluate_into(&mut workspace).unwrap();
                    (stats, plan.certificate(&mut workspace).unwrap())
                })
            })
            .collect();
        for worker in workers {
            let (stats, certificate) = worker.join().unwrap();
            assert_eq!(stats.product_checks, 27);
            assert_eq!(certificate, expected);
        }
    });
}
