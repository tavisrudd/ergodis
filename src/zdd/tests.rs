use super::*;

fn masks<M: ZddMemo>(zdd: &Zdd<M>, root: u32) -> Vec<u8> {
    let mut masks = zdd
        .collect(root)
        .into_iter()
        .map(|support| {
            support
                .into_iter()
                .fold(0u8, |mask, variable| mask | (1 << variable))
        })
        .collect::<Vec<_>>();
    masks.sort_unstable();
    masks
}

fn mask_family<M: ZddMemo>(zdd: &mut Zdd<M>, masks: &[u8]) -> u32 {
    let supports = masks
        .iter()
        .map(|&mask| {
            (0..4)
                .filter(|&variable| mask & (1 << variable) != 0)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let slices = supports.iter().map(Vec::as_slice).collect::<Vec<_>>();
    family(zdd, &slices)
}

fn canonical(mut family: Vec<u8>) -> Vec<u8> {
    family.sort_unstable();
    family.dedup();
    family
}

fn minimal_masks(family: &[u8]) -> Vec<u8> {
    canonical(
        family
            .iter()
            .copied()
            .filter(|&candidate| {
                !family
                    .iter()
                    .any(|&other| other != candidate && other & candidate == other)
            })
            .collect(),
    )
}

fn family<M: ZddMemo>(zdd: &mut Zdd<M>, supports: &[&[u32]]) -> u32 {
    let mut root = EMPTY;
    for support in supports {
        let mut singleton = UNIT;
        for &variable in support.iter().rev() {
            singleton = zdd.make(variable, EMPTY, singleton).unwrap();
        }
        root = zdd.union(root, singleton).unwrap();
    }
    root
}

#[test]
fn union_join_and_minimal_match_set_semantics() {
    let mut zdd = Zdd::new(10_000);
    let left = family(&mut zdd, &[&[0], &[1, 2]]);
    let right = family(&mut zdd, &[&[1], &[2, 3]]);
    let union = zdd.union(left, right).unwrap();
    assert_eq!(
        zdd.collect(union),
        vec![vec![0], vec![1], vec![1, 2], vec![2, 3]]
    );
    let join = zdd.join(left, right).unwrap();
    assert_eq!(
        zdd.collect(join),
        vec![vec![0, 1], vec![0, 2, 3], vec![1, 2], vec![1, 2, 3]]
    );
    let minimal = zdd.minimal(union).unwrap();
    assert_eq!(zdd.collect(minimal), vec![vec![0], vec![1], vec![2, 3]]);
}

#[test]
fn count_and_first_do_not_enumerate_the_family() {
    let mut zdd = Zdd::new(10_000);
    let root = family(&mut zdd, &[&[0, 2], &[1, 3], &[0, 3]]);
    assert_eq!(zdd.count(root), Some(3));
    assert_eq!(zdd.first(root).as_deref(), Some([1, 3].as_slice()));
}

#[test]
fn depth_256_operations_use_bounded_iterative_stacks() {
    let mut zdd = Zdd::<FlatMap>::new(10_000);
    let mut all = UNIT;
    let mut odd = UNIT;
    for variable in (0..MAX_VARIABLES as u32).rev() {
        all = zdd.make(variable, EMPTY, all).unwrap();
        if variable & 1 != 0 {
            odd = zdd.make(variable, EMPTY, odd).unwrap();
        }
    }
    assert_eq!(zdd.join(all, odd), Some(all));
    let family = zdd.union(all, odd).unwrap();
    assert_eq!(zdd.minimal(family), Some(odd));
    assert_eq!(zdd.count(family), Some(2));
    assert_eq!(zdd.first(all).unwrap().len(), MAX_VARIABLES);
    assert!(!zdd.storage_grew());
}

#[test]
fn a_family_containing_empty_has_only_empty_as_a_minimum() {
    let mut zdd = Zdd::new(10_000);
    let with_empty = family(&mut zdd, &[&[], &[0, 1]]);
    assert_eq!(zdd.minimal(with_empty), Some(UNIT));
}

#[test]
#[allow(clippy::manual_contains)] // This is a subset test, not equality.
fn seeded_operations_match_explicit_set_families() {
    #[allow(clippy::manual_contains)] // This is a subset test, not equality.
    fn check<M: ZddMemo>(mut zdd: Zdd<M>, left_masks: &[u8], right_masks: &[u8]) {
        let left = mask_family(&mut zdd, left_masks);
        let right = mask_family(&mut zdd, right_masks);

        let union = zdd.union(left, right).unwrap();
        assert_eq!(
            masks(&zdd, union),
            canonical([left_masks, right_masks].concat())
        );

        let join = zdd.join(left, right).unwrap();
        let expected_join = canonical(
            left_masks
                .iter()
                .flat_map(|&left| right_masks.iter().map(move |&right| left | right))
                .collect(),
        );
        assert_eq!(masks(&zdd, join), expected_join);

        let minimal = zdd.minimal(union).unwrap();
        assert_eq!(masks(&zdd, minimal), minimal_masks(&masks(&zdd, union)));

        let avoided = zdd.avoid_supersets(left, right).unwrap();
        let expected_avoided = canonical(
            left_masks
                .iter()
                .copied()
                .filter(|&candidate| {
                    !right_masks
                        .iter()
                        .any(|&subset| candidate & subset == subset)
                })
                .collect(),
        );
        assert_eq!(masks(&zdd, avoided), expected_avoided);
    }

    let mut state = 0x8c67_4a51_29d3_beefu64;
    for _ in 0..256 {
        let mut draw_family = || {
            let len = (state as usize & 7) + 1;
            (0..len)
                .map(|_| {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    (state >> 60) as u8
                })
                .collect::<Vec<_>>()
        };
        let left_masks = canonical(draw_family());
        let right_masks = canonical(draw_family());
        check(Zdd::<FlatMap>::new(100_000), &left_masks, &right_masks);
        check(
            Zdd::<DirectMemo>::with_capacity(100_000, 64),
            &left_masks,
            &right_masks,
        );
    }
}
