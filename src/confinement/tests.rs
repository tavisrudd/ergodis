use super::*;
use crate::contextual::tests::scalar_table;

#[test]
fn excessive_block_count_is_refused_before_shape_arithmetic() {
    let zero = Matrix::zeros::<2>(2, 1).unwrap();
    let table = CostTable::from_entries::<2>(2, 1, [(zero, 0)]).unwrap();
    let basis = Matrix::zeros::<2>(0, 0).unwrap();
    let result = std::panic::catch_unwind(|| {
        confinement_by_generators::<2>(&basis, usize::MAX, &table, &table, 0, 1)
    });
    assert!(result.is_ok(), "invalid block count must return an error");
    assert!(matches!(result.unwrap(), Err(ConfinementError::Overflow)));
}

#[test]
fn excessive_block_count_is_refused_by_rank_one_certificate() {
    for label_rows in [0, 2] {
        let zero = Matrix::zeros::<2>(label_rows, 1).unwrap();
        let table = CostTable::from_entries::<2>(label_rows, 1, [(zero, 0)]).unwrap();
        let basis = Matrix::zeros::<2>(0, 0).unwrap();
        for radius in [0, 1] {
            let result = std::panic::catch_unwind(|| {
                certify_rank_one_transfer_by_generators::<2>(
                    &basis,
                    usize::MAX,
                    &table,
                    &table,
                    0,
                    1,
                    radius,
                )
            });
            assert!(result.is_ok(), "invalid block count must return an error");
            assert!(matches!(result.unwrap(), Err(ConfinementError::Overflow)));
        }
    }
}

fn binary_scalar_table() -> CostTable {
    scalar_table::<Prime<2>>(&[0, 1])
}

#[test]
fn generator_and_syndrome_engines_agree() {
    let table = binary_scalar_table();
    let basis = Matrix::new::<2>(1, 2, vec![1, 1]).unwrap();
    let constraints = [
        Matrix::new::<2>(1, 1, vec![1]).unwrap(),
        Matrix::new::<2>(1, 1, vec![1]).unwrap(),
    ];
    let generated = confinement_by_generators::<2>(&basis, 2, &table, &table, 0, 2).unwrap();
    let syndrome = confinement_by_syndrome::<2>(&constraints, &table, &table, 0, 2).unwrap();
    assert_eq!(generated.cost, syndrome.cost);
    assert_eq!(generated.zero_cost, 2);
    assert_eq!(generated.nonzero_cost, Some(2));
    assert_eq!(generated.zero_cost, syndrome.zero_cost);
    assert_eq!(generated.nonzero_cost, syndrome.nonzero_cost);
    assert_eq!(generated.sector, syndrome.sector);
    assert_eq!(generated.block_labels, syndrome.block_labels);
}

#[test]
fn rank_one_certificate_matches_exact_radius_decisions() {
    let table = binary_scalar_table();
    let basis = Matrix::new::<2>(2, 3, vec![1, 1, 0, 0, 1, 1]).unwrap();
    let exact = confinement_by_generators::<2>(&basis, 3, &table, &table, 0, 3).unwrap();
    for radius in 0..=4 {
        let certificate =
            certify_rank_one_transfer_by_generators::<2>(&basis, 3, &table, &table, 0, 3, radius)
                .unwrap();
        assert_eq!(certificate.transfers_completely, radius < exact.cost);
        assert_eq!(certificate.obstruction_cost.is_some(), radius >= exact.cost);
    }
}

#[test]
fn rank_one_certificate_short_circuits_zero_and_nonzero_obstructions() {
    let table = binary_scalar_table();
    let basis = Matrix::new::<2>(3, 4, vec![1, 1, 0, 0, 0, 1, 1, 0, 0, 0, 1, 1]).unwrap();
    let zero =
        certify_rank_one_transfer_by_generators::<2>(&basis, 4, &table, &table, 0, 1, 1).unwrap();
    assert_eq!(zero.obstruction_sector, Some(ConfinementSector::Zero));
    assert_eq!(zero.candidates_examined, 0);

    let nonzero =
        certify_rank_one_transfer_by_generators::<2>(&basis, 4, &table, &table, 0, 4, 2).unwrap();
    assert_eq!(nonzero.obstruction_sector, Some(ConfinementSector::Nonzero));
    assert!(nonzero.candidates_examined < 7);
}

