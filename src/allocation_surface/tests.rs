use super::*;
#[test]
fn allocation_free_and_exact() {
    let families = vec![vec![vec![2, 0, 1], vec![0, 1, 1]]; 5];
    let source = AllocationSource::new(&families, 3).unwrap();
    let mut surface = source.surface(&[6, 6, 5]).unwrap();
    let mut choices = vec![0; 5];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..4 {
            surface.build();
            assert_eq!(surface.query(&[2, 1, 2], &mut choices), Ok(2));
            assert_eq!(surface.source.independent_minimum(&mut choices), Ok(10));
            let transitions = surface.transitions();
            surface.reset_build();
            assert_eq!(
                surface.query(&[2, 1, 2], &mut choices),
                Err(SurfaceError::NotBuilt)
            );
            assert!(!surface.advance_build(0));
            for job in 1..=5 {
                assert_eq!(surface.advance_build(1), job == 5);
                assert_eq!(surface.completed_jobs(), job);
            }
            assert_eq!(surface.transitions(), transitions);
            assert_eq!(surface.query(&[2, 1, 2], &mut choices), Ok(2));
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}
#[test]
fn source_and_workspace_limits() {
    let source = AllocationSource::new(&[vec![vec![1, 0, 0], vec![0, 1, 1]]], 3).unwrap();
    assert!(matches!(
        source.surface(&[3; 3]),
        Err(SurfaceError::Unsupported)
    ));
    let source = AllocationSource::new(&[vec![vec![1, 0], vec![0, 1]]], 2).unwrap();
    assert!(matches!(
        source.surface(&[u32::MAX; 2]),
        Err(SurfaceError::WorkspaceLimit)
    ));
    let source = AllocationSource::new(&[vec![vec![1, 0], vec![0, 1]]], 2).unwrap();
    let surface = source.surface(&[3; 2]).unwrap();
    assert_eq!(
        surface.query(&[1; 2], &mut [0]),
        Err(SurfaceError::NotBuilt)
    );
}
#[test]
fn generated_oracle_and_parallel_witnesses() {
    fn check(seed: u32) {
        let mut state = seed;
        let mut random = |n: u32| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state % n
        };
        for trial in 0..20 {
            let q = random(3);
            let n = 1 + random(5) as usize;
            let perm = if trial % 2 == 0 { [0, 1, 2] } else { [2, 0, 1] };
            let map = |a: [u32; 3]| perm.map(|r| a[r]).to_vec();
            let families: Vec<Vec<Vec<u32>>> = (0..n)
                .map(|_| {
                    (0..1 + random(3))
                        .map(|_| map([random(4), random(4), q]))
                        .collect()
                })
                .collect();
            let source = AllocationSource::new(&families, 3).unwrap();
            let mut choices = vec![0; n];
            let expected: u64 = families
                .iter()
                .map(|f| {
                    f.iter()
                        .map(|o| o.iter().map(|&x| u64::from(x)).sum::<u64>())
                        .min()
                        .unwrap()
                })
                .sum();
            assert_eq!(source.independent_minimum(&mut choices), Ok(expected));
            let mut surface = source.surface(&map([6, 6, 8])).unwrap();
            surface.build();
            for x in 0..=6 {
                for y in 0..=6 {
                    let cap = map([x, y, random(9)]);
                    let answer = surface.query(&cap, &mut choices).unwrap();
                    let mut best = 0;
                    let combinations: usize = families.iter().map(|f| f.len() + 1).product();
                    for mut code in 0..combinations {
                        let mut count = 0;
                        let mut loads = [0; 3];
                        for f in &families {
                            let k = code % (f.len() + 1);
                            code /= f.len() + 1;
                            if k > 0 {
                                count += 1;
                                for r in 0..3 {
                                    loads[r] += f[k - 1][r];
                                }
                            }
                        }
                        if loads.iter().zip(&cap).all(|(l, c)| l <= c) {
                            best = best.max(count);
                        }
                    }
                    assert_eq!(answer, best);
                    let mut loads = [0; 3];
                    let mut count = 0;
                    for (j, &choice) in choices.iter().enumerate() {
                        if choice != u32::MAX {
                            count += 1;
                            for (r, l) in loads.iter_mut().enumerate() {
                                *l += families[j][choice as usize][r];
                            }
                        }
                    }
                    assert_eq!(count, answer);
                    assert!(loads.iter().zip(&cap).all(|(l, c)| l <= c));
                }
            }
        }
    }
    check(91387);
    std::thread::scope(|scope| {
        for seed in [91387, 7, 47, 99] {
            scope.spawn(move || check(seed));
        }
    });
}
