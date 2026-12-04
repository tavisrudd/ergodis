use super::*;
use ergodis_contract::datalog;
use ergodis_contract::rule_contract::{parse_rules, Program, Relation};

fn program(domain: u32, arity: u8) -> Program {
    Program {
        schema: datalog::DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            Relation {
                name: "edge".to_owned(),
                arity,
                input: true,
            },
            Relation {
                name: "path".to_owned(),
                arity,
                input: false,
            },
        ],
        facts: Vec::new(),
        rules: parse_rules(if arity == 3 {
            "path(x,y,z) :- edge(x,y,z)."
        } else {
            "path(x,y) :- edge(x,y)."
        })
        .unwrap(),
        symmetries: Vec::new(),
    }
}

fn store(admitted: &Admitted, direct_limit: u64) -> RelationStore {
    let mut candidates = vec![Vec::new(); admitted.relations().len()];
    for tuple in tuples(admitted.domain()) {
        let key = tuple.iter().fold(0u64, |key, &v| {
            key * u64::from(admitted.domain()) + u64::from(v)
        });
        candidates[0].push(key);
        candidates[1].push(key);
    }
    let mut store = RelationStore::new(admitted, &mut candidates, direct_limit);
    for tuple in tuples(admitted.domain()) {
        assert!(store.insert(0, &tuple));
    }
    store
}

/// A deterministic subset of the binary universe: every pair whose sum is
/// not two modulo five, so several keys of every column mask are empty and
/// the largest key of each mask is occupied.
fn tuples(domain: u32) -> Vec<Vec<u32>> {
    (0..domain)
        .flat_map(|x| (0..domain).map(move |y| vec![x, y]))
        .filter(|t| (t[0] + t[1]) % 5 != 2)
        .collect()
}

/// The same for arity three, and `tuples` for arity two.
fn subset(domain: u32, arity: u8) -> Vec<Vec<u32>> {
    if arity == 2 {
        return tuples(domain);
    }
    (0..domain)
        .flat_map(|x| (0..domain).flat_map(move |y| (0..domain).map(move |z| vec![x, y, z])))
        .filter(|t| (t[0] + t[1] + t[2]) % 3 != 1)
        .collect()
}

fn pack_with(domain: u32, tuple: &[u32]) -> u64 {
    tuple
        .iter()
        .fold(0u64, |key, &v| key * u64::from(domain) + u64::from(v))
}

/// The presence bitmap answers exactly what the row array answers, on every
/// key of the universe, in both representations and across word boundaries
/// (400 keys is seven bitmap words, 216 is four).
#[test]
fn the_presence_bitmap_and_the_row_array_agree() {
    for (domain, arity) in [(20u32, 2u8), (6, 3)] {
        let admitted = datalog::admit(&program(domain, arity)).unwrap();
        let rows = subset(domain, arity);
        let universe = u64::from(domain).pow(u32::from(arity));
        let mut candidates = vec![Vec::new(); 2];
        for tuple in &rows {
            candidates[0].push(pack_with(domain, tuple));
        }
        for limit in [DIRECT_LIMIT, 0] {
            let mut store = RelationStore::new(&admitted, &mut candidates.clone(), limit);
            // Nothing is present before an insert, anywhere in the universe.
            assert!((0..universe).all(|key| !store.contains(0, key)));
            for tuple in &rows {
                assert!(store.insert(0, tuple));
            }
            for key in 0..universe {
                assert_eq!(
                    store.contains(0, key),
                    store.row_of(0, key).is_some(),
                    "domain {domain} arity {arity} limit {limit} key {key}"
                );
            }
            // The second relation is untouched, then tracks one insert.
            assert!((0..universe).all(|key| !store.contains(1, key)));
            assert!(store.insert(1, &rows[3]));
            let key = pack_with(domain, &rows[3]);
            assert!(store.contains(1, key) && store.row_of(1, key) == Some(0));
            assert_eq!(
                (0..universe).filter(|&k| store.contains(1, k)).count(),
                1,
                "one insert sets one bit"
            );
        }
    }
}

