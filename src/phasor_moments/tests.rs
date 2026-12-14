use super::*;

/// `A_0..A_order` by adding one step at a time.
fn moments_by_recurrence(steps: &[u64], order: usize) -> Vec<BigUint> {
    let mut row = vec![BigUint::ZERO; order + 1];
    row[0] = BigUint::from(1u32);
    for &b in steps {
        let square = BigUint::from(b) * b;
        row = (0..=order)
            .map(|j| {
                (0..=j)
                    .map(|k| {
                        let binomial = num_integer::binomial(BigUint::from(j), BigUint::from(k));
                        binomial.pow(2) * square.pow(k as u32) * &row[j - k]
                    })
                    .sum()
            })
            .collect();
    }
    row
}

fn integers(values: &[i64]) -> Vec<BigInt> {
    values.iter().map(|&v| BigInt::from(v)).collect()
}

fn unsigned(values: &[u64]) -> Vec<BigUint> {
    values.iter().map(|&v| BigUint::from(v)).collect()
}

fn evaluate(polynomial: &SquaredLengthPolynomial, point: &BigInt) -> BigInt {
    polynomial
        .coefficients()
        .iter()
        .rev()
        .fold(BigInt::ZERO, |acc, c| acc * point + c)
}

/// A small linear congruential generator for reproducible walks.
fn generator(mut state: u64) -> impl FnMut(u64) -> u64 {
    move |bound| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        1 + (state >> 33) % bound
    }
}

#[test]
fn worked_case_matches_the_hand_computation() {
    let mut walk = PhasorWalk::new(&[1, 3], 2).unwrap();
    let prefix = walk.moments();
    assert_eq!(prefix.moments(), unsigned(&[1, 10, 118]).as_slice());
    let gradient = walk
        .loss_gradient(&integers(&[0, -2, 1]), &BigUint::from(2u32))
        .unwrap();
    assert_eq!(gradient.loss(), &BigInt::from(-2 * 16 * 10 + 118));
    assert_eq!(*gradient.loss_denominator(), BigUint::from(2u32 * 256));
    assert_eq!(gradient.fixed_total(), integers(&[12, -60]).as_slice());
    assert_eq!(
        *gradient.fixed_total_denominator(),
        BigUint::from(2u32 * 64)
    );
    // sum_h b_h g*_h = 12 - 180 = -168.
    assert_eq!(
        gradient.projected(),
        integers(&[4 * 12 + 168, -4 * 60 + 168]).as_slice()
    );
    assert_eq!(
        *gradient.projected_denominator(),
        BigUint::from(2u32 * 1024)
    );
    let polynomial = phasor_inverse(4, 2, prefix.moments()).unwrap();
    assert_eq!(polynomial.coefficients(), integers(&[9, -10, 1]).as_slice());
    assert_eq!(polynomial.degree(), 2);
}

#[test]
fn zero_order_has_moment_one_and_zero_gradient() {
    let gradient = phasor_loss_gradient(&[4, 7], 0, &integers(&[5]), &BigUint::from(3u32)).unwrap();
    assert_eq!(gradient.loss(), &BigInt::from(5));
    assert_eq!(*gradient.loss_denominator(), BigUint::from(3u32));
    assert_eq!(gradient.fixed_total(), integers(&[0, 0]).as_slice());
    assert_eq!(*gradient.fixed_total_denominator(), BigUint::from(3u32));
    assert_eq!(gradient.projected(), integers(&[0, 0]).as_slice());
    assert_eq!(*gradient.projected_denominator(), BigUint::from(33u32));
    let prefix = phasor_prefix(&[4, 7], 0).unwrap();
    assert_eq!(prefix.moments(), &[BigUint::from(1u32)]);
    assert_eq!(
        prefix.reduced(),
        vec![(BigUint::from(1u32), BigUint::from(1u32))]
    );
}

