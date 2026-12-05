use super::*;

fn entries(rows: &Rows, r: usize) -> Vec<(u32, i64)> {
    let mut out: Vec<(u32, i64)> = rows
        .cols(r)
        .iter()
        .zip(rows.coeffs(r))
        .map(|(&c, v)| (c, v.to_i64_exact().expect("integer")))
        .collect();
    out.sort_unstable();
    out
}

#[test]
fn rows_move_and_compact_within_the_pool() {
    // Three rows of two entries in a pool of 13 slots.
    let mut rows = Rows::with_capacity(3, 13, 16);
    for r in 0..3u32 {
        let i = rows.add(10 + r, 2).expect("room");
        rows.push(i, r, ExactRat::from_i64(1));
        rows.push(i, r + 3, ExactRat::from_i64(-1));
    }
    // Growing row 0 to 3 entries moves it to the end (slots 6..10).
    rows.reserve(0, 1).expect("room at the end");
    rows.push(0, 9, ExactRat::from_i64(2));
    // Growing row 1 to 5 entries needs 5 slots: only 3 remain past the end,
    // so the pool compacts over row 0's old slots first.
    rows.reserve(1, 3).expect("room after compaction");
    for c in [7, 8, 9] {
        rows.push(1, c, ExactRat::from_i64(c as i64));
    }
    assert_eq!(entries(&rows, 0), [(0, 1), (3, -1), (9, 2)]);
    assert_eq!(entries(&rows, 1), [(1, 1), (4, -1), (7, 7), (8, 8), (9, 9)]);
    assert_eq!(entries(&rows, 2), [(2, 1), (5, -1)]);
    assert_eq!(rows.basic(2), 12);
    // No compaction can make room for more than the pool holds.
    assert!(matches!(rows.reserve(2, 20), Err(Stop::Exhausted)));
    assert!(matches!(rows.add(13, 1), Err(Stop::Exhausted)));
}

#[test]
fn removal_and_zero_dropping_keep_the_other_entries() {
    let mut rows = Rows::with_capacity(1, 4, 16);
    let r = rows.add(0, 4).expect("room");
    for (c, v) in [(1, 1), (2, 0), (3, 3), (4, 0)] {
        rows.push(r, c, ExactRat::from_i64(v));
    }
    rows.drop_zeros(r);
    assert_eq!(entries(&rows, r), [(1, 1), (3, 3)]);
    let k = rows.position(r, 1).expect("present");
    assert_eq!(rows.swap_remove(r, k), ExactRat::from_i64(1));
    assert_eq!(entries(&rows, r), [(3, 3)]);
}

#[test]
fn rows_grow_to_their_maximum_length_and_no_further() {
    let mut rows = Rows::with_capacity(1, 64, 5);
    let r = rows.add(0, 3).expect("room");
    // Doubling would give 6 slots; the row never holds more than 5.
    rows.reserve(r, 4).expect("room");
    assert_eq!(rows.meta[r].cap, 5);
    for c in 1..=5 {
        rows.push(r, c, ExactRat::from_i64(1));
    }
    // Already at its maximum: nothing moves.
    rows.reserve(r, 2).expect("at the maximum");
    assert_eq!(rows.meta[r].cap, 5);
    assert_eq!(rows.cols(r), [1, 2, 3, 4, 5]);
}

#[test]
#[should_panic(expected = "row entry beyond its reserved slots")]
fn an_entry_past_the_reserved_slots_panics_instead_of_overwriting() {
    let mut rows = Rows::with_capacity(2, 8, 4);
    let r = rows.add(0, 1).expect("room");
    rows.add(1, 1).expect("room");
    rows.push(r, 1, ExactRat::from_i64(1));
    rows.push(r, 2, ExactRat::from_i64(1));
}
