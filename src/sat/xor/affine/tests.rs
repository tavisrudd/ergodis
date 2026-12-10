use super::*;
use crate::Matrix;

#[test]
fn fully_reduced_rows_match_independent_byte_matrix_and_source_sums() {
    let mut seed = 7_u64;
    for n in [0, 1, 7, 63, 64, 65, 129] {
        for _ in 0..8 {
            let mut rows = Vec::new();
            let mut bytes = Vec::new();
            for _ in 0..n.min(48) {
                let mut support = Vec::new();
                for v in 1..=n {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    if seed >> 60 == 0 && support.len() < 8 {
                        support.push(v as u32);
                    }
                }
                let rhs = (seed & 1) as u8;
                let mut row = ParityRow {
                    support: [0; 8],
                    clause_start: 0,
                    width: support.len() as u8,
                    rhs,
                };
                for (out, &v) in row.support.iter_mut().zip(&support) {
                    *out = v;
                }
                let mut data = vec![0; n + 1];
                for &v in &support {
                    data[v as usize - 1] = 1;
                }
                data[n] = rhs;
                bytes.extend(data);
                rows.push(row);
            }
            let reference = Matrix::new::<2>(rows.len(), n + 1, bytes)
                .unwrap()
                .canonical_row_basis::<2>()
                .unwrap();
            let columns: Vec<_> = (1..=n as u32).collect();
            let reduced =
                reduce_parity_rows(&rows, &columns, true, ParityLimits::default()).unwrap();
            // The augmented contradiction pivot is intentionally not used to
            // clear right-hand sides in the affine representation.
            for pivot in 0..=n {
                let Some(actual) = reduced.row(pivot) else {
                    continue;
                };
                let mut sum = vec![0_u8; n + 1];
                for (i, source) in rows.iter().enumerate() {
                    if reduced.source_rows(pivot).unwrap()[i / 64] >> (i % 64) & 1 != 0 {
                        for &v in &source.support[..source.width as usize] {
                            sum[v as usize - 1] ^= 1;
                        }
                        sum[n] ^= source.rhs;
                    }
                }
                for (i, &value) in sum.iter().enumerate() {
                    assert_eq!((actual[i / 64] >> (i % 64)) & 1, u64::from(value));
                }
                let expected = (0..reference.rows())
                    .map(|r| reference.row(r))
                    .find(|row| row.iter().position(|&v| v != 0) == Some(pivot))
                    .unwrap();
                for i in 0..n {
                    assert_eq!(sum[i], expected[i]);
                }
                if !reduced.contradiction() {
                    assert_eq!(sum[n], expected[n]);
                }
            }
        }
    }
}

#[test]
fn completion_preserves_free_values_and_rejects_invalid_permutations() {
    let rows = [ParityRow {
        support: [1, 2, 3, 0, 0, 0, 0, 0],
        clause_start: 0,
        width: 3,
        rhs: 1,
    }];
    let reduced = reduce_parity_rows(&rows, &[3, 1, 2], false, ParityLimits::default()).unwrap();
    for free in 0..4 {
        let mut assignment = [free << 1];
        reduced.complete_assignment(&mut assignment).unwrap();
        assert_eq!(assignment[0].count_ones() & 1, 1);
        assert_eq!(assignment[0] >> 1, free);
    }
    assert!(reduce_parity_rows(&rows, &[1, 1, 3], false, ParityLimits::default()).is_err());
}

#[test]
fn parity_reduction_admits_its_variable_and_row_limits() {
    use crate::sat::tests::assert_refused;
    let columns = |n: u32| (1..=n).collect::<Vec<_>>();
    let limits = ParityLimits::default();
    assert!(reduce_parity_rows(&[], &columns(65_534), false, limits).is_ok());
    let result = reduce_parity_rows(&[], &columns(65_535), false, limits);
    assert_refused(result, Resource::Variables, 65_534);
    let row = ParityRow {
        support: [1, 0, 0, 0, 0, 0, 0, 0],
        clause_start: 0,
        width: 1,
        rhs: 0,
    };
    assert!(reduce_parity_rows(&vec![row.clone(); 65_535], &columns(1), false, limits).is_ok());
    let result = reduce_parity_rows(&vec![row; 65_536], &columns(1), false, limits);
    assert_refused(result, Resource::References, 65_535);
}
