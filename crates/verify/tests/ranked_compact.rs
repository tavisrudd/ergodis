use ergodis_contract::datalog::{
    self, admit_prepared, encode_prepared, AdmissionRefusal, Admitted, PreparedAtom,
    PreparedRelation, PreparedRule, PreparedSource, Slot, DATALOG_SCHEMA,
};
use ergodis_contract::ranked::{
    self as ranked_contract, encode_ranked_round_blocks, RankRun, RankedCertificate,
    RankedCompactError, RankedRelation, RankedRunsCertificate, RankedRunsRelation, Rejection,
    RANKED_ROUND_BLOCKS_SCHEMA, RANKED_RUNS_SCHEMA, RANKED_SCHEMA,
};
use ergodis_contract::rule_contract::{Atom, Fact, Program, Relation, Rule, Term};
use ergodis_verify::datalog_record::{self, RecordField, Source};
use ergodis_verify::ranked;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[path = "support/ranked_facts.rs"]
mod ranked_facts;

#[test]
#[ignore = "instruction-count and profile driver"]
fn compact_fact_check_profile() {
    use std::io::Write;
    let model = std::env::var("RANKED_MODEL").unwrap_or_else(|_| "sparse".to_owned());
    let format = std::env::var("RANKED_FORMAT").unwrap_or_else(|_| "runs".to_owned());
    let repetitions: usize = std::env::var("RANKED_REPETITIONS")
        .unwrap_or_else(|_| "128".to_owned())
        .parse()
        .unwrap();
    let size = match model.as_str() {
        "sparse" => 512,
        "small" => 2,
        _ => panic!("unknown model"),
    };
    let domain = if model == "sparse" { 65_537 } else { 16 };
    let fixture = ranked_facts::fact_model(
        domain,
        &(0..size).collect::<Vec<_>>(),
        &(size..2 * size).collect::<Vec<_>>(),
    );
    let expected =
        ranked::check_admitted_bounded(&fixture.admitted, &fixture.ordinary, 65_536).unwrap();
    let source = Source::Prepared(&fixture.prepared);
    let check = || {
        match format.as_str() {
            "runs" => ranked::check_runs_recorded(source, &fixture.runs, 65_536),
            "blocks" => ranked::check_round_blocks_recorded(source, &fixture.blocks, 65_536),
            _ => panic!("unknown format"),
        }
        .unwrap()
    };
    let verified = check();
    assert_eq!(verified.relations(), &expected);
    let mut sink = std::io::sink();
    for _ in 0..repetitions {
        let verified = std::hint::black_box(check());
        assert_eq!(verified.relations(), &expected);
        sink.write_all(std::hint::black_box(&fixture.blocks))
            .unwrap();
        sink.flush().unwrap();
    }
    println!(
        "{}",
        serde_json::json!({
            "model": model, "format": format, "repetitions": repetitions,
            "relations": expected, "record": verified.record(),
            "clock": "check and canonical round-block output; JSON outside",
            "output_bytes": fixture.blocks.len(),
        })
    );
}

fn path_program() -> Program {
    let variable = |name: &str| Term::Variable(name.to_owned());
    let atom = |relation: &str, terms: Vec<Term>| Atom {
        relation: relation.to_owned(),
        terms,
    };
    let x = variable("x");
    let y = variable("y");
    let z = variable("z");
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
        ],
        rules: vec![
            Rule {
                head: atom("path", vec![x.clone(), y.clone()]),
                body: vec![atom("edge", vec![x.clone(), y.clone()])],
            },
            Rule {
                head: atom("path", vec![x.clone(), z.clone()]),
                body: vec![atom("path", vec![x, y.clone()]), atom("edge", vec![y, z])],
            },
        ],
        symmetries: Vec::new(),
    }
}