#[test]
fn generator_rejects_empty_label_dimensions() {
    for (rows, cols) in [(0, 1), (1, 0)] {
        let zero = Matrix::zeros::<2>(rows, cols).unwrap();
        let table = CostTable::from_entries::<2>(rows, cols, [(zero, 0)]).unwrap();
        let basis = Matrix::zeros::<2>(1, rows).unwrap();
        assert!(matches!(
            confinement_by_generators::<2>(&basis, 1, &table, &table, 0, 1),
            Err(ConfinementError::Shape)
        ));
    }
    let table = binary_scalar_table();
    let basis = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    let answer = confinement_by_generators::<2>(&basis, 1, &table, &table, 0, 2).unwrap();
    assert_eq!(answer.cost, 1);
    assert_eq!(answer.sector, ConfinementSector::Nonzero);
}

#[test]
#[ignore = "counter guard"]
fn confinement_counter_guard() {
    use std::hash::{Hash, Hasher};
    let case = std::env::var("ERGODIS_CONFINEMENT_CASE").unwrap();
    let repeats: usize = std::env::var("ERGODIS_CONFINEMENT_REPEATS")
        .unwrap()
        .parse()
        .unwrap();
    let binary_table = binary_scalar_table();
    let gf4_table = CostTable::from_entries_field::<crate::field::Gf4>(
        1,
        1,
        (0..4).map(|x| {
            (
                Matrix::new_field::<crate::field::Gf4>(1, 1, vec![x]).unwrap(),
                u32::from(x != 0),
            )
        }),
    )
    .unwrap();
    let mut data = vec![0; 8 * 16];
    for row in 0..8 {
        data[row * 16 + row] = 1;
        data[row * 16 + 8..row * 16 + 16].fill(1);
    }
    let basis = Matrix::new::<2>(8, 16, data).unwrap();
    let gf4_basis = Matrix::new_field::<crate::field::Gf4>(
        4,
        6,
        vec![
            1, 2, 3, 1, 0, 2, 2, 1, 0, 3, 2, 1, 3, 2, 1, 0, 1, 3, 1, 3, 2, 2, 3, 1,
        ],
    )
    .unwrap();
    let constraints = vec![Matrix::new::<2>(1, 1, vec![1]).unwrap(); 8];
    let mut fingerprint = rustc_hash::FxHasher::default();
    let mut work = 0;
    for _ in 0..repeats {
        let answer = match case.as_str() {
            "binary" => {
                confinement_by_generators::<2>(&basis, 16, &binary_table, &binary_table, 0, 20)
            }
            "gf4" => confinement_by_generators_field::<crate::field::Gf4>(
                &gf4_basis, 6, &gf4_table, &gf4_table, 0, 20,
            ),
            "syndrome" => {
                confinement_by_syndrome::<2>(&constraints, &binary_table, &binary_table, 0, 20)
            }
            _ => panic!("unknown confinement case"),
        }
        .unwrap();
        work += answer.transitions;
        answer.cost.hash(&mut fingerprint);
        answer.zero_cost.hash(&mut fingerprint);
        answer.nonzero_cost.hash(&mut fingerprint);
        (answer.sector == ConfinementSector::Nonzero).hash(&mut fingerprint);
        if let Some(coefficients) = &answer.functional_coefficients {
            coefficients.as_slice().hash(&mut fingerprint);
        }
        for label in &answer.block_labels {
            label.as_slice().hash(&mut fingerprint);
        }
        std::hint::black_box(answer);
    }
    println!(
        "case={case} repeats={repeats} work={work} fingerprint={:016x}",
        fingerprint.finish()
    );
}

#[test]
fn incremental_labels_match_full_evaluation() {
    fn check<F: FiniteField>(basis: &Matrix, demand_cols: usize, expected_visits: Option<usize>) {
        let mut digits = vec![0; basis.rows() * demand_cols];
        let mut labels = vec![0; basis.cols() * demand_cols];
        let mut recomputed = labels.clone();
        let mut visits = 0;
        loop {
            let previous = digits.clone();
            if !increment_base_field::<F>(basis, demand_cols, &mut digits, &mut labels) {
                assert!(labels.iter().all(|&value| value == 0));
                break;
            }
            for (index, (&old, &new)) in previous.iter().zip(&digits).enumerate() {
                if old != new {
                    let row = index / demand_cols;
                    visits += basis.as_slice()[row * basis.cols()..(row + 1) * basis.cols()]
                        .iter()
                        .filter(|&&value| value != 0)
                        .count();
                }
            }
            evaluate_functional::<F>(
                basis,
                basis.cols(),
                1,
                demand_cols,
                &digits,
                &mut recomputed,
            );
            assert_eq!(labels, recomputed, "digits {digits:?}");
        }
        if let Some(expected) = expected_visits {
            assert_eq!(visits, expected);
        }
    }
    let mut binary = vec![0; 8 * 16];
    for row in 0..8 {
        binary[row * 16 + row] = 1;
        binary[row * 16 + 8..row * 16 + 16].fill(1);
    }
    check::<Prime<2>>(&Matrix::new::<2>(8, 16, binary).unwrap(), 1, Some(4518));
    check::<Prime<3>>(
        &Matrix::new::<3>(2, 3, vec![1, 2, 0, 2, 1, 1]).unwrap(),
        2,
        None,
    );
    check::<crate::field::Gf4>(
        &Matrix::new_field::<crate::field::Gf4>(2, 3, vec![1, 2, 3, 3, 1, 2]).unwrap(),
        2,
        None,
    );
}

