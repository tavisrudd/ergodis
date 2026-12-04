use ergodis_contract::{
    datalog::DATALOG_SCHEMA,
    derivation::DerivationCertificate,
    ranked::{RankedCertificate, RankedRunsCertificate},
    rule_contract::{Atom, Fact, Program, Relation, Rule, Term},
};
use ergodis_rules::demand::Demand;
use ergodis_verify::{datalog_record, derivation, ranked};
use serde::Serialize;

fn source() -> Program {
    let variable = |name: &str| Term::Variable(name.to_owned());
    let atom = |relation: &str, terms: Vec<Term>| Atom {
        relation: relation.to_owned(),
        terms,
    };
    Program {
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
        rules: vec![
            Rule {
                head: atom("path", vec![variable("X"), variable("Y")]),
                body: vec![atom("edge", vec![variable("X"), variable("Y")])],
            },
            Rule {
                head: atom("path", vec![variable("X"), variable("Z")]),
                body: vec![
                    atom("path", vec![variable("X"), variable("Y")]),
                    atom("edge", vec![variable("Y"), variable("Z")]),
                ],
            },
        ],
        symmetries: Vec::new(),
    }
}

#[derive(Serialize)]
struct Summary<'a> {
    schema: &'static str,
    source_id: [u8; 32],
    rounds: u32,
    derived: u32,
    probes: u64,
    lookups: u64,
    candidates: u64,
    relations: Vec<RelationSummary<'a>>,
}

#[derive(Serialize)]
struct RelationSummary<'a> {
    index: u32,
    name: &'a str,
    arity: u8,
    input: bool,
    tuples: u32,
}

#[derive(Serialize)]
struct Page {
    schema: &'static str,
    relation: u32,
    arity: u8,
    start: u32,
    total: u32,
    tuples: Vec<Vec<u32>>,
}

#[derive(Serialize)]
struct CheckRequest<'a, T: Serialize> {
    format: &'a str,
    certificate: T,
}

#[derive(Serialize)]
struct ReplayRequest<'a, T: Serialize, R: Serialize> {
    format: &'a str,
    record: R,
    certificate: T,
}

#[derive(Serialize)]
struct ReplayOutput<R: Serialize> {
    schema: &'static str,
    confirmed: bool,
    record: R,
}

#[derive(Serialize)]
struct RefusalSummary<'a> {
    schema: &'static str,
    refusal: Option<RefusalRecord<'a>>,
}

#[derive(Serialize)]
struct RefusalRecord<'a> {
    schema: &'static str,
    operation: &'static str,
    status: u32,
    refusal: ContractRefusal<'a>,
}

#[derive(Serialize)]
struct ContractRefusal<'a> {
    kind: &'static str,
    reason: &'a str,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn show(label: &str, bytes: &[u8]) {
    println!("{label}={}", String::from_utf8_lossy(bytes));
    println!("{label}_hex={}", hex(bytes));
}

