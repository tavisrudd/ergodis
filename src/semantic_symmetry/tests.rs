use super::*;
use std::convert::Infallible;

/// Product translations on repeated coordinate blocks.
struct ProductTranslation {
    width: u32,
    height: u32,
    blocks: u32,
}

struct TableAction<const N: usize, const G: usize>([[u32; N]; G]);

impl<const N: usize, const G: usize> FinitePermutationAction for TableAction<N, G> {
    type Error = Infallible;

    fn point_count(&self) -> u32 {
        N as u32
    }

    fn generator_count(&self) -> u32 {
        G as u32
    }

    fn apply(&self, generator: u32, point: u32) -> Result<u32, Self::Error> {
        Ok(self.0[generator as usize][point as usize])
    }
}

impl FinitePermutationAction for ProductTranslation {
    type Error = Infallible;

    fn point_count(&self) -> u32 {
        self.width * self.height * self.blocks
    }

    fn generator_count(&self) -> u32 {
        2
    }

    fn apply(&self, generator: u32, point: u32) -> Result<u32, Self::Error> {
        let block_size = self.width * self.height;
        let block = point / block_size;
        let local = point % block_size;
        let x = local % self.width;
        let y = local / self.width;
        let (next_x, next_y) = match generator {
            0 => ((x + 1) % self.width, y),
            1 => (x, (y + 1) % self.height),
            _ => unreachable!(),
        };
        Ok(block * block_size + next_y * self.width + next_x)
    }
}

#[test]
fn gross_translation_shape_compiles_to_two_anchors() {
    let action = ProductTranslation {
        width: 12,
        height: 6,
        blocks: 2,
    };
    let cover = compile_nonempty_support_orbit_cover(&action).unwrap();

    assert_eq!(cover.point_count(), 144);
    assert_eq!(cover.subproblem_count(), 2);
    assert_eq!(cover.anchors(), &[0, 72]);
    assert_eq!(cover.subproblems().len(), 2);
    assert_eq!(cover.subproblem_for_point(71).unwrap().anchor(), 0);
    assert_eq!(cover.subproblem_for_point(143).unwrap().anchor(), 72);
    assert_eq!(cover.subproblem_for_point(144), None);
    verify_nonempty_support_orbit_cover(&action, &cover).unwrap();
}

#[test]
fn anchor_iteration_uses_flat_canonical_records() {
    let action = ProductTranslation {
        width: 3,
        height: 2,
        blocks: 3,
    };
    let cover = compile_nonempty_support_orbit_cover(&action).unwrap();
    let mut expected_orbit = 0;
    let mut expected_anchor = 0;
    for subproblem in cover.subproblems() {
        assert_eq!(subproblem.orbit(), expected_orbit);
        assert_eq!(subproblem.anchor(), expected_anchor);
        expected_orbit += 1;
        expected_anchor += 6;
    }
    assert_eq!(expected_orbit, 3);
}

#[test]
fn verified_binary_model_matches_direct_and_anchored_minima() {
    let action = TableAction([[1, 2, 0]]);
    let candidates = vec![
        BinarySupportCandidate::new(0b001, 7),
        BinarySupportCandidate::new(0b010, 7),
        BinarySupportCandidate::new(0b100, 7),
        BinarySupportCandidate::new(0b011, 9),
        BinarySupportCandidate::new(0b110, 9),
        BinarySupportCandidate::new(0b101, 9),
        BinarySupportCandidate::new(0b111, 11),
    ];
    let problem = ExplicitBinarySupportProblem::new(3, candidates).unwrap();
    let verified = compile_verified_explicit_binary_support(&action, problem).unwrap();

    assert_eq!(verified.cover().anchors(), &[0]);
    assert_eq!(
        verified.problem().direct_minimum(),
        Some(BinarySupportCandidate::new(0b001, 7))
    );
    let anchored = verified.anchored_minimum().unwrap();
    assert_eq!(
        anchored.candidate(),
        verified.problem().direct_minimum().unwrap()
    );
    assert_eq!(anchored.subproblem().anchor(), 0);
    verified.verify(&action).unwrap();

    let corrupted_action = TableAction([[0, 1, 2]]);
    assert!(verified.verify(&corrupted_action).is_err());
}