#[test]
fn larger_walks_match_the_recurrence() {
    let mut next = generator(0x2545_f491_4f6c_dd1d);
    for (count, order, bound) in [
        (1, 30, 1 << 20),
        (40, 50, 1000),
        (200, 5, 1 << 30),
        (60, 70, 7),
    ] {
        let steps: Vec<u64> = (0..count).map(|_| next(bound)).collect();
        let mut walk = PhasorWalk::new(&steps, order).unwrap();
        let prefix = walk.moments();
        assert_eq!(
            prefix.moments(),
            moments_by_recurrence(&steps, order).as_slice(),
            "count={count} order={order}"
        );
        let loss: Vec<BigInt> = (0..=order)
            .map(|j| BigInt::from(j as i64 % 5 - 2))
            .collect();
        let gradient = walk.loss_gradient(&loss, &BigUint::from(1u32)).unwrap();
        let balance: BigInt = steps
            .iter()
            .zip(gradient.projected())
            .map(|(&b, g)| BigInt::from(b) * g)
            .sum();
        assert_eq!(balance, BigInt::ZERO);
        if order >= count {
            let polynomial = phasor_inverse(prefix.total(), count, prefix.moments()).unwrap();
            assert_eq!(polynomial.degree(), count);
            for &b in &steps {
                assert_eq!(evaluate(&polynomial, &BigInt::from(b * b)), BigInt::ZERO);
            }
        }
    }
}

#[test]
fn one_walk_serves_several_losses() {
    let steps = [5u64, 1, 5, 12, 3];
    let scale = BigUint::from(7u32);
    let mut walk = PhasorWalk::new(&steps, 6).unwrap();
    // A small loss needs fewer primes than the moments; a large one more.
    let losses = [
        integers(&[0, 1, 0, 0, 0, 0, 0]),
        integers(&[3, -1, 4, -1, 5, -9, 2]),
        (0..7)
            .map(|j| BigInt::from(10u32).pow(200) * (j - 3))
            .collect(),
        integers(&[0, 0, 1, 0, 0, 0, 1]),
    ];
    for loss in &losses {
        let reused = walk.loss_gradient(loss, &scale).unwrap();
        let fresh = phasor_loss_gradient(&steps, 6, loss, &scale).unwrap();
        assert_eq!(reused, fresh);
    }
    assert_eq!(walk.moments(), phasor_prefix(&steps, 6).unwrap());
}

#[test]
fn zero_steps_are_accepted() {
    let order = 4;
    let gradient = phasor_loss_gradient(
        &[0, 2, 2],
        order,
        &integers(&[4, -3, 1, 0, -2]),
        &BigUint::from(3u32),
    )
    .unwrap();
    let without_zero = phasor_loss_gradient(
        &[2, 2],
        order,
        &integers(&[4, -3, 1, 0, -2]),
        &BigUint::from(3u32),
    )
    .unwrap();
    // A zero step changes nothing but contributes its own gradient entry.
    assert_eq!(gradient.loss(), without_zero.loss());
    assert_eq!(gradient.fixed_total()[0], BigInt::ZERO);
    assert_eq!(gradient.fixed_total()[1..], *without_zero.fixed_total());
    assert_ne!(gradient.projected()[0], BigInt::ZERO);
    let prefix = phasor_prefix(&[0, 2, 2], order).unwrap();
    assert_eq!(
        prefix.moments(),
        moments_by_recurrence(&[2, 2], order).as_slice()
    );
    let polynomial = phasor_inverse(4, 3, prefix.moments()).unwrap();
    assert_eq!(
        polynomial.coefficients(),
        integers(&[0, 16, -8, 1]).as_slice()
    );
}

#[test]
fn permutation_and_rescaling_leave_the_normalized_answers_unchanged() {
    let steps = [7u64, 2, 9, 2, 4];
    let order = 5;
    let loss = integers(&[1, -4, 2, 0, 3, -1]);
    let scale = BigUint::from(5u32);
    let base = phasor_loss_gradient(&steps, order, &loss, &scale).unwrap();
    let base_prefix = phasor_prefix(&steps, order).unwrap();

    let permutation = [3usize, 0, 4, 2, 1];
    let permuted: Vec<u64> = permutation.iter().map(|&i| steps[i]).collect();
    let gradient = phasor_loss_gradient(&permuted, order, &loss, &scale).unwrap();
    assert_eq!(phasor_prefix(&permuted, order).unwrap(), base_prefix);
    assert_eq!(gradient.loss(), base.loss());
    for (position, &source) in permutation.iter().enumerate() {
        assert_eq!(gradient.fixed_total()[position], base.fixed_total()[source]);
        assert_eq!(gradient.projected()[position], base.projected()[source]);
    }
    assert_eq!(
        gradient.fixed_total_denominator(),
        base.fixed_total_denominator()
    );
    assert_eq!(
        gradient.projected_denominator(),
        base.projected_denominator()
    );

    let factor = 6u64;
    let rescaled: Vec<u64> = steps.iter().map(|&b| b * factor).collect();
    assert_eq!(
        phasor_prefix(&rescaled, order).unwrap().reduced(),
        base_prefix.reduced()
    );
    let gradient = phasor_loss_gradient(&rescaled, order, &loss, &scale).unwrap();
    let same_ratio = |a: &BigInt, a_den: &BigUint, b: &BigInt, b_den: &BigUint| {
        a * BigInt::from(b_den.clone()) == b * BigInt::from(a_den.clone())
    };
    assert!(same_ratio(
        gradient.loss(),
        gradient.loss_denominator(),
        base.loss(),
        base.loss_denominator()
    ));
    // dL/dw is unchanged; dL/db scales by 1 / factor.
    for i in 0..steps.len() {
        assert!(same_ratio(
            &gradient.fixed_total()[i],
            gradient.fixed_total_denominator(),
            &base.fixed_total()[i],
            base.fixed_total_denominator()
        ));
        assert!(same_ratio(
            &(&gradient.projected()[i] * factor),
            gradient.projected_denominator(),
            &base.projected()[i],
            base.projected_denominator()
        ));
    }
}