fn main() {
    let program = source();
    let source_bytes = serde_json::to_vec(&program).unwrap();
    show("source", &source_bytes);

    let plan = Demand::builder(program.clone())
        .max_rows(4096)
        .build()
        .unwrap();
    let mut workspace = plan.workspace().unwrap();
    let evaluation = plan.evaluate_into(&mut workspace).unwrap();
    let relations = program
        .relations
        .iter()
        .enumerate()
        .map(|(index, relation)| {
            let rows = plan.rows(&workspace, index as u32).unwrap();
            RelationSummary {
                index: index as u32,
                name: &relation.name,
                arity: relation.arity,
                input: relation.input,
                tuples: (rows.len() / usize::from(relation.arity)) as u32,
            }
        })
        .collect();
    let summary = serde_json::to_vec(&Summary {
        schema: "datalog-result-summary.v1",
        source_id: plan.source_id(),
        rounds: evaluation.rounds,
        derived: evaluation.derived,
        probes: evaluation.probes,
        lookups: evaluation.lookups,
        candidates: evaluation.candidates,
        relations,
    })
    .unwrap();
    show("summary", &summary);

    let rows = plan.rows(&workspace, 1).unwrap();
    let page = serde_json::to_vec(&Page {
        schema: "datalog-relation-page.v1",
        relation: 1,
        arity: 2,
        start: 0,
        total: (rows.len() / 2) as u32,
        tuples: rows.chunks_exact(2).map(<[u32]>::to_vec).collect(),
    })
    .unwrap();
    show("page", &page);

    let source = datalog_record::Source::Wire(&program);
    let derivation: DerivationCertificate = plan.certificate(&workspace).unwrap();
    let derivation_json = serde_json::to_vec(&derivation).unwrap();
    show("derivation_certificate", &derivation_json);
    let derivation_record = derivation::check_recorded(source, &derivation, 1 << 16)
        .unwrap()
        .record()
        .clone();
    show(
        "derivation_check_record",
        &serde_json::to_vec(&derivation_record).unwrap(),
    );
    show(
        "derivation_check_request",
        &serde_json::to_vec(&CheckRequest {
            format: "finite-boolean-derivation-certificate.v1",
            certificate: derivation.clone(),
        })
        .unwrap(),
    );
    show(
        "derivation_replay_request",
        &serde_json::to_vec(&ReplayRequest {
            format: "finite-boolean-derivation-certificate.v1",
            record: derivation_record.clone(),
            certificate: derivation.clone(),
        })
        .unwrap(),
    );
    show(
        "derivation_replay_output",
        &serde_json::to_vec(&ReplayOutput {
            schema: "datalog-replay-result.v1",
            confirmed: true,
            record: derivation_record,
        })
        .unwrap(),
    );

    let ranked_certificate: RankedCertificate = plan.ranked_certificate(&workspace).unwrap();
    let ranked_json = serde_json::to_vec(&ranked_certificate).unwrap();
    show("ranked_certificate", &ranked_json);
    let ranked_record = ranked::check_recorded(source, &ranked_certificate, 1 << 16)
        .unwrap()
        .record()
        .clone();
    show(
        "ranked_check_record",
        &serde_json::to_vec(&ranked_record).unwrap(),
    );
    show(
        "ranked_check_request",
        &serde_json::to_vec(&CheckRequest {
            format: "finite-boolean-ranked-certificate.v1",
            certificate: ranked_certificate.clone(),
        })
        .unwrap(),
    );
    show(
        "ranked_replay_request",
        &serde_json::to_vec(&ReplayRequest {
            format: "finite-boolean-ranked-certificate.v1",
            record: ranked_record.clone(),
            certificate: ranked_certificate.clone(),
        })
        .unwrap(),
    );
    show(
        "ranked_replay_output",
        &serde_json::to_vec(&ReplayOutput {
            schema: "datalog-replay-result.v1",
            confirmed: true,
            record: ranked_record,
        })
        .unwrap(),
    );

    let runs: RankedRunsCertificate = plan.ranked_runs_certificate(&workspace).unwrap();
    show(
        "ranked_runs_certificate",
        &serde_json::to_vec(&runs).unwrap(),
    );
    let runs_record = ranked::check_runs_recorded(source, &runs, 1 << 16)
        .unwrap()
        .record()
        .clone();
    show(
        "ranked_runs_check_record",
        &serde_json::to_vec(&runs_record).unwrap(),
    );
    show(
        "ranked_runs_check_request",
        &serde_json::to_vec(&CheckRequest {
            format: "finite-boolean-ranked-runs-certificate.v1",
            certificate: runs.clone(),
        })
        .unwrap(),
    );
    show(
        "ranked_runs_replay_request",
        &serde_json::to_vec(&ReplayRequest {
            format: "finite-boolean-ranked-runs-certificate.v1",
            record: runs_record.clone(),
            certificate: runs.clone(),
        })
        .unwrap(),
    );
    show(
        "ranked_runs_replay_output",
        &serde_json::to_vec(&ReplayOutput {
            schema: "datalog-replay-result.v1",
            confirmed: true,
            record: runs_record,
        })
        .unwrap(),
    );

    let round_blocks = plan.ranked_round_blocks(&workspace).unwrap();
    println!("round_blocks_hex={}", hex(&round_blocks));
    let blocks_record = ranked::check_round_blocks_recorded(source, &round_blocks, 1 << 16)
        .unwrap()
        .record()
        .clone();
    show(
        "round_blocks_check_record",
        &serde_json::to_vec(&blocks_record).unwrap(),
    );
    show(
        "round_blocks_check_request",
        &serde_json::to_vec(&CheckRequest {
            format: "finite-boolean-ranked-round-blocks.v1",
            certificate: round_blocks.clone(),
        })
        .unwrap(),
    );
    show(
        "round_blocks_replay_request",
        &serde_json::to_vec(&ReplayRequest {
            format: "finite-boolean-ranked-round-blocks.v1",
            record: blocks_record.clone(),
            certificate: round_blocks.clone(),
        })
        .unwrap(),
    );
    show(
        "round_blocks_replay_output",
        &serde_json::to_vec(&ReplayOutput {
            schema: "datalog-replay-result.v1",
            confirmed: true,
            record: blocks_record,
        })
        .unwrap(),
    );

    let mut bad = program;
    bad.schema = "not-a-datalog-program".to_owned();
    let bad_bytes = serde_json::to_vec(&bad).unwrap();
    show("refusal_program", &bad_bytes);
    let refusal_error = Demand::builder(bad).build().unwrap_err();
    let reason = match refusal_error {
        ergodis_contract::rule_contract::Error::Schema => "schema",
        other => panic!("expected schema refusal, got {other:?}"),
    };
    let refusal = serde_json::to_vec(&RefusalSummary {
        schema: "datalog-module-refusal.v1",
        refusal: Some(RefusalRecord {
            schema: "datalog-module-refusal.v1",
            operation: "prepare",
            status: 1,
            refusal: ContractRefusal {
                kind: "contract",
                reason,
            },
        }),
    })
    .unwrap();
    show("refusal", &refusal);
}