#[test]
fn explicit_model_rejects_empty_out_of_range_and_duplicate_supports() {
    assert_eq!(
        ExplicitBinarySupportProblem::new(2, vec![BinarySupportCandidate::new(0, 1)]).unwrap_err(),
        ExplicitBinarySupportError::EmptySupport { candidate: 0 }
    );
    assert_eq!(
        ExplicitBinarySupportProblem::new(2, vec![BinarySupportCandidate::new(0b100, 1)])
            .unwrap_err(),
        ExplicitBinarySupportError::SupportOutOfRange { candidate: 0 }
    );
    assert_eq!(
        ExplicitBinarySupportProblem::new(
            2,
            vec![
                BinarySupportCandidate::new(0b01, 1),
                BinarySupportCandidate::new(0b01, 2),
            ],
        )
        .unwrap_err(),
        ExplicitBinarySupportError::DuplicateSupport { support: 0b01 }
    );
}

#[test]
fn invariance_verifier_rejects_missing_images_and_changed_costs() {
    let swap = TableAction([[1, 0]]);
    let missing =
        ExplicitBinarySupportProblem::new(2, vec![BinarySupportCandidate::new(0b01, 1)]).unwrap();
    assert!(matches!(
        compile_verified_explicit_binary_support(&swap, missing),
        Err(ExplicitSupportSymmetryError::MissingImage {
            generator: 0,
            support: 0b01,
            image: 0b10,
        })
    ));

    let changed = ExplicitBinarySupportProblem::new(
        2,
        vec![
            BinarySupportCandidate::new(0b01, 1),
            BinarySupportCandidate::new(0b10, 2),
        ],
    )
    .unwrap();
    assert!(matches!(
        compile_verified_explicit_binary_support(&swap, changed),
        Err(ExplicitSupportSymmetryError::CostChanged {
            generator: 0,
            support: 0b01,
            cost: 1,
            image_cost: 2,
        })
    ));
}

#[test]
fn semantic_compiler_rejects_a_nonpermutation_before_domain_checks() {
    let malformed = TableAction([[0, 0]]);
    let problem =
        ExplicitBinarySupportProblem::new(2, vec![BinarySupportCandidate::new(0b01, 1)]).unwrap();
    assert!(matches!(
        compile_verified_explicit_binary_support(&malformed, problem),
        Err(ExplicitSupportSymmetryError::Orbit(
            OrbitCompileError::NotPermutation { .. }
        ))
    ));
}

#[test]
fn anchored_lp_is_deterministic_and_streamed() {
    let action = TableAction([[1, 2, 0]]);
    let problem = ExplicitBinarySupportProblem::new(
        3,
        vec![
            BinarySupportCandidate::new(0b100, 7),
            BinarySupportCandidate::new(0b001, 7),
            BinarySupportCandidate::new(0b010, 7),
            BinarySupportCandidate::new(0b111, 11),
        ],
    )
    .unwrap();
    let verified = compile_verified_explicit_binary_support(&action, problem).unwrap();
    let subproblem = verified.cover().subproblems().next().unwrap();
    let mut bytes = Vec::new();
    verified.write_anchored_lp(subproblem, &mut bytes).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let fingerprint = verified.fingerprint();
    let expected = format!(
        "\\ Ergodis explicit-support LP v1\n\\ fingerprint {:016x}{:016x}\n\\ orbit 0 anchor 0\nMinimize\n obj: 0 dummy + 7 z_0 + 7 z_1 + 7 z_2 + 11 z_3\nSubject To\n choose_one: dummy + z_0 + z_1 + z_2 + z_3 = 1\n fix_dummy: dummy = 0\n anchor_hit: dummy + z_0 + z_3 = 1\nBinary\n dummy\n z_0\n z_1\n z_2\n z_3\nEnd\n",
        fingerprint.high(),
        fingerprint.low()
    );
    assert_eq!(text, expected);

    let invalid = AnchoredSupportSubproblem {
        orbit: 0,
        anchor: 1,
    };
    assert!(matches!(
        verified.write_anchored_lp(invalid, &mut Vec::new()),
        Err(AnchoredModelWriteError::Subproblem)
    ));
}