#[test]
fn corrupted_prefixes_are_refused() {
    let moments = phasor_prefix(&[1, 2, 4, 6, 7], 5)
        .unwrap()
        .moments()
        .to_vec();
    let mut corrupted = moments.clone();
    corrupted[3] += 1u32;
    assert_eq!(
        phasor_inverse(20, 5, &corrupted),
        Err(PhasorError::NotAPrefix)
    );
    assert_eq!(phasor_inverse(20, 5, &moments).unwrap().degree(), 5);
}

#[test]
fn integral_power_sums_with_fractional_coefficients_are_refused() {
    // s_1 = 2 and s_2 = 1 are integers within their bounds, but
    // e_2 = (s_1^2 - s_2) / 2 = 3/2 lifts to a huge coefficient.
    let moments = unsigned(&[1, 2, 7]);
    let (harmonics, multipliers) = {
        let two_adicity = PrimeContext::two_adicity(3).unwrap();
        let basis = CrtBasis::for_signed(&BigUint::from(1u32 << 20), two_adicity).unwrap();
        let mut context = PrimeContext::new(basis.fields()[0].modulus(), 3).unwrap();
        logarithm_lifts::<true>(&mut context, &basis, &moments).unwrap()
    };
    assert_eq!(harmonics, integers(&[2, -1]));
    assert_eq!(multipliers, integers(&[1, -1]));
    assert_eq!(phasor_inverse(2, 2, &moments), Err(PhasorError::NotAPrefix));
}

#[test]
fn inconsistent_inverse_inputs_are_refused() {
    let moments = phasor_prefix(&[1, 1], 2).unwrap().moments().to_vec();
    assert_eq!(
        phasor_inverse(2, 2, &moments).unwrap().coefficients(),
        integers(&[1, -2, 1]).as_slice()
    );
    // One step cannot have A_1 = 2 with B = 2: B^2 > n A_1.
    assert_eq!(phasor_inverse(2, 1, &moments), Err(PhasorError::NotAPrefix));
    // A_1 > B^2.
    assert_eq!(phasor_inverse(1, 2, &moments), Err(PhasorError::NotAPrefix));
    let mut shifted = moments.clone();
    shifted[0] = BigUint::from(2u32);
    assert_eq!(phasor_inverse(2, 2, &shifted), Err(PhasorError::NotAPrefix));
    assert_eq!(
        phasor_inverse(2, 2, &moments[..2]),
        Err(PhasorError::MissingMoments)
    );
    assert_eq!(phasor_inverse(2, 0, &moments), Err(PhasorError::Empty));
    assert_eq!(phasor_inverse(0, 2, &moments), Err(PhasorError::ZeroTotal));
}

