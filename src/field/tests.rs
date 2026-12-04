use super::*;

fn typed_elements_agree<F: FiniteField>() {
    F::validate().unwrap();
    for left in 0..F::ORDER {
        let typed_left = FieldElement::<F>::new(left).unwrap();
        assert_eq!(typed_left.value(), left);
        if left != 0 {
            assert_eq!(
                typed_left.inverse().unwrap().value(),
                F::inverse(left).unwrap()
            );
        }
        for right in 0..F::ORDER {
            let typed_right = FieldElement::<F>::new(right).unwrap();
            assert_eq!((typed_left + typed_right).value(), F::add(left, right));
            assert_eq!((typed_left - typed_right).value(), F::sub(left, right));
            assert_eq!((typed_left * typed_right).value(), F::mul(left, right));
        }
    }
    assert!(matches!(
        FieldElement::<F>::new(F::ORDER),
        Err(FieldError::InvalidElement)
    ));
}

#[test]
fn static_field_elements_are_checked_once_and_exactly_branded() {
    typed_elements_agree::<Prime<2>>();
    typed_elements_agree::<Prime<7>>();
    typed_elements_agree::<Prime<251>>();
    typed_elements_agree::<Gf4>();
    assert!(matches!(
        Prime::<9>::validate(),
        Err(FieldError::InvalidModulus)
    ));
}

