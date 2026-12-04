use super::*;

#[test]
fn fixed_literal_stores_preserve_every_width_and_existing_prefix() {
    for length in 0..=1024 {
        let clause: Vec<_> = (0..length)
            .map(|i| if i % 2 == 0 { i + 1 } else { -i - 1 })
            .collect();
        let mut output = Vec::with_capacity(length as usize + 3);
        output.extend_from_slice(&[17, -18, 19]);
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            append_literals(&mut output, &clause).unwrap();
        });
        assert_eq!(&output[..3], [17, -18, 19]);
        assert_eq!(&output[3..], clause);
        assert_eq!(events.allocations, 0);
        assert_eq!(events.reallocations, 0);
    }
}

#[test]
fn fixed_record_stores_preserve_fields_and_zero_padding() {
    let mut output = Vec::with_capacity(1);
    let record = clause_record!(&[-1, 2, -3, 4], 123);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        append_fixed(&mut output, &[record]).unwrap();
    });
    assert_eq!(output[0].support, [1, 2, 3, 4, 0, 0, 0, 0]);
    assert_eq!(
        (output[0].ordinal, output[0].width, output[0].mask),
        (123, 4, 5)
    );
    assert_eq!(output[0]._pad, [0; 2]);
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        assert!(matches!(
            append_fixed(&mut output, &[record]),
            Err(ergodis_sat::outcome::Refusal::Capacity { .. })
        ));
    });
    assert_eq!(output.len(), 1);
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
}

#[test]
fn every_record_width_preserves_all_sign_masks() {
    for width in 0..=8 {
        for mask in 0..(1_u16 << width) {
            let literals: [i32; 8] = std::array::from_fn(|i| {
                let variable = i as i32 + 1;
                if mask & (1 << i) != 0 {
                    -variable
                } else {
                    variable
                }
            });
            let record = clause_record!(&literals[..width], 456);
            assert_eq!(
                record.support,
                std::array::from_fn(|i| if i < width { i as u16 + 1 } else { 0 })
            );
            assert_eq!(
                (record.ordinal, record.width, record.mask),
                (456, width as u8, mask as u8)
            );
            assert_eq!(record._pad, [0; 2]);
        }
    }
}

#[test]
fn exhausted_fixed_store_returns_capacity_without_changing_the_prefix() {
    let mut output = Vec::with_capacity(3);
    output.extend_from_slice(&[11, 12]);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        assert!(matches!(
            append_fixed(&mut output, &[13, 14]),
            Err(ergodis_sat::outcome::Refusal::Capacity { .. })
        ));
    });
    assert_eq!(output, [11, 12]);
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
}
