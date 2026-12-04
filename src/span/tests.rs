use super::*;

#[test]
fn collision_index_replays_full_keys_inside_one_hash_bucket() {
    let values = [b"alpha".as_slice(), b"beta".as_slice(), b"gamma".as_slice()];
    let mut index = CollisionIndex::default();
    for id in 0..values.len() as u32 {
        index.insert(7, id);
    }
    for (expected, value) in values.iter().enumerate() {
        assert_eq!(
            index.lookup(7, |id| values[id as usize] == *value),
            Some(expected as u32)
        );
    }
    assert_eq!(index.lookup(7, |id| values[id as usize] == b"delta"), None);
}

#[test]
fn generated_spans_match_triangle_gauge() {
    let generator = Matrix::new::<2>(2, 3, vec![1, 0, 1, 0, 1, 1]).unwrap();
    let table = GeneratedSpanTable::build::<2>(&generator).unwrap();
    assert_eq!(table.generated_span_count(), 5);
    let one = Matrix::new::<2>(2, 1, vec![1, 1]).unwrap();
    let full = Matrix::new::<2>(2, 2, vec![1, 0, 0, 1]).unwrap();
    assert_eq!(table.query::<2>(&one).unwrap().unwrap().cost, 1);
    assert_eq!(table.query::<2>(&full).unwrap().unwrap().cost, 2);
}

#[test]
fn bounded_span_compilation_fails_before_each_resource_can_grow() {
    let generator = Matrix::new::<2>(2, 3, vec![1, 0, 1, 0, 1, 1]).unwrap();

    let mut limits = DEFAULT_SPAN_BUILD_LIMITS;
    limits.max_projective_columns = 2;
    assert!(matches!(
        GeneratedSpanTable::build_bounded::<2>(&generator, limits),
        Err(SpanError::ResourceLimit(SpanResource::ProjectiveColumns))
    ));

    let mut limits = DEFAULT_SPAN_BUILD_LIMITS;
    limits.max_states = 4;
    assert!(matches!(
        GeneratedSpanTable::build_bounded::<2>(&generator, limits),
        Err(SpanError::ResourceLimit(SpanResource::States))
    ));

    let mut limits = DEFAULT_SPAN_BUILD_LIMITS;
    limits.max_transitions = 1;
    assert!(matches!(
        GeneratedSpanTable::build_bounded::<2>(&generator, limits),
        Err(SpanError::ResourceLimit(SpanResource::Transitions))
    ));

    let mut limits = DEFAULT_SPAN_BUILD_LIMITS;
    limits.max_matrix_payload_bytes = 3;
    assert!(matches!(
        GeneratedSpanTable::build_bounded::<2>(&generator, limits),
        Err(SpanError::ResourceLimit(SpanResource::BasisBytes))
    ));

    let mut limits = DEFAULT_SPAN_BUILD_LIMITS;
    limits.max_states = 0;
    assert!(matches!(
        GeneratedSpanTable::build_bounded::<2>(&generator, limits),
        Err(SpanError::InvalidLimits)
    ));
}

#[test]
fn matrix_payload_limit_counts_each_unique_payload_once() {
    let generator = Matrix::new::<2>(1, 2, vec![1, 1]).unwrap();
    let mut limits = DEFAULT_SPAN_BUILD_LIMITS;
    limits.max_matrix_payload_bytes = 2;
    let table = GeneratedSpanTable::build_bounded::<2>(&generator, limits).unwrap();
    assert_eq!(table.generated_span_count(), 2);

    limits.max_matrix_payload_bytes = 1;
    assert!(matches!(
        GeneratedSpanTable::build_bounded::<2>(&generator, limits),
        Err(SpanError::ResourceLimit(SpanResource::BasisBytes))
    ));
}

#[test]
fn canonical_target_images_are_reusable_across_presentations() {
    let generator = Matrix::new::<2>(2, 3, vec![1, 0, 1, 0, 1, 1]).unwrap();
    let table = GeneratedSpanTable::build::<2>(&generator).unwrap();
    let one_column = Matrix::new::<2>(2, 1, vec![1, 1]).unwrap();
    let repeated_column = Matrix::new::<2>(2, 2, vec![1, 1, 1, 1]).unwrap();
    let one_image = table.canonical_target_image::<2>(&one_column).unwrap();
    let repeated_image = table.canonical_target_image::<2>(&repeated_column).unwrap();
    assert_eq!(one_image, repeated_image);
    let answer = table
        .query_canonical_target_image::<2>(&one_image)
        .unwrap()
        .unwrap();
    assert_eq!(answer.cost, 1);
    assert!(matches!(
        table.query_canonical_target_image::<3>(&one_image),
        Err(SpanError::ImageField {
            expected: 3,
            actual: 2
        })
    ));
}

#[test]
fn projective_duplicate_restores_original_coordinate() {
    let generator = Matrix::new::<3>(2, 3, vec![2, 1, 0, 0, 0, 2]).unwrap();
    let table = GeneratedSpanTable::build::<3>(&generator).unwrap();
    let target = Matrix::new::<3>(2, 1, vec![1, 0]).unwrap();
    let answer = table.query::<3>(&target).unwrap().unwrap();
    assert_eq!(answer.cost, 1);
    assert_eq!(&*answer.support, &[0]);
}

#[test]
fn generated_span_rejects_cross_field_generator_bytes() {
    use crate::field::Gf4;

    let generator = Matrix::new_field::<Gf4>(1, 1, vec![1]).unwrap();
    assert!(matches!(
        GeneratedSpanTable::build::<2>(&generator),
        Err(SpanError::Matrix(MatrixError::FieldMismatch))
    ));
}

#[test]
#[ignore = "retained span counter control"]
fn span_counter_guard() {
    let repeats: usize = std::env::var("ERGODIS_COMPOSITION_REPEATS")
        .unwrap()
        .parse()
        .unwrap();
    for _ in 0..repeats {
        generated_spans_match_triangle_gauge();
    }
    println!("READOUT spans=5 costs=1,2");
}
