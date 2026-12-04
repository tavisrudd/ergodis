use super::*;

fn pow_mod(mut base: u64, mut exponent: u32, modulus: u64) -> u64 {
    let mut result = 1;
    while exponent != 0 {
        if exponent & 1 != 0 {
            result = result * base % modulus;
        }
        base = base * base % modulus;
        exponent >>= 1;
    }
    result
}

#[test]
fn product_twist_matches_materialized_product() {
    let character = PrimeQuadraticCharacter::new(101).unwrap();
    let left = [3, 2, 1];
    let right = [5, 0, 4];
    let product = [15, 10, 17, 8, 4];
    let direct = character
        .product_polynomial_census_range_reduced(0..101, &[&left, &right])
        .unwrap();
    assert_eq!(
        direct,
        character.polynomial_census_reduced(&product).unwrap()
    );
}

#[test]
fn reports_squarefree_and_repeated_factors() {
    let character = PrimeQuadraticCharacter::new(101).unwrap();
    let squarefree = character.polynomial_degeneracy_reduced(&[1, 0, 1]).unwrap();
    assert_eq!(
        (squarefree.degree(), squarefree.repeated_factor_degree()),
        (2, 0)
    );
    let repeated = character.polynomial_degeneracy_reduced(&[1, 2, 1]).unwrap();
    assert_eq!(
        (repeated.degree(), repeated.repeated_factor_degree()),
        (2, 1)
    );
}

fn assert_descent_fixture(
    modulus: u32,
    phi: &[i128],
    descended: &[i128],
    expected: (i64, i64, i64),
) {
    let character = PrimeQuadraticCharacter::new(modulus).unwrap();
    let phi = character.reduce_coefficients(phi);
    let descended = character.reduce_coefficients(descended);
    let slope = character.reduce_coefficients(&[-4])[0];
    let s = character.polynomial_census_reduced(&phi).unwrap().sum();
    let s1 = character
        .polynomial_census_reduced(&descended)
        .unwrap()
        .sum();
    let s2 = character
        .linear_twist_polynomial_census_reduced(0..character.modulus(), &descended, 1, slope)
        .unwrap()
        .sum();
    assert_eq!((s, s1, s2), expected);
    assert_eq!(s, s1 + s2);
}

#[test]
fn rejects_non_odd_primes() {
    for modulus in [0, 1, 2, 4, 9, 15, 25] {
        assert_eq!(
            PrimeQuadraticCharacter::new(modulus).unwrap_err(),
            CharacterSumError::NotOddPrime
        );
    }
}

#[test]
fn residue_map_matches_euler_criterion() {
    for modulus in [3, 5, 7, 11, 97] {
        let character = PrimeQuadraticCharacter::new(modulus).unwrap();
        for value in 0..modulus {
            let expected = if value == 0 {
                0
            } else if pow_mod(u64::from(value), (modulus - 1) / 2, u64::from(modulus)) == 1 {
                1
            } else {
                -1
            };
            assert_eq!(character.character_i128(i128::from(value)), expected);
        }
        assert_eq!(
            character.character_i128(-1),
            if modulus % 4 == 1 { 1 } else { -1 }
        );
    }
}

#[test]
fn polynomial_census_is_witnessed_and_range_composable() {
    let character = PrimeQuadraticCharacter::new(5).unwrap();
    let coefficients = character.reduce_coefficients(&[1, 0, 1]);
    let full = character.polynomial_census_reduced(&coefficients).unwrap();
    assert_eq!(
        character
            .polynomial_census_via_recurrence_reduced(&coefficients)
            .unwrap(),
        full
    );
    assert_eq!((full.positive(), full.negative(), full.zero()), (1, 2, 2));
    assert_eq!(full.sum(), -1);
    let left = character
        .polynomial_census_range_reduced(0..2, &coefficients)
        .unwrap();
    let right = character
        .polynomial_census_range_reduced(2..5, &coefficients)
        .unwrap();
    assert_eq!(left.checked_merge(right).unwrap(), full);
}

