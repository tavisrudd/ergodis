use super::*;

fn check() -> IndependentCheck {
    IndependentCheck::new(7, 0xABCD).expect("non-zero checker")
}

#[test]
fn finite_evidence_does_not_promote_to_proof() {
    let gate = CompositionGate {
        premises: ClaimStatus::FiniteCertified,
        domains_compatible: true,
        quantifiers_compatible: true,
        rule_verified: true,
    };
    assert_eq!(gate.result_status(), ClaimStatus::FiniteCertified);
}

#[test]
fn quantifier_mismatch_blocks_composition() {
    let gate = CompositionGate {
        premises: ClaimStatus::Proved,
        domains_compatible: true,
        quantifiers_compatible: false,
        rule_verified: true,
    };
    assert_eq!(gate.result_status(), ClaimStatus::Candidate);
}

#[test]
fn proved_compatible_fragments_compose() {
    let gate = CompositionGate {
        premises: ClaimStatus::Proved,
        domains_compatible: true,
        quantifiers_compatible: true,
        rule_verified: true,
    };
    assert_eq!(gate.result_status(), ClaimStatus::Proved);
}

#[test]
fn gate_never_exceeds_its_weakest_premise() {
    for premises in [
        ClaimStatus::Candidate,
        ClaimStatus::FiniteCertified,
        ClaimStatus::Proved,
    ] {
        for domains in [false, true] {
            for quantifiers in [false, true] {
                for rule in [false, true] {
                    let gate = CompositionGate {
                        premises,
                        domains_compatible: domains,
                        quantifiers_compatible: quantifiers,
                        rule_verified: rule,
                    };
                    assert!(gate.result_status() <= premises);
                }
            }
        }
    }
}

#[test]
fn independent_check_rejects_the_reserved_zero_checker() {
    assert_eq!(IndependentCheck::new(0, 1), None);
    assert!(IndependentCheck::new(1, 0).is_some());
}

#[test]
fn every_emitted_claim_binds_a_status_and_a_provenance_node() {
    let mut ledger = ClaimLedger::new();
    let candidate = ledger.record_candidate(11).unwrap();
    let certified = ledger.record_finite_certified(12, check()).unwrap();
    let proved = ledger.record_proved(13, check()).unwrap();
    let composed = ledger
        .compose(
            CompositionKind::DirectImplication,
            &[proved, certified],
            true,
            true,
            Some(check()),
        )
        .unwrap();
    assert_eq!(ledger.status(candidate), Some(ClaimStatus::Candidate));
    assert_eq!(ledger.status(certified), Some(ClaimStatus::FiniteCertified));
    assert_eq!(ledger.status(proved), Some(ClaimStatus::Proved));
    // Clamped to the weakest premise, not raised to the strongest.
    assert_eq!(ledger.status(composed), Some(ClaimStatus::FiniteCertified));
    assert_eq!(ledger.len(), 4);
    assert_eq!(ledger.arena().len(), 4);
    for (index, record) in ledger.claims().iter().enumerate() {
        assert_eq!(record.node.index() as usize, index);
        assert!(ledger.arena().get(record.node).is_ok());
    }
    ledger.verify().unwrap();
}

#[test]
fn a_discovered_predicate_cannot_reach_proved_without_an_independent_check() {
    let mut ledger = ClaimLedger::new();
    let discovered = ledger.record_candidate(1).unwrap();
    let helper = ledger.record_proved(2, check()).unwrap();

    // No independent check: the rule is unverified, so nothing promotes.
    let unchecked = ledger
        .compose(
            CompositionKind::DirectImplication,
            &[discovered, helper],
            true,
            true,
            None,
        )
        .unwrap();
    assert_eq!(ledger.status(unchecked), Some(ClaimStatus::Candidate));

    // With an independent check on the *rule* but a candidate premise, the
    // result is still only a candidate: checking the step does not certify
    // the discovered input.
    let checked = ledger
        .compose(
            CompositionKind::DirectImplication,
            &[discovered, helper],
            true,
            true,
            Some(check()),
        )
        .unwrap();
    assert_eq!(ledger.status(checked), Some(ClaimStatus::Candidate));

    // Composing candidates any number of times stays a candidate.
    let iterated = ledger
        .compose(
            CompositionKind::Induction,
            &[checked, unchecked],
            true,
            true,
            Some(check()),
        )
        .unwrap();
    assert_eq!(ledger.status(iterated), Some(ClaimStatus::Candidate));
    ledger.verify().unwrap();
    assert!(ledger
        .claims()
        .iter()
        .filter(|record| record.status == ClaimStatus::Proved)
        .all(|record| record.subject == 2));
}

#[test]
fn declared_gate_cannot_overstate_its_premises() {
    let mut ledger = ClaimLedger::new();
    let discovered = ledger.record_candidate(1).unwrap();
    let forged = CompositionGate {
        premises: ClaimStatus::Proved,
        domains_compatible: true,
        quantifiers_compatible: true,
        rule_verified: true,
    };
    assert_eq!(
        ledger.compose_with_gate(
            CompositionKind::Transport,
            &[discovered],
            forged,
            Some(check())
        ),
        Err(ClaimError::PremiseMismatch)
    );
    let lying_about_the_check = CompositionGate {
        premises: ClaimStatus::Candidate,
        domains_compatible: true,
        quantifiers_compatible: true,
        rule_verified: true,
    };
    assert_eq!(
        ledger.compose_with_gate(
            CompositionKind::Transport,
            &[discovered],
            lying_about_the_check,
            None
        ),
        Err(ClaimError::PremiseMismatch)
    );
    assert_eq!(
        ledger.compose(CompositionKind::Transport, &[], true, true, None),
        Err(ClaimError::NoPremises)
    );
    ledger.verify().unwrap();
}

