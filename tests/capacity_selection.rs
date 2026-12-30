use ergodis::allocation_surface::{ScoreRetention, ScoreSurface, SurfaceError};
use ergodis::selection_dense::{from_bytes, Payload};
use ergodis_certificate_codec::SliceSink;
use ergodis_test_alloc as test_alloc;
use ergodis_verify::capacity_selection::check;

#[path = "support/capacity_selection.rs"]
mod support;
use support::{example_one, example_six, Case};

/// Builds, emits, decodes and checks every budget of `case`'s surface, and
/// returns how many certificates stop below the query capacity.
fn round_trip(case: &Case, maximum: u32) -> usize {
    let surface = case.surface(maximum);
    let instance = case.instance();
    let (k, n) = (case.priority as usize, case.offsets.len() - 1);
    let mut saturated = 0;
    for budget in 0..=maximum {
        let bytes = case.artifact(&surface, budget);
        assert!(bytes.len() <= surface.shape().certificate_bytes);
        let certificate = from_bytes(&bytes, &instance.source_identity(budget)).unwrap();
        let payload = Payload::new(&surface, &instance, budget).unwrap();
        assert_eq!(payload.certificate().unwrap(), certificate);
        saturated += usize::from(certificate.top < budget / certificate.divisor);
        let checked = check(&instance, &certificate).unwrap();
        let (mut score, mut witness) = (vec![0; k], vec![0; n]);
        let load = surface.query(budget, &mut score, &mut witness).unwrap();
        assert_eq!(checked.budget(), budget);
        assert_eq!(checked.score(), score.as_slice());
        assert_eq!(checked.load(), u64::from(load));
        assert_eq!(checked.witness(), witness.as_slice());
    }
    saturated
}

#[test]
fn certificates_round_trip_through_bytes_and_the_checker() {
    let mut saturated = round_trip(&example_one(), 14) + round_trip(&example_six(), 4);
    let mut state = 0x6a09_e667_u32;
    let mut random = |n: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    };
    for trial in 0..60 {
        let k = 1 + trial % 4;
        let mut case = Case::new(k, &[]);
        for _ in 0..random(7) {
            for _ in 0..random(4) {
                case.loads.push(random(6) * (1 + trial % 2));
                case.scores.extend((0..k).map(|_| i64::from(random(9)) - 3));
            }
            case.offsets.push(case.loads.len() as u32);
        }
        saturated += round_trip(&case, random(16));
    }
    assert!(saturated > 0);
}

#[test]
fn emission_refuses_before_writing() {
    let case = example_one();
    let instance = case.instance();
    let mut witness_only = ScoreSurface::new(&instance, 7, ScoreRetention::Witness).unwrap();
    witness_only.build();
    assert_eq!(
        Payload::new(&witness_only, &instance, 7).err(),
        Some(SurfaceError::Unsupported)
    );
    let mut partial = ScoreSurface::new(&instance, 7, ScoreRetention::Certificate).unwrap();
    partial.reset_build();
    partial.advance_build(2);
    assert_eq!(
        Payload::new(&partial, &instance, 7).err(),
        Some(SurfaceError::NotBuilt)
    );
    let built = case.surface(7);
    assert_eq!(
        Payload::new(&built, &instance, 8).err(),
        Some(SurfaceError::Shape)
    );
    let six = example_six();
    assert_eq!(
        Payload::new(&built, &six.instance(), 2).err(),
        Some(SurfaceError::Shape)
    );
}

#[test]
fn emission_into_a_presized_sink_allocates_nothing() {
    for (case, maximum) in [(example_one(), 12), (example_six(), 4)] {
        let surface = case.surface(maximum);
        let instance = case.instance();
        let mut buffer = vec![0; surface.shape().certificate_bytes];
        let payloads: Vec<_> = (0..=maximum)
            .map(|budget| Payload::new(&surface, &instance, budget).unwrap())
            .collect();
        let (_, events) = test_alloc::measure_current_thread_allocations(|| {
            let guard = test_alloc::HotLoopAllocationGuard::enter();
            for payload in &payloads {
                let (receipt, _) = SliceSink::new(&mut buffer).finish(payload).unwrap();
                assert!(receipt.total_bytes as usize <= surface.shape().certificate_bytes);
            }
            drop(guard);
        });
        assert_eq!(events, test_alloc::AllocationEvents::default());
    }
}

#[test]
fn a_payload_is_small_enough_for_the_stack_at_any_number_of_groups() {
    assert!(std::mem::size_of::<Payload>() <= 256);
}