fn prepared_path_source() -> (Admitted, Vec<u8>) {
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
    let edge_xy_slots = [Slot::Variable(0), Slot::Variable(1)];
    let path_xy_slots = [Slot::Variable(0), Slot::Variable(1)];
    let path_xz_slots = [Slot::Variable(0), Slot::Variable(2)];
    let edge_yz_slots = [Slot::Variable(1), Slot::Variable(2)];
    let direct_body = [PreparedAtom {
        relation: 0,
        slots: &edge_xy_slots,
    }];
    let recursive_body = [
        PreparedAtom {
            relation: 1,
            slots: &path_xy_slots,
        },
        PreparedAtom {
            relation: 0,
            slots: &edge_yz_slots,
        },
    ];
    let rules = [
        PreparedRule {
            head: PreparedAtom {
                relation: 1,
                slots: &path_xy_slots,
            },
            body: &direct_body,
            variables: 2,
        },
        PreparedRule {
            head: PreparedAtom {
                relation: 1,
                slots: &path_xz_slots,
            },
            body: &recursive_body,
            variables: 3,
        },
    ];
    let edge_facts = [0, 1, 1, 2];
    let facts: [&[u32]; 2] = [&edge_facts, &[]];
    let admitted = admit_prepared(&PreparedSource {
        domain: 4,
        relations: &relations,
        rules: &rules,
        facts: &facts,
    })
    .unwrap();
    let bytes = encode_prepared(&admitted).unwrap();
    (admitted, bytes)
}

fn certificates(source_id: [u8; 32]) -> (RankedCertificate, RankedRunsCertificate) {
    // The first run is intentionally reverse packed-key order. JSON runs keep
    // this order; the binary encoder sorts tuples within each rank run.
    let tuples = vec![1, 2, 0, 1, 0, 2];
    (
        RankedCertificate {
            schema: RANKED_SCHEMA.to_owned(),
            source_id,
            relations: vec![
                RankedRelation {
                    tuples: Vec::new(),
                    ranks: Vec::new(),
                },
                RankedRelation {
                    tuples: tuples.clone(),
                    ranks: vec![1, 1, 2],
                },
            ],
        },
        RankedRunsCertificate {
            schema: RANKED_RUNS_SCHEMA.to_owned(),
            source_id,
            relations: vec![
                RankedRunsRelation {
                    tuples: Vec::new(),
                    runs: Vec::new(),
                },
                RankedRunsRelation {
                    tuples,
                    runs: vec![RankRun { rank: 1, count: 2 }, RankRun { rank: 2, count: 1 }],
                },
            ],
        },
    )
}

fn append_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn tuple_sets(rows: &[Vec<u32>], arities: &[u8]) -> Vec<BTreeSet<Vec<u32>>> {
    rows.iter()
        .zip(arities)
        .map(|(values, &arity)| {
            values
                .chunks_exact(usize::from(arity))
                .map(<[u32]>::to_vec)
                .collect()
        })
        .collect()
}

fn run_claims(
    certificate: &RankedRunsCertificate,
    arities: &[u8],
) -> BTreeMap<(u32, Vec<u32>), u32> {
    let mut claims = BTreeMap::new();
    for (relation, listed) in certificate.relations.iter().enumerate() {
        let arity = usize::from(arities[relation]);
        let mut offset = 0usize;
        for run in &listed.runs {
            let end = offset + run.count as usize * arity;
            for tuple in listed.tuples[offset..end].chunks_exact(arity) {
                claims.insert((relation as u32, tuple.to_vec()), run.rank);
            }
            offset = end;
        }
        assert_eq!(offset, listed.tuples.len());
    }
    claims
}