#[test]
fn backend_result_replay_rejects_identity_claim_and_optimality_corruption() {
    let action = TableAction([[1, 2, 0]]);
    let problem = ExplicitBinarySupportProblem::new(
        3,
        vec![
            BinarySupportCandidate::new(0b001, 7),
            BinarySupportCandidate::new(0b010, 7),
            BinarySupportCandidate::new(0b100, 7),
            BinarySupportCandidate::new(0b011, 9),
            BinarySupportCandidate::new(0b110, 9),
            BinarySupportCandidate::new(0b101, 9),
        ],
    )
    .unwrap();
    let verified = compile_verified_explicit_binary_support(&action, problem).unwrap();
    let subproblem = verified.cover().subproblems().next().unwrap();
    let result = verified.backend_result(subproblem, 0).unwrap();
    assert_eq!(
        verified.verify_backend_result(result).unwrap(),
        BinarySupportCandidate::new(0b001, 7)
    );
    assert_eq!(
        verified
            .verify_complete_backend_results(&[result])
            .unwrap()
            .unwrap()
            .candidate(),
        BinarySupportCandidate::new(0b001, 7)
    );
    assert_eq!(
        verified.verify_complete_backend_results(&[]),
        Err(AnchoredBackendResultError::MissingSubproblem)
    );
    assert_eq!(
        verified.verify_complete_backend_results(&[result, result]),
        Err(AnchoredBackendResultError::DuplicateSubproblem)
    );

    let mut wrong_fingerprint = result;
    wrong_fingerprint.fingerprint.low ^= 1;
    assert_eq!(
        verified.verify_backend_result(wrong_fingerprint),
        Err(AnchoredBackendResultError::Fingerprint)
    );

    let mut wrong_claim = result;
    wrong_claim.cost += 1;
    assert_eq!(
        verified.verify_backend_result(wrong_claim),
        Err(AnchoredBackendResultError::Claim)
    );

    let unanchored = verified.backend_result(subproblem, 1).unwrap();
    assert_eq!(
        verified.verify_backend_result(unanchored),
        Err(AnchoredBackendResultError::Anchor)
    );

    let suboptimal_index = verified
        .problem()
        .candidates()
        .iter()
        .position(|candidate| candidate.support() == 0b011)
        .unwrap() as u32;
    let suboptimal = verified
        .backend_result(subproblem, suboptimal_index)
        .unwrap();
    assert_eq!(
        verified.verify_backend_result(suboptimal),
        Err(AnchoredBackendResultError::Optimality)
    );

    let mut wrong_subproblem = result;
    wrong_subproblem.anchor = 1;
    assert_eq!(
        verified.verify_backend_result(wrong_subproblem),
        Err(AnchoredBackendResultError::Subproblem)
    );
}

#[test]
fn complete_backend_replay_covers_multiple_orbits_and_binds_the_cover() {
    let candidates = || {
        vec![
            BinarySupportCandidate::new(0b0001, 5),
            BinarySupportCandidate::new(0b0010, 5),
            BinarySupportCandidate::new(0b0100, 7),
            BinarySupportCandidate::new(0b1000, 7),
        ]
    };
    let two_orbits = TableAction([[1, 0, 3, 2]]);
    let verified = compile_verified_explicit_binary_support(
        &two_orbits,
        ExplicitBinarySupportProblem::new(4, candidates()).unwrap(),
    )
    .unwrap();
    assert_eq!(verified.cover().anchors(), &[0, 2]);
    let mut subproblems = verified.cover().subproblems();
    let first = subproblems.next().unwrap();
    let second = subproblems.next().unwrap();
    let results = [
        verified.backend_result(first, 0).unwrap(),
        verified.backend_result(second, 2).unwrap(),
    ];
    assert_eq!(
        verified
            .verify_complete_backend_results(&results)
            .unwrap()
            .unwrap()
            .candidate(),
        BinarySupportCandidate::new(0b0001, 5)
    );

    let identity = TableAction([[0, 1, 2, 3]]);
    let identity_verified = compile_verified_explicit_binary_support(
        &identity,
        ExplicitBinarySupportProblem::new(4, candidates()).unwrap(),
    )
    .unwrap();
    assert_ne!(verified.fingerprint(), identity_verified.fingerprint());
    assert_eq!(
        identity_verified.verify_backend_result(results[0]),
        Err(AnchoredBackendResultError::Fingerprint)
    );
}
