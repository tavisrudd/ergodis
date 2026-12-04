use super::*;

fn bitmap<const WORDS: usize>(values: &[u32]) -> FixedBitmap<WORDS> {
    let mut result = FixedBitmap::<WORDS>::empty();
    for &value in values {
        result.insert(value);
    }
    result
}

fn reference<const WORDS: usize>(left: &[u32], right: &[u32], offset: u32) -> FixedBitmap<WORDS> {
    let mut expected = FixedBitmap::<WORDS>::empty();
    for &left_value in left {
        for &right_value in right {
            expected.insert(left_value ^ right_value ^ offset);
        }
    }
    expected
}

/// Ported from the private fixed-width kernel's parity test.
#[test]
fn xor_sumset_matches_independent_pair_loop() {
    let left = [0_u32, 3, 64, 129, 255];
    let right = [1_u32, 7, 65, 200];
    let mut actual = FixedBitmap::<4>::empty();
    xor_sumset_256_into(&mut actual, &bitmap(&left), &bitmap(&right), 91);
    assert_eq!(actual, reference::<4>(&left, &right, 91));
}

#[test]
fn widths_past_256_match_the_reference_pair_loop() {
    let left = [0_u32, 5, 63, 300, 511, 900, 1_023];
    let right = [2_u32, 70, 255, 512, 1_000];
    for offset in [0_u32, 1, 91, 700, 1_023] {
        let mut actual = FixedBitmap::<16>::empty();
        xor_sumset_into(&mut actual, &bitmap(&left), &bitmap(&right), offset);
        assert_eq!(actual, reference::<16>(&left, &right, offset));
    }
}

#[test]
fn the_wide_kernel_restricted_to_256_agrees_with_the_fixed_width_kernel() {
    let left = [0_u32, 3, 64, 129, 255];
    let right = [1_u32, 7, 65, 200];
    for offset in 0_u32..256 {
        let mut fixed = FixedBitmap::<4>::empty();
        xor_sumset_256_into(&mut fixed, &bitmap(&left), &bitmap(&right), offset as u8);
        let mut general = FixedBitmap::<4>::empty();
        xor_sumset_into(&mut general, &bitmap(&left), &bitmap(&right), offset);
        assert_eq!(fixed, general);
        assert_eq!(fixed, reference::<4>(&left, &right, offset));
    }
}

#[test]
fn an_empty_operand_yields_an_empty_sumset() {
    let mut output = FixedBitmap::<4>::empty();
    xor_sumset_into(
        &mut output,
        &FixedBitmap::<4>::full(),
        &FixedBitmap::<4>::empty(),
        7,
    );
    assert!(output.is_empty());
}

#[test]
fn a_full_operand_saturates_the_universe() {
    let mut output = FixedBitmap::<4>::empty();
    xor_sumset_into(&mut output, &FixedBitmap::<4>::full(), &bitmap(&[9]), 7);
    assert!(output.is_full());
}

/// Ported from the private fixed-width kernel's zero-allocation test.
#[test]
fn hot_kernel_allocates_nothing() {
    let left = FixedBitmap::from_words([0x8040_2010_0804_0201_u64; 4]);
    let right = FixedBitmap::from_words([0x0102_0408_1020_4080_u64; 4]);
    let mut output = FixedBitmap::<4>::empty();
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for offset in 0_u8..=255 {
            output.clear();
            xor_sumset_256_into(&mut output, &left, &right, offset);
            std::hint::black_box(output);
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}
