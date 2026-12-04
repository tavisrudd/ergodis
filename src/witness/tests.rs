use super::WitnessArena;

#[test]
fn issued_ids_replay_root_chains_and_branches() {
    let mut arena = WitnessArena::default();
    assert!(arena.support(WitnessArena::ROOT).is_empty());
    let first = arena.push(WitnessArena::ROOT, 3, 1);
    let second = arena.push(first, 7, 1);
    let branch = arena.push(first, 11, 1);
    assert_eq!(arena.support(first).as_ref(), &[3]);
    assert_eq!(arena.support(second).as_ref(), &[3, 7]);
    assert_eq!(arena.support(branch).as_ref(), &[3, 11]);
}
