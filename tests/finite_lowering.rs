use ergodis::finite_lowering::{synthesize, Outcome};
use ergodis_verify::finite_lowering::{
    verify, verify_obstruction, Certificate, Error, Model, Obstruction,
};

#[test]
fn synthesis_is_complete_on_all_three_state_binary_event_models() {
    let mut checked_models = 0;
    for bits in 1u32..7 {
        let lowering: Vec<_> = (0..3).map(|i| (bits >> i) & 1).collect();
        for mut code in 0u32..729 {
            let mut steps = Vec::new();
            for _ in 0..6 {
                steps.push(code % 3);
                code /= 3;
            }
            let model = Model::new(2, 2, lowering.clone(), steps.clone()).unwrap();
            let solutions: Vec<_> = (0u32..16)
                .filter(|candidate| {
                    (0..3).all(|source| {
                        (0..2).all(|event| {
                            let cell = lowering[source] * 2 + event as u32;
                            ((candidate >> cell) & 1)
                                == lowering[steps[source * 2 + event] as usize]
                        })
                    })
                })
                .collect();
            match synthesize(&model).unwrap() {
                Outcome::Square {
                    certificate,
                    checked,
                    refinements,
                } => {
                    assert_eq!(solutions.len(), 1);
                    assert_eq!(checked.checked_cells(), 6);
                    assert!(refinements.len() <= 4);
                    verify(&model, &certificate).unwrap();
                    for cell in 0..4 {
                        let mut forged = certificate.clone();
                        forged.summary_steps[cell] ^= 1;
                        assert!(matches!(verify(&model, &forged), Err(Error::Mismatch(_))));
                    }
                }
                Outcome::Impossible {
                    obstruction,
                    refinements,
                } => {
                    assert!(solutions.is_empty());
                    assert!(refinements.len() <= 4);
                    verify_obstruction(&model, &obstruction).unwrap();
                    let mut forged = obstruction.clone();
                    forged.right = forged.left;
                    assert_eq!(verify_obstruction(&model, &forged), Err(Error::Obstruction));
                }
            }
            checked_models += 1;
        }
    }
    assert_eq!(checked_models, 4374);
}

#[test]
fn malformed_models_and_unbound_claims_are_rejected() {
    assert!(Model::new(0, 1, vec![0], vec![]).is_err());
    assert!(Model::new(1, 2, vec![0], vec![0]).is_err());
    assert!(Model::new(1, 1, vec![0], vec![1]).is_err());
    assert!(Model::new(1, 1, vec![1], vec![0]).is_err());
    let model = Model::new(1, 1, vec![0], vec![0]).unwrap();
    let certificate = Certificate {
        schema: 1,
        model_id: model.id(),
        summary_steps: vec![0],
    };
    let checked = verify(&model, &certificate).unwrap();
    assert_eq!(checked.model_id(), model.id());
    assert_eq!(
        checked.certificate_id(),
        verify(&model, &certificate).unwrap().certificate_id()
    );
    let mut bad = certificate.clone();
    bad.model_id[0] ^= 1;
    assert!(matches!(verify(&model, &bad), Err(Error::Binding)));
    bad = certificate.clone();
    bad.summary_steps.push(0);
    assert!(matches!(verify(&model, &bad), Err(Error::Candidate)));
    bad = certificate.clone();
    bad.summary_steps[0] = 1;
    assert!(matches!(verify(&model, &bad), Err(Error::Candidate)));
    let obstruction = Obstruction {
        schema: 1,
        model_id: model.id(),
        left: 0,
        right: 1,
        event: 0,
    };
    assert_eq!(
        verify_obstruction(&model, &obstruction),
        Err(Error::Obstruction)
    );
    assert_eq!(model.step(0, 1), None);
}