#[test]
fn invalid_inputs_are_refused() {
    let one = BigUint::from(1u32);
    assert_eq!(phasor_prefix(&[], 3), Err(PhasorError::Empty));
    assert_eq!(phasor_prefix(&[0, 0], 3), Err(PhasorError::ZeroTotal));
    assert_eq!(phasor_prefix(&[1], MAX_TERMS), Err(PhasorError::TooLarge));
    // 2 * order overflows the exponent before any buffer is sized.
    assert_eq!(phasor_prefix(&[1], 1 << 31), Err(PhasorError::TooLarge));
    assert_eq!(
        phasor_loss_gradient(&[1], usize::MAX, &[], &one),
        Err(PhasorError::TooLarge)
    );
    assert_eq!(
        phasor_loss_gradient(&[1], 2, &integers(&[1, 1]), &one),
        Err(PhasorError::LossShape)
    );
    assert_eq!(
        phasor_loss_gradient(&[1], 1, &integers(&[1, 1]), &BigUint::ZERO),
        Err(PhasorError::LossShape)
    );
    assert_eq!(
        phasor_inverse(5, usize::MAX, &[]),
        Err(PhasorError::TooLarge)
    );
    assert_eq!(phasor_inverse(5, 1 << 31, &[]), Err(PhasorError::TooLarge));
}

#[test]
fn logarithmic_multipliers_match_the_oracle() {
    // C_j is independent of the walk; 11 divides C_4 = -33.
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/phasor_moment_cases.json"
    ))
    .unwrap();
    let expected: Vec<BigInt> = fixture["multipliers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().parse().unwrap())
        .collect();
    assert_eq!(expected[3], BigInt::from(-33));
    let steps = vec![1u64; expected.len()];
    let moments = phasor_prefix(&steps, steps.len())
        .unwrap()
        .moments()
        .to_vec();
    let factorial: BigUint = (1..=steps.len()).map(BigUint::from).product();
    let bound = &factorial * &factorial * BigUint::from(steps.len()).pow(2 * steps.len() as u32);
    let two_adicity = PrimeContext::two_adicity(steps.len() + 1).unwrap();
    let basis = CrtBasis::for_signed(&bound, two_adicity).unwrap();
    let mut context = PrimeContext::new(basis.fields()[0].modulus(), steps.len() + 1).unwrap();
    // Both routes to log U give the same lifts.
    let riccati = logarithm_lifts::<true>(&mut context, &basis, &moments).unwrap();
    let series = logarithm_lifts::<false>(&mut context, &basis, &moments).unwrap();
    assert_eq!(riccati, series);
    let (harmonics, multipliers) = riccati;
    assert_eq!(multipliers, expected);
    // Every step is one, so s_j = n and H_j = n C_j.
    let count = BigInt::from(steps.len());
    for (h, c) in harmonics.iter().zip(&multipliers) {
        assert_eq!(*h, &count * c);
    }
}

#[test]
fn gradient_bound_admits_the_signed_derivative() {
    // One step of length 2, order 2 and loss m_2: A_2 = b^4, so g* = 4 b^3
    // = 32 while every moment is at most B^4 = 16.
    let total = BigUint::from(2u32);
    let gradient =
        phasor_loss_gradient(&[2], 2, &integers(&[0, 0, 1]), &BigUint::from(1u32)).unwrap();
    assert_eq!(gradient.fixed_total(), integers(&[32]).as_slice());
    let bound = gradient_magnitude_bound(&total, 4, &integers(&[0, 0, 1]));
    assert!(bound >= BigUint::from(32u32));
    // A centered lift recovers 32 only modulo more than 64. The forward
    // bound alone admits any modulus above 2 * 16 = 32, such as 33, which
    // lifts 32 to -1; the gradient bound needs one above 64, such as 65.
    let lift = |primes: &[u64]| {
        let basis = CrtBasis::new(primes).unwrap();
        let mut residues = vec![0u64; basis.len()];
        basis.residues(&BigInt::from(32), &mut residues).unwrap();
        let mut digits = vec![0u64; basis.len()];
        basis
            .reconstruct_signed(|i| residues[i], &mut digits)
            .unwrap()
    };
    assert!(*CrtBasis::new(&[3, 11]).unwrap().product() > BigUint::from(2u32 * 16));
    assert_eq!(lift(&[3, 11]), BigInt::from(-1));
    assert!(*CrtBasis::new(&[5, 13]).unwrap().product() > &bound * 2u32);
    assert_eq!(lift(&[5, 13]), BigInt::from(32));
}

