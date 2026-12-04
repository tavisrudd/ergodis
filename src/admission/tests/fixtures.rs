use super::{
    CheckBudget, CompositionProblem, CoordinateParameters, CostTable, Matrix, Origin, OriginKind,
    ReductionCandidate,
};

pub(super) fn bit(value: u8) -> Matrix {
    Matrix::new::<2>(1, 1, vec![value]).unwrap()
}

pub(super) fn origin(kind: OriginKind, parent: Option<[u8; 32]>) -> Origin {
    Origin {
        kind,
        parents: parent.into_iter().collect(),
        generator: [7; 32],
        run: [9; 32],
    }
}

pub(super) fn candidate(coordinate: u32, value: u8) -> ReductionCandidate {
    ReductionCandidate {
        parameters: CoordinateParameters { coordinate, value },
        theorem_origin: origin(OriginKind::Human, None),
        parameter_origin: origin(OriginKind::Human, None),
    }
}

pub(super) fn fixture(target: &[u8]) -> (Vec<Matrix>, CostTable, Matrix, CompositionProblem) {
    let blocks = vec![
        Matrix::new::<2>(2, 1, vec![1, 0]).unwrap(),
        Matrix::new::<2>(2, 1, vec![0, 1]).unwrap(),
    ];
    let inner = CostTable::from_entries::<2>(1, 1, [(bit(0), 0), (bit(1), 1)]).unwrap();
    let target = Matrix::new::<2>(2, 1, target.to_vec()).unwrap();
    let problem = CompositionProblem::new(blocks.clone(), &inner, target.clone()).unwrap();
    (blocks, inner, target, problem)
}

pub(super) fn budget() -> CheckBudget {
    CheckBudget {
        max_assignments: 4,
        max_cell_updates: 1_000,
    }
}
