use super::*;
pub(super) mod input;
use crate::sat::tests::assert_refused;
use input::{
    certify_parity, certify_parity_counted, decide_parity, decide_parity_counted,
    decide_parity_profiled, parity_candidate, verify_parity,
};
use std::fmt::Write;

pub(super) fn cnf(variables: usize, clauses: &[Vec<i32>]) -> Vec<u8> {
    let mut text = format!("p cnf {variables} {}\n", clauses.len());
    for clause in clauses {
        for literal in clause {
            write!(text, "{literal} ").unwrap();
        }
        text.push_str("0\n");
    }
    text.into_bytes()
}

pub(super) fn encode_xor(support: &[u32], rhs: u8, clauses: &mut Vec<Vec<i32>>) {
    for assignment in 0..1_usize << support.len() {
        if assignment.count_ones() as u8 & 1 == rhs {
            continue;
        }
        clauses.push(
            support
                .iter()
                .enumerate()
                .map(|(j, &id)| id as i32 * if assignment & (1 << j) == 0 { 1 } else { -1 })
                .collect(),
        );
    }
}

fn decide(input: &[u8]) -> ParityCertificate {
    let certificate = certify_parity(input, ParityLimits::default())
        .unwrap()
        .unwrap();
    verify_parity(input, &certificate, ParityLimits::default()).unwrap();
    // Witness bytes depend on the elimination schedule; the verdict does not.
    assert_eq!(
        matches!(certificate.witness, ParityWitness::Unsat { .. }),
        reference_refutes(input)
    );
    for mode in [ParityProofMode::Certified, ParityProofMode::ProofFree] {
        let result = decide_parity(input, ParityLimits::default(), mode)
            .unwrap()
            .unwrap();
        if matches!(mode, ParityProofMode::ProofFree) {
            use crate::sat::candidate::Candidate;
            let candidate: Candidate = parity_candidate(input, ParityLimits::default()).unwrap();
            match (&certificate.witness, candidate) {
                (ParityWitness::Sat { assignment }, Candidate::Sat(bits)) => {
                    assert_eq!(bits.len(), certificate.variables as usize);
                    for (i, &bit) in bits.iter().enumerate() {
                        assert_eq!(u64::from(bit), (assignment[i / 64] >> (i % 64)) & 1);
                    }
                }
                (ParityWitness::Unsat { .. }, Candidate::Unsat) => {}
                (_, candidate) => panic!("unexpected candidate {candidate:?}"),
            }
        }
        let (counted, work) = decide_parity_counted(input, ParityLimits::default(), mode).unwrap();
        assert_eq!(counted.as_ref(), Some(&result));
        let (profiled, algebra) =
            decide_parity_profiled(input, ParityLimits::default(), mode).unwrap();
        assert_eq!(profiled.as_ref(), Some(&result));
        assert!(algebra.is_some());
        if matches!(mode, ParityProofMode::ProofFree)
            && matches!(certificate.witness, ParityWitness::Unsat { .. })
        {
            assert_eq!(
                result,
                ParityDecision::UncertifiedUnsat {
                    variables: certificate.variables,
                    clauses: certificate.clauses,
                }
            );
            assert_eq!(work.provenance_word_updates, 0);
        } else {
            assert_eq!(result, ParityDecision::Certified(certificate.clone()));
            if matches!(certificate.witness, ParityWitness::Sat { .. }) {
                assert_eq!(work.provenance_word_updates, 0);
            }
        }
    }
    certificate
}

// The former matrix API as a differential oracle: whether the canonical row
// basis of the grouped rows, eliminated independently, contains 0 = 1.
fn reference_refutes(input: &[u8]) -> bool {
    use crate::Matrix;
    let parsed = Cnf::parse(input, ergodis_sat::cnf::SOURCE_CAP).unwrap();
    let n = parsed.dimensions().variables as usize;
    let rows = parity_rows(&parsed);
    let mut data = vec![0; rows.len() * (n + 1)];
    for (i, row) in rows.iter().enumerate() {
        for &id in &row.support[..row.width as usize] {
            data[i * (n + 1) + id as usize - 1] = 1;
        }
        data[i * (n + 1) + n] = row.rhs;
    }
    let reduced = Matrix::new::<2>(rows.len(), n + 1, data)
        .unwrap()
        .canonical_row_basis::<2>()
        .unwrap();
    (0..reduced.rows())
        .any(|i| reduced.row(i)[n] == 1 && reduced.row(i)[..n].iter().all(|&x| x == 0))
}

#[test]
fn odd_charge_tseitin_refutes_and_even_charge_has_a_model() {
    // Prism graph with two triangles joined by a matching, edges are variables.
    let supports = [
        [1, 3, 7],
        [1, 2, 8],
        [2, 3, 9],
        [4, 6, 7],
        [4, 5, 8],
        [5, 6, 9],
    ];
    for charge in [0, 1] {
        let mut clauses = Vec::new();
        for (i, support) in supports.iter().enumerate() {
            encode_xor(support, if i == 0 { charge } else { 0 }, &mut clauses);
        }
        clauses.reverse();
        for clause in &mut clauses {
            clause.reverse();
        }
        let certificate = decide(&cnf(9, &clauses));
        assert_eq!(
            matches!(certificate.witness, ParityWitness::Unsat { .. }),
            charge == 1
        );
    }
}

#[test]
fn planted_affine_system_retains_free_and_unused_variables() {
    let mut clauses = Vec::new();
    encode_xor(&[2, 4, 7], 1, &mut clauses);
    encode_xor(&[4, 6], 0, &mut clauses);
    encode_xor(&[2, 6, 7], 1, &mut clauses);
    encode_xor(&[1], 1, &mut clauses);
    let certificate = decide(&cnf(8, &clauses));
    assert!(matches!(certificate.witness, ParityWitness::Sat { .. }));
}

#[test]
fn non_xor_and_inconsistent_subsystem_with_residual_are_misses() {
    for inconsistent in [false, true] {
        let mut clauses = vec![vec![1, 2, 3]];
        if inconsistent {
            encode_xor(&[4, 5], 0, &mut clauses);
            encode_xor(&[4, 5], 1, &mut clauses);
        }
        assert!(certify_parity(&cnf(5, &clauses), ParityLimits::default())
            .unwrap()
            .is_none());
    }
}