#[test]
fn per_prime_passes_do_not_allocate() {
    let steps = [3u64, 3, 6, 9, 1 << 40, 17, 0];
    let loss: Vec<BigInt> = (0..=12).map(|j| BigInt::from(j - 6)).collect();
    let wide: Vec<BigInt> = (0..=12)
        .map(|j| BigInt::from(10u32).pow(300) * (j - 6))
        .collect();
    let (moments, events) = ergodis_test_alloc::measure_allocations(|| {
        let mut walk = PhasorWalk::new(&steps, 12).unwrap();
        // The second loss extends the forward pass to more primes.
        walk.loss_gradient(&loss, &BigUint::from(5u32)).unwrap();
        walk.loss_gradient(&wide, &BigUint::from(5u32)).unwrap();
        walk.moments()
    });
    assert_eq!(events, Default::default());
    let ((), events) = ergodis_test_alloc::measure_allocations(|| {
        phasor_inverse(moments.total(), steps.len(), moments.moments()).unwrap();
    });
    assert_eq!(events, Default::default());
}

#[test]
fn inverse_bounds_match_their_formulas() {
    // n = 2, B = 2: B^(2n) = 16, so (2!)^2 2^2 16 = 256 and 2 16 = 32.
    let (logarithm, coefficient) = inverse_bounds(2, &BigUint::from(16u32));
    assert_eq!(logarithm, BigUint::from(256u32));
    assert_eq!(coefficient, BigUint::from(32u32));
    let (logarithm, coefficient) = inverse_bounds(3, &BigUint::from(7u32).pow(6));
    assert_eq!(
        logarithm,
        BigUint::from(36u32 * 8) * BigUint::from(7u32).pow(6)
    );
    assert_eq!(
        coefficient,
        BigUint::from(3u32) * BigUint::from(7u32).pow(6)
    );
}

#[test]
fn accepted_moments_need_not_come_from_integer_steps() {
    // The roots 0 and 3 reproduce A_1 = 3 and A_2 = 9, but 3 is not the
    // square of an integer and no two steps with total 2 give these moments.
    let polynomial = phasor_inverse(2, 2, &unsigned(&[1, 3, 9])).unwrap();
    assert_eq!(polynomial.coefficients(), integers(&[0, -3, 1]).as_slice());
}

#[test]
fn a_prime_dividing_a_multiplier_still_recovers_the_power_sum() {
    // 97 divides C_13, has two-adicity 5 and so can run a 13-step inverse,
    // whose 14 terms need transforms of length 32.
    let steps: Vec<u64> = (1..=13).collect();
    let count = steps.len();
    let moments = phasor_prefix(&steps, count).unwrap().moments().to_vec();
    let total = BigUint::from(steps.iter().sum::<u64>());
    let (bound, _) = inverse_bounds(count, &total.pow(2 * count as u32));
    let two_adicity = PrimeContext::two_adicity(count + 1).unwrap();
    assert_eq!(two_adicity, 5);
    let mut primes = vec![97u64];
    let mut product = BigUint::from(97u32);
    for prime in ergodis_modular::ntt::ntt_primes(two_adicity) {
        if product > &bound * 2u32 {
            break;
        }
        primes.push(prime);
        product *= prime;
    }
    let basis = CrtBasis::new(&primes).unwrap();
    let mut context = PrimeContext::new(97, count + 1).unwrap();
    let riccati = logarithm_lifts::<true>(&mut context, &basis, &moments).unwrap();
    let series = logarithm_lifts::<false>(&mut context, &basis, &moments).unwrap();
    assert_eq!(riccati, series);
    let (harmonics, multipliers) = riccati;
    let c = &multipliers[count - 1];
    assert_eq!(c % BigInt::from(97), BigInt::ZERO);
    let power_sum: BigUint = steps.iter().map(|&b| BigUint::from(b).pow(26)).sum();
    let (quotient, remainder) = harmonics[count - 1].div_rem(c);
    assert_eq!(remainder, BigInt::ZERO);
    assert_eq!(quotient, BigInt::from(power_sum));
}

/// The moments by the chosen route, through the staged interface.
fn staged_moments(steps: &[u64], order: usize, route: MomentRoute) -> PhasorPrefix {
    let mut stages = MomentStages::prepare(steps, order).unwrap();
    stages.forward(route).unwrap();
    stages.moments()
}

#[test]
fn recurrence_route_matches_the_transforms_and_the_oracle() {
    let mut next = generator(0x9e37_79b9_7f4a_7c15);
    for (count, order, bound) in [
        (1, 0, 5),
        (1, 30, 1 << 20),
        (2, 2, 3),
        (40, 50, 1000),
        (200, 5, 1 << 30),
        (60, 70, 7),
    ] {
        let mut steps: Vec<u64> = (0..count).map(|_| next(bound)).collect();
        if count > 2 {
            steps[1] = 0;
        }
        let transform = staged_moments(&steps, order, MomentRoute::Transform);
        let recurrence = staged_moments(&steps, order, MomentRoute::Recurrence);
        assert_eq!(recurrence, transform, "count={count} order={order}");
        assert_eq!(
            recurrence.moments(),
            moments_by_recurrence(&steps, order).as_slice(),
            "count={count} order={order}"
        );
        assert_eq!(transform, phasor_prefix(&steps, order).unwrap());
    }
}