#[test]
fn descent_character_sums_match_independent_integer_oracle() {
    let phi3 = [36, -108, 213, -246, 213, -108, 36];
    let descended3 = [36, -108, 105, -36];
    assert_descent_fixture(5, &phi3, &descended3, (2, -1, 3));
    assert_descent_fixture(7, &phi3, &descended3, (7, 4, 3));
    assert_descent_fixture(11, &phi3, &descended3, (-1, 0, -1));
    assert_descent_fixture(
        7,
        &[
            64, -320, 976, -1984, 3008, -3424, 3008, -1984, 976, -320, 64,
        ],
        &[64, -320, 656, -672, 336, -64],
        (2, -2, 4),
    );
    assert_descent_fixture(
        11,
        &[
            100, -700, 2925, -8450, 18515, -31800, 43765, -48610, 43765, -31800, 18515, -8450,
            2925, -700, 100,
        ],
        &[100, -700, 2225, -4000, 4290, -2640, 825, -100],
        (-7, -6, -1),
    );
}

#[test]
fn invalid_reduced_inputs_fail_closed() {
    let character = PrimeQuadraticCharacter::new(7).unwrap();
    assert_eq!(
        character.polynomial_census_range_reduced(0..8, &[1]),
        Err(CharacterSumError::InvalidRange)
    );
    assert_eq!(
        character.polynomial_census_reduced(&[7]),
        Err(CharacterSumError::UnreducedInput)
    );
}

#[test]
fn higher_character_table_partitions_the_multiplicative_group() {
    let character = PrimeMultiplicativeCharacter::new(7, 3).unwrap();
    assert_eq!(character.modulus(), 7);
    assert_eq!(character.order(), 3);
    assert_eq!(character.class_table_bytes(), 7);
    assert_eq!(character.class_i128(0), None);
    let census = character.polynomial_census_reduced(&[0, 1]).unwrap();
    assert_eq!(census.coefficients(), &[2, 2, 2]);
    assert_eq!(census.zero(), 1);
    assert_eq!(census.total(), 7);
    let restricted = character
        .polynomial_census_on_class_reduced(1, &[0, 1])
        .unwrap();
    assert_eq!(restricted.coefficients(), &[0, 2, 0]);
    assert_eq!(restricted.total(), 2);
}

#[test]
fn cyclotomic_and_jacobi_censuses_are_exact_witnesses() {
    let character = PrimeMultiplicativeCharacter::new(7, 2).unwrap();
    let cyclotomic = character.cyclotomic_census().unwrap();
    assert_eq!(cyclotomic.order(), 2);
    assert_eq!(cyclotomic.counts().iter().sum::<u32>(), 5);
    for left in 0..2 {
        for right in 0..2 {
            let expected = (1..7)
                .filter(|&value| value + 1 != 7)
                .filter(|&value| {
                    character.class_i128(i128::from(value)) == Some(left)
                        && character.class_i128(i128::from(value + 1)) == Some(right)
                })
                .count() as u32;
            assert_eq!(cyclotomic.count(left, right), Some(expected));
        }
    }
    let jacobi = character.jacobi_census(1, 1);
    assert_eq!(jacobi.total(), 7);
    assert_eq!(jacobi.zero(), 2);
    assert_eq!(jacobi.coefficients().iter().sum::<u32>(), 5);
    assert_eq!(
        i64::from(jacobi.coefficients()[0]) - i64::from(jacobi.coefficients()[1]),
        1
    );
}

#[test]
fn higher_character_rejects_invalid_orders() {
    assert_eq!(
        PrimeMultiplicativeCharacter::new(7, 4).unwrap_err(),
        CharacterSumError::InvalidCharacterOrder
    );
    assert_eq!(
        PrimeMultiplicativeCharacter::new(9, 2).unwrap_err(),
        CharacterSumError::NotOddPrime
    );
}

#[test]
fn order_two_census_recovers_the_quadratic_character_sum() {
    for modulus in [3, 5, 7, 11, 97] {
        let quadratic = PrimeQuadraticCharacter::new(modulus).unwrap();
        let higher = PrimeMultiplicativeCharacter::new(modulus, 2).unwrap();
        let polynomial = higher.reduce_coefficients(&[3, -2, 5, 1]);
        let expected = quadratic.polynomial_census_reduced(&polynomial).unwrap();
        let actual = higher.polynomial_census_reduced(&polynomial).unwrap();
        assert_eq!(
            higher
                .polynomial_census_via_recurrence_reduced(&polynomial)
                .unwrap(),
            actual
        );
        assert_eq!(actual.zero(), expected.zero());
        assert_eq!(actual.coefficients()[0], expected.positive());
        assert_eq!(actual.coefficients()[1], expected.negative());
    }
}