#[test]
fn foreign_handle_cannot_select_a_different_local_premise() {
    let mut source = ClaimLedger::new();
    let foreign = source.record_candidate(999).unwrap();
    let mut destination = ClaimLedger::new();
    let local = destination.record_proved(1, check()).unwrap();
    let before = format!("{:?}", destination.arena());
    assert_eq!(
        destination.compose(
            CompositionKind::DirectImplication,
            &[local, foreign],
            true,
            true,
            Some(check()),
        ),
        Err(ClaimError::ForeignClaim { claim: 0 })
    );
    assert_eq!(
        destination.compose_with_gate(
            CompositionKind::DirectImplication,
            &[local, foreign],
            CompositionGate {
                premises: ClaimStatus::Proved,
                domains_compatible: true,
                quantifiers_compatible: true,
                rule_verified: true,
            },
            Some(check()),
        ),
        Err(ClaimError::ForeignClaim { claim: 0 })
    );
    assert_eq!(destination.status(foreign), None);
    assert_eq!(destination.status(local), Some(ClaimStatus::Proved));
    assert_eq!(destination.len(), 1);
    assert_eq!(format!("{:?}", destination.arena()), before);
    destination.verify().unwrap();
}

#[test]
fn cloned_ledgers_reject_each_others_handles_after_diverging() {
    let mut original = ClaimLedger::default();
    let copied = original.record_candidate(1).unwrap();
    let mut cloned = original.clone();
    assert_eq!(cloned.status(copied), None);
    assert_eq!(original.status(copied), Some(ClaimStatus::Candidate));
    let foreign = original.record_candidate(2).unwrap();
    let local = cloned.record_proved(3, check()).unwrap();
    assert_eq!(original.status(local), None);
    assert_eq!(cloned.status(foreign), None);
    assert_eq!(
        cloned.compose(
            CompositionKind::Transport,
            &[foreign],
            true,
            true,
            Some(check())
        ),
        Err(ClaimError::ForeignClaim { claim: 1 })
    );
    assert_eq!(cloned.status(local), Some(ClaimStatus::Proved));
    original.verify().unwrap();
    cloned.verify().unwrap();
}

#[test]
fn forged_status_in_the_record_fails_closed() {
    let mut ledger = ClaimLedger::new();
    ledger.record_candidate(1).unwrap();
    ledger.verify().unwrap();
    let mut forged = ledger.clone();
    forged.claims[0].status = ClaimStatus::Proved;
    assert_eq!(forged.verify(), Err(ClaimError::StatusMismatch { node: 0 }));
}

#[test]
fn forged_status_in_the_sidecar_fails_closed() {
    let mut ledger = ClaimLedger::new();
    let candidate = ledger.record_candidate(1).unwrap();
    ledger
        .compose(
            CompositionKind::CaseSplit,
            &[candidate],
            true,
            true,
            Some(check()),
        )
        .unwrap();
    ledger.verify().unwrap();

    // Raise the leaf's payload status without naming a checker.
    let mut leaf_forged = ledger.clone();
    leaf_forged.arena.payload_mut()[0] = ClaimStatus::Proved.code();
    leaf_forged.claims[0].status = ClaimStatus::Proved;
    assert_eq!(
        leaf_forged.verify(),
        Err(ClaimError::StatusMismatch { node: 0 })
    );

    // Raise the composition's payload status above what its premise allows.
    let mut composition_forged = ledger.clone();
    let offset = composition_forged
        .arena
        .get(candidate.provenance())
        .unwrap()
        .payload()
        .len();
    composition_forged.arena.payload_mut()[offset] = ClaimStatus::Proved.code();
    composition_forged.claims[1].status = ClaimStatus::Proved;
    assert_eq!(
        composition_forged.verify(),
        Err(ClaimError::StatusMismatch { node: 1 })
    );

    // An out-of-range status code is malformed, not merely mismatched.
    let mut nonsense = ledger.clone();
    nonsense.arena.payload_mut()[0] = 99;
    assert_eq!(
        nonsense.verify(),
        Err(ClaimError::MalformedNode { node: 0 })
    );

    // A leaf that claims a checker while recording Candidate is a mismatch.
    let mut phantom_checker = ledger;
    phantom_checker.arena.payload_mut()[2] = 5;
    assert_eq!(
        phantom_checker.verify(),
        Err(ClaimError::StatusMismatch { node: 0 })
    );
}

#[test]
fn a_mismatched_sidecar_fails_closed() {
    let mut ledger = ClaimLedger::new();
    ledger.record_candidate(1).unwrap();
    ledger.record_candidate(2).unwrap();

    // Sidecar shorter than the ledger.
    let mut truncated = ledger.clone();
    truncated.claims.pop();
    assert_eq!(
        truncated.verify(),
        Err(ClaimError::MalformedNode { node: 1 })
    );

    // A record pointing at the wrong node.
    let mut swapped = ledger.clone();
    swapped.claims.swap(0, 1);
    assert_eq!(swapped.verify(), Err(ClaimError::MalformedNode { node: 0 }));

    // A record whose subject no longer matches its payload.
    let mut relabelled = ledger;
    relabelled.claims[0].subject = 99;
    assert_eq!(
        relabelled.verify(),
        Err(ClaimError::MalformedNode { node: 0 })
    );
}
