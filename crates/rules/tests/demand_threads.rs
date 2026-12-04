//! A plan prepared on several threads is the plan prepared on one.
//!
//! With the `parallel` feature, a prepared source's identity is hashed on a
//! thread of its own and a large static index is counted and placed by
//! several workers. Neither may change anything a caller can observe: the
//! identity, the rows, the work counts, the certificate and the encoding are
//! compared here against the one-thread plan. Without the feature the thread
//! count is accepted and ignored, so the same comparisons hold trivially.

use ergodis_contract::datalog::{
    PreparedAtom, PreparedRelation, PreparedRule, PreparedSource, Slot,
};
use ergodis_rules::Demand;

/// `rows` distinct pairs over `domain`, sorted unless `shuffle`, whose second
/// column is skewed toward small values as package dependencies are.
fn pairs(rows: usize, domain: u32, shuffle: bool) -> Vec<u32> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut keys: Vec<u64> = (0..rows)
        .map(|_| {
            let p = next() % u64::from(domain);
            let draw = next();
            let q = if draw % 4 == 0 {
                (draw >> 8) % 32
            } else {
                (draw >> 8) % u64::from(domain)
            };
            (p << 32) | q
        })
        .collect();
    keys.sort_unstable();
    keys.dedup();
    if shuffle {
        for i in (1..keys.len()).rev() {
            keys.swap(i, (next() % (i as u64 + 1)) as usize);
        }
    }
    keys.iter()
        .flat_map(|&key| [(key >> 32) as u32, key as u32])
        .collect()
}

/// Build, evaluate and certify `source` on `threads` threads, and return
/// everything a caller can read of the result.
fn observe(
    source: &PreparedSource<'_>,
    output: u32,
    threads: usize,
    prepare_proofs: bool,
) -> (
    [u8; 32],
    ergodis_rules::demand::Evaluation,
    Vec<u32>,
    ergodis_contract::derivation::DerivationCertificate,
    Vec<u8>,
) {
    let builder = Demand::prepared_builder(source)
        .max_rows(1 << 22)
        .threads(threads);
    let builder = if prepare_proofs {
        builder.prepare_proofs()
    } else {
        builder
    };
    let plan = builder.build().unwrap();
    let mut workspace = plan.workspace().unwrap();
    let evaluation = plan.evaluate_into(&mut workspace).unwrap();
    let rows = plan.rows(&workspace, output).unwrap().to_vec();
    let certificate = plan.certificate(&workspace).unwrap();
    let encoding = plan.prepared_encoding().unwrap();
    (plan.source_id(), evaluation, rows, certificate, encoding)
}

/// The blast radius over a dependency relation large enough for the parallel
/// index build: `depends` has one direct index and no live step scans it, so
/// it is stored in index order (the tuple-placing sort).
#[test]
fn the_blast_radius_is_the_same_on_every_thread_count() {
    let domain = 200_000u32;
    for shuffle in [false, true] {
        let depends = pairs(400_000, domain, shuffle);
        let vulnerable = [3u32, 17];
        let relations = [
            PreparedRelation {
                name: "depends",
                arity: 2,
                input: true,
            },
            PreparedRelation {
                name: "vulnerable",
                arity: 1,
                input: true,
            },
            PreparedRelation {
                name: "affected",
                arity: 1,
                input: false,
            },
        ];
        let p = [Slot::Variable(0)];
        let pq = [Slot::Variable(0), Slot::Variable(1)];
        let q = [Slot::Variable(1)];
        let seed = [PreparedAtom {
            relation: 1,
            slots: &p,
        }];
        let step = [
            PreparedAtom {
                relation: 0,
                slots: &pq,
            },
            PreparedAtom {
                relation: 2,
                slots: &q,
            },
        ];
        let head = PreparedAtom {
            relation: 2,
            slots: &p,
        };
        let rules = [
            PreparedRule {
                head,
                body: &seed,
                variables: 1,
            },
            PreparedRule {
                head,
                body: &step,
                variables: 2,
            },
        ];
        let facts: [&[u32]; 3] = [&depends, &vulnerable, &[]];
        let source = PreparedSource {
            domain,
            relations: &relations,
            rules: &rules,
            facts: &facts,
        };
        let one = observe(&source, 2, 1, false);
        assert!(one.1.derived > 1000, "the radius is not trivial");
        for threads in [1, 2, 3, 8] {
            for prepare_proofs in [false, true] {
                assert!(
                    observe(&source, 2, threads, prepare_proofs) == one,
                    "{threads} threads, proof preparation {prepare_proofs}"
                );
            }
        }
    }
}

/// Two hops over the same relation: `depends` is scanned as a delta, so its
/// index on the first column holds row numbers (the row-placing sort).
#[test]
fn two_hops_are_the_same_on_every_thread_count() {
    let domain = 300_000u32;
    let depends = pairs(300_000, domain, false);
    let relations = [
        PreparedRelation {
            name: "depends",
            arity: 2,
            input: true,
        },
        PreparedRelation {
            name: "two",
            arity: 2,
            input: false,
        },
    ];
    let pq = [Slot::Variable(0), Slot::Variable(1)];
    let qr = [Slot::Variable(1), Slot::Variable(2)];
    let pr = [Slot::Variable(0), Slot::Variable(2)];
    let body = [
        PreparedAtom {
            relation: 0,
            slots: &pq,
        },
        PreparedAtom {
            relation: 0,
            slots: &qr,
        },
    ];
    let rules = [PreparedRule {
        head: PreparedAtom {
            relation: 1,
            slots: &pr,
        },
        body: &body,
        variables: 3,
    }];
    let facts: [&[u32]; 2] = [&depends, &[]];
    let source = PreparedSource {
        domain,
        relations: &relations,
        rules: &rules,
        facts: &facts,
    };
    let one = observe(&source, 1, 1, false);
    assert!(one.1.derived > 1000, "the join is not trivial");
    for threads in [1, 2, 4] {
        for prepare_proofs in [false, true] {
            assert!(
                observe(&source, 1, threads, prepare_proofs) == one,
                "{threads} threads, proof preparation {prepare_proofs}"
            );
        }
    }
}
