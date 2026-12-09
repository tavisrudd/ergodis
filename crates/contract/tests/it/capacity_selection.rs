use ergodis_contract::capacity_selection::{Error, Instance, MAX_FAMILIES, MAX_OPTIONS};
use ergodis_test_alloc as test_alloc;
use sha2::{Digest as _, Sha256};

/// Three families with loads 3 and 4, 4, and 2, scored 5 and 6, 7, and 3.
const OFFSETS: [u32; 4] = [0, 2, 3, 4];
const LOADS: [u32; 4] = [3, 4, 4, 2];
const SCORES: [i64; 4] = [5, 6, 7, 3];

fn identity(
    priority: u32,
    offsets: &[u32],
    loads: &[u32],
    scores: &[i64],
    budget: u32,
) -> [u8; 32] {
    Instance::new(priority, offsets, loads, scores)
        .unwrap()
        .source_identity(budget)
}

#[test]
fn admits_empty_families_and_both_priority_limits() {
    let instance = Instance::new(1, &[0, 1, 1, 2], &[0, 5], &[-1, 2]).unwrap();
    assert_eq!(instance.families(), 3);
    assert_eq!(instance.options(1), 1..1);
    assert_eq!(instance.options(2), 1..2);
    assert_eq!((instance.load(1), instance.score(1)), (5, &[2][..]));
    assert_eq!(Instance::new(1, &[0], &[], &[]).unwrap().families(), 0);
    let wide = Instance::new(4, &[0, 1], &[3], &[1, -2, 3, -4]).unwrap();
    assert_eq!((wide.priority(), wide.score(0)), (4, &[1, -2, 3, -4][..]));
}

#[test]
fn refuses_priority_outside_its_range() {
    assert_eq!(
        Instance::new(0, &[0], &[], &[]).unwrap_err(),
        Error::Priority
    );
    assert_eq!(
        Instance::new(5, &[0, 1], &[1], &[0; 5]).unwrap_err(),
        Error::Priority
    );
}

#[test]
fn refuses_inconsistent_shapes() {
    let cases: [(&[u32], &[u32], &[i64]); 6] = [
        (&[], &[], &[]),
        (&[1, 1], &[1], &[0]),
        (&[0, 2, 1, 2], &[1, 1], &[0, 0]),
        (&[0, 1], &[1, 1], &[0, 0]),
        (&[0, 2], &[1, 1], &[0]),
        (&[0, 2], &[1, 1], &[0, 0, 0]),
    ];
    for (offsets, loads, scores) in cases {
        assert_eq!(
            Instance::new(1, offsets, loads, scores).unwrap_err(),
            Error::Shape,
            "{offsets:?} {loads:?} {scores:?}"
        );
    }
    assert_eq!(
        Instance::new(2, &[0, 1], &[1], &[0]).unwrap_err(),
        Error::Shape
    );
}

#[test]
fn family_and_option_counts_refuse_just_past_their_limits() {
    let families =
        |count: usize| Instance::new(1, &vec![0; count + 1], &[], &[]).map(|i| i.families());
    assert_eq!(families(MAX_FAMILIES), Ok(MAX_FAMILIES));
    assert_eq!(families(MAX_FAMILIES + 1).unwrap_err(), Error::Limit);
    let options = |count: u32| {
        let loads = vec![1; count as usize];
        let scores = vec![1; count as usize];
        Instance::new(1, &[0, count], &loads, &scores).map(|i| i.options(0).len())
    };
    assert_eq!(options(MAX_OPTIONS), Ok(MAX_OPTIONS as usize));
    assert_eq!(options(MAX_OPTIONS + 1).unwrap_err(), Error::Limit);
}

#[test]
fn family_count_refuses_before_any_shape_scan() {
    // Also malformed in every shape respect, so only a check made first
    // reports the family count.
    let mut offsets = vec![1; MAX_FAMILIES + 2];
    offsets[1] = 0;
    assert_eq!(
        Instance::new(1, &offsets, &[], &[1]).unwrap_err(),
        Error::Limit
    );
}

#[test]
fn source_identity_hashes_the_documented_bytes() {
    let mut bytes = b"capacity-selection-source-v1".to_vec();
    for word in [1_u32, 3, 2, 3] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(5_i64.to_le_bytes());
    bytes.extend(4_u32.to_le_bytes());
    bytes.extend(6_i64.to_le_bytes());
    for (count, load, score) in [(1_u32, 4_u32, 7_i64), (1, 2, 3)] {
        bytes.extend(count.to_le_bytes());
        bytes.extend(load.to_le_bytes());
        bytes.extend(score.to_le_bytes());
    }
    bytes.extend(7_u32.to_le_bytes());
    let expected: [u8; 32] = Sha256::digest(&bytes).into();
    assert_eq!(identity(1, &OFFSETS, &LOADS, &SCORES, 7), expected);
    // Pinned so that the byte layout cannot drift with the test's own bytes.
    assert_eq!(
        expected,
        hex("ea4d1c15f4a222e474e4e6eea2d4b5ef75421a57dffe68ba4fcf8261ddd24a80")
    );
}

#[test]
fn source_identity_is_stable_and_allocation_free() {
    let instance = Instance::new(1, &OFFSETS, &LOADS, &SCORES).unwrap();
    let again = Instance::new(1, &OFFSETS, &LOADS, &SCORES).unwrap();
    let first = instance.source_identity(7);
    let (_, events) = test_alloc::measure_current_thread_allocations(|| {
        for budget in [3, 7, 3, 0, 7] {
            let value = std::hint::black_box(instance.source_identity(budget));
            assert_eq!(value, again.source_identity(budget));
        }
    });
    assert_eq!(events.allocations + events.reallocations, 0);
    assert_eq!(instance.source_identity(7), first);
}

#[test]
fn source_identity_changes_with_every_field() {
    let base = identity(1, &OFFSETS, &LOADS, &SCORES, 7);
    let mut seen = vec![base];
    let mut distinct = |value: [u8; 32]| {
        assert!(!seen.contains(&value));
        seen.push(value);
    };
    distinct(identity(1, &OFFSETS, &LOADS, &SCORES, 8));
    // Same options regrouped: the per-family counts must be hashed.
    distinct(identity(1, &[0, 1, 3, 4], &LOADS, &SCORES, 7));
    distinct(identity(1, &[0, 2, 3, 4, 4], &LOADS, &SCORES, 7));
    // Same flat scores read as two components per option.
    distinct(identity(2, &[0, 1, 2], &LOADS[..2], &SCORES, 7));
    for option in 0..LOADS.len() {
        let mut loads = LOADS;
        loads[option] += 1;
        distinct(identity(1, &OFFSETS, &loads, &SCORES, 7));
        let mut scores = SCORES;
        scores[option] = -scores[option];
        distinct(identity(1, &OFFSETS, &LOADS, &scores, 7));
    }
    let wide = [1, 2, 3, 4];
    let base_wide = identity(4, &[0, 1], &[1], &wide, 0);
    for component in 0..4 {
        let mut scores = wide;
        scores[component] += 1 << 40;
        assert_ne!(identity(4, &[0, 1], &[1], &scores, 0), base_wide);
    }
}

fn hex(text: &str) -> [u8; 32] {
    let mut out = [0; 32];
    for (at, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * at..2 * at + 2], 16).unwrap();
    }
    out
}