#[test]
fn duplicates_never_fill_a_missing_pattern() {
    let mut clauses = Vec::new();
    encode_xor(&[1, 2, 3], 1, &mut clauses);
    let missing = clauses.pop().unwrap();
    clauses.push(clauses[0].clone());
    assert!(certify_parity(&cnf(3, &clauses), ParityLimits::default())
        .unwrap()
        .is_none());
    clauses.push(missing);
    decide(&cnf(3, &clauses));
}

#[test]
fn normalization_subsumption_and_complete_group_fast_path() {
    let mut clauses = Vec::new();
    encode_xor(&[1, 2], 0, &mut clauses);
    clauses.push(clauses[0].clone());
    let repeated = clauses[0][0];
    clauses[0].push(repeated);
    clauses.push(vec![3, -3]);
    let input = cnf(4, &clauses);
    let (certificate, work) = certify_parity_counted(&input, ParityLimits::default()).unwrap();
    verify_parity(&input, &certificate.unwrap(), ParityLimits::default()).unwrap();
    assert_eq!(work.subsumption_comparisons, 0);
    clauses.push(vec![1, -2, 3, 4]);
    let input = cnf(4, &clauses);
    let (_, work) = certify_parity_counted(&input, ParityLimits::default()).unwrap();
    assert_eq!(work.residual_clauses, 1);
    assert!(work.subsumption_comparisons > 0);
    decide(&input);
}

#[test]
fn width_nine_needs_a_cut_variable() {
    let mut clauses = Vec::new();
    encode_xor(&(1..=9).collect::<Vec<_>>(), 1, &mut clauses);
    assert!(certify_parity(&cnf(9, &clauses), ParityLimits::default())
        .unwrap()
        .is_none());
    clauses.clear();
    encode_xor(&[1, 2, 3, 4, 10], 0, &mut clauses);
    encode_xor(&[5, 6, 7, 8, 9, 10], 1, &mut clauses);
    decide(&cnf(10, &clauses));
    for assignment in 0..512_u32 {
        let mut extensions = 0;
        for cut in 0..=1 {
            let values = assignment | (cut << 9);
            extensions += usize::from(clauses.iter().all(|clause| {
                clause.iter().any(|&literal| {
                    ((values >> (literal.unsigned_abs() - 1)) & 1 == 1) == (literal > 0)
                })
            }));
        }
        assert_eq!(extensions, usize::from(assignment.count_ones() & 1 == 1));
    }
}

#[test]
fn width_eight_empty_clause_and_empty_formula() {
    let mut clauses = Vec::new();
    encode_xor(&[1, 2, 3, 4, 5, 6, 7, 8], 1, &mut clauses);
    decide(&cnf(8, &clauses));
    assert!(matches!(
        decide(b"p cnf 0 1\n0\n").witness,
        ParityWitness::Unsat { .. }
    ));
    assert!(matches!(
        decide(b"p cnf 0 0\n").witness,
        ParityWitness::Sat { .. }
    ));
}

#[test]
fn replay_rejects_an_original_clause_from_a_different_support() {
    let mut clauses = Vec::new();
    encode_xor(&[1, 2], 0, &mut clauses);
    encode_xor(&[1, 2], 1, &mut clauses);
    encode_xor(&[3, 4], 0, &mut clauses);
    let input = cnf(4, &clauses);
    let mut certificate = decide(&input);
    let ParityWitness::Unsat { clause_ids, .. } = &mut certificate.witness else {
        panic!()
    };
    clause_ids[0] = 4;
    assert!(verify_parity(&input, &certificate, ParityLimits::default()).is_err());
}

#[test]
fn replay_rejects_zero_equals_zero_even_with_valid_equations() {
    let mut clauses = Vec::new();
    for support in [&[1, 2][..], &[2, 3], &[1, 3]] {
        encode_xor(support, 0, &mut clauses);
    }
    let input = cnf(3, &clauses);
    let rows = [
        ([1, 2, 0, 0, 0, 0, 0, 0], 0),
        ([1, 3, 0, 0, 0, 0, 0, 0], 4),
        ([2, 3, 0, 0, 0, 0, 0, 0], 2),
    ];
    let certificate = ParityCertificate {
        variables: 3,
        clauses: 6,
        witness: ParityWitness::Unsat {
            rows: rows
                .iter()
                .enumerate()
                .map(|(i, &(support, _))| ParityRow {
                    support,
                    clause_start: (2 * i) as u32,
                    width: 2,
                    rhs: 0,
                })
                .collect(),
            clause_ids: rows
                .iter()
                .flat_map(|&(_, start)| [start, start + 1])
                .collect(),
        },
    };
    assert!(verify_parity(&input, &certificate, ParityLimits::default()).is_err());
}

#[test]
fn replay_normalizes_repetitions_but_rejects_tautological_evidence() {
    let input = b"p cnf 1 3\n1 1 0\n-1 -1 0\n1 -1 0\n";
    let certificate = decide(input);
    let mut mutated = certificate.clone();
    let ParityWitness::Unsat { clause_ids, .. } = &mut mutated.witness else {
        panic!()
    };
    clause_ids[0] = 2;
    assert!(verify_parity(input, &mutated, ParityLimits::default()).is_err());
}

#[test]
fn replay_mutations_fail_closed() {
    let input = b"p cnf 2 4\n1 2 0\n-1 -2 0\n1 -2 0\n-1 2 0\n";
    let certificate = decide(input);
    for mutation in 0..8 {
        let mut bad = certificate.clone();
        let ParityWitness::Unsat { rows, clause_ids } = &mut bad.witness else {
            panic!()
        };
        match mutation {
            0 => clause_ids[0] = clause_ids[1],
            1 => clause_ids[0] = 4,
            2 => rows[0].rhs ^= 1,
            3 => rows[0].support[0] = 2,
            4 => rows[0].width = 9,
            5 => rows[0].clause_start = 1,
            6 => rows[0].support[7] = 1,
            _ => clause_ids.swap(0, 1),
        }
        assert!(
            verify_parity(input, &bad, ParityLimits::default()).is_err(),
            "mutation {mutation}"
        );
    }
    let mut certificate = decide(b"p cnf 1 1\n1 0\n");
    let ParityWitness::Sat { assignment } = &mut certificate.witness else {
        panic!()
    };
    assignment[0] ^= 1;
    assert!(verify_parity(b"p cnf 1 1\n1 0\n", &certificate, ParityLimits::default()).is_err());
    let ParityWitness::Sat { assignment } = &mut certificate.witness else {
        panic!()
    };
    assignment[0] = 3;
    assert!(verify_parity(b"p cnf 1 1\n1 0\n", &certificate, ParityLimits::default()).is_err());
}

