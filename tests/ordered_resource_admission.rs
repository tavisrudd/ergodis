//! Fixed-count replay of the existing witnessed 8 by 8 composition workload.
use ergodis::{
    CappedAdditiveMonoid, ParetoWitness, WitnessedParetoFront, WitnessedParetoWorkspace,
};
use std::hint::black_box;

#[test]
#[ignore = "instruction-counter driver"]
fn witnessed_compose_8x8() {
    let monoid = CappedAdditiveMonoid::new([1; 16]).unwrap();
    let front = WitnessedParetoFront::new(
        &monoid,
        (0..8).map(|bit| ParetoWitness {
            resource: 1 << bit,
            witness: bit,
        }),
    )
    .unwrap();
    let mut workspace = WitnessedParetoWorkspace::with_capacity(64);
    let repeats: usize = std::env::var("ERGODIS_PARETO_REPEATS")
        .unwrap_or_else(|_| "1000".to_owned())
        .parse()
        .unwrap();
    for _ in 0..repeats {
        black_box(
            workspace
                .compose(
                    &monoid,
                    black_box(&front),
                    black_box(&front),
                    |left, right| Ok::<_, ()>(left * 8 + right),
                )
                .unwrap(),
        );
    }
    let result = workspace
        .compose(&monoid, &front, &front, |left, right| {
            Ok::<_, ()>(left * 8 + right)
        })
        .unwrap();
    assert_eq!(result.len(), 8);
    assert!(result
        .iter()
        .enumerate()
        .all(|(bit, entry)| { entry.resource == 1 << bit && entry.witness == bit as u32 * 9 }));
    println!("READOUT {result:?}");
}
