use super::*;

const BOUNDS: GroupHistogramBounds = GroupHistogramBounds {
    maximum_members: 16,
    maximum_values: 16,
};

fn plan() -> GroupHistogramPlan {
    GroupHistogramPlan::compile(7, &[0, 1, 2, 3, 4, 5, 6], &[-1, 0, 2, 3, 4], BOUNDS).unwrap()
}

#[test]
fn histogram_reconstructs_symmetric_aggregates() {
    let plan = plan();
    let inputs = [2, -1, 2, 4, 0, -1, 3];
    let certificate = plan.certificate(&inputs).unwrap();
    assert_eq!(&*certificate.counts, &[2, 1, 2, 1, 1]);
    assert_eq!(
        certificate.summary,
        GroupHistogramSummary {
            sum: 9,
            sum_squares: 35,
            equal_pair_count: 2,
            member_count: 7,
            distinct_count: 5,
        }
    );
    plan.verify_certificate(&inputs, &mut [0; 5], &certificate)
        .unwrap();
    let snapshot = plan.snapshot();
    assert_eq!(
        GroupHistogramPlan::from_snapshot(&snapshot, BOUNDS).unwrap(),
        plan
    );
}

#[test]
fn unexpected_values_and_forged_counts_fail_closed() {
    let plan = plan();
    assert_eq!(
        plan.evaluate(&[2, -1, 2, 4, 0, -1, 9], &mut [0; 5]),
        Err(GroupHistogramError::ValueOutsideDomain)
    );
    let inputs = [2, -1, 2, 4, 0, -1, 3];
    let mut certificate = plan.certificate(&inputs).unwrap();
    certificate.counts[0] -= 1;
    assert_eq!(
        plan.verify_certificate(&inputs, &mut [0; 5], &certificate),
        Err(GroupHistogramError::InvalidCertificate)
    );
}

#[test]
fn repeated_histogram_evaluation_allocates_nothing() {
    let plan = plan();
    let inputs = [2, -1, 2, 4, 0, -1, 3];
    let mut counts = [0_u16; 5];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..1_000 {
            std::hint::black_box(plan.evaluate(&inputs, &mut counts).unwrap());
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}