#[test]
fn malformed_suffix_is_not_hidden_by_a_miss_and_limits_are_errors() {
    for input in [
        &b"p cnf 3 2\n1 2 3 0\n4 0\n"[..],
        b"p cnf 3 2\n1 2 3 0\n",
        b"p cnf 3 1\n1 2 3",
    ] {
        assert!(matches!(
            certify_parity(input, ParityLimits::default()),
            Err(StructuredSatError::Format)
        ));
    }
    let result = certify_parity(b"p cnf 65535 0\n", ParityLimits::default());
    assert_refused(result, Resource::Variables, 65_534);
    assert!(certify_parity(b"p cnf 65534 0\n", ParityLimits::default()).is_ok());
    let result = certify_parity(
        b"p cnf 1 1\n1 0\n",
        ParityLimits {
            input_bytes: 100,
            workspace_bytes: 1,
        },
    );
    assert_refused(result, Resource::WorkspaceBytes, 1);
    let input = format!("p cnf 1 1\n{}0\n", "1 ".repeat(1025));
    let error = certify_parity(input.as_bytes(), ParityLimits::default()).unwrap_err();
    assert!(matches!(
        error,
        StructuredSatError::Refused(Refusal::Capacity {
            resource: Resource::ClauseWidth,
            ..
        })
    ));
    assert_eq!(
        error.to_string(),
        "the structured recognizer exceeded a fixed-width limit"
    );
}

#[test]
fn small_affine_verdicts_match_exhaustive_boolean_oracle() {
    for encoded in 0..256_u32 {
        let mut clauses = Vec::new();
        for row in 0..4 {
            let support = [1 + row % 3, 1 + (row + 1) % 3];
            encode_xor(&support, ((encoded >> (2 * row)) & 1) as u8, &mut clauses);
        }
        if encoded & 2 != 0 {
            clauses.push(vec![1, 2, 3]);
        }
        let input = cnf(3, &clauses);
        let expected_sat = (0..8).any(|assignment| {
            clauses.iter().all(|clause| {
                clause.iter().any(|&literal| {
                    ((assignment >> (literal.unsigned_abs() - 1)) & 1 != 0) == (literal > 0)
                })
            })
        });
        if let Some(certificate) = certify_parity(&input, ParityLimits::default()).unwrap() {
            assert_eq!(certificate, decide(&input));
            verify_parity(&input, &certificate, ParityLimits::default()).unwrap();
            assert_eq!(
                matches!(certificate.witness, ParityWitness::Sat { .. }),
                expected_sat
            );
        }
    }
}

#[test]
fn prepared_grouping_scanning_and_matrix_kernel_allocate_nothing() {
    let input = Cnf::parse(b"p cnf 2 2\n1 -2 0\n-1 2 0\n", ergodis_sat::cnf::SOURCE_CAP).unwrap();
    let mut records = [
        ClauseRecord {
            support: [1, 2, 0, 0, 0, 0, 0, 0],
            ordinal: 0,
            width: 2,
            mask: 2,
            ..Default::default()
        },
        ClauseRecord {
            support: [1, 2, 0, 0, 0, 0, 0, 0],
            ordinal: 1,
            width: 2,
            mask: 1,
            ..Default::default()
        },
    ];
    let mut rows = Vec::with_capacity(2);
    let mut ids = Vec::with_capacity(2);
    let mut covered = [false; 2];
    let mut scratch = [0_u32; 4];
    let mut assignment = [0];
    let mut reducer = PackedBinaryReducer::<0>::new(3, 2, 1).unwrap();
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..32 {
            rows.clear();
            ids.clear();
            covered.fill(false);
            group_clauses(
                &mut records,
                &mut rows,
                &mut ids,
                &mut covered,
                &mut scratch,
            );
            assert!(check_coverage(
                &input,
                &records,
                &covered,
                &mut ParityWork::default(),
                |_| true
            )
            .unwrap());
            reducer.reset::<true>();
            reducer.insert::<true>(&[3], &mut [1]).unwrap();
            assert!(!reducer.insert::<true>(&[3], &mut [2]).unwrap());
            reducer.affine_assignment::<false>(2, &mut assignment);
            check_assignment(&input, &assignment).unwrap();
            check_record_assignment(&records, &assignment).unwrap();
        }
    });
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
}

#[test]
fn production_admission_and_replay_loops_allocate_nothing() {
    let sat = b"p cnf 2 2\n1 -2 0\n-1 2 0\n";
    let unsat = b"p cnf 1 2\n1 0\n-1 0\n";
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..8 {
            decide(sat);
            decide(unsat);
        }
    });
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
}

/// Deterministic proptest generator; no separate random-number implementation.
fn planted_cohort(variables: usize) -> Vec<u8> {
    use proptest::{prelude::*, strategy::ValueTree, test_runner::TestRunner};
    use std::collections::BTreeSet;
    let mut runner = TestRunner::deterministic();
    let permutation = Just((1..=variables as u32).collect::<Vec<_>>())
        .prop_shuffle()
        .new_tree(&mut runner)
        .unwrap()
        .current();
    let planted = proptest::collection::vec(any::<bool>(), variables)
        .new_tree(&mut runner)
        .unwrap()
        .current();
    let mut supports = BTreeSet::new();
    for chunk in permutation.chunks(3) {
        let mut support = chunk.to_vec();
        for &id in &permutation {
            if support.len() == 3 {
                break;
            }
            if !support.contains(&id) {
                support.push(id);
            }
        }
        support.sort_unstable();
        supports.insert(support);
    }
    while supports.len() < variables {
        let mut support = proptest::collection::vec(1..=variables as u32, 3)
            .new_tree(&mut runner)
            .unwrap()
            .current();
        support.sort_unstable();
        if support.windows(2).all(|pair| pair[0] != pair[1]) {
            supports.insert(support);
        }
    }
    let mut clauses = Vec::new();
    for support in supports {
        let rhs = support
            .iter()
            .fold(0, |rhs, &id| rhs ^ u8::from(planted[id as usize - 1]));
        encode_xor(&support, rhs, &mut clauses);
    }
    cnf(variables, &clauses)
}

