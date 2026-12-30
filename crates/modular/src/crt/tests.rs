use super::*;
use crate::test_support::XorShift;

fn random_biguint(rng: &mut XorShift, words: usize) -> BigUint {
    BigUint::from_slice(
        &(0..2 * words)
            .map(|_| rng.next_u64() as u32)
            .collect::<Vec<u32>>(),
    )
}

fn round_trip_signed(basis: &CrtBasis, value: &BigInt) -> BigInt {
    let mut residues = vec![0u64; basis.len()];
    basis.residues(value, &mut residues).unwrap();
    let mut digits = vec![0u64; basis.len()];
    basis
        .reconstruct_signed(|i| residues[i], &mut digits)
        .unwrap()
}

#[test]
fn residues_round_trip_through_both_lifts() {
    let mut rng = XorShift(47);
    for primes in [1usize, 2, 5, 17] {
        let basis = CrtBasis::new(&ntt_primes(24).take(primes).collect::<Vec<_>>()).unwrap();
        let product = BigInt::from(basis.product().clone());
        let half: BigInt = &product / 2u32;
        let mut values = vec![
            BigInt::from(0),
            BigInt::from(-1),
            half.clone(),
            -half.clone(),
        ];
        for _ in 0..20 {
            let magnitude = BigInt::from(random_biguint(&mut rng, primes)) % &half;
            values.push(magnitude.clone());
            values.push(-magnitude);
        }
        for value in values {
            assert_eq!(round_trip_signed(&basis, &value), value);
            let mut residues = vec![0u64; basis.len()];
            basis.residues(&value, &mut residues).unwrap();
            let mut digits = vec![0u64; basis.len()];
            let canonical = ((&value % &product) + &product) % &product;
            let unsigned = basis
                .reconstruct_unsigned(|i| residues[i], &mut digits)
                .unwrap();
            assert_eq!(BigInt::from(unsigned), canonical);
        }
    }
}

#[test]
fn constructors_take_the_shortest_sufficient_prefix() {
    for bits in [0u32, 1, 61, 62, 124, 1000] {
        let bound = BigUint::from(1u32) << bits;
        let unsigned = CrtBasis::for_unsigned(&bound, 30).unwrap();
        assert!(*unsigned.product() > bound, "bits={bits}");
        let without_last: BigUint = unsigned.fields()[..unsigned.len() - 1]
            .iter()
            .map(|field| BigUint::from(field.modulus()))
            .product();
        assert!(without_last <= bound, "bits={bits}");
        let signed = CrtBasis::for_signed(&bound, 30).unwrap();
        assert!(*signed.product() > &bound << 1u32, "bits={bits}");
        let extreme = BigInt::from(bound.clone());
        assert_eq!(round_trip_signed(&signed, &extreme), extreme);
        assert_eq!(round_trip_signed(&signed, &-extreme.clone()), -extreme);
    }
}

#[test]
fn exhausted_primes_are_refused() {
    let only: Vec<u64> = ntt_primes(57).collect();
    assert_eq!(only.len(), 1);
    let exact = BigUint::from(only[0]);
    assert_eq!(
        CrtBasis::for_unsigned(&exact, 57).unwrap_err(),
        CrtError::PrimesExhausted
    );
    assert!(CrtBasis::for_unsigned(&(exact - 1u32), 57).is_ok());
    assert_eq!(
        CrtBasis::for_unsigned(&BigUint::from(1u32), 61).unwrap_err(),
        CrtError::PrimesExhausted
    );
}

#[test]
fn invalid_bases_and_short_slices_are_refused() {
    assert_eq!(CrtBasis::new(&[]).unwrap_err(), CrtError::Empty);
    assert_eq!(
        CrtBasis::new(&[5, 9]).unwrap_err(),
        CrtError::InvalidModulus(9)
    );
    assert_eq!(
        CrtBasis::new(&[2, 5]).unwrap_err(),
        CrtError::InvalidModulus(2)
    );
    assert_eq!(
        CrtBasis::new(&[7, 5, 7]).unwrap_err(),
        CrtError::InvalidModulus(7)
    );
    let basis = CrtBasis::new(&[5, 7, 11]).unwrap();
    let mut short = [0u64; 2];
    assert_eq!(
        basis.residues(&BigInt::from(3), &mut short),
        Err(CrtError::ShortSlice)
    );
    assert_eq!(
        basis.reconstruct_unsigned(|_| 0, &mut short).unwrap_err(),
        CrtError::ShortSlice
    );
}

