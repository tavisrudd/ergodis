use super::*;

#[test]
fn reduction_mod_x_p_minus_x_preserves_every_field_value() {
    let modulus = 7;
    let coefficients = [3, 2, 0, 0, 0, 0, 0, 5, 4, 1, 0, 0, 0, 6];
    let reduced = reduce_prime_polynomial_function(modulus, &coefficients).unwrap();
    assert!(reduced.len() <= modulus as usize);
    for x in 0..modulus {
        assert_eq!(
            evaluate_reduced(&coefficients, x, modulus),
            evaluate_reduced(&reduced, x, modulus)
        );
    }
}

#[test]
fn recurrence_matches_horner_and_rewinds_without_recompiling() {
    let modulus = 101;
    let coefficients = [3, 2, 5, 7, 11, 13, 17];
    let mut recurrence = PrimePolynomialRecurrence::compile(modulus, &coefficients).unwrap();
    for x in 0..modulus {
        assert_eq!(
            recurrence.next_value(),
            Some(evaluate_reduced(&coefficients, x, modulus))
        );
    }
    assert_eq!(recurrence.next_value(), None);
    recurrence.rewind();
    assert_eq!(recurrence.position(), 0);
    assert_eq!(recurrence.next_value(), Some(coefficients[0]));
}

#[test]
fn only_prime_moduli_are_accepted() {
    // 65521 is the largest 16-bit prime, so its square has no small factor.
    for modulus in [0, 1, 4, 65_521 * 65_521] {
        assert_eq!(
            PrimePolynomialRecurrence::compile(modulus, &[]).unwrap_err(),
            PrimePolynomialError::NotPrime,
            "{modulus}"
        );
    }
    // 4294967291 is the largest 32-bit prime.
    for modulus in [2, 4_294_967_291] {
        assert!(
            PrimePolynomialRecurrence::compile(modulus, &[1]).is_ok(),
            "{modulus}"
        );
    }
}

#[test]
fn constant_and_zero_functions_have_one_cell_recurrences() {
    for coefficients in [&[][..], &[0][..], &[5][..]] {
        let mut recurrence = PrimePolynomialRecurrence::compile(7, coefficients).unwrap();
        let expected = coefficients.first().copied().unwrap_or(0);
        assert_eq!(recurrence.differences.len(), 1);
        for _ in 0..7 {
            assert_eq!(recurrence.next_value(), Some(expected));
        }
    }
}