#[test]
fn compact_formats_match_ranked_checks_for_wire_prepared_and_sparse_stores() {
    let program = path_program();
    let wire_admitted = datalog::admit(&program).unwrap();
    let (prepared_admitted, prepared) = prepared_path_source();
    let (ranked_v1, runs) = certificates(wire_admitted.source_id());
    let (prepared_v1, prepared_runs) = certificates(prepared_admitted.source_id());
    let round_blocks = encode_ranked_round_blocks(&runs, &wire_admitted).unwrap();
    let prepared_round_blocks =
        encode_ranked_round_blocks(&prepared_runs, &prepared_admitted).unwrap();
    let arities = [2, 2];

    let expected = ranked::check(Source::Wire(&program), &ranked_v1).unwrap();
    let expected_prepared = ranked::check(Source::Prepared(&prepared), &prepared_v1).unwrap();
    assert_eq!(
        tuple_sets(&expected_prepared, &arities),
        tuple_sets(&expected, &arities)
    );
    assert_eq!(
        ranked::check_runs(Source::Wire(&program), &runs).unwrap(),
        expected
    );
    assert_eq!(
        tuple_sets(
            &ranked::check_runs(Source::Prepared(&prepared), &prepared_runs).unwrap(),
            &arities
        ),
        tuple_sets(&expected, &arities)
    );
    assert_eq!(
        ranked::check_runs_admitted(&wire_admitted, &runs).unwrap(),
        expected
    );
    assert_eq!(
        ranked::check_runs_bounded(Source::Wire(&program), &runs, 0).unwrap(),
        expected
    );
    assert_eq!(
        tuple_sets(
            &ranked::check_runs_bounded(Source::Prepared(&prepared), &prepared_runs, u64::MAX)
                .unwrap(),
            &arities
        ),
        tuple_sets(&expected, &arities)
    );

    let binary = ranked::check_round_blocks(Source::Wire(&program), &round_blocks).unwrap();
    assert_eq!(
        tuple_sets(&binary, &arities),
        tuple_sets(&expected, &arities),
        "binary run sorting preserves the final relation sets"
    );
    assert_eq!(
        tuple_sets(
            &ranked::check_round_blocks(Source::Prepared(&prepared), &prepared_round_blocks)
                .unwrap(),
            &arities
        ),
        tuple_sets(&binary, &arities)
    );
    assert_eq!(
        ranked::check_round_blocks_admitted(&wire_admitted, &round_blocks).unwrap(),
        binary
    );
    assert_eq!(
        tuple_sets(
            &ranked::check_round_blocks_bounded(
                Source::Prepared(&prepared),
                &prepared_round_blocks,
                0,
            )
            .unwrap(),
            &arities
        ),
        tuple_sets(&expected, &arities)
    );
    assert_eq!(
        ranked::check_round_blocks_bounded(Source::Wire(&program), &round_blocks, u64::MAX)
            .unwrap(),
        binary
    );

    let mut binary_claims = BTreeMap::new();
    ranked_contract::visit_ranked_round_blocks(
        &round_blocks,
        &wire_admitted,
        |relation, rank, tuple| {
            binary_claims.insert((relation, tuple.to_vec()), rank);
            Ok::<_, ()>(())
        },
    )
    .unwrap();
    assert_eq!(binary_claims, run_claims(&runs, &arities));

    let mut prepared_binary_claims = BTreeMap::new();
    ranked_contract::visit_ranked_round_blocks(
        &prepared_round_blocks,
        &prepared_admitted,
        |relation, rank, tuple| {
            prepared_binary_claims.insert((relation, tuple.to_vec()), rank);
            Ok::<_, ()>(())
        },
    )
    .unwrap();
    assert_eq!(prepared_binary_claims, run_claims(&prepared_runs, &arities));
}

