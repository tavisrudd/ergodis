use super::*;
#[test]
fn flat_and_nested_sources_have_identical_minima() {
    for d in 1..=16 {
        for n in 0..12 {
            let families: Vec<Vec<Vec<u32>>> = (0..n)
                .map(|i| {
                    (0..1 + i % 3)
                        .map(|j| (0..d).map(|r| ((7 * i + 3 * j + r) % 11) as u32).collect())
                        .collect()
                })
                .collect();
            let mut offsets = vec![0];
            let mut loads = Vec::new();
            for f in &families {
                for o in f {
                    loads.extend(o);
                }
                offsets.push((loads.len() / d) as u32);
            }
            let nested = AllocationSource::new(&families, d).unwrap();
            let flat = AllocationSource::from_flat(&offsets, &loads, d).unwrap();
            let mut a = vec![0; n];
            let mut b = vec![0; n];
            assert_eq!(
                nested.independent_minimum(&mut a),
                flat.independent_minimum(&mut b)
            );
            assert_eq!(a, b);
            assert_eq!(nested.varying, flat.varying);
            assert_eq!(nested.uniform, flat.uniform);
        }
    }
}
#[test]
fn malformed_flat_sources_are_rejected() {
    for (offsets, loads, d) in [
        (vec![], vec![], 1),
        (vec![1], vec![0], 1),
        (vec![0, 0], vec![], 1),
        (vec![0, 2, 1], vec![0], 1),
        (vec![0, 1], vec![], 1),
        (vec![0, 256], vec![0; 256], 1),
        (vec![0], vec![], 0),
        (vec![0, 1], vec![0; 17], 17),
    ] {
        assert!(AllocationSource::from_flat(&offsets, &loads, d).is_err());
    }
}