#[test]
fn recurrence_pass_does_not_allocate() {
    let steps = [3u64, 3, 6, 9, 1 << 40, 17, 0];
    let mut stages = MomentStages::prepare(&steps, 12).unwrap();
    // The whole call is guarded, not only each prime's pass.
    let ((), events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..3 {
            stages.forward(MomentRoute::Recurrence).unwrap();
        }
    });
    assert_eq!(events, Default::default());
    assert_eq!(
        stages.moments().moments(),
        moments_by_recurrence(&steps, 12).as_slice()
    );
}

/// `A_j / B^(2j)` in lowest terms by a general gcd.
fn reduced_by_gcd(prefix: &PhasorPrefix) -> Vec<(BigUint, BigUint)> {
    let total_squared = BigUint::from(prefix.total()) * prefix.total();
    let mut scale = BigUint::from(1u32);
    prefix
        .moments()
        .iter()
        .map(|moment| {
            let divisor = moment.gcd(&scale);
            let pair = (moment / &divisor, &scale / &divisor);
            scale *= &total_squared;
            pair
        })
        .collect()
}

#[test]
fn reduction_by_the_primes_of_the_total_matches_the_gcd() {
    let mut next = generator(0x5eed_00a7);
    let mut walks: Vec<Vec<u64>> = vec![
        vec![1],
        vec![1, 0],
        vec![4, 9],
        vec![12],
        vec![5, 5, 5],
        vec![6, 12],
        // B = 2^3 * 3 * 7 * 9973.
        vec![1_000_000, 675_464],
        vec![(1 << 61) - 1, 7 * ((1 << 61) - 1)],
        vec![u64::MAX, u64::MAX, 1],
    ];
    for count in [2, 5, 9] {
        walks.push((0..count).map(|_| next(1 << 12)).collect());
    }
    for steps in &walks {
        for order in [0, 1, 7, 40] {
            let prefix = phasor_prefix(steps, order).unwrap();
            assert_eq!(prefix.reduced(), reduced_by_gcd(&prefix), "{steps:?}");
        }
    }
}

#[test]
fn reduction_caps_each_valuation_at_the_power_of_the_total() {
    let mersenne = (1u64 << 61) - 1;
    let totals = [
        1u128,
        2 * 3 * 3 * 7,
        8 * 3 * 7 * 9973,
        u128::from(mersenne) * 8,
        u128::from(mersenne) * u128::from(mersenne),
    ];
    let mut next = generator(0x5eed_00a8);
    for total in totals {
        let factors = [2u64, 3, 7, 9973, mersenne];
        let moments: Vec<BigUint> = (0..12u32)
            .map(|j| match j {
                1 => BigUint::ZERO,
                _ => {
                    factors
                        .iter()
                        .map(|&p| BigUint::from(p).pow(next(3 * j as u64 + 50) as u32))
                        .product::<BigUint>()
                        * next(1 << 30)
                }
            })
            .collect();
        let prefix = PhasorPrefix { total, moments };
        assert_eq!(prefix.reduced(), reduced_by_gcd(&prefix), "{total}");
    }
}

#[test]
fn valuations_do_not_allocate_below_or_beyond_a_batch() {
    // The first total has three odd primes. In the others every step is a
    // multiple of 5 or 3, so 5^(2j) or 3^(2j) divides A_j and valuations
    // pass the batch (5^27 or 3^40) and divide in place from j = 14 or 20.
    for (steps, odd_primes, beyond_batch) in [
        (vec![1_000_000u64, 675_464], 3, false),
        (vec![5, 5, 5], 2, true),
        (vec![3, 6], 1, true),
    ] {
        let prefix = phasor_prefix(&steps, 60).unwrap();
        let primes = TotalPrimes::new(prefix.total()).unwrap();
        assert_eq!(primes.odd.len(), odd_primes);
        let longest = prefix.moments().iter().map(|m| m.iter_u64_digits().len());
        let mut digits = Vec::with_capacity(longest.max().unwrap());
        let mut largest = vec![0u64; primes.odd.len()];
        let ((), events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            for (j, moment) in (0u64..).zip(prefix.moments()) {
                for (prime, largest) in primes.odd.iter().zip(&mut largest) {
                    let cap = 2 * j * u64::from(prime.exponent);
                    let found = prime.valuation(moment, cap, &mut digits);
                    *largest = found.max(*largest);
                }
            }
        });
        assert_eq!(events, Default::default(), "{steps:?}");
        assert!(largest.iter().any(|&found| found > 0));
        let passed = primes
            .odd
            .iter()
            .zip(&largest)
            .any(|(p, &f)| f >= u64::from(p.batch));
        assert_eq!(passed, beyond_batch, "{steps:?}");
    }
}

