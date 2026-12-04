use super::*;

#[test]
fn worker_mutable_payloads_do_not_share_cache_lines() {
    let plan = WeightedRulePlan::new(
        rule_contract::decode_program(include_bytes!("../tests/distance.json")).unwrap(),
    )
    .unwrap();
    let original = plan.workspace();
    let workspaces: Vec<_> = (0..8).map(|_| original.clone()).collect();
    let n = plan.graph.inputs().len();
    let r = plan.graph.products().len();
    let mut ranges = Vec::new();
    for (worker, workspace) in workspaces.iter().enumerate() {
        assert_eq!((workspace as *const Workspace as usize) % 64, 0);
        for (values, used) in [
            (&workspace.current, n),
            (&workspace.next, n),
            (&workspace.active, n),
            (&workspace.changed, n),
            (&workspace.work, r),
            (&workspace.marks, r),
        ] {
            assert!(values.capacity() >= used + 16);
            let first = values.as_ptr() as usize / 64;
            let last = (values.as_ptr() as usize + used * 4 - 1) / 64;
            ranges.push((worker, first, last));
        }
    }
    for &(worker, first, last) in &ranges {
        for &(other, lower, upper) in &ranges {
            if worker != other {
                assert!(last < lower || upper < first);
            }
        }
    }
}