#[test]
fn static_field_element_hot_arithmetic_allocates_nothing() {
    let multiplier = FieldElement::<Prime<7>>::new(3).unwrap();
    let addend = FieldElement::<Prime<7>>::new(5).unwrap();
    let mut value = FieldElement::<Prime<7>>::new(1).unwrap();
    let (checksum, events) = ergodis_test_alloc::measure_allocations(|| {
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let mut checksum = 0_u8;
        for _ in 0..100_000 {
            value = value * multiplier + addend;
            checksum ^= value.value();
        }
        checksum
    });
    assert_eq!(checksum, 0);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn inverses_replay_for_small_primes() {
    Prime::<2>::validate().unwrap();
    Prime::<251>::validate().unwrap();
    assert!(Prime::<9>::validate().is_err());
    for value in 1..7 {
        assert_eq!(
            Prime::<7>::mul(value, Prime::<7>::inverse(value).unwrap()),
            1
        );
    }
}

#[test]
fn gf4_exhaustively_satisfies_field_laws() {
    for a in 0..4 {
        assert_eq!(Gf4::add(a, 0), a);
        assert_eq!(Gf4::mul(a, 0), 0);
        assert_eq!(Gf4::mul(a, 1), a);
        for b in 0..4 {
            assert!(Gf4::add(a, b) < 4);
            assert!(Gf4::mul(a, b) < 4);
            assert_eq!(Gf4::add(a, b), Gf4::add(b, a));
            assert_eq!(Gf4::mul(a, b), Gf4::mul(b, a));
            for c in 0..4 {
                assert_eq!(Gf4::add(Gf4::add(a, b), c), Gf4::add(a, Gf4::add(b, c)));
                assert_eq!(Gf4::mul(Gf4::mul(a, b), c), Gf4::mul(a, Gf4::mul(b, c)));
                assert_eq!(
                    Gf4::mul(a, Gf4::add(b, c)),
                    Gf4::add(Gf4::mul(a, b), Gf4::mul(a, c))
                );
            }
        }
        if a != 0 {
            assert_eq!(Gf4::mul(a, Gf4::inverse(a).unwrap()), 1);
        }
    }
    assert_eq!(Gf4::mul(2, 2), 3);
    assert_eq!(Gf4::mul(2, 3), 1);
    assert_eq!(Gf4::inverse(4), Err(FieldError::InvalidElement));
}

#[test]
fn runtime_prime_power_fields_cover_campaign_orders() {
    for (characteristic, degree, order) in [
        (2, 3, 8),
        (3, 2, 9),
        (2, 4, 16),
        (5, 2, 25),
        (3, 3, 27),
        (2, 5, 32),
        (2, 6, 64),
    ] {
        let field = SmallField::new(characteristic, degree).unwrap();
        assert_eq!(field.order(), order);
        for left in 0..order as u8 {
            assert_eq!(field.add(left, 0), left);
            assert_eq!(field.mul(left, 0), 0);
            assert_eq!(field.mul(left, 1), left);
            if left != 0 {
                assert_eq!(field.mul(left, field.inverse(left).unwrap()), 1);
            }
            for right in 0..order as u8 {
                assert!(u16::from(field.add(left, right)) < order);
                assert!(u16::from(field.mul(left, right)) < order);
                assert_eq!(field.add(left, right), field.add(right, left));
                assert_eq!(field.mul(left, right), field.mul(right, left));
                assert_eq!(field.sub(field.add(left, right), right), left);
            }
        }
    }
}

fn binary_extension_agrees<const H: u8>() {
    let field = SmallField::new(2, H).unwrap();
    let binary = field.binary_extension::<H>().unwrap();
    assert_eq!(binary.degree(), H);
    assert_eq!(binary.order(), field.order());
    for left in 0..field.order() {
        let left = left as u8;
        let typed_left = binary.element(left).unwrap();
        assert_eq!(binary.inverse(left), field.inverse(left));
        for right in 0..field.order() {
            let right = right as u8;
            let typed_right = binary.element(right).unwrap();
            assert_eq!(binary.add(left, right), field.add(left, right));
            assert_eq!(binary.sub(left, right), field.sub(left, right));
            assert_eq!(binary.mul(left, right), field.mul(left, right));
            assert_eq!(
                binary.add_element(typed_left, typed_right).value(),
                field.add(left, right)
            );
            assert_eq!(
                binary.mul_element(typed_left, typed_right).value(),
                field.mul(left, right)
            );
        }
    }
    if field.order() < 256 {
        assert_eq!(
            binary.element(field.order() as u8),
            Err(FieldError::InvalidElement)
        );
    }
}

#[test]
fn binary_extension_view_matches_runtime_tables() {
    binary_extension_agrees::<3>();
    binary_extension_agrees::<4>();
    binary_extension_agrees::<5>();
    binary_extension_agrees::<6>();
    binary_extension_agrees::<7>();
    binary_extension_agrees::<8>();
    assert!(matches!(
        SmallField::new(3, 2).unwrap().binary_extension::<3>(),
        Err(FieldError::BinaryExtensionMismatch)
    ));
    assert!(matches!(
        SmallField::new(2, 3).unwrap().binary_extension::<4>(),
        Err(FieldError::BinaryExtensionMismatch)
    ));
}

#[test]
fn binary_extension_public_arithmetic_rejects_unreduced_operands() {
    let field = SmallField::new(2, 3).unwrap();
    let binary = field.binary_extension::<3>().unwrap();
    assert!(std::panic::catch_unwind(|| binary.add(8, 0)).is_err());
    assert!(std::panic::catch_unwind(|| binary.sub(0, 8)).is_err());
    assert!(std::panic::catch_unwind(|| binary.mul(8, 1)).is_err());
    assert_eq!(binary.inverse(8), Err(FieldError::InvalidElement));
}

#[test]
fn runtime_field_validates_moduli_and_matches_gf4_encoding() {
    assert!(SmallField::new(6, 1).is_err());
    assert!(SmallField::new(2, 0).is_err());
    assert!(SmallField::new(3, 6).is_err());
    assert!(SmallField::from_modulus(2, &[1, 0, 1]).is_err());
    let field = SmallField::new(2, 2).unwrap();
    assert_eq!(field.modulus(), &[1, 1, 1]);
    for left in 0..4 {
        for right in 0..4 {
            assert_eq!(field.add(left, right), Gf4::add(left, right));
            assert_eq!(field.mul(left, right), Gf4::mul(left, right));
        }
    }
    let largest = SmallField::new(2, 8).unwrap();
    assert_eq!(largest.order(), 256);
    assert_eq!(largest.mul(255, largest.inverse(255).unwrap()), 1);
}

#[test]
fn presentation_identity_is_exact_and_encoding_sensitive() {
    let canonical_gf4 = SmallField::new(2, 2).unwrap();
    assert_eq!(canonical_gf4.presentation(), Gf4::PRESENTATION);
    assert_eq!(
        SmallField::new(7, 1).unwrap().presentation(),
        Prime::<7>::PRESENTATION
    );

    let first_gf8 = SmallField::from_modulus(2, &[1, 1, 0, 1]).unwrap();
    let second_gf8 = SmallField::from_modulus(2, &[1, 0, 1, 1]).unwrap();
    assert_eq!(first_gf8.order(), second_gf8.order());
    assert_ne!(first_gf8.presentation(), second_gf8.presentation());
}
