use ergodis_session::campaign::{Campaign, CampaignSpec, Command};
use serde_json::{json, Value};

#[test]
fn real_campaign_matches_independent_transition_model_and_replays() {
    let corpus: Value =
        serde_json::from_str(include_str!("fixtures/campaign_semantics.json")).unwrap();
    for case in corpus["cases"].as_array().unwrap() {
        let spec: CampaignSpec = serde_json::from_value(case["spec"].clone()).unwrap();
        let mut campaign = Campaign::new(spec).unwrap();
        let commands = case["commands"].as_array().unwrap();
        let expected = case["expected"].as_array().unwrap();
        assert_eq!(commands.len(), expected.len());
        for (index, (command, expected)) in commands.iter().zip(expected).enumerate() {
            let command: Command = serde_json::from_value(command.clone()).unwrap();
            let transition = campaign.apply(command).unwrap();
            assert_eq!(transition.sequence as usize, index + 1);
            let s = &transition.snapshot;
            let projection = json!({
                "outcome": transition.outcome,
                "candidate_revision": s.candidate_revision,
                "phase": s.phase,
                "evidence": s.evidence,
                "admitted": s.receipt.is_some(),
                "spent_assignments": s.spent_assignments,
                "spent_cell_updates": s.spent_cell_updates,
                "executions": s.executions,
                "result": s.result.as_ref().map(|r| json!({
                    "candidate_revision": r.candidate_revision,
                    "coverage": r.coverage,
                    "cost": r.cost,
                })),
                "cost": s.result.as_ref().and_then(|r| r.cost),
                "coverage": s.result.as_ref().map(|r| r.coverage),
            });
            for (key, value) in expected.as_object().unwrap() {
                assert_eq!(
                    &projection[key], value,
                    "{} step {index} field {key}",
                    case["name"]
                );
            }
        }
        let checkpoint = campaign.checkpoint_json().unwrap();
        let restored = Campaign::restore_json(&checkpoint).unwrap();
        assert_eq!(restored.snapshot(), campaign.snapshot(), "{}", case["name"]);
        assert_eq!(restored.checkpoint_json().unwrap(), checkpoint);
    }
}