#[test]
fn planted_cohort_has_bounded_width_and_checked_models() {
    for variables in [128, 512] {
        let input = planted_cohort(variables);
        let certificate = decide(&input);
        assert_eq!(certificate.variables as usize, variables);
        assert_eq!(certificate.clauses as usize, variables * 4);
        assert!(matches!(certificate.witness, ParityWitness::Sat { .. }));
        let (_, work) = certify_parity_counted(&input, ParityLimits::default()).unwrap();
        assert_eq!(
            work.row_additions,
            if variables == 128 { 475 } else { 2292 }
        );
    }
}

#[test]
#[ignore = "required large cohort and instruction-count probe; select size and mode before execution"]
fn affine_certificate_probe() {
    let variables = std::env::var("ERGODIS_XOR_VARIABLES")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert!([128, 512, 2048, 8192].contains(&variables));
    let input = planted_cohort(variables);
    if let Ok(path) = std::env::var("ERGODIS_XOR_INPUT_OUT") {
        std::fs::write(path, input).unwrap();
        return;
    }
    let (certificate, work) = certify_parity_counted(&input, ParityLimits::default()).unwrap();
    let certificate = certificate.unwrap();
    verify_parity(&input, &certificate, ParityLimits::default()).unwrap();
    assert_eq!(work.rows as usize, variables);
    assert_eq!(work.subsumption_comparisons, 0);
    assert_eq!(
        work.row_additions,
        match variables {
            128 => 475,
            512 => 2292,
            2048 => 24505,
            8192 => 277792,
            _ => unreachable!(),
        }
    );
    eprintln!(
        "variables={variables} rows={} rank={} residuals={} comparisons={}",
        work.rows, work.rank, work.residual_clauses, work.subsumption_comparisons
    );
}

#[test]
fn stronger_incomplete_clause_is_not_discarded_by_subsumption() {
    let mut clauses = Vec::new();
    encode_xor(&[1, 2, 3], 1, &mut clauses);
    clauses.push(vec![1, 2]);
    assert!(certify_parity(&cnf(3, &clauses), ParityLimits::default())
        .unwrap()
        .is_none());
}

#[test]
fn replay_rejects_a_truncated_set_of_clause_references() {
    let input = b"p cnf 2 4\n1 2 0\n-1 -2 0\n1 -2 0\n-1 2 0\n";
    let mut certificate = decide(input);
    let ParityWitness::Unsat { clause_ids, .. } = &mut certificate.witness else {
        panic!()
    };
    *clause_ids = clause_ids[..clause_ids.len() - 1].into();
    assert!(verify_parity(input, &certificate, ParityLimits::default()).is_err());
}

#[test]
fn residual_heavy_miss_stops_after_the_first_uncovered_clause() {
    for with_group in [false, true] {
        let mut clauses = Vec::new();
        if with_group {
            clauses.push(vec![3]);
        }
        clauses.extend((0..20_000).map(|_| vec![1, 2]));
        let (certificate, work) =
            certify_parity_counted(&cnf(3, &clauses), ParityLimits::default()).unwrap();
        assert!(certificate.is_none());
        assert_eq!(work.residual_clauses, 1);
        assert_eq!(work.subsumption_comparisons, u64::from(with_group));
    }
}

#[test]
fn replay_rejects_a_refutation_missing_a_selected_row() {
    let input = b"p cnf 2 4\n1 2 0\n-1 -2 0\n1 -2 0\n-1 2 0\n";
    let mut certificate = decide(input);
    let ParityWitness::Unsat { rows, clause_ids } = &certificate.witness else {
        panic!()
    };
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].rhs, 1);
    let mut selected_rows = Vec::with_capacity(rows.len());
    let mut selected_ids = Vec::with_capacity(clause_ids.len());
    select_rows(
        rows,
        clause_ids,
        &[0, 1],
        &mut selected_rows,
        &mut selected_ids,
    );
    certificate.witness = ParityWitness::Unsat {
        rows: selected_rows.into_boxed_slice(),
        clause_ids: selected_ids.into_boxed_slice(),
    };
    assert!(verify_parity(input, &certificate, ParityLimits::default()).is_err());
}

#[test]
fn replay_rejects_a_single_valid_row_with_odd_right_hand_side() {
    let mut clauses = Vec::new();
    encode_xor(&[1, 2], 1, &mut clauses);
    let input = cnf(2, &clauses);
    assert!(matches!(decide(&input).witness, ParityWitness::Sat { .. }));
    let certificate = ParityCertificate {
        variables: 2,
        clauses: 2,
        witness: ParityWitness::Unsat {
            rows: vec![ParityRow {
                support: [1, 2, 0, 0, 0, 0, 0, 0],
                clause_start: 0,
                width: 2,
                rhs: 1,
            }]
            .into_boxed_slice(),
            clause_ids: vec![0, 1].into_boxed_slice(),
        },
    };
    assert!(verify_parity(&input, &certificate, ParityLimits::default()).is_err());
}

#[test]
fn replay_rejects_changed_clauses_with_an_identical_header() {
    let cases: [(&[u8], &[u8]); 2] = [
        (b"p cnf 1 1\n1 0\n", b"p cnf 1 1\n-1 0\n"),
        (
            b"p cnf 2 4\n1 2 0\n-1 -2 0\n1 -2 0\n-1 2 0\n",
            b"p cnf 2 4\n1 2 0\n-1 -2 0\n1 2 0\n-1 -2 0\n",
        ),
    ];
    for (original, changed) in cases {
        let certificate = decide(original);
        assert_eq!(
            ergodis_sat::cnf::scan_dimacs_clauses::<StructuredSatError>(changed, |_| Ok(()))
                .unwrap(),
            (certificate.variables, certificate.clauses),
        );
        assert!(verify_parity(changed, &certificate, ParityLimits::default()).is_err());
    }
}

