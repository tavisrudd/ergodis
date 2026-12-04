use super::*;
use std::io::Cursor;

fn literal(values: &[i64]) -> PolynomialOp {
    PolynomialOp::Literal(
        values
            .iter()
            .copied()
            .map(BigInt::from)
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    )
}

fn even_family() -> ParametricFamily {
    // n=2t, A=t, B=2t, C=2t and n(BC+AC+AB)-4ABC=0.
    ParametricFamily {
        name: "even".into(),
        modulus: 2,
        residue: 0,
        parameter_minimum: 1,
        program: PolynomialProgram {
            nodes: vec![
                literal(&[0, 2]),                              // 0 n
                literal(&[0, 1]),                              // 1 A
                literal(&[0, 2]),                              // 2 B
                literal(&[0, 2]),                              // 3 C
                PolynomialOp::Multiply { left: 2, right: 3 },  // 4 BC
                PolynomialOp::Multiply { left: 1, right: 3 },  // 5 AC
                PolynomialOp::Add { left: 4, right: 5 },       // 6
                PolynomialOp::Multiply { left: 1, right: 2 },  // 7 AB
                PolynomialOp::Add { left: 6, right: 7 },       // 8
                PolynomialOp::Multiply { left: 0, right: 8 },  // 9 n sum
                PolynomialOp::Multiply { left: 1, right: 2 },  // 10 AB
                PolynomialOp::Multiply { left: 10, right: 3 }, // 11 ABC
                literal(&[4]),                                 // 12
                PolynomialOp::Multiply {
                    left: 12,
                    right: 11,
                },
                PolynomialOp::Subtract { left: 9, right: 13 }, // 14
            ]
            .into_boxed_slice(),
            class_node: 0,
            identity_roots: vec![14].into_boxed_slice(),
            positive_roots: vec![1, 2, 3].into_boxed_slice(),
        },
    }
}

fn certificate(payload_bytes: &[u8]) -> ParametricCertificate {
    let payload = PayloadDigest {
        name: "residual".into(),
        algorithm: PayloadDigestAlgorithm::Blake3,
        byte_length: payload_bytes.len() as u64,
        digest: *blake3::hash(payload_bytes).as_bytes(),
    };
    ParametricCertificate {
        cover: ParametricCover {
            claim_minimum: 2,
            modulus: 2,
            exceptional_residues: vec![1].into_boxed_slice(),
            families: vec![even_family()].into_boxed_slice(),
        },
        payloads: vec![payload].into_boxed_slice(),
        composition: ParametricCompositionDag {
            nodes: vec![
                ParametricCompositionNode::Family { family: 0 },
                ParametricCompositionNode::FiniteCover {
                    premises: vec![0].into_boxed_slice(),
                },
                ParametricCompositionNode::Payload { payload: 0 },
                ParametricCompositionNode::All {
                    premises: vec![1, 2].into_boxed_slice(),
                },
            ]
            .into_boxed_slice(),
            root: 3,
        },
    }
}

fn verify(
    certificate: &ParametricCertificate,
    payload: &[u8],
) -> Result<VerifiedParametricCertificate, ParametricCertificateError> {
    let mut cursor = Cursor::new(payload);
    let mut readers: [&mut dyn Read; 1] = [&mut cursor];
    verify_parametric_certificate(
        certificate,
        ParametricVerificationLimits::default(),
        &mut readers,
    )
}

#[test]
fn composition_edge_budget_boundary() {
    let certificate = certificate(b"");
    // Three edges: one cover premise and two root premises.
    for (budget, expected) in [
        (4, Ok(())),
        (3, Ok(())),
        (2, Err(ParametricCertificateError::ResourceLimit)),
    ] {
        let limits = ParametricVerificationLimits {
            max_composition_edges: budget,
            ..ParametricVerificationLimits::default()
        };
        assert_eq!(verify_composition(&certificate, limits), expected);
    }
}

#[test]
fn shared_composition_nodes_are_scheduled_once() {
    let mut certificate = certificate(b"");
    let mut nodes = certificate.composition.nodes.into_vec();
    for _ in 0..20 {
        nodes.push(ParametricCompositionNode::All {
            premises: (0..nodes.len() as u32).collect(),
        });
    }
    certificate.composition.root = nodes.len() as u32 - 1;
    certificate.composition.nodes = nodes.into_boxed_slice();
    assert_eq!(
        verify_composition(&certificate, ParametricVerificationLimits::default()),
        Ok(())
    );
    let dag = &certificate.composition;
    let mut reached = vec![false; dag.nodes.len()];
    let mut stack = Vec::with_capacity(dag.nodes.len());
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..16 {
            reached.fill(false);
            let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
            assert!(composition_reaches_all(dag, &mut reached, &mut stack));
        }
    });
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
}

#[test]
fn exact_family_cover_payload_and_composition_verify() {
    let bytes = b"bounded residual evidence";
    let verified = verify(&certificate(bytes), bytes).unwrap();
    assert_eq!(verified.claim_minimum, 2);
    assert_eq!(verified.cover_modulus, 2);
    assert_eq!(&*verified.exceptional_residues, &[1]);
    assert_eq!(verified.family_count, 1);
    assert_eq!(verified.payload_count, 1);
    assert_eq!(verified.composition_nodes, 4);
}

