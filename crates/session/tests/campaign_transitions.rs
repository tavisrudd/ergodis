use ergodis::admission::{
    CoordinateParameters, Origin, OriginKind, ReductionCandidate, SearchMode,
};
use ergodis::reduction_language::{Budget, Label, Problem};
use ergodis_session::campaign::{
    Campaign, CampaignError, CampaignSpec, Command, Evidence, Limits, Outcome, Phase, RunCoverage,
    Snapshot, Transition,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CheckpointRecord {
    command: Command,
    transition: Transition,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Checkpoint {
    schema: u32,
    spec: CampaignSpec,
    records: Vec<CheckpointRecord>,
    digest: [u8; 32],
}

fn origin() -> Origin {
    Origin {
        kind: OriginKind::Human,
        parents: Vec::new(),
        generator: [7; 32],
        run: [9; 32],
    }
}

fn candidate(value: u8) -> ReductionCandidate {
    ReductionCandidate {
        parameters: CoordinateParameters {
            coordinate: 0,
            value,
        },
        theorem_origin: origin(),
        parameter_origin: origin(),
    }
}

fn problem() -> Problem {
    Problem {
        inner_rows: 1,
        inner_cols: 1,
        output_rows: 2,
        labels: vec![
            Label {
                values: vec![0],
                cost: 0,
            },
            Label {
                values: vec![1],
                cost: 1,
            },
        ],
        blocks: vec![vec![1, 0], vec![0, 1]],
        target: vec![0, 0],
    }
}

fn limits(max_events: u32) -> Limits {
    Limits {
        max_events,
        max_check_assignments: 12,
        max_check_cell_updates: 3_000,
        max_executions: 4,
    }
}

fn campaign(mode: SearchMode, max_events: u32) -> Campaign {
    Campaign::new(CampaignSpec {
        schema: 1,
        problem: problem(),
        initial_candidate: candidate(0),
        mode,
        limits: limits(max_events),
    })
    .unwrap()
}

fn complete_budget() -> Budget {
    Budget {
        max_assignments: 4,
        max_cell_updates: 1_000,
    }
}

fn checkpoint(campaign: &Campaign) -> Checkpoint {
    serde_json::from_str(&campaign.checkpoint_json().unwrap()).unwrap()
}

fn rehash(checkpoint: &mut Checkpoint) {
    let mut hash = Sha256::new();
    hash.update(b"ergodis/campaign-replay/v1");
    hash.update(serde_json::to_vec(&(&checkpoint.spec, &checkpoint.records)).unwrap());
    checkpoint.digest = hash.finalize().into();
}

#[test]
fn proposal_clears_evidence_and_completed_result_before_new_check() {
    let mut campaign = campaign(SearchMode::ProofGenerating, 8);
    assert_eq!(
        campaign
            .apply(Command::Check {
                budget: complete_budget()
            })
            .unwrap()
            .outcome,
        Outcome::Admitted
    );
    assert_eq!(
        campaign.apply(Command::Execute).unwrap().outcome,
        Outcome::Executed
    );
    assert_eq!(
        campaign.snapshot().result.as_ref().unwrap().coverage,
        RunCoverage::CompleteFiniteProblem
    );

    let transition = campaign
        .apply(Command::Propose {
            candidate: candidate(1),
        })
        .unwrap();
    assert_eq!(transition.outcome, Outcome::Proposed);
    assert_eq!(transition.snapshot.candidate_revision, 1);
    assert_eq!(transition.snapshot.evidence, Evidence::Unchecked);
    assert!(transition.snapshot.receipt.is_none());
    assert!(transition.snapshot.refutation.is_none());
    assert!(transition.snapshot.result.is_none());

    assert_eq!(
        campaign
            .apply(Command::Check {
                budget: complete_budget()
            })
            .unwrap()
            .outcome,
        Outcome::Refuted
    );
    assert_eq!(
        campaign.apply(Command::Execute).unwrap().outcome,
        Outcome::MissingAdmission
    );
}

#[test]
fn cancel_resume_preserves_completed_observations_and_gates_new_work() {
    let mut campaign = campaign(SearchMode::Heuristic, 8);
    assert_eq!(
        campaign.apply(Command::Execute).unwrap().outcome,
        Outcome::Executed
    );
    assert_eq!(
        campaign.snapshot().result.as_ref().unwrap().coverage,
        RunCoverage::RestrictedOnly
    );
    assert_eq!(
        campaign
            .apply(Command::Check {
                budget: complete_budget()
            })
            .unwrap()
            .outcome,
        Outcome::Admitted
    );
    assert_eq!(
        campaign.snapshot().result.as_ref().unwrap().coverage,
        RunCoverage::RestrictedOnly
    );

    let cancelled = campaign.apply(Command::Cancel).unwrap();
    assert_eq!(cancelled.outcome, Outcome::Cancelled);
    assert_eq!(cancelled.snapshot.phase, Phase::Cancelled);
    assert_eq!(
        campaign.apply(Command::Execute).unwrap().outcome,
        Outcome::Paused
    );
    assert_eq!(
        campaign.apply(Command::Resume).unwrap().outcome,
        Outcome::Resumed
    );
    assert_eq!(campaign.snapshot().evidence, Evidence::Admitted);
    assert_eq!(
        campaign.snapshot().result.as_ref().unwrap().coverage,
        RunCoverage::RestrictedOnly
    );
    assert_eq!(
        campaign.apply(Command::Execute).unwrap().outcome,
        Outcome::Executed
    );
    assert_eq!(
        campaign.snapshot().result.as_ref().unwrap().coverage,
        RunCoverage::CompleteFiniteProblem
    );
}

#[test]
fn incomplete_and_exhausted_checks_never_create_admission() {
    let mut campaign = campaign(SearchMode::ProofGenerating, 6);
    let incomplete = campaign
        .apply(Command::Check {
            budget: Budget {
                max_assignments: 1,
                max_cell_updates: 1_000,
            },
        })
        .unwrap();
    assert_eq!(incomplete.outcome, Outcome::CheckIncomplete);
    assert_eq!(incomplete.snapshot.evidence, Evidence::Unchecked);
    assert_eq!(incomplete.snapshot.spent_assignments, 1);

    let exhausted = campaign
        .apply(Command::Check {
            budget: Budget {
                max_assignments: 12,
                max_cell_updates: 1_000,
            },
        })
        .unwrap();
    assert_eq!(exhausted.outcome, Outcome::BudgetExhausted);
    assert_eq!(exhausted.snapshot.evidence, Evidence::Unchecked);
    assert_eq!(exhausted.snapshot.spent_assignments, 1);
    assert_eq!(
        campaign.apply(Command::Execute).unwrap().outcome,
        Outcome::MissingAdmission
    );
}

#[test]
fn checkpoint_replay_reexecutes_and_rejects_rehashed_fabricated_observations() {
    let mut campaign = campaign(SearchMode::ProofGenerating, 8);
    campaign
        .apply(Command::Check {
            budget: complete_budget(),
        })
        .unwrap();
    campaign.apply(Command::Execute).unwrap();
    let serialized_checkpoint = campaign.checkpoint_json().unwrap();
    let restored = Campaign::restore_json(&serialized_checkpoint).unwrap();
    assert_eq!(restored.snapshot(), campaign.snapshot());

    let mut receipt_forgery = checkpoint(&campaign);
    receipt_forgery.records[0]
        .transition
        .snapshot
        .receipt
        .as_mut()
        .unwrap()
        .checker[0] ^= 1;
    rehash(&mut receipt_forgery);
    assert!(matches!(
        Campaign::restore_json(&serde_json::to_string(&receipt_forgery).unwrap()),
        Err(CampaignError::Replay)
    ));

    let mut report_forgery = checkpoint(&campaign);
    report_forgery.records[1]
        .transition
        .snapshot
        .result
        .as_mut()
        .unwrap()
        .cost = Some(999);
    rehash(&mut report_forgery);
    assert!(matches!(
        Campaign::restore_json(&serde_json::to_string(&report_forgery).unwrap()),
        Err(CampaignError::Replay)
    ));
}

#[test]
fn invalid_proposal_is_atomic_and_event_limit_is_enforced() {
    let mut campaign = campaign(SearchMode::Heuristic, 1);
    let before: Snapshot = campaign.snapshot();
    let mut invalid = candidate(0);
    invalid.parameters.coordinate = 1;
    assert!(campaign
        .apply(Command::Propose { candidate: invalid })
        .is_err());
    assert_eq!(campaign.snapshot(), before);
    assert!(checkpoint(&campaign).records.is_empty());

    assert_eq!(
        campaign.apply(Command::Cancel).unwrap().outcome,
        Outcome::Cancelled
    );
    assert!(matches!(
        campaign.apply(Command::Resume),
        Err(CampaignError::EventLimit)
    ));
    assert_eq!(checkpoint(&campaign).records.len(), 1);
}

#[test]
fn paused_malformed_proposal_is_rejected_without_becoming_a_paused_event() {
    let mut campaign = campaign(SearchMode::Heuristic, 4);
    assert_eq!(
        campaign.apply(Command::Cancel).unwrap().outcome,
        Outcome::Cancelled
    );
    let before = campaign.snapshot();
    let mut malformed = candidate(0);
    malformed.theorem_origin.parents = vec![[3; 32]; 17];
    assert!(campaign
        .apply(Command::Propose {
            candidate: malformed
        })
        .is_err());
    assert_eq!(campaign.snapshot(), before);
    assert_eq!(checkpoint(&campaign).records.len(), 1);
}

#[test]
fn execution_budget_and_checkpoint_limits_are_enforced() {
    let mut spec = CampaignSpec {
        schema: 1,
        problem: problem(),
        initial_candidate: candidate(0),
        mode: SearchMode::Heuristic,
        limits: limits(8),
    };
    spec.limits.max_executions = 1;
    let mut campaign = Campaign::new(spec).unwrap();
    assert_eq!(
        campaign.apply(Command::Execute).unwrap().outcome,
        Outcome::Executed
    );
    let result = campaign.snapshot().result;
    campaign.apply(Command::Cancel).unwrap();
    campaign.apply(Command::Resume).unwrap();
    assert_eq!(
        campaign.apply(Command::Execute).unwrap().outcome,
        Outcome::BudgetExhausted
    );
    assert_eq!(campaign.snapshot().executions, 1);
    assert_eq!(campaign.snapshot().result, result);
    let mut restored = Campaign::restore_json(&campaign.checkpoint_json().unwrap()).unwrap();
    assert_eq!(
        restored.apply(Command::Execute).unwrap().outcome,
        Outcome::BudgetExhausted
    );

    assert!(matches!(
        Campaign::restore_json(&" ".repeat((4 << 20) + 1)),
        Err(CampaignError::CheckpointLimit)
    ));
    let mut oversized = checkpoint(&campaign);
    oversized.records = vec![oversized.records[0].clone(); 129];
    rehash(&mut oversized);
    assert!(matches!(
        Campaign::restore_json(&serde_json::to_string(&oversized).unwrap()),
        Err(CampaignError::CheckpointLimit)
    ));
}