#[test]
fn packed_boundaries_preserve_models_and_multiword_contradictions() {
    for variables in [63, 64, 65, 127, 129, 257] {
        for odd in [false, true] {
            let mut clauses = Vec::new();
            for variable in 1..variables {
                encode_xor(
                    &[variable, variable + 1],
                    (variable & 1) as u8,
                    &mut clauses,
                );
            }
            let rhs =
                (1..variables).fold(u8::from(odd), |rhs, variable| rhs ^ (variable & 1) as u8);
            encode_xor(&[1, variables], rhs, &mut clauses);
            let certificate = decide(&cnf(variables as usize, &clauses));
            assert_eq!(
                matches!(certificate.witness, ParityWitness::Unsat { .. }),
                odd
            );
        }
    }
}

#[test]
fn seeded_sparse_systems_match_oracle_verdicts() {
    use proptest::{
        prelude::*,
        strategy::ValueTree,
        test_runner::{Config, RngSeed, TestRunner},
    };
    let mut runner = TestRunner::new(Config {
        rng_seed: RngSeed::Fixed(1509),
        ..Config::default()
    });
    let mut verdicts = [0; 2];
    for variables in [
        1_usize, 2, 3, 62, 63, 64, 65, 66, 127, 128, 129, 130, 4096, 4097,
    ] {
        let system = proptest::collection::vec(
            (
                proptest::collection::btree_set(1..=variables as u32, 1..=variables.min(4)),
                any::<bool>(),
            ),
            0..=2 * variables.min(130) + 7,
        );
        for _ in 0..8 {
            let rows = system.new_tree(&mut runner).unwrap().current();
            let mut clauses = Vec::new();
            for (support, rhs) in rows {
                encode_xor(
                    &support.into_iter().collect::<Vec<_>>(),
                    u8::from(rhs),
                    &mut clauses,
                );
            }
            let input = cnf(variables, &clauses);
            // decide compares oracle verdicts and independently replays each certificate.
            let certificate = decide(&input);
            let counted = certify_parity_counted(&input, ParityLimits::default())
                .unwrap()
                .0
                .unwrap();
            assert_eq!(certificate, counted);
            verdicts[usize::from(matches!(certificate.witness, ParityWitness::Unsat { .. }))] += 1;
        }
    }
    assert!(verdicts.into_iter().all(|count| count > 0));
}

#[test]
fn proof_free_unsat_is_explicit_and_misses_remain_misses() {
    let input = b"p cnf 1 2\n1 0\n-1 0\n";
    let (certified, proof_work) = certify_parity_counted(input, ParityLimits::default()).unwrap();
    let (_, free_work) =
        decide_parity_counted(input, ParityLimits::default(), ParityProofMode::ProofFree).unwrap();
    assert!(matches!(
        certified.unwrap().witness,
        ParityWitness::Unsat { .. }
    ));
    assert!(proof_work.provenance_word_updates > 0);
    assert_eq!(free_work.provenance_word_updates, 0);
    let decision = decide_parity(input, ParityLimits::default(), ParityProofMode::ProofFree)
        .unwrap()
        .unwrap();
    let encoded = serde_json::to_vec(&decision).unwrap();
    assert!(std::str::from_utf8(&encoded)
        .unwrap()
        .contains("UncertifiedUnsat"));
    assert!(serde_json::from_slice::<ParityCertificate>(&encoded).is_err());
    for mode in [ParityProofMode::Certified, ParityProofMode::ProofFree] {
        assert!(
            decide_parity(b"p cnf 3 1\n1 2 3 0\n", ParityLimits::default(), mode)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            decide_parity(b"p cnf 1 1\n1 0\ninvalid", ParityLimits::default(), mode),
            Err(StructuredSatError::Format)
        ));
    }
}

#[test]
fn proof_workspace_is_admitted_only_for_a_contradiction() {
    for variables in [129_usize, 4096] {
        let mut clauses = Vec::new();
        for variable in 1..=variables as u32 {
            encode_xor(&[variable], 0, &mut clauses);
        }
        let sat = cnf(variables, &clauses);
        // The reverse decision meets this contradiction last, so every row
        // needs a label.
        encode_xor(&[1], 1, &mut clauses);
        let unsat = cnf(variables, &clauses);
        let records_bytes = clauses.len() * CLAUSE_WORKSPACE_BYTES;
        let words = (variables + 1).div_ceil(64);
        let wide = words > VARIABLE_ORDER_MAXIMUM_WORDS;
        let coefficient_bytes = (variables + 1) * words * 8
            + if wide { 3 } else { 2 } * (variables + 1) * 4
            + (2 * words + variables.div_ceil(64)) * 8
            + if wide {
                ColumnOrder::workspace_bytes(variables, variables + 1)
            } else {
                0
            };
        let limits = ParityLimits {
            workspace_bytes: records_bytes + coefficient_bytes,
            ..ParityLimits::default()
        };
        let (_, sat_work) = certify_parity_counted(&sat, limits).unwrap();
        assert_eq!(sat_work.provenance_word_updates, 0);
        let limit = limits.workspace_bytes as u64;
        assert_refused(
            certify_parity(&unsat, limits),
            Resource::WorkspaceBytes,
            limit,
        );
        assert!(matches!(
            decide_parity(&unsat, limits, ParityProofMode::ProofFree).unwrap(),
            Some(ParityDecision::UncertifiedUnsat { .. })
        ));
        decide(&unsat);
    }
}

#[test]
fn refutation_labels_cover_only_the_rows_the_decision_used() {
    let mut clauses = Vec::new();
    for variable in 1..=129 {
        encode_xor(&[variable], 0, &mut clauses);
    }
    encode_xor(&[70], 1, &mut clauses);
    let input = cnf(130, &clauses);
    let certificate = decide(&input);
    let ParityWitness::Unsat { rows, .. } = certificate.witness else {
        panic!("opposite unit equations must contradict");
    };
    assert_eq!(rows.len(), 2);
    assert!(rows
        .iter()
        .all(|row| row.width == 1 && row.support[0] == 70));
    let (_, work) = certify_parity_counted(&input, ParityLimits::default()).unwrap();
    assert_eq!(work.rows, 130);
    // The reverse decision stops after the last 61 of 130 rows, so the
    // labelled pass needs one label word rather than three.
    assert_eq!(work.rank, 60);
    assert_eq!(work.provenance_word_updates, 1);
}

