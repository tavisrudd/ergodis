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
    let mut rows = Rows::with_capacity(3, 13, 16, 16).expect("memory");
    for r in 0..3u32 {
        let i = rows.add(10 + r, 2).expect("room");
        rows.push(i, r, ExactRat::from_i64(1)).expect("room");
        rows.push(i, r + 3, ExactRat::from_i64(-1)).expect("room");
    }
    // Growing row 0 to 3 entries moves it to the end (slots 6..10).
    rows.reserve(0, 1).expect("room at the end");
    rows.push(0, 9, ExactRat::from_i64(2)).expect("room");
    // Growing row 1 to 5 entries needs 5 slots: only 3 remain past the end,
    // so the pool compacts over row 0's old slots first.
    rows.reserve(1, 3).expect("room after compaction");
    for c in [7, 8, 9] {
        rows.push(1, c, ExactRat::from_i64(c as i64)).expect("room");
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
    let mut rows = Rows::with_capacity(1, 4, 16, 16).expect("memory");
    let r = rows.add(0, 4).expect("room");
    for (c, v) in [(1, 1), (2, 0), (3, 3), (4, 0)] {
        rows.push(r, c, ExactRat::from_i64(v)).expect("room");
    }
    rows.drop_zeros(r);
    assert_eq!(entries(&rows, r), [(1, 1), (3, 3)]);
    let k = rows.cols(r).iter().position(|&c| c == 1).expect("present");
    assert_eq!(rows.swap_remove(r, k), ExactRat::from_i64(1));
    assert_eq!(entries(&rows, r), [(3, 3)]);
}

#[test]
fn rows_grow_to_their_maximum_length_and_no_further() {
    let mut rows = Rows::with_capacity(1, 64, 5, 16).expect("memory");
    let r = rows.add(0, 3).expect("room");
    // Doubling would give 6 slots; the row never holds more than 5.
    rows.reserve(r, 4).expect("room");
    assert_eq!(rows.rows.span(r).cap, 5);
    for c in 1..=5 {
        rows.push(r, c, ExactRat::from_i64(1)).expect("room");
    }
    // Already at its maximum: nothing moves.
    rows.reserve(r, 2).expect("at the maximum");
    assert_eq!(rows.rows.span(r).cap, 5);
    assert_eq!(rows.cols(r), [1, 2, 3, 4, 5]);
}

/// Row and entry of each entry of column `col`, by row: from its list when
/// listed, otherwise from a scan, as the tableau finds them.
fn column_entries(rows: &mut Rows, col: u32) -> Vec<(usize, usize)> {
    match rows.listed_entries(col) {
        Some(n) => (0..n).map(|i| rows.entry_of(col, i)).collect(),
        None => scan(rows, col),
    }
}

fn scan(rows: &Rows, col: u32) -> Vec<(usize, usize)> {
    (0..rows.len())
        .filter_map(|r| Some((r, rows.position(r, col)?)))
        .collect()
}

/// Every listed column's list matches a scan, and every entry of a listed
/// column records its index in that column's list.
pub(in crate::cdcl::tableau) fn assert_lists_match_a_scan(rows: &mut Rows, n_cols: u32) {
    // Back indices first: collecting a column's entries rewrites them.
    for r in 0..rows.len() {
        let s = rows.rows.span(r);
        for k in 0..s.len {
            let at = (s.start + k) as usize;
            let col = rows.rows.entries.cols[at] as usize;
            if !rows.listed[col] {
                continue;
            }
            let l = rows.lists.span(col).start + rows.rows.entries.list_at[at];
            let e = rows.lists.entries[l as usize];
            assert_eq!((e.row as usize, e.k), (r, k), "row {r} entry {k}");
        }
    }
    for col in 0..n_cols {
        let found = scan(rows, col);
        if let Some(n) = rows.listed_entries(col) {
            let list: Vec<_> = (0..n).map(|i| rows.entry_of(col, i)).collect();
            assert_eq!(list, found, "column {col}");
        }
    }
}

