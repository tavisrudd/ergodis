use super::*;

/// The forms of `lattice` as dense rows over its unknowns.
fn forms(lattice: &Lattice) -> Vec<Vec<i128>> {
    (0..lattice.len())
        .map(|k| {
            let mut row = vec![0; lattice.len()];
            for (t, c) in lattice.form(k) {
                row[lattice.column[t as usize] as usize] = c;
            }
            row
        })
        .collect()
}

fn determinant(mut m: Vec<Vec<i128>>) -> i128 {
    // Fraction-free Gaussian elimination (Bareiss) on a small matrix.
    let n = m.len();
    let mut sign = 1;
    let mut prev = 1;
    for k in 0..n {
        if m[k][k] == 0 {
            let Some(r) = (k + 1..n).find(|&r| m[r][k] != 0) else {
                return 0;
            };
            m.swap(k, r);
            sign = -sign;
        }
        for i in k + 1..n {
            for j in k + 1..n {
                m[i][j] = (m[i][j] * m[k][k] - m[i][k] * m[k][j]) / prev;
            }
        }
        prev = m[k][k];
    }
    sign * m[n - 1][n - 1]
}

#[test]
fn extended_gcd_gives_bezout_coefficients() {
    for (a, b) in [(4, 6), (-4, 6), (0, -5), (7, 0), (1000000007, -998244353)] {
        let (g, s, t) = extended_gcd(a, b).expect("in range");
        assert!(g > 0);
        assert_eq!(a % g, 0);
        assert_eq!(b % g, 0);
        assert_eq!(s * a + t * b, g);
    }
    assert_eq!(extended_gcd(0, 0), None);
}

#[test]
fn one_equation_fixes_its_gcd_form() {
    // 4 y + 5 x + 5 z = 5 over terms y = 1, x = 2, z = 3.
    let mut lattice = Lattice::new(4);
    lattice
        .add_equation(&[(1, 4), (2, 5), (3, 5)])
        .expect("fits");
    lattice.reduce().expect("in range");
    assert_eq!(lattice.rank(), 1);
    assert_eq!(lattice.len(), 3);
    // The echelon row is the gcd of the coefficients, then zeros.
    assert_eq!(lattice.echelon(0, 0).abs(), 1);
    assert_eq!(lattice.echelon(0, 1), 0);
    assert_eq!(lattice.echelon(0, 2), 0);
    let w = forms(&lattice);
    assert_eq!(determinant(w.clone()).abs(), 1);
    // The fixed form is the equation itself up to sign: every solution
    // gives it the value 5.
    let fixed = &w[0];
    assert!(fixed == &vec![4, 5, 5] || fixed == &vec![-4, -5, -5]);
}

#[test]
fn a_system_without_integer_solutions_has_a_fractional_fixed_form() {
    // x + y = 1 and x - y = 0 have the one rational solution x = y = 1/2.
    let mut lattice = Lattice::new(3);
    lattice.add_equation(&[(1, 1), (2, 1)]).expect("fits");
    lattice.add_equation(&[(1, 1), (2, -1)]).expect("fits");
    lattice.reduce().expect("in range");
    assert_eq!(lattice.rank(), 2);
    let w = forms(&lattice);
    assert_eq!(determinant(w.clone()).abs(), 1);
    // `W` is unimodular, so some form takes x = y = 1/2 to a non-integer.
    assert!(w.iter().any(|row| (row[0] + row[1]) % 2 != 0));
}

#[test]
fn dependent_equations_do_not_raise_the_rank() {
    let mut lattice = Lattice::new(4);
    lattice.add_equation(&[(1, 2), (2, 3)]).expect("fits");
    lattice.add_equation(&[(1, 4), (2, 6)]).expect("fits");
    lattice.add_equation(&[(3, 1)]).expect("fits");
    lattice.reduce().expect("in range");
    assert_eq!(lattice.rank(), 2);
    assert_eq!(lattice.len(), 3);
    assert_eq!(determinant(forms(&lattice)).abs(), 1);
}