#[test]
fn retained_clause_check_rejects_wrong_assignments() {
    let record = ClauseRecord {
        support: [1, 2, 0, 0, 0, 0, 0, 0],
        width: 2,
        mask: 1,
        ..Default::default()
    };
    for assignment in 0..4 {
        let cnf = Cnf::parse(b"p cnf 2 1\n-1 2 0\n", ergodis_sat::cnf::SOURCE_CAP).unwrap();
        let original = check_assignment(&cnf, &[assignment]);
        let retained = check_record_assignment(&[record], &[assignment]);
        assert_eq!(original.is_ok(), retained.is_ok());
    }
}

#[test]
fn declared_clause_count_bounds_record_storage() {
    for input in [&b"p cnf 1 1\n1 0\n1 0\n"[..], &b"p cnf 1 4294967295\n"[..]] {
        assert!(matches!(
            certify_parity(input, ParityLimits::default()),
            Err(StructuredSatError::Format)
        ));
    }
}

#[test]
fn admission_resource_limits_precede_malformed_body_validation() {
    let tight = ParityLimits {
        input_bytes: 100,
        workspace_bytes: 1,
    };
    for (input, limits, resource, limit) in [
        (
            &b"p cnf 65535 1\nx\n"[..],
            ParityLimits::default(),
            Resource::Variables,
            65_534,
        ),
        (
            &b"p cnf 65535 1\n"[..],
            ParityLimits::default(),
            Resource::Variables,
            65_534,
        ),
        // Variables precede the records workspace.
        (
            &b"p cnf 65535 1\nx\n"[..],
            tight,
            Resource::Variables,
            65_534,
        ),
        (&b"p cnf 1 1\nx\n"[..], tight, Resource::WorkspaceBytes, 1),
    ] {
        assert_refused(certify_parity(input, limits), resource, limit);
    }
    assert!(matches!(
        certify_parity(b"p cnf 1 1\nx\n", ParityLimits::default()),
        Err(StructuredSatError::Format)
    ));
}

/// One tautology and one true empty clause; the coloring visit test uses the same formula.
const TAUTOLOGY_AND_EMPTY: &[u8] = b"p cnf 2 3\n1 -1 0\n0\n2 0\n";

#[test]
fn tautology_and_empty_clause_keep_their_meaning_in_every_parity_visit() {
    let ParityWitness::Unsat { clause_ids, .. } = decide(TAUTOLOGY_AND_EMPTY).witness else {
        panic!("an empty clause refutes the formula");
    };
    assert_eq!(&*clause_ids, &[1]);
    let tautology_only = b"p cnf 2 2\n1 -1 0\n2 0\n";
    assert!(matches!(
        decide(tautology_only).witness,
        ParityWitness::Sat { .. }
    ));
    let input = Cnf::parse(TAUTOLOGY_AND_EMPTY, ergodis_sat::cnf::SOURCE_CAP).unwrap();
    for (covered, complete, residual) in [
        ([false, false, true], false, 1),
        ([false, true, true], true, 0),
    ] {
        let mut work = ParityWork::default();
        assert_eq!(
            check_coverage(&input, &[], &covered, &mut work, |_| true).unwrap(),
            complete
        );
        assert_eq!(work.residual_clauses, residual);
    }
    assert!(matches!(
        check_assignment(&input, &[0b10]),
        Err(StructuredSatError::Certificate)
    ));
    let input = Cnf::parse(tautology_only, ergodis_sat::cnf::SOURCE_CAP).unwrap();
    check_assignment(&input, &[0b10]).unwrap();
}

#[test]
fn integer_buckets_preserve_global_record_order_and_earliest_citations() {
    use proptest::{prelude::*, strategy::ValueTree, test_runner::TestRunner};
    let mut runner = TestRunner::deterministic();
    for variables in [1_u32, 24, 255, 256, 65_534] {
        for _ in 0..32 {
            let mut clauses = Vec::new();
            let mut supports = std::collections::BTreeSet::new();
            for _ in 0..8 {
                let support =
                    proptest::collection::btree_set(1..=variables, 1..=variables.min(8) as usize)
                        .new_tree(&mut runner)
                        .unwrap()
                        .current()
                        .into_iter()
                        .collect::<Vec<_>>();
                encode_xor(&support, 0, &mut clauses);
                let mut padded = [0_u32; 8];
                padded[..support.len()].copy_from_slice(&support);
                supports.insert(padded);
            }
            clauses.extend(clauses.clone());
            let order = proptest::collection::vec(any::<u64>(), clauses.len())
                .new_tree(&mut runner)
                .unwrap()
                .current();
            let mut order = order.into_iter().zip(clauses).collect::<Vec<_>>();
            order.sort_unstable_by_key(|pair| pair.0);
            let mut records = order
                .iter()
                .enumerate()
                .map(|(i, (_, clause))| clause_record!(clause, i as u32))
                .collect::<Vec<_>>();
            let empty = records.len() as u32;
            records.push(ClauseRecord {
                ordinal: empty,
                ..Default::default()
            });
            let mut expected = records.clone();
            expected.sort_unstable_by_key(|r| (r.support, r.mask, r.ordinal));
            let mut rows = Vec::with_capacity(records.len());
            let mut ids = Vec::with_capacity(records.len());
            let mut covered = vec![false; records.len()];
            let mut scratch = vec![0_u32; records.len().min(usize::from(u16::MAX)) * 2];
            group_clauses(
                &mut records,
                &mut rows,
                &mut ids,
                &mut covered,
                &mut scratch,
            );
            assert!(records
                .iter()
                .zip(&expected)
                .all(|(a, b)| (a.support, a.mask, a.ordinal) == (b.support, b.mask, b.ordinal)));
            assert_eq!(rows.len(), supports.len() + 1);
            assert_eq!((rows[0].width, rows[0].rhs), (0, 1));
            assert_eq!(ids[0], empty);
            for (row, support) in rows[1..].iter().zip(supports) {
                assert_eq!(row.support, support);
                assert_eq!(row.rhs, 0);
                let mut earliest = expected
                    .iter()
                    .filter(|r| r.support.map(u32::from) == support)
                    .map(|r| (r.mask, r.ordinal))
                    .collect::<Vec<_>>();
                earliest.dedup_by_key(|r| r.0);
                let start = row.clause_start as usize;
                assert_eq!(
                    &ids[start..start + earliest.len()],
                    earliest.iter().map(|r| r.1).collect::<Vec<_>>()
                );
            }
            assert!(covered.iter().all(|&v| v));
        }
    }
}