#[test]
fn column_lists_follow_random_row_operations_through_compaction() {
    // Few slots for the entries, so rows and lists move and both pools
    // compact; a column leaves every row the way a pivot takes it out.
    let (n_rows, n_cols) = (6usize, 10u32);
    let mut rng = crate::test_cnf::XorShift(0x5851_f42d_4c95_7f2d);
    let (mut compactions, mut unlisted) = (0, 0);
    for _ in 0..50 {
        let mut rows = Rows::with_capacity(n_rows, 40, n_cols, n_cols as usize).expect("memory");
        for r in 0..n_rows {
            rows.add(100 + r as u32, 1).expect("room");
        }
        for _ in 0..200 {
            let r = rng.below(n_rows as u64) as usize;
            let col = rng.below(n_cols as u64) as u32;
            let ends_before = (rows.rows.entries.cols.len(), rows.lists.entries.len());
            match rng.below(5) {
                0 | 1 if !rows.cols(r).contains(&col) && rows.reserve(r, 1).is_ok() => {
                    let v = rng.below(3) as i64 - 1;
                    rows.push(r, col, ExactRat::from_i64(v)).expect("list room");
                }
                2 => rows.drop_zeros(r),
                3 => {
                    // Column `col` leaves every row; row `r`, if it holds
                    // it, takes a column no row holds instead.
                    let fresh = (0..n_cols).find(|&c| scan(&rows, c).is_empty());
                    for (q, k) in column_entries(&mut rows, col) {
                        match fresh {
                            Some(x) if q == r => rows.rename(q, k, x).expect("list room"),
                            _ => drop(rows.swap_remove(q, k)),
                        }
                    }
                    rows.clear_entries_of(col);
                }
                // An update scans an unlisted column and may relist it.
                4 if rows.listed_entries(col).is_none() => {
                    let n = scan(&rows, col).len() as u32;
                    rows.scanned(col, n).expect("list room");
                }
                _ => {}
            }
            compactions += usize::from(rows.rows.entries.cols.len() < ends_before.0);
            compactions += usize::from(rows.lists.entries.len() < ends_before.1);
            unlisted += rows.listed.iter().filter(|&&l| !l).count();
            assert_lists_match_a_scan(&mut rows, n_cols);
        }
    }
    assert!(compactions > 20, "{compactions} compactions");
    assert!(unlisted > 100, "{unlisted} unlisted column observations");
}

#[test]
fn columns_that_fill_and_empty_do_not_exhaust_the_list_pool() {
    // Each column in turn enters all eight rows and leaves them, as a
    // column does before it becomes basic. Its list's peak room, kept by
    // every column, would need 200 * 8 slots against 128 in the pool.
    let (n_rows, n_cols) = (8, 200u32);
    let mut rows = Rows::with_capacity(n_rows, 64, n_cols, n_cols as usize).expect("memory");
    for r in 0..n_rows {
        rows.add(1000 + r as u32, 1).expect("room");
    }
    for col in 0..n_cols {
        for r in 0..n_rows {
            rows.reserve(r, 1).expect("row room");
            rows.push(r, col, ExactRat::from_i64(1)).expect("list room");
        }
        for r in 0..n_rows {
            drop(rows.swap_remove(r, 0));
        }
        rows.clear_entries_of(col);
    }
    assert_lists_match_a_scan(&mut rows, n_cols);
}

#[test]
#[should_panic(expected = "row entry beyond its reserved slots")]
fn an_entry_past_the_reserved_slots_panics_instead_of_overwriting() {
    let mut rows = Rows::with_capacity(2, 8, 4, 16).expect("memory");
    let r = rows.add(0, 1).expect("room");
    rows.add(1, 1).expect("room");
    rows.push(r, 1, ExactRat::from_i64(1)).expect("room");
    rows.push(r, 2, ExactRat::from_i64(1)).expect("room");
}

#[test]
fn entries_that_the_system_refuses_give_no_rows() {
    // 2^61 bytes of column numbers.
    assert!(Rows::with_capacity(1, 1 << 59, 16, 16).is_none());
}