#[test]
fn a_cleared_workspace_starts_a_new_system() {
    let mut lattice = Lattice::new(5);
    lattice.add_equation(&[(1, 3), (2, 7)]).expect("fits");
    lattice.reduce().expect("in range");
    lattice.clear();
    assert!(!lattice.has(1));
    lattice.add_equation(&[(4, 2), (3, 6)]).expect("fits");
    lattice.reduce().expect("in range");
    assert_eq!(lattice.len(), 2);
    assert_eq!(lattice.rank(), 1);
    assert_eq!(determinant(forms(&lattice)).abs(), 1);
}

#[test]
fn the_workspace_refuses_too_many_unknowns() {
    let mut lattice = Lattice::new(MAX_UNKNOWNS + 2);
    let form: Vec<(u32, i64)> = (1..=MAX_UNKNOWNS as u32 + 1).map(|t| (t, 1)).collect();
    assert_eq!(lattice.add_equation(&form), Err(Full::Capacity));
}

/// `U W` is the identity and the free columns of `U` are pairwise reduced:
/// no column gets shorter by subtracting a multiple of another.
fn assert_inverse_and_reduced(lattice: &Lattice) {
    let n = lattice.len();
    let u = |i: usize, k: usize| lattice.transform(i, k);
    let w = |k: usize, j: usize| lattice.cells[W + k * MAX_UNKNOWNS + j];
    for i in 0..n {
        for j in 0..n {
            let product: i128 = (0..n).map(|k| u(i, k) * w(k, j)).sum();
            assert_eq!(product, i128::from(i == j), "(U W)[{i}][{j}]");
        }
    }
    for a in lattice.rank()..n {
        for b in lattice.rank()..n {
            if a == b {
                continue;
            }
            let dot: i128 = (0..n).map(|r| u(r, a) * u(r, b)).sum();
            let norm: i128 = (0..n).map(|r| u(r, b) * u(r, b)).sum();
            assert!(2 * dot.abs() <= norm, "columns {a} and {b} not reduced");
        }
    }
}

#[test]
fn free_directions_are_short_and_inverse_to_the_forms() {
    for system in [
        vec![vec![(1, 567_070_809), (2, 72)]],
        vec![vec![(1, 4), (2, 5), (3, 5)]],
        vec![vec![(1, 1), (2, 1000), (3, 1001), (4, 999)]],
        vec![
            vec![(1, 3), (2, 55), (3, 6), (4, -19)],
            vec![(3, 1), (5, 89)],
        ],
    ] {
        let mut lattice = Lattice::new(6);
        for equation in &system {
            lattice.add_equation(equation).expect("fits");
        }
        lattice.reduce().expect("in range");
        assert_eq!(lattice.rank(), system.len());
        assert_inverse_and_reduced(&lattice);
        // Every free direction solves the homogeneous system.
        for k in lattice.rank()..lattice.len() {
            for equation in &system {
                let sum: i128 = equation
                    .iter()
                    .map(|&(t, c)| {
                        i128::from(c) * lattice.transform(lattice.column[t as usize] as usize, k)
                    })
                    .sum();
                assert_eq!(sum, 0);
            }
        }
    }
}

#[test]
fn an_entry_past_128_bits_is_an_overflow() {
    // Reducing 2 x1 + 3 x2 combines the columns into 3 * c1 - 2 * c2 for
    // the second equation, whose entries are near the largest i128.
    let mut lattice = Lattice::new(3);
    lattice.add_equation(&[(1, 2), (2, 3)]).expect("fits");
    lattice.add_equation(&[(1, 1), (2, 1)]).expect("fits");
    lattice.cells[MAX_UNKNOWNS] = i128::MAX;
    lattice.cells[MAX_UNKNOWNS + 1] = i128::MAX;
    assert_eq!(lattice.reduce(), Err(Full::Overflow));
}
