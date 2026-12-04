use super::super::Demand;
use super::*;

/// Facts whose keys are skewed toward zero, so that low buckets are big,
/// with a uniform tail; `hot` sets how much of the mass the skew takes.
fn skewed(rows: usize, arity: usize, domain: u32, hot: u64, seed: u64) -> Vec<u32> {
    let mut state = seed | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut facts = Vec::with_capacity(rows * arity);
    for _ in 0..rows {
        for _ in 0..arity {
            let draw = next();
            let value = if draw % 100 < hot {
                (draw >> 8) % 24
            } else {
                (draw >> 8) % u64::from(domain)
            };
            facts.push(value as u32);
        }
    }
    facts
}

/// A worker's table starts on a cache line and the lines it touches are
/// its own, so two workers' tables never share a line.
#[test]
fn a_table_owns_whole_cache_lines() {
    for len in [1, 15, 16, 17, 4095, 4096] {
        let mut table = Table::zeroed(len);
        let start = table.get_mut().as_ptr() as usize;
        assert_eq!(start % 64, 0, "{len}");
        let data = table.data.as_ptr() as usize;
        let end = data + table.data.len() * size_of::<u32>();
        assert!(
            start >= data && start + len.next_multiple_of(16) * 4 <= end,
            "{len}"
        );
        assert_eq!(table.get().len(), len);
    }
}

/// Each worker loop, entered repeatedly over presized tables, allocates
/// nothing.
#[test]
fn the_sort_kernels_allocate_nothing() {
    let (domain, mask, arity, shift) = (1u32 << 12, 0b10u8, 2usize, 4u32);
    let facts = skewed(4096, arity, domain, 50, 3);
    let buckets = (domain as usize + 1).div_ceil(1 << shift);
    let route: Vec<(u32, u32)> = (0..buckets as u32).map(|b| (b, 0)).collect();
    let mut counts = vec![0u32; buckets];
    let mut cursors = vec![0u32; buckets];
    let mut output = vec![0u32; facts.len()];
    let mut records = vec![0u32; facts.len()];
    let mut entries = vec![0u32; 1 << shift];
    let mut scratch = Scratch {
        records: vec![0u32; facts.len()],
        counts: vec![0u32; (1 << shift) + 1],
    };
    // A bucket of the keys below `2^shift`, in fact order.
    let low: Vec<u32> = facts
        .chunks_exact(arity)
        .filter(|tuple| tuple[1] < 1 << shift)
        .flatten()
        .copied()
        .collect();
    let bucket = &mut records[..low.len()];
    let ((), allocations) = ergodis_test_alloc::counted(|| {
        for _ in 0..100 {
            counts.fill(0);
            count(domain, mask, arity, shift, &route, &facts, &mut counts);
            let mut next = 0u32;
            for (cursor, &total) in cursors.iter_mut().zip(&counts) {
                *cursor = next;
                next += total;
            }
            scatter::<true>(
                domain,
                mask,
                arity,
                shift,
                &route,
                &facts,
                0,
                &mut cursors,
                as_atomic(&mut output),
            );
            bucket.copy_from_slice(&low);
            sort_bucket::<true>(
                domain,
                mask,
                arity,
                &facts,
                0,
                0,
                bucket,
                &mut entries,
                &mut scratch,
            );
        }
    });
    assert_eq!(allocations, 0);
    assert!(bucket
        .chunks_exact(arity)
        .is_sorted_by_key(|tuple| tuple[1]));
}

#[test]
fn the_parallel_sort_is_the_one_thread_sort() {
    // The first and third cases put more than `BUCKET_ROWS` rows in
    // bucket zero, which is then big; the others have only small buckets.
    let cases: [(usize, usize, u32, u8, u64); 5] = [
        (MIN_ROWS * 4 + 1000, 2, 1 << 20, 0b10, 30),
        (MIN_ROWS * 3, 2, 5000, 0b01, 0),
        (MIN_ROWS * 4 + 7, 1, 1 << 16, 0b1, 60),
        (MIN_ROWS * 2, 3, 300, 0b101, 40),
        (MIN_ROWS + 3, 4, 40, 0b1011, 10),
    ];
    for (index, &(rows, arity, domain, mask, hot)) in cases.iter().enumerate() {
        let facts = skewed(rows, arity, domain, hot, index as u64 + 1);
        let keys = u64::from(domain).pow(mask.count_ones()) as usize;
        let (offsets, row_order) = Demand::csr(domain, mask, keys, arity, &facts, 1);
        let mut tuples = vec![0u32; facts.len()];
        let tuple_offsets = Demand::csr_tuples(domain, mask, keys, arity, &facts, &mut tuples, 1);
        assert_eq!(offsets, tuple_offsets);
        for workers in [2, 3, 8] {
            let mut rows_out = vec![0u32; rows];
            let got =
                counting_sort::<false>(domain, mask, keys, arity, &facts, &mut rows_out, workers);
            assert_eq!(got, offsets, "case {index}, {workers} workers");
            assert_eq!(rows_out, row_order, "case {index}, {workers} workers");
            let mut tuples_out = vec![0u32; facts.len()];
            let got =
                counting_sort::<true>(domain, mask, keys, arity, &facts, &mut tuples_out, workers);
            assert_eq!(got, offsets, "case {index}, {workers} workers");
            assert_eq!(tuples_out, tuples, "case {index}, {workers} workers");
        }
    }
}