#[test]
fn compact_records_replay_and_refusals_never_issue_records() {
    let program = path_program();
    let wire_admitted = datalog::admit(&program).unwrap();
    let (prepared_admitted, prepared) = prepared_path_source();
    let (_, runs) = certificates(wire_admitted.source_id());
    let (_, prepared_runs) = certificates(prepared_admitted.source_id());
    let round_blocks = encode_ranked_round_blocks(&prepared_runs, &prepared_admitted).unwrap();

    let verified_runs = ranked::check_runs_recorded(Source::Wire(&program), &runs, 0).unwrap();
    let runs_record = verified_runs.record().clone();
    assert_eq!(runs_record.certificate_schema, RANKED_RUNS_SCHEMA);
    assert_eq!(
        runs_record.certificate,
        datalog_record::ranked_runs_digest(&runs)
    );
    let mut expected_runs_digest = Sha256::new();
    expected_runs_digest.update(RANKED_RUNS_SCHEMA.as_bytes());
    expected_runs_digest.update([0]);
    expected_runs_digest.update(serde_json::to_vec(&runs).unwrap());
    let expected_runs_digest: [u8; 32] = expected_runs_digest.finalize().into();
    assert_eq!(runs_record.certificate, expected_runs_digest);
    assert!(
        datalog_record::replay_ranked_runs(Source::Wire(&program), &runs, &runs_record, 0).is_ok()
    );

    let verified_blocks =
        ranked::check_round_blocks_recorded(Source::Prepared(&prepared), &round_blocks, 0).unwrap();
    let blocks_record = verified_blocks.record().clone();
    assert_eq!(blocks_record.certificate_schema, RANKED_ROUND_BLOCKS_SCHEMA);
    assert_eq!(
        blocks_record.certificate,
        datalog_record::round_blocks_digest(&round_blocks)
    );
    let mut expected_blocks_digest = Sha256::new();
    expected_blocks_digest.update(RANKED_ROUND_BLOCKS_SCHEMA.as_bytes());
    expected_blocks_digest.update([0]);
    expected_blocks_digest.update(&round_blocks);
    let expected_blocks_digest: [u8; 32] = expected_blocks_digest.finalize().into();
    assert_eq!(blocks_record.certificate, expected_blocks_digest);
    assert!(datalog_record::replay_round_blocks(
        Source::Prepared(&prepared),
        &round_blocks,
        &blocks_record,
        0
    )
    .is_ok());

    let mut changed_runs = prepared_runs.clone();
    for run in &mut changed_runs.relations[1].runs {
        run.rank += 1;
    }
    let changed_blocks = encode_ranked_round_blocks(&changed_runs, &prepared_admitted).unwrap();
    let prepared_runs_record =
        ranked::check_runs_recorded(Source::Prepared(&prepared), &prepared_runs, 0)
            .unwrap()
            .record()
            .clone();
    assert_eq!(
        datalog_record::replay_ranked_runs(
            Source::Prepared(&prepared),
            &changed_runs,
            &prepared_runs_record,
            0,
        )
        .unwrap_err(),
        datalog_record::ReplayError::Record(RecordField::Certificate)
    );
    assert_eq!(
        datalog_record::replay_round_blocks(
            Source::Prepared(&prepared),
            &changed_blocks,
            &blocks_record,
            0,
        )
        .unwrap_err(),
        datalog_record::ReplayError::Record(RecordField::Certificate)
    );

    let mut wrong_record = blocks_record.clone();
    wrong_record.certificate = [0; 32];
    assert_eq!(
        datalog_record::replay_round_blocks(
            Source::Prepared(&prepared),
            &round_blocks,
            &wrong_record,
            0
        )
        .unwrap_err(),
        datalog_record::ReplayError::Record(RecordField::Certificate)
    );
    let mut changed_bytes = round_blocks.clone();
    changed_bytes.pop();
    assert!(datalog_record::replay_round_blocks(
        Source::Prepared(&prepared),
        &changed_bytes,
        &blocks_record,
        0
    )
    .is_err());
    assert!(
        ranked::check_round_blocks_recorded(Source::Prepared(&prepared), &changed_bytes, 0)
            .is_err()
    );
}

