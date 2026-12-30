use super::super::tests::input::recognize_parity_part;
use super::super::tests::{cnf, encode_xor};
use super::*;
use crate::sat::tests::assert_refused;

#[test]
fn mixed_wide_clauses_keep_only_uncovered_normalized_residuals() {
    let mut clauses = Vec::new();
    encode_xor(&[1, 2], 0, &mut clauses);
    clauses.extend([
        vec![1, -2, 3, 4, 5, 6, 7, 8, 9],
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 9],
        vec![3, -3],
        vec![3, 4],
        vec![5, 6],
        vec![-1, -2, 3, 4, 5, 6, 7, 8, 9],
    ]);
    let input = cnf(9, &clauses);
    let (part, events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..32 {
            std::hint::black_box(recognize_parity_part(&input, ParityLimits::default()).unwrap());
        }
        recognize_parity_part(&input, ParityLimits::default()).unwrap()
    });
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
    assert_eq!(part.rows().len(), 1);
    assert_eq!(part.residual_ordinals(), &[3, 5, 6, 7]);
    assert_eq!(part.residual_clause(0), &[1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(part.residual_clause(1), &[3, 4]);
    assert_eq!(part.residual_clause(2), &[5, 6]);
    assert_eq!(part.residual_clause(3), &[-1, -2, 3, 4, 5, 6, 7, 8, 9]);
    assert_quadratic(&cnf(9, &clauses));
    assert!(recognize_parity_part(b"p cnf 2 2\n1 2 0\n3 0\n", ParityLimits::default()).is_err());
}

#[test]
fn tautologies_and_wide_clauses_keep_main_residuals() {
    let mut clauses = Vec::new();
    encode_xor(&[1, 2], 0, &mut clauses);
    clauses.extend([
        vec![4, -4, 3],
        vec![1, -2, 3, 4, 5, 6, 7, 8, 9],
        vec![10, 3, 4, 5, 6, 7, -8, 9, 8, 2],
        vec![9, 8, 7, 6, 5, 9, 8, 7, 6, 5],
        vec![-1, -2, 3, 4, 5, 6, 7, 8, 9, 10],
        vec![3, 4],
        vec![10, 9, 8, 7, 6, 5, 4, 3, -2, -1],
    ]);
    let part = recognize_parity_part(&cnf(10, &clauses), ParityLimits::default()).unwrap();
    assert_eq!((part.variables(), part.clauses()), (10, 9));
    assert_eq!(part.rows().len(), 1);
    assert_eq!(part.clause_ids(), &[0, 1]);
    assert_eq!(part.residual_ordinals(), &[5, 6, 7, 8]);
    assert_eq!(part.residual_clause(0), &[5, 6, 7, 8, 9]);
    assert_eq!(part.residual_clause(1), &[-1, -2, 3, 4, 5, 6, 7, 8, 9, 10]);
    assert_eq!(part.residual_clause(2), &[3, 4]);
    assert_eq!(part.residual_clause(3), &[-1, -2, 3, 4, 5, 6, 7, 8, 9, 10]);
}

fn assert_quadratic(input: &[u8]) -> Vec<bool> {
    let part = recognize_parity_part(input, ParityLimits::default()).unwrap();
    let mut clauses = Vec::new();
    let (variables, _) =
        ergodis_sat_test_support::scan_dimacs_clauses::<StructuredSatError>(input, |clause| {
            clauses.push(ergodis_sat::cnf::normalize_clause(clause).map(<[i32]>::to_vec));
            Ok(())
        })
        .unwrap();
    let mut records = Vec::new();
    for (i, clause) in clauses.iter().enumerate() {
        if let Some(clause) = clause.as_ref().filter(|c| c.len() <= 8) {
            records.push(clause_record!(clause, i as u32));
        }
    }
    let mut rows = Vec::new();
    let mut ids = Vec::new();
    let mut covered = vec![false; clauses.len()];
    let mut scratch = vec![0_u32; records.len().min(usize::from(u16::MAX)) * 2];
    group_clauses(
        &mut records,
        &mut rows,
        &mut ids,
        &mut covered,
        &mut scratch,
    );
    let index = SubsumptionIndex::new(&rows, variables as usize);
    assert_eq!(
        index.rows.len(),
        rows.iter().filter(|row| row.width != 0).count()
    );
    let expected: Vec<_> = clauses
        .iter()
        .enumerate()
        .filter_map(|(i, clause)| {
            clause
                .as_ref()
                .filter(|clause| {
                    if covered[i] {
                        return false;
                    }
                    let full_width = index.implies(&rows, clause, clause.len());
                    assert_eq!(
                        full_width,
                        records
                            .iter()
                            .any(|r| covered[r.ordinal as usize] && record_implies!(r, clause))
                    );
                    !full_width
                })
                .map(|c| (i as u32, c.as_slice()))
        })
        .collect();
    assert_eq!(part.rows(), rows);
    assert_eq!(part.clause_ids(), ids);
    assert_eq!(part.residual_ordinals().len(), expected.len());
    for (j, &(ordinal, clause)) in expected.iter().enumerate() {
        assert_eq!(part.residual_ordinals()[j], ordinal);
        assert_eq!(part.residual_clause(j), clause);
    }
    covered
}

#[test]
fn covered_duplicates_at_both_ordinal_positions_match_full_width_residuals() {
    for duplicate_ordinal in [0, 3] {
        let mut clauses = Vec::new();
        encode_xor(&[1, 2], 0, &mut clauses);
        let duplicate = clauses[0].clone();
        clauses.push(vec![1, 3]);
        clauses.insert(duplicate_ordinal, duplicate.clone());
        assert_eq!(
            clauses
                .iter()
                .filter(|clause| **clause == duplicate)
                .count(),
            2
        );
        let input = cnf(3, &clauses);
        let covered = assert_quadratic(&input);
        for (ordinal, clause) in clauses.iter().enumerate() {
            if clause == &duplicate {
                assert!(
                    covered[ordinal],
                    "duplicate at ordinal {ordinal} is uncovered"
                );
            }
        }
        let part = recognize_parity_part(&input, ParityLimits::default()).unwrap();
        assert_eq!(part.residual_ordinals().len(), 1);
        assert_eq!(part.residual_clause(0), &[1, 3]);
    }
}

#[test]
fn indexed_subsumption_matches_quadratic_on_random_mixed_inputs() {
    use proptest::{prelude::*, strategy::ValueTree, test_runner::TestRunner};
    let mut runner = TestRunner::deterministic();
    for trial in 0..256 {
        let mut clauses =
            proptest::collection::vec(proptest::collection::vec(-24_i32..=24, 1..12), 0..60)
                .new_tree(&mut runner)
                .unwrap()
                .current();
        for clause in &mut clauses {
            clause.retain(|&v| v != 0);
        }
        let support = proptest::collection::btree_set(1_u32..=24, 1..=8)
            .new_tree(&mut runner)
            .unwrap()
            .current();
        let support = support.into_iter().collect::<Vec<_>>();
        encode_xor(&support, (trial % 2) as u8, &mut clauses);
        assert_quadratic(&cnf(24, &clauses));
        clauses.extend(clauses.clone());
        let clauses = Just(clauses)
            .prop_shuffle()
            .new_tree(&mut runner)
            .unwrap()
            .current();
        assert_quadratic(&cnf(24, &clauses));
    }
    for clauses in [
        vec![],
        vec![vec![]],
        vec![vec![1], vec![1, -2], vec![2, -2]],
    ] {
        assert_quadratic(&cnf(2, &clauses));
    }
}

#[test]
fn row_index_keeps_unrelated_units_out_of_query_and_allocates_nothing() {
    let rows: Vec<_> = (1..=1024)
        .map(|v| ParityRow {
            support: [v, 0, 0, 0, 0, 0, 0, 0],
            clause_start: 0,
            width: 1,
            rhs: 1,
        })
        .collect();
    let index = SubsumptionIndex::new(&rows, 1024);
    assert_eq!(index.starts[1024] - index.starts[1023], 1);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..64 {
            assert!(index.implies(&rows, &[1024], 1));
            assert!(!index.implies(&rows, &[-1024], 1));
        }
    });
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
}