#[test]
fn sorted_mask_sets_preserve_complete_and_partial_recognition() {
    use proptest::{prelude::*, strategy::ValueTree, test_runner::TestRunner};
    use std::collections::BTreeSet;
    let mut runner = TestRunner::deterministic();
    for width in 0..=8 {
        let support: Vec<_> = (1..=width as u32).collect();
        for parities in [&[0][..], &[1][..], &[0, 1][..]] {
            for missing in [false, true] {
                let mut clauses = Vec::new();
                for &rhs in parities {
                    encode_xor(&support, rhs, &mut clauses);
                }
                if missing {
                    clauses.pop();
                }
                clauses.extend(clauses.clone());
                clauses.extend(clauses.clone());
                for _ in 0..3 {
                    let clauses = Just(clauses.clone())
                        .prop_shuffle()
                        .new_tree(&mut runner)
                        .unwrap()
                        .current();
                    let bytes = cnf(8, &clauses);
                    let limits = ParityLimits::default();
                    let formula = Cnf::parse(&bytes, limits.input_bytes).unwrap();
                    let mut records: Vec<_> = formula
                        .view()
                        .clauses()
                        .enumerate()
                        .map(|(i, clause)| clause_record!(clause.unwrap(), i as u32))
                        .collect();
                    let available: BTreeSet<_> = records.iter().map(|r| r.mask).collect();
                    let mut expected_rows = Vec::new();
                    let mut expected_ids = Vec::new();
                    let mut expected_covered = vec![false; clauses.len()];
                    for rhs in 0..=1 {
                        let forbidden: BTreeSet<_> = (0..1_u16 << width)
                            .filter(|mask| mask.count_ones() & 1 != u32::from(rhs))
                            .map(|mask| mask as u8)
                            .collect();
                        if forbidden.is_empty() || !forbidden.is_subset(&available) {
                            continue;
                        }
                        expected_rows.push(ParityRow {
                            support: std::array::from_fn(
                                |i| if i < width { i as u32 + 1 } else { 0 },
                            ),
                            clause_start: expected_ids.len() as u32,
                            width: width as u8,
                            rhs,
                        });
                        for mask in &forbidden {
                            expected_ids
                                .push(records.iter().position(|r| r.mask == *mask).unwrap() as u32);
                        }
                        for record in &records {
                            if forbidden.contains(&record.mask) {
                                expected_covered[record.ordinal as usize] = true;
                            }
                        }
                    }
                    let mut rows = Vec::with_capacity(records.len());
                    let mut ids = Vec::with_capacity(records.len());
                    let mut covered = vec![false; clauses.len()];
                    let mut scratch = vec![0; records.len() * 2];
                    group_clauses(
                        &mut records,
                        &mut rows,
                        &mut ids,
                        &mut covered,
                        &mut scratch,
                    );
                    assert_eq!(rows, expected_rows);
                    assert_eq!(ids, expected_ids);
                    assert_eq!(covered, expected_covered);
                    let part = super::recognize_parity_part(&formula, limits).unwrap();
                    assert_eq!(part.rows(), expected_rows);
                    assert_eq!(part.clause_ids(), expected_ids);
                    let residual: Vec<_> = expected_covered
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &v)| (!v).then_some(i as u32))
                        .collect();
                    assert_eq!(part.residual_ordinals(), residual);
                    for (i, &ordinal) in residual.iter().enumerate() {
                        assert_eq!(
                            part.residual_clause(i),
                            formula.view().normalized(ordinal as usize).unwrap()
                        );
                    }
                    let (full, work) = super::certify_parity_counted(&formula, limits).unwrap();
                    assert_eq!(work.rows as usize, expected_rows.len());
                    assert_eq!(full.is_some(), residual.is_empty());
                    assert_eq!(work.residual_clauses, u64::from(!residual.is_empty()));
                    assert_eq!(
                        work.subsumption_comparisons as usize,
                        if residual.is_empty() {
                            0
                        } else {
                            expected_covered.iter().filter(|&&v| v).count()
                        }
                    );
                    if let Some(full) = full {
                        assert_eq!(full, decide(&bytes));
                    }
                }
            }
        }
    }
}

#[test]
fn inputs_beyond_record_variables_refuse_only_when_fitting_clauses_are_affine() {
    let mut affine = Vec::new();
    encode_xor(&[1, 2, 3], 1, &mut affine);
    let mut wide = affine.clone();
    wide.push(vec![70_000]);
    let wide = cnf(70_000, &wide);
    let result = certify_parity(&wide, ParityLimits::default());
    assert_refused(result, Resource::Variables, 65_534);
    let mut not_affine = affine;
    not_affine.push(vec![1, 2]);
    not_affine.push(vec![-3, 70_000]);
    let not_affine = cnf(70_000, &not_affine);
    for mode in [ParityProofMode::Certified, ParityProofMode::ProofFree] {
        assert!(decide_parity(&not_affine, ParityLimits::default(), mode)
            .unwrap()
            .is_none());
    }
    assert!(matches!(
        parity_candidate(&not_affine, ParityLimits::default()),
        Ok(crate::sat::candidate::Candidate::Miss)
    ));
}

/// Tseitin-encoded circulant parity systems over `n` inputs with stride `s`.
/// The three-tap form has one auxiliary and one unit row per equation; the
/// four-tap form chains two auxiliaries and flips one right-hand side, so its
/// equations sum to zero against an odd right-hand side.
fn circulant(n: u32, s: u32, four_taps: bool) -> Vec<u8> {
    let planted = |x: u32| u8::from(x.wrapping_mul(2_654_435_761) >> 31 == 1);
    let mut clauses = Vec::new();
    let auxiliaries = if four_taps { 2 } else { 1 };
    for i in 0..n {
        let x = |offset: u32| (i + offset) % n + 1;
        let mut taps = vec![x(0), x(1), x(s)];
        if four_taps {
            taps.push(x(s + 1));
        }
        let rhs = taps.iter().fold(0, |rhs, &v| rhs ^ planted(v));
        let first = n + i * auxiliaries + 1;
        let mut support = vec![taps[0], taps[1], taps[2], first];
        support.sort_unstable();
        encode_xor(&support, 0, &mut clauses);
        let output = if four_taps {
            encode_xor(&[taps[3], first, first + 1], 0, &mut clauses);
            first + 1
        } else {
            first
        };
        encode_xor(&[output], rhs ^ u8::from(four_taps && i == 0), &mut clauses);
    }
    cnf((n * (1 + auxiliaries)) as usize, &clauses)
}