#[test]
fn compact_checkers_refuse_cross_run_duplicates_incomplete_and_unjustified_rows() {
    let program = path_program();
    let admitted = datalog::admit(&program).unwrap();
    let (_, valid) = certificates(admitted.source_id());
    let valid_blocks = encode_ranked_round_blocks(&valid, &admitted).unwrap();

    let mut duplicate = valid.clone();
    duplicate.relations[1].tuples.extend_from_slice(&[0, 1]);
    duplicate.relations[1].runs[1].count += 1;
    assert_eq!(
        ranked::check_runs(Source::Wire(&program), &duplicate).err(),
        Some(Rejection::Duplicate(1, 3))
    );
    let duplicate_blocks = encode_ranked_round_blocks(&duplicate, &admitted).unwrap();
    assert_eq!(
        ranked::check_round_blocks(Source::Wire(&program), &duplicate_blocks).err(),
        Some(Rejection::Duplicate(1, 2))
    );

    let mut incomplete = valid.clone();
    incomplete.relations[1].tuples.truncate(4);
    incomplete.relations[1].runs.pop();
    assert_eq!(
        ranked::check_runs(Source::Wire(&program), &incomplete).err(),
        Some(Rejection::Incomplete(1))
    );
    let incomplete_blocks = encode_ranked_round_blocks(&incomplete, &admitted).unwrap();
    assert_eq!(
        ranked::check_round_blocks(Source::Wire(&program), &incomplete_blocks).err(),
        Some(Rejection::Incomplete(1))
    );

    let mut unjustified = valid.clone();
    unjustified.relations[1].tuples.splice(4..4, [3, 0]);
    unjustified.relations[1].runs[0].count += 1;
    assert_eq!(
        ranked::check_runs(Source::Wire(&program), &unjustified).err(),
        Some(Rejection::Unjustified(1, 2))
    );
    let unjustified_blocks = encode_ranked_round_blocks(&unjustified, &admitted).unwrap();
    assert_eq!(
        ranked::check_round_blocks(Source::Wire(&program), &unjustified_blocks).err(),
        Some(Rejection::Unjustified(1, 2))
    );

    // A well-formed but incomplete byte string above is still a typed refusal;
    // neither recorded entry can return a Verified value on any refusal.
    assert!(
        ranked::check_round_blocks_recorded(Source::Wire(&program), &valid_blocks[..3], 0).is_err()
    );
}

#[test]
fn compact_codec_source_and_relation_mismatches_issue_no_record() {
    let program = path_program();
    let wire_admitted = datalog::admit(&program).unwrap();
    let (prepared_admitted, prepared) = prepared_path_source();
    let (_, runs) = certificates(wire_admitted.source_id());
    let (_, prepared_runs) = certificates(prepared_admitted.source_id());
    let blocks = encode_ranked_round_blocks(&runs, &wire_admitted).unwrap();
    let prepared_blocks = encode_ranked_round_blocks(&prepared_runs, &prepared_admitted).unwrap();

    let mut wrong_run_source = runs.clone();
    wrong_run_source.source_id[0] ^= 1;
    assert_eq!(
        ranked::check_runs(Source::Wire(&program), &wrong_run_source).err(),
        Some(Rejection::Codec(
            ergodis_contract::ranked::RankedCompactError::Binding
        ))
    );
    assert!(ranked::check_runs_recorded(Source::Wire(&program), &wrong_run_source, 0).is_err());

    let mut wrong_source = prepared_blocks;
    wrong_source[RANKED_ROUND_BLOCKS_SCHEMA.len() + 1] ^= 1;
    assert_eq!(
        ranked::check_round_blocks(Source::Prepared(&prepared), &wrong_source).err(),
        Some(Rejection::Codec(
            ergodis_contract::ranked::RankedCompactError::Binding
        ))
    );
    assert!(
        ranked::check_round_blocks_recorded(Source::Prepared(&prepared), &wrong_source, 0).is_err()
    );

    let first_relation = RANKED_ROUND_BLOCKS_SCHEMA.len() + 1 + 32 + 1;
    let mut wrong_relation = blocks;
    assert_eq!(wrong_relation[first_relation], 0);
    wrong_relation[first_relation] = 1;
    assert_eq!(
        ranked::check_round_blocks(Source::Wire(&program), &wrong_relation).err(),
        Some(Rejection::Codec(
            ergodis_contract::ranked::RankedCompactError::RelationOrder
        ))
    );
    assert!(
        ranked::check_round_blocks_recorded(Source::Wire(&program), &wrong_relation, 0).is_err()
    );
}