#[test]
fn both_representations_answer_membership_alike() {
    let admitted = datalog::admit(&program(6, 2)).unwrap();
    let direct = store(&admitted, DIRECT_LIMIT);
    let sorted = store(&admitted, 0);
    assert!(matches!(direct.keys[0], Keys::Direct { .. }));
    assert!(matches!(sorted.keys[0], Keys::Sorted { .. }));
    let listed = tuples(6);
    for x in 0..6 {
        for y in 0..6 {
            let tuple = vec![x, y];
            let expected = listed.iter().position(|t| *t == tuple).map(|r| r as u32);
            assert_eq!(direct.row_of(0, direct.pack(&tuple)), expected);
            assert_eq!(sorted.row_of(0, sorted.pack(&tuple)), expected);
            assert_eq!(
                direct.row_of(0, direct.pack(&tuple)).is_some(),
                expected.is_some()
            );
        }
    }
    for row in 0..listed.len() as u32 {
        assert_eq!(direct.tuple(0, row), listed[row as usize].as_slice());
        assert_eq!(sorted.tuple(0, row), listed[row as usize].as_slice());
    }
    assert_eq!(direct.count(0), listed.len() as u32);
    assert_eq!(sorted.count(0), listed.len() as u32);
    assert_eq!(direct.count(1), 0);
}

#[test]
fn a_repeated_tuple_is_refused_by_both_representations() {
    let admitted = datalog::admit(&program(4, 2)).unwrap();
    for limit in [DIRECT_LIMIT, 0] {
        let mut store = store(&admitted, limit);
        assert!(!store.insert(0, &[0, 0]));
        assert!(store.insert(1, &[0, 0]));
        assert!(!store.insert(1, &[0, 0]));
        assert_eq!(store.count(1), 1);
    }
}

#[test]
fn the_sorted_store_splices_an_undeclared_key() {
    let admitted = datalog::admit(&program(4, 2)).unwrap();
    let mut candidates = vec![vec![5u64, 1, 5], Vec::new()];
    let mut store = RelationStore::new(&admitted, &mut candidates, 0);
    assert!(store.insert(0, &[0, 1]));
    // Key 11 was never declared; the store still takes it exactly once.
    assert!(store.insert(0, &[2, 3]));
    assert!(!store.insert(0, &[2, 3]));
    assert_eq!(store.row_of(0, 11), Some(1));
    assert_eq!(store.row_of(0, 5), None);
    assert_eq!(store.tuple(0, 1), &[2, 3]);
}

/// Every bucket of every column mask, against a brute-force scan, in both
/// representations, including empty buckets and the last key.
#[test]
fn csr_buckets_match_a_brute_force_scan() {
    for arity in [2u8, 3] {
        let domain = if arity == 2 { 6 } else { 4 };
        let admitted = datalog::admit(&program(domain, arity)).unwrap();
        let rows: Vec<Vec<u32>> = subset(domain, arity);
        let mut candidates = vec![Vec::new(); 2];
        for tuple in &rows {
            candidates[0].push(pack_with(domain, tuple));
        }
        for limit in [DIRECT_LIMIT, 0] {
            let mut store = RelationStore::new(&admitted, &mut candidates.clone(), limit);
            for tuple in &rows {
                assert!(store.insert(0, tuple));
            }
            let mut indexes = JoinIndexes::new(2, limit);
            let full = store.full_mask(0);
            for mask in 0..=full {
                indexes.build(&store, 0, mask);
                let space = u64::from(domain).pow(mask.count_ones());
                let mut seen = 0usize;
                for key in 0..space {
                    let bucket: Vec<u32> = if mask == full {
                        // A fully bound mask is answered by the store.
                        store.row_of(0, key).into_iter().collect()
                    } else if mask == 0 {
                        // An empty mask scans all rows directly without an index.
                        assert!(indexes.built[JoinIndexes::slot(0, mask)].is_none());
                        (0..store.count(0)).collect()
                    } else {
                        indexes.built[JoinIndexes::slot(0, mask)]
                            .as_ref()
                            .unwrap()
                            .probe(key)
                            .to_vec()
                    };
                    let expected: Vec<u32> = (0..rows.len() as u32)
                        .filter(|&row| {
                            tuple_key(u64::from(domain), mask, &rows[row as usize]) == key
                        })
                        .collect();
                    assert_eq!(bucket, expected, "arity {arity} mask {mask} key {key}");
                    if mask == full {
                        // The bitmap agrees with the brute-force set too.
                        assert_eq!(
                            store.contains(0, key),
                            !expected.is_empty(),
                            "contains: arity {arity} key {key}"
                        );
                    }
                    seen += expected.len();
                }
                assert_eq!(seen, rows.len(), "arity {arity} mask {mask}");
            }
        }
    }
}

