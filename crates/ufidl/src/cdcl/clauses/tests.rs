use super::*;

#[test]
fn arena_stores_clauses_back_to_back_by_offset() {
    let mut arena = ClauseArena::with_capacity(8);
    let a = arena.push(&[3, 5]).expect("room");
    let b = arena.push(&[]).expect("room");
    let c = arena.push(&[7, 2, 9]).expect("room");
    assert!(a != b && b != c);
    assert_eq!(arena.lits(a), [3, 5]);
    assert_eq!(arena.lits(b), [0u32; 0]);
    arena.lits_mut(c).swap(0, 2);
    assert_eq!(arena.lits(c), [9, 2, 7]);
    assert_eq!(arena.lits(a), [3, 5]);
}

#[test]
fn trace_keeps_learned_order_and_empty_clauses() {
    let mut trace = ClauseTrace::default();
    assert_eq!(trace.last(), None);
    trace.push(&[4, 1]);
    trace.push(&[]);
    trace.push(&[6]);
    assert_eq!(trace.last(), Some(&[6][..]));
    assert_eq!(trace.into_clauses(), vec![vec![4, 1], vec![], vec![6]]);
}

#[test]
fn grow_predicts_the_capacity_it_adds() {
    let mut arena = ClauseArena::with_capacity(3);
    let mut trace = ClauseTrace::default();
    for (i, len) in (0..200).map(|i| (i, i % 7)) {
        let clause: Vec<Lit> = (0..len as u32).collect();
        // Unbounded, and then within a little room, every third push.
        let room = if i % 3 == 0 { 8 } else { usize::MAX };
        let (arena_before, trace_before) = (arena.capacity_bytes(), trace.capacity_bytes());
        let (arena_growth, trace_growth) = (arena.growth(len, room), trace.growth(len, room));
        assert!(arena.reserve(len, room));
        assert!(trace.reserve(len, room));
        assert_eq!(arena.capacity_bytes(), arena_before + arena_growth);
        assert_eq!(trace.capacity_bytes(), trace_before + trace_growth);
        // Pushing after the growth allocates nothing more.
        arena.push(&clause).expect("room");
        trace.push(&clause);
        assert_eq!(arena.capacity_bytes(), arena_before + arena_growth);
        assert_eq!(trace.capacity_bytes(), trace_before + trace_growth);
    }
}

#[test]
fn growth_stops_at_the_room_left() {
    let mut arena = ClauseArena::with_capacity(99);
    arena.push(&[0; 98]).expect("room");
    // Full at 100 words: doubling would add 400 bytes; 40 bytes of room
    // give ten words, and a clause needing more than the room still grows
    // to fit.
    assert_eq!(arena.growth(2, 40), 40);
    assert_eq!(arena.growth(2, 0), 12);
    assert_eq!(arena.growth(20, 40), 84);
    assert_eq!(arena.growth(2, usize::MAX), 400);
}

#[test]
fn an_arena_past_its_largest_offset_refuses_clauses() {
    let mut arena = ClauseArena::with_max_offset(0, 4);
    assert!(arena.push(&[1, 2]).is_some());
    assert!(arena.push(&[3]).is_some());
    assert_eq!(arena.push(&[5]), None);
}

#[test]
fn growth_that_the_system_refuses_leaves_the_clauses_as_they_were() {
    let mut arena = ClauseArena::with_capacity(4);
    let mut trace = ClauseTrace::default();
    let c = arena.push(&[1, 2]).expect("room");
    assert!(trace.reserve(2, 0));
    trace.push(&[1, 2]);
    let (arena_before, trace_before) = (arena.capacity_bytes(), trace.capacity_bytes());
    // 2^61 bytes of literals.
    assert!(!arena.reserve(1 << 59, 0));
    assert!(!trace.reserve(1 << 59, 0));
    assert_eq!(arena.capacity_bytes(), arena_before);
    assert_eq!(trace.capacity_bytes(), trace_before);
    assert_eq!(arena.lits(c), [1, 2]);
    assert_eq!(trace.last(), Some(&[1, 2][..]));
}
