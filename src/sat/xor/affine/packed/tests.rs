use super::*;

#[test]
fn wide_rows_match_independent_byte_elimination_and_source_sums() {
    use proptest::{prelude::*, strategy::ValueTree, test_runner::TestRunner};
    let mut runner = TestRunner::deterministic();
    for n in [0, 1, 8, 63, 64, 65, 129] {
        for _ in 0..12 {
            let input =
                proptest::collection::vec(proptest::collection::vec(any::<bool>(), n + 1), 0..24)
                    .new_tree(&mut runner)
                    .unwrap()
                    .current();
            let stride = (n + 1).div_ceil(64);
            let mut packed = vec![0; input.len() * stride];
            for (row, values) in input.iter().enumerate() {
                for (j, &bit) in values.iter().enumerate() {
                    packed[row * stride + j / 64] |= u64::from(bit) << (j % 64);
                }
            }
            for mode in [AffineReductionMode::Echelon, AffineReductionMode::Full] {
                let mut reference: Vec<Option<Vec<bool>>> = vec![None; n + 1];
                let mut order = Vec::new();
                for values in &input {
                    let mut row = values.clone();
                    for pivot in 0..=n {
                        if !row[pivot] {
                            continue;
                        }
                        if let Some(other) = &reference[pivot] {
                            for (value, &bit) in row.iter_mut().zip(other) {
                                *value ^= bit;
                            }
                        } else {
                            reference[pivot] = Some(row);
                            order.push(pivot as u32);
                            break;
                        }
                    }
                }
                if mode == AffineReductionMode::Full {
                    for pivot in (0..n).rev() {
                        let Some(mut row) = reference[pivot].take() else {
                            continue;
                        };
                        for other in pivot + 1..n {
                            if row[other] {
                                if let Some(reducer) = &reference[other] {
                                    for (value, &bit) in row.iter_mut().zip(reducer) {
                                        *value ^= bit;
                                    }
                                }
                            }
                        }
                        reference[pivot] = Some(row);
                    }
                }
                for labels in [false, true] {
                    let reduced = reduce_affine_rows(
                        &packed,
                        &(1..=n as u32).collect::<Vec<_>>(),
                        labels,
                        mode,
                        ParityLimits::default(),
                    )
                    .unwrap();
                    assert_eq!(&*reduced.pivots, order);
                    for (pivot, expected) in reference.iter().enumerate() {
                        let actual = reduced.system.row(pivot);
                        assert_eq!(actual.is_some(), expected.is_some());
                        let (Some(actual), Some(expected)) = (actual, expected) else {
                            continue;
                        };
                        for (j, &bit) in expected.iter().enumerate() {
                            assert_eq!((actual[j / 64] >> (j % 64)) & 1 != 0, bit);
                        }
                        if labels {
                            let sources = reduced.system.source_rows(pivot).unwrap();
                            let mut sum = vec![0; stride];
                            for (i, row) in packed.chunks_exact(stride).enumerate() {
                                if sources[i / 64] >> (i % 64) & 1 != 0 {
                                    for (out, &word) in sum.iter_mut().zip(row) {
                                        *out ^= word;
                                    }
                                }
                            }
                            assert_eq!(actual, sum);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn packed_input_rejects_shape_padding_permutation_and_capacity_errors() {
    for (rows, columns) in [
        (vec![1, 2], vec![1, 1]),
        (vec![4], vec![1]),
        (vec![0], (1..=65).collect()),
    ] {
        assert!(reduce_affine_rows(
            &rows,
            &columns,
            true,
            AffineReductionMode::Full,
            ParityLimits::default()
        )
        .is_err());
    }
    assert!(matches!(
        reduce_affine_rows(
            &[1],
            &[1],
            false,
            AffineReductionMode::Full,
            ParityLimits {
                input_bytes: 0,
                workspace_bytes: 0
            }
        ),
        Err(StructuredSatError::Capacity | StructuredSatError::Refused(_))
    ));
}

#[test]
fn prepared_wide_insertion_allocates_nothing() {
    let (input, mut basis, mut label) = prepared();
    let (result, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..64 {
            basis.reset::<true>();
            insert::<true>(&input, 129, &mut basis, &mut label)?;
        }
        Ok::<_, StructuredSatError>(())
    });
    result.unwrap();
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
}

fn prepared() -> ([u64; 6], PackedBinaryReducer<0, true>, [u64; 1]) {
    (
        [u64::MAX, u64::MAX, 1, 0, u64::MAX, 2],
        PackedBinaryReducer::<0, true>::new(130, 2, 1).unwrap(),
        [0],
    )
}

#[test]
#[ignore = "prepared packed insertion instruction and symbol probe"]
fn profile_packed_insertion() {
    let (input, mut basis, mut label) = prepared();
    let iterations: u64 = std::env::var("ERGODIS_PREPARED_ITERATIONS")
        .map(|v| v.parse().unwrap())
        .unwrap_or(1_000_000);
    for _ in 0..iterations {
        basis.reset::<true>();
        insert::<true>(std::hint::black_box(&input), 129, &mut basis, &mut label).unwrap();
    }
    assert_eq!(basis.rank(), 2);
}