#[test]
fn exact_division_in_place_matches_big_integer_division() {
    let mut next = generator(0x5eed_00a9);
    for modulus in [3u64.pow(40), 5u64.pow(27), (1 << 61) - 1, u64::MAX] {
        let field = Montgomery::new(modulus);
        for words in 0..6u32 {
            let multiplier: BigUint = (0..words)
                .map(|_| BigUint::from(next(u64::MAX - 1)))
                .fold(BigUint::ZERO, |acc, digit| (acc << 64) + digit);
            let product = &multiplier * modulus;
            let mut digits: Vec<u64> = product.iter_u64_digits().collect();
            divide_exactly(&mut digits, &field);
            assert_eq!(digits, multiplier.iter_u64_digits().collect::<Vec<_>>());
        }
    }
}

#[test]
fn log_u_columns_match_the_series_logarithm_on_both_routes() {
    // Every prime of the walk, including those a wide loss adds, against
    // the series logarithm of U modulo the same prime. The last two orders
    // sit on either side of the route threshold.
    for (steps, order) in [
        (vec![5u64, 1, 5, 12, 3], 6),
        (vec![9_999, 10_000, 10_001], 70),
        (vec![7], 1),
        (vec![1, 2], RICCATI_MAX_TERMS - 1),
        (vec![1, 2], RICCATI_MAX_TERMS),
    ] {
        let mut walk = PhasorWalk::new(&steps, order).unwrap();
        let wide: Vec<BigInt> = (0..=order)
            .map(|j| BigInt::from(10u32).pow(400) * (j as i64 - 3))
            .collect();
        let moment_primes = walk.basis.len();
        walk.loss_gradient(&wide, &BigUint::from(1u32)).unwrap();
        let terms = order + 1;
        let primes = walk.log_u_columns.len() / terms;
        assert!(primes > moment_primes, "the loss extends the basis");
        let mut context = PrimeContext::new(walk.basis.fields()[0].modulus(), terms).unwrap();
        let mut tail = vec![0u64; order];
        let mut expected = vec![0u64; terms];
        let sequence = ergodis_modular::ntt::ntt_primes(walk.walk.two_adicity);
        for (index, prime) in sequence.take(primes).enumerate() {
            context.rebind(prime).unwrap();
            let field = *context.field();
            for (j, slot) in tail.iter_mut().enumerate() {
                *slot = field.square(context.inverse_factorial(j + 1));
            }
            context.log_unit(&tail, &mut expected);
            let column = &walk.log_u_columns[index * terms..(index + 1) * terms];
            assert_eq!(column, expected.as_slice(), "prime {prime}");
        }
    }
}

#[test]
fn both_log_u_routes_agree_around_the_threshold() {
    let terms = RICCATI_MAX_TERMS + 2;
    assert!(riccati_route(RICCATI_MAX_TERMS) && !riccati_route(RICCATI_MAX_TERMS + 1));
    let two_adicity = PrimeContext::two_adicity(terms).unwrap();
    let mut tail = vec![0u64; terms];
    let (mut riccati, mut series) = (vec![0u64; terms], vec![0u64; terms]);
    for prime in ergodis_modular::ntt::ntt_primes(two_adicity).take(2) {
        let mut context = PrimeContext::new(prime, terms).unwrap();
        for len in [1, 2, 3, 40, RICCATI_MAX_TERMS, RICCATI_MAX_TERMS + 1, terms] {
            riccati_log_bessel(&context, &mut riccati[..len]);
            series_log_bessel(&mut context, &mut tail, &mut series[..len]);
            assert_eq!(riccati[..len], series[..len], "prime {prime} len {len}");
        }
    }
}
