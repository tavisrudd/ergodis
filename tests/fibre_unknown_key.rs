use ergodis::fibre::{compile_dense_fibres, DenseFibreBounds};

#[test]
fn unknown_top_key_returns_none_without_changing_valid_fibres() {
    let index = compile_dense_fibres(
        &[0],
        2,
        DenseFibreBounds {
            max_keys: 2,
            max_members: 1,
        },
    )
    .unwrap();
    assert!(index.fibre(u32::MAX).is_none());
    assert!(index.representative(u32::MAX).is_none());
    assert!(index.fibre(2).is_none());
    assert_eq!(index.fibre(0).unwrap().members(), &[0]);
    assert!(index.fibre(1).unwrap().members().is_empty());
    assert!(index.representative(1).is_none());
}