#[test]
fn occurrence_order_preserves_circulant_certificates() {
    for (n, s) in [(64, 8), (256, 16)] {
        for four_taps in [false, true] {
            let input = circulant(n, s, four_taps);
            let parsed = Cnf::parse(&input, ergodis_sat::cnf::SOURCE_CAP).unwrap();
            let decision = decide(&input);
            assert_eq!(
                matches!(decision.witness, ParityWitness::Unsat { .. }),
                four_taps
            );
            let (_, work) = certify_parity_counted(&input, ParityLimits::default()).unwrap();
            assert_eq!(work.rows, n * if four_taps { 3 } else { 2 });
            let mut rows = parity_rows(&parsed);
            let original = rows.clone();
            let variables = parsed.dimensions().variables as usize;
            let mut counts = vec![0; variables + 1];
            assert!(
                ColumnOrder::census(&rows, variables, &mut counts),
                "auxiliaries occur less often than inputs"
            );
            let order = ColumnOrder::by_occurrence(&mut rows, variables, &mut counts);
            assert_ne!(rows, original);
            order.restore(&mut rows);
            assert_eq!(rows, original);
        }
    }
}

#[test]
fn occurrence_order_keeps_variable_order_when_counts_ascend() {
    let mut clauses = Vec::new();
    for variable in 1..=4 {
        encode_xor(&[variable, 5], 0, &mut clauses);
    }
    let input = cnf(5, &clauses);
    let parsed = Cnf::parse(&input, ergodis_sat::cnf::SOURCE_CAP).unwrap();
    assert!(!ColumnOrder::census(&parity_rows(&parsed), 5, &mut [0; 6]));
    decide(&input);
}

#[test]
fn reordered_rank_deficient_and_refuted_systems_check() {
    // Variable 1 occurs most often, so the order moves it last. The satisfiable
    // system has one free variable; the refuted one adds a contradicting row.
    // Unused variables make the rows wide enough for the reordered path.
    let mut clauses = Vec::new();
    encode_xor(&[1, 2], 1, &mut clauses);
    encode_xor(&[1, 3], 0, &mut clauses);
    encode_xor(&[1, 4], 1, &mut clauses);
    encode_xor(&[2, 3, 4, 5], 0, &mut clauses);
    encode_xor(&[5, 6], 0, &mut clauses);
    encode_xor(&[2, 3], 1, &mut clauses);
    let variables = 64 * VARIABLE_ORDER_MAXIMUM_WORDS;
    for refuted in [false, true] {
        if refuted {
            encode_xor(&[1, 5], 1, &mut clauses);
        }
        let input = cnf(variables, &clauses);
        let parsed = Cnf::parse(&input, ergodis_sat::cnf::SOURCE_CAP).unwrap();
        assert!(ColumnOrder::census(
            &parity_rows(&parsed),
            variables,
            &mut vec![0; variables + 1]
        ));
        assert_eq!(
            matches!(decide(&input).witness, ParityWitness::Unsat { .. }),
            refuted
        );
    }
}

/// Grouped rows of a parsed input in recognition order.
fn parity_rows(input: &Cnf<'_>) -> Vec<ParityRow> {
    let mut records = Vec::new();
    for (ordinal, clause) in (0..).zip(input.view().clauses()) {
        if let Some(literals) = clause.filter(|literals| literals.len() <= 8) {
            records.push(clause_record!(literals, ordinal));
        }
    }
    let mut rows = Vec::with_capacity(records.len());
    let mut ids = Vec::with_capacity(records.len());
    let mut scratch = vec![0_u32; records.len() * 2];
    group_clauses(
        &mut records,
        &mut rows,
        &mut ids,
        &mut vec![false; input.dimensions().clauses as usize],
        &mut scratch,
    );
    rows
}

#[test]
fn recognition_and_replay_report_their_input_rows_and_query_limits() {
    let source = b"p cnf 1 2\n1 0\n-1 0\n";
    let parsed = Cnf::parse(source, usize::MAX).unwrap();
    let input_bytes = |input_bytes| ParityLimits {
        input_bytes,
        ..ParityLimits::default()
    };
    let exact = input_bytes(source.len());
    let short = input_bytes(source.len() - 1);
    let limit = short.input_bytes as u64;
    let proof = super::certify_parity(&parsed, exact).unwrap().unwrap();
    let result = super::certify_parity(&parsed, short);
    assert_refused(result, Resource::InputBytes, limit);
    super::verify_parity(&parsed, &proof, exact).unwrap();
    let result = super::verify_parity(&parsed, &proof, short);
    assert_refused(result, Resource::InputBytes, limit);
    assert!(super::recognize_parity_part(&parsed, exact).is_ok());
    let result = super::recognize_parity_part(&parsed, short);
    assert_refused(result, Resource::InputBytes, limit);

    // Replay holds one byte per variable and sixteen per cited clause.
    let ParityWitness::Unsat { clause_ids, .. } = &proof.witness else {
        panic!("the contradiction has no refutation");
    };
    let workspace = 1 + 16 * clause_ids.len();
    let replay = |workspace_bytes| ParityLimits {
        workspace_bytes,
        ..ParityLimits::default()
    };
    super::verify_parity(&parsed, &proof, replay(workspace)).unwrap();
    let result = super::verify_parity(&parsed, &proof, replay(workspace - 1));
    assert_refused(result, Resource::WorkspaceBytes, workspace as u64 - 1);

    // Equality rows over pairs of 363 variables: 65,535 rows are admitted
    // and one more is refused.
    let rows = |count| {
        let mut clauses = Vec::new();
        for (low, high) in (1..=363)
            .flat_map(|low| (low + 1..=363).map(move |high| (low, high)))
            .take(count)
        {
            clauses.push(vec![low, -high]);
            clauses.push(vec![-low, high]);
        }
        cnf(363, &clauses)
    };
    assert!(certify_parity(&rows(65_535), ParityLimits::default()).is_ok());
    let result = certify_parity(&rows(65_536), ParityLimits::default());
    assert_refused(result, Resource::References, 65_535);
}