#[test]
fn generator_loops_allocate_nothing() {
    let table = binary_scalar_table();
    let basis = Matrix::new::<2>(3, 4, vec![1, 1, 0, 0, 0, 1, 1, 0, 0, 0, 1, 1]).unwrap();
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..8 {
            let _ = confinement_by_generators::<2>(&basis, 4, &table, &table, 0, 4).unwrap();
            let _ =
                certify_rank_one_transfer_by_generators::<2>(&basis, 4, &table, &table, 0, 4, 0)
                    .unwrap();
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn selected_tables_preserve_costs_rejections_and_witness_ties() {
    fn check<F: FiniteField>(digest: &mut blake3::Hasher) {
        let costs: Vec<u32> = (0..F::ORDER).map(u32::from).collect();
        let inner = scalar_table::<F>(&costs);
        let target_costs: Vec<u32> = costs.iter().rev().map(|cost| cost + 1).collect();
        let target = scalar_table::<F>(&target_costs);
        let sparse = CostTable::from_entries_field::<F>(
            1,
            1,
            inner
                .entries_field::<F>()
                .unwrap()
                .into_iter()
                .filter(|(label, _)| label.as_slice()[0] != F::ORDER - 1),
        )
        .unwrap();
        let basis = Matrix::new_field::<F>(2, 4, vec![1, 1, 0, 1, 0, 1, 1, 1]).unwrap();
        for ordinary in [&inner, &sparse] {
            for target_block in 0..4 {
                let exact = confinement_by_generators_field::<F>(
                    &basis,
                    4,
                    ordinary,
                    &target,
                    target_block,
                    3,
                )
                .unwrap();
                digest.update(format!("{exact:?}").as_bytes());
                for radius in 0..=exact.zero_cost + 1 {
                    let certificate = certify_rank_one_transfer_by_generators_field::<F>(
                        &basis,
                        4,
                        ordinary,
                        &target,
                        target_block,
                        3,
                        radius,
                    )
                    .unwrap();
                    assert_eq!(certificate.transfers_completely, radius < exact.cost);
                    digest.update(format!("{certificate:?}").as_bytes());
                }
                let mut cache = crate::contextual::RankOneProbeCache::<F>::new(
                    ordinary,
                    &target,
                    4,
                    target_block,
                    3,
                )
                .unwrap();
                let cold = cache.context_cost_cached(&basis).unwrap();
                assert_eq!(cold.cost, exact.cost);
                digest.update(format!("{cold:?}").as_bytes());
                let warm = cache.context_cost_cached(&basis).unwrap();
                assert_eq!(warm.cost, exact.cost);
                assert_eq!(warm.work.scalar_probes, 0);
                digest.update(format!("{warm:?}").as_bytes());
            }
        }
    }
    let mut digest = blake3::Hasher::new();
    check::<Prime<2>>(&mut digest);
    check::<crate::field::Gf4>(&mut digest);
    assert_eq!(
        digest.finalize().to_hex().as_str(),
        "991e01883e714420d62ae552915b4618c74357f0f21751021928f55b69cfa173"
    );
}

#[test]
fn rank_one_certificate_keeps_zero_width_block_behavior() {
    let zero = Matrix::zeros::<2>(0, 1).unwrap();
    let table = CostTable::from_entries::<2>(0, 1, [(zero, 0)]).unwrap();
    let basis = Matrix::zeros::<2>(1, 0).unwrap();
    let answer =
        certify_rank_one_transfer_by_generators::<2>(&basis, 3, &table, &table, 2, 3, 0).unwrap();
    assert_eq!(answer.obstruction_cost, Some(0));
    assert_eq!(answer.candidates_examined, 1);
    assert_eq!(answer.local_lookups, 4);
}