#[test]
fn multiplicative_censuses_preserve_all_class_widths_without_hot_allocations() {
    use ergodis_test_alloc::{measure_allocations, AllocationEvents};

    for (modulus, order, bytes) in [
        (65_537, 128, 1),
        (65_537, 256, 2),
        (65_537, 65_536, 4),
        (1_021, 255, 1),
        (131_071, 65_535, 2),
    ] {
        let character = PrimeMultiplicativeCharacter::new(modulus, order).unwrap();
        assert_eq!(character.class_table_bytes(), modulus as usize * bytes);
        assert_eq!(character.class_i128(0), None);
        let mut value = 1;
        for exponent in 0..modulus - 1 {
            assert_eq!(
                character.class_i128(i128::from(value)),
                Some(exponent % order)
            );
            value = mul_mod(value, character.generator(), modulus);
        }
        for coefficients in [&[][..], &[0, 1], &[1, 2, 1]] {
            for input_class in [None, Some(0), Some(order - 1)] {
                let mut recurrence = compile_recurrence(modulus, coefficients).unwrap();
                let mut expected = RootOfUnityCensus {
                    coefficients: vec![0; order as usize].into_boxed_slice(),
                    zero: 0,
                };
                for x in 0..modulus {
                    let value = recurrence.next_value().unwrap();
                    if input_class.is_none() || character.class_i128(i128::from(x)) == input_class {
                        PrimeMultiplicativeCharacter::tally_class(
                            character.class_i128(i128::from(value)),
                            &mut expected,
                        );
                    }
                }
                let (_, events) = measure_allocations(|| {
                    for _ in 0..2 {
                        let actual = match input_class {
                            None => character.polynomial_census_reduced(coefficients),
                            Some(class) => {
                                character.polynomial_census_on_class_reduced(class, coefficients)
                            }
                        }
                        .unwrap();
                        assert_eq!(actual, expected);
                    }
                });
                assert_eq!(events, AllocationEvents::default());
            }
        }
        assert_eq!(
            character.polynomial_census_reduced(&[modulus]),
            Err(CharacterSumError::UnreducedInput)
        );
        assert_eq!(
            character.polynomial_census_on_class_reduced(order, &[0, 1]),
            Err(CharacterSumError::InvalidCharacterClass)
        );
    }
}

#[test]
#[ignore = "counter guard"]
fn multiplicative_census_counter_probe() {
    use sha2::{Digest, Sha256};

    let order: u32 = std::env::var("ERGODIS_CHARACTER_ORDER")
        .unwrap()
        .parse()
        .unwrap();
    let restricted: bool = std::env::var("ERGODIS_CHARACTER_RESTRICTED")
        .unwrap()
        .parse()
        .unwrap();
    let repeats: u64 = std::env::var("ERGODIS_CHARACTER_REPEATS")
        .unwrap()
        .parse()
        .unwrap();
    let character = PrimeMultiplicativeCharacter::new(65_537, order).unwrap();
    let coefficients = [1, 2, 1];
    let mut last = None;
    for _ in 0..repeats {
        last = Some(std::hint::black_box(
            if restricted {
                character.polynomial_census_on_class_reduced(0, std::hint::black_box(&coefficients))
            } else {
                character.polynomial_census_reduced(std::hint::black_box(&coefficients))
            }
            .unwrap(),
        ));
    }
    let census = last.unwrap();
    let mut digest = Sha256::new();
    digest.update(census.zero().to_le_bytes());
    for count in census.coefficients() {
        digest.update(count.to_le_bytes());
    }
    println!(
        "order={order} restricted={restricted} repeats={repeats} work={} total={} census={:x}",
        repeats * u64::from(character.modulus()),
        census.total(),
        digest.finalize()
    );
}
