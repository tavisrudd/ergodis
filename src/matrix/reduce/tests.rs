use super::*;

#[test]
fn full_reduction_allocates_nothing_after_setup() {
    let mut reducer = prepared_reducer();
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..64 {
            std::hint::black_box(reducer.fully_reduce(129));
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

fn prepared_reducer() -> PackedBinaryReducer {
    let mut reducer = PackedBinaryReducer::<0>::new(130, 100, 2).unwrap();
    let mut label = [0; 2];
    for i in 0..100 {
        reducer.insertion_row()[i / 64] |= 1 << (i % 64);
        reducer.insertion_row()[(i + 1) / 64] |= 1 << ((i + 1) % 64);
        label.fill(0);
        label[i / 64] = 1 << (i % 64);
        reducer
            .insert_prepared::<true, false>(&mut label, 0, 0)
            .unwrap();
    }
    reducer
}

#[test]
#[ignore = "prepared full reduction instruction and symbol probe"]
fn profile_full_reduction() {
    let iterations: usize = std::env::var("ERGODIS_AFFINE_ITERATIONS")
        .unwrap()
        .parse()
        .unwrap();
    let mut reducer = prepared_reducer();
    let coefficients = reducer.pivot_rows.clone();
    let labels = reducer.row_labels.clone();
    for _ in 0..iterations {
        for (out, &value) in reducer.pivot_rows.iter_mut().zip(&coefficients) {
            *out = std::hint::black_box(value);
        }
        for (out, &value) in reducer.row_labels.iter_mut().zip(&labels) {
            *out = std::hint::black_box(value);
        }
        std::hint::black_box(std::hint::black_box(&mut reducer).fully_reduce(129));
    }
}
