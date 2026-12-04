//! The parallel allocation-surface kernel agrees with the serial one at every
//! advancement split, on generated source shapes.
//!
//! `allocation_parallel_contract.rs` already compares the two kernels at mixed
//! budgets for one fixed shape whose `maxima = [259, 271]` straddles the
//! 8,192-cell tile boundary mid-row. What a generator adds is shape diversity
//! that fixed cases cannot reach: cell counts below one tile, rows wider than a
//! tile, row widths that divide the tile exactly, and a collapsed first axis
//! combined with a very wide second one.
//!
//! `previous` and `choices` are private to the surface, so equality of the two
//! kernels' state is observed through the public surface instead: the completed
//! job count and transition total after every split, and, once both are built,
//! the optimum and the full per-family choice vector at every capacity.

use ergodis::allocation_surface::AllocationSource;
use proptest::prelude::*;
use std::sync::OnceLock;

/// Worst-case product of cells and families a generated case may carry, so that
/// a wide surface is paired with few families and the case stays fast.
const WORK: usize = 100_000;

fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap()
    })
}

/// Resource maxima across the four interesting regimes of the tile geometry.
fn maxima() -> impl Strategy<Value = [u32; 2]> {
    prop_oneof![
        // Well under one tile, including the degenerate single-cell surface.
        4 => (0u32..=24, 0u32..=24).prop_map(|(a, b)| [a, b]),
        // Row width an exact divisor or multiple of the 8192-cell tile.
        3 => (0u32..=3, prop::sample::select(vec![0u32, 1, 3, 7, 63, 1023, 8191]))
            .prop_map(|(a, b)| [a, b]),
        // Row width that straddles the tile boundary mid-row.
        3 => (0u32..=2, 5000u32..=9000).prop_map(|(a, b)| [a, b]),
        // Collapsed first axis against a very wide second one.
        2 => prop::sample::select(vec![8190u32, 8191, 8192, 9000, 16383]).prop_map(|b| [0, b]),
    ]
}

/// One family: one to eight options over two resources.
fn family() -> impl Strategy<Value = Vec<Vec<u32>>> {
    proptest::collection::vec((0u32..=10, 0u32..=10).prop_map(|(x, y)| vec![x, y]), 1..=8)
}

/// A source and its maxima, with the family count scaled down as the surface
/// grows so that every generated case costs about the same.
fn source() -> impl Strategy<Value = (Vec<Vec<Vec<u32>>>, [u32; 2])> {
    maxima().prop_flat_map(|maxima| {
        let cells = (maxima[0] as usize + 1) * (maxima[1] as usize + 1);
        let families = (WORK / cells).clamp(1, 32);
        (
            proptest::collection::vec(family(), 1..=families),
            Just(maxima),
        )
    })
}

/// An advancement schedule: small per-call layer budgets, zeros included.
fn budgets() -> impl Strategy<Value = Vec<usize>> {
    proptest::collection::vec(0usize..=5, 1..=10)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// Advancing the same source serially and in parallel by the same schedule
    /// leaves the same completed job count and transition total at every split,
    /// and the same optimum and choice vector at every capacity once built.
    /// Both the budget surface and the count surface are checked.
    #[test]
    fn parallel_and_serial_surfaces_are_identical_at_every_split(
        (families, maxima) in source(),
        budgets in budgets(),
    ) {
        let outcome = pool().install(|| -> Result<(), TestCaseError> {
            let mut serial = AllocationSource::new(&families, 2).unwrap().surface(&maxima).unwrap();
            let mut parallel = AllocationSource::new(&families, 2).unwrap().surface(&maxima).unwrap();
            let mut scratch = parallel.parallel_workspace();
            prop_assert_eq!(scratch.workspace_bytes(), parallel.parallel_workspace_bytes());
            for budget in &budgets {
                serial.advance_build(*budget);
                parallel.advance_build_parallel(*budget, &mut scratch);
                prop_assert_eq!(serial.completed_jobs(), parallel.completed_jobs());
                prop_assert_eq!(serial.transitions(), parallel.transitions());
            }
            prop_assert!(serial.advance_build(usize::MAX));
            prop_assert!(parallel.advance_build_parallel(usize::MAX, &mut scratch));
            prop_assert_eq!(serial.transitions(), parallel.transitions());

            let mut counting = AllocationSource::new(&families, 2)
                .unwrap()
                .count_surface(&maxima)
                .unwrap();
            let mut counting_parallel = AllocationSource::new(&families, 2)
                .unwrap()
                .count_surface(&maxima)
                .unwrap();
            let mut count_scratch = counting_parallel.parallel_workspace();
            for budget in &budgets {
                counting.advance_build(*budget);
                counting_parallel.advance_build_parallel(*budget, &mut count_scratch);
                prop_assert_eq!(counting.completed_jobs(), counting_parallel.completed_jobs());
                prop_assert_eq!(counting.transitions(), counting_parallel.transitions());
            }
            prop_assert!(counting.advance_build(usize::MAX));
            prop_assert!(counting_parallel.advance_build_parallel(usize::MAX, &mut count_scratch));
            prop_assert_eq!(counting.transitions(), counting_parallel.transitions());

            let mut left = vec![0u32; families.len()];
            let mut right = vec![0u32; families.len()];
            for x in 0..=maxima[0] {
                for y in 0..=maxima[1] {
                    let capacity = [x, y];
                    prop_assert_eq!(
                        serial.query(&capacity, &mut left),
                        parallel.query(&capacity, &mut right)
                    );
                    prop_assert_eq!(&left, &right);
                    prop_assert_eq!(
                        counting.query(&capacity, &mut left),
                        counting_parallel.query(&capacity, &mut right)
                    );
                    prop_assert_eq!(&left, &right);
                }
            }
            Ok(())
        });
        outcome?;
    }
}