/// A source the checker cannot admit is refused with admission's own
/// structured reason through every compact entry point, recorded ones
/// included.
#[test]
fn compact_checkers_keep_the_structured_admission_refusal() {
    let program = path_program();
    let admitted = datalog::admit(&program).unwrap();
    let (_, runs) = certificates(admitted.source_id());
    let blocks = encode_ranked_round_blocks(&runs, &admitted).unwrap();
    let mut empty_domain = program.clone();
    empty_domain.domain = 0;
    let reason = AdmissionRefusal::from(datalog::admit(&empty_domain).unwrap_err());
    assert!(matches!(reason, AdmissionRefusal::Budget(_)));
    let refused = Some(Rejection::Admission(reason));
    let source = Source::Wire(&empty_domain);
    assert_eq!(ranked::check_runs(source, &runs).err(), refused);
    assert_eq!(ranked::check_runs_recorded(source, &runs, 0).err(), refused);
    assert_eq!(ranked::check_round_blocks(source, &blocks).err(), refused);
    assert_eq!(
        ranked::check_round_blocks_recorded(source, &blocks, 0).err(),
        refused
    );

    let (_, prepared) = prepared_path_source();
    let truncated = &prepared[..prepared.len() - 1];
    let reason = AdmissionRefusal::from(datalog::decode_prepared(truncated).unwrap_err());
    assert_eq!(
        ranked::check_round_blocks(Source::Prepared(truncated), &blocks).err(),
        Some(Rejection::Admission(reason))
    );
}

#[test]
fn compact_binary_refuses_huge_short_gap_and_bitmap_count_mismatch() {
    let program = path_program();
    let admitted = datalog::admit(&program).unwrap();

    // The run claims 100M tuples but has only one gap byte. The visitor must
    // reject the short payload before the checker creates a relation store.
    let mut short_gap = Vec::new();
    short_gap.extend_from_slice(RANKED_ROUND_BLOCKS_SCHEMA.as_bytes());
    short_gap.push(0);
    short_gap.extend_from_slice(&admitted.source_id());
    append_varint(&mut short_gap, 2); // relations
    append_varint(&mut short_gap, 0); // edge relation
    append_varint(&mut short_gap, 0); // no edge runs
    append_varint(&mut short_gap, 1); // path relation
    append_varint(&mut short_gap, 1); // one run
    append_varint(&mut short_gap, 1); // rank delta
    append_varint(&mut short_gap, 100_000_000);
    short_gap.push(0); // gap encoding
    short_gap.push(0); // one tuple key, followed by a truncated run
    assert!(short_gap.len() < 100);
    assert_eq!(
        ranked::check_round_blocks(Source::Wire(&program), &short_gap).err(),
        Some(Rejection::Codec(RankedCompactError::Truncated))
    );
    assert!(ranked::check_round_blocks_recorded(Source::Wire(&program), &short_gap, 0).is_err());

    // Three gap bytes lose to the two-byte bitmap for this domain. Removing a
    // set bit leaves the declared run count at three and must fail structurally.
    let bitmap_certificate = RankedRunsCertificate {
        schema: RANKED_RUNS_SCHEMA.to_owned(),
        source_id: admitted.source_id(),
        relations: vec![
            RankedRunsRelation {
                tuples: Vec::new(),
                runs: Vec::new(),
            },
            RankedRunsRelation {
                tuples: vec![0, 1, 0, 2, 0, 3],
                runs: vec![RankRun { rank: 1, count: 3 }],
            },
        ],
    };
    let mut bitmap = encode_ranked_round_blocks(&bitmap_certificate, &admitted).unwrap();
    let tag = RANKED_ROUND_BLOCKS_SCHEMA.len() + 1 + 32 + 1 + 2 + 2 + 2;
    assert_eq!(bitmap[tag], 1, "encoder selected the bitmap run tag");
    let bitmap_payload = tag + 1;
    assert_ne!(bitmap[bitmap_payload] & 0x02, 0);
    bitmap[bitmap_payload] &= !0x02; // remove key 1 but retain the count of 3
    assert_eq!(
        ranked::check_round_blocks(Source::Wire(&program), &bitmap).err(),
        Some(Rejection::Codec(RankedCompactError::TupleCoverage))
    );
    assert!(ranked::check_round_blocks_recorded(Source::Wire(&program), &bitmap, 0).is_err());
}
