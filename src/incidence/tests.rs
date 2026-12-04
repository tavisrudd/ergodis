use super::*;

#[test]
fn signed_constraints_match_reference_case() {
    let rows = [
        BitSet::from_indices(4, [0, 1]).unwrap(),
        BitSet::from_indices(4, [0, 2]).unwrap(),
        BitSet::from_indices(4, [1, 2, 3]).unwrap(),
        BitSet::from_indices(4, [2, 3]).unwrap(),
    ];
    let positive = BitSet::from_indices(4, [0, 3]).unwrap();
    let negative = BitSet::from_indices(4, [1, 2]).unwrap();
    let profile = signed_profile(&rows, &positive, &negative).unwrap();
    assert!(profile.constraints_hold());
    assert_eq!(&*profile.degrees, &[2, 2, 3, 2]);
    assert_eq!(&*profile.signed_sums, &[0, 0, -1, 0]);
}

fn exceptional_rows_fixture(case: &str) -> (Vec<BitSet>, BitSet, BitSet, SignedIncidenceProfile) {
    let positive = BitSet::from_indices(130, [0, 64]).unwrap();
    let negative = BitSet::from_indices(130, [1, 65]).unwrap();
    let patterns: [(&[usize], u32, i32, u8); 8] = [
        (&[0], 1, 1, 1),
        (&[0, 64], 2, 2, 2),
        (&[1, 65], 2, -2, 2),
        (&[65], 1, -1, 1),
        (&[0, 1], 2, 0, 0),
        (&[], 0, 0, 0),
        (&[0, 1, 64], 3, 1, 0),
        (&[0, 1, 64, 65], 4, 0, 0),
    ];
    let mut degrees = Vec::new();
    let mut sums = Vec::new();
    let mut tangents = Vec::new();
    let mut secants = Vec::new();
    let rows = (0..64)
        .map(|index| {
            let pattern = match case {
                "tangent" => [0, 3][index % 2],
                "secant" => [1, 2][index % 2],
                "mixed" => index % 8,
                _ => panic!("unknown incidence fixture"),
            };
            let (points, degree, sum, exceptional) = patterns[pattern];
            degrees.push(degree);
            sums.push(sum);
            match exceptional {
                1 => tangents.push(index as u32),
                2 => secants.push(index as u32),
                _ => {}
            }
            BitSet::from_indices(130, points.iter().copied()).unwrap()
        })
        .collect();
    let expected = SignedIncidenceProfile {
        degrees: degrees.into_boxed_slice(),
        signed_sums: sums.into_boxed_slice(),
        tangent_rows: tangents.into_boxed_slice(),
        same_sign_secants: secants.into_boxed_slice(),
    };
    (rows, positive, negative, expected)
}

fn exercise_profiles(
    rows: &[BitSet],
    positive: &BitSet,
    negative: &BitSet,
    expected: &SignedIncidenceProfile,
    repeats: usize,
) -> SignedIncidenceProfile {
    let mut last = None;
    for _ in 0..repeats {
        let actual = signed_profile(std::hint::black_box(rows), positive, negative).unwrap();
        assert_eq!(&actual, expected);
        last = Some(actual);
    }
    last.unwrap()
}

#[test]
fn exceptional_rows_preserve_profiles_and_order() {
    for case in ["tangent", "secant", "mixed"] {
        let (rows, positive, negative, expected) = exceptional_rows_fixture(case);
        exercise_profiles(&rows, &positive, &negative, &expected, 100);
    }
}

#[test]
#[ignore]
fn signed_incidence_counter_probe() {
    let repeats = std::env::var("ERGODIS_INCIDENCE_REPEATS")
        .ok()
        .map(|value| value.parse::<usize>().unwrap())
        .unwrap_or(1_000);
    let case = std::env::var("ERGODIS_INCIDENCE_CASE").unwrap_or_else(|_| "mixed".into());
    assert!(repeats > 0);
    let (rows, positive, negative, expected) = exceptional_rows_fixture(&case);
    let actual = exercise_profiles(&rows, &positive, &negative, &expected, repeats);
    println!(
        r#"READOUT {{"case":"{case}","degrees":{:?},"signed_sums":{:?},"tangent_rows":{:?},"same_sign_secants":{:?}}}"#,
        actual.degrees, actual.signed_sums, actual.tangent_rows, actual.same_sign_secants
    );
}

#[test]
fn exceptional_row_scans_do_not_allocate() {
    let (_, events) =
        ergodis_test_alloc::measure_allocations(exceptional_rows_preserve_profiles_and_order);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn empty_profiles_and_width_refusals_preserve_scan_storage() {
    let (rows, positive, negative, _) = exceptional_rows_fixture("mixed");
    let zero = BitSet::zeros(0);
    let zero_rows = [zero.clone()];
    let invalid_rows = [rows[0].clone(), BitSet::zeros(129)];
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        let empty = signed_profile(&[], &positive, &negative).unwrap();
        assert!(empty.degrees.is_empty());
        assert!(empty.signed_sums.is_empty());
        assert!(empty.constraints_hold());
        let zero_profile = signed_profile(&zero_rows, &zero, &zero).unwrap();
        assert_eq!(&*zero_profile.degrees, &[0]);
        assert_eq!(&*zero_profile.signed_sums, &[0]);
        assert!(zero_profile.constraints_hold());
        assert_eq!(
            signed_profile(&rows[..1], &positive, &positive),
            Err(BitSetError::WidthMismatch)
        );
        assert_eq!(
            signed_profile(&invalid_rows, &positive, &negative),
            Err(BitSetError::WidthMismatch)
        );
        assert_eq!(
            signed_profile(&[], &positive, &invalid_rows[1]),
            Err(BitSetError::WidthMismatch)
        );
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}
