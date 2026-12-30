use super::*;
#[test]
fn generated_surface_parity_and_witnesses() {
    let mut seed = 731u32;
    for n in 0..8 {
        for variant in 0..16 {
            let f: Vec<Vec<Vec<u32>>> = (0..n)
                .map(|_| {
                    (0..3)
                        .map(|_| {
                            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                            vec![seed % 5, (seed >> 8) % 5, variant % 3]
                        })
                        .collect()
                })
                .collect();
            let maxima = [7, 9, 8];
            let mut a = AllocationSource::new(&f, 3)
                .unwrap()
                .surface(&maxima)
                .unwrap();
            let mut b = AllocationSource::new(&f, 3)
                .unwrap()
                .count_surface(&maxima)
                .unwrap();
            a.build();
            while !b.advance_build(1) {}
            assert_eq!(b.transitions(), b.shape().updates);
            let mut wa = vec![0; n];
            let mut wb = vec![0; n];
            for x in 0..=7 {
                for y in 0..=9 {
                    for z in [0, 2, 8] {
                        let cap = [x, y, z];
                        let count = a.query(&cap, &mut wa).unwrap();
                        assert_eq!(count, b.query(&cap, &mut wb).unwrap());
                        let mut loads = [0u64; 3];
                        let mut selected = 0;
                        for (i, &o) in wb.iter().enumerate() {
                            if o != u32::MAX {
                                selected += 1;
                                for (r, v) in loads.iter_mut().enumerate() {
                                    *v += u64::from(f[i][o as usize][r]);
                                }
                            }
                        }
                        assert_eq!(selected, count);
                        assert!(loads.iter().zip(cap).all(|(&l, c)| l <= u64::from(c)));
                    }
                }
            }
            b.reset_build();
            b.advance_build(n);
            assert_eq!(b.query(&maxima, &mut wb), a.query(&maxima, &mut wa));
        }
    }
}
#[test]
fn zero_uniform_and_maximum_load_axes() {
    for f in [
        vec![],
        vec![vec![vec![0, 0]]; 4],
        vec![vec![vec![1, 1]]; 4],
        vec![vec![vec![u32::MAX, 0]], vec![vec![0, 0]]],
    ] {
        let maxima = [u32::MAX, 0];
        let mut s = AllocationSource::new(&f, 2)
            .unwrap()
            .count_surface(&maxima)
            .unwrap();
        s.advance_build(f.len());
        let mut w = vec![0; f.len()];
        let expected = if f.first().is_some_and(|g| g[0][1] == 1) {
            0
        } else {
            f.len() as u32
        };
        assert_eq!(s.query(&maxima, &mut w).unwrap(), expected);
        assert!(s.query(&[0, 1], &mut w).is_err());
    }
}
#[test]
fn both_varying_axis_orientations() {
    let f = vec![
        vec![vec![0, 3, 1], vec![2, 0, 1]],
        vec![vec![1, 2, 1], vec![3, 1, 1]],
        vec![vec![2, 2, 1]],
    ];
    for maxima in [[3, 8, 3], [8, 3, 3]] {
        let mut a = AllocationSource::new(&f, 3)
            .unwrap()
            .surface(&maxima)
            .unwrap();
        a.build();
        let mut b = AllocationSource::new(&f, 3)
            .unwrap()
            .count_surface(&maxima)
            .unwrap();
        b.advance_build(3);
        for x in 0..=maxima[0] {
            for y in 0..=maxima[1] {
                for k in 0..=3 {
                    let c = [x, y, k];
                    let mut wa = [0; 3];
                    let mut wb = [0; 3];
                    assert_eq!(a.query(&c, &mut wa), b.query(&c, &mut wb));
                    let mut loads = [0; 3];
                    for (i, &o) in wb.iter().enumerate() {
                        if o != u32::MAX {
                            for (r, v) in loads.iter_mut().enumerate() {
                                *v += f[i][o as usize][r];
                            }
                        }
                    }
                    assert!(loads.iter().zip(c).all(|(&x, c)| x <= c));
                }
            }
        }
    }
}
#[test]
fn the_most_families_at_the_largest_cost() {
    // Two jobs at most, by the last resource. Only the last job costs nothing
    // on the second, so it fits beside one other.
    let mut families = vec![vec![vec![0, u32::MAX, 1]]; 65_535];
    families[65_534] = vec![vec![1, 0, 1]];
    let mut surface = AllocationSource::new(&families, 3)
        .unwrap()
        .count_surface(&[1, u32::MAX, 2])
        .unwrap();
    surface.advance_build(65_535);
    let mut choices = vec![0; 65_535];
    for (capacity, count) in [
        ([1, u32::MAX, 2], 2),
        ([0, u32::MAX, 2], 1),
        ([1, u32::MAX - 1, 2], 1),
        ([0, u32::MAX - 1, 2], 0),
    ] {
        assert_eq!(surface.query(&capacity, &mut choices), Ok(count));
        let chosen = choices.iter().filter(|&&choice| choice == 0).count();
        assert_eq!(chosen, count as usize);
    }
}