#[test]
fn a_fully_bound_probe_reads_the_membership_array() {
    let admitted = datalog::admit(&program(5, 2)).unwrap();
    let rule = &admitted.rules()[0];
    for limit in [DIRECT_LIMIT, 0] {
        let store = store(&admitted, limit);
        let mut indexes = JoinIndexes::new(2, limit);
        let atom = &rule.body[0];
        indexes.build(&store, atom.relation, store.full_mask(atom.relation));
        for x in 0..5u32 {
            for y in 0..5u32 {
                let bindings = [x, y];
                let rows: Vec<u32> = indexes
                    .probe(&store, atom, store.full_mask(atom.relation), &bindings)
                    .iter()
                    .collect();
                let expected: Vec<u32> = store
                    .row_of(atom.relation, store.pack(&[x, y]))
                    .into_iter()
                    .collect();
                assert_eq!(rows, expected);
            }
        }
    }
}

#[test]
#[should_panic(expected = "probed before it was built")]
fn an_unbuilt_index_is_a_checker_bug() {
    let admitted = datalog::admit(&program(4, 2)).unwrap();
    let store = store(&admitted, DIRECT_LIMIT);
    let indexes = JoinIndexes::new(2, DIRECT_LIMIT);
    let atom = &admitted.rules()[0].body[0];
    let _ = indexes.probe(&store, atom, 1, &[0, 0]).len();
}

#[test]
fn the_direct_limit_selects_the_representation() {
    let mut empty = Vec::new();
    assert!(matches!(Keys::new(16, &mut empty, 16), Keys::Direct { .. }));
    assert!(matches!(Keys::new(17, &mut empty, 16), Keys::Sorted { .. }));
}

#[test]
fn aggregate_direct_byte_boundary_steps_down_gracefully() {
    let admitted = datalog::admit(&program(2, 2)).unwrap();
    // Each relation: 16 cell bytes, 8 bitmap bytes, and 24 offset bytes across
    // the two non-empty one-column masks (mask 0 is unmaterialized). Two relations:
    // 96 bytes for full direct (limit = DIRECT_LIMIT), 48 bytes for 1-column direct
    // only (limit = 2), and 0 below 48 bytes.
    for (budget, expected) in [
        (97, DIRECT_LIMIT),
        (96, DIRECT_LIMIT),
        (95, 2),
        (48, 2),
        (47, 0),
    ] {
        let limit = direct_limit_with_budget(&admitted, DIRECT_LIMIT, budget);
        assert_eq!(limit, expected, "budget {budget}");
        let store = store(&admitted, limit);
        for tuple in tuples(2) {
            assert!(store.contains(0, store.pack(&tuple)));
        }
        for mask in 1..store.full_mask(0) {
            let mut indexes = JoinIndexes::new(2, limit);
            indexes.build(&store, 0, mask);
            let index = indexes.built[JoinIndexes::slot(0, mask)].as_ref().unwrap();
            assert_eq!(matches!(index, JoinIndex::Csr { .. }), limit >= 2);
        }
        assert_eq!(matches!(store.keys[0], Keys::Direct { .. }), limit >= 4);
    }
}

#[test]
fn oversized_caller_limit_is_clamped_to_the_checker_ceiling() {
    assert_eq!(clamp_direct_limit(DIRECT_LIMIT + 1), DIRECT_LIMIT);
    assert_eq!(clamp_direct_limit(u64::MAX), DIRECT_LIMIT);
    assert_eq!(clamp_direct_limit(DIRECT_LIMIT - 1), DIRECT_LIMIT - 1);
}