#[test]
fn workspace_admission_keeps_a_fixed_record_allowance() {
    let input = b"p cnf 2 1\n1 0\n";
    let result = recognize_parity_part(
        input,
        ParityLimits {
            workspace_bytes: 292,
            ..ParityLimits::default()
        },
    );
    assert_refused(result, Resource::WorkspaceBytes, 292);
    let result = recognize_parity_part(b"p cnf 65535 0\n", ParityLimits::default());
    assert_refused(result, Resource::Variables, 65_534);
    assert!(recognize_parity_part(b"p cnf 65534 0\n", ParityLimits::default()).is_ok());
    let part = recognize_parity_part(
        input,
        ParityLimits {
            workspace_bytes: 293,
            ..ParityLimits::default()
        },
    )
    .unwrap();
    assert_eq!(part.rows()[0].support[0], 1);
}

#[test]
fn residual_storage_follows_selected_literals_instead_of_source_padding() {
    let mut source = b"c ".to_vec();
    source.resize(65_536, b'x');
    source.push(b'\n');
    source.extend(cnf(2, &[vec![1, -2]]));
    let formula = Cnf::parse(&source, ParityLimits::default().input_bytes).unwrap();
    let (part, peak) = ergodis_test_alloc::peak_bytes(|| {
        super::recognize_parity_part(&formula, ParityLimits::default()).unwrap()
    });
    assert_eq!(part.residual_ordinals(), &[0]);
    assert_eq!(part.residual_clause(0), &[1, -2]);
    assert!(peak < 4096, "residual preparation reserved {peak} bytes");
}

#[test]
fn equal_width_near_matches_remain_residual_but_wider_supersets_do_not() {
    let mut clauses = Vec::new();
    encode_xor(&[1, 2], 0, &mut clauses);
    clauses.extend([vec![1, 2], vec![1, -3], vec![1, -2, 3]]);
    let part = recognize_parity_part(&cnf(3, &clauses), ParityLimits::default()).unwrap();
    assert_eq!(part.rows().len(), 1);
    assert_eq!(part.clause_ids(), &[0, 1]);
    assert_eq!(part.residual_ordinals(), &[2, 3]);
    assert_eq!(part.residual_clause(0), &[1, 2]);
    assert_eq!(part.residual_clause(1), &[1, -3]);
}