#[test]
fn identity_class_positivity_cover_and_payload_mutants_fail_closed() {
    let bytes = b"bounded residual evidence";

    let mut broken = certificate(bytes);
    broken.cover.families[0].program.nodes[12] = literal(&[5]);
    assert_eq!(
        verify(&broken, bytes),
        Err(ParametricCertificateError::IdentityFailure)
    );

    let mut broken = certificate(bytes);
    broken.cover.families[0].modulus = 1;
    assert_eq!(
        verify(&broken, bytes),
        Err(ParametricCertificateError::ClassPolynomialMismatch)
    );

    let mut broken = certificate(bytes);
    broken.cover.families[0].program.nodes[1] = literal(&[0, -1]);
    assert_eq!(
        verify(&broken, bytes),
        Err(ParametricCertificateError::IdentityFailure)
    );

    let mut broken = certificate(bytes);
    broken.cover.exceptional_residues = Box::new([]);
    assert_eq!(
        verify(&broken, bytes),
        Err(ParametricCertificateError::IncompleteCover)
    );

    let mut broken = certificate(bytes);
    broken.cover.exceptional_residues = vec![0, 1].into_boxed_slice();
    assert_eq!(
        verify(&broken, bytes),
        Err(ParametricCertificateError::InvalidClass)
    );

    assert_eq!(
        verify(&certificate(bytes), b"tampered residual evidence"),
        Err(ParametricCertificateError::PayloadMismatch)
    );
}

#[test]
fn topology_canonicality_and_resource_limits_fail_closed() {
    let bytes = b"bounded residual evidence";
    let mut broken = certificate(bytes);
    broken.composition.nodes[3] = ParametricCompositionNode::All {
        premises: vec![1].into_boxed_slice(),
    };
    assert_eq!(
        verify(&broken, bytes),
        Err(ParametricCertificateError::IncompleteComposition)
    );

    let mut broken = certificate(bytes);
    broken.cover.families[0].program.nodes[4] = PolynomialOp::Multiply { left: 4, right: 3 };
    assert_eq!(
        verify(&broken, bytes),
        Err(ParametricCertificateError::InvalidPolynomialEdge)
    );

    let limits = ParametricVerificationLimits {
        max_nodes_per_family: 4,
        ..ParametricVerificationLimits::default()
    };
    let mut cursor = Cursor::new(bytes);
    let mut readers: [&mut dyn Read; 1] = [&mut cursor];
    assert_eq!(
        verify_parametric_certificate(&certificate(bytes), limits, &mut readers),
        Err(ParametricCertificateError::ResourceLimit)
    );
}

#[test]
fn payload_verification_is_streamed_and_rejects_trailing_bytes() {
    let bytes = vec![0x5a; 200_000];
    let payload = PayloadDigest {
        name: "large".into(),
        algorithm: PayloadDigestAlgorithm::Sha256,
        byte_length: bytes.len() as u64,
        digest: Sha256::digest(&bytes).into(),
    };
    verify_payload(
        &payload,
        ParametricVerificationLimits::default(),
        &mut Cursor::new(&bytes),
    )
    .unwrap();
    let mut with_trailing = bytes;
    with_trailing.push(0);
    assert_eq!(
        verify_payload(
            &payload,
            ParametricVerificationLimits::default(),
            &mut Cursor::new(with_trailing)
        ),
        Err(ParametricCertificateError::PayloadMismatch)
    );
}

#[test]
fn aggregate_work_limits_fail_before_unbounded_verification() {
    let bytes = b"bounded residual evidence";

    let limits = ParametricVerificationLimits {
        max_total_nodes: 14,
        ..ParametricVerificationLimits::default()
    };
    let mut cursor = Cursor::new(bytes);
    let mut readers: [&mut dyn Read; 1] = [&mut cursor];
    assert_eq!(
        verify_parametric_certificate(&certificate(bytes), limits, &mut readers),
        Err(ParametricCertificateError::ResourceLimit)
    );

    let limits = ParametricVerificationLimits {
        max_total_coefficient_bits: 8,
        ..ParametricVerificationLimits::default()
    };
    let mut cursor = Cursor::new(bytes);
    let mut readers: [&mut dyn Read; 1] = [&mut cursor];
    assert_eq!(
        verify_parametric_certificate(&certificate(bytes), limits, &mut readers),
        Err(ParametricCertificateError::ResourceLimit)
    );

    let limits = ParametricVerificationLimits {
        max_cover_marks: 2,
        ..ParametricVerificationLimits::default()
    };
    let mut cursor = Cursor::new(bytes);
    let mut readers: [&mut dyn Read; 1] = [&mut cursor];
    assert_eq!(
        verify_parametric_certificate(&certificate(bytes), limits, &mut readers),
        Err(ParametricCertificateError::ResourceLimit)
    );

    let limits = ParametricVerificationLimits {
        max_payload_bytes: (bytes.len() - 1) as u64,
        max_total_payload_bytes: (bytes.len() - 1) as u64,
        ..ParametricVerificationLimits::default()
    };
    let mut cursor = Cursor::new(bytes);
    let mut readers: [&mut dyn Read; 1] = [&mut cursor];
    assert_eq!(
        verify_parametric_certificate(&certificate(bytes), limits, &mut readers),
        Err(ParametricCertificateError::ResourceLimit)
    );
}

#[test]
fn composition_requires_exactly_one_leaf_per_declared_object() {
    let bytes = b"bounded residual evidence";
    let mut broken = certificate(bytes);
    broken.composition.nodes[2] = ParametricCompositionNode::Family { family: 0 };
    assert_eq!(
        verify(&broken, bytes),
        Err(ParametricCertificateError::InvalidComposition)
    );
}

#[test]
fn cover_threshold_arithmetic_extends_past_u64() {
    let bytes = b"bounded residual evidence";
    let mut certificate = certificate(bytes);
    certificate.cover.claim_minimum = u64::MAX;
    let verified = verify(&certificate, bytes).unwrap();
    assert_eq!(verified.claim_minimum, u64::MAX);
}
