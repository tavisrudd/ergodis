//! Repeated queries on the bounded triangle span fixture.
use ergodis::{GeneratedSpanTable, Matrix};
use std::hint::black_box;

fn fixture() -> (GeneratedSpanTable, Matrix) {
    let generator = Matrix::new::<2>(2, 3, vec![1, 0, 1, 0, 1, 1]).unwrap();
    let table = GeneratedSpanTable::build::<2>(&generator).unwrap();
    assert_eq!(table.generated_span_count(), 5);
    (table, Matrix::new::<2>(2, 2, vec![1, 0, 0, 1]).unwrap())
}

fn repeats() -> usize {
    std::env::var("ERGODIS_SPAN_REPEATS")
        .unwrap_or_else(|_| "1000".to_owned())
        .parse()
        .unwrap()
}

#[test]
#[ignore = "instruction-counter driver"]
fn query() {
    let (table, target) = fixture();
    for _ in 0..repeats() {
        black_box(table.query::<2>(black_box(&target)).unwrap().unwrap());
    }
    let answer = table.query::<2>(&target).unwrap().unwrap();
    assert_eq!(answer.cost, 2);
    println!("READOUT {} {:?}", answer.cost, answer.support);
}

#[test]
#[ignore = "instruction-counter driver"]
fn canonical_query() {
    let (table, target) = fixture();
    let image = table.canonical_target_image::<2>(&target).unwrap();
    for _ in 0..repeats() {
        black_box(
            table
                .query_canonical_target_image::<2>(black_box(&image))
                .unwrap()
                .unwrap(),
        );
    }
    let answer = table
        .query_canonical_target_image::<2>(&image)
        .unwrap()
        .unwrap();
    assert_eq!(answer.cost, 2);
    println!("READOUT {} {:?}", answer.cost, answer.support);
}
