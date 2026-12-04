#![cfg(feature = "parallel")]
use ergodis::allocation_surface::AllocationSource;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
struct Alloc;
static TRACK: AtomicBool = AtomicBool::new(false);
static CALLS: AtomicUsize = AtomicUsize::new(0);
// SAFETY: calls forward the original System pointers and layouts unchanged;
// counting uses only the static atomic flag and counter.
unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if TRACK.load(Ordering::Relaxed) {
            CALLS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: the caller's valid layout is forwarded unchanged to System.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: the pointer and layout describe the original System allocation.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if TRACK.load(Ordering::Relaxed) {
            CALLS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: the original System pointer, layout and new size are forwarded unchanged.
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOC: Alloc = Alloc;
#[test]
fn exact_choices_counts_and_allocation_free_parallel_layers() {
    python_exhaustive_small_domains();
    collapsed_axes_and_mixed_advancement();
    for workers in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .unwrap();
        pool.install(|| {
            for seed in 0..4 {
                let families: Vec<_> = (0..32)
                    .map(|j| {
                        vec![
                            vec![(j + seed) % 7, (j * 3 + seed) % 5],
                            vec![(j + 3) % 8, (j + seed + 2) % 9],
                            vec![9, 0],
                            vec![0, 11],
                            vec![999, 999],
                        ]
                    })
                    .collect();
                let maxima = if seed % 2 == 0 {
                    [259, 271]
                } else {
                    [271, 259]
                };
                let mut a = AllocationSource::new(&families, 2)
                    .unwrap()
                    .surface(&maxima)
                    .unwrap();
                let mut b = AllocationSource::new(&families, 2)
                    .unwrap()
                    .surface(&maxima)
                    .unwrap();
                let mut scratch = b.parallel_workspace();
                b.advance_build_parallel(1, &mut scratch);
                b.reset_build();
                a.advance_build(32);
                CALLS.store(0, Ordering::Relaxed);
                TRACK.store(true, Ordering::Relaxed);
                b.advance_build_parallel(0, &mut scratch);
                b.advance_build_parallel(1, &mut scratch);
                b.advance_build_parallel(7, &mut scratch);
                b.advance_build_parallel(24, &mut scratch);
                TRACK.store(false, Ordering::Relaxed);
                assert_eq!(CALLS.load(Ordering::Relaxed), 0);
                assert_eq!(a.transitions(), b.transitions());
                let (mut x, mut y) = (vec![0; 32], vec![0; 32]);
                for i in 0..260 {
                    let c = [i, (i * 17) % (maxima[1] + 1)];
                    assert_eq!(a.query(&c, &mut x), b.query(&c, &mut y));
                    assert_eq!(x, y);
                }
                let mut a = AllocationSource::new(&families, 2)
                    .unwrap()
                    .count_surface(&maxima)
                    .unwrap();
                let mut b = AllocationSource::new(&families, 2)
                    .unwrap()
                    .count_surface(&maxima)
                    .unwrap();
                let mut scratch = b.parallel_workspace();
                b.advance_build_parallel(1, &mut scratch);
                b.reset_build();
                a.advance_build(32);
                CALLS.store(0, Ordering::Relaxed);
                TRACK.store(true, Ordering::Relaxed);
                b.advance_build_parallel(0, &mut scratch);
                b.advance_build_parallel(1, &mut scratch);
                b.advance_build_parallel(7, &mut scratch);
                b.advance_build_parallel(24, &mut scratch);
                TRACK.store(false, Ordering::Relaxed);
                assert_eq!(CALLS.load(Ordering::Relaxed), 0);
                assert_eq!(a.transitions(), b.transitions());
                for i in 0..260 {
                    let c = [i, (i * 17) % (maxima[1] + 1)];
                    assert_eq!(a.query(&c, &mut x), b.query(&c, &mut y));
                    assert_eq!(x, y);
                }
            }
        });
    }
}

