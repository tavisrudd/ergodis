use ergodis_contract::datalog::{
    admit_prepared, encode_prepared, Admitted, PreparedAtom, PreparedRelation, PreparedRule,
    PreparedSource, Slot,
};
use ergodis_contract::ranked::{
    encode_ranked_round_blocks, RankRun, RankedCertificate, RankedRelation, RankedRunsCertificate,
    RankedRunsRelation, RANKED_RUNS_SCHEMA, RANKED_SCHEMA,
};

pub struct FactModel {
    pub admitted: Admitted,
    pub prepared: Vec<u8>,
    pub ordinary: RankedCertificate,
    pub runs: RankedRunsCertificate,
    pub blocks: Vec<u8>,
}

/// Borrow the same fixture declarations without encoding or admitting them.
pub fn with_fact_source<T>(
    domain: u32,
    facts: &[u32],
    seed: &[u32],
    run: impl FnOnce(PreparedSource<'_>) -> T,
) -> T {
    let relations = [
        PreparedRelation {
            name: "r",
            arity: 1,
            input: false,
        },
        PreparedRelation {
            name: "seed",
            arity: 1,
            input: true,
        },
    ];
    let slots = [Slot::Variable(0)];
    let body = [PreparedAtom {
        relation: 1,
        slots: &slots,
    }];
    let rules = [PreparedRule {
        head: PreparedAtom {
            relation: 0,
            slots: &slots,
        },
        body: &body,
        variables: 1,
    }];
    run(PreparedSource {
        domain,
        relations: &relations,
        rules: &rules,
        facts: &[facts, seed],
    })
}

/// Source facts in the derived relation precede the rows copied from seed.
pub fn fact_model(domain: u32, facts: &[u32], seed: &[u32]) -> FactModel {
    let admitted = with_fact_source(domain, facts, seed, |source| {
        admit_prepared(&source).unwrap()
    });
    let prepared = encode_prepared(&admitted).unwrap();
    let mut tuples: Vec<u32> = seed
        .iter()
        .copied()
        .filter(|value| !facts.contains(value))
        .collect();
    tuples.sort_unstable();
    tuples.dedup();
    let count = tuples.len();
    let ordinary = RankedCertificate {
        schema: RANKED_SCHEMA.to_owned(),
        source_id: admitted.source_id(),
        relations: vec![
            RankedRelation {
                tuples: tuples.clone(),
                ranks: vec![1; count],
            },
            RankedRelation {
                tuples: Vec::new(),
                ranks: Vec::new(),
            },
        ],
    };
    let runs = RankedRunsCertificate {
        schema: RANKED_RUNS_SCHEMA.to_owned(),
        source_id: admitted.source_id(),
        relations: vec![
            RankedRunsRelation {
                tuples,
                runs: if count == 0 {
                    Vec::new()
                } else {
                    vec![RankRun {
                        rank: 1,
                        count: count as u32,
                    }]
                },
            },
            RankedRunsRelation {
                tuples: Vec::new(),
                runs: Vec::new(),
            },
        ],
    };
    let blocks = encode_ranked_round_blocks(&runs, &admitted).unwrap();
    FactModel {
        admitted,
        prepared,
        ordinary,
        runs,
        blocks,
    }
}
