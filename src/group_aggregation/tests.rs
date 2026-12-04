use super::*;

const BOUNDS: GroupAggregationBounds = GroupAggregationBounds {
    maximum_groups: 4,
    maximum_members_per_group: 16,
    maximum_outputs: 16,
};

const PROPOSAL_BOUNDS: GroupAggregationProposalBounds = GroupAggregationProposalBounds {
    plan: BOUNDS,
    maximum_rows: 16,
    maximum_count_values_per_group: 2,
};

fn seven_member_plan() -> GroupAggregationPlan {
    GroupAggregationPlan::compile(
        7,
        &[GroupAggregateSpec {
            members: (0_u16..7).collect::<Vec<_>>().into_boxed_slice(),
            operations: vec![
                GroupAggregateOp::Sum,
                GroupAggregateOp::SumSquares,
                GroupAggregateOp::Minimum,
                GroupAggregateOp::Maximum,
                GroupAggregateOp::CountEqual { value: 2 },
                GroupAggregateOp::EqualPairCount,
                GroupAggregateOp::DistinctCount,
            ]
            .into_boxed_slice(),
        }],
        BOUNDS,
    )
    .unwrap()
}

#[test]
fn seven_member_aggregates_are_permutation_invariant() {
    let plan = seven_member_plan();
    let mut left = [0_i64; 7];
    let mut right = [0_i64; 7];
    plan.evaluate(&[2, -1, 2, 4, 0, -1, 3], &mut left).unwrap();
    plan.evaluate(&[3, 2, -1, 0, 4, 2, -1], &mut right).unwrap();
    assert_eq!(left, right);
    assert_eq!(left, [9, 35, -1, 4, 2, 2, 5]);
    let snapshot = plan.snapshot();
    let encoded = serde_json::to_vec(&snapshot).unwrap();
    let decoded: GroupAggregationPlanSnapshot = serde_json::from_slice(&encoded).unwrap();
    let restored = GroupAggregationPlan::from_snapshot(&decoded, BOUNDS).unwrap();
    assert_eq!(restored, plan);

    let mut rows = [0_i64; 14];
    plan.evaluate_rows(
        &[2, -1, 2, 4, 0, -1, 3, 3, 2, -1, 0, 4, 2, -1],
        2,
        &mut rows,
    )
    .unwrap();
    assert_eq!(&rows[..7], &rows[7..]);
}

#[test]
fn rejects_noncanonical_scopes_and_operations() {
    let duplicate_members = GroupAggregateSpec {
        members: vec![0, 0].into_boxed_slice(),
        operations: vec![GroupAggregateOp::Sum].into_boxed_slice(),
    };
    assert_eq!(
        GroupAggregationPlan::compile(2, &[duplicate_members], BOUNDS),
        Err(GroupAggregationError::InvalidMembers)
    );
    let duplicate_operations = GroupAggregateSpec {
        members: vec![0].into_boxed_slice(),
        operations: vec![GroupAggregateOp::Sum, GroupAggregateOp::Sum].into_boxed_slice(),
    };
    assert_eq!(
        GroupAggregationPlan::compile(2, &[duplicate_operations], BOUNDS),
        Err(GroupAggregationError::InvalidOperations)
    );
}

#[test]
fn proposal_profiles_bounded_values_without_a_conclusion() {
    let scope = (0_u16..7).collect::<Vec<_>>().into_boxed_slice();
    let plan = GroupAggregationPlan::propose_from_rows(
        7,
        &[scope],
        &[2, -1, 2, 4, 0, -1, 3, 9, 8, 7, 6, 5, 4, 3],
        PROPOSAL_BOUNDS,
    )
    .unwrap();
    assert_eq!(
        &*plan.groups()[0].operations,
        &[
            GroupAggregateOp::Sum,
            GroupAggregateOp::SumSquares,
            GroupAggregateOp::Minimum,
            GroupAggregateOp::Maximum,
            GroupAggregateOp::CountEqual { value: -1 },
            GroupAggregateOp::CountEqual { value: 9 },
            GroupAggregateOp::EqualPairCount,
            GroupAggregateOp::DistinctCount,
        ]
    );
    let scopes = [plan.groups()[0].members.clone()];
    assert_eq!(
        GroupAggregationPlan::propose_from_rows(7, &scopes, &[], PROPOSAL_BOUNDS),
        Err(GroupAggregationError::ProposalCorpus)
    );
}

#[test]
fn equal_marginal_scope_proposal_is_exact_and_order_independent() {
    let scopes = propose_equal_marginal_scopes(
        4,
        &[1, 5, 3, 5, 2, 5, 1, 6, 3, 6, 2, 5],
        GroupScopeProposalBounds {
            maximum_rows: 3,
            maximum_cells: 12,
            maximum_groups: 2,
            maximum_members_per_group: 2,
        },
    )
    .unwrap();
    assert_eq!(scopes.len(), 2);
    assert_eq!(&*scopes[0], &[0, 2]);
    assert_eq!(&*scopes[1], &[1, 3]);
    assert_eq!(
        propose_equal_marginal_scopes(
            4,
            &[1, 5, 3, 5, 2, 5, 1, 6, 3, 6, 2, 5],
            GroupScopeProposalBounds {
                maximum_rows: 3,
                maximum_cells: 11,
                maximum_groups: 2,
                maximum_members_per_group: 2,
            },
        ),
        Err(GroupAggregationError::ScopeProposalLimit)
    );
}

#[test]
fn repeated_evaluation_allocates_nothing() {
    let plan = seven_member_plan();
    let input = [2, -1, 2, 4, 0, -1, 3];
    let mut output = [0_i64; 7];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..1_000 {
            std::hint::black_box(plan.evaluate(&input, &mut output).unwrap());
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn cancelling_sums_allocate_nothing() {
    let plan = GroupAggregationPlan::compile(
        3,
        &[GroupAggregateSpec {
            members: vec![0, 1, 2].into_boxed_slice(),
            operations: vec![GroupAggregateOp::Sum].into_boxed_slice(),
        }],
        BOUNDS,
    )
    .unwrap();
    let mut output = [0];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..1_000 {
            for input in [[i64::MAX, 1, -1], [i64::MIN, -1, 1]] {
                std::hint::black_box(plan.evaluate(&input, &mut output).unwrap());
            }
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn arithmetic_and_snapshot_fail_closed() {
    let plan = GroupAggregationPlan::compile(
        2,
        &[GroupAggregateSpec {
            members: vec![0, 1].into_boxed_slice(),
            operations: vec![GroupAggregateOp::Sum].into_boxed_slice(),
        }],
        BOUNDS,
    )
    .unwrap();
    assert_eq!(
        plan.evaluate(&[i64::MAX, 1], &mut [0]),
        Err(GroupAggregationError::ArithmeticOverflow)
    );
    let mut snapshot = plan.snapshot();
    snapshot.version += 1;
    assert_eq!(
        GroupAggregationPlan::from_snapshot(&snapshot, BOUNDS),
        Err(GroupAggregationError::SnapshotVersion)
    );
}
