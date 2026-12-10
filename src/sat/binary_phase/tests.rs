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
    use crate::sat::tests::assert_refused;
    assert!(matches!(
        build_binary_phase_incidence(&[[0, 1]], &mut Vec::with_capacity(2), &mut [0; 4]),
        Err(StructuredSatError::Format)
    ));
    let result = build_binary_phase_incidence(&[[1, 2]], &mut Vec::new(), &mut [0; 4]);
    assert_refused(result, Resource::WorkspaceBytes, 0);
    let mut arcs = Vec::with_capacity(1);
    let limit = (arcs.capacity() * 8) as u64;
    let result = build_binary_phase_incidence(&[[1, 2]], &mut arcs, &mut [0; 4]);
    assert_refused(result, Resource::WorkspaceBytes, limit);
    let result = build_binary_phase_incidence(&[], &mut Vec::new(), &mut [0; 1]);
    assert_refused(result, Resource::WorkspaceBytes, 4);

    let (mut arcs, mut offsets) = (Vec::with_capacity(2), [0; 4]);
    build_binary_phase_incidence(&[[1, 2]], &mut arcs, &mut offsets).unwrap();
    let mut signs = [0, 1, 0];
    let result = propagate_binary_phases(&mut signs, &arcs, &offsets[..3], &mut Vec::new());
    assert!(matches!(
        result,
        Err(StructuredSatError::Refused(Refusal::NotApplicable(
            Shape::Encoding
        )))
    ));
    let mut queue = Vec::with_capacity(2);
    let limit = (queue.capacity() * 4) as u64;
    let result = propagate_binary_phases(&mut signs, &arcs, &offsets, &mut queue);
    assert_refused(result, Resource::WorkspaceBytes, limit);
    // Repeated seeds fill the queue before the reached variable fits.
    let mut queue = Vec::with_capacity(3);
    queue.extend([1; 3]);
    let limit = (queue.capacity() * 4) as u64;
    let result = propagate_binary_phases(&mut signs, &arcs, &offsets, &mut queue);
    assert_refused(result, Resource::WorkspaceBytes, limit);
}
