use super::*;

#[test]
fn anchors_and_components_reuse_caller_storage() {
    let binary = [[1, -2], [-2, 3]];
    let mut arcs = Vec::with_capacity(4);
    let mut offsets = [0; 5];
    let mut signs = [0; 4];
    let mut queue = Vec::with_capacity(4);
    for _ in 0..8 {
        signs.fill(0);
        signs[1] = 1;
        queue.clear();
        queue.push(1);
        let (result, events) = ergodis_test_alloc::measure_allocations(|| {
            build_binary_phase_incidence(&binary, &mut arcs, &mut offsets)?;
            propagate_binary_phases(&mut signs, &arcs, &offsets, &mut queue)
        });
        result.unwrap();
        assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
        assert_eq!(signs, [0, 1, -1, 1]);
    }
    signs[3] = -1;
    queue.clear();
    queue.push(1);
    queue.push(3);
    assert!(propagate_binary_phases(&mut signs, &arcs, &offsets, &mut queue).is_err());
}

#[test]
fn missing_scratch_and_invalid_endpoints_refuse() {
    assert!(
        build_binary_phase_incidence(&[[0, 1]], &mut Vec::with_capacity(2), &mut [0; 4]).is_err()
    );
    assert!(build_binary_phase_incidence(&[[1, 2]], &mut Vec::new(), &mut [0; 4]).is_err());
}