#[test]
fn unsupported_two_adicity_is_refused() {
    let one = BigUint::from(1u32);
    assert_eq!(
        CrtBasis::for_unsigned(&one, 0).unwrap_err(),
        CrtError::InvalidTwoAdicity
    );
    assert_eq!(
        CrtBasis::for_signed(&one, 62).unwrap_err(),
        CrtError::InvalidTwoAdicity
    );
}

#[test]
fn repeated_residue_reduction_does_not_allocate() {
    let basis = CrtBasis::for_signed(&(BigUint::from(1u32) << 2000u32), 20).unwrap();
    let mut rng = XorShift(53);
    let value = -BigInt::from(random_biguint(&mut rng, 30));
    let mut residues = vec![0u64; basis.len()];
    let ((), events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..3 {
            basis.residues(&value, &mut residues).unwrap();
        }
    });
    assert_eq!(events, Default::default());
    assert_eq!(round_trip_signed(&basis, &value), value);
}

#[test]
fn unsigned_residues_match_the_signed_entry_point() {
    let basis = CrtBasis::for_unsigned(&(BigUint::from(1u32) << 500u32), 20).unwrap();
    let mut rng = XorShift(59);
    for words in [0usize, 1, 3, 8] {
        let value = random_biguint(&mut rng, words);
        let mut unsigned = vec![0u64; basis.len()];
        let mut signed = vec![0u64; basis.len()];
        basis.residues_unsigned(&value, &mut unsigned).unwrap();
        basis
            .residues(&BigInt::from(value.clone()), &mut signed)
            .unwrap();
        assert_eq!(unsigned, signed, "words={words}");
    }
    let mut short = vec![0u64; basis.len() - 1];
    assert_eq!(
        basis.residues_unsigned(&BigUint::from(1u32), &mut short),
        Err(CrtError::ShortSlice)
    );
}

#[test]
fn prefixes_reconstruct_values_below_their_product() {
    let basis = CrtBasis::new(&ntt_primes(24).take(6).collect::<Vec<_>>()).unwrap();
    let mut rng = XorShift(61);
    let mut residues = vec![0u64; basis.len()];
    let mut digits = vec![0u64; basis.len()];
    for count in 1..=basis.len() {
        let prefix_product: BigUint = basis.fields()[..count]
            .iter()
            .map(|field| BigUint::from(field.modulus()))
            .product();
        let value = random_biguint(&mut rng, 2 * count) % &prefix_product;
        basis.residues_unsigned(&value, &mut residues).unwrap();
        // Later residues are never read.
        let recovered = basis
            .reconstruct_unsigned_prefix(
                count,
                |i| {
                    assert!(i < count);
                    residues[i]
                },
                &mut digits[..count],
            )
            .unwrap();
        assert_eq!(recovered, value, "count={count}");
    }
    assert_eq!(
        basis
            .reconstruct_unsigned_prefix(basis.len() + 1, |_| 0, &mut [0; 7])
            .unwrap_err(),
        CrtError::ShortSlice
    );
}

#[test]
fn bit_prefixes_cover_their_bound() {
    let basis = CrtBasis::for_unsigned(&(BigUint::from(1u32) << 1000u32), 30).unwrap();
    let full: u64 = basis
        .fields()
        .iter()
        .map(|field| u64::from(field.modulus().ilog2()))
        .sum();
    for bits in [0u64, 1, 61, 62, 63, 500, full] {
        let count = basis.prefix_for_bits(bits).unwrap();
        let product: BigUint = basis.fields()[..count]
            .iter()
            .map(|field| BigUint::from(field.modulus()))
            .product();
        assert!(product >= BigUint::from(1u32) << bits, "bits={bits}");
        let covered: u64 = basis.fields()[..count - 1]
            .iter()
            .map(|field| u64::from(field.modulus().ilog2()))
            .sum();
        assert!(count == 1 || covered < bits, "bits={bits}");
    }
    assert_eq!(basis.prefix_for_bits(full + 1), None);
}