fn python_exhaustive_small_domains() {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "data/generate_allocation_parallel_oracle.json"
    ))
    .unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    pool.install(|| {
        for case in cases.as_array().unwrap() {
            let families: Vec<Vec<Vec<u32>>> =
                serde_json::from_value(case["families"].clone()).unwrap();
            let mut budget = AllocationSource::new(&families, 2)
                .unwrap()
                .surface(&[9, 9])
                .unwrap();
            let mut count = AllocationSource::new(&families, 2)
                .unwrap()
                .count_surface(&[9, 9])
                .unwrap();
            let mut b = budget.parallel_workspace();
            let mut c = count.parallel_workspace();
            budget.advance_build_parallel(5, &mut b);
            count.advance_build_parallel(5, &mut c);
            let mut choices = vec![0; 5];
            for row in case["answers"].as_array().unwrap() {
                let cap = [
                    row[0].as_u64().unwrap() as u32,
                    row[1].as_u64().unwrap() as u32,
                ];
                let expected = row[2].as_u64().unwrap() as u32;
                for use_count in [false, true] {
                    let answer = if use_count {
                        count.query(&cap, &mut choices).unwrap()
                    } else {
                        budget.query(&cap, &mut choices).unwrap()
                    };
                    assert_eq!(answer, expected);
                    let mut load = [0u32; 2];
                    let mut selected = 0;
                    for (family, &choice) in families.iter().zip(&choices) {
                        if choice != u32::MAX {
                            let option = &family[choice as usize];
                            selected += 1;
                            for d in 0..2 {
                                load[d] += option[d];
                            }
                        }
                    }
                    assert_eq!(selected, expected);
                    assert!(load[0] <= cap[0] && load[1] <= cap[1]);
                }
            }
        }
    });
}

// Collapsed axes exercise singleton tiles, zero cardinality limits, and no jobs.
fn collapsed_axes_and_mixed_advancement() {
    for families in [
        vec![],
        vec![vec![vec![0, 0]]; 3],
        vec![vec![vec![2, 3]]; 3],
        vec![vec![vec![0, 0], vec![3, 0]]; 3],
    ] {
        for maxima in [[0, 0], [2, 9], [9, 2]] {
            let mut serial = AllocationSource::new(&families, 2)
                .unwrap()
                .surface(&maxima)
                .unwrap();
            let mut mixed = AllocationSource::new(&families, 2)
                .unwrap()
                .surface(&maxima)
                .unwrap();
            let mut serial_count = AllocationSource::new(&families, 2)
                .unwrap()
                .count_surface(&maxima)
                .unwrap();
            let mut mixed_count = AllocationSource::new(&families, 2)
                .unwrap()
                .count_surface(&maxima)
                .unwrap();
            let mut scratch = mixed.parallel_workspace();
            let mut count_scratch = mixed_count.parallel_workspace();
            assert_eq!(scratch.workspace_bytes(), mixed.parallel_workspace_bytes());
            assert_eq!(
                count_scratch.workspace_bytes(),
                mixed_count.parallel_workspace_bytes()
            );
            serial.advance_build(usize::MAX);
            serial_count.advance_build(usize::MAX);
            mixed.advance_build(1);
            mixed_count.advance_build(1);
            mixed.advance_build_parallel(1, &mut scratch);
            mixed_count.advance_build_parallel(1, &mut count_scratch);
            mixed.advance_build(usize::MAX);
            mixed_count.advance_build(usize::MAX);
            assert!(mixed.advance_build_parallel(usize::MAX, &mut scratch));
            assert!(mixed_count.advance_build_parallel(usize::MAX, &mut count_scratch));
            assert_eq!(serial.transitions(), mixed.transitions());
            assert_eq!(serial_count.transitions(), mixed_count.transitions());
            let mut a = vec![0; families.len()];
            let mut b = a.clone();
            for x in 0..=maxima[0] {
                for y in 0..=maxima[1] {
                    let cap = [x, y];
                    assert_eq!(serial.query(&cap, &mut a), mixed.query(&cap, &mut b));
                    assert_eq!(a, b);
                    assert_eq!(
                        serial_count.query(&cap, &mut a),
                        mixed_count.query(&cap, &mut b)
                    );
                    assert_eq!(a, b);
                }
            }
        }
    }
}
