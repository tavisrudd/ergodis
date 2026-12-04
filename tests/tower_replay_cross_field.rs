use ergodis::composition::{CompositionError, CompositionTower, CostTable, TowerLevel};
use ergodis::matrix::{Matrix, MatrixError};

#[test]
fn streamed_replay_refuses_a_target_over_another_field() {
    let binary = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    let base = CostTable::from_entries::<2>(1, 1, [(binary.clone(), 1)]).unwrap();
    let tower = CompositionTower::compile::<2>(
        &base,
        &base,
        &[TowerLevel {
            outer_blocks: vec![binary].into_boxed_slice(),
            target_block: 0,
        }],
    )
    .unwrap();
    let ternary = Matrix::new::<3>(1, 1, vec![1]).unwrap();
    assert!(matches!(
        tower.answer_target::<2>(&ternary, 2),
        Err(CompositionError::Matrix(MatrixError::FieldMismatch))
    ));
    let mut visits = 0;
    let replay = tower.replay_target_witness::<2>(&ternary, 2, |_| visits += 1);
    assert!(
        matches!(
            replay,
            Err(CompositionError::Matrix(MatrixError::FieldMismatch))
        ),
        "streamed replay must apply the same field binding as expanded answers: {replay:?}"
    );
    assert_eq!(visits, 0);
    assert!(matches!(
        tower.replay_ordinary_witness::<2>(&ternary, 2, |_| visits += 1),
        Err(CompositionError::Matrix(MatrixError::FieldMismatch))
    ));
    assert_eq!(visits, 0);
}
