use super::*;

#[test]
fn original_source_replay_allocates_nothing_in_its_matrix_loop() {
    let document = include_str!("../../examples/data/compose-gf4.json");
    let bytes = PreparedComposition::new(document)
        .unwrap()
        .solve_dense()
        .unwrap();
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..100 {
            replay_bytes(&bytes, document, BROWSER_LIMITS).unwrap();
        }
    });
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
    assert_eq!(events.deallocations, 0);
}
